//! greycard-gpu: GPU implementations of greycard-core's engine ops.
//!
//! Every op here has its CPU reference in greycard-core (notes §5),
//! and is held to it by a test that runs both on the same picture and
//! states the tolerance. The reference stays the export's path; this
//! crate is the accelerator for the viewport, where an op re-runs on
//! a slider.
//!
//! A [`Context`] is built either from a device and queue the caller
//! already has (the editor's, which the viewport shares) or from an
//! adapter of its own (the CLI and the tests). greycard-core never
//! sees wgpu; that boundary is this crate's reason to exist.
//!
//! The ops so far: the capture sharpening ([`Context::sharpen`]), the
//! lateral chromatic aberration correction on Bayer and X-Trans
//! ([`Context::correct_ca`]),
//! the lens correction ([`Context::correct_lenses`]), the defringe
//! ([`Context::defringe`]), the profiled denoise
//! ([`Context::denoise_profiled`]), the local contrast
//! ([`Context::local_contrast`]), the dehaze's block sums and apply
//! ([`Context::dehaze_reduced`], [`Context::dehaze`]), its fit staying
//! the reference's on the CPU, the effects' block sums and apply
//! ([`Context::effects`]), their blur staying the reference's on the
//! CPU, the lens blur and the depth's upsample it reads
//! ([`Context::lens_blur_of`]), and the Bayer demosaics: AMaZE
//! ([`Context::demosaic_amaze`]), RCD, VNG4, and their duals
//! ([`Context::demosaic_rcd`], [`Context::demosaic_vng4`],
//! [`Context::demosaic_rcd_dual`]), and Markesteijn's and
//! Mimizan's on X-Trans ([`Context::demosaic_markesteijn`],
//! [`Context::demosaic_mimizan`]); and the film simulation's
//! per-pixel model, greycard-film's rather than greycard-core's
//! ([`Context::film`]), and its whole print with the spatial passes
//! ([`Context::film_print`]); and the viewport's picture shrunk before
//! it is read back ([`Context::read_viewport_shrunk`]).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use greycard_core::image::WorkingImage;
use plumbing::{PICTURE_LAYERS, picture_texture};

pub use wgpu;

/// A shader that stores half floats, `half.wgsl` before it: its
/// `halves_nearest` rounds what the shader stores as the CPU's halves
/// are rounded.
macro_rules! with_halves {
    ($file:literal) => {
        concat!(include_str!("half.wgsl"), "\n", include_str!($file))
    };
}

mod amaze;
mod burst_splat;
mod burst_tileflow;
mod ca;
mod ca_xtrans;
mod defringe;
mod dehaze;
mod demosaic;
mod denoise;
mod effects;
mod film;
mod film_frame;
/// What FXC will not compile, found without Windows: for the tests of
/// every crate with shaders.
#[cfg(any(test, feature = "testing"))]
pub mod fxc;
mod lens;
mod lens_blur;
mod local_contrast;
mod memory;
mod mimizan;
mod pace;
mod plumbing;
mod sharpen;
mod shrink;
mod transfer;
#[cfg(test)]
mod wgsl_layout;
mod xtrans;
mod xtrans_blend;

pub use burst_splat::GpuSplatAccumulator;
pub use burst_tileflow::GpuTileFlow;
pub use denoise::DenoiseTerms;
pub use film::FilmTables;
pub use film_frame::{FilmPasses, FilmRate, FilmStage};
pub use lens_blur::{Depth as LensBlurDepth, Planes as LensBlurPlanes};
pub use local_contrast::KernelBuild;
pub use memory::{Shortage, declined_for_room, no_room_lately};
pub use pace::{Budget, PacedRun};
pub use sharpen::{BACKGROUND_BUDGET, Batching, SUBMIT_BUDGET, SharpenWatch};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no GPU adapter")]
    NoAdapter,
    #[error("the GPU device: {0}")]
    Device(String),
    /// The device reported an error while `what` ran: a validation
    /// failure, out of memory, or an internal one. Caught in an error
    /// scope, so it comes back as this rather than going to the
    /// device's uncaptured handler: wgpu's default one panics, and the
    /// editor's (set by greycard-ui on the device it shares with
    /// Slint, which sets none) panics on all but a surface configure
    /// that raced another thread's submits.
    #[error("the GPU while {what}: {error}")]
    Gpu { what: &'static str, error: String },
    /// The device had no room for what `what` made: caught in the
    /// out-of-memory scope, the device itself kept. The caller lets
    /// what it keeps on the device go and tries once more, then runs
    /// the work on the CPU and tells the context
    /// ([`Context::short_of_memory`]), so a picture as large goes to
    /// the CPU for a while without asking the card.
    #[error("the GPU ran out of memory while {what}: {error}")]
    OutOfMemory { what: &'static str, error: String },
    #[error("{0}")]
    Unsupported(String),
    #[error("reading back from the GPU: {0}")]
    ReadBack(String),
    /// The device is gone: a driver reset it (Windows' TDR after a
    /// submission ran over its two seconds, amdgpu's ring timeout), or
    /// it was destroyed. Nothing made on it works again; the caller
    /// lets the context go.
    #[error("the GPU device was lost: {0}")]
    Lost(String),
    /// The caller asked the op to give way part way, for newer work:
    /// nothing is wrong with the device, and what the op was writing
    /// is not to be read.
    #[error("given way part way")]
    GaveWay,
}

thread_local! {
    /// Whether this thread is inside a wait on the device: wgpu panics
    /// there when the device is lost, the panic is caught and becomes
    /// [`Error::Lost`], and a panic hook can say so without a
    /// backtrace.
    static WAITING: Cell<bool> = const { Cell::new(false) };
}

/// Whether the calling thread is inside one of this crate's waits on
/// the device, for a panic hook: a panic there is a lost device, and is
/// caught.
pub fn inside_wait() -> bool {
    WAITING.with(Cell::get)
}

/// Whether a wgpu error, or any of its causes, is the device's loss.
fn is_loss(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut cause = Some(error);
    while let Some(e) = cause {
        if matches!(
            e.downcast_ref::<wgpu::wgc::device::DeviceError>(),
            Some(wgpu::wgc::device::DeviceError::Lost)
        ) {
            return true;
        }
        cause = e.source();
    }
    false
}

/// Wait for everything submitted to `device` so far. wgpu panics in the
/// wait when the device has been lost, rather than return an error, so
/// the panic is caught here and comes back as [`Error::Lost`], and
/// `lost` is set.
fn wait_on(device: &wgpu::Device, lost: &AtomicBool) -> Result<()> {
    wait_on_until(device, lost, None)
}

/// Waits for `submission` and all earlier submissions (or all submitted work
/// when `submission` is `None`).
fn wait_on_until(
    device: &wgpu::Device,
    lost: &AtomicBool,
    submission: Option<wgpu::SubmissionIndex>,
) -> Result<()> {
    if lost.load(Ordering::Acquire) {
        return Err(Error::Lost("lost before this wait".into()));
    }
    struct Waiting;
    impl Drop for Waiting {
        fn drop(&mut self) {
            WAITING.with(|w| w.set(false));
        }
    }
    WAITING.with(|w| w.set(true));
    let waiting = Waiting;
    let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        device.poll(wgpu::PollType::Wait {
            submission_index: submission,
            timeout: None,
        })
    }));
    drop(waiting);
    match polled {
        Ok(Ok(_)) => Ok(()),
        // A lost device refuses a submission and gives no index to wait
        // for: everything sent, then, and what comes after shows the loss.
        Ok(Err(wgpu::PollError::WrongSubmissionIndex(..))) => wait_on(device, lost),
        Ok(Err(e)) => Err(Error::ReadBack(format!("waiting for the device: {e}"))),
        Err(payload) => {
            lost.store(true, Ordering::Release);
            let message = panic_text(payload.as_ref()).unwrap_or("wgpu panicked in its wait");
            Err(Error::Lost(
                message.lines().last().unwrap_or(message).trim().to_string(),
            ))
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A panic's text, which is a `&str` or a `String` for every `panic!`
/// with one; `None` otherwise.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> Option<&str> {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
}

/// A panic's message, which is a `&str` or a `String` for every
/// `panic!` with a text, and nothing readable otherwise.
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    panic_text(payload).unwrap_or("(no message)").to_string()
}

/// What [`Context::kept_bytes`] reports, per op.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeptBytes {
    pub sharpen: u64,
    pub local_contrast: u64,
}

/// The texture limit asked of an adapter of our own: 45 MP frames are
/// 8192 wide and more, over the 8192 default.
const WANTED_TEXTURE_DIMENSION: u32 = 16384;

/// A wgpu instance of the caller's own, made one at a time across the
/// process. Two made at once on two threads can kill it: NVIDIA's
/// Vulkan driver (libGLX_nvidia, seen on 615.71) sets its
/// initialized flag on entering the loader's interface negotiation,
/// before it has opened its X display and filled the table the
/// negotiation jumps through, so a second thread negotiating meanwhile
/// jumps to a null pointer. The loader negotiates on every load of the
/// driver, which is every instance made while no other is alive. Test
/// binaries make one a test, a test a thread; every instance this crate
/// and greycard-ui make comes here (Slint's, the WebGPU probe's and
/// ONNX Runtime's are their own). One instance shared would not do: the GL
/// backend's adapter enumeration on a shared instance from two threads
/// fails with EGL_BAD_ACCESS.
pub fn instance() -> wgpu::Instance {
    make_instance(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
}

/// [`instance`] on `backends` alone, so no other driver stack loads.
pub fn instance_on(backends: wgpu::Backends) -> wgpu::Instance {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    descriptor.backends = backends;
    make_instance(descriptor)
}

fn make_instance(descriptor: wgpu::InstanceDescriptor) -> wgpu::Instance {
    static MAKING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = MAKING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    wgpu::Instance::new(descriptor)
}

/// Every adapter wgpu finds on `backends`, on an instance of our own
/// made for them alone, so the probe loads no other driver stack:
/// what the window could draw on, asked when Slint took none of it.
pub fn adapters(backends: wgpu::Backends) -> Vec<wgpu::AdapterInfo> {
    pollster::block_on(instance_on(backends).enumerate_adapters(backends))
        .iter()
        .map(wgpu::Adapter::get_info)
        .collect()
}

/// The adapter a device of our own is made on: the one
/// `WGPU_ADAPTER_NAME` names where it is set, else the one wgpu takes
/// for the power preference `WGPU_POWER_PREF` names, high performance
/// where it names none, as the window asks for its own. Its kind is the
/// caller's to judge: a software one (lavapipe, WARP) comes back too.
fn adapter() -> Result<wgpu::Adapter> {
    let instance = instance();
    if let Ok(name) = std::env::var(WGPU_ADAPTER_NAME) {
        let name = name.to_lowercase();
        return pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
            .into_iter()
            .find(|a| a.get_info().name.to_lowercase().contains(&name))
            .ok_or(Error::NoAdapter);
    }
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference:
            wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::HighPerformance),
        ..Default::default()
    }))
    .map_err(|_| Error::NoAdapter)
}

/// A device of our own on `adapter`, with the limits the ops want.
fn device_on(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)> {
    let limits = adapter.limits();
    let required_limits = wgpu::Limits {
        max_texture_dimension_2d: WANTED_TEXTURE_DIMENSION.min(limits.max_texture_dimension_2d),
        ..wgpu::Limits::default()
    };
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("greycard-gpu"),
        required_limits,
        ..Default::default()
    }))
    .map_err(|e| Error::Device(e.to_string()))
}

/// The variable Slint reads to take a CPU adapter.
pub const SLINT_WGPU_CPU: &str = "SLINT_WGPU_CPU";

/// The variable wgpu reads to take the adapter it names.
pub const WGPU_ADAPTER_NAME: &str = "WGPU_ADAPTER_NAME";

/// Set beside [`SLINT_WGPU_CPU`] where a greycard set it, so a greycard
/// started from one does not read it as asked for by hand.
pub const SLINT_WGPU_CPU_OURS: &str = "GREYCARD_SET_SLINT_WGPU_CPU";

/// Whether the adapter was asked for by hand in the environment `var`
/// reads: [`SLINT_WGPU_CPU`] that no greycard set, or
/// [`WGPU_ADAPTER_NAME`]. The window and the command line's export
/// both take a software adapter only then.
pub fn asked_by_hand(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    let slint_cpu = var(SLINT_WGPU_CPU).is_some_and(|v| v.to_str().is_some());
    (slint_cpu && var(SLINT_WGPU_CPU_OURS).is_none()) || var(WGPU_ADAPTER_NAME).is_some()
}

/// Whether the adapter `info` describes is not to be trusted with a
/// held Detail slider's reduced picture, so that the drag is developed
/// in full. Qualcomm's: on an Adreno X1-85 (Vulkan, its 2026 driver)
/// Clarity and Structure came out checkered on the reduced picture and
/// right in full (issue 739). We know neither which pass goes wrong nor
/// whether another Adreno, or DX12, does the same, so every adapter of
/// the vendor's counts. To be removed once the driver or our shader is
/// fixed.
pub fn held_reduce_faulty(info: &wgpu::AdapterInfo) -> bool {
    /// Qualcomm's PCI vendor id, which Vulkan reports.
    const QUALCOMM: u32 = 0x5143;
    /// "QCOM", which DXGI reports for a GPU that is not on a PCI bus.
    const QUALCOMM_DXGI: u32 = u32::from_le_bytes(*b"QCOM");
    let name = info.name.to_lowercase();
    matches!(info.vendor, QUALCOMM | QUALCOMM_DXGI)
        || name.contains("adreno")
        || name.contains("qualcomm")
}

/// Whether an export takes an adapter of `kind`: any but a software
/// one, which only when `software` says it was asked for.
fn takes(kind: wgpu::DeviceType, software: bool) -> bool {
    kind != wgpu::DeviceType::Cpu || software
}

/// Why [`Context::for_export`] gave no context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declined {
    /// No adapter at all, or none named.
    NoGpu,
    /// Only a software adapter, not asked for.
    Software,
    /// The adapter would not make a device or build the ops.
    Failed(String),
}

impl std::fmt::Display for Declined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Declined::NoGpu => f.write_str("no GPU"),
            Declined::Software => f.write_str("software adapter declined"),
            Declined::Failed(e) => write!(f, "no GPU: {e}"),
        }
    }
}

/// A device, its queue, and the ops' pipelines built for it.
pub struct Context {
    device: wgpu::Device,
    queue: wgpu::Queue,
    name: String,
    /// The device's largest texture side; a picture wider than this
    /// cannot be worked here.
    max_dimension: u32,
    sharpen: sharpen::Pipelines,
    ca: ca::Pipelines,
    lens: lens::Pipelines,
    /// The pipeline of a lens correction another follows, built on its
    /// first use as the defringe's are.
    lens_whole: OnceLock<std::result::Result<lens::Whole, String>>,
    /// The defringe's pipelines, built on their first use, on the
    /// worker's thread and not at the context's making: an edit
    /// without the defringe never pays for them.
    defringe: OnceLock<std::result::Result<defringe::Pipelines, String>>,
    /// The X-Trans CA's pipelines, built on their first use as the
    /// defringe's are: a Bayer camera never pays for them, and a
    /// device that cannot build them still runs every other op.
    ca_xtrans: OnceLock<std::result::Result<ca_xtrans::Pipelines, String>>,
    local_contrast: local_contrast::Pipelines,
    dehaze: dehaze::Pipelines,
    /// The effects' pipelines, built on their first use as the
    /// defringe's are.
    effects: OnceLock<std::result::Result<effects::Pipelines, String>>,
    /// The lens blur's pipelines, built on their first use as the
    /// defringe's are.
    lens_blur: OnceLock<std::result::Result<lens_blur::Pipelines, String>>,
    /// The effects' measured speed, for their submissions' size.
    effects_pace: pace::Learned,
    /// The lens blur's measured speed, for its submissions' size.
    lens_blur_pace: pace::Learned,
    /// The film's, the dehaze's, and the local contrast's, as the
    /// lens blur's.
    film_pace: pace::Learned,
    /// The slowest rate any paced kernel has shown, a kernel's first
    /// submission sized from.
    pace_seed: pace::Seed,
    dehaze_pace: pace::Learned,
    local_contrast_pace: pace::Learned,
    /// Whether a caller keeps the lens blur's planes between walks
    /// ([`Context::keeps_lens_blur_planes`]).
    lens_blur_keeps: AtomicBool,
    /// The demosaics' pipelines, built on their first use: AMaZE's is
    /// the largest shader here, and a device that cannot build them
    /// still runs every other op.
    demosaic: OnceLock<std::result::Result<demosaic::Pipelines, String>>,
    amaze: OnceLock<std::result::Result<amaze::Pipelines, String>>,
    /// Markesteijn's X-Trans demosaic's pipelines, built on their first
    /// use as the X-Trans CA's are.
    xtrans: OnceLock<std::result::Result<xtrans::Pipelines, String>>,
    /// The X-Trans blend's pipelines, built on their first use as
    /// Markesteijn's are.
    xtrans_blend: OnceLock<std::result::Result<xtrans_blend::Pipelines, String>>,
    /// Mimizan's X-Trans demosaic's pipelines, built on their first use
    /// as Markesteijn's are.
    mimizan: OnceLock<std::result::Result<mimizan::Pipelines, String>>,
    denoise: OnceLock<std::result::Result<denoise::Pipelines, String>>,
    /// The film's pipeline, built on its first use as the defringe's
    /// is.
    film: OnceLock<std::result::Result<film::Pipelines, String>>,
    /// The film's whole print's pipelines, built on their first use.
    film_frame: OnceLock<std::result::Result<film_frame::Pipelines, String>>,
    /// The viewport's picture's shrink before a read back, built on its
    /// first use.
    shrink: OnceLock<std::result::Result<shrink::Pipelines, String>>,
    /// The burst kernel-splat pipeline, built on its first use.
    burst_splat: OnceLock<std::result::Result<burst_splat::Pipelines, String>>,
    /// The burst TileFlow alignment pipelines, built on their first use.
    burst_tileflow: OnceLock<std::result::Result<burst_tileflow::Pipelines, String>>,
    /// The film's whole print's measured speed.
    film_frame_pace: pace::Learned,
    /// The most bytes the last film print held ([`Context::film_print_held`]).
    film_print_held: std::sync::atomic::AtomicU64,
    /// The seconds a megapixel the last whole print took, as a caller
    /// measured it
    /// ([`Context::film_seconds_per_megapixel`]).
    film_rate: film_frame::FilmRate,
    /// The pixels of the whole print this device's free memory was last
    /// too short for, as its caller notes it
    /// ([`Context::film_room_said`]).
    film_room_said: std::sync::Mutex<Option<usize>>,
    /// At most this many rows a demosaic band, where not zero: for the
    /// tests ([`Context::limit_demosaic_bands`]).
    demosaic_rows: std::sync::atomic::AtomicUsize,
    /// At most this many rows a buffer of a detail result kept on the
    /// device, where not zero: for the tests
    /// ([`Context::limit_demosaic_frame_buffers`]).
    demosaic_frame_rows: std::sync::atomic::AtomicUsize,
    /// At most this many rows of tiles an AMaZE batch for the dual,
    /// where not zero: for the tests
    /// ([`Context::limit_amaze_dual_batches`]).
    amaze_dual_tile_rows: std::sync::atomic::AtomicUsize,
    /// The next denoise fails as a card out of memory fails it, where
    /// set: for the tests ([`Context::fail_next_denoise`]).
    denoise_fails: AtomicBool,
    /// At most this many rows a band of the denoise, where not zero:
    /// for the tests ([`Context::limit_denoise_bands`]).
    denoise_rows: std::sync::atomic::AtomicU32,
    /// The denoise's measured speed, for its submissions' size.
    denoise_pace: denoise::Pace,
    /// The bytes the demosaics have sent up and read back since
    /// [`Context::take_demosaic_traffic`] last took them: for the
    /// ignored timing test.
    demosaic_traffic: [std::sync::atomic::AtomicU64; 2],
    /// Set once the device is found lost: by a wait that panicked, an
    /// error naming the loss, or the device's lost callback on a device
    /// of our own.
    lost: Arc<AtomicBool>,
    /// The pictures the card last had no room for ([`memory::Short`]).
    memory: memory::Short,
    /// The sharpen's delta asked past the device's side, where set: for
    /// the tests ([`Context::refuse_sharpen_delta`]).
    delta_refused: AtomicBool,
    /// The read backs that have failed since one last landed
    /// ([`Context::read_back_failed`]).
    read_backs_failed: AtomicU32,
    /// The next this many maps waited on fail as a map whose callback
    /// never came fails: for the tests ([`Context::fail_read_backs`]).
    read_backs_to_fail: AtomicU32,
    /// The next this many maps waited on have their callbacks
    /// ignored, as one another thread's wait took and dropped: for the
    /// tests ([`Context::hide_map_callbacks`]).
    callbacks_to_hide: AtomicU32,
}

impl Context {
    /// On a device the caller holds: the editor's, so the result of
    /// an op is a texture the viewport draws without a copy. An error
    /// building the pipelines is returned, not raised.
    pub fn from_device(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self> {
        let info = device.adapter_info();
        Self::build(device.clone(), queue.clone(), info)
    }

    /// On an adapter of our own ([`adapter`]), or [`Error::NoAdapter`]
    /// when the machine has none.
    pub fn own() -> Result<Self> {
        let adapter = adapter()?;
        let (device, queue) = device_on(&adapter)?;
        let ctx = Self::build(device, queue, adapter.get_info())?;
        ctx.watch_loss();
        Ok(ctx)
    }

    /// A context of our own for an export with no window, on the
    /// adapter [`adapter`] takes: refused when that is a software one
    /// (lavapipe, WARP) unless `software` says it was asked for, since
    /// its shaders run slower than the CPU runs the same stages.
    pub fn for_export(software: bool) -> std::result::Result<Self, Declined> {
        let adapter = adapter().map_err(|_| Declined::NoGpu)?;
        let info = adapter.get_info();
        if !takes(info.device_type, software) {
            log::info!("greycard-gpu: {} declined, a software adapter", info.name);
            return Err(Declined::Software);
        }
        let (device, queue) = device_on(&adapter).map_err(|e| Declined::Failed(e.to_string()))?;
        let ctx = Self::build(device, queue, info).map_err(|e| Declined::Failed(e.to_string()))?;
        ctx.watch_loss();
        Ok(ctx)
    }

    /// The device is ours, so its lost callback is too: it marks the
    /// context lost. On a device the caller lent, the callback is the
    /// caller's.
    fn watch_loss(&self) {
        let lost = self.lost.clone();
        self.device
            .set_device_lost_callback(move |reason, message| {
                lost.store(true, Ordering::Release);
                log::warn!("greycard-gpu: the device was lost ({reason:?}): {message}");
            });
    }

    fn build(device: wgpu::Device, queue: wgpu::Queue, info: wgpu::AdapterInfo) -> Result<Self> {
        let name = info.name;
        let max_dimension = device.limits().max_texture_dimension_2d;
        // A discrete GPU's memory is its own, so the sharpen's, the
        // local contrast's, and the lens blur's planes are kept there
        // between runs. An integrated or unified-memory GPU (Apple's), a
        // virtual one, or the CPU shares the machine's: the local
        // contrast's planes are made for a run, and the sharpen's and
        // the lens blur's kept only until the picture rests.
        let keep = info.device_type == wgpu::DeviceType::DiscreteGpu;
        let sharpen = scoped(&device, "building the sharpen's pipelines", || {
            Ok(sharpen::Pipelines::new(&device, keep))
        })?;
        let ca = scoped(&device, "building the CA correction's pipelines", || {
            Ok(ca::Pipelines::new(&device))
        })?;
        let lens = scoped(&device, "building the lens correction's pipeline", || {
            Ok(lens::Pipelines::new(&device))
        })?;
        let local_contrast = scoped(&device, "building the local contrast's pipelines", || {
            Ok(local_contrast::Pipelines::new(&device, keep))
        })?;
        let dehaze = scoped(&device, "building the dehaze's pipelines", || {
            Ok(dehaze::Pipelines::new(&device))
        })?;
        log::info!("greycard-gpu on {name}, textures up to {max_dimension}");
        Ok(Self {
            device,
            queue,
            name,
            max_dimension,
            sharpen,
            ca,
            lens,
            lens_whole: OnceLock::new(),
            defringe: OnceLock::new(),
            ca_xtrans: OnceLock::new(),
            local_contrast,
            dehaze,
            effects: OnceLock::new(),
            lens_blur: OnceLock::new(),
            effects_pace: pace::Learned::default(),
            lens_blur_pace: pace::Learned::default(),
            film_pace: pace::Learned::default(),
            pace_seed: pace::Seed::default(),
            dehaze_pace: pace::Learned::default(),
            local_contrast_pace: pace::Learned::default(),
            lens_blur_keeps: AtomicBool::new(keep),
            demosaic: OnceLock::new(),
            amaze: OnceLock::new(),
            xtrans: OnceLock::new(),
            xtrans_blend: OnceLock::new(),
            mimizan: OnceLock::new(),
            denoise: OnceLock::new(),
            film: OnceLock::new(),
            film_frame: OnceLock::new(),
            shrink: OnceLock::new(),
            burst_splat: OnceLock::new(),
            burst_tileflow: OnceLock::new(),
            film_frame_pace: pace::Learned::default(),
            film_print_held: std::sync::atomic::AtomicU64::new(0),
            film_rate: film_frame::FilmRate::default(),
            film_room_said: std::sync::Mutex::new(None),
            demosaic_rows: std::sync::atomic::AtomicUsize::new(0),
            demosaic_frame_rows: std::sync::atomic::AtomicUsize::new(0),
            amaze_dual_tile_rows: std::sync::atomic::AtomicUsize::new(0),
            denoise_fails: AtomicBool::new(false),
            denoise_rows: std::sync::atomic::AtomicU32::new(0),
            denoise_pace: denoise::Pace::default(),
            demosaic_traffic: Default::default(),
            lost: Arc::new(AtomicBool::new(false)),
            memory: memory::Short::default(),
            delta_refused: AtomicBool::new(false),
            read_backs_failed: AtomicU32::new(0),
            read_backs_to_fail: AtomicU32::new(0),
            callbacks_to_hide: AtomicU32::new(0),
        })
    }

    /// The demosaics' pipelines, built the first time one is asked for
    /// ([`build_once`]).
    fn demosaic_pipelines(&self) -> Result<&demosaic::Pipelines> {
        build_once(
            &self.demosaic,
            &self.device,
            "building the demosaic's pipelines",
            || demosaic::Pipelines::new(&self.device),
        )
    }

    /// The defringe's pipelines, built the first time they are asked
    /// for ([`build_once`]).
    fn defringe_pipelines(&self) -> Result<&defringe::Pipelines> {
        build_once(
            &self.defringe,
            &self.device,
            "building the defringe's pipelines",
            || defringe::Pipelines::new(&self.device),
        )
    }

    /// Whether the defringe's pipelines have been built, or tried: for
    /// the tests, which check that a context is made without them.
    #[doc(hidden)]
    pub fn defringe_built(&self) -> bool {
        self.defringe.get().is_some()
    }

    /// The X-Trans CA's pipelines, built the first time they are asked
    /// for ([`build_once`]); they take the Bayer guard's layout.
    fn ca_xtrans_pipelines(&self) -> Result<&ca_xtrans::Pipelines> {
        build_once(
            &self.ca_xtrans,
            &self.device,
            "building the X-Trans CA's pipelines",
            || ca_xtrans::Pipelines::new(&self.device, &self.ca.guard_layout),
        )
    }

    /// Whether the X-Trans CA's pipelines have been built, or tried:
    /// for the tests, which check that a context is made without them.
    #[doc(hidden)]
    pub fn ca_xtrans_built(&self) -> bool {
        self.ca_xtrans.get().is_some()
    }

    /// AMaZE's pipelines, as [`Context::demosaic_pipelines`] are built.
    fn amaze_pipelines(&self) -> Result<&amaze::Pipelines> {
        build_once(
            &self.amaze,
            &self.device,
            "building AMaZE's pipelines",
            || amaze::Pipelines::new(&self.device),
        )
    }

    /// Markesteijn's pipelines, as [`Context::demosaic_pipelines`] are
    /// built.
    fn xtrans_pipelines(&self) -> Result<&xtrans::Pipelines> {
        build_once(
            &self.xtrans,
            &self.device,
            "building Markesteijn's pipelines",
            || xtrans::Pipelines::new(&self.device),
        )
    }

    /// The X-Trans blend's pipelines, as [`Context::demosaic_pipelines`]
    /// are built.
    fn xtrans_blend_pipelines(&self) -> Result<&xtrans_blend::Pipelines> {
        build_once(
            &self.xtrans_blend,
            &self.device,
            "building the X-Trans blend's pipelines",
            || xtrans_blend::Pipelines::new(&self.device),
        )
    }

    /// Mimizan's pipelines, as [`Context::demosaic_pipelines`] are built.
    fn mimizan_pipelines(&self) -> Result<&mimizan::Pipelines> {
        build_once(
            &self.mimizan,
            &self.device,
            "building Mimizan's pipelines",
            || mimizan::Pipelines::new(&self.device),
        )
    }

    /// The denoise's pipelines, as [`Context::demosaic_pipelines`] are
    /// built.
    fn denoise_pipelines(&self) -> Result<&denoise::Pipelines> {
        build_once(
            &self.denoise,
            &self.device,
            "building the denoise's pipelines",
            || denoise::Pipelines::new(&self.device),
        )
    }

    /// The bytes the demosaics sent up to the device and read back
    /// from it since the last call, `(up, back)`, and zero again: for
    /// the ignored timing test, which prints what each op moves.
    #[doc(hidden)]
    pub fn take_demosaic_traffic(&self) -> (u64, u64) {
        let [up, back] = &self.demosaic_traffic;
        (
            up.swap(0, Ordering::Relaxed),
            back.swap(0, Ordering::Relaxed),
        )
    }

    /// Count bytes sent up (`back` false) or read back by a demosaic.
    fn count_demosaic_traffic(&self, back: bool, bytes: u64) {
        self.demosaic_traffic[usize::from(back)].fetch_add(bytes, Ordering::Relaxed);
    }

    /// Whether the device has been found lost. Every op on a lost
    /// context returns [`Error::Lost`].
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// Mark the device lost, for a caller told by the device's own
    /// lost callback, which is the caller's on a lent device.
    pub fn mark_lost(&self) {
        self.lost.store(true, Ordering::Release);
    }

    /// Let go of the working textures the ops keep between runs (the
    /// sharpen's four planes and its atlas, about 900 MB at 45 MP, kept
    /// at rest on a discrete GPU only;
    /// the local contrast's, up to five planes and its grid, about 950
    /// MB, kept on a discrete GPU only; the CA correction keeps
    /// nothing, its 812 MiB at 45 MP being made and dropped within a
    /// run, and neither do the lens correction, the defringe and the
    /// dehaze). For
    /// when the ops are switched off or the picture is closed; the
    /// next run makes them again.
    pub fn release(&self) {
        self.release_sharpen();
        self.release_local_contrast();
    }

    /// A hold of the ops' kept working sets that lets them go without
    /// the context in hand ([`Releaser`]).
    pub fn releaser(&self) -> Releaser {
        Releaser {
            sharpen: self.sharpen.releaser(),
            local_contrast: self.local_contrast.releaser(),
            device: self.device.clone(),
            lost: self.lost.clone(),
        }
    }

    /// Let go of the sharpen's working textures alone: for a develop
    /// that runs the local contrast here with the sharpen off.
    pub fn release_sharpen(&self) {
        self.sharpen.release();
    }

    /// Let go of the local contrast's working textures alone: for a
    /// develop that runs the sharpen here without it, or with it on
    /// the CPU.
    pub fn release_local_contrast(&self) {
        self.local_contrast.release();
    }

    /// The bytes of working textures and buffers the ops keep between
    /// runs, the sharpen's and the local contrast's, from their sizes
    /// and formats: what [`Context::release`] lets go.
    pub fn kept_bytes(&self) -> KeptBytes {
        KeptBytes {
            sharpen: self.sharpen.kept_bytes(),
            local_contrast: self.local_contrast.kept_bytes(),
        }
    }

    /// The picture sizes the kept working sets were made for, the
    /// sharpen's and the local contrast's, where one is kept: so a
    /// caller that ran a picture of another size can let its sets go
    /// rather than leave them where another's were.
    pub fn kept_sizes(&self) -> KeptSizes {
        KeptSizes {
            sharpen: self.sharpen.kept_size(),
            local_contrast: self.local_contrast.kept_size(),
        }
    }

    /// Whether the sharpen keeps its working set while the picture
    /// rests: on a discrete GPU by default; else it is kept through an
    /// interaction (a develop's first round, its settle, and the
    /// develops that take the settle's place) and let go at rest.
    pub fn keeps_sharpen_planes(&self) -> bool {
        self.sharpen.keeps()
    }

    /// Keep the sharpen's working set at rest or not, against the
    /// device's default: for the tests and for measuring what each
    /// costs. Turning it off lets the kept one go.
    pub fn keep_sharpen_planes(&self, keep: bool) {
        self.sharpen.set_keeps(keep);
    }

    /// The picture on screen is the edit's at rest, no settle to come:
    /// a working set kept only through an interaction (the sharpen's,
    /// off a discrete GPU, 1.8 GB at 102 MP) is let go, the next
    /// develop making it again. A caller holding the lens blur's planes
    /// lets them go then too, off a discrete GPU
    /// ([`Context::keeps_lens_blur_planes`]).
    pub fn at_rest(&self) {
        if !self.sharpen.keeps() {
            self.sharpen.release();
        }
    }

    /// A hold of the sharpen's working set's bytes and of how many were
    /// made, for the tests.
    pub fn sharpen_watch(&self) -> SharpenWatch {
        self.sharpen.watch()
    }

    /// Whether the local contrast keeps its planes between runs: on a
    /// discrete GPU by default, else made for each run and let go.
    pub fn keeps_local_contrast_planes(&self) -> bool {
        self.local_contrast.keeps()
    }

    /// Keep the local contrast's planes between runs or make them for
    /// each, against the device's default: for the tests and for
    /// measuring what each costs. Turning it off lets the kept ones
    /// go.
    pub fn keep_local_contrast_planes(&self, keep: bool) {
        self.local_contrast.set_keeps(keep);
    }

    /// Whether a caller is to keep the lens blur's planes
    /// ([`LensBlurPlanes`]) and its upload at rest: on a discrete GPU by
    /// default, as the sharpen's working set; else kept through an
    /// interaction, so an Amount drag blurs from them, and let go once
    /// the picture rests ([`Context::at_rest`]). The caller holds them,
    /// so the caller asks, and lets go when it tells the context the
    /// picture rests.
    pub fn keeps_lens_blur_planes(&self) -> bool {
        self.lens_blur_keeps.load(Ordering::Relaxed)
    }

    /// Keep the lens blur's planes at rest or not, against the device's
    /// default: for the tests.
    pub fn keep_lens_blur_planes(&self, keep: bool) {
        self.lens_blur_keeps.store(keep, Ordering::Relaxed);
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// The adapter's name, for the log.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether a picture of this size can be worked here.
    fn fits(&self, width: usize, height: usize) -> Result<(u32, u32)> {
        let max = self.max_dimension as usize;
        if width == 0 || height == 0 || width > max || height > max {
            return Err(Error::Unsupported(format!(
                "a {width}x{height} picture; this device takes up to {max} a side"
            )));
        }
        self.memory.room(width, height)?;
        Ok((width as u32, height as u32))
    }

    /// A developed picture put on the GPU, in full floats, for the ops
    /// to read: once per base develop, then every slider re-run reads
    /// it there.
    pub fn upload(&self, image: &WorkingImage) -> Result<Image> {
        let (w, h) = self.fits(image.width, image.height)?;
        self.scoped("uploading the picture", || {
            self.upload_unscoped(image, w, h)
        })
    }

    fn upload_unscoped(&self, image: &WorkingImage, w: u32, h: u32) -> Result<Image> {
        // Read back as it is when nothing after the upload changed it.
        self.upload_data(
            &image.data,
            w,
            h,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        )
    }

    /// Interleaved RGB `w` by `h` into a picture texture of `usage`
    /// (which takes copies in).
    fn upload_data(
        &self,
        data: &[f32],
        w: u32,
        h: u32,
        usage: wgpu::TextureUsages,
    ) -> Result<Image> {
        let texture = picture_texture(&self.device, "developed, full floats", (w, h), usage);
        self.write_rows(&texture, data, w, 0)?;
        Ok(Image {
            texture,
            width: w,
            height: h,
            threshold: OnceLock::new(),
        })
    }

    /// Rows of interleaved RGB `w` wide into a picture texture's rows
    /// from `at` on, its three planes split out in one pass straight
    /// into staging (the note
    /// §831).
    fn write_rows(&self, texture: &wgpu::Texture, data: &[f32], w: u32, at: u32) -> Result<()> {
        let width = w as usize;
        let height = (data.len() / (width * 3)) as u32;
        let region = transfer::Region::rows(w, at, height, PICTURE_LAYERS, 4);
        self.write_region(texture, region, data, width * 3, |row, out| {
            let out: &mut [f32] = bytemuck::cast_slice_mut(out);
            let (r, rest) = out.split_at_mut(width);
            let (g, b) = rest.split_at_mut(width);
            let (row, _) = row.as_chunks::<3>();
            for (((r, g), b), px) in r.iter_mut().zip(g).zip(b).zip(row) {
                *r = px[0];
                *g = px[1];
                *b = px[2];
            }
        })
    }

    /// A picture on the GPU read back as a working image: for an
    /// export's finish on the CPU, the CLI, and the tests, not a
    /// slider. A band of rows at a time, its three planes in one copy
    /// (the note §831).
    pub fn download(&self, image: &Image) -> Result<WorkingImage> {
        let (w, h) = (image.width, image.height);
        let mut data = vec![0f32; w as usize * h as usize * 3];
        self.read_rows_into(&image.texture, w, 0, &mut data)?;
        WorkingImage::from_data(w as usize, h as usize, data)
            .map_err(|e| Error::ReadBack(e.to_string()))
    }

    /// A picture texture's rows from `at` on, `w` wide, read back into
    /// interleaved RGB, as many as `data` holds.
    fn read_rows_into(
        &self,
        texture: &wgpu::Texture,
        w: u32,
        at: u32,
        data: &mut [f32],
    ) -> Result<()> {
        let width = w as usize;
        let h = (data.len() / (width * 3)) as u32;
        let region = transfer::Region::rows(w, at, h, PICTURE_LAYERS, 4);
        self.scoped("reading back", || {
            self.read_region(texture, region, data, width * 3, |out, planes| {
                let [r, g, b] = [0, 1, 2].map(|l| -> &[f32] { bytemuck::cast_slice(planes[l]) });
                let (out, _) = out.as_chunks_mut::<3>();
                for (((o, r), g), b) in out.iter_mut().zip(r).zip(g).zip(b) {
                    *o = [*r, *g, *b];
                }
            })
        })
    }

    /// Rows `y..y + rows` of a texture made by
    /// [`viewport_texture`](Self::viewport_texture), read back as they
    /// are: RGBA half floats, eight bytes a texel, row after row, the
    /// mask in the alpha. For a caller that keeps a smaller copy of the
    /// developed picture and reads it a band at a time rather than whole.
    pub fn read_viewport_rows(
        &self,
        texture: &wgpu::Texture,
        y: u32,
        rows: u32,
    ) -> Result<Vec<u8>> {
        self.read_texels(texture, (0, y), (texture.width(), rows), 8)
    }

    /// A texture for an op's result as the viewport draws it: RGBA
    /// half floats, the op's mask in the alpha. Made in a scope, so a
    /// device with no room for it says so as [`Error::OutOfMemory`]
    /// rather than through the device's uncaptured handler, which
    /// panics.
    pub fn viewport_texture(&self, width: u32, height: u32) -> Result<wgpu::Texture> {
        self.memory.room(width as usize, height as usize)?;
        self.scoped("making the viewport's texture", || {
            Ok(self.viewport_texture_unscoped(width, height))
        })
    }

    fn viewport_texture_unscoped(&self, width: u32, height: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("developed"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    fn encoder(&self, label: &str) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) })
    }

    /// Wait for everything submitted so far.
    fn wait(&self) -> Result<()> {
        wait_on(&self.device, &self.lost)
    }

    /// Wait for one submission and all earlier submissions.
    fn wait_for(&self, submission: wgpu::SubmissionIndex) -> Result<()> {
        wait_on_until(&self.device, &self.lost, Some(submission))
    }

    /// [`scoped`] on this context's device: a lost device is
    /// [`Error::Lost`] before anything is asked of it, and after.
    fn scoped<T>(&self, what: &'static str, f: impl FnOnce() -> Result<T>) -> Result<T> {
        if self.is_lost() {
            return Err(Error::Lost(format!("lost before {what}")));
        }
        let out = match scoped(&self.device, what, || {
            self.memory.injected(what)?;
            f()
        }) {
            // A lost device's errors mostly name what it made invalid
            // and not the loss, which a wait then shows.
            Err(e @ (Error::Gpu { what, .. } | Error::OutOfMemory { what, .. })) => {
                match self.wait() {
                    Err(Error::Lost(why)) => Err(Error::Lost(format!("{what}: {why}"))),
                    _ => Err(e),
                }
            }
            out => out,
        };
        if matches!(out, Err(Error::Lost(_))) {
            self.mark_lost();
        }
        out
    }

    /// `len` bytes of a buffer the GPU wrote, from `offset`, after
    /// everything submitted so far has run.
    fn read_buffer(&self, buffer: &wgpu::Buffer, offset: u64, len: u64) -> Result<Vec<u8>> {
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read back"),
            size: len.max(4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("read back"),
            });
        encoder.copy_buffer_to_buffer(buffer, offset, &staging, 0, len);
        self.queue.submit(Some(encoder.finish()));
        let slice = staging.slice(..len.max(4));
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.wait()?;
        self.landed(&rx, slice)?
            .map_err(|e| Error::ReadBack(e.to_string()))?;
        let data = slice
            .get_mapped_range()
            .map_err(|e| Error::ReadBack(e.to_string()))?;
        let out = data[..len as usize].to_vec();
        drop(data);
        staging.unmap();
        Ok(out)
    }

    /// The status of the map `landed` hears of, on `slice`, once its
    /// submission has run.
    ///
    /// The callback is fired by whichever thread's poll found the map
    /// done, and on a device shared with the window that may be the
    /// window's: we wait for it up to [`MAP_WAIT`], polling. A thread
    /// whose surface configure fails after its wait drops the callbacks
    /// that wait collected, unfired (wgpu-core 30's `configure_surface`,
    /// issue 694), though the maps are made: so a callback that never
    /// comes, or is dropped, is a map that failed only if the buffer is
    /// not mapped.
    pub(crate) fn landed(
        &self,
        landed: &std::sync::mpsc::Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
        slice: wgpu::BufferSlice<'_>,
    ) -> Result<std::result::Result<(), wgpu::BufferAsyncError>> {
        use std::sync::mpsc::RecvTimeoutError;
        let take = |n: &AtomicU32| {
            n.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                .is_ok()
        };
        if take(&self.read_backs_to_fail) {
            return Err(Error::ReadBack(
                "the map callback never came, as a test asked".into(),
            ));
        }
        let hidden = take(&self.callbacks_to_hide);
        let heard = |status: std::result::Result<(), wgpu::BufferAsyncError>| {
            if status.is_ok() {
                self.read_backs_failed.store(0, Ordering::Relaxed);
            }
            Ok(status)
        };
        if !hidden && let Ok(status) = landed.try_recv() {
            return heard(status);
        }
        let deadline = std::time::Instant::now() + MAP_WAIT;
        loop {
            self.wait()?;
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if hidden {
                std::thread::sleep(left.min(MAP_POLL));
            } else {
                match landed.recv_timeout(left.min(MAP_POLL)) {
                    Ok(status) => return heard(status),
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            if left.is_zero() {
                break;
            }
        }
        // Mapped though unheard: a view of the slice says so, and its
        // drop lets the caller take its own.
        match slice.get_mapped_range() {
            Ok(view) => {
                drop(view);
                log::info!("a map's callback never came, its buffer mapped: read");
                heard(Ok(()))
            }
            Err(_) => Err(Error::ReadBack("the map callback never came".into())),
        }
    }

    /// Note a read back that failed short of a lost device: how many
    /// have failed since one last landed, this one counted. A caller
    /// that keeps the context over one such failure lets it go once
    /// they run on.
    pub fn read_back_failed(&self) -> u32 {
        self.read_backs_failed.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Make the next `n` maps waited on fail with [`Error::ReadBack`],
    /// as a map whose callback never came: for a test of what a walk
    /// does with a read back that fails short of a lost device.
    #[doc(hidden)]
    pub fn fail_read_backs(&self, n: u32) {
        self.read_backs_to_fail.store(n, Ordering::Relaxed);
    }

    /// Ignore the callbacks of the next `n` maps waited on, as a
    /// thread whose surface configure failed drops them: for a test of
    /// the wait's bound and of a map read though unheard.
    #[doc(hidden)]
    pub fn hide_map_callbacks(&self, n: u32) {
        self.callbacks_to_hide.store(n, Ordering::Relaxed);
    }
}

/// How long a read back waits for a map's callback once its submission
/// has run: the callback another thread's poll took comes when that
/// thread's wait ends, and a wait on this queue waits behind at most
/// one submission of ours, which runs for [`SUBMIT_BUDGET`] at most.
pub const MAP_WAIT: std::time::Duration = SUBMIT_BUDGET;

/// How often the wait for a map's callback polls the device.
const MAP_POLL: std::time::Duration = std::time::Duration::from_millis(5);

/// Run `f` under error scopes for validation, out-of-memory and
/// internal errors, so that whatever the device rejects comes back as
/// [`Error::Gpu`] rather than through the device's uncaptured handler,
/// which panics (see [`Error::Gpu`]). Scopes are the calling thread's
/// own, so they catch the ops' errors and none of the window's.
/// Scopes pop in the reverse of their pushes.
fn scoped<T>(
    device: &wgpu::Device,
    what: &'static str,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let result = f();
    let caught = [
        pollster::block_on(internal.pop()),
        pollster::block_on(memory.pop()),
        pollster::block_on(validation.pop()),
    ]
    .into_iter()
    .flatten()
    .next();
    match (result, caught) {
        (_, Some(error)) => Err(caught_error(what, error)),
        (result, None) => result,
    }
}

/// What an error a scope caught while `what` ran is to the caller: the
/// device's loss, the device out of memory, or any other.
fn caught_error(what: &'static str, error: wgpu::Error) -> Error {
    if is_loss(&error) {
        return Error::Lost(format!("{what}: {error}"));
    }
    match error {
        wgpu::Error::OutOfMemory { .. } => Error::OutOfMemory {
            what,
            error: error.to_string(),
        },
        error => Error::Gpu {
            what,
            error: error.to_string(),
        },
    }
}

/// Pipelines built the first time they are asked for into `cell`.
/// A build the device refused is [`Error::Gpu`] that once, for the
/// caller to say so, and [`Error::Unsupported`] on every ask after: the
/// op declines to the CPU as it does for a picture it does not take,
/// rather than as a fault of the device on each run.
fn build_once<'a, T>(
    cell: &'a OnceLock<std::result::Result<T, String>>,
    device: &wgpu::Device,
    what: &'static str,
    make: impl FnOnce() -> T,
) -> Result<&'a T> {
    let mut fresh = false;
    let made = cell.get_or_init(|| {
        fresh = true;
        let started = std::time::Instant::now();
        let made = scoped(device, what, || Ok(make())).map_err(|e| e.to_string());
        log::debug!("{what}: {:.0} ms", started.elapsed().as_secs_f64() * 1e3);
        made
    });
    match made {
        Ok(pipelines) => Ok(pipelines),
        Err(error) if fresh => Err(Error::Gpu {
            what,
            error: error.clone(),
        }),
        Err(error) => Err(Error::Unsupported(format!("{what} failed before: {error}"))),
    }
}

/// Lets one op's kept working set go and says its bytes.
pub(crate) type ReleaseOne = Box<dyn Fn() -> u64 + Send + Sync>;

/// What [`Context::release`] lets go, held apart from the context
/// ([`Context::releaser`]): for a caller that holds the context
/// elsewhere, such as a learned model asking the card for room while
/// the engine's thread has it. Each op's set is behind the lock its
/// run holds, so a release waits for a run in progress and the next
/// run makes the set again.
pub struct Releaser {
    sharpen: ReleaseOne,
    local_contrast: ReleaseOne,
    device: wgpu::Device,
    lost: Arc<AtomicBool>,
}

impl Releaser {
    /// Let go of the ops' kept working sets, and wait for the device to
    /// finish what used them, so their memory is the driver's again
    /// when this returns: the bytes each held.
    pub fn release(&self) -> KeptBytes {
        let freed = KeptBytes {
            sharpen: (self.sharpen)(),
            local_contrast: (self.local_contrast)(),
        };
        if freed.sharpen + freed.local_contrast > 0
            && let Err(e) = wait_on(&self.device, &self.lost)
        {
            log::warn!("greycard-gpu: after letting the working sets go: {e}");
        }
        freed
    }
}

/// The picture sizes the ops' kept working sets were made for
/// ([`Context::kept_sizes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptSizes {
    pub sharpen: Option<(u32, u32)>,
    pub local_contrast: Option<(u32, u32)>,
}

/// A developed picture on the GPU, as [`Context::upload`] put it.
pub struct Image {
    texture: wgpu::Texture,
    width: u32,
    height: u32,
    /// The sharpen's automatic contrast threshold, which is a property
    /// of the picture alone: found once, kept for every re-run.
    threshold: OnceLock<f32>,
}

impl Image {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An export takes any adapter but a software one, and that only
    /// when asked for.
    #[test]
    fn a_software_adapter_is_taken_only_when_asked() {
        use wgpu::DeviceType;
        for kind in [
            DeviceType::DiscreteGpu,
            DeviceType::IntegratedGpu,
            DeviceType::VirtualGpu,
            DeviceType::Other,
        ] {
            assert!(takes(kind, false), "{kind:?}");
        }
        assert!(!takes(DeviceType::Cpu, false));
        assert!(takes(DeviceType::Cpu, true));
    }

    /// Qualcomm's adapters, by either interface's vendor id or by name,
    /// and nobody else's.
    #[test]
    fn a_held_reduce_is_faulty_on_qualcomm_alone() {
        use wgpu::{Backend, DeviceType};
        for (name, vendor, backend, faulty) in [
            ("Adreno X1-85", 0x5143, Backend::Vulkan, true),
            ("", 0x5143, Backend::Vulkan, true),
            ("", 0x4D4F_4351, Backend::Dx12, true),
            ("Qualcomm(R) Adreno(TM) X1-85 GPU", 0, Backend::Dx12, true),
            ("QUALCOMM GPU", 0, Backend::Vulkan, true),
            ("NVIDIA GeForce RTX 5070 Ti", 0x10DE, Backend::Vulkan, false),
            ("AMD Radeon 780M", 0x1002, Backend::Dx12, false),
            ("Intel(R) Arc(TM) Graphics", 0x8086, Backend::Vulkan, false),
            ("Apple M3", 0, Backend::Metal, false),
            ("Mali-G715", 0x13B5, Backend::Vulkan, false),
            ("llvmpipe (LLVM 21)", 0x10005, Backend::Vulkan, false),
        ] {
            let mut info = wgpu::AdapterInfo::new(DeviceType::IntegratedGpu, backend);
            info.name = name.into();
            info.vendor = vendor;
            assert_eq!(held_reduce_faulty(&info), faulty, "{name:?} {vendor:#x}");
        }
    }

    /// `SLINT_WGPU_CPU` is asked for by hand unless a greycard set it,
    /// which its marker says; `WGPU_ADAPTER_NAME` always is.
    #[test]
    fn asked_by_hand_reads_the_two_variables_and_the_marker() {
        let env = |set: &'static [&'static str]| {
            move |name: &str| set.contains(&name).then(|| std::ffi::OsString::from("1"))
        };
        assert!(!asked_by_hand(env(&[])));
        assert!(asked_by_hand(env(&[SLINT_WGPU_CPU])));
        assert!(!asked_by_hand(env(&[SLINT_WGPU_CPU, SLINT_WGPU_CPU_OURS])));
        assert!(asked_by_hand(env(&[WGPU_ADAPTER_NAME])));
    }

    /// A context for the read backs' tests, or `None` where there is
    /// no GPU and none is required.
    fn context() -> Option<Context> {
        match Context::own() {
            Ok(ctx) => Some(ctx),
            Err(e) => {
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "the map's wait has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
                );
                eprintln!("SKIPPED: the map's wait has nothing to run on ({e})");
                None
            }
        }
    }

    fn staging(ctx: &Context) -> wgpu::Buffer {
        ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("a test's staging"),
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }

    /// A map whose callback is dropped unfired, as a failed surface
    /// configure on another thread drops it (issue 694), is read once
    /// its buffer is mapped: at once, without the wait's bound.
    #[test]
    fn a_mapped_buffer_whose_callback_was_dropped_is_read() {
        let Some(ctx) = context() else { return };
        let buffer = staging(&ctx);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        ctx.wait().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        drop(tx);
        ctx.read_back_failed();
        let started = std::time::Instant::now();
        assert!(matches!(ctx.landed(&rx, buffer.slice(..)), Ok(Ok(()))));
        assert!(started.elapsed() < MAP_WAIT);
        assert_eq!(
            ctx.read_back_failed(),
            1,
            "a map read starts the count again"
        );
    }

    /// A callback that never comes, on a buffer never mapped, fails
    /// the read back once the wait's bound has passed, and not before.
    #[test]
    fn a_callback_that_never_comes_fails_after_the_bound() {
        let Some(ctx) = context() else { return };
        let buffer = staging(&ctx);
        let (_tx, rx) = std::sync::mpsc::channel();
        let started = std::time::Instant::now();
        let out = ctx.landed(&rx, buffer.slice(..));
        let took = started.elapsed();
        assert!(matches!(out, Err(Error::ReadBack(_))), "{out:?}");
        assert!(took >= MAP_WAIT, "{took:?}");
        assert!(took < MAP_WAIT * 8, "{took:?}");
    }

    /// A callback that comes late, from another thread, is waited for.
    #[test]
    fn a_late_callback_is_waited_for() {
        let Some(ctx) = context() else { return };
        let buffer = staging(&ctx);
        let (tx, rx) = std::sync::mpsc::channel();
        let late = std::thread::spawn(move || {
            std::thread::sleep(MAP_WAIT / 4);
            tx.send(Ok(())).unwrap();
        });
        assert!(matches!(ctx.landed(&rx, buffer.slice(..)), Ok(Ok(()))));
        late.join().unwrap();
    }
}
