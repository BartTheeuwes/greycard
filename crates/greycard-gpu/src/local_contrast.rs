//! The local contrast (Texture, Clarity, and Structure) on the GPU:
//! the passes of `greycard_core::develop::local_contrast`, one kernel
//! each, in the reference's order, so that a Detail slider costs about what a
//! sharpen move does and the viewport shows what the export will.
//!
//! The order is the reference's: the log luminance is taken once,
//! from the picture before either band; Texture's guided filter runs
//! on it and its gain is kept in a plane; the log is then low-passed
//! in place for Clarity's band's top, and Clarity's guided filter
//! runs on that, exact at full size under the reference's
//! `COARSE_FROM_RADIUS` and on the reference's grid of blocks from it,
//! with the same block sums, the same count-weighted short blocks,
//! the same grid radius and the same bilinear taps. When Structure is
//! on, Clarity's base is written to a plane of its own, the top of
//! Structure's band, and Structure's guided filter runs on that as
//! the reference's does, exact or on its own grid. One last pass puts
//! the gains on the picture: Texture's first, then Clarity's, then
//! Structure's, each clip fade reading the brightest channel after the
//! gains before it.
//!
//! The box means read each window whole from workgroup memory (never a
//! summed-area table): radii up to `FUSED_TO_RADIUS` run in a single fused
//! workgroup pass (`local_contrast_fused_box.wgsl` /
//! `local_contrast_fused_moments.wgsl`), and larger radii use specialized
//! separable row/column passes (`local_contrast_box.wgsl`). Because filter
//! radii depend on the image's long edge, specialized pipelines are compiled
//! on demand ([`KernelBuild`])—by default on a single background worker thread
//! while runs fall back to the generic `box_rows`/`box_cols` passes in
//! `local_contrast.wgsl`. Both paths evaluate the same arithmetic in the same
//! order and produce bit-identical output. The result agrees
//! with the reference to rounding and not to the bit: `log2` and `exp2` differ
//! by device, and the reference's running sums drift in f32 where a window read
//! whole does not. The tests hold the pictures to 5e-5 relative of
//! an f64 port of the reference, and to the reference within its own
//! drift.
//!
//! Every dispatch runs in bands of its workgroup rows, each submission
//! held to [`crate::SUBMIT_BUDGET`] as the sharpen's are ([`Paced`]).
//! No pass reads in a dispatch what another of its workgroups writes,
//! and a workgroup reads its window whole from the planes, so a band's
//! result is the whole dispatch's to the bit.
//!
//! The planes are R32Float textures, only those the run's sliders
//! need: Texture's gain when Texture is on, the full-size slope and
//! intercept when Texture or an exact filter takes them, the grid's
//! when Clarity takes the grid, and Structure's top and grid when it
//! is on. On a discrete GPU they are kept
//! between runs on a picture of one size, as the sharpen keeps its
//! own, and [`Context::release`] lets them go; on an integrated or
//! unified-memory GPU, which shares the machine's memory, they are
//! made for each run and let go after it. The output is an [`Image`]
//! the sharpen reads, made anew each run so that its automatic
//! threshold is found on this picture and not kept from the last; or
//! the viewport's half-float texture when the sharpen is off.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use greycard_core::develop::local_contrast::{
    self as reference, LocalContrastOptions, LocalContrastStats,
};
use greycard_core::image::WorkingImage;

use crate::pace::{Paced, PacedRun};
use crate::plumbing::{
    PICTURE, PICTURE_OUT, SAMPLED, groups, layout_at, picture_texture, picture_view, pipeline,
    storage_texture, uniform,
};
use crate::{Context, Error, Image, Result};

/// The shaders' uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    radius: u32,
    square: u32,
    epsilon: f32,
    k: f32,
    clip_level: f32,
    has_clip: u32,
    grid: [u32; 2],
    step: u32,
    mode: u32,
    luma: [f32; 4],
    fade: [f32; 4],
    floor: f32,
    clip_fade: f32,
    structure_k: f32,
    structure_step: u32,
    knee: f32,
    texture_knee: f32,
    /// A band of the dispatch's rows ([`Paced`]): its first row of
    /// workgroups.
    band: u32,
    _pad: u32,
}

const _: () = assert!(std::mem::size_of::<Params>() == 112);

/// The apply's modes, as the shader reads them.
const MODE_TEXTURE: u32 = 1;
const MODE_CLARITY: u32 = 2;
const MODE_COARSE: u32 = 4;
const MODE_STRUCTURE: u32 = 8;
const MODE_STRUCTURE_COARSE: u32 = 16;

/// Maximum box-filter radius supported by the specialized separable shaders
/// within the 16 KiB WebGPU workgroup storage limit (`WORKGROUP_FLOATS`).
/// The widest a run asks for is Clarity's grid radius, 102 on a 16384-pixel
/// frame (Texture's is 8 there, Structure's grid's 85, and the exact filters
/// stop under 64); Clarity's grid passes 128 from a long edge of about 41,000
/// pixels, past any device's texture limit.
const MAX_RADIUS: usize = 128;

/// The row pass's run of pixels a workgroup, and the column pass's
/// tile, the shader's.
const ROW_TILE: u32 = 256;
const COL_W: u32 = 8;
const COL_H: u32 = 32;

/// Unrolls a 256-thread workgroup loop over `cells`, calling `call` with `{i}`
/// replaced by `t + offset`.
fn unroll_workgroup_calls(cells: u32, call: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for from in (0..cells).step_by(256) {
        let call = call.replace("{i}", &format!("t + {from}u"));
        if from + 256 <= cells {
            writeln!(out, "    {call}")
        } else {
            writeln!(
                out,
                "    if t < {}u {{\n        {call}\n    }}",
                cells - from
            )
        }
        .expect("writing to a string");
    }
    out.trim_end().to_string()
}

/// Unrolls `0..=2 * radius` window summation lines.
fn unroll_window(radius: u32, line: impl Fn(u32) -> String) -> String {
    (0..=2 * radius)
        .map(|k| format!("    {}\n", line(k)))
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Replaces each `/*@...@*/` placeholder in `template`, panicking if any
/// expected marker is missing or any placeholder remains unexpanded.
fn expand_template(name: &str, template: &str, replacements: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for &(marker, value) in replacements {
        assert!(out.contains(marker), "{name} missing placeholder {marker}");
        out = out.replace(marker, value);
    }
    assert!(
        !out.contains("/*@"),
        "{name} has unexpanded template placeholder"
    );
    out
}

/// Generates radius-specialized WGSL from `local_contrast_box.wgsl` with
/// unrolled workgroup loads and window summations.
pub(crate) fn box_source(radius: u32) -> String {
    let row_reach = ROW_TILE + 2 * radius;
    let col_cells = COL_W * (COL_H + 2 * radius);
    let constants = format!(
        "const RADIUS: i32 = {radius};\n\
         const ROW_TILE: u32 = {ROW_TILE}u;\n\
         const ROW_REACH: u32 = {row_reach}u;\n\
         const COL_W: u32 = {COL_W}u;\n\
         const COL_H: u32 = {COL_H}u;\n\
         const COL_CELLS: u32 = {col_cells}u;"
    );
    let row_loads = unroll_workgroup_calls(row_reach, "load_line({i}, x0, y, w);");
    let row_sum = unroll_window(radius, |k| format!("sum = pinned(sum + line[t + {k}u]);"));
    let col_loads = unroll_workgroup_calls(col_cells, "load_column({i}, x0, y0, w, h);");
    let col_sum = unroll_window(radius, |k| {
        format!("sum = pinned(sum + column[(lid.y + {k}u) * COL_W + lid.x]);")
    });
    expand_template(
        "local_contrast_box.wgsl",
        include_str!("local_contrast_box.wgsl"),
        &[
            ("/*@constants@*/", &constants),
            ("/*@row loads@*/", &row_loads),
            ("/*@row sum@*/", &row_sum),
            ("/*@column loads@*/", &col_loads),
            ("/*@column sum@*/", &col_sum),
        ],
    )
}

/// Maximum radius handled by the fused single-pass workgroup kernels
/// (`local_contrast_fused_box.wgsl` and `local_contrast_fused_moments.wgsl`).
/// Covers Texture's full radius range (<= 8 px); larger radii use the two-pass
/// separable box filter (`local_contrast_box.wgsl`).
const FUSED_TO_RADIUS: u32 = 8;

/// Workgroup shared-memory budget in `f32` elements (16 KiB WebGPU default limit).
const WORKGROUP_FLOATS: u32 = 4096;

/// Picks the largest `(width, height)` output patch that fits [`WORKGROUP_FLOATS`]
/// for `(box_mean, moments)` at `radius`. `moments` stores two row-mean arrays
/// (mean and mean-of-squares), so it may choose a smaller patch than `box_mean`.
fn fused_patches(radius: u32) -> ((u32, u32), (u32, u32)) {
    let fits = |(pw, ph): (u32, u32), row_arrays: u32| {
        (pw + 2 * radius) * (ph + 2 * radius) + row_arrays * pw * (ph + 2 * radius)
            <= WORKGROUP_FLOATS
    };
    let pick = |row_arrays: u32| {
        [(32, 32), (32, 16), (16, 16)]
            .into_iter()
            .find(|&patch| fits(patch, row_arrays))
            .expect("a 16x16 patch fits for every radius up to FUSED_TO_RADIUS")
    };
    (pick(1), pick(2))
}

fn fused_constants(radius: u32, (pw, ph): (u32, u32)) -> String {
    let (sw, sh) = (pw + 2 * radius, ph + 2 * radius);
    format!(
        "const RADIUS: i32 = {radius};\n\
         const PW: u32 = {pw}u;\n\
         const PH: u32 = {ph}u;\n\
         const SW: u32 = {sw}u;\n\
         const SRC: u32 = {}u;\n\
         const ROWS: u32 = {}u;",
        sw * sh,
        pw * sh
    )
}

/// Generates radius-specialized WGSL for the fused single-pass box mean.
pub(crate) fn fused_box_source(radius: u32) -> String {
    let (patch, _) = fused_patches(radius);
    let (sw, sh) = (patch.0 + 2 * radius, patch.1 + 2 * radius);
    let constants = fused_constants(radius, patch);
    let row_sum = unroll_window(radius, |k| format!("sum = pinned(sum + w_src[at + {k}u]);"));
    let col_sum = unroll_window(radius, |k| {
        format!("sum = pinned(sum + w_rows[o + {}u]);", k * patch.0)
    });
    let loads = unroll_workgroup_calls(sw * sh, "box_load({i}, x0, y0);");
    let rows = unroll_workgroup_calls(patch.0 * sh, "box_row({i}, x0);");
    let outs = unroll_workgroup_calls(patch.0 * patch.1, "box_out({i}, x0, y0);");
    expand_template(
        "local_contrast_fused_box.wgsl",
        include_str!("local_contrast_fused_box.wgsl"),
        &[
            ("/*@constants@*/", &constants),
            ("/*@row sum@*/", &row_sum),
            ("/*@column sum@*/", &col_sum),
            ("/*@loads@*/", &loads),
            ("/*@rows@*/", &rows),
            ("/*@outs@*/", &outs),
        ],
    )
}

/// Generates radius-specialized WGSL for the fused guided-filter moments pass.
pub(crate) fn fused_moments_source(radius: u32) -> String {
    let (_, patch) = fused_patches(radius);
    let (sw, sh) = (patch.0 + 2 * radius, patch.1 + 2 * radius);
    let constants = fused_constants(radius, patch);
    let row_sums = unroll_window(radius, |k| {
        format!(
            "let v{k} = w_src[at + {k}u];\n    sum = pinned(sum + v{k});\n    sum_sq = pinned(sum_sq + pinned(v{k} * v{k}));"
        )
    });
    let col_sums = unroll_window(radius, |k| {
        format!(
            "sum = pinned(sum + w_rows[o + {0}u]);\n    sum_sq = pinned(sum_sq + w_rows_sq[o + {0}u]);",
            k * patch.0
        )
    });
    let loads = unroll_workgroup_calls(sw * sh, "moments_load({i}, x0, y0);");
    let rows = unroll_workgroup_calls(patch.0 * sh, "moments_row({i}, x0);");
    let outs = unroll_workgroup_calls(patch.0 * patch.1, "moments_out({i}, x0, y0);");
    expand_template(
        "local_contrast_fused_moments.wgsl",
        include_str!("local_contrast_fused_moments.wgsl"),
        &[
            ("/*@constants@*/", &constants),
            ("/*@row sums@*/", &row_sums),
            ("/*@column sums@*/", &col_sums),
            ("/*@loads@*/", &loads),
            ("/*@rows@*/", &rows),
            ("/*@outs@*/", &outs),
        ],
    )
}

/// Controls when radius-specialized local-contrast box kernels are compiled
/// ([`Context::set_local_contrast_kernels`]). Compiling specialized shaders
/// for a new radius takes tens to hundreds of milliseconds, far more than
/// they save on a single run, and radii vary with image dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KernelBuild {
    /// Never compile specialized kernels; always use the generic dynamic passes.
    Off,
    /// Compile specialized kernels on a single background worker thread on first
    /// use while runs fall back to the generic passes (default).
    Behind,
    /// Compile specialized kernels synchronously on first use (used by tests).
    AtOnce,
}

/// Radius-specialized kernel variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kernel {
    /// Separable `(box_rows, box_cols)` pair.
    Box,
    /// Single-pass `box_mean`.
    FusedBox,
    /// Single-pass guided-filter `moments` (intercept and slope).
    FusedMoments,
}

enum Slot {
    Pending,
    /// Built, with the tick of [`Kernels::clock`] it was last asked for at.
    Ready(Vec<wgpu::ComputePipeline>, u64),
    /// Refused by the device, or panicked while building: never built again.
    Failed,
}

/// How many radius-specialized kernels are kept built at once, the least
/// recently asked for let go first and built again when asked for. One
/// picture size asks for six at most: Texture's two one-pass kernels, and up
/// to two each for Clarity and Structure (one-pass, separable, or the grid's
/// separable). The viewport's fitted and 1:1 previews and an export are three
/// sizes, so eighteen hold a session's working set; the cap only keeps a
/// session that walks through many sizes from holding every radius it met.
const MOST_KEPT: usize = 18;

/// The specialized kernels built, on their way, and queued, shared with the
/// worker thread.
#[derive(Default)]
struct Kernels {
    slots: std::collections::HashMap<(Kernel, u32), Slot>,
    /// Jobs not yet started, the most recently asked for last and taken
    /// first, so the size a frame needs now does not wait behind stale ones.
    queue: Vec<BuildJob>,
    /// Set when the worker's owner goes: it starts no further job.
    stop: bool,
    /// Lookups so far, the clock the kept kernels are aged by.
    clock: u64,
    /// The worker starts nothing while set, so a test can queue jobs up.
    #[cfg(test)]
    paused: bool,
    /// Every build started, in order.
    #[cfg(test)]
    started: Vec<(Kernel, u32)>,
}

impl Kernels {
    /// Keeps the outcome of `key`'s build, letting the least recently asked
    /// for kernel go when more than [`MOST_KEPT`] are built.
    fn finish(&mut self, key: (Kernel, u32), made: Option<Vec<wgpu::ComputePipeline>>) {
        let Some(made) = made else {
            self.slots.insert(key, Slot::Failed);
            return;
        };
        self.slots.insert(key, Slot::Ready(made, self.clock));
        loop {
            let built = self.slots.iter().filter_map(|(k, s)| match s {
                Slot::Ready(_, at) => Some((*k, *at)),
                _ => None,
            });
            if built.clone().count() <= MOST_KEPT {
                return;
            }
            let oldest = built
                .filter(|(k, _)| *k != key)
                .min_by_key(|(_, at)| *at)
                .map(|(k, _)| k)
                .expect("more than one is built");
            self.slots.remove(&oldest);
        }
    }
}

type Shared = Arc<(Mutex<Kernels>, Condvar)>;

struct BuildJob {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    kind: Kernel,
    radius: u32,
}

/// A radius no picture asks for, whose build panics, for the tests.
#[cfg(test)]
const PANICS_AT: u32 = u32::MAX;

/// Builds `job`'s kernel, marking its key [`Slot::Failed`] (and saying so in
/// the log) if the build panics, so no waiter is left on a key that never
/// arrives and no frame asks for it again.
fn compile(shared: &Shared, job: &BuildJob) -> Option<Vec<wgpu::ComputePipeline>> {
    struct Unwound<'a> {
        shared: &'a Shared,
        key: (Kernel, u32),
        armed: bool,
    }
    impl Drop for Unwound<'_> {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            let (kind, radius) = self.key;
            log::warn!(
                "greycard-gpu: local contrast {kind:?} kernel for radius {radius} panicked \
                 while building, falling back to generic box passes"
            );
            let (lock, cvar) = &**self.shared;
            let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
            kernels.slots.insert(self.key, Slot::Failed);
            cvar.notify_all();
        }
    }
    let mut guard = Unwound {
        shared,
        key: (job.kind, job.radius),
        armed: true,
    };
    #[cfg(test)]
    {
        let (lock, _) = &**shared;
        let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
        kernels.started.push((job.kind, job.radius));
        drop(kernels);
        assert_ne!(job.radius, PANICS_AT, "a test's build panics");
    }
    let made = build_kernel(&job.device, &job.layout, job.kind, job.radius);
    guard.armed = false;
    made
}

/// Single lazily-spawned background worker that compiles specialized kernels
/// one at a time, the most recently asked for first. Dropping it sets the stop
/// flag and joins the thread, so a drop waits for the one build in hand at
/// most, never the queued ones, and no compilation outlives the device.
struct KernelWorker {
    shared: Shared,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl KernelWorker {
    fn spawn(shared: &Shared) -> Option<Self> {
        let theirs = Arc::clone(shared);
        let thread = std::thread::Builder::new()
            .name("local-contrast-kernel".into())
            .spawn(move || work_through(&theirs))
            .ok()?;
        Some(Self {
            shared: Arc::clone(shared),
            thread: Some(thread),
        })
    }
}

/// The worker's loop: take the newest job, build it, keep it; until stopped.
fn work_through(shared: &Shared) {
    let (lock, cvar) = &**shared;
    loop {
        let job = {
            let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if kernels.stop {
                    return;
                }
                #[cfg(test)]
                let paused = kernels.paused;
                #[cfg(not(test))]
                let paused = false;
                if !paused && let Some(job) = kernels.queue.pop() {
                    break job;
                }
                kernels = cvar.wait(kernels).unwrap_or_else(|e| e.into_inner());
            }
        };
        // A panic is marked on its key by `compile`'s guard, and the worker
        // goes on to the next job.
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compile(shared, &job)));
        if let Ok(made) = made {
            let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
            kernels.finish((job.kind, job.radius), made);
            cvar.notify_all();
        }
    }
}

impl Drop for KernelWorker {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.shared;
            let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
            kernels.stop = true;
            kernels.queue.clear();
            cvar.notify_all();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Compiles the specialized pipeline(s) for `(kind, radius)`, logging and
/// returning `None` if the device rejects the shader.
fn build_kernel(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    kind: Kernel,
    radius: u32,
) -> Option<Vec<wgpu::ComputePipeline>> {
    let started = std::time::Instant::now();
    let (label, source, entries): (_, _, &[&str]) = match kind {
        Kernel::Box => (
            "local contrast box",
            box_source(radius),
            &["box_rows", "box_cols"],
        ),
        Kernel::FusedBox => (
            "local contrast fused box",
            fused_box_source(radius),
            &["box_mean"],
        ),
        Kernel::FusedMoments => (
            "local contrast fused moments",
            fused_moments_source(radius),
            &["moments"],
        ),
    };
    let built = crate::scoped(device, "building local contrast kernel", || {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        Ok(entries
            .iter()
            .map(|entry| pipeline(device, &module, layout, entry))
            .collect())
    });
    match built {
        Ok(made) => {
            log::debug!(
                "greycard-gpu: built local contrast {kind:?} kernel for radius {radius} in \
                 {:.0} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
            Some(made)
        }
        Err(e) => {
            log::warn!(
                "greycard-gpu: local contrast {kind:?} kernel for radius {radius} failed to \
                 compile, falling back to generic box passes: {e}"
            );
            None
        }
    }
}

/// The op's pipelines, built once per device, and the working planes
/// kept between runs on a picture of the same size when `keep` is
/// set.
pub(crate) struct Pipelines {
    log_layout: wgpu::BindGroupLayout,
    plane_layout: wgpu::BindGroupLayout,
    plane_pl: wgpu::PipelineLayout,
    /// Single source and two output planes for the fused `moments` kernel.
    moments_layout: wgpu::BindGroupLayout,
    moments_pl: wgpu::PipelineLayout,
    blocks_layout: wgpu::BindGroupLayout,
    coef_layout: wgpu::BindGroupLayout,
    grid_coef_layout: wgpu::BindGroupLayout,
    gain_layout: wgpu::BindGroupLayout,
    top_layout: wgpu::BindGroupLayout,
    apply_layout: wgpu::BindGroupLayout,
    log_lum: wgpu::ComputePipeline,
    /// Generic separable box passes used before radius-specialized kernels are ready.
    box_rows: wgpu::ComputePipeline,
    box_cols: wgpu::ComputePipeline,
    /// Policy controlling when radius-specialized kernels are compiled.
    kernel_build: Mutex<KernelBuild>,
    /// Single background compiler worker, spawned on first `Behind` cache miss.
    kernel_worker: Mutex<Option<KernelWorker>>,
    /// Cache and queue of radius-specialized kernels, and the condition
    /// variable the worker and `AtOnce` waits share.
    kernels: Shared,
    coefficients: wgpu::ComputePipeline,
    texture_gain: wgpu::ComputePipeline,
    block_sums: wgpu::ComputePipeline,
    grid_coefficients: wgpu::ComputePipeline,
    grid_divide: wgpu::ComputePipeline,
    structure_top: wgpu::ComputePipeline,
    apply_half: wgpu::ComputePipeline,
    apply_full: wgpu::ComputePipeline,
    /// Stand-ins for bindings a run has no plane for.
    spare_plane: wgpu::Texture,
    spare_half: wgpu::Texture,
    spare_full: wgpu::Texture,
    keep: AtomicBool,
    /// Shared with a [`crate::Releaser`], which may let it go from
    /// another hold of the context.
    work: Arc<Mutex<Option<Work>>>,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device, keep: bool) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("local contrast"),
            source: wgpu::ShaderSource::Wgsl(with_halves!("local_contrast.wgsl").into()),
        });
        use wgpu::StorageTextureAccess::{ReadWrite, WriteOnly};
        use wgpu::TextureFormat::{R32Float, Rgba16Float};
        // Use `ReadWrite` even for write-only r32float destinations so wgpu's
        // DX12 backend emits a UAV barrier before subsequent `ReadWrite` passes
        // (gfx-rs/wgpu#10632); see `local_contrast.wgsl`.
        let both = || storage_texture(R32Float, ReadWrite);
        // The bindings as the shader numbers them; each layout the
        // subset its kernels use.
        let log_layout = layout_at(
            device,
            "local contrast log",
            &[(0, uniform(true)), (2, both()), (9, PICTURE)],
        );
        let plane_layout = layout_at(
            device,
            "local contrast plane",
            &[(0, uniform(true)), (1, SAMPLED), (2, both())],
        );
        let moments_layout = layout_at(
            device,
            "local contrast moments",
            &[(0, uniform(true)), (1, SAMPLED), (2, both()), (3, both())],
        );
        let blocks_layout = layout_at(
            device,
            "local contrast blocks",
            &[
                (0, uniform(true)),
                (1, SAMPLED),
                (2, both()),
                (3, both()),
                (4, both()),
            ],
        );
        let coef_layout = layout_at(
            device,
            "local contrast coefficients",
            &[(0, uniform(true)), (5, both()), (6, both())],
        );
        let grid_coef_layout = layout_at(
            device,
            "local contrast grid coefficients",
            &[
                (0, uniform(true)),
                (5, both()),
                (6, both()),
                (7, SAMPLED),
                (8, SAMPLED),
            ],
        );
        let gain_layout = layout_at(
            device,
            "local contrast gain",
            &[
                (0, uniform(true)),
                (2, both()),
                (9, PICTURE),
                (10, SAMPLED),
                (11, SAMPLED),
                (12, SAMPLED),
            ],
        );
        let top_layout = layout_at(
            device,
            "local contrast structure top",
            &[
                (0, uniform(true)),
                (2, both()),
                (10, SAMPLED),
                (11, SAMPLED),
                (12, SAMPLED),
                (14, SAMPLED),
                (15, SAMPLED),
            ],
        );
        let apply_layout = layout_at(
            device,
            "local contrast apply",
            &[
                (0, uniform(true)),
                (9, PICTURE),
                (10, SAMPLED),
                (11, SAMPLED),
                (12, SAMPLED),
                (13, SAMPLED),
                (14, SAMPLED),
                (15, SAMPLED),
                (16, storage_texture(Rgba16Float, WriteOnly)),
                (17, PICTURE_OUT),
                (18, SAMPLED),
                (19, SAMPLED),
                (20, SAMPLED),
            ],
        );
        let pipeline_layout = |label: &str, l: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            })
        };
        let log_pl = pipeline_layout("local contrast log", &log_layout);
        let plane_pl = pipeline_layout("local contrast plane", &plane_layout);
        let moments_pl = pipeline_layout("local contrast moments", &moments_layout);
        let blocks_pl = pipeline_layout("local contrast blocks", &blocks_layout);
        let coef_pl = pipeline_layout("local contrast coefficients", &coef_layout);
        let grid_coef_pl = pipeline_layout("local contrast grid coefficients", &grid_coef_layout);
        let gain_pl = pipeline_layout("local contrast gain", &gain_layout);
        let top_pl = pipeline_layout("local contrast structure top", &top_layout);
        let apply_pl = pipeline_layout("local contrast apply", &apply_layout);
        let spare = |label: &str, format: wgpu::TextureFormat| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        Self {
            log_lum: pipeline(device, &module, &log_pl, "log_lum"),
            box_rows: pipeline(device, &module, &plane_pl, "box_rows"),
            box_cols: pipeline(device, &module, &plane_pl, "box_cols"),
            kernel_build: Mutex::new(KernelBuild::Behind),
            kernel_worker: Mutex::new(None),
            kernels: Arc::new((Mutex::new(Kernels::default()), Condvar::new())),
            coefficients: pipeline(device, &module, &coef_pl, "coefficients"),
            texture_gain: pipeline(device, &module, &gain_pl, "texture_gain"),
            block_sums: pipeline(device, &module, &blocks_pl, "block_sums"),
            grid_coefficients: pipeline(device, &module, &grid_coef_pl, "grid_coefficients"),
            grid_divide: pipeline(device, &module, &grid_coef_pl, "grid_divide"),
            structure_top: pipeline(device, &module, &top_pl, "structure_top"),
            apply_half: pipeline(device, &module, &apply_pl, "apply_half"),
            apply_full: pipeline(device, &module, &apply_pl, "apply_full"),
            spare_plane: spare("local contrast spare plane", R32Float),
            spare_half: spare("local contrast spare half", Rgba16Float),
            spare_full: picture_texture(
                device,
                "local contrast spare full",
                (1, 1),
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            log_layout,
            plane_layout,
            plane_pl,
            moments_layout,
            moments_pl,
            blocks_layout,
            coef_layout,
            grid_coef_layout,
            gain_layout,
            top_layout,
            apply_layout,
            keep: AtomicBool::new(keep),
            work: Arc::new(Mutex::new(None)),
        }
    }

    /// Sets the policy controlling when radius-specialized box kernels are
    /// compiled; see [`Context::set_local_contrast_kernels`].
    pub(crate) fn set_kernel_build(&self, build: KernelBuild) {
        *self.kernel_build.lock().unwrap_or_else(|e| e.into_inner()) = build;
    }

    /// Returns the compiled specialized pipeline(s) for `(kind, radius)` if
    /// ready. On a cache miss under [`KernelBuild::Behind`], queues compilation
    /// on the background worker thread and returns `None` so the caller can
    /// fall back to the generic dynamic passes.
    fn kernel(
        &self,
        device: &wgpu::Device,
        kind: Kernel,
        radius: u32,
    ) -> Option<Vec<wgpu::ComputePipeline>> {
        let build = *self.kernel_build.lock().unwrap_or_else(|e| e.into_inner());
        if build == KernelBuild::Off {
            return None;
        }
        let layout = match kind {
            Kernel::Box | Kernel::FusedBox => &self.plane_pl,
            Kernel::FusedMoments => &self.moments_pl,
        };
        let (lock, cvar) = &*self.kernels;
        let key = (kind, radius);
        {
            let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
            kernels.clock += 1;
            let now = kernels.clock;
            loop {
                match kernels.slots.get_mut(&key) {
                    Some(Slot::Ready(made, at)) => {
                        *at = now;
                        return Some(made.clone());
                    }
                    Some(Slot::Failed) => return None,
                    Some(Slot::Pending) => {
                        if build != KernelBuild::AtOnce {
                            // Asked for again: to the front of the queue.
                            let queue = &mut kernels.queue;
                            if let Some(at) = queue.iter().position(|j| (j.kind, j.radius) == key) {
                                let job = queue.remove(at);
                                queue.push(job);
                            }
                            return None;
                        }
                        kernels = cvar.wait(kernels).unwrap_or_else(|e| e.into_inner());
                    }
                    None => {
                        kernels.slots.insert(key, Slot::Pending);
                        break;
                    }
                }
            }
        }
        let job = BuildJob {
            device: device.clone(),
            layout: layout.clone(),
            kind,
            radius,
        };
        if build == KernelBuild::AtOnce {
            let made = compile(&self.kernels, &job);
            let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
            kernels.finish(key, made.clone());
            cvar.notify_all();
            return made;
        }
        let queued = self.ensure_worker();
        let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
        if queued {
            kernels.queue.push(job);
        } else if matches!(kernels.slots.get(&key), Some(Slot::Pending)) {
            kernels.slots.remove(&key);
        }
        cvar.notify_all();
        None
    }

    /// Spawns the single background worker on first use. Returns `false` if
    /// spawning fails.
    fn ensure_worker(&self) -> bool {
        let mut slot = self.kernel_worker.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = KernelWorker::spawn(&self.kernels);
        }
        slot.is_some()
    }

    /// Returns whether `(kind, radius)` has finished compiling successfully.
    #[cfg(test)]
    fn holds(&self, kind: Kernel, radius: u32) -> bool {
        let kernels = self.kernels.0.lock().unwrap_or_else(|e| e.into_inner());
        matches!(kernels.slots.get(&(kind, radius)), Some(Slot::Ready(..)))
    }

    /// Returns whether `(kind, radius)` was ever requested (pending, ready, or failed).
    #[cfg(test)]
    fn requested(&self, kind: Kernel, radius: u32) -> bool {
        let kernels = self.kernels.0.lock().unwrap_or_else(|e| e.into_inner());
        kernels.slots.contains_key(&(kind, radius))
    }

    /// Blocks until all queued background kernel compilations finish.
    #[cfg(test)]
    fn wait_for_pending(&self) {
        let (lock, cvar) = &*self.kernels;
        let mut kernels = lock.lock().unwrap_or_else(|e| e.into_inner());
        while kernels.slots.values().any(|s| matches!(s, Slot::Pending)) {
            kernels = cvar.wait(kernels).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Drop the working planes; see [`Context::release`].
    pub(crate) fn release(&self) {
        *self.work.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// A hold of the working planes that lets them go and says their
    /// bytes, for a [`crate::Releaser`].
    pub(crate) fn releaser(&self) -> crate::ReleaseOne {
        let work = self.work.clone();
        Box::new(move || {
            let mut guard = work.lock().unwrap_or_else(|e| e.into_inner());
            let bytes = guard.as_ref().map_or(0, Work::bytes);
            *guard = None;
            bytes
        })
    }

    /// The picture size the kept working set was made for, if one is
    /// kept; see [`Context::kept_sizes`].
    pub(crate) fn kept_size(&self) -> Option<(u32, u32)> {
        let guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|w| (w.width, w.height))
    }

    pub(crate) fn keeps(&self) -> bool {
        self.keep.load(Ordering::Relaxed)
    }

    pub(crate) fn set_keeps(&self, keep: bool) {
        self.keep.store(keep, Ordering::Relaxed);
        if !keep {
            self.release();
        }
    }

    /// The bytes the kept planes take; see [`Context::kept_bytes`].
    pub(crate) fn kept_bytes(&self) -> u64 {
        let guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map_or(0, Work::bytes)
    }
}

/// The working planes for a picture of one size: the reference's
/// `log` and its scratch, and those the run's sliders need beside
/// them: the slope and intercept (`a`, `b`) for Texture or an exact
/// filter, Texture's gain, the coarse grid's planes when Clarity takes
/// the grid at this size, and Structure's top and its own grid.
struct Work {
    width: u32,
    height: u32,
    log: wgpu::Texture,
    tmp: wgpu::Texture,
    a: Option<wgpu::Texture>,
    b: Option<wgpu::Texture>,
    gain: Option<wgpu::Texture>,
    grid: Option<Grid>,
    top: Option<wgpu::Texture>,
    structure_grid: Option<Grid>,
}

/// The coarse grid's planes: the block sums of the log and its
/// square, each block's share of a full block, a window's share
/// (`held`), and a scratch for the box passes.
struct Grid {
    width: u32,
    height: u32,
    step: u32,
    radius: u32,
    mean: wgpu::Texture,
    sq: wgpu::Texture,
    share: wgpu::Texture,
    held: wgpu::Texture,
    tmp: wgpu::Texture,
}

/// Which of the optional planes a run needs.
#[derive(Clone, Copy)]
struct Needs {
    /// The full-size slope and intercept.
    ab: bool,
    gain: bool,
    grid: bool,
    /// Structure's top, Clarity's base.
    top: bool,
    structure_grid: bool,
}

fn plane(device: &wgpu::Device, label: &str, w: u32, h: u32) -> wgpu::Texture {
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
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

impl Grid {
    /// Clarity's grid at this size, or none for its exact filter.
    fn clarity(device: &wgpu::Device, width: u32, height: u32) -> Option<Self> {
        let (_, radius) = reference::radii(width as usize, height as usize);
        let step = reference::clarity_step(radius);
        Self::new(device, width, height, radius, step, "local contrast grid")
    }

    /// Structure's.
    fn structure(device: &wgpu::Device, width: u32, height: u32) -> Option<Self> {
        let radius = reference::structure_radius(width as usize, height as usize);
        let step = reference::structure_step(radius);
        Self::new(
            device,
            width,
            height,
            radius,
            step,
            "local contrast structure grid",
        )
    }

    fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        radius: usize,
        step: usize,
        name: &str,
    ) -> Option<Self> {
        (step > 1).then(|| {
            let radius = reference::coarse_radius(radius, step) as u32;
            let step = step as u32;
            let (gw, gh) = (width.div_ceil(step), height.div_ceil(step));
            let plane = |what: &str| plane(device, &format!("{name} {what}"), gw, gh);
            Grid {
                width: gw,
                height: gh,
                step,
                radius,
                mean: plane("mean"),
                sq: plane("squares"),
                share: plane("share"),
                held: plane("held"),
                tmp: plane("scratch"),
            }
        })
    }

    fn bytes(&self) -> u64 {
        [&self.mean, &self.sq, &self.share, &self.held, &self.tmp]
            .into_iter()
            .map(crate::plumbing::texture_bytes)
            .sum()
    }
}

impl Work {
    fn new(device: &wgpu::Device, width: u32, height: u32, needs: Needs) -> Self {
        let mut work = Self {
            width,
            height,
            log: plane(device, "local contrast log", width, height),
            tmp: plane(device, "local contrast scratch", width, height),
            a: None,
            b: None,
            gain: None,
            grid: None,
            top: None,
            structure_grid: None,
        };
        work.fit(device, needs);
        work
    }

    /// Make the planes `needs` asks for that are missing, and let go
    /// of those it does not.
    fn fit(&mut self, device: &wgpu::Device, needs: Needs) {
        let (w, h) = (self.width, self.height);
        let want = |slot: &mut Option<wgpu::Texture>, on: bool, label: &str| {
            if !on {
                *slot = None;
            } else if slot.is_none() {
                *slot = Some(plane(device, label, w, h));
            }
        };
        want(&mut self.a, needs.ab, "local contrast a");
        want(&mut self.b, needs.ab, "local contrast b");
        want(&mut self.gain, needs.gain, "local contrast texture gain");
        want(&mut self.top, needs.top, "local contrast structure top");
        if !needs.grid {
            self.grid = None;
        } else if self.grid.is_none() {
            self.grid = Grid::clarity(device, w, h);
        }
        if !needs.structure_grid {
            self.structure_grid = None;
        } else if self.structure_grid.is_none() {
            self.structure_grid = Grid::structure(device, w, h);
        }
    }

    fn bytes(&self) -> u64 {
        use crate::plumbing::texture_bytes;
        let grids = [self.grid.as_ref(), self.structure_grid.as_ref()]
            .into_iter()
            .flatten()
            .map(Grid::bytes)
            .sum::<u64>();
        [
            Some(&self.log),
            Some(&self.tmp),
            self.a.as_ref(),
            self.b.as_ref(),
            self.gain.as_ref(),
            self.top.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(texture_bytes)
        .sum::<u64>()
            + grids
    }
}

/// Where the result goes: the viewport's half-float texture, or full
/// floats for the sharpen or a read back.
enum Output<'a> {
    Half(&'a wgpu::Texture),
    Full(&'a wgpu::Texture),
}

/// The box passes a run makes, each a pipeline and a bind group of
/// its source and destination, dispatched on a plane of one size.
struct Passes<'a> {
    ctx: &'a Context,
    base: Params,
}

/// The kernels as [`Paced`] times them.
const LOG: usize = 0;
const ROWS: usize = 1;
const COLS: usize = 2;
const FUSED_BOX: usize = 3;
const MOMENTS: usize = 4;
const COEFFICIENTS: usize = 5;
const GAIN: usize = 6;
const BLOCKS: usize = 7;
const GRID_COEFFICIENTS: usize = 8;
const GRID_DIVIDE: usize = 9;
const TOP: usize = 10;
const APPLY: usize = 11;
const KERNELS: usize = 12;

/// A pixel a workgroup's invocation, sixteen by sixteen.
const PIXELS: f64 = 256.0;

impl Passes<'_> {
    fn group(
        &self,
        paced: &Paced<'_>,
        src: &wgpu::Texture,
        dst: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        self.ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local contrast plane"),
                layout: &self.ctx.local_contrast.plane_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: paced.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view(src)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view(dst)),
                    },
                ],
            })
    }

    /// Separable box mean of `src` into `dst` via `tmp` (`square` sums squared
    /// values). When `specialize` is true, uses (or triggers background
    /// compilation of) the radius-specialized separable pair; callers falling
    /// back while fused small-radius kernels compile pass `false` so no unused
    /// separable kernel is compiled for fused radii.
    fn box_mean(
        &self,
        paced: &mut Paced<'_>,
        (src, tmp, dst): (&wgpu::Texture, &wgpu::Texture, &wgpu::Texture),
        size: [u32; 2],
        radius: u32,
        square: bool,
        specialize: bool,
    ) -> Result<()> {
        let p = &self.ctx.local_contrast;
        let rows = Params {
            size,
            radius,
            square: square as u32,
            ..self.base
        };
        let cols = Params {
            size,
            radius,
            square: 0,
            ..self.base
        };
        let made = specialize
            .then(|| p.kernel(&self.ctx.device, Kernel::Box, radius))
            .flatten();
        let (box_rows, box_cols) = match made.as_deref() {
            Some([rows, cols]) => (rows, cols),
            _ => (&p.box_rows, &p.box_cols),
        };
        // Each output a window's taps.
        let taps = f64::from(2 * radius + 1);
        let group = self.group(paced, src, tmp);
        paced.dispatch(
            ROWS,
            (box_rows, &group),
            (groups(size[0], ROW_TILE), size[1]),
            f64::from(ROW_TILE) * taps,
            &|band| Params { band, ..rows },
        )?;
        let group = self.group(paced, tmp, dst);
        paced.dispatch(
            COLS,
            (box_cols, &group),
            (groups(size[0], COL_W), groups(size[1], COL_H)),
            f64::from(COL_W * COL_H) * taps,
            &|band| Params { band, ..cols },
        )
    }

    /// Single-pass box mean of `src` into `dst` using the fused kernel compiled
    /// for `radius` (`radius <= FUSED_TO_RADIUS`).
    fn box_mean_fused(
        &self,
        paced: &mut Paced<'_>,
        box_mean: &wgpu::ComputePipeline,
        (src, dst): (&wgpu::Texture, &wgpu::Texture),
        size: [u32; 2],
        radius: u32,
    ) -> Result<()> {
        let params = Params {
            size,
            radius,
            ..self.base
        };
        let ((pw, ph), _) = fused_patches(radius);
        let group = self.group(paced, src, dst);
        paced.dispatch(
            FUSED_BOX,
            (box_mean, &group),
            (groups(size[0], pw), groups(size[1], ph)),
            f64::from(pw * ph) * f64::from(2 * radius + 1),
            &|band| Params { band, ..params },
        )
    }

    /// Returns the single-pass `box_mean` pipeline for `radius` if
    /// `radius <= FUSED_TO_RADIUS` and it is ready.
    fn fused_box(&self, radius: u32) -> Option<wgpu::ComputePipeline> {
        self.fused_kernel(Kernel::FusedBox, radius)
    }

    /// Returns `(moments, box_mean)` for `radius` if `radius <= FUSED_TO_RADIUS`
    /// and both are ready, requesting both so they are queued together.
    fn fused(&self, radius: u32) -> Option<(wgpu::ComputePipeline, wgpu::ComputePipeline)> {
        let moments = self.fused_kernel(Kernel::FusedMoments, radius);
        let box_mean = self.fused_kernel(Kernel::FusedBox, radius);
        moments.zip(box_mean)
    }

    fn fused_kernel(&self, kind: Kernel, radius: u32) -> Option<wgpu::ComputePipeline> {
        if radius > FUSED_TO_RADIUS {
            return None;
        }
        let made = self
            .ctx
            .local_contrast
            .kernel(&self.ctx.device, kind, radius)?;
        made.into_iter().next()
    }

    /// The reference's `guided_filter` of `input` by itself at full
    /// size: the averaged intercept left in `a` and the averaged slope
    /// in `b`, for the base `a + b * input` to be taken where it is
    /// read.
    fn guided_filter(
        &self,
        paced: &mut Paced<'_>,
        input: &wgpu::Texture,
        work: &Work,
        size: [u32; 2],
        radius: u32,
        epsilon: f32,
    ) -> Result<()> {
        let p = &self.ctx.local_contrast;
        let (a, b) = match (work.a.as_ref(), work.b.as_ref()) {
            (Some(a), Some(b)) => (a, b),
            _ => unreachable!("the run's needs made the slope and intercept"),
        };
        // Use the single-pass fused kernels when ready; otherwise fall back to
        // separable passes (without compiling a specialized separable kernel
        // for fused radii).
        if let Some((moments, box_mean)) = self.fused(radius) {
            // Compute per-window intercept (`work.tmp`) and slope (`a`) in one
            // pass, then average each over windows into `a` and `b`.
            let view = |t: &wgpu::Texture| t.create_view(&Default::default());
            let group = self
                .ctx
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("local contrast moments"),
                    layout: &p.moments_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: paced.binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&view(input)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&view(&work.tmp)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(&view(a)),
                        },
                    ],
                });
            let params = Params {
                size,
                radius,
                epsilon,
                ..self.base
            };
            let (_, (pw, ph)) = fused_patches(radius);
            paced.dispatch(
                MOMENTS,
                (&moments, &group),
                (groups(size[0], pw), groups(size[1], ph)),
                f64::from(pw * ph) * f64::from(2 * radius + 1),
                &|band| Params { band, ..params },
            )?;
            self.box_mean_fused(paced, &box_mean, (a, b), size, radius)?;
            return self.box_mean_fused(paced, &box_mean, (&work.tmp, a), size, radius);
        }
        let specialize = radius > FUSED_TO_RADIUS;
        // a: the mean; b: the mean of the squares.
        self.box_mean(
            paced,
            (input, &work.tmp, a),
            size,
            radius,
            false,
            specialize,
        )?;
        self.box_mean(paced, (input, &work.tmp, b), size, radius, true, specialize)?;
        // b: the slope; a: the intercept.
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let coef = self
            .ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local contrast coefficients"),
                layout: &p.coef_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: paced.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(&view(a)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&view(b)),
                    },
                ],
            });
        let params = Params {
            size,
            epsilon,
            ..self.base
        };
        paced.dispatch(
            COEFFICIENTS,
            (&p.coefficients, &coef),
            (groups(size[0], 16), groups(size[1], 16)),
            PIXELS,
            &|band| Params { band, ..params },
        )?;
        // Each averaged over the windows.
        self.box_mean(paced, (b, &work.tmp, b), size, radius, false, specialize)?;
        self.box_mean(paced, (a, &work.tmp, a), size, radius, false, specialize)
    }

    /// The reference's `coarse_guided_filter`'s stages on the grid:
    /// the averaged slope left in `grid.sq` and the averaged intercept
    /// in `grid.mean`, over the pixels their windows hold, for the
    /// apply to take back to full size.
    fn coarse_guided_filter(
        &self,
        paced: &mut Paced<'_>,
        input: &wgpu::Texture,
        grid: &Grid,
        full: [u32; 2],
        epsilon: f32,
    ) -> Result<()> {
        let p = &self.ctx.local_contrast;
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let size = [grid.width, grid.height];
        let tiles = (groups(size[0], 16), groups(size[1], 16));
        let blocks = self
            .ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local contrast blocks"),
                layout: &p.blocks_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: paced.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view(input)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view(&grid.mean)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&view(&grid.sq)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&view(&grid.share)),
                    },
                ],
            });
        let params = Params {
            size: full,
            grid: size,
            step: grid.step,
            ..self.base
        };
        // A block's pixels an invocation.
        paced.dispatch(
            BLOCKS,
            (&p.block_sums, &blocks),
            tiles,
            PIXELS * f64::from(grid.step).powi(2),
            &|band| Params { band, ..params },
        )?;
        // A window's pixels as a share of its blocks, then the
        // filter's first stages on the grid.
        let r = grid.radius;
        self.box_mean(
            paced,
            (&grid.share, &grid.tmp, &grid.held),
            size,
            r,
            false,
            true,
        )?;
        self.box_mean(
            paced,
            (&grid.mean, &grid.tmp, &grid.mean),
            size,
            r,
            false,
            true,
        )?;
        self.box_mean(paced, (&grid.sq, &grid.tmp, &grid.sq), size, r, false, true)?;
        let coef = self
            .ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local contrast grid coefficients"),
                layout: &p.grid_coef_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: paced.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(&view(&grid.mean)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&view(&grid.sq)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&view(&grid.held)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(&view(&grid.share)),
                    },
                ],
            });
        let params = Params {
            size,
            epsilon,
            ..self.base
        };
        paced.dispatch(
            GRID_COEFFICIENTS,
            (&p.grid_coefficients, &coef),
            tiles,
            PIXELS,
            &|band| Params { band, ..params },
        )?;
        self.box_mean(paced, (&grid.sq, &grid.tmp, &grid.sq), size, r, false, true)?;
        self.box_mean(
            paced,
            (&grid.mean, &grid.tmp, &grid.mean),
            size,
            r,
            false,
            true,
        )?;
        paced.dispatch(
            GRID_DIVIDE,
            (&p.grid_divide, &coef),
            tiles,
            PIXELS,
            &|band| Params { band, ..params },
        )
    }
}

impl Context {
    /// Sets when radius-specialized local-contrast box kernels are compiled
    /// ([`KernelBuild`], default [`KernelBuild::Behind`]). Already-compiled
    /// kernels remain cached and are used whenever `build != KernelBuild::Off`.
    pub fn set_local_contrast_kernels(&self, build: KernelBuild) {
        self.local_contrast.set_kernel_build(build);
    }

    /// Every band of the local contrast's dispatches `rows` rows of
    /// workgroups, each alone in its submission (none: as many as
    /// [`crate::SUBMIT_BUDGET`] holds), for a test: the picture must not
    /// depend on them.
    #[doc(hidden)]
    pub fn local_contrast_rows_a_submission(&self, rows: Option<u32>) {
        self.local_contrast_pace.force_rows(rows);
    }

    /// How the local contrast's runs since the last call were split.
    #[doc(hidden)]
    pub fn take_local_contrast_run(&self) -> PacedRun {
        self.local_contrast_pace.take_run()
    }

    /// [`greycard_core::develop::local_contrast::local_contrast`] on a
    /// picture already on the GPU: the result a new [`Image`] for the
    /// sharpen to read, in full floats, with its own threshold to find.
    /// The stats come back as the reference gives them.
    pub fn local_contrast(
        &self,
        image: &Image,
        options: &LocalContrastOptions,
        clip_level: f32,
    ) -> Result<(Image, LocalContrastStats)> {
        let (w, h) = (image.width, image.height);
        self.scoped("the local contrast", || {
            let texture = picture_texture(
                &self.device,
                "after the local contrast, full floats",
                (w, h),
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            );
            let stats =
                self.local_contrast_into(image, options, clip_level, Output::Full(&texture))?;
            Ok((
                Image {
                    texture,
                    width: w,
                    height: h,
                    threshold: OnceLock::new(),
                },
                stats,
            ))
        })
    }

    /// The same, the result into `out`, a texture from
    /// [`Context::viewport_texture`] of the picture's size, its alpha
    /// zero: for the viewport when the sharpen is off.
    pub fn local_contrast_to_viewport(
        &self,
        image: &Image,
        options: &LocalContrastOptions,
        clip_level: f32,
        out: &wgpu::Texture,
    ) -> Result<LocalContrastStats> {
        if out.width() != image.width || out.height() != image.height {
            return Err(Error::Unsupported(format!(
                "a {}x{} output for a {}x{} picture",
                out.width(),
                out.height(),
                image.width,
                image.height
            )));
        }
        self.scoped("the local contrast", || {
            self.local_contrast_into(image, options, clip_level, Output::Half(out))
        })
    }

    /// The reference's own signature: the local contrast on a working
    /// image in place. Uploads, runs and reads back, so it is for the
    /// CLI and the tests, not a slider.
    pub fn local_contrast_image(
        &self,
        image: &mut WorkingImage,
        options: &LocalContrastOptions,
        clip_level: f32,
    ) -> Result<LocalContrastStats> {
        let uploaded = self.upload(image)?;
        let (out, stats) = self.local_contrast(&uploaded, options, clip_level)?;
        *image = self.download(&out)?;
        Ok(stats)
    }

    fn local_contrast_into(
        &self,
        image: &Image,
        options: &LocalContrastOptions,
        clip_level: f32,
        out: Output<'_>,
    ) -> Result<LocalContrastStats> {
        let p = &self.local_contrast;
        let (w, h) = (image.width, image.height);
        let (texture_radius, clarity_radius) = reference::radii(w as usize, h as usize);
        let structure_radius = reference::structure_radius(w as usize, h as usize);
        let stats = LocalContrastStats {
            texture_radius,
            clarity_radius,
            structure_radius,
        };
        let step = reference::clarity_step(clarity_radius);
        let structure_step = reference::structure_step(structure_radius);
        let reach = |radius: usize, step: usize| {
            if step > 1 {
                reference::coarse_radius(radius, step)
            } else {
                radius
            }
        };
        let widest = texture_radius
            .max(reach(clarity_radius, step))
            .max(reach(structure_radius, structure_step));
        // Not reached on a picture any device takes; see MAX_RADIUS.
        if widest > MAX_RADIUS {
            return Err(Error::Unsupported(format!(
                "a box radius of {widest} pixels; the shader takes up to {MAX_RADIUS}"
            )));
        }
        let texture_on = options.texture != 0.0;
        let clarity_on = options.clarity != 0.0;
        let structure_on = options.structure != 0.0;
        // Structure's top is Clarity's base, so Clarity's filter runs
        // for either.
        let clarity_filter = clarity_on || structure_on;
        let needs = Needs {
            ab: texture_on
                || (clarity_filter && step == 1)
                || (structure_on && structure_step == 1),
            gain: texture_on,
            grid: clarity_filter && step > 1,
            top: structure_on,
            structure_grid: structure_on && structure_step > 1,
        };

        // The planes this run needs: on a discrete GPU those kept from
        // the last run, made up to this run's needs; else made for this
        // run alone, and let go once it is submitted (the device keeps
        // them alive until it has run).
        let mut guard = p.work.lock().unwrap_or_else(|e| e.into_inner());
        let mut own = None;
        let work: &Work = if p.keeps() {
            match guard.as_mut() {
                Some(work) if work.width == w && work.height == h => work.fit(&self.device, needs),
                _ => {
                    *guard = None;
                    *guard = Some(Work::new(&self.device, w, h, needs));
                }
            }
            guard.as_ref().expect("made, or kept")
        } else {
            *guard = None;
            own.insert(Work::new(&self.device, w, h, needs))
        };

        let shadow = options.shadow_fade();
        let highlight = reference::CLARITY_HIGHLIGHT_FADE;
        let base = Params {
            size: [w, h],
            clip_level,
            has_clip: clip_level.is_finite() as u32,
            luma: [
                reference::LUMA[0],
                reference::LUMA[1],
                reference::LUMA[2],
                reference::MID_GREY,
            ],
            fade: [shadow.0, shadow.1, highlight.0, highlight.1],
            floor: options.floor(),
            clip_fade: reference::CLIP_FADE,
            knee: reference::STRUCTURE_KNEE,
            texture_knee: reference::TEXTURE_KNEE,
            ..Default::default()
        };
        let mut paced = Paced::new(
            self,
            "local contrast",
            &self.local_contrast_pace,
            KERNELS,
            64,
        );
        let passes = Passes { ctx: self, base };
        let size = [w, h];
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let or_spare = |t: Option<&'_ wgpu::Texture>| view(t.unwrap_or(&p.spare_plane));

        let mut mode = 0;
        {
            // The log luminance, once, from the picture before either
            // band.
            let log = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local contrast log"),
                layout: &p.log_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: paced.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view(&work.log)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: wgpu::BindingResource::TextureView(&picture_view(&image.texture)),
                    },
                ],
            });
            paced.dispatch(
                LOG,
                (&p.log_lum, &log),
                (groups(w, 16), groups(h, 16)),
                PIXELS,
                &|band| Params { band, ..base },
            )?;
            if texture_on {
                mode |= MODE_TEXTURE;
                let k = options.texture.clamp(-1.0, 1.0) * reference::TEXTURE_GAIN;
                passes.guided_filter(
                    &mut paced,
                    &work.log,
                    work,
                    size,
                    texture_radius as u32,
                    reference::TEXTURE_EPSILON,
                )?;
                let gain = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("local contrast gain"),
                    layout: &p.gain_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: paced.binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&or_spare(
                                work.gain.as_ref(),
                            )),
                        },
                        wgpu::BindGroupEntry {
                            binding: 9,
                            resource: wgpu::BindingResource::TextureView(&picture_view(
                                &image.texture,
                            )),
                        },
                        wgpu::BindGroupEntry {
                            binding: 10,
                            resource: wgpu::BindingResource::TextureView(&view(&work.log)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 11,
                            resource: wgpu::BindingResource::TextureView(&or_spare(
                                work.a.as_ref(),
                            )),
                        },
                        wgpu::BindGroupEntry {
                            binding: 12,
                            resource: wgpu::BindingResource::TextureView(&or_spare(
                                work.b.as_ref(),
                            )),
                        },
                    ],
                });
                paced.dispatch(
                    GAIN,
                    (&p.texture_gain, &gain),
                    (groups(w, 16), groups(h, 16)),
                    PIXELS,
                    &|band| Params { k, band, ..base },
                )?;
            }
            if clarity_filter {
                if clarity_on {
                    mode |= MODE_CLARITY;
                }
                // The log is done with: low-passed in place, it is the
                // top of Clarity's band, and the guided filter of it
                // the bottom.
                let radius = texture_radius as u32;
                if let Some(box_mean) = passes.fused_box(radius) {
                    let (log, tmp) = (&work.log, &work.tmp);
                    passes.box_mean_fused(&mut paced, &box_mean, (log, tmp), size, radius)?;
                    passes.box_mean_fused(&mut paced, &box_mean, (tmp, log), size, radius)?;
                } else {
                    let specialize = radius > FUSED_TO_RADIUS;
                    for _ in 0..2 {
                        passes.box_mean(
                            &mut paced,
                            (&work.log, &work.tmp, &work.log),
                            size,
                            radius,
                            false,
                            specialize,
                        )?;
                    }
                }
                match work.grid.as_ref() {
                    Some(grid) => {
                        mode |= MODE_COARSE;
                        passes.coarse_guided_filter(
                            &mut paced,
                            &work.log,
                            grid,
                            size,
                            reference::CLARITY_EPSILON,
                        )?;
                    }
                    None => passes.guided_filter(
                        &mut paced,
                        &work.log,
                        work,
                        size,
                        clarity_radius as u32,
                        reference::CLARITY_EPSILON,
                    )?,
                }
            }
            let top = work.top.as_ref();
            if let Some(top) = top {
                // Clarity's base into a plane of its own, Structure's
                // top, and its guided filter of that: exact into the
                // slope and intercept, whose Clarity coefficients the
                // apply no longer reads, or on Structure's own grid.
                mode |= MODE_STRUCTURE;
                let view = |t: &wgpu::Texture| t.create_view(&Default::default());
                let (grid_intercept, grid_slope, grid_step) = match work.grid.as_ref() {
                    Some(g) => (&g.mean, &g.sq, g.step),
                    None => (&p.spare_plane, &p.spare_plane, 1),
                };
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("local contrast structure top"),
                    layout: &p.top_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: paced.binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&view(top)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 10,
                            resource: wgpu::BindingResource::TextureView(&view(&work.log)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 11,
                            resource: wgpu::BindingResource::TextureView(&or_spare(
                                work.a.as_ref(),
                            )),
                        },
                        wgpu::BindGroupEntry {
                            binding: 12,
                            resource: wgpu::BindingResource::TextureView(&or_spare(
                                work.b.as_ref(),
                            )),
                        },
                        wgpu::BindGroupEntry {
                            binding: 14,
                            resource: wgpu::BindingResource::TextureView(&view(grid_intercept)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 15,
                            resource: wgpu::BindingResource::TextureView(&view(grid_slope)),
                        },
                    ],
                });
                let top_mode = mode & MODE_COARSE;
                paced.dispatch(
                    TOP,
                    (&p.structure_top, &group),
                    (groups(w, 16), groups(h, 16)),
                    PIXELS,
                    &|band| Params {
                        mode: top_mode,
                        step: grid_step,
                        band,
                        ..base
                    },
                )?;
                match work.structure_grid.as_ref() {
                    Some(grid) => {
                        mode |= MODE_STRUCTURE_COARSE;
                        passes.coarse_guided_filter(
                            &mut paced,
                            top,
                            grid,
                            size,
                            reference::STRUCTURE_EPSILON,
                        )?;
                    }
                    None => passes.guided_filter(
                        &mut paced,
                        top,
                        work,
                        size,
                        structure_radius as u32,
                        reference::STRUCTURE_EPSILON,
                    )?,
                }
            }
            // The gains onto the picture.
            let k = options.clarity.clamp(-1.0, 1.0) * reference::CLARITY_GAIN;
            let structure_k = options.structure.clamp(-1.0, 1.0) * reference::STRUCTURE_GAIN;
            let (out_half, out_full) = match out {
                Output::Half(t) => (t, &p.spare_full),
                Output::Full(t) => (&p.spare_half, t),
            };
            let (grid_intercept, grid_slope, step) = match work.grid.as_ref() {
                Some(g) => (&g.mean, &g.sq, g.step),
                None => (&p.spare_plane, &p.spare_plane, 1),
            };
            let (structure_intercept, structure_slope, structure_step) =
                match work.structure_grid.as_ref() {
                    Some(g) => (&g.mean, &g.sq, g.step),
                    None => (&p.spare_plane, &p.spare_plane, 1),
                };
            let apply = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local contrast apply"),
                layout: &p.apply_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: paced.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: wgpu::BindingResource::TextureView(&picture_view(&image.texture)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 10,
                        resource: wgpu::BindingResource::TextureView(&view(&work.log)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 11,
                        resource: wgpu::BindingResource::TextureView(&or_spare(work.a.as_ref())),
                    },
                    wgpu::BindGroupEntry {
                        binding: 12,
                        resource: wgpu::BindingResource::TextureView(&or_spare(work.b.as_ref())),
                    },
                    wgpu::BindGroupEntry {
                        binding: 13,
                        resource: wgpu::BindingResource::TextureView(&or_spare(work.gain.as_ref())),
                    },
                    wgpu::BindGroupEntry {
                        binding: 14,
                        resource: wgpu::BindingResource::TextureView(&view(grid_intercept)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 15,
                        resource: wgpu::BindingResource::TextureView(&view(grid_slope)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 16,
                        resource: wgpu::BindingResource::TextureView(&view(out_half)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 17,
                        resource: wgpu::BindingResource::TextureView(&picture_view(out_full)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 18,
                        resource: wgpu::BindingResource::TextureView(&or_spare(top)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 19,
                        resource: wgpu::BindingResource::TextureView(&view(structure_intercept)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 20,
                        resource: wgpu::BindingResource::TextureView(&view(structure_slope)),
                    },
                ],
            });
            let apply_pipeline = match out {
                Output::Half(_) => &p.apply_half,
                Output::Full(_) => &p.apply_full,
            };
            paced.dispatch(
                APPLY,
                (apply_pipeline, &apply),
                (groups(w, 16), groups(h, 16)),
                PIXELS,
                &|band| Params {
                    k,
                    mode,
                    step,
                    structure_k,
                    structure_step,
                    band,
                    ..base
                },
            )?;
        }
        paced.submit();
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device, so a typo is
    /// found by the suite and not by a black viewport.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = with_halves!("local_contrast.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("local_contrast.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("local_contrast.wgsl: {e:?}"));
    }

    /// The uniform's fields sit where the WGSL `Params` puts them.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, radius), 8);
        assert_eq!(offset_of!(Params, square), 12);
        assert_eq!(offset_of!(Params, epsilon), 16);
        assert_eq!(offset_of!(Params, k), 20);
        assert_eq!(offset_of!(Params, clip_level), 24);
        assert_eq!(offset_of!(Params, has_clip), 28);
        assert_eq!(offset_of!(Params, grid), 32);
        assert_eq!(offset_of!(Params, step), 40);
        assert_eq!(offset_of!(Params, mode), 44);
        assert_eq!(offset_of!(Params, luma), 48);
        assert_eq!(offset_of!(Params, fade), 64);
        assert_eq!(offset_of!(Params, floor), 80);
        assert_eq!(offset_of!(Params, clip_fade), 84);
        assert_eq!(offset_of!(Params, structure_k), 88);
        assert_eq!(offset_of!(Params, structure_step), 92);
        assert_eq!(offset_of!(Params, knee), 96);
        assert_eq!(offset_of!(Params, band), 104);
        assert_eq!(std::mem::size_of::<Params>(), 112);
        // And the shader's struct is the same size.
        let source = with_halves!("local_contrast.wgsl");
        let module = naga::front::wgsl::parse_str(source).expect("the shader parses");
        let mut layouter = naga::proc::Layouter::default();
        layouter
            .update(module.to_ctx())
            .expect("the shader lays out");
        let (handle, _) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("the shader's Params");
        assert_eq!(
            layouter[handle].size as usize,
            std::mem::size_of::<Params>()
        );
        // Verify specialized box/fused templates match the leading prefix of `Params`.
        for (name, wgsl, expected_fields) in [
            (
                "local_contrast_box.wgsl",
                super::box_source(1),
                &[("size", 0u32), ("radius", 8), ("square", 12), ("band", 104)][..],
            ),
            (
                "local_contrast_fused_box.wgsl",
                super::fused_box_source(1),
                &[("size", 0u32), ("radius", 8), ("square", 12), ("band", 104)][..],
            ),
            (
                "local_contrast_fused_moments.wgsl",
                super::fused_moments_source(1),
                &[
                    ("size", 0u32),
                    ("radius", 8),
                    ("square", 12),
                    ("epsilon", 16),
                    ("band", 104),
                ][..],
            ),
        ] {
            let module = naga::front::wgsl::parse_str(&wgsl)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(&wgsl)));
            let (_, ty) = module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some("Params"))
                .unwrap_or_else(|| panic!("{name} missing Params"));
            let naga::TypeInner::Struct { members, .. } = &ty.inner else {
                panic!("{name} Params is not a struct");
            };
            for &(field, offset) in expected_fields {
                let member = members
                    .iter()
                    .find(|m| m.name.as_deref() == Some(field))
                    .unwrap_or_else(|| panic!("{name} missing Params.{field}"));
                assert_eq!(member.offset, offset, "{name} Params.{field} offset");
            }
        }
    }

    /// Verifies that both the specialized shaders' workgroup storage (16 KiB
    /// budget) and the generic `line`/`column` arrays in `local_contrast.wgsl`
    /// hold windows up to `MAX_RADIUS`.
    #[test]
    fn the_tiles_hold_the_widest_window() {
        use super::{COL_H, COL_W, MAX_RADIUS, ROW_TILE, WORKGROUP_FLOATS};
        let r = MAX_RADIUS as u32;
        assert!(ROW_TILE + 2 * r <= WORKGROUP_FLOATS);
        assert!(COL_W * (COL_H + 2 * r) <= WORKGROUP_FLOATS);
        assert!(ROW_TILE + 2 * r <= 512);
        assert!(COL_W * (COL_H + 2 * r) <= 2304);
    }

    /// Validates radius-specialized box and fused shaders across representative
    /// radii through `MAX_RADIUS` without requiring a GPU adapter.
    #[test]
    fn the_kernels_made_for_a_radius_parse_and_validate() {
        use super::{
            FUSED_TO_RADIUS, MAX_RADIUS, box_source, fused_box_source, fused_moments_source,
        };
        let check = |what: &str, source: String| {
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|e| panic!("{what}:\n{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        };
        for radius in [0, 1, 3, 8, 37, 63, MAX_RADIUS as u32] {
            check(&format!("box passes (radius={radius})"), box_source(radius));
        }
        for radius in 0..=FUSED_TO_RADIUS {
            check(
                &format!("fused box pass (radius={radius})"),
                fused_box_source(radius),
            );
            check(
                &format!("fused moments pass (radius={radius})"),
                fused_moments_source(radius),
            );
        }
    }

    /// Verifies that the default `KernelBuild::Behind` policy queues specialized
    /// fused kernels in the background without compiling unused separable `Box`
    /// kernels for fused radii, and that the fallback and specialized runs
    /// produce bit-identical output.
    #[test]
    fn background_kernel_build_matches_dynamic_fallback() {
        use super::{Kernel, LocalContrastOptions, WorkingImage};
        let ctx = match crate::Context::own() {
            Ok(ctx) => ctx,
            Err(e) => {
                let why = format!("local contrast background build skipped ({e})");
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "{why} and GREYCARD_REQUIRE_GPU is set"
                );
                eprintln!("SKIPPED: {why}");
                return;
            }
        };
        // Minimum fused radii: Texture r = 2, Clarity r = 8.
        let (w, h) = (96, 64);
        let mut image = WorkingImage::new(w, h);
        for (i, v) in image.data.iter_mut().enumerate() {
            let (x, y) = ((i / 3 % w) as f32, (i / 3 / w) as f32);
            *v = 0.3 + 0.2 * (x * 0.37).sin() * (y * 0.23).cos() + 0.01 * (i % 3) as f32;
        }
        let options = LocalContrastOptions {
            texture: 0.4,
            clarity: 0.35,
            structure: 0.0,
            ..Default::default()
        };
        let run = || {
            let mut out = image.clone();
            ctx.local_contrast_image(&mut out, &options, 2.0)
                .expect("GPU local contrast runs");
            out
        };
        let wanted = [
            (Kernel::FusedMoments, 2),
            (Kernel::FusedBox, 2),
            (Kernel::FusedMoments, 8),
            (Kernel::FusedBox, 8),
        ];
        let first = run();
        ctx.local_contrast.wait_for_pending();
        for (kind, radius) in wanted {
            assert!(
                ctx.local_contrast.holds(kind, radius),
                "expected {kind:?} at radius {radius} to be compiled"
            );
        }
        // Fallback for fused radii must use the generic passes directly rather
        // than compiling unused specialized separable `Box` pipelines.
        for radius in [2, 8] {
            assert!(
                !ctx.local_contrast.requested(Kernel::Box, radius),
                "unexpected separable Box build requested for fused radius {radius}"
            );
        }
        let later = run();
        let differ = first
            .data
            .iter()
            .zip(&later.data)
            .filter(|(a, b)| a.to_bits() != b.to_bits())
            .count();
        assert_eq!(differ, 0, "{differ} samples differ");
    }

    /// A context for the worker's tests, or `None` where there is no GPU and
    /// none is required.
    fn worker_context(what: &str) -> Option<crate::Context> {
        match crate::Context::own() {
            Ok(ctx) => Some(ctx),
            Err(e) => {
                let why = format!("{what} skipped ({e})");
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "{why} and GREYCARD_REQUIRE_GPU is set"
                );
                eprintln!("SKIPPED: {why}");
                None
            }
        }
    }

    fn set_paused(pipelines: &super::Pipelines, paused: bool) {
        let (lock, cvar) = &*pipelines.kernels;
        lock.lock().unwrap().paused = paused;
        cvar.notify_all();
    }

    fn started(shared: &super::Shared) -> Vec<(super::Kernel, u32)> {
        shared.0.lock().unwrap().started.clone()
    }

    /// Dropping the op's pipelines with jobs queued starts none of them: the
    /// drop waits for the one build in hand at most, however long the queue.
    #[test]
    fn a_drop_starts_no_queued_build() {
        use super::{Kernel, Pipelines};
        let Some(ctx) = worker_context("the worker's drop") else {
            return;
        };
        let pipelines = Pipelines::new(&ctx.device, false);
        set_paused(&pipelines, true);
        for radius in 9..17 {
            assert!(pipelines.kernel(&ctx.device, Kernel::Box, radius).is_none());
        }
        let shared = std::sync::Arc::clone(&pipelines.kernels);
        assert_eq!(shared.0.lock().unwrap().queue.len(), 8);
        // Let the worker go as the drop comes, so a worker that drained its
        // queue would build all eight.
        shared.0.lock().unwrap().paused = false;
        drop(pipelines);
        assert!(started(&shared).len() <= 1, "{:?}", started(&shared));
    }

    /// The newest job is built first, and one asked for again goes back to
    /// the front of the queue.
    #[test]
    fn the_newest_job_is_built_first() {
        use super::{Kernel, KernelBuild};
        let Some(ctx) = worker_context("the worker's order") else {
            return;
        };
        let p = &ctx.local_contrast;
        p.set_kernel_build(KernelBuild::Behind);
        set_paused(p, true);
        for radius in [9, 10, 11] {
            assert!(p.kernel(&ctx.device, Kernel::Box, radius).is_none());
        }
        assert!(p.kernel(&ctx.device, Kernel::Box, 9).is_none());
        set_paused(p, false);
        p.wait_for_pending();
        let order: Vec<u32> = started(&p.kernels).iter().map(|(_, r)| *r).collect();
        assert_eq!(order, [9, 11, 10]);
    }

    /// A build that panics leaves its key failed, not pending: a waiter
    /// returns, the key is never built again, and the worker goes on.
    #[test]
    fn a_panicking_build_ends_failed() {
        use super::{Kernel, KernelBuild, PANICS_AT, Slot};
        let Some(ctx) = worker_context("the worker's panic") else {
            return;
        };
        let p = &ctx.local_contrast;
        let failed = |radius| {
            matches!(
                p.kernels
                    .0
                    .lock()
                    .unwrap()
                    .slots
                    .get(&(Kernel::Box, radius)),
                Some(Slot::Failed)
            )
        };
        // On the worker.
        p.set_kernel_build(KernelBuild::Behind);
        assert!(p.kernel(&ctx.device, Kernel::Box, PANICS_AT).is_none());
        p.wait_for_pending();
        assert!(failed(PANICS_AT));
        assert!(p.kernel(&ctx.device, Kernel::Box, PANICS_AT).is_none());
        assert!(p.kernel(&ctx.device, Kernel::Box, 9).is_none());
        p.wait_for_pending();
        assert!(p.holds(Kernel::Box, 9), "the worker went on");
        // At once, on the caller's thread.
        p.set_kernel_build(KernelBuild::AtOnce);
        let key = (Kernel::FusedBox, PANICS_AT);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            p.kernel(&ctx.device, key.0, key.1)
        }));
        assert!(unwound.is_err());
        assert!(matches!(
            p.kernels.0.lock().unwrap().slots.get(&key),
            Some(Slot::Failed)
        ));
        assert!(p.kernel(&ctx.device, key.0, key.1).is_none());
        p.wait_for_pending();
        let tries = started(&p.kernels)
            .iter()
            .filter(|(_, r)| *r == PANICS_AT)
            .count();
        assert_eq!(tries, 2, "each failed key built once");
    }

    /// Past `MOST_KEPT`, the kernel asked for least recently is let go and
    /// built again when asked for; a failed key is neither counted nor let go.
    #[test]
    fn the_cap_lets_the_oldest_go() {
        use super::{Kernel, KernelBuild, MOST_KEPT, PANICS_AT, Slot};
        let Some(ctx) = worker_context("the kept kernels' cap") else {
            return;
        };
        let p = &ctx.local_contrast;
        p.set_kernel_build(KernelBuild::AtOnce);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            p.kernel(&ctx.device, Kernel::Box, PANICS_AT)
        }));
        let radii = 9..9 + MOST_KEPT as u32;
        for radius in radii.clone() {
            assert!(p.kernel(&ctx.device, Kernel::Box, radius).is_some());
        }
        // Radius 9 asked for again, so 10 is now the oldest.
        assert!(p.kernel(&ctx.device, Kernel::Box, 9).is_some());
        let next = radii.end;
        assert!(p.kernel(&ctx.device, Kernel::Box, next).is_some());
        let built = || {
            p.kernels
                .0
                .lock()
                .unwrap()
                .slots
                .values()
                .filter(|s| matches!(s, Slot::Ready(..)))
                .count()
        };
        assert_eq!(built(), MOST_KEPT);
        assert!(p.holds(Kernel::Box, 9));
        assert!(!p.holds(Kernel::Box, 10));
        assert!(p.requested(Kernel::Box, PANICS_AT), "the failed key stays");
        let builds_of = |radius| {
            started(&p.kernels)
                .iter()
                .filter(|(_, r)| *r == radius)
                .count()
        };
        assert_eq!(builds_of(10), 1);
        assert!(p.kernel(&ctx.device, Kernel::Box, 10).is_some());
        assert_eq!(builds_of(10), 2, "the let-go kernel built again");
        assert!(p.kernel(&ctx.device, Kernel::Box, PANICS_AT).is_none());
        assert_eq!(builds_of(PANICS_AT), 1, "the failed key never again");
        assert_eq!(built(), MOST_KEPT);
    }

    /// Verifies fused workgroup patches fit within the 16 KiB shared-memory
    /// budget and divide evenly by the 256-thread workgroup size.
    #[test]
    fn the_one_pass_patches_fit_a_workgroups_memory() {
        use super::{FUSED_TO_RADIUS, WORKGROUP_FLOATS, fused_patches};
        for radius in 0..=FUSED_TO_RADIUS {
            let (b, m) = fused_patches(radius);
            for ((pw, ph), row_arrays) in [(b, 1), (m, 2)] {
                let cells =
                    (pw + 2 * radius) * (ph + 2 * radius) + row_arrays * pw * (ph + 2 * radius);
                assert!(cells <= WORKGROUP_FLOATS, "radius {radius}: {cells} floats");
                assert_eq!(pw * ph % 256, 0, "radius {radius}");
            }
        }
    }
}
