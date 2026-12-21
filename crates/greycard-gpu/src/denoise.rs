//! The profiled denoise on the GPU: `greycard_core::develop::denoise`
//! and its non-local means, `greycard_core::develop::nlm`, ported from
//! darktable's `src/iop/denoiseprofile.c`, `src/common/eaw.c` and
//! `src/common/nlmeans_core.c` (copyright 2011-2024 darktable
//! developers: the wavelet path by Johannes Hanika, the profiled
//! transform and the patch scattering by Rawfiner, the sliding patch
//! comparison by Ralph Giles; GPL-3.0-or-later). The kernels are in
//! `denoise.wgsl`; what they run, every setting and threshold, is the
//! reference's own [`Plan`], resolved on the CPU from the same values.
//!
//! A run holds one picture the frame's size, the means' answer in luma
//! and chroma, which the pyramid's levels and the wavelets read, and
//! besides it bands of rows within [`BAND_BYTES`] ([`Layout`]). The
//! frame goes up a band at a time; the means transform as they load,
//! and write that picture or, alone, the answer, read back a band at a
//! time; the pyramid's levels make the variance grids a scale at a
//! time; and the wavelets run a band of rows at a time, each scale
//! blurring one band's picture into another over the band's rows and
//! the reach of the scales after it, and adding its shrunk detail to
//! the band's sums, until the last kernel sums, rotates back, and
//! leaves the stabilized space. Every value a band keeps is worked from
//! the frame's rows alone, so the bands are the whole frame's run to
//! the bit.
//!
//! The answer is the reference's to rounding. Where the reference sums
//! a patch with running sums, adds a tile's variance in double, and
//! takes its weights in its own order, these sum directly in single
//! precision, so a weight can differ in its last bits; the tests bound
//! the difference.

use greycard_core::develop::denoise::{DenoiseOptions, DenoiseStats, Plan, VARIANCE_TILE};
use greycard_core::develop::noise::{MID_GREY, NoiseModel};

use crate::plumbing::{
    PICTURE, PICTURE_OUT, STORAGE_BUFFER, STORAGE_BUFFER_READ, Uniforms, groups, layout_at,
    picture_texture, picture_view, pipeline,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    mode: u32,
    mult: u32,
    vst_a: [f32; 4],
    vst_s0: [f32; 4],
    gain: [f32; 4],
    noise: f32,
    floor: f32,
    inv_sigma2: f32,
    norm: f32,
    center: f32,
    search: u32,
    radius: u32,
    tile: u32,
    tiles: [u32; 2],
    grid_base: u32,
    first: u32,
    /// The frame's rows the dispatch works, from the first to before
    /// the second.
    rows: [u32; 2],
    /// The frame's row the picture read begins at, and the picture
    /// written.
    src_y0: u32,
    dst_y0: u32,
    /// The frame's rows the sums hold, the first their first.
    acc_rows: [u32; 2],
    /// Up to the vec4 after it, which WGSL aligns to 16 bytes.
    pad: [u32; 2],
    /// The share of the model's variance each channel kept through
    /// the demosaic ([`greycard_core::develop::denoise::Vst::kept`]).
    vst_k: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<Params>() == 160);

/// The means' tile, and the reach either side of it the shader holds:
/// the search radius and the patch radius together.
const MEANS_TILE: u32 = 16;
const HALO: usize = 8;
/// The squared differences' map of an offset pair: the tile and the
/// tile moved back by the offset, with their patch margin.
const DMAP: usize = 1024;
/// The other kernels' workgroup side.
const SIDE: u32 = 16;
/// The most submissions a pass is cut into under a budget shorter than
/// [`crate::SUBMIT_BUDGET`]: on a device too slow for a row of
/// workgroups in it, the submissions grow taller instead, as the
/// sharpen's plane passes do.
const MOST_SUBMITS: u32 = 64;

/// The kernels a run paces, each by a rate of its own.
#[derive(Clone, Copy)]
enum Kind {
    Means,
    Stabilize,
    Pyramid,
    Atrous,
    Finish,
}

/// What a context has learned of its denoise's speed.
#[derive(Default)]
pub(crate) struct Pace {
    /// Seconds a unit of each kernel's work (a pixel, or a pixel's
    /// offset for the means), as a run under the full budget last
    /// measured it: the next run's submissions are sized from it.
    rate: std::sync::Mutex<[Option<f64>; 5]>,
    /// Rows a submission, where not zero: for the tests
    /// ([`Context::denoise_rows_a_submission`]).
    rows: std::sync::atomic::AtomicU32,
    /// The last run's submissions of its passes.
    submits: std::sync::atomic::AtomicU32,
}

/// The rows of a pass of `total` rows, each `per_row` units of work,
/// that its next submission takes: as many as `budget` holds at `rate`
/// seconds a unit, at most twice the `last` submission's (a rate read
/// fast cannot oversize it by more than that), whole rows of
/// workgroups `step` tall, and never none. With no rate yet, a row of
/// workgroups, timed for the next. Under a background budget no fewer
/// than [`MOST_SUBMITS`] allows.
fn rows_a_submission(
    rate: Option<f64>,
    last: Option<u32>,
    budget: std::time::Duration,
    background: bool,
    per_row: f64,
    total: u32,
    step: u32,
) -> u32 {
    let rows = match rate {
        None => step,
        Some(rate) => {
            let fit = budget.as_secs_f64() / (rate * per_row).max(f64::MIN_POSITIVE);
            let fit = fit.clamp(0.0, f64::from(u32::MAX)) as u32;
            let fit = last.map_or(fit, |l| fit.min(l.saturating_mul(2)));
            fit / step * step
        }
    };
    let fewest = if background {
        total.div_ceil(MOST_SUBMITS).div_ceil(step) * step
    } else {
        0
    };
    rows.max(fewest).max(step)
}

/// The most the bands of a run take on the device, beside the one
/// picture the frame's size: the frame's rows uploaded for the means,
/// with the answer's where nothing follows; or the wavelets' two
/// pictures over a band's rows and reach, and its sums. As the
/// demosaic's bands are held.
const BAND_BYTES: u64 = 256 << 20;

/// What a band's upload and read back hold in staging at most: a
/// plane's 32 MiB going up, and 64 MiB coming back.
const STAGING: u64 = 96 << 20;

/// Bytes a pixel of a picture in full floats.
const PIXEL: u64 = 12;

/// The rows the scales after `scale` reach either side of a row: what
/// scale `scale` works past a band's own rows, so that each value the
/// last scale gives the band is worked from the frame's rows alone and
/// none from a band's edge. A scale's blur reaches two of its steps,
/// and its step doubles from one.
fn reach(scale: usize, scales: usize) -> u32 {
    ((scale + 1)..scales).map(|t| 2u32 << t).sum()
}

/// How a run is cut into bands of rows, and what it holds on the device
/// at its peak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    width: u32,
    height: u32,
    /// The wavelets' scales; none where the means' answer is the run's.
    scales: usize,
    /// The rows a band of the way into the stabilized space works, the
    /// means or not: a multiple of the means' tile, or the frame's.
    first_rows: u32,
    /// The rows of its own a band of the wavelets keeps.
    wavelet_rows: u32,
}

impl Layout {
    /// The bands of `plan` on a `width` by `height` frame within
    /// [`BAND_BYTES`], at most `most` rows each where it says.
    fn new(width: u32, height: u32, plan: &Plan, most: Option<u32>) -> Self {
        let scales = plan.wavelets.map_or(0, |wv| wv.scales);
        let row = PIXEL * u64::from(width);
        let rows = |fit: u64, step: u32| {
            let fit = fit.min(most.map_or(u64::MAX, u64::from));
            if fit >= u64::from(height) {
                height
            } else {
                (fit as u32 / step * step).max(step)
            }
        };
        // The upload's rows and their reach, and the answer's rows
        // where the wavelets do not follow.
        let halo = 2 * HALO as u64;
        let fit = (BAND_BYTES / row).saturating_sub(halo);
        let first_rows = rows(if scales > 0 { fit } else { fit / 2 }, MEANS_TILE);
        // The two pictures over the band's rows and their reach, and
        // the sums over its rows.
        let reach = 2 * u64::from(reach(0, scales));
        let fit = (BAND_BYTES / row).saturating_sub(2 * reach) / 3;
        let wavelet_rows = rows(fit, SIDE);
        Self {
            width,
            height,
            scales,
            first_rows,
            wavelet_rows,
        }
    }

    /// The rows of the wavelets' two pictures: a band's own and the
    /// first scale's reach either side, within the frame.
    fn wavelet_span(&self) -> u32 {
        self.height
            .min(self.wavelet_rows + 2 * reach(0, self.scales))
    }

    /// The pyramid's levels past the first, each half the last.
    fn levels(&self) -> Vec<(u32, u32)> {
        let mut sizes = vec![(self.width, self.height)];
        for _ in 1..self.scales {
            let (lw, lh) = *sizes.last().expect("a level");
            sizes.push((lw.div_ceil(2), lh.div_ceil(2)));
        }
        sizes
    }

    /// The bytes the run holds on the device at its peak: the first
    /// part's band and the picture it writes (or the answer's band);
    /// the picture, the grids, and the pyramid's levels; or the
    /// picture, the grids, and the wavelets' bands; and a band's
    /// staging.
    fn peak(&self) -> u64 {
        let row = PIXEL * u64::from(self.width);
        let up = u64::from(self.height.min(self.first_rows + 2 * HALO as u32));
        if self.scales == 0 {
            return row * (up + u64::from(self.first_rows)) + STAGING;
        }
        let picture = row * u64::from(self.height);
        let tile = VARIANCE_TILE as u32;
        let levels = self.levels();
        let grids: u64 = levels
            .iter()
            .map(|&(lw, lh)| u64::from(lw.div_ceil(tile) * lh.div_ceil(tile)) * PIXEL)
            .sum();
        let pyramid: u64 = levels[1..]
            .iter()
            .map(|&(lw, lh)| PIXEL * u64::from(lw) * u64::from(lh))
            .sum();
        let bands = row * (2 * u64::from(self.wavelet_span()) + u64::from(self.wavelet_rows));
        picture + (row * up).max(grids + pyramid.max(bands)) + STAGING
    }
}

/// What the caller of a denoise asks of its run.
pub struct DenoiseTerms<'a> {
    /// Asked, before anything is made on the device, with the bytes the
    /// run will hold there at its peak: why the card has not the room,
    /// for the run to be the CPU's, or none when it has or cannot say.
    pub room: &'a dyn Fn(u64) -> Option<String>,
    /// How long one submission may run: [`crate::SUBMIT_BUDGET`], or
    /// for a walk nobody waits on [`crate::BACKGROUND_BUDGET`], so the
    /// window's frames queued behind it are drawn on time.
    pub budget: std::time::Duration,
    /// Asked after each submission, as the sharpen's is: where it says
    /// so, the run stops there with [`Error::GaveWay`] and `rgb` as it
    /// was.
    pub give_way: &'a dyn Fn() -> bool,
}

impl Default for DenoiseTerms<'_> {
    /// No question of the card's memory, the full budget, and no
    /// giving way.
    fn default() -> Self {
        Self {
            room: &|_| None,
            budget: crate::SUBMIT_BUDGET,
            give_way: &|| false,
        }
    }
}

/// The kernels' bindings: the uniform, a picture read, a picture
/// written, the sums read and written, the grids read and written.
const READ: u32 = 1;
const WRITE: u32 = 2;
const SUMS: u32 = 3;
const GRIDS: u32 = 4;
const GRIDS_OUT: u32 = 5;

/// The op's pipelines, built once per device.
pub(crate) struct Pipelines {
    means_layout: wgpu::BindGroupLayout,
    pyramid_layout: wgpu::BindGroupLayout,
    atrous_layout: wgpu::BindGroupLayout,
    finish_layout: wgpu::BindGroupLayout,
    means: wgpu::ComputePipeline,
    stabilize: wgpu::ComputePipeline,
    pyramid: wgpu::ComputePipeline,
    atrous: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
}

/// The sums, read and written by the same kernel.
const SUMS_TYPE: wgpu::BindingType = wgpu::BindingType::StorageTexture {
    access: wgpu::StorageTextureAccess::ReadWrite,
    format: wgpu::TextureFormat::R32Float,
    view_dimension: wgpu::TextureViewDimension::D2Array,
};

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("denoise"),
            source: wgpu::ShaderSource::Wgsl(include_str!("denoise.wgsl").into()),
        });
        let uniform = crate::plumbing::uniform(true);
        let means_layout = layout_at(
            device,
            "denoise means",
            &[(0, uniform), (READ, PICTURE), (WRITE, PICTURE_OUT)],
        );
        let pyramid_layout = layout_at(
            device,
            "denoise pyramid",
            &[
                (0, uniform),
                (READ, PICTURE),
                (WRITE, PICTURE_OUT),
                (GRIDS_OUT, STORAGE_BUFFER),
            ],
        );
        let atrous_layout = layout_at(
            device,
            "denoise atrous",
            &[
                (0, uniform),
                (READ, PICTURE),
                (WRITE, PICTURE_OUT),
                (SUMS, SUMS_TYPE),
                (GRIDS, STORAGE_BUFFER_READ),
            ],
        );
        let finish_layout = layout_at(
            device,
            "denoise finish",
            &[
                (0, uniform),
                (READ, PICTURE),
                (WRITE, PICTURE_OUT),
                (SUMS, SUMS_TYPE),
            ],
        );
        let made = |label: &str, l: &wgpu::BindGroupLayout, entry: &str| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            });
            pipeline(device, &module, &pl, entry)
        };
        Self {
            means: made("denoise means", &means_layout, "means"),
            stabilize: made("denoise stabilize", &means_layout, "stabilize"),
            pyramid: made("denoise pyramid", &pyramid_layout, "pyramid"),
            atrous: made("denoise atrous", &atrous_layout, "atrous"),
            finish: made("denoise finish", &finish_layout, "finish"),
            means_layout,
            pyramid_layout,
            atrous_layout,
            finish_layout,
        }
    }
}

/// The most a frame's stabilized range, squared, times its noise may
/// be for the means here to be the reference's to the tests' 1e-4.
///
/// The reference sums a patch's squared differences with running sums
/// in single precision (`nlm::pass`): each sum adds the row or column
/// entering the window and takes off the one leaving it, so it carries
/// the rounding of the largest difference it has passed. In the
/// stabilized space a value is its level over the noise, so on a frame
/// with almost none (a DNG denoised before it came here) an edge's
/// squared difference is 1e7 or more, and its rounding, a unit or
/// several, stays in the sums of the flat patches after it, whose noise
/// sums to about 54. Measured against the same sums in double on a
/// clean green channel beside noisy red and blue: the reference's
/// answer was out by a sixth of the noise, the shader's direct sums by
/// 1e-5 of it. The difference grows as the range squared and the
/// noise, 0.5e-8 to 1e-8 of their product on the tests' frames; 2500
/// keeps it a quarter of 1e-4. Past it the device cannot be the
/// reference, so the frame is the CPU's.
const MEANS_PRECISION: f32 = 2500.0;

/// Whether the reference's means, which `plan` runs, hold their
/// precision on a frame whose largest value is `peak`
/// ([`MEANS_PRECISION`]): the widest channel's stabilized range, from
/// nothing to `peak`, squared, by the noisiest channel's noise at mid
/// grey.
fn means_hold(plan: &Plan, peak: f32) -> std::result::Result<(), String> {
    let (Some(_), Some(vst)) = (&plan.means, plan.vst) else {
        return Ok(());
    };
    let range = vst
        .iter()
        .map(|v| v.forward(peak.max(0.0)))
        .fold(0f32, f32::max);
    let noise = vst
        .iter()
        .map(|v| (v.a() * MID_GREY + v.b()).max(0.0).sqrt())
        .fold(0f32, f32::max);
    let past = range * range * noise;
    if past.is_finite() && past <= MEANS_PRECISION {
        return Ok(());
    }
    Err(format!(
        "a frame this clean (the means' range {range:.0} over noise of {noise:.1e}): \
         the reference's running sums round past what the device can follow"
    ))
}

/// Whether the shader's tiles hold the means `plan` runs: the dense
/// window, as the automatic scattering keeps it, its reach and the
/// patch's within the halo, and the patch's map within its array.
fn means_fit(plan: &Plan) -> std::result::Result<(), String> {
    let Some(kernel) = &plan.means else {
        return Ok(());
    };
    let stats = kernel.stats;
    let reach = stats.max_shift + stats.patch_radius;
    // The widest pair's map: the tile, the offset, and the patch margin.
    let side = MEANS_TILE as usize + stats.max_shift + 2 * stats.patch_radius;
    if stats.scattering > 0.0 {
        return Err(format!(
            "the means scattered at {}, a window wider than the tile",
            stats.scattering
        ));
    }
    if reach > HALO || side * side > DMAP {
        return Err(format!(
            "the means' search of {} and patch radius of {}, past the tile's reach",
            stats.max_shift, stats.patch_radius
        ));
    }
    Ok(())
}

impl Context {
    /// Make the next denoise fail with [`Error::Gpu`] once it has begun:
    /// for a test of what a walk does with a device error the stage's
    /// own working set meets. Not [`Error::OutOfMemory`], which a walk
    /// tries again once, and this fails once only; a card out of memory
    /// has its own seam, [`Context::fail_memory_from`].
    #[doc(hidden)]
    pub fn fail_next_denoise(&self) {
        self.denoise_fails
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// The denoise's bands at most `rows` rows each (none: as many as
    /// [`BAND_BYTES`] holds), for a test of the bands on a frame small
    /// enough to check against the whole.
    #[doc(hidden)]
    pub fn limit_denoise_bands(&self, rows: Option<u32>) {
        self.denoise_rows
            .store(rows.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }

    /// The denoise's passes at most `rows` rows a submission (none: as
    /// many as the budget holds), for a test of the submissions: the
    /// picture must not depend on them.
    #[doc(hidden)]
    pub fn denoise_rows_a_submission(&self, rows: Option<u32>) {
        self.denoise_pace
            .rows
            .store(rows.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }

    /// How many submissions the last denoise's passes made.
    #[doc(hidden)]
    pub fn denoise_submissions(&self) -> u32 {
        self.denoise_pace
            .submits
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// [`greycard_core::develop::denoise::denoise_profiled`] on the
    /// GPU: interleaved RGB `width` by `height` denoised by the
    /// reference's [`Plan`] a band of rows at a time and read back into
    /// a buffer of its own, which takes `rgb`'s place only once it is
    /// whole, with the reference's stats. An error leaves `rgb` as it
    /// was. A monochrome frame's one plane is the CPU's; so are means
    /// the shader's tile does not hold, means on a frame too clean for
    /// the reference's sums to be followed ([`MEANS_PRECISION`]), a
    /// picture wider or taller than the device takes, and a run the
    /// card has not the room for (`terms.room`), each
    /// [`Error::Unsupported`] before anything is changed or made.
    pub fn denoise_profiled(
        &self,
        rgb: &mut Vec<f32>,
        width: usize,
        height: usize,
        model: &NoiseModel,
        options: &DenoiseOptions,
        terms: &DenoiseTerms,
    ) -> Result<DenoiseStats> {
        if rgb.len() != width * height * 3 {
            return Err(Error::Unsupported(
                "denoise: RGB buffer size mismatch".into(),
            ));
        }
        let (w, h) = self.fits(width, height)?;
        let plan = Plan::new(width, height, model, options);
        if plan.vst.is_none() {
            return Ok(plan.stats);
        }
        means_fit(&plan).map_err(Error::Unsupported)?;
        if plan.means.is_some() {
            use rayon::prelude::*;
            let peak = rgb.par_iter().copied().reduce(|| 0.0, f32::max);
            means_hold(&plan, peak).map_err(Error::Unsupported)?;
        }
        let most = match self.denoise_rows.load(std::sync::atomic::Ordering::Relaxed) {
            0 => None,
            r => Some(r),
        };
        let layout = Layout::new(w, h, &plan, most);
        if let Some(why) = (terms.room)(layout.peak()) {
            return Err(Error::Unsupported(why));
        }
        let pipelines = self.denoise_pipelines()?;
        let out = self.scoped("denoising", || {
            if self
                .denoise_fails
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                return Err(Error::Gpu {
                    what: "denoising",
                    error: "out of memory, as a test asked".into(),
                });
            }
            self.denoise_unscoped(
                pipelines,
                rgb,
                &layout,
                &plan,
                (terms.budget, terms.give_way),
            )
        })?;
        *rgb = out;
        Ok(plan.stats)
    }

    fn denoise_unscoped(
        &self,
        k: &Pipelines,
        rgb: &[f32],
        layout: &Layout,
        plan: &Plan,
        (budget, give_way): (std::time::Duration, &dyn Fn() -> bool),
    ) -> Result<Vec<f32>> {
        let (w, h) = (layout.width, layout.height);
        let line = w as usize * 3;
        let rows_of = |(y0, y1): (u32, u32)| y0 as usize * line..y1 as usize * line;
        let mut out = vec![0f32; rgb.len()];
        let vst = plan.vst.expect("a plan that runs");
        let mut vst_a = [0f32; 4];
        let mut vst_s0 = [0f32; 4];
        let mut vst_k = [0f32; 4];
        for c in 0..3 {
            vst_a[c] = vst[c].a();
            vst_s0[c] = vst[c].s0();
            vst_k[c] = vst[c].kept();
        }
        let base = Params {
            size: [w, h],
            vst_a,
            vst_s0,
            vst_k,
            ..Default::default()
        };
        let usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let scales = layout.scales;
        let sizes = layout.levels();
        let tile = VARIANCE_TILE as u32;
        let tiles: Vec<(u32, u32)> = sizes
            .iter()
            .map(|&(lw, lh)| (lw.div_ceil(tile), lh.div_ceil(tile)))
            .collect();
        let mut grid_base = Vec::with_capacity(scales);
        let mut grid_len = 0u32;
        for &(tx, ty) in &tiles {
            grid_base.push(grid_len);
            grid_len += tx * ty * 3;
        }
        let bands = |rows: u32| {
            (0..h)
                .step_by(rows as usize)
                .map(move |y0| (y0, h.min(y0 + rows)))
        };
        // One slot, written again for each submission: each is waited
        // for before the next.
        let uniforms = Uniforms::new(&self.device, "denoise params", 1);
        let bind = |layout: &wgpu::BindGroupLayout, entries: &[(u32, wgpu::BindingResource)]| {
            let mut all = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.binding(),
            }];
            all.extend(
                entries
                    .iter()
                    .map(|(binding, resource)| wgpu::BindGroupEntry {
                        binding: *binding,
                        resource: resource.clone(),
                    }),
            );
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("denoise"),
                layout,
                entries: &all,
            })
        };
        let tex = wgpu::BindingResource::TextureView;
        // A pass, its `params.rows`, in submissions each as many of its
        // rows as the budget holds at the kernel's rate, each waited for
        // and timed: no one submission long enough for a driver's
        // watchdog, nor for the window's frames queued behind it. A
        // submission's rows are whole rows of the pass's workgroups, and
        // each kernel's pixel reads none another writes in the pass, so
        // the picture does not depend on them.
        let background = budget < crate::SUBMIT_BUDGET;
        let forced = self
            .denoise_pace
            .rows
            .load(std::sync::atomic::Ordering::Relaxed);
        let rates = std::cell::Cell::new(
            *self
                .denoise_pace
                .rate
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        let submits = std::cell::Cell::new(0u32);
        // The units of each kernel's last submission, kept from one pass
        // to the next: the first submission of a later scale is held to
        // twice them as any other is, not sized from the rate alone.
        let lasts = std::cell::Cell::new([None::<f64>; 5]);
        let pass = |kind: Kind,
                    pipeline: &wgpu::ComputePipeline,
                    group: &wgpu::BindGroup,
                    params: Params,
                    (across, step): (u32, u32),
                    per_row: f64|
         -> Result<()> {
            let [r0, r1] = params.rows;
            let mut y = r0;
            while y < r1 {
                let ask = if forced > 0 {
                    forced.div_ceil(step) * step
                } else {
                    let rate = rates.get()[kind as usize];
                    let last = lasts.get()[kind as usize].map(|u| (u / per_row).round() as u32);
                    rows_a_submission(rate, last, budget, background, per_row, r1 - r0, step)
                };
                let rows = ask.min(r1 - y);
                uniforms.rewind();
                let slot = uniforms.push(
                    &self.queue,
                    &Params {
                        rows: [y, y + rows],
                        ..params
                    },
                );
                let started = std::time::Instant::now();
                let mut encoder = self.encoder("denoise");
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, group, &[slot]);
                    pass.dispatch_workgroups(across, groups(rows, step), 1);
                }
                self.queue.submit(Some(encoder.finish()));
                self.wait()?;
                let units = (f64::from(rows) * per_row).max(1.0);
                let mut r = rates.get();
                r[kind as usize] = Some(started.elapsed().as_secs_f64() / units);
                rates.set(r);
                submits.set(submits.get() + 1);
                // A pass's short last submission says more of its fixed
                // costs than of its rows, and caps the next pass's first
                // too low: only a whole one moves the cap.
                if rows == ask {
                    let mut l = lasts.get();
                    l[kind as usize] = Some(units);
                    lasts.set(l);
                }
                if give_way() {
                    return Err(Error::GaveWay);
                }
                y += rows;
            }
            Ok(())
        };
        let mode = if scales > 0 { 1 } else { 0 };

        // Into the stabilized space, through the means or straight, a
        // band of the frame uploaded at a time with the means' reach:
        // into the picture the wavelets read, or, where they do not
        // follow, the answer's band, read back.
        let up = picture_texture(
            &self.device,
            "denoise band up",
            (w, h.min(layout.first_rows + 2 * HALO as u32)),
            usage,
        );
        let up_view = picture_view(&up);
        let picture = (scales > 0).then(|| picture_texture(&self.device, "denoise", (w, h), usage));
        let answer = (scales == 0).then(|| {
            picture_texture(
                &self.device,
                "denoise answer",
                (w, layout.first_rows),
                usage,
            )
        });
        let written = picture_view(picture.as_ref().or(answer.as_ref()).expect("one of them"));
        let group = bind(
            &k.means_layout,
            &[(READ, tex(&up_view)), (WRITE, tex(&written))],
        );
        for (y0, y1) in bands(layout.first_rows) {
            let u0 = y0.saturating_sub(HALO as u32);
            let u1 = h.min(y1 + HALO as u32);
            self.write_rows(&up, &rgb[rows_of((u0, u1))], w, 0)?;
            let dst_y0 = if scales > 0 { 0 } else { y0 };
            match &plan.means {
                Some(kernel) => {
                    let params = Params {
                        mode,
                        norm: kernel.norm,
                        center: kernel.center,
                        search: kernel.stats.max_shift as u32,
                        radius: kernel.stats.patch_radius as u32,
                        rows: [y0, y1],
                        src_y0: u0,
                        dst_y0,
                        ..base
                    };
                    // Its work a pixel's offsets.
                    let per_row = f64::from(w) * kernel.offsets.len() as f64;
                    pass(
                        Kind::Means,
                        &k.means,
                        &group,
                        params,
                        (groups(w, MEANS_TILE), MEANS_TILE),
                        per_row,
                    )?;
                }
                None => {
                    // Rotated for the wavelets, or straight back out, as
                    // the reference does where neither runs.
                    let params = Params {
                        mode: if scales > 0 { 1 } else { 2 },
                        rows: [y0, y1],
                        src_y0: u0,
                        dst_y0,
                        ..base
                    };
                    pass(
                        Kind::Stabilize,
                        &k.stabilize,
                        &group,
                        params,
                        (groups(w, SIDE), SIDE),
                        f64::from(w),
                    )?;
                }
            }
            if let Some(answer) = &answer {
                self.read_rows_into(answer, w, 0, &mut out[rows_of((y0, y1))])?;
            }
        }
        up.destroy();
        let Some(picture) = picture else {
            self.paced(background, rates.get(), submits.get());
            return Ok(out);
        };
        let means_view = picture_view(&picture);
        let wavelets = plan.wavelets.expect("a plan with scales");

        // The variance grids, a pyramid level a scale.
        let grids = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("denoise grids"),
            size: u64::from(grid_len.max(1)) * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let levels: Vec<wgpu::Texture> = sizes[1..]
            .iter()
            .map(|&size| picture_texture(&self.device, "denoise pyramid", size, usage))
            .collect();
        let level_views: Vec<wgpu::TextureView> = levels.iter().map(picture_view).collect();
        // A level's next where there is none: written to no pixel.
        let spare = picture_texture(&self.device, "denoise pyramid end", (1, 1), usage);
        let spare_view = picture_view(&spare);
        for scale in 0..scales {
            let from = if scale == 0 {
                &means_view
            } else {
                &level_views[scale - 1]
            };
            let last = scale + 1 == scales;
            let to = if last {
                &spare_view
            } else {
                &level_views[scale]
            };
            let group = bind(
                &k.pyramid_layout,
                &[
                    (READ, tex(from)),
                    (WRITE, tex(to)),
                    (GRIDS_OUT, grids.as_entire_binding()),
                ],
            );
            let (lw, lh) = sizes[scale];
            let params = Params {
                size: [lw, lh],
                mode: u32::from(!last),
                tiles: [tiles[scale].0, tiles[scale].1],
                grid_base: grid_base[scale],
                // Whole tiles: the last one's rows past the level's
                // are the shader's to leave out.
                rows: [0, tiles[scale].1 * tile],
                ..base
            };
            pass(
                Kind::Pyramid,
                &k.pyramid,
                &group,
                params,
                (tiles[scale].0, tile),
                f64::from(lw),
            )?;
        }
        // The levels are done with once the grids are made.
        for level in &levels {
            level.destroy();
        }

        // The scales, a band of rows at a time: each blurs one picture
        // into the other over the band's rows and the reach of the
        // scales after it, and adds its detail, shrunk, to the band's
        // sums; the first reads the means' picture itself.
        let span = layout.wavelet_span();
        let ping: [wgpu::Texture; 2] = std::array::from_fn(|_| {
            picture_texture(&self.device, "denoise band", (w, span), usage)
        });
        let ping_views = [picture_view(&ping[0]), picture_view(&ping[1])];
        let sums = picture_texture(
            &self.device,
            "denoise band sums",
            (w, h.min(layout.wavelet_rows)),
            usage,
        );
        let sums_view = picture_view(&sums);
        for (y0, y1) in bands(layout.wavelet_rows) {
            let a0 = y0.saturating_sub(reach(0, scales));
            let mut cur = None;
            for scale in 0..scales {
                let reach = reach(scale, scales);
                let rows = [y0.saturating_sub(reach), h.min(y1 + reach)];
                let next = cur.map_or(0, |c| 1 - c);
                let band = wavelets.band(scale);
                let group = bind(
                    &k.atrous_layout,
                    &[
                        (READ, tex(cur.map_or(&means_view, |c| &ping_views[c]))),
                        (WRITE, tex(&ping_views[next])),
                        (SUMS, tex(&sums_view)),
                        (GRIDS, grids.as_entire_binding()),
                    ],
                );
                let params = Params {
                    mult: 1 << scale,
                    gain: [band.gain[0], band.gain[1], band.gain[2], 0.0],
                    noise: band.noise,
                    floor: band.floor,
                    // darktable's guard: exp2(-max(0, distance^2 * 0.02
                    // / sigma_band^2 - 9)).
                    inv_sigma2: 0.02 / band.noise,
                    tile: tile << scale,
                    tiles: [tiles[scale].0, tiles[scale].1],
                    grid_base: grid_base[scale],
                    first: u32::from(scale == 0),
                    rows,
                    src_y0: cur.map_or(0, |_| a0),
                    dst_y0: a0,
                    acc_rows: [y0, y1],
                    ..base
                };
                pass(
                    Kind::Atrous,
                    &k.atrous,
                    &group,
                    params,
                    (groups(w, SIDE), SIDE),
                    f64::from(w),
                )?;
                cur = Some(next);
            }
            let last = cur.expect("a scale at least");
            let group = bind(
                &k.finish_layout,
                &[
                    (READ, tex(&ping_views[last])),
                    (WRITE, tex(&ping_views[1 - last])),
                    (SUMS, tex(&sums_view)),
                ],
            );
            let params = Params {
                rows: [y0, y1],
                src_y0: a0,
                dst_y0: a0,
                acc_rows: [y0, y1],
                ..base
            };
            pass(
                Kind::Finish,
                &k.finish,
                &group,
                params,
                (groups(w, SIDE), SIDE),
                f64::from(w),
            )?;
            self.read_rows_into(&ping[1 - last], w, y0 - a0, &mut out[rows_of((y0, y1))])?;
        }
        self.paced(background, rates.get(), submits.get());
        Ok(out)
    }

    /// What a run learned of its pace kept for the next: its rates,
    /// where it ran under the full budget (a background run's short
    /// submissions are mostly the waits between them, and would size
    /// the next run's too small), and its count of submissions.
    fn paced(&self, background: bool, rates: [Option<f64>; 5], submits: u32) {
        if !background {
            *self
                .denoise_pace
                .rate
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = rates;
        }
        self.denoise_pace
            .submits
            .store(submits, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("denoise.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("denoise.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("denoise.wgsl: {e:?}"));
    }

    /// The shader gives the series way near its pole where the
    /// reference does.
    #[test]
    fn the_shaders_pole_reach_is_the_references() {
        use greycard_core::develop::denoise::POLE_REACH;
        let line = format!("const POLE_REACH: f32 = 1.0 / {:.1};", 1.0 / POLE_REACH);
        assert!(include_str!("denoise.wgsl").contains(&line), "{line}");
    }

    /// The uniform sits where the WGSL puts it.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, vst_a), 16);
        assert_eq!(offset_of!(Params, vst_s0), 32);
        assert_eq!(offset_of!(Params, gain), 48);
        assert_eq!(offset_of!(Params, noise), 64);
        assert_eq!(offset_of!(Params, search), 84);
        assert_eq!(offset_of!(Params, tile), 92);
        assert_eq!(offset_of!(Params, tiles), 96);
        assert_eq!(offset_of!(Params, grid_base), 104);
        assert_eq!(offset_of!(Params, first), 108);
        assert_eq!(offset_of!(Params, rows), 112);
        assert_eq!(offset_of!(Params, src_y0), 120);
        assert_eq!(offset_of!(Params, dst_y0), 124);
        assert_eq!(offset_of!(Params, acc_rows), 128);
        assert_eq!(offset_of!(Params, vst_k), 144);
        // And the shader's members are these, where these are, in a
        // struct the same size.
        let source = include_str!("denoise.wgsl");
        let module = naga::front::wgsl::parse_str(source).expect("the shader parses");
        let mut layouter = naga::proc::Layouter::default();
        layouter
            .update(module.to_ctx())
            .expect("the shader lays out");
        let (handle, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("the shader's Params");
        let naga::TypeInner::Struct { members, .. } = &ty.inner else {
            panic!("Params is a struct");
        };
        let shader: Vec<(&str, u32)> = members
            .iter()
            .map(|m| (m.name.as_deref().unwrap_or(""), m.offset))
            .collect();
        let host = [
            ("size", offset_of!(Params, size)),
            ("mode", offset_of!(Params, mode)),
            ("mult", offset_of!(Params, mult)),
            ("vst_a", offset_of!(Params, vst_a)),
            ("vst_s0", offset_of!(Params, vst_s0)),
            ("gain", offset_of!(Params, gain)),
            ("noise", offset_of!(Params, noise)),
            ("floor", offset_of!(Params, floor)),
            ("inv_sigma2", offset_of!(Params, inv_sigma2)),
            ("norm", offset_of!(Params, norm)),
            ("center", offset_of!(Params, center)),
            ("search", offset_of!(Params, search)),
            ("radius", offset_of!(Params, radius)),
            ("tile", offset_of!(Params, tile)),
            ("tiles", offset_of!(Params, tiles)),
            ("grid_base", offset_of!(Params, grid_base)),
            ("first", offset_of!(Params, first)),
            ("rows", offset_of!(Params, rows)),
            ("src_y0", offset_of!(Params, src_y0)),
            ("dst_y0", offset_of!(Params, dst_y0)),
            ("acc_rows", offset_of!(Params, acc_rows)),
            ("vst_k", offset_of!(Params, vst_k)),
        ]
        .map(|(name, at)| (name, at as u32));
        assert_eq!(shader, host);
        assert_eq!(
            layouter[handle].size as usize,
            std::mem::size_of::<Params>()
        );
    }

    /// The means' default tile holds the reference's default window.
    #[test]
    fn the_default_means_fit_the_tile() {
        use greycard_core::develop::denoise::{DenoiseOptions, Plan};
        use greycard_core::develop::noise::NoiseModel;
        let model = NoiseModel {
            a: [1e-4; 3],
            b: [1e-6; 3],
        };
        let plan = Plan::new(800, 600, &model, &DenoiseOptions::default());
        assert!(plan.means.is_some() && plan.wavelets.is_some());
        super::means_fit(&plan).unwrap();
    }

    /// A submission takes what the budget holds at the rate, at most
    /// twice the last, in whole rows of workgroups and never none; with
    /// no rate, one row of them; in the background, no fewer than a
    /// pass cut into [`super::MOST_SUBMITS`] allows.
    #[test]
    fn a_submission_is_what_the_budget_holds() {
        use super::{MOST_SUBMITS, rows_a_submission};
        use crate::{BACKGROUND_BUDGET, SUBMIT_BUDGET};
        // 1e-9 s a unit, 4000 units a row: 4 µs a row, a hair over in
        // floating point, so the background budget's even 2000 rows are
        // a workgroup row short.
        let rate = Some(1e-9);
        let rows = |rate, last, budget, background| {
            rows_a_submission(rate, last, budget, background, 4000.0, 6000, 16)
        };
        assert_eq!(rows(None, None, SUBMIT_BUDGET, false), 16);
        assert_eq!(rows(rate, None, SUBMIT_BUDGET, false), 62496);
        assert_eq!(rows(rate, Some(100), SUBMIT_BUDGET, false), 192);
        assert_eq!(rows(rate, None, BACKGROUND_BUDGET, true), 2000 - 16);
        // Slower than the budget holds a row: no fewer than the most
        // submissions a pass is cut into allows.
        let slow = Some(1.0);
        assert_eq!(rows(slow, None, SUBMIT_BUDGET, false), 16);
        let fewest = rows(slow, None, BACKGROUND_BUDGET, true);
        assert_eq!(fewest, 96);
        assert!(6000u32.div_ceil(fewest) <= MOST_SUBMITS);
    }

    /// A large frame's run holds one picture its size, and beside it
    /// the pyramid or bands within the bytes a band may take, where it
    /// held three pictures and the pyramid at once: about 40 bytes a
    /// pixel, and now under 28 at 24 MP and under 19 at 61 MP.
    #[test]
    fn a_large_frame_holds_one_picture_and_its_bands() {
        use super::{BAND_BYTES, Layout, PIXEL, STAGING};
        use greycard_core::develop::denoise::{DenoiseOptions, Plan};
        use greycard_core::develop::noise::NoiseModel;
        let model = NoiseModel {
            a: [1e-4; 3],
            b: [1e-6; 3],
        };
        for ((w, h), most) in [((6000, 4000), 28.0), ((9504, 6336), 19.0)] {
            let plan = Plan::new(w, h, &model, &DenoiseOptions::default());
            let layout = Layout::new(w as u32, h as u32, &plan, None);
            let px = (w * h) as u64;
            let levels: u64 = layout.levels()[1..]
                .iter()
                .map(|&(lw, lh)| PIXEL * u64::from(lw) * u64::from(lh))
                .sum();
            let before = 3 * PIXEL * px + levels + STAGING;
            let (was, now) = (before as f64 / px as f64, layout.peak() as f64 / px as f64);
            println!(
                "{w}x{h}: {was:.1} bytes a pixel held at once before, {now:.1} now, \
                 bands of {} and {} rows",
                layout.first_rows, layout.wavelet_rows
            );
            assert!(layout.wavelet_rows < h as u32 && layout.first_rows < h as u32);
            assert!(now < most && was > 40.0, "{now}, {was}");
            // The grids are a tile's twelve bytes, under one a pixel.
            assert!(layout.peak() <= PIXEL * px + levels.max(BAND_BYTES) + STAGING + px);
        }
    }
}
