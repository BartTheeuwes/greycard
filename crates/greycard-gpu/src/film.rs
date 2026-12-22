//! The film simulation's per-pixel model on the GPU: greycard-film's
//! [`Model::render`] on [`Path::Folded`], a scene color through the
//! negative, the print, and the scan into the output, without the
//! spatial and random passes (halation, the couplers' spread, grain,
//! glare, the unsharp mask), which come between its stages later.
//!
//! The shader samples the CPU's own tables ([`Model::baked`]): the
//! film's response over the chromaticity as a 2D texture, the
//! enlarger's and the folded scanner's 3D tables (values, three
//! slopes, and each cell's bounds) as 3D textures, and the curves as
//! one buffer of points. So it differs from the reference only by its
//! arithmetic, f32 against f64, and never by an interpolation of its
//! own; the test holds it to the reference far inside the tables' own
//! error against the exact sums.
//!
//! The tables are uploaded once a model ([`FilmTables`]); a render
//! reads them with the picture, in bands of rows, each submission held
//! to [`crate::SUBMIT_BUDGET`] ([`Paced`]).
//!
//! [`Path::Folded`]: greycard_film::Path::Folded

use std::sync::OnceLock;

use greycard_core::image::WorkingImage;
use greycard_film::Model;
use greycard_film::baked::{Baked, Table3};
use greycard_film::curves::Curves;

use crate::pace::{Paced, PacedRun};
use crate::plumbing::{
    PICTURE, PICTURE_OUT, SAMPLED, STORAGE_BUFFER_READ, groups, layout, picture_texture,
    picture_view, pipeline, uniform,
};
use crate::{Context, Error, Image, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    input: [[f32; 4]; 3],
    coupler: [[f32; 4]; 3],
    dmax: [f32; 4],
    langmuir_k: [f32; 4],
    langmuir_ref: [f32; 4],
    logs: [f32; 4],
    enl_min: [f32; 4],
    enl_scale: [f32; 4],
    scan_min: [f32; 4],
    scan_scale: [f32; 4],
    curve_at: [[u32; 4]; 3],
    curve_len: [[u32; 4]; 3],
    band: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<Params>() == 352);

const COUPLERS: u32 = 1;
const POSITIVE: u32 = 2;
const PRINTED: u32 = 4;
const SHAPED: u32 = 8;
const LANGMUIR: u32 = 16;

/// The most points a curve may have: the shader's sixteen halvings.
const MAX_CURVE_POINTS: usize = 1 << 16;

/// The shader's workgroup edge.
const GROUP: u32 = 16;

pub(crate) const VOLUME: wgpu::BindingType = wgpu::BindingType::Texture {
    sample_type: wgpu::TextureSampleType::Float { filterable: false },
    view_dimension: wgpu::TextureViewDimension::D3,
    multisampled: false,
};

pub(crate) struct Pipelines {
    layout: wgpu::BindGroupLayout,
    render: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film"),
            source: wgpu::ShaderSource::Wgsl(include_str!("film.wgsl").into()),
        });
        let layout = layout(
            device,
            "film",
            &[
                uniform(false),
                PICTURE,
                PICTURE_OUT,
                SAMPLED,
                VOLUME,
                VOLUME,
                VOLUME,
                VOLUME,
                STORAGE_BUFFER_READ,
            ],
        );
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("film"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        Self {
            render: pipeline(device, &module, &pl, "main"),
            layout,
        }
    }
}

/// A 3D table as the shader reads it: its nodes' four slabs (values,
/// then the slopes along each axis) and its cells' two (least, most).
pub(crate) struct Volume {
    pub(crate) nodes: wgpu::Texture,
    pub(crate) cells: wgpu::Texture,
}

/// A film model's tables on the GPU, for [`Context::film`]: made once
/// a model, read by every render of it.
pub struct FilmTables {
    /// The uniform, written for each band of a render.
    params: Params,
    pub(crate) tc: wgpu::Texture,
    /// None when the film is scanned; the scanner's stands in.
    pub(crate) enlarger: Option<Volume>,
    pub(crate) scanner: Volume,
    pub(crate) curves: wgpu::Buffer,
    bytes: u64,
    /// The film's gain, which the frame's exposure is multiplied by.
    pub(crate) gain: f64,
}

impl FilmTables {
    /// The tables' uniform, its band at zero.
    pub(crate) fn params_bytes(&self) -> Vec<u8> {
        bytemuck::bytes_of(&self.params).to_vec()
    }

    /// The bytes the tables take on the device.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

fn row(v: [f64; 3]) -> [f32; 4] {
    [v[0] as f32, v[1] as f32, v[2] as f32, 0.0]
}

fn texels(v: &[[f64; 3]]) -> impl Iterator<Item = [f32; 4]> + '_ {
    v.iter().map(|&v| row(v))
}

/// A table's least input and its points per unit, zero on an axis
/// without a span, which reads its first point (`Lut3::eval`).
fn scale(t: &Table3) -> ([f32; 4], [f32; 4]) {
    let s: [f64; 3] = std::array::from_fn(|a| {
        let span = t.max[a] - t.min[a];
        if span > 0.0 && span.is_finite() {
            (t.n - 1) as f64 / span
        } else {
            0.0
        }
    });
    (row(t.min), row(s))
}

impl Context {
    /// A film model's tables put on the GPU. [`Error::Unsupported`]
    /// for a model built without the fold ([`greycard_film::Params::fold_output`]),
    /// whose compression per pixel has no twin here.
    pub fn film_tables(&self, model: &Model) -> Result<FilmTables> {
        let baked = model
            .baked()
            .ok_or_else(|| Error::Unsupported("a film model without its folded scanner".into()))?;
        self.scoped("uploading the film's tables", || self.upload_film(&baked))
    }

    fn upload_film(&self, b: &Baked) -> Result<FilmTables> {
        let mut bytes = 0;
        let tc = self.film_texture(
            "film chromaticity table",
            wgpu::TextureDimension::D2,
            [b.tc_side as u32, b.tc_side as u32, 1],
            texels(&b.tc).collect(),
            &mut bytes,
        );
        let mut volume = |label: &str, t: &Table3| {
            let n = t.n as u32;
            let nodes = texels(&t.values)
                .chain(t.slopes.iter().flat_map(|s| texels(s)))
                .collect();
            let cells = texels(&t.cell_min).chain(texels(&t.cell_max)).collect();
            Volume {
                nodes: self.film_texture(
                    label,
                    wgpu::TextureDimension::D3,
                    [n, n, 4 * n],
                    nodes,
                    &mut bytes,
                ),
                cells: self.film_texture(
                    label,
                    wgpu::TextureDimension::D3,
                    [n - 1, n - 1, 2 * (n - 1)],
                    cells,
                    &mut bytes,
                ),
            }
        };
        let enlarger = b
            .print
            .as_ref()
            .map(|p| volume("film enlarger table", &p.enlarger));
        let scanner = volume("film scanner table", &b.scan);

        // The curves, one after another: the film's plain ones, those
        // before the couplers (the plain ones again without couplers),
        // and the paper's (the plain ones again when scanned).
        let plain = &b.develop.plain;
        let sets: [&Curves; 3] = [
            plain,
            b.develop.couplers.as_ref().map_or(plain, |c| &c.before),
            b.print.as_ref().map_or(plain, |p| &p.curves),
        ];
        let mut points: Vec<[f32; 2]> = Vec::new();
        let mut curve_at = [[0u32; 4]; 3];
        let mut curve_len = [[0u32; 4]; 3];
        for (s, curves) in sets.iter().enumerate() {
            for c in 0..3 {
                let len = curves.x[c].len().min(curves.y[c].len());
                if !(2..=MAX_CURVE_POINTS).contains(&len) {
                    return Err(Error::Unsupported(format!(
                        "a film curve of {len} points; the shader takes 2 to {MAX_CURVE_POINTS}"
                    )));
                }
                curve_at[s][c] = points.len() as u32;
                curve_len[s][c] = len as u32;
                points.extend(
                    curves.x[c]
                        .iter()
                        .zip(&curves.y[c])
                        .map(|(&x, &y)| [x as f32, y as f32]),
                );
            }
        }
        let curves = self.film_buffer(
            "film curves",
            bytemuck::cast_slice(&points),
            wgpu::BufferUsages::STORAGE,
        );
        bytes += curves.size();

        let mut flags = 0;
        let mut coupler = [[0f32; 4]; 3];
        let mut dmax = [0f32; 4];
        let mut langmuir_k = [0f32; 4];
        let mut langmuir_ref = [0f32; 4];
        if let Some(c) = &b.develop.couplers {
            flags |= COUPLERS;
            if c.positive {
                flags |= POSITIVE;
            }
            if let Some(lm) = &c.langmuir {
                flags |= LANGMUIR;
                langmuir_k = row(lm.k);
                langmuir_ref = row(lm.x_ref);
            }
            coupler = c.matrix.map(row);
            dmax = row(c.dmax);
        }
        if b.scan_shaped {
            flags |= SHAPED;
        }
        let (log_factor, log_print_exposure) = match &b.print {
            Some(p) => {
                flags |= PRINTED;
                (p.log_factor, p.print_exposure.log10())
            }
            None => (0.0, 0.0),
        };
        let print_table = b.print.as_ref().map_or(&b.scan, |p| &p.enlarger);
        let (enl_min, enl_scale) = scale(print_table);
        let (scan_min, scan_scale) = scale(&b.scan);
        let params = Params {
            shape: [
                b.tc_side as u32,
                flags,
                print_table.n as u32,
                b.scan.n as u32,
            ],
            input: b.input.map(row),
            coupler,
            dmax,
            langmuir_k,
            langmuir_ref,
            logs: [
                b.gain.log10() as f32,
                log_factor as f32,
                log_print_exposure as f32,
                0.0,
            ],
            enl_min,
            enl_scale,
            scan_min,
            scan_scale,
            curve_at,
            curve_len,
            band: [0; 4],
        };
        Ok(FilmTables {
            params,
            tc,
            enlarger,
            scanner,
            curves,
            bytes,
            gain: b.gain,
        })
    }

    fn film_texture(
        &self,
        label: &str,
        dimension: wgpu::TextureDimension,
        [width, height, depth]: [u32; 3],
        data: Vec<[f32; 4]>,
        bytes: &mut u64,
    ) -> wgpu::Texture {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: depth,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(&data),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 16),
                rows_per_image: Some(height),
            },
            size,
        );
        *bytes += crate::plumbing::texture_bytes(&texture);
        texture
    }

    pub(crate) fn film_buffer(
        &self,
        label: &str,
        data: &[u8],
        usage: wgpu::BufferUsages,
    ) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (data.len() as u64).max(16),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, data);
        buffer
    }

    fn film_pipelines(&self) -> Result<&Pipelines> {
        crate::build_once(
            &self.film,
            &self.device,
            "building the film's pipeline",
            || Pipelines::new(&self.device),
        )
    }

    /// The film's per-pixel model on a picture already on the GPU,
    /// linear in the model's input space: the output a new [`Image`] in
    /// full floats.
    pub fn film(&self, image: &Image, tables: &FilmTables) -> Result<Image> {
        let p = self.film_pipelines()?;
        let (w, h) = self.fits(image.width as usize, image.height as usize)?;
        self.scoped("the film", || {
            let texture = picture_texture(
                &self.device,
                "after the film, full floats",
                (w, h),
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            );
            let view = |t: &wgpu::Texture| t.create_view(&Default::default());
            let enlarger = tables.enlarger.as_ref().unwrap_or(&tables.scanner);
            let views = [
                view(&tables.tc),
                view(&enlarger.nodes),
                view(&enlarger.cells),
                view(&tables.scanner.nodes),
                view(&tables.scanner.cells),
            ];
            let input = picture_view(&image.texture);
            let output = picture_view(&texture);
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&input),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&output),
                },
            ];
            for (i, v) in views.iter().enumerate() {
                entries.push(wgpu::BindGroupEntry {
                    binding: 3 + i as u32,
                    resource: wgpu::BindingResource::TextureView(v),
                });
            }
            entries.push(wgpu::BindGroupEntry {
                binding: 8,
                resource: tables.curves.as_entire_binding(),
            });
            let mut paced = Paced::new(self, "film", &self.film_pace, 1, 1);
            paced.rows(
                0,
                groups(h, GROUP),
                f64::from(groups(w, GROUP) * GROUP * GROUP),
                &mut |encoder, _, first, count| {
                    // A uniform of its own a band: the film's is over a
                    // slot of the run's.
                    let params = self.film_buffer(
                        "film params",
                        bytemuck::bytes_of(&Params {
                            band: [first * GROUP, 0, 0, 0],
                            ..tables.params
                        }),
                        wgpu::BufferUsages::UNIFORM,
                    );
                    let mut entries = entries.clone();
                    entries.push(wgpu::BindGroupEntry {
                        binding: 0,
                        resource: params.as_entire_binding(),
                    });
                    let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("film"),
                        layout: &p.layout,
                        entries: &entries,
                    });
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&p.render);
                    pass.set_bind_group(0, &group, &[]);
                    pass.dispatch_workgroups(groups(w, GROUP), count, 1);
                },
            )?;
            paced.submit();
            Ok(Image {
                texture,
                width: w,
                height: h,
                threshold: OnceLock::new(),
            })
        })
    }

    /// Every band of the film's dispatch `rows` rows of workgroups,
    /// each alone in its submission (none: as many as
    /// [`crate::SUBMIT_BUDGET`] holds), for a test: the picture must not
    /// depend on them.
    #[doc(hidden)]
    pub fn film_rows_a_submission(&self, rows: Option<u32>) {
        self.film_pace.force_rows(rows);
    }

    /// How the film's runs since the last call were split.
    #[doc(hidden)]
    pub fn take_film_run(&self) -> PacedRun {
        self.film_pace.take_run()
    }

    /// The model on a working image in place: uploads, runs, and reads
    /// back, so it is for the CLI and the tests, not a slider.
    pub fn film_image(&self, image: &mut WorkingImage, model: &Model) -> Result<()> {
        let tables = self.film_tables(model)?;
        let uploaded = self.upload(image)?;
        let out = self.film(&uploaded, &tables)?;
        *image = self.download(&out)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("film.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("film.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("film.wgsl: {e:?}"));
    }

    /// The uniform's fields sit where the WGSL struct puts them.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        let module = naga::front::wgsl::parse_str(include_str!("film.wgsl")).unwrap();
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("film.wgsl has Params");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Params is not a struct");
        };
        assert_eq!(*span as usize, std::mem::size_of::<Params>());
        for (field, offset) in [
            ("shape", offset_of!(Params, shape)),
            ("input", offset_of!(Params, input)),
            ("coupler", offset_of!(Params, coupler)),
            ("dmax", offset_of!(Params, dmax)),
            ("langmuir_k", offset_of!(Params, langmuir_k)),
            ("langmuir_ref", offset_of!(Params, langmuir_ref)),
            ("logs", offset_of!(Params, logs)),
            ("enl_min", offset_of!(Params, enl_min)),
            ("enl_scale", offset_of!(Params, enl_scale)),
            ("scan_min", offset_of!(Params, scan_min)),
            ("scan_scale", offset_of!(Params, scan_scale)),
            ("curve_at", offset_of!(Params, curve_at)),
            ("curve_len", offset_of!(Params, curve_len)),
            ("band", offset_of!(Params, band)),
        ] {
            let member = members
                .iter()
                .find(|m| m.name.as_deref() == Some(field))
                .unwrap_or_else(|| panic!("Params.{field}"));
            assert_eq!(member.offset as usize, offset, "Params.{field}");
        }
    }

    /// CPU vs GPU parity with `presets/couplers.toml` and Langmuir DIR
    /// saturation enabled for both a negative (donor saturation) and a
    /// slide (receiver saturation).
    #[test]
    fn langmuir_couplers_match_cpu_on_gpu() {
        let ctx = match crate::Context::own() {
            Ok(c) => c,
            Err(e) => {
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "the GPU film has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
                );
                eprintln!("skipping GPU film Langmuir test: {e}");
                return;
            }
        };
        let mut pack = greycard_film::testing::synthetic_pack_for_frames();
        // Made-up numbers, not from presets/couplers.toml.
        let toml = br#"
[defaults.color.positive]
gamma_samelayer_rgb = [0.3, 0.2, 0.4]
gamma_interlayer_r_to_gb = [0.2, 0.1]
gamma_interlayer_g_to_rb = [0.1, 0.2]
gamma_interlayer_b_to_rg = [0.1, 0.3]

[defaults.color.negative]
gamma_samelayer_rgb = [0.6, 0.5, 0.4]
gamma_interlayer_r_to_gb = [0.3, 0.2]
gamma_interlayer_g_to_rb = [0.2, 0.3]
gamma_interlayer_b_to_rg = [0.1, 0.2]

[defaults.bw.positive]
gamma_samelayer_rgb = [0.2, 0.2, 0.2]

[defaults.bw.negative]
gamma_samelayer_rgb = [0.4, 0.4, 0.4]
"#;
        pack.couplers = Some(greycard_film::pack::CouplersPresets::from_toml(toml).unwrap());
        // Both take the presets here, the negative too, though no
        // negative of the packs does: the donor side is checked as well.
        pack.preset_stocks = ["test_film", "test_slide"].map(String::from).into();
        let samples = [
            [0.02f32, 0.02, 0.02],
            [0.18, 0.18, 0.18],
            [0.8, 0.2, 0.1],
            [0.1, 0.6, 0.9],
            [1.4, 0.9, 0.4],
            [0.3, 0.05, 0.5],
        ];
        for (film, scan) in [("test_film", false), ("test_slide", true)] {
            let params = greycard_film::Params {
                scan_film: scan,
                ..greycard_film::Params::new()
            };
            assert!(pack.couplers_for(&pack.profiles[film]).langmuir, "{film}");
            let model = greycard_film::Model::new(&pack, film, "test_paper", &params).unwrap();
            let mut img = greycard_core::WorkingImage::new(samples.len(), 1);
            for (x, s) in samples.iter().enumerate() {
                img.data[x * 3] = s[0];
                img.data[x * 3 + 1] = s[1];
                img.data[x * 3 + 2] = s[2];
            }
            ctx.film_image(&mut img, &model).unwrap();
            for (x, s) in samples.iter().enumerate() {
                let cpu = model.render(
                    [s[0] as f64, s[1] as f64, s[2] as f64],
                    greycard_film::Path::Folded,
                );
                let gpu = [
                    img.data[x * 3] as f64,
                    img.data[x * 3 + 1] as f64,
                    img.data[x * 3 + 2] as f64,
                ];
                for c in 0..3 {
                    assert!(
                        (cpu[c] - gpu[c]).abs() < 2e-3,
                        "{film} px {x} ch {c}: cpu={cpu:?} gpu={gpu:?}"
                    );
                }
            }
        }
    }
}
