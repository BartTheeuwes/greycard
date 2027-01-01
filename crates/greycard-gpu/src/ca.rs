//! The lateral chromatic aberration correction on the GPU: the same
//! measure, fit, resample and color-shift guard as
//! `greycard_core::develop::ca`, with the decisions on the CPU. That
//! reference, and so this, is a port of RawTherapee's
//! `rtengine/CA_correct_RT.cc` (copyright 2008-2010 Emil Martinec;
//! 2018 Ingo Weyrich for the iterated correction and the color-shift
//! avoidance; GPL-3.0-or-later); the algorithm and its constants are
//! theirs.
//!
//! One shader, `ca.wgsl`, holds the data-parallel stages: the green
//! interpolated at every red and blue site, the tiles' quadratic-fit
//! sums (a workgroup a tile, the sums in the reference's sequential
//! order), the resample by the fitted shifts (a thread a pixel), and
//! the guard's factors, its six box-blur passes (a thread a line,
//! the reference's running sum) and its multiply. Between the sums
//! and the resample the reference's own `fit_votes` runs on the CPU
//! from a read back of twelve floats a tile: the 3x3 median, the
//! variance gate, the fits in double and the solves, so the tiles
//! that vote and the lens's shift they give are decided by the
//! reference's code on numbers that differ from the reference's only
//! by the GPU's rounding of the sums' terms.
//!
//! No atlas. The reference works in tiles of 128 with a border of 8
//! it computes and discards, but every value a tile's interior reads
//! is determined by the picture alone (the reflected mosaic, and the
//! interpolated green within four pixels of the interior, which the
//! border covers), so the green is one plane padded by the border,
//! and the tiles' interiors are the picture cut into 112-pixel
//! blocks. The mosaic and its two corrected versions are `R32Float`
//! planes, the padded green another, the factors and their scratch
//! half-size planes: 812 MiB at 45 MP, made for the run and dropped
//! at its end. The op runs once per base develop and uploads its
//! mosaic each time, so there is nothing to keep between runs, and
//! the sharpen's working set, which a slider re-reads, is held
//! instead.
//!
//! Where rounding could show. The green, the filters, the terms of
//! the sums, the resample and the factors take the reference's
//! operations in the reference's order, so they differ from it by
//! the GPU compiler's freedom to fuse a multiply and an add. The
//! sums add their terms in the reference's order, each term rounded
//! to single before the add as the reference rounds it. The blur is
//! the reference's running sum, in its order, with no multiply to
//! fuse. A last bit in a sum could move a tile across the variance
//! gate, and a last bit in a resampled value could flip one of the
//! reference's per-pixel guards (which sample wins, whether the
//! correction overshot), and there the difference is a step and not
//! a rounding; the tests hold the decisions to equality and count
//! the pixels that step.

use greycard_core::develop::ca::{
    self as reference, BlockVote, CaOptions, CaStats, Coefficients, Resample,
};
use greycard_core::develop::noise::NoiseModel;
use greycard_core::raw::{CfaColor, CfaPattern};

use crate::plumbing::{
    SAMPLED, STORAGE_BUFFER, STORAGE_BUFFER_READ, Uniforms, groups, layout_at, pipeline,
    storage_texture, uniform,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    size: [u32; 2],
    half: [u32; 2],
    tiles: [u32; 2],
    radius: u32,
    norm: f32,
    colors: [u32; 4],
    axis: u32,
    _pad: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<Params>() == 64);

/// One tile's resample parameters as the shader reads them: the
/// reference's [`Resample`], per color.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct TileResample {
    vfloor: [i32; 2],
    vceil: [i32; 2],
    hfloor: [i32; 2],
    hceil: [i32; 2],
    vfrac: [f32; 2],
    hfrac: [f32; 2],
    dir_v: [i32; 2],
    dir_h: [i32; 2],
}

const _: () = assert!(std::mem::size_of::<TileResample>() == 64);

impl From<Resample> for TileResample {
    fn from(r: Resample) -> Self {
        let i = |a: [isize; 2]| a.map(|v| v as i32);
        Self {
            vfloor: i(r.vfloor),
            vceil: i(r.vceil),
            hfloor: i(r.hfloor),
            hceil: i(r.hceil),
            vfrac: r.vfrac,
            hfrac: r.hfrac,
            dir_v: i(r.dir_v),
            dir_h: i(r.dir_h),
        }
    }
}

const BORDER: u32 = reference::BORDER as u32;

/// Number of tile-interior rows processed per vote chunk. Must be even so each
/// color occupies fixed row parities across chunks. 12 rows * 56 sites * 6
/// terms * 4 bytes = 16,128 bytes, fitting within the 16 KiB WebGPU default
/// workgroup storage limit.
const SPLIT_ROWS: usize = 12;

const _: () =
    assert!(SPLIT_ROWS > 0 && SPLIT_ROWS.is_multiple_of(2) && SPLIT_ROWS * 56 * 6 * 4 <= 16384);

/// Expands `ca.wgsl` with unrolled per-site term generation, 12-thread
/// row-major vote reductions for [`SPLIT_ROWS`], and 8-pixel interior blur steps.
pub(crate) fn source() -> String {
    use std::fmt::Write;
    let sites = SPLIT_ROWS * 56;
    let constants = format!(
        "const SPLIT_ROWS: i32 = {SPLIT_ROWS};\n\
         var<workgroup> split_terms: array<f32, {}>;",
        sites * 6
    );
    let mut terms = String::new();
    for from in (0..sites).step_by(256) {
        let call = format!("site_terms(t + {from}u, r0, top, left, rows_end, cols_end);");
        if from + 256 <= sites {
            writeln!(terms, "        {call}")
        } else {
            writeln!(
                terms,
                "        if t < {}u {{\n            {call}\n        }}",
                sites - from
            )
        }
        .expect("writing to a string");
    }
    let mut sums = String::new();
    for row in (0..SPLIT_ROWS).step_by(2) {
        for site in 0..56 {
            writeln!(
                sums,
                "            acc = pinned(acc + split_terms[at + {}u]);",
                (row * 56 + site) * 6
            )
            .expect("writing to a string");
        }
    }
    let step = concat!(
        "        textureStore(blur_out, to, vec4<f32>(sum * norm, 0.0, 0.0, 0.0));\n",
        "        sum = pinned(sum + pinned(textureLoad(blur_in, tap_in, 0).r - textureLoad(blur_in, tap_out, 0).r));\n",
        "        to += along;\n",
        "        tap_in += along;\n",
        "        tap_out += along;\n",
    );
    let blur = step.repeat(8);
    let mut out = include_str!("ca.wgsl").to_string();
    for (marker, replacement) in [
        ("/*@split constants@*/", constants.as_str()),
        ("/*@split terms@*/", terms.trim_end()),
        ("/*@split sums@*/", sums.trim_end()),
        ("/*@blur steps@*/", blur.trim_end()),
    ] {
        assert!(out.contains(marker), "ca.wgsl missing placeholder {marker}");
        out = out.replace(marker, replacement);
    }
    assert!(!out.contains("/*@"), "ca.wgsl has unexpanded placeholder");
    out
}

/// The op's pipelines, built once per device.
pub(crate) struct Pipelines {
    /// The measure and resample kernels' bindings, the guard's, and the
    /// factor blur's direct source/destination layout.
    pass_layout: wgpu::BindGroupLayout,
    pub(crate) guard_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    interpolate_green: wgpu::ComputePipeline,
    vote: wgpu::ComputePipeline,
    correct: wgpu::ComputePipeline,
    factors: wgpu::ComputePipeline,
    blur_lines: wgpu::ComputePipeline,
    apply_factors: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ca"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let plane = storage_texture(
            wgpu::TextureFormat::R32Float,
            wgpu::StorageTextureAccess::ReadWrite,
        );
        let pass_layout = layout_at(
            device,
            "ca pass",
            &[
                (0, uniform(true)),
                (2, SAMPLED),
                (3, plane),
                (4, plane),
                (8, STORAGE_BUFFER),
                (9, STORAGE_BUFFER_READ),
            ],
        );
        let guard_layout = layout_at(
            device,
            "ca guard",
            &[
                (0, uniform(true)),
                (1, SAMPLED),
                (3, plane),
                (5, plane),
                (6, plane),
            ],
        );
        // Bound `ReadWrite` even though `blur_lines` only writes it: `apply_factors`
        // binds these planes as `ReadWrite` next, and wgpu's DX12 backend omits
        // the UAV barrier after a `WriteOnly` storage texture (gfx-rs/wgpu#10632).
        let blur_out = storage_texture(
            wgpu::TextureFormat::R32Float,
            wgpu::StorageTextureAccess::ReadWrite,
        );
        let blur_layout = layout_at(
            device,
            "ca blur",
            &[(0, uniform(true)), (10, SAMPLED), (11, blur_out)],
        );
        let pipeline_layout = |label: &str, l: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            })
        };
        let pass_pl = pipeline_layout("ca pass", &pass_layout);
        let guard_pl = pipeline_layout("ca guard", &guard_layout);
        let blur_pl = pipeline_layout("ca blur", &blur_layout);
        Self {
            interpolate_green: pipeline(device, &module, &pass_pl, "interpolate_green"),
            vote: pipeline(device, &module, &pass_pl, "vote"),
            correct: pipeline(device, &module, &pass_pl, "correct"),
            factors: pipeline(device, &module, &guard_pl, "factors"),
            blur_lines: pipeline(device, &module, &blur_pl, "blur_lines"),
            apply_factors: pipeline(device, &module, &guard_pl, "apply_factors"),
            pass_layout,
            guard_layout,
            blur_layout,
        }
    }
}

/// The working textures and buffers for one run on a mosaic.
struct Work {
    width: u32,
    height: u32,
    /// The mosaic as uploaded.
    original: wgpu::Texture,
    /// The passes' results, alternating.
    planes: [wgpu::Texture; 2],
    /// Green at every site, padded by the border.
    green: wgpu::Texture,
    /// The color-shift factors, red and blue, at half size.
    factor: [wgpu::Texture; 2],
    /// The blur's scratch, at half size.
    tmp: wgpu::Texture,
    /// Twelve sums a tile.
    sums: wgpu::Buffer,
    /// A [`TileResample`] a tile.
    resample: wgpu::Buffer,
    /// Tiles across and down.
    tiles: [u32; 2],
}

/// An `R32Float` plane.
pub(crate) fn plane_texture(
    device: &wgpu::Device,
    label: &str,
    w: u32,
    h: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage,
        view_formats: &[],
    })
}

/// A mosaic that takes another's passes: its upload and its two
/// corrected planes, alternating.
pub(crate) struct Follower {
    pub(crate) original: wgpu::Texture,
    pub(crate) planes: [wgpu::Texture; 2],
}

impl Follower {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        use wgpu::TextureUsages as U;
        let plane = |label: &str, usage: wgpu::TextureUsages| {
            plane_texture(device, label, width, height, usage)
        };
        let corrected = U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC;
        Self {
            original: plane("ca follower", U::TEXTURE_BINDING | U::COPY_DST),
            planes: [
                plane("ca follower a", corrected),
                plane("ca follower b", corrected),
            ],
        }
    }
}

impl Work {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let plane = |label: &str, w: u32, h: u32, usage: wgpu::TextureUsages| {
            plane_texture(device, label, w, h, usage)
        };
        use wgpu::TextureUsages as U;
        let (hw, hh) = (width.div_ceil(2), height.div_ceil(2));
        let tiles = [
            reference::origins(width as usize).len() as u32,
            reference::origins(height as usize).len() as u32,
        ];
        let n = u64::from(tiles[0]) * u64::from(tiles[1]);
        let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(4),
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            width,
            height,
            original: plane("ca mosaic", width, height, U::TEXTURE_BINDING | U::COPY_DST),
            planes: [
                plane(
                    "ca corrected a",
                    width,
                    height,
                    U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC,
                ),
                plane(
                    "ca corrected b",
                    width,
                    height,
                    U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC,
                ),
            ],
            green: plane(
                "ca green",
                width + 2 * BORDER,
                height + 2 * BORDER,
                U::STORAGE_BINDING,
            ),
            factor: [
                plane(
                    "ca factor red",
                    hw,
                    hh,
                    U::STORAGE_BINDING | U::TEXTURE_BINDING,
                ),
                plane(
                    "ca factor blue",
                    hw,
                    hh,
                    U::STORAGE_BINDING | U::TEXTURE_BINDING,
                ),
            ],
            tmp: plane(
                "ca blur scratch",
                hw,
                hh,
                U::STORAGE_BINDING | U::TEXTURE_BINDING,
            ),
            sums: buffer(
                "ca sums",
                n * 12 * 4,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            resample: buffer(
                "ca resample",
                n * std::mem::size_of::<TileResample>() as u64,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            ),
            tiles,
        }
    }
}

fn entry(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(v),
    }
}

/// The sum layout the shader writes: `[direction][term][color]`.
fn coefficients_of(sums: &[f32]) -> Coefficients {
    let mut coeff = Coefficients::default();
    for (dir, terms) in coeff.iter_mut().enumerate() {
        for (term, colors) in terms.iter_mut().enumerate() {
            for (color, v) in colors.iter_mut().enumerate() {
                *v = sums[(dir * 3 + term) * 2 + color];
            }
        }
    }
    coeff
}

/// The uniform for a mosaic of `width` by `height` in `tiles`, with
/// the pattern's 2x2 colors and the guard's blur on half size planes.
pub(crate) fn bayer_params(
    width: u32,
    height: u32,
    tiles: [u32; 2],
    pattern: &CfaPattern,
) -> Params {
    let color = |r: usize, c: usize| match pattern.color_at(r, c) {
        CfaColor::Red => 0u32,
        CfaColor::Green => 1,
        _ => 2,
    };
    let half = [width.div_ceil(2), height.div_ceil(2)];
    Params {
        size: [width, height],
        tiles,
        colors: [color(0, 0), color(0, 1), color(1, 0), color(1, 1)],
        ..blur_params(half, reference::SHIFT_BLUR_SIGMA)
    }
}

/// The uniform for the guard's blur of factor planes of `size`: a
/// Gaussian of `sigma` as the reference's three box blurs.
pub(crate) fn blur_params(size: [u32; 2], sigma: f32) -> Params {
    let radius = reference::box_radius(sigma);
    Params {
        half: size,
        radius: radius as u32,
        norm: 1.0 / (2 * radius + 1) as f32,
        ..Default::default()
    }
}

impl Context {
    /// [`greycard_core::develop::ca::correct_ca`] on the GPU: the same
    /// signature and contract, the mosaic uploaded, corrected and read
    /// back. The decisions (which tiles vote, the lens's shift) are the
    /// reference's own functions on the sums read back; see the
    /// module doc for what can differ. An X-Trans mosaic takes
    /// `ca_xtrans.wgsl`'s stages, after the reference's
    /// [`greycard_core::develop::ca_xtrans`].
    pub fn correct_ca(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        options: &CaOptions,
    ) -> Result<(Vec<f32>, CaStats)> {
        if pattern.is_xtrans() {
            return self.correct_ca_xtrans(samples, None, (width, height), pattern, options, None);
        }
        if !reference::is_bayer(pattern) {
            return Err(Error::Unsupported(format!(
                "CA correction needs a 2x2 Bayer pattern, got {pattern}"
            )));
        }
        if samples.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        if width < reference::MIN_SIDE || height < reference::MIN_SIDE {
            return Ok((samples.to_vec(), CaStats::default()));
        }
        let (w, h) = self.ca_fits(width, height)?;
        self.scoped("correcting chromatic aberration", || {
            self.correct_ca_unscoped(samples, None, w, h, pattern, options)
        })
    }

    /// The reference's `fit_ca` on `measured` and `apply_ca` of that
    /// fit to `samples`, on the GPU: each pass is measured and fitted
    /// on the one mosaic and resampled on both, and the color-shift
    /// factors come from the measured one and multiply the other. What
    /// a frame with headroom corrects by, measured on the mosaic it
    /// makes without it. Returns `samples` corrected and the stats of
    /// `measured`.
    pub fn correct_ca_measured_on(
        &self,
        samples: &[f32],
        measured: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        options: &CaOptions,
    ) -> Result<(Vec<f32>, CaStats)> {
        if pattern.is_xtrans() {
            let size = (width, height);
            return self.correct_ca_xtrans(measured, Some(samples), size, pattern, options, None);
        }
        if !reference::is_bayer(pattern) {
            return Err(Error::Unsupported(format!(
                "CA correction needs a 2x2 Bayer pattern, got {pattern}"
            )));
        }
        if samples.len() != width * height || measured.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaics with {} and {} samples",
                samples.len(),
                measured.len()
            )));
        }
        if width < reference::MIN_SIDE || height < reference::MIN_SIDE {
            return Ok((samples.to_vec(), CaStats::default()));
        }
        let (w, h) = self.ca_fits(width, height)?;
        self.scoped("correcting chromatic aberration", || {
            self.correct_ca_unscoped(measured, Some(samples), w, h, pattern, options)
        })
    }

    /// [`Context::correct_ca`], or given `measured`
    /// [`Context::correct_ca_measured_on`], on a mosaic whose `noise` is
    /// known in its own units (the prepare's, `Prepared::noise_model`):
    /// an X-Trans correction takes its guards' floor from it rather than
    /// measure the noise again, as the reference's `fit_ca_knowing`
    /// does. Bayer's reads none.
    #[allow(clippy::too_many_arguments)]
    pub fn correct_ca_knowing(
        &self,
        samples: &[f32],
        measured: Option<&[f32]>,
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        options: &CaOptions,
        noise: Option<&NoiseModel>,
    ) -> Result<(Vec<f32>, CaStats)> {
        let size = (width, height);
        match measured {
            _ if !pattern.is_xtrans() => match measured {
                Some(measured) => {
                    self.correct_ca_measured_on(samples, measured, width, height, pattern, options)
                }
                None => self.correct_ca(samples, width, height, pattern, options),
            },
            Some(measured) => {
                self.correct_ca_xtrans(measured, Some(samples), size, pattern, options, noise)
            }
            None => self.correct_ca_xtrans(samples, None, size, pattern, options, noise),
        }
    }

    /// The reference's `measure_votes` on the GPU: the first pass's
    /// votes, one a tile in row-major order, for a check tile by tile.
    /// On X-Trans, the reference's `ca_xtrans::standin_votes`.
    pub fn ca_votes(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
    ) -> Result<Vec<BlockVote>> {
        if pattern.is_xtrans() {
            return self.ca_votes_xtrans(samples, (width, height), pattern);
        }
        Ok(self
            .ca_coefficients(samples, width, height, pattern)?
            .into_iter()
            .map(reference::vote_of)
            .collect())
    }

    /// The reference's `measure_coefficients` on the GPU: the sums the
    /// first pass's votes are made of, one a tile in row-major order.
    pub fn ca_coefficients(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
    ) -> Result<Vec<Coefficients>> {
        if !reference::is_bayer(pattern) {
            return Err(Error::Unsupported(format!(
                "CA correction needs a 2x2 Bayer pattern, got {pattern}"
            )));
        }
        if samples.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        let (w, h) = self.ca_fits(width, height)?;
        self.scoped("measuring chromatic aberration", || {
            let work = Work::new(&self.device, w, h);
            self.upload_mosaic(&work.original, samples, w, h)?;
            let uniforms = Uniforms::new(&self.device, "ca params", 1);
            let base = self.ca_params(&work, pattern);
            let bind = self.ca_pass_group(&work, &uniforms, &work.original, &work.planes[0]);
            self.measure_sums((w, h), work.tiles, &work.sums, &bind, &uniforms, &base)
        })
    }

    /// [`Context::fits`] for the mosaic and for its green plane, which
    /// is padded by the border on every side.
    pub(crate) fn ca_fits(&self, width: usize, height: usize) -> Result<(u32, u32)> {
        let (w, h) = self.fits(width, height)?;
        self.fits(
            width + 2 * reference::BORDER,
            height + 2 * reference::BORDER,
        )?;
        Ok((w, h))
    }

    /// The uniform every kernel reads: the sizes, the tile grid, the
    /// blur and the pattern's colors.
    fn ca_params(&self, work: &Work, pattern: &CfaPattern) -> Params {
        bayer_params(work.width, work.height, work.tiles, pattern)
    }

    /// The measure and resample kernels' bindings: the mosaic a pass
    /// reads and the plane it writes.
    fn ca_pass_group(
        &self,
        work: &Work,
        uniforms: &Uniforms,
        cur: &wgpu::Texture,
        next: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let planes = [cur, next, &work.green];
        self.pass_group(uniforms, planes, &work.sums, &work.resample)
    }

    /// The measure and resample kernels' bindings: the mosaic a pass
    /// reads, the plane it writes and the padded green; the sums, and
    /// the tiles' resample parameters.
    pub(crate) fn pass_group(
        &self,
        uniforms: &Uniforms,
        [cur, next, green]: [&wgpu::Texture; 3],
        sums: &wgpu::Buffer,
        resample: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let views = [view(cur), view(next), view(green)];
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ca pass"),
            layout: &self.ca.pass_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                entry(2, &views[0]),
                entry(3, &views[1]),
                entry(4, &views[2]),
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: sums.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: resample.as_entire_binding(),
                },
            ],
        })
    }

    /// The green and the tiles' sums on the mosaic `bind` reads, and
    /// the votes from them read back.
    fn measure(
        &self,
        work: &Work,
        bind: &wgpu::BindGroup,
        uniforms: &Uniforms,
        base: &Params,
    ) -> Result<Vec<BlockVote>> {
        let size = (work.width, work.height);
        Ok(self
            .measure_sums(size, work.tiles, &work.sums, bind, uniforms, base)?
            .into_iter()
            .map(reference::vote_of)
            .collect())
    }

    /// The green and the tiles' sums on the `(w, h)` mosaic `bind`
    /// reads, in `tiles`, read back from `sums`.
    pub(crate) fn measure_sums(
        &self,
        (w, h): (u32, u32),
        tiles: [u32; 2],
        sums: &wgpu::Buffer,
        bind: &wgpu::BindGroup,
        uniforms: &Uniforms,
        base: &Params,
    ) -> Result<Vec<Coefficients>> {
        let n_tiles = (tiles[0] * tiles[1]) as usize;
        let mut encoder = self.encoder("ca");
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, bind, &[uniforms.push(&self.queue, base)]);
            pass.set_pipeline(&self.ca.interpolate_green);
            pass.dispatch_workgroups(groups(w + 2 * BORDER, 16), groups(h + 2 * BORDER, 16), 1);
            pass.set_pipeline(&self.ca.vote);
            pass.dispatch_workgroups(tiles[0], tiles[1], 1);
        }
        self.queue.submit(Some(encoder.finish()));
        let sums = self.read_buffer(sums, 0, (n_tiles * 12 * 4) as u64)?;
        let sums: &[f32] = bytemuck::cast_slice(&sums);
        Ok(sums
            .as_chunks::<12>()
            .0
            .iter()
            .map(|s| coefficients_of(s))
            .collect())
    }

    /// The passes on `samples`, and when `follow` is given, each pass's
    /// fit resampled onto it too and the factors multiplying it: the
    /// result is then `follow` corrected.
    fn correct_ca_unscoped(
        &self,
        samples: &[f32],
        follow: Option<&[f32]>,
        w: u32,
        h: u32,
        pattern: &CfaPattern,
        options: &CaOptions,
    ) -> Result<(Vec<f32>, CaStats)> {
        let p = &self.ca;
        let work = &Work::new(&self.device, w, h);
        self.upload_mosaic(&work.original, samples, w, h)?;
        // The follower's upload and its two planes, alternating with
        // the measured mosaic's.
        let follower = follow
            .map(|f| {
                let fw = Follower::new(&self.device, w, h);
                self.upload_mosaic(&fw.original, f, w, h)?;
                Ok::<_, Error>(fw)
            })
            .transpose()?;

        let base = self.ca_params(work, pattern);
        let iterations = options.iterations.max(1);
        // Three slots a pass at most: the measure, the correct, the
        // follower's. Four more after the passes: the factors, the
        // blur's two axes, the apply.
        let uniforms = Uniforms::new(&self.device, "ca params", 4 + 3 * iterations as u64);
        let guard_group = |corrected: &wgpu::Texture| {
            let [r, b] = &work.factor;
            self.guard_group(&uniforms, [&work.original, corrected, r, b])
        };
        let tiles = work.tiles;
        let n_tiles = (tiles[0] * tiles[1]) as usize;

        // The passes: measure on the GPU, decide on the CPU, resample
        // on the GPU; the mosaic alternates between the two planes.
        let mut stats = CaStats::default();
        let mut current: Option<usize> = None;
        for it in 0..iterations {
            let cur = current.map_or(&work.original, |i| &work.planes[i]);
            let next_i = current.map_or(0, |i| 1 - i);
            let bind = self.ca_pass_group(work, &uniforms, cur, &work.planes[next_i]);
            let votes = self.measure(work, &bind, &uniforms, &base)?;
            let fit = match reference::fit_votes(&votes, w as usize, h as usize) {
                Ok(fit) => fit,
                Err(no) => {
                    // A later pass with no fit leaves what the earlier
                    // made, as the reference has it.
                    if it == 0 {
                        stats.blocks = no.blocks();
                    }
                    break;
                }
            };
            let params: Vec<TileResample> = (0..n_tiles)
                .map(|i| {
                    let (tv, th) = (i / tiles[0] as usize, i % tiles[0] as usize);
                    reference::resample_for(fit.shift_at(tv + 1, th + 1)).into()
                })
                .collect();
            self.queue
                .write_buffer(&work.resample, 0, bytemuck::cast_slice(&params));
            // The follower's pass reads its own green, made after the
            // measured mosaic's is done with.
            let follow_bind = follower.as_ref().map(|f| {
                let cur = current.map_or(&f.original, |i| &f.planes[i]);
                self.ca_pass_group(work, &uniforms, cur, &f.planes[next_i])
            });
            let mut encoder = self.encoder("ca");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_bind_group(0, &bind, &[uniforms.push(&self.queue, &base)]);
                pass.set_pipeline(&p.correct);
                pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
                if let Some(follow_bind) = &follow_bind {
                    pass.set_bind_group(0, follow_bind, &[uniforms.push(&self.queue, &base)]);
                    pass.set_pipeline(&p.interpolate_green);
                    pass.dispatch_workgroups(
                        groups(w + 2 * BORDER, 16),
                        groups(h + 2 * BORDER, 16),
                        1,
                    );
                    pass.set_pipeline(&p.correct);
                    pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
                }
            }
            self.queue.submit(Some(encoder.finish()));
            if it == 0 {
                stats.max_shift = fit.max_shift;
            }
            stats.corrected = true;
            stats.blocks = fit.blocks;
            stats.order = fit.order;
            current = Some(next_i);
        }

        let Some(cur_i) = current else {
            // No pass corrected: the mosaic as it came.
            return Ok((follow.unwrap_or(samples).to_vec(), stats));
        };

        if options.avoid_color_shift && stats.corrected {
            // The corrected plane is multiplied in place.
            let bind = guard_group(&work.planes[cur_i]);
            let [hw, hh] = base.half;
            let mut encoder = self.encoder("ca");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_bind_group(0, &bind, &[uniforms.push(&self.queue, &base)]);
                pass.set_pipeline(&p.factors);
                pass.dispatch_workgroups(groups(hw, 16), groups(hh, 16), 1);
                self.blur_factors(&mut pass, &uniforms, &base, &work.factor, &work.tmp);
                // The factors multiply the follower when there is one:
                // the measured mosaic's corrected plane is not read back.
                let follow_guard = follower.as_ref().map(|f| guard_group(&f.planes[cur_i]));
                let apply = follow_guard.as_ref().unwrap_or(&bind);
                pass.set_bind_group(0, apply, &[uniforms.push(&self.queue, &base)]);
                pass.set_pipeline(&p.apply_factors);
                pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
            }
            self.queue.submit(Some(encoder.finish()));
        }

        let out = follower
            .as_ref()
            .map_or(&work.planes[cur_i], |f| &f.planes[cur_i]);
        Ok((self.read_plane(out, (0, 0), (w, h))?, stats))
    }

    /// The guard's bindings: the upload, the corrected plane it
    /// multiplies in place, and the two color-shift factor planes.
    pub(crate) fn guard_group(
        &self,
        uniforms: &Uniforms,
        [original, corrected, factor_r, factor_b]: [&wgpu::Texture; 4],
    ) -> wgpu::BindGroup {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let views = [
            view(original),
            view(corrected),
            view(factor_r),
            view(factor_b),
        ];
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ca guard"),
            layout: &self.ca.guard_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                entry(1, &views[0]),
                entry(3, &views[1]),
                entry(5, &views[2]),
                entry(6, &views[3]),
            ],
        })
    }

    /// The guard's blur of both `factors` planes, `base.half` in size,
    /// through the scratch plane `tmp`: three passes along the rows,
    /// then three down the columns, the reference's order: plane to
    /// scratch, scratch to plane, plane to scratch, and again with the
    /// axes swapped, ending in the plane. Two uniform slots.
    pub(crate) fn blur_factors(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        uniforms: &Uniforms,
        base: &Params,
        factors: &[wgpu::Texture; 2],
        tmp: &wgpu::Texture,
    ) {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let blur_group = |src: &wgpu::Texture, dst: &wgpu::Texture| {
            let views = [view(src), view(dst)];
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ca blur"),
                layout: &self.ca.blur_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.binding(),
                    },
                    entry(10, &views[0]),
                    entry(11, &views[1]),
                ],
            })
        };
        let [hw, hh] = base.half;
        pass.set_pipeline(&self.ca.blur_lines);
        let axis_slots = [
            uniforms.push(&self.queue, &Params { axis: 0, ..*base }),
            uniforms.push(&self.queue, &Params { axis: 1, ..*base }),
        ];
        for factor in factors {
            let ways = [blur_group(factor, tmp), blur_group(tmp, factor)];
            for (axis, from_tmp) in [(0, 0), (0, 1), (0, 0), (1, 1), (1, 0), (1, 1)] {
                let lines = if axis == 0 { hh } else { hw };
                pass.set_bind_group(0, &ways[from_tmp], &[axis_slots[axis]]);
                pass.dispatch_workgroups(groups(lines, 64), 1, 1);
            }
        }
    }

    /// The mosaic into its texture, a band of rows at a time through
    /// two staging buffers in turn (the note
    /// §831).
    pub(crate) fn upload_mosaic(
        &self,
        texture: &wgpu::Texture,
        samples: &[f32],
        w: u32,
        h: u32,
    ) -> Result<()> {
        self.upload_mosaic_rows(texture, samples, w, 0, h as usize)
    }

    /// Rows `from..to` of the mosaic into its texture, as
    /// [`Context::upload_mosaic`] uploads the whole of it.
    pub(crate) fn upload_mosaic_rows(
        &self,
        texture: &wgpu::Texture,
        samples: &[f32],
        w: u32,
        from: usize,
        to: usize,
    ) -> Result<()> {
        let width = w as usize;
        let region = crate::transfer::Region::rows(w, from as u32, (to - from) as u32, 1, 4);
        self.write_region(
            texture,
            region,
            &samples[from * width..to * width],
            width,
            |row, out| {
                out.copy_from_slice(bytemuck::cast_slice(row));
            },
        )
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = &super::source();
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("ca.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("ca.wgsl: {e:?}"));
    }

    /// The uniform and the per-tile struct sit where the WGSL puts
    /// them.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::{Params, TileResample};
        use std::mem::{offset_of, size_of};
        let module = naga::front::wgsl::parse_str(&super::source()).unwrap();
        let laid_out = |name: &str, size: usize, fields: &[(&str, usize)]| {
            let (_, ty) = module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("ca.wgsl has no {name}"));
            let naga::TypeInner::Struct { members, span } = &ty.inner else {
                panic!("{name} is not a struct");
            };
            assert_eq!(*span as usize, size, "{name}");
            for &(field, offset) in fields {
                let member = members
                    .iter()
                    .find(|m| m.name.as_deref() == Some(field))
                    .unwrap_or_else(|| panic!("{name}.{field}"));
                assert_eq!(member.offset as usize, offset, "{name}.{field}");
            }
        };
        laid_out(
            "Params",
            size_of::<Params>(),
            &[
                ("size", offset_of!(Params, size)),
                ("half", offset_of!(Params, half)),
                ("tiles", offset_of!(Params, tiles)),
                ("radius", offset_of!(Params, radius)),
                ("norm", offset_of!(Params, norm)),
                ("colors", offset_of!(Params, colors)),
                ("axis", offset_of!(Params, axis)),
            ],
        );
        laid_out(
            "TileResample",
            size_of::<TileResample>(),
            &[
                ("vfloor", offset_of!(TileResample, vfloor)),
                ("vceil", offset_of!(TileResample, vceil)),
                ("hfloor", offset_of!(TileResample, hfloor)),
                ("hceil", offset_of!(TileResample, hceil)),
                ("vfrac", offset_of!(TileResample, vfrac)),
                ("hfrac", offset_of!(TileResample, hfrac)),
                ("dir_v", offset_of!(TileResample, dir_v)),
                ("dir_h", offset_of!(TileResample, dir_h)),
            ],
        );
    }

    /// The sums come back in the shader's order.
    #[test]
    fn the_sums_are_read_in_the_shaders_order() {
        let sums: Vec<f32> = (0..12).map(|i| i as f32).collect();
        let c = super::coefficients_of(&sums);
        assert_eq!(c[0][0][0], 0.0);
        assert_eq!(c[0][0][1], 1.0);
        assert_eq!(c[0][1][0], 2.0);
        assert_eq!(c[0][2][1], 5.0);
        assert_eq!(c[1][0][0], 6.0);
        assert_eq!(c[1][2][1], 11.0);
    }
}
