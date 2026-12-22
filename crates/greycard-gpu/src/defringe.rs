//! The defringe on the GPU: `greycard_core::develop::defringe`, after
//! RawTherapee's `PF_correct_RT` in `rtengine/PF_correct_RT.cc`,
//! copyright 2008-2010 Emil Martinec, optimized by Ingo Weyrich,
//! GPL-3.0-or-later. The same chroma, blur, threshold, hue windows and
//! weighted average as the reference, in `defringe.wgsl`.
//!
//! A run is two passes and a sum between them. The first works out each
//! pixel's squared chroma deviation and sums them a workgroup; those
//! sums are read back (700 KB at 45 MP) and added here in double, in
//! order, for the frame's mean, which sets the threshold. The second
//! goes a band of rows of about 64 MB at a time: it makes the band's
//! deviations and windows' weights again, with the averaging window's
//! reach of rows above and below, into two planes the band's size,
//! replaces the chroma of what clears the threshold, and sums the stats
//! a workgroup; each band is read back while the next is drawn, as the
//! lens correction's are. A pixel's deviation is the same whichever
//! pass or band makes it: its tile reads the frame, edges clamped.
//! Each pass is split into submissions the caller's budget holds
//! ([`Pace`]), so the window's frames run between them.
//!
//! The run holds the input, 12 bytes a pixel (540 MB at 45 MP), and
//! what a band takes whatever the frame's size: three buffers of 64 MB
//! (the band and the two staging buffers it is read back through) and
//! the band's planes, about 35 MB more; nothing is kept after it. The
//! planes of the frame, 8 bytes a pixel, were the run's largest part
//! after its input; making the deviations twice is the cost of not
//! holding them. The two agree with the reference to rounding, but the
//! threshold is a cut: a pixel whose deviation sits within rounding of
//! it can land on the other side here, and so can its hue at a window's
//! edge. The tests bound both.

use greycard_core::color::{LAB_TO_LMS, LMS_TO_LAB, Matrix3, Oklab};
use greycard_core::develop::defringe::{DefringeOptions, DefringeStats, HueWindow, unmoved};
use greycard_core::develop::dual::blur_kernel;
use greycard_core::image::WorkingImage;
use rayon::prelude::*;
use std::time::{Duration, Instant};

use crate::plumbing::{
    PICTURE, PICTURE_OUT, STORAGE_BUFFER, Uniforms, groups, layout_at, pipeline, storage_texture,
    texture_bytes, uniform,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    y0: u32,
    taps: u32,
    reach: u32,
    threshold: f32,
    mean: f32,
    groups_x: u32,
    kernel: [[f32; 4]; 4],
    purple: [f32; 4],
    green: [f32; 4],
    plane_y0: u32,
    flags: u32,
    band_y0: u32,
    pad: u32,
}

const _: () = assert!(std::mem::size_of::<Params>() == 144);

/// What `deviation` writes: the band's planes, the workgroups' sums of
/// the deviations, and in the sums' place their counts of the pixels
/// the apply will replace.
const STORE: u32 = 1;
const SUMS: u32 = 2;
const COUNT: u32 = 4;

/// Oklab's four matrices as the shader reads them, rows padded to four.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Color {
    to_lms: [[f32; 4]; 3],
    from_lms: [[f32; 4]; 3],
    lms_to_lab: [[f32; 4]; 3],
    lab_to_lms: [[f32; 4]; 3],
}

impl Color {
    fn new() -> Self {
        let rows = |m: Matrix3| m.map(|r| [r[0], r[1], r[2], 0.0]);
        let ok = Oklab::for_working_space();
        Self {
            to_lms: rows(ok.to_lms),
            from_lms: rows(ok.from_lms),
            lms_to_lab: rows(LMS_TO_LAB),
            lab_to_lms: rows(LAB_TO_LMS),
        }
    }
}

/// The shader's tile, and the workgroup's side.
const TILE: u32 = 16;
/// The most taps past the center the shader's tile holds: the blur at
/// the slider's widest radius, 5, on a frame of one pixel a photosite.
/// A merge's widest is more ([`Context::defringe`] declines it).
const MAX_TAPS: usize = 15;
/// The widest averaging window's half-width the apply's tile holds:
/// the window at the slider's widest radius, on a frame of one pixel a
/// photosite.
const MAX_REACH: usize = 11;

/// The op's pipelines, built once per device, on the first run
/// (`Context::defringe_pipelines`).
pub(crate) struct Pipelines {
    deviation_layout: wgpu::BindGroupLayout,
    apply_layout: wgpu::BindGroupLayout,
    deviation: wgpu::ComputePipeline,
    apply: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("defringe"),
            source: wgpu::ShaderSource::Wgsl(include_str!("defringe.wgsl").into()),
        });
        let deviation_layout = layout_at(
            device,
            "defringe deviation",
            &[
                (0, uniform(true)),
                (1, uniform(false)),
                (2, PICTURE),
                (3, PICTURE_OUT),
                (4, STORAGE_BUFFER),
            ],
        );
        let apply_layout = layout_at(
            device,
            "defringe apply",
            &[
                (0, uniform(true)),
                (1, uniform(false)),
                (2, PICTURE),
                (4, STORAGE_BUFFER),
                (5, PICTURE),
                (
                    6,
                    storage_texture(
                        wgpu::TextureFormat::Rgba32Float,
                        wgpu::StorageTextureAccess::WriteOnly,
                    ),
                ),
            ],
        );
        let pipeline_layout = |label: &str, l: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            })
        };
        let deviation_pl = pipeline_layout("defringe deviation", &deviation_layout);
        let apply_pl = pipeline_layout("defringe apply", &apply_layout);
        Self {
            deviation: pipeline(device, &module, &deviation_pl, "deviation"),
            apply: pipeline(device, &module, &apply_pl, "apply"),
            deviation_layout,
            apply_layout,
        }
    }
}

/// The bytes a band of output is drawn in, about.
const BAND_BYTES: u32 = 64 << 20;

/// The two kernels, as [`Pace`] times them.
const DEVIATION: usize = 0;
const APPLY: usize = 1;

/// How a run's dispatches are split into submissions, each held to
/// `budget` at the rate the run last measured for its kernel, as the
/// sharpen's iterations are ([`crate::SUBMIT_BUDGET`]). A submission is
/// whole rows of tiles, its cost counted in units: a pixel each, and
/// for the apply a pixel it replaces the window's taps more, since a
/// replaced pixel reads every one of them and a kept one reads itself.
/// The first of each kernel is a probe of one row of tiles, and none
/// is more than twice the units of the last one timed. Between them the
/// caller is asked whether to give way, as the sharpen asks.
struct Pace<'a> {
    budget: Duration,
    give_way: &'a dyn Fn() -> bool,
    /// Seconds a unit, and the units of the submission that said so.
    rate: [Option<(f64, f64)>; 2],
    submits: u32,
    longest: Duration,
}

impl<'a> Pace<'a> {
    fn new((budget, give_way): (Duration, &'a dyn Fn() -> bool)) -> Self {
        Self {
            budget,
            give_way,
            rate: [None; 2],
            submits: 0,
            longest: Duration::ZERO,
        }
    }

    /// The units a submission of `kernel` may hold, once it has a rate.
    fn cap(&self, kernel: usize) -> Option<f64> {
        self.rate[kernel].map(|(rate, last)| {
            (self.budget.as_secs_f64() / rate.max(f64::MIN_POSITIVE)).min(2.0 * last)
        })
    }

    /// How many of the rows of tiles ahead, whose units are `costs`,
    /// the next submission of `kernel` works: as many as its cap holds,
    /// and at least one.
    fn tiles(&self, kernel: usize, costs: &[f64]) -> usize {
        let Some(cap) = self.cap(kernel) else {
            return 1;
        };
        let mut sum = 0.0;
        let n = costs
            .iter()
            .take_while(|&&c| {
                sum += c;
                sum <= cap
            })
            .count();
        n.max(1)
    }

    /// A submission of `kernel` of `units` took `took`. A short one,
    /// under half what the rate allowed (the end of a band), says more
    /// of its fixed costs than of its units and moves no rate.
    fn took(&mut self, kernel: usize, units: f64, took: Duration) {
        self.submits += 1;
        self.longest = self.longest.max(took);
        if self.cap(kernel).is_none_or(|cap| 2.0 * units >= cap) {
            self.rate[kernel] = Some((took.as_secs_f64() / units.max(1.0), units));
        }
    }
}

/// What a run held on the device at once and how it was split: for
/// the tests.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DefringeRun {
    pub held: u64,
    pub submits: u32,
    pub longest: Duration,
}

impl Context {
    /// [`greycard_core::develop::defringe::defringe`] on the GPU: the
    /// picture uploaded, defringed and read back, with the reference's
    /// stats, each submission held to [`crate::SUBMIT_BUDGET`]. A
    /// picture wider or taller than the device takes is
    /// [`Error::Unsupported`]; a device error is [`Error::Gpu`].
    pub fn defringe(
        &self,
        image: &WorkingImage,
        options: &DefringeOptions,
    ) -> Result<(WorkingImage, DefringeStats)> {
        self.defringe_within(image, options, (crate::SUBMIT_BUDGET, &|| false))
    }

    /// [`Context::defringe`], each submission held to `budget`: the
    /// walk's, so a run the window's frames wait behind is split as the
    /// sharpen's is; and between them, where `give_way` says so,
    /// [`Error::GaveWay`], the picture left as it was.
    pub fn defringe_within(
        &self,
        image: &WorkingImage,
        options: &DefringeOptions,
        pace: (Duration, &dyn Fn() -> bool),
    ) -> Result<(WorkingImage, DefringeStats)> {
        self.defringe_run(image, options, None, pace)
            .map(|(out, stats, _)| (out, stats))
    }

    /// [`Context::defringe_within`] drawn `band_rows` rows at a time
    /// (rounded up to a whole tile) rather than about 64 MB, with what
    /// it held and how many submissions it made: for the tests, which
    /// check that the bands and the submissions meet without a seam and
    /// that no working plane is the frame's size.
    #[doc(hidden)]
    pub fn defringe_run(
        &self,
        image: &WorkingImage,
        options: &DefringeOptions,
        band_rows: Option<u32>,
        pace: (Duration, &dyn Fn() -> bool),
    ) -> Result<(WorkingImage, DefringeStats, DefringeRun)> {
        let (w, h) = self.fits(image.width, image.height)?;
        if !options.fits(image.width, image.height) || !options.acts() {
            return Ok((image.clone(), unmoved(options), DefringeRun::default()));
        }
        let mut run = DefringeRun::default();
        let mut pace = Pace::new(pace);
        let ran = self.scoped("defringing", || {
            self.defringe_unscoped(image, options, (w, h), band_rows, &mut pace, &mut run.held)
        })?;
        run.submits = pace.submits;
        run.longest = pace.longest;
        log::debug!(
            "the defringe in {} submissions, the longest {:.0} ms",
            pace.submits,
            pace.longest.as_secs_f64() * 1e3
        );
        match ran {
            Some((data, stats)) => {
                let out = WorkingImage::from_data(image.width, image.height, data)
                    .map_err(|e| Error::ReadBack(e.to_string()))?;
                Ok((out, stats, run))
            }
            None => Ok((image.clone(), unmoved(options), run)),
        }
    }

    /// The run, or `None` where the frame has no chroma deviation to
    /// measure against, which the reference leaves as it is; `held`
    /// says the bytes it made on the device.
    fn defringe_unscoped(
        &self,
        image: &WorkingImage,
        options: &DefringeOptions,
        (w, h): (u32, u32),
        band_rows: Option<u32>,
        pace: &mut Pace<'_>,
        held: &mut u64,
    ) -> Result<Option<(Vec<f32>, DefringeStats)>> {
        let sigma = options.sigma();
        let reach = options.window();
        let taps = blur_kernel(sigma);
        // A merge's radius is in the sensor's pixels (§796), so its
        // widest blur reaches past the tile; the walk runs that one on
        // the CPU, before anything is sent up.
        if taps.len() > MAX_TAPS + 1 || reach > MAX_REACH {
            return Err(Error::Unsupported(format!(
                "a defringe radius of {sigma} pixels, a blur or window wider than the tile"
            )));
        }
        let pipelines = self.defringe_pipelines()?;
        let mut kernel = [[0f32; 4]; 4];
        for (i, k) in taps.iter().enumerate() {
            kernel[i / 4][i % 4] = *k;
        }
        let window = |hw: &HueWindow| [hw.center, hw.width, hw.amount, 0.0];
        let (gx, gy) = (groups(w, TILE), groups(h, TILE));
        let params = Params {
            size: [w, h],
            taps: (taps.len() - 1) as u32,
            reach: reach as u32,
            groups_x: gx,
            kernel,
            purple: window(&options.purple),
            green: window(&options.green),
            ..Default::default()
        };

        let input = self.upload_unscoped(image, w, h)?;
        let row = (w * 16).div_ceil(256) * 256;
        let band = band_rows
            .unwrap_or(BAND_BYTES / row)
            .clamp(1, h)
            .next_multiple_of(TILE);
        let bands = h.div_ceil(band);
        // The rows of planes a band's window reads above and below it,
        // a whole tile's worth so the planes start on a tile's row.
        let halo = (reach as u32 - 1).next_multiple_of(TILE);
        // The taps a replaced pixel reads, its whole window.
        let taps_read = f64::from(2 * reach as u32 - 1).powi(2);
        let plane_rows = (band + 2 * halo).min(h);
        // A slot a submission: each is a row of tiles or more but a
        // band's last, so the first pass makes at most a slot a row of
        // tiles, and each band one for each of its own and its planes'
        // rows of tiles and one more for each kernel's last.
        let slots = 3 * groups(h, TILE) + bands * (2 * halo / TILE + 2);
        let uniforms = Uniforms::new(&self.device, "defringe params", u64::from(slots));
        let color = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("defringe color"),
            size: std::mem::size_of::<Color>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&color, 0, bytemuck::bytes_of(&Color::new()));
        let planes = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("defringe deviation and weight"),
            size: wgpu::Extent3d {
                width: w,
                height: plane_rows,
                depth_or_array_layers: 2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let sums = |label: &str, per: u64| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(gx) * u64::from(gy) * per * 4,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        };
        let deviation_sums = sums("defringe deviation sums", 1);
        let apply_sums = sums("defringe stats sums", 4);
        *held = texture_bytes(&input.texture)
            + texture_bytes(&planes)
            + uniforms.buffer.size()
            + color.size()
            + deviation_sums.size()
            + apply_sums.size();
        let array_view = |t: &wgpu::Texture| {
            t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        let src_view = array_view(&input.texture);
        let planes_view = array_view(&planes);

        // The deviations' sums, a band at a time.
        let dev_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("defringe deviation"),
            layout: &pipelines.deviation_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: color.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&planes_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: deviation_sums.as_entire_binding(),
                },
            ],
        });
        // The deviations of `rows` rows from `y0`, into the planes from
        // row `top` where `flags` has them stored.
        let deviation =
            |encoder: &mut wgpu::CommandEncoder, base: &Params, y0, rows, top, flags| {
                let slot = uniforms.push(
                    &self.queue,
                    &Params {
                        y0,
                        plane_y0: top,
                        flags,
                        ..*base
                    },
                );
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipelines.deviation);
                pass.set_bind_group(0, &dev_bind, &[slot]);
                pass.dispatch_workgroups(gx, groups(rows, TILE), 1);
            };
        // A submission timed: sent, waited for, and its time given to
        // the pace.
        let timed = |pace: &mut Pace, kernel: usize, encoder: wgpu::CommandEncoder, units| {
            let started = Instant::now();
            self.queue.submit(Some(encoder.finish()));
            self.wait()?;
            pace.took(kernel, units, started.elapsed());
            if (pace.give_way)() {
                return Err(Error::GaveWay);
            }
            Ok::<_, Error>(())
        };
        // The deviations' units: a pixel each, by rows of tiles from
        // row `y0` to `y1`.
        let pixels = |y0: u32, y1: u32| -> Vec<f64> {
            (y0..y1)
                .step_by(TILE as usize)
                .map(|y| f64::from(w) * f64::from(TILE.min(y1 - y)))
                .collect()
        };
        // The deviations of rows `y0..y1` in submissions the pace sizes,
        // into the planes from row `top` where `flags` stores them.
        let deviations =
            |pace: &mut Pace, base: &Params, y0: u32, y1: u32, top: u32, flags: u32| {
                let costs = pixels(y0, y1);
                let mut t = 0;
                while t < costs.len() {
                    let n = pace.tiles(DEVIATION, &costs[t..]);
                    let y = y0 + t as u32 * TILE;
                    let rows = (n as u32 * TILE).min(y1 - y);
                    let mut encoder = self.encoder("defringe deviation");
                    deviation(&mut encoder, base, y, rows, top, flags);
                    timed(pace, DEVIATION, encoder, costs[t..t + n].iter().sum())?;
                    t += n;
                }
                Ok::<_, Error>(())
            };
        deviations(pace, &params, 0, h, 0, SUMS)?;
        // The frame's mean deviation, the workgroups' sums added in
        // double in order, as the reference adds its own.
        let n = f64::from(w) * f64::from(h);
        let bytes = self.read_buffer(&deviation_sums, 0, deviation_sums.size())?;
        let total: f64 = bytemuck::cast_slice::<u8, f32>(&bytes)
            .iter()
            .map(|&v| f64::from(v))
            .sum();
        let mean = (total / n) as f32;
        if mean <= 0.0 || !mean.is_finite() {
            return Ok(None);
        }
        let threshold = options.threshold_for(mean);
        let params = Params {
            threshold,
            mean,
            ..params
        };

        // The replacement, a band of rows at a time: its planes made
        // again, then the band drawn into a texture read back while the
        // next is drawn.
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("defringe band"),
            size: wgpu::Extent3d {
                width: w,
                height: band.min(h),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dst_view = target.create_view(&Default::default());
        let apply_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("defringe apply"),
            layout: &pipelines.apply_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: color.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: apply_sums.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&planes_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&dst_view),
                },
            ],
        });
        let band_height = band.min(h);
        *held += texture_bytes(&target);
        // Two staging buffers, so a band is drawn and copied while the
        // one before it is unpacked.
        let staging: [wgpu::Buffer; 2] = std::array::from_fn(|_| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("defringe read back"),
                size: u64::from(row) * u64::from(band_height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        *held += staging.iter().map(wgpu::Buffer::size).sum::<u64>();
        let width = w as usize;
        let mut out = vec![0f32; width * h as usize * 3];
        // A band's planes and its apply, each in submissions the pace
        // holds to the budget, all but the last waited for; the last
        // carries the copy out, and is timed when its rows land.
        let submit = |i: u32, pace: &mut Pace| {
            let y0 = i * band;
            let rows = band.min(h - y0);
            let (top, bottom) = (y0.saturating_sub(halo), (y0 + rows + halo).min(h));
            deviations(pace, &params, top, bottom, top, STORE | COUNT)?;
            // The apply's units by rows of tiles: its pixels, and the
            // window's taps for each it replaces, counted by the planes'
            // pass in the sums' place.
            let (t0, t1) = (y0 / TILE, (y0 + rows).div_ceil(TILE));
            let bytes = self.read_buffer(
                &deviation_sums,
                u64::from(t0 * gx) * 4,
                u64::from((t1 - t0) * gx) * 4,
            )?;
            let costs: Vec<f64> = bytemuck::cast_slice::<u8, f32>(&bytes)
                .chunks(gx as usize)
                .zip(pixels(y0, y0 + rows))
                .map(|(counts, px)| {
                    let replaced: f64 = counts.iter().map(|&c| f64::from(c)).sum();
                    px + replaced * taps_read
                })
                .collect();
            let mut t = 0;
            let (mut encoder, last) = loop {
                let k = pace.tiles(APPLY, &costs[t..]);
                let y = y0 + t as u32 * TILE;
                let n = (k as u32 * TILE).min(y0 + rows - y);
                let units: f64 = costs[t..t + k].iter().sum();
                let slot = uniforms.push(
                    &self.queue,
                    &Params {
                        y0: y,
                        plane_y0: top,
                        band_y0: y0,
                        ..params
                    },
                );
                let mut encoder = self.encoder("defringe apply");
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&pipelines.apply);
                    pass.set_bind_group(0, &apply_bind, &[slot]);
                    pass.dispatch_workgroups(gx, groups(n, TILE), 1);
                }
                if y + n == y0 + rows {
                    break (encoder, units);
                }
                timed(pace, APPLY, encoder, units)?;
                t += k;
            };
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &target,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging[i as usize % 2],
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(rows),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            let started = Instant::now();
            self.queue.submit(Some(encoder.finish()));
            let (tx, rx) = std::sync::mpsc::channel();
            staging[i as usize % 2]
                .slice(..u64::from(row) * u64::from(rows))
                .map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
            Ok::<_, Error>((rx, started, last))
        };
        let mut pending = submit(0, pace)?;
        for i in 0..bands {
            self.wait()?;
            // The band's last submission, timed to its landing: with
            // the unpacking of the band before it, when that is the
            // longer, which only reads the rate slow.
            let (landed, started, last) = &pending;
            pace.took(APPLY, *last, started.elapsed());
            if (pace.give_way)() {
                return Err(Error::GaveWay);
            }
            let y0 = (i * band) as usize;
            let rows = band.min(h - i * band) as usize;
            let buffer = &staging[i as usize % 2];
            let slice = buffer.slice(..u64::from(row) * rows as u64);
            self.landed(landed, slice)?
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            let next = if i + 1 < bands {
                Some(submit(i + 1, pace)?)
            } else {
                None
            };
            let data = slice
                .get_mapped_range()
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            out[y0 * width * 3..(y0 + rows) * width * 3]
                .par_chunks_mut(width * 3)
                .zip(data.par_chunks(row as usize))
                .for_each(|(dst, src)| {
                    let src: &[f32] = bytemuck::cast_slice(&src[..width * 16]);
                    for (o, px) in dst
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        *o = [px[0], px[1], px[2]];
                    }
                });
            drop(data);
            buffer.unmap();
            if let Some(next) = next {
                pending = next;
            }
        }

        // The stats, the workgroups' sums added in double in order.
        let bytes = self.read_buffer(&apply_sums, 0, apply_sums.size())?;
        let (over, moved, before, after) = bytemuck::cast_slice::<u8, f32>(&bytes)
            .as_chunks::<4>()
            .0
            .iter()
            .fold((0f64, 0f64, 0f64, 0f64), |t, s| {
                (
                    t.0 + f64::from(s[0]),
                    t.1 + f64::from(s[1]),
                    t.2 + f64::from(s[2]),
                    t.3 + f64::from(s[3]),
                )
            });
        let mean_of = |total: f64| {
            if moved == 0.0 {
                0.0
            } else {
                (total / moved) as f32
            }
        };
        let stats = DefringeStats {
            radius: sigma,
            fraction: (moved / n) as f32,
            over_threshold: (over / n) as f32,
            mean_deviation: mean,
            threshold,
            window: reach,
            chroma_before: mean_of(before),
            chroma_after: mean_of(after),
        };
        Ok(Some((out, stats)))
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("defringe.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("defringe.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("defringe.wgsl: {e:?}"));
    }

    /// The uniforms sit where the WGSL puts them.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::{Color, Params};
        use std::mem::{offset_of, size_of};
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, y0), 8);
        assert_eq!(offset_of!(Params, taps), 12);
        assert_eq!(offset_of!(Params, reach), 16);
        assert_eq!(offset_of!(Params, threshold), 20);
        assert_eq!(offset_of!(Params, mean), 24);
        assert_eq!(offset_of!(Params, groups_x), 28);
        assert_eq!(offset_of!(Params, kernel), 32);
        assert_eq!(offset_of!(Params, purple), 96);
        assert_eq!(offset_of!(Params, green), 112);
        assert_eq!(offset_of!(Params, plane_y0), 128);
        assert_eq!(offset_of!(Params, flags), 132);
        assert_eq!(offset_of!(Params, band_y0), 136);
        assert_eq!(size_of::<Color>(), 192);
        assert_eq!(offset_of!(Color, from_lms), 48);
        assert_eq!(offset_of!(Color, lms_to_lab), 96);
        assert_eq!(offset_of!(Color, lab_to_lms), 144);
    }

    /// The widest radius's blur fits the shader's tile.
    #[test]
    fn the_widest_blur_fits_the_tile() {
        use greycard_core::develop::defringe::MAX_RADIUS;
        let taps = greycard_core::develop::dual::blur_kernel(MAX_RADIUS).len();
        assert_eq!(taps, super::MAX_TAPS + 1);
    }

    /// The widest radius's averaging window fits the apply's tile, and
    /// the shader's tile is the size of that window around a tile.
    #[test]
    fn the_widest_window_fits_the_apply_tile() {
        use greycard_core::develop::defringe::{DefringeOptions, MAX_RADIUS};
        let options = DefringeOptions {
            radius: MAX_RADIUS,
            ..Default::default()
        };
        assert_eq!(options.window(), super::MAX_REACH);
        let side = super::TILE as usize + 2 * (super::MAX_REACH - 1);
        let source = include_str!("defringe.wgsl");
        assert!(source.contains(&format!("const MAX_REACH: u32 = {}u;", super::MAX_REACH)));
        assert!(source.contains(&format!("near_a: array<f32, {}>", side * side)));
    }
}
