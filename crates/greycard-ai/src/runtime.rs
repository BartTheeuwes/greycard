//! ONNX Runtime, and which device runs a model: the providers are tried
//! in order and a model settles on the first one that loads and runs,
//! since a provider can accept a graph and then fail on it (WebGPU on
//! the onnx-community BiRefNet: a Split with more outputs than the
//! shader may bind; greycard's rewrite of that file, `SUBJECT_WEBGPU`,
//! runs whole on WebGPU).
//!
//! Two costs that failure used to pay every launch, fixed together
//! (notes §97): the last provider in the list is skipped past a
//! warm-up when it is CPU, which cannot fail the way WebGPU does — it
//! either builds a session or it does not (`&[Provider::WebGpu]`
//! alone still gets warmed up: it is last, but it is not CPU); and a
//! provider that failed to load or run a model is remembered, keyed
//! by the model file and the adapter that failed it, so the next
//! launch does not pay to find that out again (`record`). A
//! remembered *success* is not used to skip a warm-up: the win §97
//! measured is in not re-discovering a failure, and skipping the
//! warm-up on a remembered success would hand back a session that has
//! never actually run the graph this launch, with no provider left to
//! fall through to and nothing written back if it turns out wrong.
//!
//! ONNX Runtime itself is a shared library loaded the first time a
//! model is opened, never linked in (`dylib` has why: the build greycard
//! ships needs x86-64-v3, and linked in it killed an older processor
//! at exec). [`status`] says, without loading anything (but on Windows
//! on x86-64, where greycard's own is tried: [`TRIED_EARLY`]), whether
//! it can be had here; where it cannot, the AI features are off, every
//! [`open`] answers [`Error::Unavailable`] with the one line that says
//! why, before any provider is tried. The provider-outcome record is
//! not written then: it is about what a provider did with a model
//! file, and none was tried; the line is the log's and the caller's.
//!
//! Where the processor is why, Linux and Windows on x86-64 have a way
//! back: Microsoft's own CPU-only release ([`fetchable`] names it),
//! fetched into the model store as a model is. On Windows on x86-64 it
//! serves too where greycard's own will not load, as one that Smart App
//! Control refuses. On Windows on ARM,
//! where greycard ships no runtime at all, that release is the only
//! way the models run. Once it is there, [`refresh`] decides again and
//! it is the library loaded, with the CPU the only provider
//! ([`cpu_only`]).
//!
//! An Intel NPU is a provider too, through a plugin of Intel's fetched
//! into the model store on a machine that has one ([`crate::npu`]); it
//! is offered to the denoiser alone, and raced against the GPU as Core
//! ML is.

use std::borrow::Cow;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

use ort::session::Session;
use ort::session::builder::{AutoDevicePolicy, GraphOptimizationLevel, SessionBuilder};

mod dylib;
mod gate;
pub(crate) mod on_card;
pub(crate) mod record;
#[cfg(all(webgpu_ep, target_os = "linux"))]
mod vram;
/// The one platform whose shipped library lets us say where a model's
/// weights go (`crates/ort-dylib`).
#[cfg(all(webgpu_ep, target_os = "linux"))]
mod weights;

#[cfg(test)]
pub(crate) use on_card::flag_lock;
pub use on_card::{
    HELD, Held, OnCard, denoisers_off_card, denoisers_off_card_known, denoisers_off_here,
    forget_off_card, let_denoisers_back_on, off_card_path, on_card_now, put_off_card,
    read_denoisers_off_card, runs_held, says_device_lost, set_build_label,
};
#[cfg(any(test, feature = "testing"))]
pub use on_card::{
    here_asked_on_this_thread, off_card_for_tests, off_card_is_for_tests,
    read_store_again_for_tests, set_test_here, set_test_store,
};

pub use dylib::{FETCH_RUNTIME, LIBRARY, SHIPS, Unavailable, processor_name};
pub use gate::Gated;

/// An execution provider, in the order they are tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    /// NVIDIA through CUDA and cuDNN; only in a build with the `cuda`
    /// feature, and only when the libraries are on the system.
    Cuda,
    /// Apple's Core ML on macOS, which puts each op on the Neural
    /// Engine, the GPU, or the CPU; only in a build with the `coreml`
    /// feature, and only on macOS, where greycard's library carries it.
    CoreMl,
    /// An Intel NPU through OpenVINO's provider, a plugin fetched on a
    /// machine that has one ([`crate::npu`]). Never in [`Provider::all`]:
    /// the denoiser alone is offered it, before the GPU, and times the
    /// two.
    Npu,
    /// Any Vulkan, Metal or DX12 device through Dawn.
    WebGpu,
    Cpu,
}

impl Provider {
    /// Every provider this build can offer, fastest first.
    pub fn all() -> Vec<Provider> {
        [
            #[cfg(feature = "cuda")]
            Provider::Cuda,
            // Before WebGPU, but not on trust: `open` times the two
            // and keeps the faster.
            #[cfg(all(feature = "coreml", target_os = "macos"))]
            Provider::CoreMl,
            #[cfg(webgpu_ep)]
            Provider::WebGpu,
            Provider::Cpu,
        ]
        .to_vec()
    }

    /// Those that can be tried here: every one this build offers, or
    /// none at all where ONNX Runtime cannot be had ([`status`]).
    /// Asked without loading the runtime, so the first ask (the window
    /// asks on its render path) costs nothing: a provider this build
    /// was compiled with is one the library it ships carries, and one
    /// a library named by hand lacks fails its session build in
    /// [`open`] and the next is tried, as a provider that cannot run a
    /// graph always has been.
    ///
    /// Microsoft's CPU-only runtime, fetched where the processor cannot
    /// run greycard's own or there is none, offers the CPU alone: it
    /// carries no other provider, and trying one would only fail a
    /// session build each time a model is opened.
    ///
    /// [`models_on_cpu`] asks the same of greycard's own runtime: the
    /// CPU alone, so every model takes the path a machine without
    /// WebGPU takes (the Subject model's CPU copy, the eraser in place
    /// of the generative remove).
    pub fn available() -> Vec<Provider> {
        if status().is_err() {
            return Vec::new();
        }
        Self::offered_here(Self::all(), cpu_only(), models_on_cpu())
    }

    /// [`Provider::available`]'s choice once ONNX Runtime can be had:
    /// `all` as the build offers them, unless the runtime loaded is the
    /// CPU-only one or the models are kept on the CPU.
    fn offered_here(all: Vec<Provider>, cpu_only: bool, models_on_cpu: bool) -> Vec<Provider> {
        if cpu_only || models_on_cpu {
            vec![Provider::Cpu]
        } else {
            all
        }
    }

    /// `given` less Core ML, for a model that stays off it: Core ML is
    /// for the denoiser and Sky, whose shapes are fixed; the others
    /// (LaMa's free size, SAM's prompts) would pay a second session and
    /// two more warm runs at every load to lose the race, or fall to
    /// the CPU under static shapes, and Subject fails to compile
    /// there at all (§441).
    pub fn without_core_ml(given: &[Provider]) -> Vec<Provider> {
        given
            .iter()
            .copied()
            .filter(|p| *p != Provider::CoreMl)
            .collect()
    }

    pub fn is_available(self) -> bool {
        Self::available().contains(&self)
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::Cuda => "CUDA",
            Provider::CoreMl => "CoreML",
            Provider::Npu => "NPU",
            Provider::WebGpu => "WebGPU",
            Provider::Cpu => "CPU",
        }
    }

    /// The provider as the window and the command line name it to the
    /// user: its name, and for the CPU under the fetched CPU-only
    /// runtime, that it is the slower way, since on such a machine
    /// there is no other. Not for the provider-outcome record, which
    /// keys by [`Provider::name`].
    pub fn label(self) -> &'static str {
        if self == Provider::Cpu && cpu_only() {
            "CPU (slower)"
        } else {
            self.name()
        }
    }

    /// Whether its session takes one shape only, fixed at the load
    /// ([`open_fixed`]): Core ML's, for the Neural Engine, and the
    /// NPU's, whose graph is compiled for one.
    pub fn takes_fixed(self) -> bool {
        matches!(self, Provider::CoreMl | Provider::Npu)
    }

    /// The provider's registration for a session of `path` whose free
    /// dimensions `fixed` sets. None for the NPU, whose provider is added
    /// by its device instead (`build_session`, [`crate::npu`]).
    #[cfg_attr(
        not(all(feature = "coreml", target_os = "macos")),
        allow(unused_variables)
    )]
    fn dispatch(
        self,
        path: &Path,
        fixed: &[(&str, i64)],
    ) -> Option<ort::ep::ExecutionProviderDispatch> {
        match self {
            #[cfg(feature = "cuda")]
            Provider::Cuda => Some(ort::ep::CUDA::default().build().error_on_failure()),
            #[cfg(all(feature = "coreml", target_os = "macos"))]
            Provider::CoreMl => Some(coreml(coreml_cache(path, fixed).as_deref(), false)),
            #[cfg(webgpu_ep)]
            // The storage buffer cache is ONNX Runtime's default for
            // every session, one mode for the process: it lives on the
            // WebGPU context, made once and shared, so the first
            // session's choice would be everyone's. Lazy release (the
            // `ep.webgpuexecutionprovider.storageBufferCacheMode`
            // config entry; ort rc.13's builder option never reaches
            // ONNX Runtime) gives a dropped session's buffers back, but
            // on an RTX 5070 Ti it slowed the other models' runs: the
            // fast denoiser on a 2048 mosaic by 22 percent, the sky by
            // 20, SAM's encoder by 43 and its decoder by 40, Subject by
            // 9, and LaMa at 1024 by 5. What it saves is little: in the
            // editor, a 1024 remove after the denoiser peaked 9.4 GB
            // over the desktop under the default and 8.3 GB under lazy
            // release, the remove's own share 7.3 GB either way.
            Provider::WebGpu => Some(ort::ep::WebGPU::default().build().error_on_failure()),
            Provider::Cpu => Some(cpu_ep().build()),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// The adapter this provider would run on, named well enough to
    /// tell it apart from another one, or `None` when there is
    /// nothing to remember it by: CPU is not a piece of hardware that
    /// changes under us the way a GPU and its driver do, and neither
    /// `ort` nor ONNX Runtime's own execution providers say which
    /// adapter they picked, so this asks the graphics stack directly
    /// and only for that name, not to run anything on it.
    fn adapter_identity(self) -> Option<String> {
        match self {
            #[cfg(feature = "cuda")]
            Provider::Cuda => cuda_adapter_identity(),
            #[cfg(not(feature = "cuda"))]
            Provider::Cuda => None,
            #[cfg(all(feature = "coreml", target_os = "macos"))]
            Provider::CoreMl => coreml_machine_identity(),
            #[cfg(not(all(feature = "coreml", target_os = "macos")))]
            Provider::CoreMl => None,
            Provider::Npu => crate::npu::identity(),
            #[cfg(webgpu_ep)]
            Provider::WebGpu => webgpu_adapter_identity(),
            #[cfg(not(webgpu_ep))]
            Provider::WebGpu => None,
            Provider::Cpu => None,
        }
    }
}

/// Core ML as greycard asks for it: the ML Program format (the older
/// NeuralNetwork format takes fewer ops and no fp16 program), every
/// compute unit (Core ML picks the Neural Engine, the GPU, or the CPU
/// per op), inputs of static shape only (the Neural Engine wants one;
/// a model with free dimensions takes them fixed at load, `open_fixed`),
/// and the compiled model kept in `cache`, since Core ML compiles the
/// graph on a session's first load and that takes seconds.
/// `profile` logs where each op went and its estimated cost (Core ML's
/// compute plan, macOS 14.4 and up), to stderr through NSLog; for the
/// probe, not the editor. Built wherever the feature is on, so a Linux
/// build checks it, but registered only on macOS: no other library
/// greycard loads carries the provider.
#[cfg(feature = "coreml")]
pub fn coreml(cache: Option<&Path>, profile: bool) -> ort::ep::ExecutionProviderDispatch {
    use ort::ep::coreml::{ComputeUnits, ModelFormat};
    let mut ep = ort::ep::CoreML::default()
        .with_model_format(ModelFormat::MLProgram)
        .with_compute_units(ComputeUnits::All)
        .with_static_input_shapes(true)
        .with_profile_compute_plan(profile);
    if let Some(dir) = cache {
        ep = ep.with_model_cache_dir(dir.display());
    }
    ep.build().error_on_failure()
}

/// Where Core ML keeps its compile of the model at `path` with the
/// free dimensions `fixed`: `greycard/coreml/<key>` in the user's
/// cache, made if need be. ONNX Runtime recompiles a cached model only
/// when the graph's structure or metadata changes, not its weights, so
/// each file gets a folder of its own, keyed by its path, size, and
/// modification time and the dimensions fixed. `None`, and no cache,
/// when there is nowhere to put it.
#[cfg(all(feature = "coreml", target_os = "macos"))]
fn coreml_cache(path: &Path, fixed: &[(&str, i64)]) -> Option<std::path::PathBuf> {
    let key = coreml_cache_key(path, fixed);
    let dir = crate::store::cache_home()?
        .join("greycard")
        .join("coreml")
        .join(key);
    match std::fs::create_dir_all(&dir) {
        Ok(()) => {
            let shape = record::shape(fixed);
            mark_coreml_cache(&dir, &shape);
            sweep_coreml_cache(&dir, path, &shape);
            Some(dir)
        }
        Err(e) => {
            log::warn!(
                "no Core ML cache at {}: {e}; it compiles at every load",
                dir.display()
            );
            None
        }
    }
}

/// The file in a compile folder that names the shape it was compiled
/// at, beside what ONNX Runtime writes there.
const SHAPE_MARK: &str = "greycard-shape.txt";

/// Writes [`SHAPE_MARK`] in `dir` with `shape` (`record::shape`), if it
/// is not there already. Best effort: a folder without one is taken
/// for one made before marks, and swept as older.
#[cfg_attr(not(all(feature = "coreml", target_os = "macos")), allow(dead_code))]
fn mark_coreml_cache(dir: &Path, shape: &str) {
    let mark = dir.join(SHAPE_MARK);
    if !mark.exists() {
        let _ = std::fs::write(mark, shape);
    }
}

/// Removes the older compiles of the model at `path` beside `keep`:
/// folders under the same parent whose compile ONNX Runtime recorded
/// as made from that file (the `model.txt` it writes in each, which
/// holds the source's path), at the same `shape`, or with no shape
/// marked, which only a build from before the marks leaves. Each is a
/// compile under an older key: the file replaced, or a graph greycard
/// hands the provider differently, as `CORE_ML_UNFUSED` changed, which
/// left 431 MB for Sky alone. The same file's compile at another shape
/// (the bench's `--tile` beside the editor's default) is in use, not
/// older, and is left; so is a folder of another file, or one that
/// cannot be read.
#[cfg_attr(not(all(feature = "coreml", target_os = "macos")), allow(dead_code))]
fn sweep_coreml_cache(keep: &Path, path: &Path, shape: &str) {
    let Some(parent) = keep.parent() else { return };
    let Ok(folders) = std::fs::read_dir(parent) else {
        return;
    };
    let source = path.to_string_lossy();
    for folder in folders.flatten().map(|e| e.path()) {
        if folder == keep || !folder.is_dir() {
            continue;
        }
        let same_shape = match std::fs::read_to_string(folder.join(SHAPE_MARK)) {
            Ok(marked) => marked == shape,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        if !same_shape {
            continue;
        }
        let made_from_this = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read_to_string(e.path().join("model.txt")).ok())
            .any(|text| text.trim() == source);
        if !made_from_this {
            continue;
        }
        match std::fs::remove_dir_all(&folder) {
            Ok(()) => log::info!(
                "an older Core ML compile of {} removed: {}",
                path.display(),
                folder.display()
            ),
            Err(e) => log::warn!(
                "an older Core ML compile of {} not removed ({}): {e}",
                path.display(),
                folder.display()
            ),
        }
    }
}

/// The folder name for [`coreml_cache`]: the file's stem and the first
/// sixteen hex digits of a hash of what names that build of it.
#[cfg_attr(not(all(feature = "coreml", target_os = "macos")), allow(dead_code))]
fn coreml_cache_key(path: &Path, fixed: &[(&str, i64)]) -> String {
    use sha2::{Digest, Sha256};
    let meta = std::fs::metadata(path).ok();
    let modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut h = Sha256::new();
    // The optimizers kept off, which change the graph Core ML is
    // handed: a compile cached from another graph is not this one's.
    h.update(CORE_ML_UNFUSED.as_bytes());
    h.update(path.to_string_lossy().as_bytes());
    h.update(meta.map(|m| m.len()).unwrap_or_default().to_le_bytes());
    h.update(modified.to_le_bytes());
    for (name, size) in fixed {
        h.update(name.as_bytes());
        h.update(size.to_le_bytes());
    }
    let digest = h.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{stem}-{hex}")
}

/// A console program we ask something of, run without a console
/// window: under the editor, which has none of its own on Windows,
/// every one we start would otherwise flash one up. Elsewhere, and
/// for a program with a window of its own, the flag changes nothing.
#[cfg(any(feature = "cuda", all(feature = "coreml", target_os = "macos")))]
fn windowless(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW.
        command.creation_flags(0x0800_0000);
    }
    command
}

/// What Core ML runs on, for the provider-outcome record: the chip and
/// the macOS version, since a system update brings a new Core ML. Asked
/// once a process.
#[cfg(all(feature = "coreml", target_os = "macos"))]
fn coreml_machine_identity() -> Option<String> {
    static IDENTITY: OnceLock<Option<String>> = OnceLock::new();
    IDENTITY
        .get_or_init(|| {
            let ask = |program: &str, args: &[&str]| {
                let out = windowless(&mut std::process::Command::new(program))
                    .args(args)
                    .output()
                    .ok()?;
                let text = String::from_utf8(out.stdout).ok()?;
                let line = text.trim();
                (out.status.success() && !line.is_empty()).then(|| line.to_string())
            };
            let chip = ask("sysctl", &["-n", "machdep.cpu.brand_string"])?;
            let os = ask("sw_vers", &["-productVersion"])?;
            Some(format!("{chip}|macOS {os}"))
        })
        .clone()
}

/// wgpu's own idea of the adapter it would hand a device: name,
/// backend and driver, the same fields `greycard-ui`'s viewport logs
/// off its Slint device (`main.rs`). This is a second, short-lived
/// `wgpu::Instance` used only to read that struct — Dawn, which ONNX
/// Runtime's WebGPU execution provider actually runs on, keeps its
/// own adapter choice to itself. Probed with `Backends::PRIMARY`
/// (Vulkan, Metal, DX12), or those of them `WGPU_BACKEND` names:
/// closer to what Dawn itself offers than every backend wgpu knows,
/// and it skips GL/EGL, which a process that already holds Slint's
/// own wgpu device has no business opening a second context on. Asked
/// once a process and kept: the adapter does not change under a
/// running greycard, and asking again would pay this same cost once a
/// model file, not once a launch. It asks for what `WGPU_POWER_PREF`
/// names, high performance where it names nothing, as the window
/// does; greycard-gpu always asks high performance.
#[cfg(webgpu_ep)]
fn webgpu_adapter_identity() -> Option<String> {
    webgpu_adapter().map(|a| a.identity.clone())
}

/// What kind of GPU the WebGPU adapter is, for what its memory and its
/// driver's watchdog allow ([`webgpu_adapter_kind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterKind {
    /// A card with memory of its own: a discrete or virtual GPU.
    Card,
    /// An integrated GPU on the machine's memory, not Apple silicon: a
    /// PC's AMD or Intel one, or an Intel Mac's. Weak beside a card,
    /// and its driver resets it when one piece of work runs too long.
    Integrated,
    /// Apple silicon, whose GPU is on the machine's memory however the
    /// backend names it.
    AppleSilicon,
}

impl AdapterKind {
    /// Whether the GPU shares the machine's memory.
    pub fn unified(self) -> bool {
        self != AdapterKind::Card
    }
}

/// The kind of the WebGPU adapter: Apple silicon on any Apple silicon
/// Mac, else as wgpu reports the adapter's type. `None` when no
/// adapter answers or the one that does is a CPU or of no known type.
/// On a machine with two GPUs this follows wgpu's choice of adapter,
/// which may not be ONNX Runtime's, the same guess the adapter's
/// identity makes.
pub fn webgpu_adapter_kind() -> Option<AdapterKind> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Some(AdapterKind::AppleSilicon);
    }
    #[cfg(webgpu_ep)]
    {
        match webgpu_adapter()?.device_type {
            wgpu::DeviceType::IntegratedGpu => Some(AdapterKind::Integrated),
            wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::VirtualGpu => Some(AdapterKind::Card),
            wgpu::DeviceType::Cpu | wgpu::DeviceType::Other => None,
        }
    }
    #[cfg(not(webgpu_ep))]
    {
        None
    }
}

/// Whether the WebGPU adapter is AMD's, on which the Bayer denoisers
/// made over ([`crate::graph`]) were measured to be quicker. On an
/// RTX 5070 Ti they were a third slower, and no other maker's was tried.
/// The same guess at ONNX Runtime's adapter as [`webgpu_adapter_kind`].
fn webgpu_is_amd() -> bool {
    #[cfg(webgpu_ep)]
    {
        webgpu_adapter().is_some_and(|a| a.adapter.get_info().vendor == 0x1002)
    }
    #[cfg(not(webgpu_ep))]
    {
        false
    }
}

/// Whether the WebGPU adapter shares the machine's memory: an
/// integrated GPU or Apple silicon ([`webgpu_adapter_kind`]); `false`
/// for a discrete or virtual card, `None` where the kind is not known.
pub fn webgpu_unified() -> Option<bool> {
    webgpu_adapter_kind().map(AdapterKind::unified)
}

/// Whether the WebGPU adapter's shaders take 16-bit floats, with its
/// name: the remove's models are fp16 through and through, and ONNX
/// Runtime's WebGPU provider refuses them on a card without (an
/// NVIDIA card before Turing). `None` when no adapter answers. Same
/// adapter, and same guess, as [`webgpu_unified`].
pub fn webgpu_shader_f16() -> Option<(bool, String)> {
    #[cfg(webgpu_ep)]
    {
        webgpu_adapter().map(|a| (a.shader_f16, a.name.clone()))
    }
    #[cfg(not(webgpu_ep))]
    {
        None
    }
}

/// The bytes of the WebGPU adapter's own memory: its largest
/// device-local heap on Vulkan ([`card_heap`]), its dedicated video
/// memory on DX12.
/// `None` when no adapter answers, on Metal (a Mac's GPU has the
/// machine's memory, which the caller reads), and on any backend that
/// will not say. On an integrated GPU it is the share the driver sets
/// aside, not what the GPU can reach; [`webgpu_unified`] says when to
/// read the machine's memory instead. Same adapter, and same guess,
/// as [`webgpu_unified`].
pub fn webgpu_memory() -> Option<u64> {
    webgpu_memory_read().map(|(bytes, _)| bytes)
}

/// [`webgpu_memory`], with what it was read from, for the log:
/// Vulkan's largest device-local heap or DXGI's dedicated video memory.
pub fn webgpu_memory_read() -> Option<(u64, &'static str)> {
    #[cfg(webgpu_ep)]
    {
        webgpu_adapter()?.memory
    }
    #[cfg(not(webgpu_ep))]
    {
        None
    }
}

/// The bytes of the WebGPU adapter's own memory free now, and what
/// said so: on Windows DXGI's budget less this process's use of the
/// local segment, whichever backend wgpu took ([`dxgi_twin`]); elsewhere
/// Vulkan's budget less its use of the largest device-local heap
/// (`VK_EXT_memory_budget`), and on Windows too where DXGI does not know
/// the card. Both budgets are the driver's estimate of what this process
/// may have, other processes' use taken out. The use is all of this
/// process's, the models' sessions in it: ONNX Runtime's provider runs
/// on D3D12 on Windows, which a Vulkan driver need not count (AMD's does
/// not), and on Vulkan elsewhere. Read from the backend at each call, not
/// kept; a query of the physical device, no device made. `None` when
/// no adapter answers, on unified memory (an integrated GPU's
/// device-local heap is the firmware's carve-out, not what it can
/// reach, and a Mac's is Metal's), on a CPU adapter (lavapipe), and
/// where the backend will not say. The first answer goes to the log.
pub fn webgpu_free_memory() -> Option<(u64, &'static str)> {
    #[cfg(webgpu_ep)]
    {
        if webgpu_unified() == Some(true) {
            return None;
        }
        let a = webgpu_adapter()?;
        if matches!(a.device_type, wgpu::DeviceType::Cpu) {
            return None;
        }
        let free = adapter_free_memory(a);
        static LOGGED: std::sync::Once = std::sync::Once::new();
        LOGGED.call_once(|| match free {
            Some((bytes, from)) => log::info!(
                "{}: {:.2} GiB free, from {from}",
                a.name,
                bytes as f64 / (1u64 << 30) as f64
            ),
            None => log::info!("{}: its free memory not known", a.name),
        });
        free
    }
    #[cfg(not(webgpu_ep))]
    {
        None
    }
}

/// What is known of the WebGPU adapter's memory now, in words for the
/// log: the free figure and what it is from, and on Linux the kernel's
/// own figures where it keeps them, among them the system memory in the
/// card's use and how much of the card the processor can write to.
/// Under RADV the kernel's are all there are, wgpu leaving its budget
/// out: they are said here, and never given for the free figure, which
/// the checks before a run read. None until the adapter has been asked
/// for by something else.
pub(crate) fn webgpu_memory_said() -> Option<String> {
    #[cfg(webgpu_ep)]
    {
        let a = ADAPTER.get()?.as_ref()?;
        let free = match webgpu_free_memory() {
            Some((free, from)) => {
                format!(
                    "{:.2} GiB free, from {from}",
                    free as f64 / (1u64 << 30) as f64
                )
            }
            None => "free memory not known".to_string(),
        };
        #[cfg(target_os = "linux")]
        if let Some(reading) = a.card.as_ref().and_then(vram::Card::read) {
            return Some(format!("{}: {free}; {}", a.name, reading.said()));
        }
        return Some(format!("{}: {free}", a.name));
    }
    #[allow(unreachable_code)]
    None
}

/// The most of the card's own memory the backend has offered this
/// process so far: the largest budget [`webgpu_free_memory`] has read,
/// this process's own use counted in (DXGI's budget, or Vulkan's heap
/// budget). A run needing more had no room even with nothing of ours
/// on the card. `None` until a free figure has been read, and wherever
/// none is.
pub fn webgpu_budget_most() -> Option<u64> {
    // Where a budget is read: Vulkan's or DXGI's, not Metal's.
    #[cfg(all(webgpu_ep, any(windows, target_os = "linux", target_os = "android")))]
    {
        let most = BUDGET_MOST.load(std::sync::atomic::Ordering::Relaxed);
        return (most > 0).then_some(most);
    }
    #[allow(unreachable_code)]
    None
}

/// The budget the last read of the free memory read: what the backend
/// offers this process now, its own use counted in (as
/// [`webgpu_budget_most`]). Where it holds a run's need, what the run
/// is short of is this process's own; under it, another program's.
/// `None` until a free figure has been read, and wherever none is.
pub fn webgpu_budget_last() -> Option<u64> {
    #[cfg(all(webgpu_ep, any(windows, target_os = "linux", target_os = "android")))]
    {
        let last = BUDGET_LAST.load(std::sync::atomic::Ordering::Relaxed);
        return (last > 0).then_some(last);
    }
    #[allow(unreachable_code)]
    None
}

/// The largest budget [`adapter_free_memory`] has read ([`webgpu_budget_most`]).
#[cfg(all(webgpu_ep, any(windows, target_os = "linux", target_os = "android")))]
static BUDGET_MOST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The budget [`adapter_free_memory`] read last ([`webgpu_budget_last`]).
#[cfg(all(webgpu_ep, any(windows, target_os = "linux", target_os = "android")))]
static BUDGET_LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `budget` kept as [`webgpu_budget_last`]'s answer, and as
/// [`webgpu_budget_most`]'s where it is the largest yet.
#[cfg(all(webgpu_ep, any(windows, target_os = "linux", target_os = "android")))]
fn budget_read(budget: u64) {
    BUDGET_MOST.fetch_max(budget, std::sync::atomic::Ordering::Relaxed);
    BUDGET_LAST.store(budget, std::sync::atomic::Ordering::Relaxed);
}

/// The heap the allocator keeps after the models' sessions are dropped
/// given back to the system: on Linux with glibc, `malloc_trim(0)`,
/// which took a process from 3.65 GiB resident to 0.18 after a removal
/// (glibc keeps what ONNX Runtime freed on the host). On the Mac,
/// `malloc_zone_pressure_relief` of every zone, for the large blocks
/// that allocator keeps once they are freed; how much it gives back was
/// not measured. Elsewhere it does nothing.
pub fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` only returns free memory at the heap's top
    // and in its free lists to the system; it touches nothing in use.
    unsafe {
        libc::malloc_trim(0);
    }
    #[cfg(target_os = "macos")]
    {
        // Not in the libc crate; in libSystem since macOS 10.7.
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(
                zone: *mut libc::malloc_zone_t,
                goal: libc::size_t,
            ) -> libc::size_t;
        }
        // SAFETY: no zone means every zone, and a goal of zero as much
        // as can be given; only free memory goes, nothing in use.
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

/// The WebGPU adapter's name, as wgpu reports it, for words that name
/// the card. `None` when no adapter answers.
pub fn webgpu_name() -> Option<String> {
    #[cfg(webgpu_ep)]
    {
        webgpu_adapter().map(|a| a.name.clone())
    }
    #[cfg(not(webgpu_ep))]
    {
        None
    }
}

/// An adapter's identity, as the provider and off-card records key on
/// it: its name, backend, and driver with the driver's own words, so a
/// driver update makes it another adapter to them.
#[cfg_attr(not(webgpu_ep), allow(dead_code))]
fn adapter_identity_of(name: &str, backend: &str, driver: &str, driver_info: &str) -> String {
    format!("{name}|{backend}|{driver} {driver_info}")
}

/// What the WebGPU probe learned of the adapter.
#[cfg(webgpu_ep)]
struct Adapter {
    /// The adapter itself, kept so its free memory can be asked of the
    /// backend each time ([`webgpu_free_memory`]). It and its instance
    /// live for the process: on a laptop with two GPUs that may keep the
    /// discrete one's device nodes open, and so keep it awake.
    adapter: wgpu::Adapter,
    /// Name, backend, and driver.
    identity: String,
    /// The adapter's name alone.
    name: String,
    device_type: wgpu::DeviceType,
    /// Whether its shaders take 16-bit floats, which the remove's
    /// models are made of.
    shader_f16: bool,
    /// The bytes of its own memory, and what said so
    /// ([`webgpu_memory_read`]).
    memory: Option<(u64, &'static str)>,
    /// The card in the kernel's list, for what it counts of its memory
    /// ([`kernel_count`]).
    #[cfg(target_os = "linux")]
    card: Option<vram::Card>,
    /// The same card as DXGI has it, where wgpu's backend is Vulkan.
    #[cfg(windows)]
    dxgi: Option<IDXGIAdapter3>,
}

#[cfg(all(webgpu_ep, windows))]
use windows::Win32::{
    Foundation::LUID,
    Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
        IDXGIAdapter3, IDXGIFactory4,
    },
};

/// The LUID Windows knows a card by, from the bytes Vulkan gives it in:
/// a `LUID` as it lies in memory.
#[cfg(all(webgpu_ep, windows))]
fn luid_of(bytes: [u8; 8]) -> LUID {
    let [a, b, c, d, e, f, g, h] = bytes;
    LUID {
        LowPart: u32::from_ne_bytes([a, b, c, d]),
        HighPart: i32::from_ne_bytes([e, f, g, h]),
    }
}

/// The DXGI adapter of the card a Vulkan `adapter` is on, by its LUID:
/// `None` where wgpu's backend is not Vulkan, or the driver gives no
/// LUID, or DXGI has no such card.
#[cfg(all(webgpu_ep, windows))]
fn dxgi_twin(adapter: &wgpu::Adapter) -> Option<IDXGIAdapter3> {
    use ash::{khr, vk};
    // SAFETY: as in `adapter_memory`: only read.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let shared = hal.shared_instance();
    if !shared
        .extensions()
        .contains(&khr::get_physical_device_properties2::NAME)
    {
        return None;
    }
    let props2 =
        khr::get_physical_device_properties2::Instance::new(shared.entry(), shared.raw_instance());
    let mut id = vk::PhysicalDeviceIDProperties::default();
    let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
    // SAFETY: the physical device is the live one the adapter wraps, and
    // the instance enabled the extension the function is loaded from. A
    // driver that does not know the chained struct leaves it as it is,
    // its LUID not valid.
    unsafe { props2.get_physical_device_properties2(hal.raw_physical_device(), &mut props) };
    if id.device_luid_valid == vk::FALSE {
        return None;
    }
    // SAFETY: neither call has preconditions; the factory is live.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
        factory.EnumAdapterByLuid(luid_of(id.device_luid)).ok()
    }
}

/// DXGI's budget for this process on `adapter`'s own memory, and the
/// process's use of it, by every API.
#[cfg(all(webgpu_ep, windows))]
fn dxgi_budget(adapter: &IDXGIAdapter3) -> Option<(u64, u64)> {
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: the adapter is live, and `info` is written during the call
    // alone.
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
    Some((info.Budget, info.CurrentUsage))
}

/// What [`webgpu_free_memory`] says its figure is from where it is DXGI's.
#[cfg(all(webgpu_ep, windows))]
const DXGI_BUDGET: &str = "DXGI's local video memory budget";

/// What is free of a `budget` with `used` of it taken by this process:
/// none over it, and not known where the budget is nothing.
#[cfg(any(test, windows, target_os = "linux", target_os = "android"))]
#[cfg_attr(not(webgpu_ep), allow(dead_code))]
fn free_of(budget: u64, used: u64) -> Option<u64> {
    (budget > 0).then(|| budget.saturating_sub(used))
}

/// Which of a Vulkan device's heaps, each its size and whether it is
/// device-local, is the card's own memory: the largest device-local
/// one. A second, the 256 MB BAR window (NVIDIA's, AMD's with
/// resizable BAR the whole card), is a view into the same memory, so
/// summed it counts some of the card twice: a tester's 2 GB card read
/// as 2.2 GiB.
#[cfg_attr(not(webgpu_ep), allow(dead_code))]
#[cfg(any(test, windows, target_os = "linux", target_os = "android"))]
fn card_heap(heaps: &[(u64, bool)]) -> Option<usize> {
    (0..heaps.len())
        .filter(|&i| heaps[i].1)
        .max_by_key(|&i| heaps[i].0)
}

/// The bytes of a Vulkan card's own memory, from its heaps as
/// [`card_heap`] takes them: what [`webgpu_memory`] says on Vulkan.
#[cfg_attr(not(webgpu_ep), allow(dead_code))]
#[cfg(any(test, windows, target_os = "linux", target_os = "android"))]
fn vulkan_card_bytes(heaps: &[(u64, bool)]) -> u64 {
    card_heap(heaps).map_or(0, |i| heaps[i].0)
}

/// [`adapter_memory`]'s answer on Vulkan from the device's heaps, each
/// its size and whether it is device-local: the whole of what it does
/// with them, so its test is the reading's.
#[cfg_attr(not(webgpu_ep), allow(dead_code))]
#[cfg(any(test, windows, target_os = "linux", target_os = "android"))]
fn vulkan_card_memory(heaps: &[(u64, bool)]) -> Option<(u64, &'static str)> {
    let bytes = vulkan_card_bytes(heaps);
    (bytes > 0).then_some((bytes, "Vulkan's largest device-local heap"))
}

/// The bytes of `adapter`'s own memory, asked of the backend under
/// wgpu, which keeps it to itself, and which of the backend's answers
/// it is.
#[cfg(webgpu_ep)]
fn adapter_memory(adapter: &wgpu::Adapter) -> Option<(u64, &'static str)> {
    // Where wgpu builds its Vulkan backend: not on a Mac, where Metal
    // is the backend and the memory the machine's.
    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    {
        // VK_MEMORY_HEAP_DEVICE_LOCAL_BIT.
        const DEVICE_LOCAL: u32 = 0x1;
        // SAFETY: the guard is only read, the adapter outlives it, and
        // nothing is created or destroyed through it.
        if let Some(vk) = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() } {
            // SAFETY: the physical device is the live one the adapter
            // wraps, on the instance that enumerated it.
            let props = unsafe {
                vk.shared_instance()
                    .raw_instance()
                    .get_physical_device_memory_properties(vk.raw_physical_device())
            };
            let count = (props.memory_heap_count as usize).min(props.memory_heaps.len());
            let heaps: Vec<(u64, bool)> = props.memory_heaps[..count]
                .iter()
                .map(|h| (h.size, h.flags.as_raw() & DEVICE_LOCAL != 0))
                .collect();
            return vulkan_card_memory(&heaps);
        }
    }
    #[cfg(windows)]
    {
        // SAFETY: as above; the DXGI adapter is only described.
        if let Some(dx) = unsafe { adapter.as_hal::<wgpu::hal::api::Dx12>() } {
            // SAFETY: `GetDesc1` reads the adapter's description and
            // has no preconditions on a live adapter.
            let desc = unsafe { dx.raw_adapter().GetDesc1() }.ok()?;
            let bytes = desc.DedicatedVideoMemory as u64;
            return (bytes > 0).then_some((bytes, "DXGI's dedicated video memory"));
        }
    }
    let _ = adapter;
    None
}

/// The bytes of the adapter's own memory free now ([`webgpu_free_memory`]).
#[cfg(webgpu_ep)]
fn adapter_free_memory(of: &Adapter) -> Option<(u64, &'static str)> {
    let adapter = &of.adapter;
    // Before Vulkan's own figure, which may leave out what D3D12 took.
    #[cfg(windows)]
    if let Some((budget, used)) = of.dxgi.as_ref().and_then(dxgi_budget)
        && let Some(free) = free_of(budget, used)
    {
        budget_read(budget);
        return Some((free, DXGI_BUDGET));
    }
    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    {
        use ash::{ext, khr, vk};
        // SAFETY: as in `adapter_memory`: only read.
        if let Some(vk) = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() } {
            // wgpu leaves the extension out where a driver's answer is
            // known to be wrong (RADV), and enables
            // VK_KHR_get_physical_device_properties2 on its instance
            // wherever the loader has it; without either, not known.
            if !vk
                .physical_device_capabilities()
                .supports_extension(ext::memory_budget::NAME)
            {
                return None;
            }
            let shared = vk.shared_instance();
            if !shared
                .extensions()
                .contains(&khr::get_physical_device_properties2::NAME)
            {
                return None;
            }
            let props2 = khr::get_physical_device_properties2::Instance::new(
                shared.entry(),
                shared.raw_instance(),
            );
            let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
            let mut props = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
            // SAFETY: the physical device is the live one the adapter
            // wraps, the instance enabled the extension the function is
            // loaded from, and the device supports the chained struct.
            unsafe {
                props2.get_physical_device_memory_properties2(vk.raw_physical_device(), &mut props)
            };
            // The largest device-local heap: a card's VRAM. A second one,
            // the 256 MB BAR window (NVIDIA's, AMD's with resizable BAR),
            // is a view into the same memory, and summed would count it
            // twice.
            let heaps = props.memory_properties;
            let count = (heaps.memory_heap_count as usize).min(heaps.memory_heaps.len());
            let sized: Vec<(u64, bool)> = heaps.memory_heaps[..count]
                .iter()
                .map(|h| (h.size, h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL)))
                .collect();
            let largest = card_heap(&sized)?;
            let (budget, used) = (budget.heap_budget[largest], budget.heap_usage[largest]);
            budget_read(budget);
            return free_of(budget, used).map(|free| (free, "Vulkan's memory budget"));
        }
    }
    #[cfg(windows)]
    {
        // SAFETY: as above; the DXGI adapter is only asked.
        if let Some(dx) = unsafe { adapter.as_hal::<wgpu::hal::api::Dx12>() } {
            let (budget, used) = dxgi_budget(dx.raw_adapter())?;
            budget_read(budget);
            return free_of(budget, used).map(|free| (free, DXGI_BUDGET));
        }
    }
    let _ = adapter;
    None
}

/// The adapter's identity, type, and memory, asked once a process and
/// kept.
#[cfg(webgpu_ep)]
static ADAPTER: OnceLock<Option<Adapter>> = OnceLock::new();

/// [`webgpu_free_memory`] only once the adapter has been asked for
/// by something else: `None` while it has not, so a caller that must
/// not set off the probe (the worker's develop, logging the card's
/// free memory) blocks on nothing.
pub fn webgpu_free_memory_if_probed() -> Option<(u64, &'static str)> {
    #[cfg(webgpu_ep)]
    {
        ADAPTER.get()?;
        return webgpu_free_memory();
    }
    #[allow(unreachable_code)]
    None
}

/// [`webgpu_unified`] only once the adapter has been asked for by
/// something else, or on Apple silicon, where nothing is asked: `None`
/// while it has not, so a worker's thread blocks on nothing.
pub fn webgpu_unified_if_probed() -> Option<bool> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Some(true);
    }
    #[cfg(webgpu_ep)]
    {
        ADAPTER.get()?;
        return webgpu_unified();
    }
    #[allow(unreachable_code)]
    None
}

/// [`webgpu_card_memory`] only once the adapter has been asked for by
/// something else: `None` while it has not, so the window's thread
/// blocks on nothing.
pub fn webgpu_card_memory_if_probed() -> Option<u64> {
    #[cfg(webgpu_ep)]
    {
        ADAPTER.get()?;
        return webgpu_card_memory();
    }
    #[allow(unreachable_code)]
    None
}

/// [`webgpu_memory`] of a card of its own (a discrete or virtual GPU,
/// not a Mac's): `None` on unified memory, a CPU adapter, or one of no
/// known type. Blocks on the adapter's probe the first time.
pub fn webgpu_card_memory() -> Option<u64> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return None;
    }
    #[cfg(webgpu_ep)]
    {
        let a = webgpu_adapter()?;
        return match a.device_type {
            wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::VirtualGpu => {
                a.memory.map(|(bytes, _)| bytes)
            }
            _ => None,
        };
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(webgpu_ep)]
fn webgpu_adapter() -> Option<&'static Adapter> {
    ADAPTER
        .get_or_init(|| {
            use pollster::FutureExt as _;
            // What `WGPU_BACKEND` names, as the window's own instance
            // takes it: a start that died loading one backend's driver
            // sets it to go round that one, and so must this. Naming
            // none of these, it is not widened: the driver it keeps
            // out might be one of them.
            let asked = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
            let backends = asked & wgpu::Backends::PRIMARY;
            if backends.is_empty() {
                log::info!(
                    "WGPU_BACKEND names none of Vulkan, Metal, or DX12: the WebGPU adapter is not asked for, nor the provider remembered"
                );
                return None;
            }
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::from_env()
                        .unwrap_or(wgpu::PowerPreference::HighPerformance),
                    ..Default::default()
                })
                .block_on()
                .ok()?;
            let info = adapter.get_info();
            Some(Adapter {
                identity: adapter_identity_of(&info.name, &format!("{:?}", info.backend), &info.driver, &info.driver_info),
                name: info.name.clone(),
                device_type: info.device_type,
                shader_f16: adapter.features().contains(wgpu::Features::SHADER_F16),
                memory: adapter_memory(&adapter),
                #[cfg(target_os = "linux")]
                card: vram::Card::find(&info.device_pci_bus_id, (info.vendor, info.device)),
                #[cfg(windows)]
                dxgi: dxgi_twin(&adapter),
                adapter,
            })
        })
        .as_ref()
}

/// `nvidia-smi` is what is actually on the machines CUDA runs on
/// (Linux and Windows, with the NVIDIA driver that CUDA itself
/// needs); `ort`'s CUDA execution provider exposes no device name
/// either. `None` on any hiccup — a missing binary, an odd answer —
/// same as WebGPU with no adapter: the provider is just not
/// remembered this run. Asked once a process and kept, same reasoning
/// as `webgpu_adapter_identity`.
#[cfg(feature = "cuda")]
fn cuda_adapter_identity() -> Option<String> {
    static IDENTITY: OnceLock<Option<String>> = OnceLock::new();
    IDENTITY
        .get_or_init(|| {
            let out = windowless(&mut std::process::Command::new("nvidia-smi"))
                .args(["--query-gpu=name,driver_version", "--format=csv,noheader"])
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            let text = String::from_utf8(out.stdout).ok()?;
            let line = text.lines().next()?.trim();
            (!line.is_empty()).then(|| line.to_string())
        })
        .clone()
}

/// What names the model file a session is opened from, for the
/// provider-outcome record: the registry's id for the model and the
/// specific file's published hash (already known, checked when the
/// file arrived — `store.rs`), plus where the record lives, beside
/// that model's store directory. `None` at the call site turns the
/// record off for that load, which is what a caller without a
/// registered model (an arbitrary path from the CLI, say) passes.
#[derive(Debug, Clone, Copy)]
pub struct Remembered<'a> {
    pub store_root: &'a Path,
    pub model: &'a str,
    pub hash: &'a str,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Ort(#[from] ort::Error),
    #[error("no provider could run {model}: {tried}")]
    NoProvider { model: String, tried: String },
    #[error("{0} is not in the model store")]
    Missing(&'static str),
    #[error("the model answered with the wrong shape: {0}")]
    Shape(String),
    #[error(
        "the model's answer cannot be right ({0}); the device may be out of memory, \
         which the WebGPU provider does not report: try a smaller tile"
    )]
    Implausible(String),
    /// ONNX Runtime cannot be had on this machine: the processor, or
    /// no library, or one that would not load.
    #[error("{0}")]
    Unavailable(Unavailable),
    /// The model is not offered on these providers: one too slow on
    /// the CPU to be worth running there, say.
    #[error("{0}")]
    Unsupported(&'static str),
    /// Not begun: the card had not the memory free for it.
    #[error("{0}")]
    Short(String),
    /// Not loaded: the card was lost while the model ran on it, and it
    /// is on record as off this card, driver, and build
    /// ([`denoisers_off_here`]).
    #[error("the learned denoiser is not on this graphics card")]
    OffCard,
    /// Stopped part way: the answer was no longer wanted. Not a failure.
    #[error("stopped")]
    Stopped,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Whether ONNX Runtime can be had here, and from where: the
/// processor asked and the library looked for, once a process, and
/// nothing of it loaded (`dylib::probe`), except on Windows on x86-64,
/// where the first asking loads greycard's own ([`TRIED_EARLY`]) and so
/// takes as long as that does. Once a load has been tried,
/// its outcome: a library that is there and would not load is as off
/// as one that is not there.
pub fn status() -> std::result::Result<&'static Path, &'static Unavailable> {
    if let Some(Err(why)) = LOADED.get() {
        return Err(why);
    }
    probed().as_ref().map(|found| found.path.as_path())
}

/// Whether the AI features run on Microsoft's CPU-only runtime, fetched
/// because greycard's own cannot run or load here or greycard ships
/// none for the platform: the CPU is then the only provider, and the
/// slower one.
pub fn cpu_only() -> bool {
    !matches!(LOADED.get(), Some(Err(_)))
        && matches!(probed(), Ok(found) if found.from == dylib::Source::Fetched)
}

/// The variable that keeps every learned model on the CPU, for timing a
/// slow GPU against it: set, and neither empty nor "0".
pub const MODELS_CPU: &str = "GREYCARD_MODELS_CPU";

/// Whether the learned models are kept on the CPU ([`MODELS_CPU`]):
/// the environment read here and nowhere else, once a process, so the
/// answer cannot change under a launch. The picture's own GPU work is
/// not asked: this is only the models' providers
/// ([`Provider::available`]).
pub fn models_on_cpu() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switched_on(std::env::var_os(MODELS_CPU).as_deref()))
}

/// Whether a variable's `value` turns its switch on: set, and neither
/// empty nor "0". [`models_on_cpu`]'s reading, and the NPU's
/// ([`crate::npu::OFF_VAR`]).
pub(crate) fn switched_on(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "0")
}

/// The CPU-only runtime that would turn the AI features on here, where
/// that is why they are off: the processor cannot run greycard's own
/// library, Windows will not load it, or greycard ships none for this
/// platform, and the registry has Microsoft's for it.
pub fn fetchable() -> Option<&'static crate::Runtime> {
    status().err().and_then(Unavailable::fetchable)
}

type Decision = std::result::Result<dylib::Found, Unavailable>;

/// The decision, made once a process and again by [`refresh`] or for
/// another folder chosen for the models, with the choice it was made
/// under ([`crate::store::user_folder_generation`]): each is kept for
/// the rest of the process (a few bytes, made at most once for each
/// fetch or choice), so `status` can hand out a reference to it.
static DECIDED: RwLock<Option<(u64, &'static Decision)>> = RwLock::new(None);

/// The decision as it stands: made again where the folder for the
/// models was chosen since, so a CPU-only runtime fetched into the store
/// is looked for where the store is, whichever was read first. Not once
/// a library is loaded: that one is the process's.
fn probed() -> &'static Decision {
    let now = crate::store::user_folder_generation();
    if let Some((at, decided)) = *DECIDED.read().unwrap_or_else(|e| e.into_inner())
        && (at == now || LOADED.get().is_some())
    {
        return decided;
    }
    let mut decided = DECIDED.write().unwrap_or_else(|e| e.into_inner());
    match *decided {
        Some((at, d)) if at == now || LOADED.get().is_some() => d,
        _ => {
            let fresh: &'static Decision = Box::leak(Box::new(dylib::probe()));
            *decided = Some((now, fresh));
            fresh
        }
    }
}

/// The choice of folder the decision was last made under.
#[cfg(test)]
fn decided_under() -> Option<u64> {
    DECIDED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .map(|(at, _)| at)
}

/// Decide again, for a CPU-only runtime just fetched into the store to
/// be the one loaded; the new status. Only before a library has been
/// loaded: once one is in the process, it is the one for the rest of
/// it.
pub fn refresh() -> std::result::Result<&'static Path, &'static Unavailable> {
    if LOADED.get().is_none() {
        let fresh: &'static Decision = Box::leak(Box::new(dylib::probe()));
        let now = crate::store::user_folder_generation();
        *DECIDED.write().unwrap_or_else(|e| e.into_inner()) = Some((now, fresh));
    }
    status()
}

/// After a CPU-only runtime has been fetched into `store`: decide
/// again and, where it is now the library to use, load it at once
/// rather than at the first model, so a library that will not load on
/// this machine is said where its download was asked for.
/// `Ok(true)` when it is loaded and the AI features run on it;
/// `Ok(false)` when another library comes first (one named by hand,
/// or greycard's own where it runs), which is left
/// for the first model to load.
///
/// One that arrived whole and will not load here (a glibc older than
/// it needs, say) is removed from the store, so the next launch
/// decides as before it was fetched and offers the download again,
/// rather than taking it on its hash and offering models that cannot
/// run. This process keeps the failure: the AI features are off with
/// the loader's reason.
pub fn load_fetched(
    store: &crate::Store,
    runtime: &crate::Runtime,
) -> std::result::Result<bool, &'static Unavailable> {
    refresh()?;
    if !cpu_only() {
        return Ok(false);
    }
    init().map(|()| true).inspect_err(|why| {
        log::warn!("{why}; removing it from the store");
        if let Err(e) = store.remove_runtime(runtime) {
            log::warn!(
                "{} could not be removed: {e}",
                store.runtime_dir(runtime).display()
            );
        }
    })
}

/// Whether greycard's own library is loaded to decide on it, rather
/// than at the first model: on Windows on x86-64, where the system may
/// refuse a file that is there (Smart App Control, on one nobody
/// signed) and Microsoft's can serve in its place. Found out at the
/// first model instead, the GPU would have been taken for granted till
/// then, by the models offered and the providers listed.
const TRIED_EARLY: bool = cfg!(all(windows, target_arch = "x86_64"));

/// The outcome of [`ours_loads`]'s one try.
static OURS: OnceLock<std::result::Result<(), dylib::Refusal>> = OnceLock::new();

/// Whether greycard's own library, at `path`, loads here. It is tried
/// once a process, where [`TRIED_EARLY`]: one that loaded stays in the
/// process, where [`init`] finds it with nothing loaded again, and one
/// that did not is not tried again. Elsewhere it is taken to load,
/// untried, and [`init`] finds out.
fn ours_loads(path: &Path) -> std::result::Result<(), dylib::Refusal> {
    if TRIED_EARLY {
        return OURS.get_or_init(|| try_ours(path)).clone();
    }
    Ok(())
}

/// Load greycard's own library, at `path`, and say how that went.
///
/// By `ort::util::preload_dylib`, which asks the system's loader and
/// leaves the library loaded, and not by `ort::init_from`: `ort`
/// 2.0.0-rc.13 takes an `init_from` that failed for one that succeeded
/// the next time it is asked, whatever the path, with no library behind
/// it. So that is only ever handed one that loads, or the one failure
/// [`LOADED`] keeps.
fn try_ours(path: &Path) -> std::result::Result<(), dylib::Refusal> {
    let started = std::time::Instant::now();
    let tried = ort::util::preload_dylib(path).map_err(|e| dylib::Refusal::of(&e));
    match &tried {
        Ok(()) => log::info!(
            "greycard's own ONNX Runtime loads here: tried in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        ),
        Err(refusal) => log::warn!("{}", refusal.line(path)),
    }
    tried
}

/// The outcome of loading the library, once a process.
static LOADED: OnceLock<std::result::Result<(), Unavailable>> = OnceLock::new();

/// Whether ONNX Runtime was loaded in this process: a model was opened.
pub fn loaded() -> bool {
    matches!(LOADED.get(), Some(Ok(())))
}

/// End the process with `code`, its work done and said, without the
/// exit handlers when ONNX Runtime was loaded; return `code` for
/// `main` to hand back otherwise.
///
/// With the runtime loaded, `ort` releases its environment from an
/// exit handler (a `.fini_array` entry on Linux, `__cxa_atexit` on a
/// Mac), and the release tears down the WebGPU provider's Dawn
/// instance and with it Dawn's Vulkan instance, whose destructor calls
/// through libvulkan into a driver the loader may already have let go
/// of by then: one run in about thirty of `greycard develop
/// --ai-denoise` died with SIGSEGV, exit 139, after its file was
/// written. `ort` 2.0.0-rc.13 offers no way to release the environment
/// earlier (it is a private static, and a release of our own through
/// the C API would be released again by that handler), so the handler
/// is not run ([`end`]). A caller has every file it wrote closed by
/// then.
///
/// Windows crashed the same way: an access violation in the GPU's
/// Vulkan driver and in the shader compiler's DLL about a second after
/// the editor's window closed. There `ort` releases the environment
/// from a TLS callback at process detach, which `ExitProcess` runs on
/// the exiting thread after every DLL's own detach, tearing down Dawn,
/// D3D12 and the shader compiler under a wgpu instance that is never
/// dropped and the window's Vulkan device, and perhaps under a worker
/// thread the exit has already killed mid-call.
pub fn leave(code: u8) -> std::process::ExitCode {
    if loaded() {
        end(code)
    }
    std::process::ExitCode::from(code)
}

/// End the process with `code` now, no exit handler, destructor, DLL
/// detach or TLS callback run, on this thread or another: what
/// [`leave`] does once ONNX Runtime is loaded, and the window's quit
/// with a worker still in the driver. Stdout, stderr and the C
/// library's streams are flushed first.
///
/// By `_exit` on unix; by `TerminateProcess` on Windows, where the C
/// library's `_exit` still goes through `ExitProcess`, and with it the
/// DLL detach and TLS callbacks this skips. Every handle the
/// process holds is closed by the kernel on either, and what was
/// written through one is the file's.
pub fn end(code: u8) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    #[cfg(unix)]
    // SAFETY: `fflush(NULL)` flushes every C stdio stream, so a C or
    // C++ library's buffered output is not lost with the exit handlers
    // that would have flushed it; `_exit` then ends the process at once
    // and returns nothing to undo.
    unsafe {
        libc::fflush(std::ptr::null_mut());
        libc::_exit(i32::from(code))
    }
    #[cfg(windows)]
    {
        // SAFETY: `fflush(NULL)` flushes every stream of the C runtime
        // we link, as on unix. `GetCurrentProcess` is a pseudo-handle
        // that needs no closing, and `TerminateProcess` on it ends every
        // thread where it is and runs no code of the process's: no
        // atexit, no DLL detach, no TLS callback.
        let ended = unsafe {
            libc::fflush(std::ptr::null_mut());
            windows_sys::Win32::System::Threading::TerminateProcess(
                windows_sys::Win32::System::Threading::GetCurrentProcess(),
                u32::from(code),
            )
        };
        // Termination is under way and this thread goes with it; it
        // waits rather than running on. A refusal, which the current
        // process's own handle does not get, exits as a return would.
        if ended != 0 {
            loop {
                std::thread::park();
            }
        }
    }
    #[cfg(not(unix))]
    std::process::exit(i32::from(code));
}

/// For a test that needs ONNX Runtime and finds `why` it cannot have
/// it: a failure where `GREYCARD_REQUIRE_ORT` is set (CI, where
/// `scripts/ort-dylib.sh` has run, so a library the tests cannot find
/// is a broken build and not a machine without it), and a word on
/// stderr otherwise, for the test to return on. libtest keeps that
/// word to itself on a pass, which is why the variable exists.
#[doc(hidden)]
pub fn absent_in_test(why: &Unavailable) {
    if std::env::var_os("GREYCARD_REQUIRE_ORT").is_some_and(|v| !v.is_empty()) {
        panic!("GREYCARD_REQUIRE_ORT is set and ONNX Runtime cannot be had: {why}");
    }
    eprintln!("skipped, no ONNX Runtime (run scripts/ort-dylib.sh): {why}");
}

/// ONNX Runtime loaded, the first time a model is asked for, and the
/// environment's options set; or why it cannot be. Nothing of the
/// library is in the process before this returns `Ok` the first time,
/// unless [`ours_loads`] has loaded it already.
pub(crate) fn init() -> std::result::Result<(), &'static Unavailable> {
    // Nothing to load is not an outcome to keep: a CPU-only runtime
    // fetched later is decided again (`refresh`) and loaded then.
    let found = probed().as_ref()?;
    LOADED
        .get_or_init(|| {
            let path = &found.path;
            let started = std::time::Instant::now();
            match ort::init_from(path) {
                Ok(builder) => {
                    // Microsoft's own Windows builds carry an ETW
                    // telemetry provider, on unless told otherwise, that
                    // Windows' diagnostic data can forward: model file
                    // names and hashes, providers, devices, run counts,
                    // errors. The CPU-only fallback is one of those
                    // builds. Off, on every library: nothing of what a
                    // user runs leaves the machine.
                    builder.with_name("greycard").with_telemetry(false).commit();
                    log::info!(
                        "ONNX Runtime loaded from {} in {:.0} ms",
                        path.display(),
                        started.elapsed().as_secs_f64() * 1000.0
                    );
                    #[cfg(all(webgpu_ep, target_os = "linux"))]
                    weights::find(path);
                    Ok(())
                }
                Err(e) => {
                    // `ort`'s error says the path (ours already does)
                    // and "dlopen failed", and keeps the loader's own
                    // reason inside the libloading error it holds
                    // rather than as its source: that reason is what
                    // is worth saying.
                    let refusal = match &e {
                        ort::LoadDynamicError::Dlopen { error, .. } => dylib::Refusal::of(error),
                        other => dylib::Refusal::of(other),
                    };
                    let why = Unavailable::WouldNotLoad {
                        path: path.clone(),
                        why: refusal.why,
                    };
                    log::warn!("{why}");
                    Err(why)
                }
            }
        })
        .as_ref()
        .map(|_| ())
}

/// A session and the provider it settled on.
pub struct Loaded {
    pub session: Gated,
    pub provider: Provider,
}

/// Load `path` on the first of `providers` that loads it and passes
/// `warm`, which should run the model once on representative input —
/// except the last provider in the list when it is CPU, which is not
/// warmed up (it cannot accept a graph and then fail on the first
/// real run the way WebGPU can, so a warm-up proves nothing a session
/// build did not already prove; `&[Provider::WebGpu]` alone still
/// gets warmed up, since it is last but not CPU), and except a
/// provider `remember` already knows *failed* on this exact model
/// file and adapter, which is not even tried. A remembered success is
/// still warmed up fresh: skipping that would hand back a session
/// that has not actually run the graph this launch, with nothing to
/// fall through to and nothing written back if that turns out wrong.
///
/// Core ML and the NPU are the exceptions to "first that passes": a
/// graph Core ML partly declines runs the rest on the CPU, with a copy
/// at each cut, and it says so only in its compute plan; the NPU runs a
/// graph whole, but is not faster than every GPU. So where a GPU
/// provider follows either in the list, both are opened, `warm` is run
/// once more on each and timed, and the faster is kept; the other
/// session is dropped. The CPU after them is not tried. Each side's
/// time is remembered with its outcome, and a later load of the same
/// file at the same shape, on the same adapter and build, opens the
/// winner first without a race, the other after it only if the winner
/// fails ([`settled_race`]): one session a load, not two.
pub fn open(
    path: &Path,
    level: GraphOptimizationLevel,
    providers: &[Provider],
    remember: Option<Remembered<'_>>,
    warm: impl FnMut(&mut Session) -> ort::Result<()>,
) -> Result<Loaded> {
    open_fixed(path, None, level, providers, remember, &[], warm)
}

/// A model's sessions being opened, counted across threads, and who
/// hears when the first starts and the last ends ([`on_loading`]).
struct Loads {
    state: std::sync::Mutex<(usize, Option<Listener>)>,
}

type Listener = std::sync::Arc<dyn Fn(bool) + Send + Sync>;

impl Loads {
    const fn new() -> Self {
        Self {
            state: std::sync::Mutex::new((0, None)),
        }
    }

    fn listen(&self, listener: Listener) {
        self.lock().1 = Some(listener);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, (usize, Option<Listener>)> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One more under way; the listener told under the lock, so its
    /// starts and ends arrive in the order they happened.
    fn begin(&'static self) -> Loading {
        let mut s = self.lock();
        s.0 += 1;
        if s.0 == 1
            && let Some(l) = &s.1
        {
            l(true);
        }
        Loading { loads: self }
    }

    fn end(&self) {
        let mut s = self.lock();
        s.0 = s.0.saturating_sub(1);
        if s.0 == 0
            && let Some(l) = &s.1
        {
            l(false);
        }
    }
}

static LOADS: Loads = Loads::new();

/// A load under way, from [`loading`] until dropped.
#[must_use = "the load ends when this is dropped"]
pub struct Loading {
    loads: &'static Loads,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.loads.end();
    }
}

/// Marks a load under way until the answer is dropped: every [`open`]
/// holds one from the start, the runtime's own load included, to its
/// session warmed or its failure.
pub fn loading() -> Loading {
    LOADS.begin()
}

/// `listener` told `true` when a model starts loading with none other
/// under way, and `false` when the last under way is ready or has
/// failed, on the loading thread: for a window's word while a model
/// loads or compiles. One listener a process; a later call replaces
/// it. It must not load a model itself.
pub fn on_loading(listener: impl Fn(bool) + Send + Sync + 'static) {
    LOADS.listen(std::sync::Arc::new(listener));
}

/// [`open`], with the model's free dimensions named in `fixed` set to
/// their sizes on Core ML, which compiles a static graph for the
/// Neural Engine only when every shape is known at load, and on the
/// NPU, which compiles one only for a static graph
/// ([`Provider::takes_fixed`]). The other providers keep the graph's
/// free dimensions. `warm` should then run the fixed shape, on every
/// provider, so the timing in `open` compares like with like.
///
/// `core_ml`, where given, is the file Core ML opens in place of
/// `path`, the same network at fp16 for the denoiser
/// ([`crate::registry::core_ml_file`]); every other provider opens
/// `path`. A `remember` for such a load should name both files in its
/// hash, so a record of `path` alone on Core ML is not taken for it.
pub fn open_fixed(
    path: &Path,
    core_ml: Option<&Path>,
    level: GraphOptimizationLevel,
    providers: &[Provider],
    remember: Option<Remembered<'_>>,
    fixed: &[(&str, i64)],
    mut warm: impl FnMut(&mut Session) -> ort::Result<()>,
) -> Result<Loaded> {
    open_raced(
        path,
        core_ml,
        level,
        providers,
        remember,
        fixed,
        &[],
        |s, _| warm(s),
        |_| 1.0,
    )
}

/// [`open_fixed`] with `warm` told the provider it warms up, so each
/// can warm up on what it will run (the denoiser's tile is its
/// provider's own), and a race's two timed runs weighed by `work`, what
/// one warm run on a provider does in the caller's units: the faster a
/// unit is kept ([`quicker`]), and its time a unit is what the record
/// keeps of each side ([`race_to_record`]).
///
/// Those of `providers` in `skip` are left unopened this once. The
/// record is read and written as if they were not, so one side of a race
/// opened alone is not timed, settles nothing, and loses nothing settled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_raced(
    path: &Path,
    core_ml: Option<&Path>,
    level: GraphOptimizationLevel,
    providers: &[Provider],
    remember: Option<Remembered<'_>>,
    fixed: &[(&str, i64)],
    skip: &[Provider],
    mut warm: impl FnMut(&mut Session, Provider) -> ort::Result<()>,
    work: impl Fn(Provider) -> f64,
) -> Result<Loaded> {
    let _loading = loading();
    if let Err(why) = init() {
        return Err(Error::Unavailable(why.clone()));
    }
    let mut tried = Vec::new();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(file) = core_ml.filter(|_| providers.contains(&Provider::CoreMl)) {
        log::info!("{name}: Core ML opens {}", file.display());
    }
    let build = record::build_fingerprint(providers);
    let shape = record::shape(fixed);
    // Where the outcomes are written: the user's store as it is at the
    // write, should the folder be chosen again while this loads.
    let held_root = remember.map(|r| crate::store::HeldRoot::new(r.store_root));
    // Read once, lazily, and only with `remember` set: for a list that
    // races, to see whether the race is settled, and otherwise for a
    // provider whose adapter could be named.
    let mut entries: Option<Vec<record::Entry>> = None;
    // A race this file already ran at this shape, on this adapter and
    // build, is not run again: the winner is opened first and not
    // timed, and the other stays after it in case the winner fails.
    let settled = match remember {
        Some(r) if racer(providers).is_some() => {
            let entries = entries.get_or_insert_with(|| record::read(r.store_root));
            settled_race(entries, r.hash, providers, &build, &shape, |p| {
                p.adapter_identity()
            })
        }
        _ => None,
    };
    let mut order = match settled {
        Some(winner) => {
            log::info!(
                "{name}: {} won the race at its last load; opened without one",
                winner.name()
            );
            winner_first(providers, winner)
        }
        None => providers.to_vec(),
    };
    order.retain(|p| !skip.contains(p));
    // The raced provider's session, its timed run and the run's work,
    // held while the provider after it is timed against it.
    let mut held: Option<(Loaded, f64, f64)> = None;

    for (i, &provider) in order.iter().enumerate() {
        if held.is_some() && provider == Provider::Cpu {
            break;
        }
        let last = i + 1 == order.len();
        let racing = settled.is_none() && held.is_none() && races(provider, &order[i + 1..]);
        let timed = racing || held.is_some();
        // Started before the adapter probe (cached after its first
        // call a process, but the first call still costs something),
        // so the logged duration is honest about the whole cost of
        // settling on this provider, not just the session build.
        let t = std::time::Instant::now();
        let adapter = remember.and_then(|_| provider.adapter_identity());
        let remembered = if let (Some(r), Some(adapter)) = (remember, &adapter) {
            let entries = entries.get_or_insert_with(|| record::read(r.store_root));
            plan(entries, r.hash, provider, adapter, &build)
        } else {
            None
        };

        if let Some(record::Outcome::Failed { reason }) = &remembered {
            log::info!(
                "{name} on {}: remembered failing ({}): {reason}",
                provider.name(),
                remember
                    .map(|r| record::path(r.store_root).display().to_string())
                    .unwrap_or_default()
            );
            tried.push(format!("{}: {reason} (remembered)", provider.name()));
            continue;
        }
        let skip_warm = skip_warm(last, provider);

        let file = match core_ml {
            Some(file) if provider == Provider::CoreMl => file,
            _ => path,
        };
        let weight = work(provider);
        let outcome = try_open(
            file,
            remember.map(|r| r.model),
            level,
            provider,
            fixed,
            skip_warm,
            timed,
            &mut |s: &mut Session| warm(s, provider),
        );
        let blamed = !matches!(&outcome, Err(e) if on_card::lost_ahead(&e.to_string()));
        if let (Some(r), Some(adapter), true) = (remember, &adapter, blamed) {
            let entries = entries.get_or_insert_with(|| record::read(r.store_root));
            let recorded = match &outcome {
                Ok(_) => record::Outcome::Worked,
                Err(e) => record::Outcome::Failed {
                    reason: first_line(&e.to_string()).to_string(),
                },
            };
            let race = race_to_record(
                outcome
                    .as_ref()
                    .ok()
                    .map(|(_, run)| run.map(|s| (s, weight))),
                record::find(entries, r.hash, provider),
                adapter,
                &build,
                &shape,
            );
            let entry = record::Entry {
                model: r.model.to_string(),
                hash: r.hash.to_string(),
                provider: provider.name().to_string(),
                adapter: adapter.clone(),
                build: build.clone(),
                outcome: recorded,
                race,
            };
            // Nothing changed since the entry already on disk: not
            // worth a write, and not worth racing another process
            // over one.
            let root = held_root.as_ref().map(|h| h.now());
            match root.filter(|root| root != r.store_root) {
                Some(root) => {
                    let mut there = record::read(&root);
                    if record::find(&there, r.hash, provider) != Some(&entry) {
                        record::upsert(&mut there, entry);
                        record::write(&root, &there);
                    }
                }
                None => {
                    if record::find(entries, r.hash, provider) != Some(&entry) {
                        record::upsert(entries, entry);
                        record::write(r.store_root, entries);
                    }
                }
            }
        }
        match outcome {
            Ok((session, run)) => {
                log::info!(
                    "{name} on {} in {:.2}s",
                    provider.name(),
                    t.elapsed().as_secs_f64()
                );
                let loaded = Loaded { session, provider };
                match (held.take(), run) {
                    (None, Some(run)) if racing => {
                        log::info!(
                            "{name} on {}: a warm run in {}, timed against the next",
                            provider.name(),
                            timing(run, weight)
                        );
                        held = Some((loaded, run, weight));
                    }
                    (Some((first, first_run, first_weight)), Some(run)) => {
                        let first_name = first.provider.name();
                        let keep = if quicker((run, weight), (first_run, first_weight)) {
                            loaded
                        } else {
                            first
                        };
                        log::info!(
                            "{name}: a warm run in {} on {first_name} and {} on {}; keeping {}",
                            timing(first_run, first_weight),
                            timing(run, weight),
                            provider.name(),
                            keep.provider.name()
                        );
                        return Ok(keep);
                    }
                    (Some((first, ..)), None) => return Ok(first),
                    (None, _) => return Ok(loaded),
                }
            }
            Err(e) => {
                let text = e.to_string();
                let why = first_line(&text);
                log::warn!("{name} on {}: {why}", provider.name());
                tried.push(format!("{}: {why}", provider.name()));
            }
        }
    }
    // What the raced provider was timed against failed, or was the
    // last: it stands.
    if let Some((loaded, ..)) = held {
        return Ok(loaded);
    }
    // Each provider warned as it failed; the caller decides what the
    // whole means.
    Err(Error::NoProvider {
        model: path.display().to_string(),
        tried: tried.join("; "),
    })
}

/// The remembered outcome to trust for `provider` running the file
/// named by `hash`, given the entries already on disk and this
/// launch's adapter and build — or `None` when there is nothing to
/// trust (no entry, or one that no longer applies), in which case the
/// provider is tried fresh. Takes the adapter as a plain string,
/// rather than asking the hardware for it itself, so this — the whole
/// decision `open` makes from the record — can be driven by a test
/// without touching a real GPU.
fn plan(
    entries: &[record::Entry],
    hash: &str,
    provider: Provider,
    adapter: &str,
    build: &str,
) -> Option<record::Outcome> {
    record::find(entries, hash, provider)
        .filter(|e| record::valid(e, adapter, build))
        .map(|e| e.outcome.clone())
}

/// Whether `provider` is on record as having failed the file named by
/// `hash`, on the adapter and build this launch would use — for a
/// caller that wants the answer before ever opening a session, to
/// decide what to offer rather than what to load
/// (`subject::original_failed_on_webgpu`). `false` with nothing
/// trusted on record, or where the adapter cannot even be named (no
/// `webgpu` feature, or the probe failed).
pub fn remembered_failure(
    store_root: &Path,
    hash: &str,
    provider: Provider,
    providers: &[Provider],
) -> bool {
    // Nothing runs here at all; and the build's fingerprint is read
    // off the loaded runtime, so this is the first use where it can be.
    if init().is_err() {
        return false;
    }
    let Some(adapter) = provider.adapter_identity() else {
        return false;
    };
    let entries = record::read(store_root);
    let build = record::build_fingerprint(providers);
    matches!(
        plan(&entries, hash, provider, &adapter, &build),
        Some(record::Outcome::Failed { .. })
    )
}

/// What a load does on WebGPU ([`on_webgpu`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnWebGpu {
    /// No session is opened there.
    Nothing,
    /// One is. `spare`: the provider it is to be raced against has not
    /// failed the file, and could be opened in its place.
    Opened { spare: bool },
}

/// What a load ([`open_raced`]) of the file named by `hash` on
/// `providers`, its free dimensions `fixed`, does on WebGPU, by the
/// record of earlier loads in `store_root`: for a caller that asks the
/// card for its memory first. Nothing where the provider raced against
/// it is on record as the winner, or WebGPU as failing the file. A
/// winner that then fails to open has WebGPU opened after it all the
/// same.
pub(crate) fn on_webgpu(
    store_root: &Path,
    hash: &str,
    providers: &[Provider],
    fixed: &[(&str, i64)],
) -> OnWebGpu {
    if !providers.contains(&Provider::WebGpu) {
        return OnWebGpu::Nothing;
    }
    let entries = record::read(store_root);
    let shape = record::shape(fixed);
    #[cfg(any(test, feature = "testing"))]
    if crate::npu::by_test().is_some() {
        let build = build_by_test(providers);
        return on_webgpu_by(&entries, hash, providers, &build, &shape, adapter_by_test);
    }
    // The build's fingerprint is read off the loaded runtime; without
    // one the load itself says why it fails.
    if init().is_err() {
        return OnWebGpu::Opened { spare: false };
    }
    let build = record::build_fingerprint(providers);
    on_webgpu_by(&entries, hash, providers, &build, &shape, |p| {
        p.adapter_identity()
    })
}

/// [`on_webgpu`] of the entries on record, `adapter` naming each
/// provider's.
fn on_webgpu_by(
    entries: &[record::Entry],
    hash: &str,
    providers: &[Provider],
    build: &str,
    shape: &str,
    adapter: impl Fn(Provider) -> Option<String>,
) -> OnWebGpu {
    let failed = |p: Provider| {
        adapter(p).is_some_and(|a| {
            matches!(
                plan(entries, hash, p, &a, build),
                Some(record::Outcome::Failed { .. })
            )
        })
    };
    if failed(Provider::WebGpu) {
        return OnWebGpu::Nothing;
    }
    match settled_race(entries, hash, providers, build, shape, &adapter) {
        Some(Provider::WebGpu) => OnWebGpu::Opened { spare: false },
        Some(_) => OnWebGpu::Nothing,
        None => OnWebGpu::Opened {
            spare: racer(providers).is_some_and(|(raced, _)| !failed(raced)),
        },
    }
}

/// The adapter and the build of a test's machine
/// ([`crate::npu::set_by_test`]).
#[cfg(any(test, feature = "testing"))]
fn adapter_by_test(p: Provider) -> Option<String> {
    (p != Provider::Cpu).then(|| format!("{} by test", p.name()))
}

#[cfg(any(test, feature = "testing"))]
fn build_by_test(providers: &[Provider]) -> String {
    let names: Vec<_> = providers.iter().map(|p| p.name()).collect();
    names.join(",")
}

/// A test's machine's record of `provider` in `store_root`: it ran the
/// file named by `hash` in `run_us` at `fixed`, or failed it.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn record_by_test(
    store_root: &Path,
    hash: &str,
    providers: &[Provider],
    fixed: &[(&str, i64)],
    provider: Provider,
    run_us: Option<u64>,
) {
    let mut entries = record::read(store_root);
    let entry = record::Entry {
        model: "a test's".into(),
        hash: hash.into(),
        provider: provider.name().into(),
        adapter: adapter_by_test(provider).expect("not the CPU"),
        build: build_by_test(providers),
        outcome: match run_us {
            Some(_) => record::Outcome::Worked,
            None => record::Outcome::Failed {
                reason: "a test's".into(),
            },
        },
        race: run_us.map(|run_us| record::Race {
            shape: record::shape(fixed),
            run_us,
        }),
    };
    record::upsert(&mut entries, entry);
    record::write(store_root, &entries);
}

/// Whether to skip the warm-up run: only for CPU, and only when it is
/// the last provider tried (it always is, today, but a caller can
/// pass any slice: `&[Provider::WebGpu]` alone is CPU-free, so
/// `last` is true but this still warms up). CPU cannot accept a graph
/// and then fail on the first real run the way WebGPU can, so a
/// warm-up run proves nothing a session build did not already prove.
/// A remembered success does not skip it: see `open`'s doc comment
/// for why.
fn skip_warm(last: bool, provider: Provider) -> bool {
    last && provider == Provider::Cpu
}

/// Whether a timed run of `run` seconds doing `work` units of the
/// caller's work is quicker a unit than `than`, another run and its
/// work: the race keeps the quicker. A tie is not quicker, so it goes
/// to the side timed first, the raced provider.
fn quicker((run, work): (f64, f64), (than, than_work): (f64, f64)) -> bool {
    run / work < than / than_work
}

/// A timed warm run for the log: its seconds, and where `weight` is
/// not one unit of work, its seconds a unit, what the race compares.
fn timing(seconds: f64, weight: f64) -> String {
    if (weight - 1.0).abs() < 1e-9 {
        format!("{seconds:.3}s")
    } else {
        format!("{seconds:.3}s ({:.3}s a unit)", seconds / weight)
    }
}

/// Whether `provider` is raced against the GPU provider after it
/// rather than kept on its warm run alone: Core ML, which can pass and
/// still run most of a graph on the CPU, and the NPU, which runs a
/// graph whole but is not faster than every GPU.
fn timed_against_gpu(provider: Provider) -> bool {
    matches!(provider, Provider::CoreMl | Provider::Npu)
}

/// Whether `provider` is timed against the next GPU provider in
/// `rest` rather than kept on its warm run alone
/// ([`timed_against_gpu`]).
fn races(provider: Provider, rest: &[Provider]) -> bool {
    timed_against_gpu(provider) && rest.iter().any(|p| *p != Provider::Cpu)
}

/// The raced provider and the one it would be timed against, where
/// `providers` races them: the first [`timed_against_gpu`], and the first
/// after it that is not the CPU.
fn racer(providers: &[Provider]) -> Option<(Provider, Provider)> {
    let i = providers.iter().position(|&p| timed_against_gpu(p))?;
    let rival = providers[i + 1..]
        .iter()
        .copied()
        .find(|&p| p != Provider::Cpu)?;
    Some((providers[i], rival))
}

/// The winner of the race `providers` would run, as the record has it
/// for the file named by `hash` at `shape`: both sides' entries worked,
/// were timed at that shape, and still apply to the adapter `adapter`
/// names for each and to `build`. A tie goes to the raced provider, as
/// it does in the race. `None` when either side is missing, failed,
/// untimed, timed at another shape, or stale, and the race is run.
fn settled_race(
    entries: &[record::Entry],
    hash: &str,
    providers: &[Provider],
    build: &str,
    shape: &str,
    adapter: impl Fn(Provider) -> Option<String>,
) -> Option<Provider> {
    let (raced, rival) = racer(providers)?;
    let run = |p: Provider| {
        let adapter = adapter(p)?;
        let e = record::find(entries, hash, p)?;
        let race = e.race.as_ref()?;
        (record::valid(e, &adapter, build)
            && e.outcome == record::Outcome::Worked
            && race.shape == shape)
            .then_some(race.run_us)
    };
    let (first, second) = (run(raced)?, run(rival)?);
    Some(if second < first { rival } else { raced })
}

/// The race to write with a provider's outcome: `run` is `None` when
/// it failed, `Some(None)` when it worked untimed, and
/// `Some(Some((s, work)))` when its warm run was timed at `s` seconds
/// doing `work` units of the caller's work ([`open_raced`]), of which
/// its time a unit is kept. A timed run is this load's side of the
/// race. An untimed success keeps the side on record in `previous`
/// while that entry still applies to `adapter` and `build`, so a
/// settled race stays settled. A failure has none, which unsettles the
/// race.
fn race_to_record(
    run: Option<Option<(f64, f64)>>,
    previous: Option<&record::Entry>,
    adapter: &str,
    build: &str,
    shape: &str,
) -> Option<record::Race> {
    match run? {
        Some((seconds, work)) => Some(record::Race {
            shape: shape.to_string(),
            run_us: (seconds / work * 1e6).round() as u64,
        }),
        None => previous
            .filter(|e| record::valid(e, adapter, build))
            .and_then(|e| e.race.clone()),
    }
}

/// `providers` with `winner` moved to where the race's first side
/// stood, the other side after it; unchanged when the raced provider
/// won.
fn winner_first(providers: &[Provider], winner: Provider) -> Vec<Provider> {
    let mut order: Vec<Provider> = providers.to_vec();
    let Some((raced, _)) = racer(providers).filter(|&(raced, _)| raced != winner) else {
        return order;
    };
    let (Some(at), Some(from)) = (
        order.iter().position(|&p| p == raced),
        order.iter().position(|&p| p == winner),
    ) else {
        return order;
    };
    let p = order.remove(from);
    order.insert(at, p);
    order
}

/// The graph optimizers kept off a Core ML session. ONNX Runtime's
/// `MatMulAddFusion` turns a MatMul and the Add after it into a Gemm,
/// and the Core ML provider writes a Gemm's weight transposed into
/// the program as an inline literal rather than into the weight file,
/// where a MatMul's weight goes by reference (`gemm_op_builder.cc`,
/// 1.28). On the Sky model that put 130 weights, 336 MB of hex text,
/// into the program, and Core ML prints the whole program to text to
/// key its own cache and again in each validator: a session took 27 s
/// cold and 4.5 s from the cache, most of it in `snprintf`. Unfused,
/// Core ML fuses the pair itself from the weight file.
pub const CORE_ML_UNFUSED: &str = "MatMulAddFusion";

/// The graph optimizer kept off Subject on the CPU of an ARM64 machine
/// that is not a Mac. ONNX Runtime's `GeluFusionL2` turns the Div, Erf,
/// Add, Mul, and Mul of a GELU into one `com.microsoft.Gelu`, at fp16 as
/// at fp32, and the CPU has that op at fp32 alone (`gelu_fusion.cc` and
/// `gelu.cc`, 1.28; fixed in 1.31, microsoft/onnxruntime#32386), so the
/// session fails to build. Only there: the CPU's fp16 kernels for the
/// five ops are built for ARM64 other than Apple's, and elsewhere no
/// provider has taken them when the fusion looks, so it passes them by.
/// The name is the optimizer's own; ONNX Runtime ignores one it does
/// not know. Goes when ONNX Runtime 1.31 comes in.
const FP16_GELU_UNFUSED: &str = "GeluFusionL2";

/// The models whose files hold fp16 GELUs written out with Erf, of
/// those offered on the CPU. People's fp16 encoder has the standard
/// `Gelu` op, which the CPU has at fp16 on ARM64, and the remove's UNet,
/// which has them, is not offered without WebGPU.
const FP16_ERF_GELUS: [&str; 2] = [
    crate::registry::SUBJECT.id,
    crate::registry::SUBJECT_WEBGPU.id,
];

/// Whether this build's ONNX Runtime can have fp16 kernels on the CPU:
/// ARM64 but Apple's.
const CPU_HAS_FP16: bool = cfg!(all(target_arch = "aarch64", not(target_vendor = "apple")));

/// The graph optimizer kept off a session of `model` (its registry id,
/// where it has one) on `provider`, if any; `cpu_has_fp16` is
/// [`CPU_HAS_FP16`], handed in for the tests.
fn unfused(provider: Provider, model: Option<&str>, cpu_has_fp16: bool) -> Option<&'static str> {
    match provider {
        Provider::CoreMl => Some(CORE_ML_UNFUSED),
        Provider::Cpu if cpu_has_fp16 && model.is_some_and(|m| FP16_ERF_GELUS.contains(&m)) => {
            Some(FP16_GELU_UNFUSED)
        }
        _ => None,
    }
}

/// The CPU's provider, without ONNX Runtime's arena. With it, each
/// session kept its largest run's working memory after the run, for as
/// long as the session lived: an export of 26 frames with no GPU, the
/// three denoiser tiers, Subject, Sky, and LaMa among them, rested at
/// 13 GB between frames and peaked at 15.6 GB; without it, 1.7 GB and
/// 6.5 GB, the files the same. It costs the denoiser, which runs the
/// session once a tile and now allocates each tile's buffers afresh,
/// 6 to 9 percent of its time on the CPU; the models that run once a
/// frame (Subject, Sky, the parts, LaMa) are as quick.
fn cpu_ep() -> ort::ep::CPU {
    ort::ep::CPU::default().with_arena_allocator(false)
}

/// A session on `provider`, warmed up unless `skip_warm`, and with
/// `timed` the seconds of a second warm run: the first pays for
/// compiling shaders or a Core ML specialization, which a tile does
/// not. `model` is the registry's id for the file, where it has one.
#[allow(clippy::too_many_arguments)]
fn try_open(
    path: &Path,
    model: Option<&str>,
    level: GraphOptimizationLevel,
    provider: Provider,
    fixed: &[(&str, i64)],
    skip_warm: bool,
    timed: bool,
    warm: &mut impl FnMut(&mut Session) -> ort::Result<()>,
) -> ort::Result<(Gated, Option<f64>)> {
    // The CPU takes its weights from ONNX Runtime's own maps of the
    // files, without a copy; handed over in memory they would be copied
    // onto the heap, 5.5 GB for the remove's UNet.
    let mut weights = if provider == Provider::Cpu {
        ExternalWeights::default()
    } else {
        ExternalWeights::beside(path)
    };
    let mut run = None;
    // Built and warmed in its turn on the device: a failure drops the
    // session in it too.
    let session = Gated::open(provider, || {
        // The denoisers, made over for this provider.
        let made_over = (provider == Provider::WebGpu)
            .then(|| crate::graph::for_webgpu(path, webgpu_is_amd))
            .flatten();
        made_over_or_file(path, made_over.as_deref(), |graph| {
            let build = || build_session(path, model, level, provider, fixed, &weights, graph);
            let mut session = if provider == Provider::WebGpu {
                build_on_webgpu(path, build)?
            } else {
                build()?
            };
            // The file is the last thing opened, so its weights go
            // before the warm-up. A graph made over may yet give way to
            // the file, which would want them.
            if graph.is_none() {
                drop(std::mem::take(&mut weights));
            }
            if !skip_warm {
                warm(&mut session)?;
                if timed {
                    let t = std::time::Instant::now();
                    warm(&mut session)?;
                    run = Some(t.elapsed().as_secs_f64());
                }
            }
            Ok::<_, ort::Error>(session)
        })
    })?;
    Ok((session, run))
}

/// What `open` makes of the graph `made_over` from the file at `path`,
/// or, where there is none or `open` fails it, built or warmed, of the
/// file as it is. So a card that will not run what was made over still
/// runs the model. A device lost is not the graph's to answer for, and
/// nothing more is opened on it.
fn made_over_or_file<T, E: std::fmt::Display>(
    path: &Path,
    made_over: Option<&[u8]>,
    mut open: impl FnMut(Option<&[u8]>) -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    if made_over.is_some() {
        match open(made_over) {
            Err(e) if !on_card::says_device_lost(&e.to_string()) => log::warn!(
                "{}: the graph made over for WebGPU failed ({}); opened again from the file",
                path.display(),
                first_line(&e.to_string())
            ),
            done => return done,
        }
    }
    open(None)
}

/// `build`'s session on WebGPU of the model at `path`, its weights put
/// where they run best ([`weights`]), and the card's memory before it in
/// the log. In the device's turn, which the caller holds.
fn build_on_webgpu<T>(path: &Path, build: impl FnOnce() -> T) -> T {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if let Some(said) = webgpu_memory_said() {
        log::info!("loading {name} on WebGPU; {said}");
    }
    #[cfg(all(webgpu_ep, target_os = "linux"))]
    {
        let Some(asks) = weights::asks(path) else {
            return build();
        };
        let to = weights::decide(kernel_count(), asks);
        let (built, told) = weights::with(to, build);
        log::info!("{name}: {to}");
        if !told && matches!(to, weights::Weights::OnCard { .. }) {
            log::warn!("{name}: ONNX Runtime was not told so; its weights went where it puts them");
        }
        return built;
    }
    #[allow(unreachable_code)]
    build()
}

/// What the kernel counts of the WebGPU adapter's memory, for where a
/// model's weights go: none where the adapter is not a card of its own,
/// and none within where the kernel does not count it.
#[cfg(all(webgpu_ep, target_os = "linux"))]
fn kernel_count() -> Option<Option<vram::Reading>> {
    let (kind, card) = (
        webgpu_adapter_kind(),
        webgpu_adapter().and_then(|a| a.card.clone()),
    );
    #[cfg(test)]
    let (kind, card) = CARD_BY_TEST
        .with(|c| c.borrow().clone())
        .unwrap_or((kind, card));
    (kind == Some(AdapterKind::Card)).then(|| card.and_then(|c| c.read()))
}

#[cfg(all(test, webgpu_ep, target_os = "linux"))]
thread_local! {
    /// The adapter's kind and its card in the kernel's list, as a test
    /// on this thread has them.
    static CARD_BY_TEST: std::cell::RefCell<Option<(Option<AdapterKind>, Option<vram::Card>)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Set by a test, sessions made on this thread are built as on a
    /// CPU with fp16 kernels ([`CPU_HAS_FP16`]).
    static CPU_FP16_BY_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The optimizer kept off the last session made on this thread.
    static UNFUSED_LAST: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
}

/// A session on `provider`, `weights` handed to ONNX Runtime in memory
/// where there are any. ONNX Runtime does not fall back to reading a
/// file once a table is given: every external file the graph names
/// must be in it, under the graph's own `location`, or the build fails
/// ("not found from the table user provided"). So when the build with
/// the table fails, it is made once more without it, from the files as
/// ONNX Runtime reads them, and a model the table does not suit opens
/// as it did before the table. The options are set once and copied for
/// each attempt, and each attempt registers its provider afresh; a
/// failure setting the options or registering the provider is not
/// retried, and a provider that registers but fails when the session
/// is made (Core ML and CUDA make theirs then) or fails the graph
/// itself fails both builds and is recorded as failing once. `graph`,
/// where there is one, is opened in the file's place, once.
fn build_session(
    path: &Path,
    model: Option<&str>,
    level: GraphOptimizationLevel,
    provider: Provider,
    fixed: &[(&str, i64)],
    weights: &ExternalWeights,
    graph: Option<&[u8]>,
) -> ort::Result<Session> {
    // Intel's notes for its provider advise leaving the graph's
    // optimization to OpenVINO, ONNX Runtime's own past the basic ones
    // off. On the shipped tiers it changed nothing measured: the NPU was
    // handed the same graph at Level3, and ran it as fast.
    let level = if provider == Provider::Npu {
        GraphOptimizationLevel::Level1
    } else {
        level
    };
    let mut options = Session::builder()?.with_optimization_level(level)?;
    let cpu_has_fp16 = CPU_HAS_FP16;
    #[cfg(test)]
    let cpu_has_fp16 = cpu_has_fp16 || CPU_FP16_BY_TEST.get();
    let unfused = unfused(provider, model, cpu_has_fp16);
    #[cfg(test)]
    UNFUSED_LAST.set(unfused);
    if let Some(optimizer) = unfused {
        options = options.with_disabled_optimizers(optimizer)?;
    }
    if provider.takes_fixed() {
        for &(name, size) in fixed {
            options = options.with_dimension_override(name, size)?;
        }
    }
    // The provider is registered on each attempt's own copy, never on
    // the options both copy: a copy of the options shares the provider
    // factory registered on them, and ONNX Runtime's WebGPU factory
    // takes its hold on the process's WebGPU context once, when it is
    // made, but lets go once for every session made from it, so two
    // sessions from one registration let the context go once too often
    // and the next session on it crashes.
    // A provider that will not register fails here, once, and is not
    // retried: only the build is.
    let registered = |builder: SessionBuilder| -> ort::Result<SessionBuilder> {
        if provider == Provider::Npu {
            return crate::npu::on_npu(builder);
        }
        // `ort` asks ONNX Runtime to choose the device of a session
        // handed no provider, the most efficient one, and the CPU's
        // provider only sets the arena, handing none: with Intel's
        // provider registered, ONNX Runtime put such a session on the
        // NPU, which failed to compile its free shapes. The CPU is asked
        // for by name.
        let builder = if provider == Provider::Cpu {
            builder.with_auto_device(AutoDevicePolicy::PreferCPU)?
        } else {
            builder
        };
        Ok(match provider.dispatch(path, fixed) {
            Some(ep) => builder.with_execution_providers([ep])?,
            None => builder,
        })
    };
    if let Some(graph) = graph {
        return registered(options)?.commit_from_memory(graph);
    }
    let table = weights.files();
    if !table.is_empty() {
        match with_table(registered(options.clone())?, &table, path) {
            Ok(session) => return Ok(session),
            Err(e) => log::info!(
                "{}: the session with its weights in memory failed ({}); built again from the files",
                path.display(),
                first_line(&e.to_string())
            ),
        }
    }
    with_table(registered(options)?, &[], path)
}

/// The session `builder` makes with `table`'s files handed over in
/// memory, or from the files alone when `table` is empty.
fn with_table(
    mut builder: SessionBuilder,
    table: &[(&str, &[u8])],
    path: &Path,
) -> ort::Result<Session> {
    for &(name, bytes) in table {
        // SAFETY: the builder keeps the slice only until it is dropped,
        // at the end of this function, on every path out of it (an
        // error drops it inside the `?`); the `Session` keeps none of
        // it, and ONNX Runtime copies the tensors into the graph ("the
        // buffer can be freed after session creation",
        // `AddExternalInitializersFromFilesInMemory`, 1.28). The maps
        // behind `table` outlive this call.
        let bytes: &'static [u8] =
            unsafe { std::slice::from_raw_parts(bytes.as_ptr(), bytes.len()) };
        builder = builder.with_external_initializer_file_in_memory(name, Cow::Borrowed(bytes))?;
    }
    builder.commit_from_file(path)
}

/// A model's external weight files, each mapped once for the session
/// being built.
///
/// ONNX Runtime maps an external initializer's bytes from its file one
/// tensor at a time, an `mmap` each. The remove's UNet names 3216
/// tensors in two files, and on macOS those calls took three quarters
/// of a session's build: 10.4 s for the Fast UNet on an M5, 1.7 to 2.6 s
/// with each file mapped once and handed over in memory, 9.2 s and 1.4 s
/// for the 25-step one (§482). Every `*.onnx_data` beside the model is
/// offered, under its own name, as the graph's `location` fields name
/// them; ONNX Runtime takes the tensors a graph names from the files it
/// names and passes over files it does not name. Either every file is
/// mapped or none is (a table missing one the graph names fails the
/// build), and a build the table does not suit is made again without it
/// ([`build_session`]). Not for the CPU, which takes ONNX Runtime's own
/// maps without a copy (`try_open`).
#[derive(Default)]
struct ExternalWeights {
    files: Vec<(String, memmap2::Mmap)>,
}

impl ExternalWeights {
    fn beside(model: &Path) -> Self {
        let Some(dir) = model.parent() else {
            return Self { files: Vec::new() };
        };
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "onnx_data") {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // SAFETY: the map is read only, and only while the session
            // is built. The model store replaces a file by renaming a
            // finished copy over it (`store.rs`), never by writing into
            // it, so the mapped file is not truncated under the map.
            let mapped = std::fs::File::open(&path).and_then(|f| unsafe { memmap2::Mmap::map(&f) });
            match mapped {
                Ok(map) => files.push((name.to_string(), map)),
                Err(e) => {
                    // A table missing one file the graph names fails the
                    // build, so one file not mapped means none offered.
                    log::debug!(
                        "{}: not mapped ({e}); ONNX Runtime reads the weights itself",
                        path.display()
                    );
                    return Self::default();
                }
            }
        }
        Self { files }
    }

    /// Each file's name and bytes, for as long as `self` lives.
    fn files(&self) -> Vec<(&str, &[u8])> {
        self.files
            .iter()
            .map(|(name, map)| (name.as_str(), &map[..]))
            .collect()
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A graph made over that fails is followed by the file, a device
    /// lost by nothing, and a file nothing was made of is opened once.
    #[test]
    fn a_graph_made_over_that_fails_gives_way_to_the_file() {
        let opened = |made_over: Option<&[u8]>, fails: Option<&str>| {
            let mut tries = Vec::new();
            let out = made_over_or_file(Path::new("a.onnx"), made_over, |graph| {
                tries.push(graph.is_some());
                match fails.filter(|_| graph.is_some()) {
                    Some(why) => Err(why),
                    None => Ok(()),
                }
            });
            (tries, out.is_ok())
        };
        let graph = Some(&[1u8][..]);
        assert_eq!(opened(graph, None), (vec![true], true));
        assert_eq!(opened(graph, Some("a shader")), (vec![true, false], true));
        assert_eq!(opened(graph, Some("device lost")), (vec![true], false));
        assert_eq!(opened(None, None), (vec![false], true));
    }

    /// Where ONNX Runtime comes from is decided again for a folder
    /// chosen for the models after the first decision, so a CPU-only
    /// runtime in that folder is found whichever was read first, at
    /// the start or mid-session.
    #[test]
    fn the_runtime_is_looked_for_in_the_folder_chosen_since() {
        let _ = status();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/runtime-chosen");
        let choice = crate::store::choose_user_folder_for_test(Some(dir));
        let now = crate::store::user_folder_generation();
        let _ = status();
        if LOADED.get().is_none() {
            assert_eq!(decided_under(), Some(now));
        }
        drop(choice);
        let _ = status();
        if LOADED.get().is_none() {
            assert_eq!(
                decided_under(),
                Some(crate::store::user_folder_generation())
            );
        }
    }

    /// Greycard's own library is tried ahead of a model on Windows on
    /// x86-64 alone: elsewhere it is taken to load, with nothing tried
    /// and nothing kept, as it always was.
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    #[test]
    fn our_library_is_tried_early_on_windows_alone() {
        assert_eq!(ours_loads(Path::new("/nowhere/at/all")), Ok(()));
        let _ = status();
        assert!(OURS.get().is_none());
    }

    /// A library of ours that is junk is refused by the system's own
    /// loader and gives way, and a good one still loads after it in the
    /// same process, a session made on it. In a process of its own, as
    /// `ort` keeps the first library that loads for all of it.
    #[test]
    fn a_junk_library_is_refused_and_a_good_one_loads_after_it() {
        const CHILD: &str = "GREYCARD_TEST_JUNK_RUNTIME";
        let Some(dir) = std::env::var_os(CHILD) else {
            let dir =
                std::env::temp_dir().join(format!("greycard-junk-runtime-{}", std::process::id()));
            greycard_core::testing::remove_dir_retry(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join(LIBRARY),
                b"not a library, and long enough to say so",
            )
            .unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "--nocapture",
                    "runtime::tests::a_junk_library_is_refused_and_a_good_one_loads_after_it",
                ])
                .env(CHILD, &dir)
                .output()
                .unwrap();
            greycard_core::testing::remove_dir_retry(&dir);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && said.contains("1 passed"),
                "{said}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        };
        let exe = Path::new(&dir).join("greycard-ui");
        let runtime = Some(&crate::registry::ONNXRUNTIME_CPU_WINDOWS_X64);
        let facts = dylib::Facts {
            missing: Vec::new(),
            processor: None,
            env: None,
            exe: Some(&exe),
            runtime,
            shipped: true,
        };
        let refusal = std::cell::RefCell::new(None);
        let off = dylib::decide(
            &facts,
            Path::is_file,
            |p| try_ours(p).inspect_err(|r| *refusal.borrow_mut() = Some(r.clone())),
            || None,
        );
        assert_eq!(
            off,
            Err(Unavailable::OursWouldNotLoad {
                blocked: false,
                runtime
            })
        );
        let refusal = refusal.into_inner().unwrap();
        assert_eq!(refusal.number.is_some(), cfg!(windows), "{refusal:?}");
        assert!(!loaded());
        if let Err(why) = status() {
            absent_in_test(why);
            return;
        }
        init().unwrap();
        assert!(loaded());
        // Asks the library itself, which a handle to none would not
        // survive.
        Session::builder().unwrap();
    }

    /// The card's free memory, where the backend says it, is no more
    /// than its whole memory; unified memory, a CPU adapter (lavapipe),
    /// and no adapter say nothing. Only the physical device is asked:
    /// no device is made.
    #[test]
    fn the_free_memory_is_within_the_cards() {
        let first = webgpu_free_memory();
        let second = webgpu_free_memory();
        eprintln!(
            "free: {first:?}, then {second:?}; whole: {:?}",
            webgpu_memory_read()
        );
        if let Some((free, _)) = first {
            let whole = webgpu_memory().expect("a card that says what is free says its size");
            assert!(free <= whole, "{free} free of {whole}");
        }
        assert_eq!(first.is_some(), second.is_some());
        if webgpu_unified() == Some(true) {
            assert!(first.is_none());
        }
    }

    #[test]
    fn free_is_the_budget_less_the_use() {
        assert_eq!(free_of(16 << 30, 3 << 30), Some(13 << 30));
        // Over its budget, a process has nothing free.
        assert_eq!(free_of(1 << 30, 2 << 30), Some(0));
        assert_eq!(free_of(0, 0), None);
    }

    /// The bytes are the struct's own, low part first.
    #[cfg(all(webgpu_ep, windows))]
    #[test]
    fn a_luid_is_read_as_it_lies() {
        let luid = luid_of([0x78, 0x56, 0x34, 0x12, 0xfe, 0xff, 0xff, 0xff]);
        assert_eq!((luid.LowPart, luid.HighPart), (0x1234_5678, -2));
    }

    /// Each of the machine's Vulkan adapters DXGI finds is the same card
    /// there, and the adapter the models run on, found so, is read from
    /// DXGI, whose use counts D3D12's. A machine with none (CI) has
    /// nothing to ask. No device is made.
    #[cfg(all(webgpu_ep, windows))]
    #[test]
    fn a_vulkan_card_is_read_from_dxgi() {
        use pollster::FutureExt as _;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        for adapter in instance
            .enumerate_adapters(wgpu::Backends::VULKAN)
            .block_on()
        {
            let info = adapter.get_info();
            let twin = dxgi_twin(&adapter);
            eprintln!(
                "{}: budget and use {:?}",
                info.name,
                twin.as_ref().and_then(dxgi_budget)
            );
            let Some(twin) = twin else { continue };
            // SAFETY: the adapter is live, and is only described.
            let desc = unsafe { twin.GetDesc1() }.expect("DXGI describes its adapter");
            assert_eq!((desc.VendorId, desc.DeviceId), (info.vendor, info.device));
        }
        if let Some(a) = webgpu_adapter()
            && a.dxgi
                .as_ref()
                .and_then(dxgi_budget)
                .is_some_and(|b| b.0 > 0)
            && let Some((_, from)) = webgpu_free_memory()
        {
            assert_eq!(from, DXGI_BUDGET);
        }
    }

    /// The kernel's count, for each of the machine's cards it keeps one
    /// for: the card found is the adapter's own, and the figures hold
    /// together. A machine with none (CI, lavapipe) has nothing to ask.
    /// The adapters are only listed and the card's node opened, as a
    /// device on it would: no device is made on any.
    #[cfg(all(webgpu_ep, target_os = "linux"))]
    #[test]
    fn the_kernels_count_is_within_the_cards() {
        use pollster::FutureExt as _;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        for adapter in instance
            .enumerate_adapters(wgpu::Backends::VULKAN)
            .block_on()
        {
            let info = adapter.get_info();
            let id = (info.vendor, info.device);
            let card = vram::Card::find(&info.device_pci_bus_id, id);
            let node = card.as_ref().and_then(vram::Card::render_node);
            let _open = node.and_then(|n| std::fs::File::open(n).ok());
            let reading = card.as_ref().and_then(vram::Card::read);
            eprintln!("{}: {card:?}, {reading:?}", info.name);
            let Some(reading) = reading else { continue };
            assert!(reading.used <= reading.total);
            assert!(reading.own.is_none_or(|own| own <= reading.total));
        }
        // And the adapter the models run on has its own.
        if let Some(a) = webgpu_adapter() {
            let info = a.adapter.get_info();
            let id = (info.vendor, info.device);
            assert_eq!(a.card, vram::Card::find(&info.device_pci_bus_id, id));
        }
    }

    #[test]
    fn cpu_is_always_offered_last() {
        let all = Provider::all();
        assert_eq!(all.last(), Some(&Provider::Cpu));
        // Where the runtime can be had, CPU is among what is offered;
        // where it cannot, nothing is.
        match status() {
            Ok(_) => assert!(Provider::available().contains(&Provider::Cpu)),
            Err(why) => {
                absent_in_test(why);
                assert!(Provider::available().is_empty());
            }
        }
    }

    /// With the library (scripts/ort-dylib.sh has run), a file that is
    /// not there fails on each provider tried; without it, nothing is
    /// tried, and the answer is why.
    #[test]
    fn a_missing_file_fails_on_every_provider() {
        let e = open(
            Path::new("/nonexistent/model.onnx"),
            GraphOptimizationLevel::Level1,
            &[Provider::Cpu],
            None,
            |_| Ok(()),
        )
        .err()
        .expect("no such file");
        match status() {
            Ok(_) => {
                assert!(matches!(e, Error::NoProvider { .. }));
                assert!(e.to_string().contains("CPU"));
            }
            Err(why) => {
                absent_in_test(why);
                assert!(matches!(&e, Error::Unavailable(u) if u == why));
                assert!(e.to_string().starts_with("the AI features are off: "));
            }
        }
    }

    #[test]
    fn the_models_variable_is_on_when_set_and_neither_empty_nor_zero() {
        let on = |v: Option<&str>| switched_on(v.map(std::ffi::OsStr::new));
        assert!(!on(None));
        assert!(!on(Some("")));
        assert!(!on(Some("0")));
        assert!(on(Some("1")));
        assert!(on(Some("yes")));
    }

    /// With the models kept on the CPU, every model kind is offered the
    /// CPU alone, and takes the path of a machine without WebGPU: the
    /// Subject model's CPU copy, and no generative remove (it asks for
    /// WebGPU in the list). Off, the build's providers as before.
    #[test]
    fn models_kept_on_the_cpu_are_offered_the_cpu_alone() {
        let all = vec![
            Provider::Cuda,
            Provider::CoreMl,
            Provider::WebGpu,
            Provider::Cpu,
        ];
        let kept = Provider::offered_here(all.clone(), false, true);
        assert_eq!(kept, [Provider::Cpu]);
        // Sky, depth, and the denoiser take the list as it is.
        for offered in [
            crate::subject::offered,
            crate::sam::offered,
            crate::sam3::offered,
            crate::fill::offered,
        ] {
            assert_eq!(offered(&kept), [Provider::Cpu]);
        }
        let none = |_: &crate::Model| false;
        assert_eq!(
            crate::subject::pick(kept.contains(&Provider::WebGpu), none, none, none).id,
            crate::SUBJECT.id
        );
        assert!(!kept.contains(&Provider::WebGpu));

        assert_eq!(Provider::offered_here(all.clone(), false, false), all);
        assert_eq!(
            Provider::offered_here(all.clone(), true, false),
            [Provider::Cpu]
        );
        assert_eq!(
            crate::subject::pick(true, none, none, none).id,
            crate::SUBJECT_WEBGPU.id
        );
    }

    #[test]
    fn the_last_provider_skips_the_warm_up_only_when_it_is_cpu() {
        assert!(skip_warm(true, Provider::Cpu));
        assert!(!skip_warm(true, Provider::WebGpu));
        assert!(!skip_warm(true, Provider::Cuda));
    }

    #[test]
    fn cpu_still_warms_up_when_it_is_not_last() {
        assert!(!skip_warm(false, Provider::Cpu));
    }

    #[test]
    fn core_ml_is_timed_against_a_gpu_provider_after_it_and_nothing_else() {
        assert!(races(Provider::CoreMl, &[Provider::WebGpu, Provider::Cpu]));
        assert!(!races(Provider::CoreMl, &[Provider::Cpu]));
        assert!(!races(Provider::CoreMl, &[]));
        assert!(!races(Provider::WebGpu, &[Provider::Cpu]));
        assert!(!races(Provider::Cuda, &[Provider::WebGpu]));
    }

    #[test]
    fn a_model_kept_off_core_ml_keeps_the_rest_in_order() {
        let all = [Provider::CoreMl, Provider::WebGpu, Provider::Cpu];
        assert_eq!(
            Provider::without_core_ml(&all),
            vec![Provider::WebGpu, Provider::Cpu]
        );
        assert_eq!(
            Provider::without_core_ml(&[Provider::Cpu]),
            vec![Provider::Cpu]
        );
    }

    #[test]
    fn core_ml_comes_before_webgpu_where_it_is_built() {
        let all = Provider::all();
        let at = |p| all.iter().position(|q| *q == p);
        if cfg!(all(feature = "coreml", target_os = "macos", webgpu_ep)) {
            assert!(at(Provider::CoreMl) < at(Provider::WebGpu));
        } else if cfg!(all(feature = "coreml", target_os = "macos")) {
            // An Intel Mac: Core ML and the CPU, no WebGPU.
            assert_eq!(at(Provider::CoreMl), Some(0));
            assert_eq!(at(Provider::WebGpu), None);
        } else {
            assert_eq!(at(Provider::CoreMl), None);
        }
        assert_eq!(Provider::CoreMl.name(), "CoreML");
    }

    /// WebGPU is offered wherever the runtime greycard ships carries
    /// it: not on an Intel Mac (our own build, Core ML alone) nor on
    /// ARM64 Linux (pyke's CPU-only build), whose sessions it would
    /// only fail.
    #[test]
    fn webgpu_is_offered_where_the_shipped_runtime_has_it() {
        let without = cfg!(any(
            all(target_os = "macos", target_arch = "x86_64"),
            all(target_os = "linux", target_arch = "aarch64"),
        ));
        assert_eq!(
            Provider::all().contains(&Provider::WebGpu),
            cfg!(feature = "webgpu") && !without
        );
        assert_eq!(Provider::all().last(), Some(&Provider::Cpu));
    }

    /// A file's Core ML compile is kept apart from another file's, and
    /// from the same file's at other fixed sizes or after it changes.
    #[test]
    fn each_model_file_and_fixed_shape_has_a_core_ml_cache_of_its_own() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-runtime-coreml-key-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("denoise-fast.onnx");
        let b = dir.join("denoise-best.onnx");
        std::fs::write(&a, b"one").unwrap();
        std::fs::write(&b, b"one").unwrap();
        let fixed = [("h", 608), ("w", 608)];
        let key = coreml_cache_key(&a, &fixed);
        assert!(key.starts_with("denoise-fast-"), "{key}");
        assert_eq!(key, coreml_cache_key(&a, &fixed));
        assert_ne!(key, coreml_cache_key(&b, &fixed));
        assert_ne!(key, coreml_cache_key(&a, &[("h", 304), ("w", 304)]));
        assert_ne!(key, coreml_cache_key(&a, &[]));
        std::fs::write(&a, b"other").unwrap();
        assert_ne!(key, coreml_cache_key(&a, &fixed));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Making a file's compile folder removes that file's compiles
    /// under older keys, as ONNX Runtime lays them out (a folder a
    /// partition, its `model.txt` naming the source): one at the same
    /// shape, and one from before the shape marks. It leaves the same
    /// file's compile at another shape, another file's, and a folder
    /// with no record of its source.
    #[test]
    fn an_older_core_ml_compile_of_the_same_file_is_swept() {
        let root = std::env::temp_dir().join(format!(
            "greycard-runtime-coreml-sweep-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&root);
        let cache = root.join("coreml");
        let denoiser = root.join("models").join("denoise-v20.onnx");
        let sky = root.join("models").join("eomt-s-coco-640.onnx");
        let at = record::shape(&[("h", 608), ("w", 608)]);
        let compile = |name: &str, source: Option<&Path>, shape: Option<&str>| {
            let folder = cache.join(name);
            let part = folder.join("15121039830728902357");
            std::fs::create_dir_all(part.join("0_static_mlprogram")).unwrap();
            if let Some(source) = source {
                std::fs::write(part.join("model.txt"), source.to_string_lossy().as_bytes())
                    .unwrap();
            }
            if let Some(shape) = shape {
                mark_coreml_cache(&folder, shape);
            }
            folder
        };
        let replaced = compile("denoise-v20-1111111111111111", Some(&denoiser), Some(&at));
        let unmarked = compile("denoise-v20-3b5ae551c565f67b", Some(&denoiser), None);
        let other_tile = compile(
            "denoise-v20-2222222222222222",
            Some(&denoiser),
            Some("h=352,w=352"),
        );
        let keep = compile("denoise-v20-25b1585071afb68d", Some(&denoiser), Some(&at));
        let other_file = compile("eomt-s-coco-640-5ccff4f64851c189", Some(&sky), Some(""));
        let unknown = compile("denoise-v20-0000000000000000", None, Some(&at));

        sweep_coreml_cache(&keep, &denoiser, &at);
        assert!(!replaced.exists());
        assert!(!unmarked.exists());
        assert!(other_tile.exists());
        assert!(keep.exists());
        assert!(other_file.exists());
        assert!(unknown.exists());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The weight files offered with a model are the `*.onnx_data`
    /// beside it, under their own names and with their bytes; nothing
    /// else in the folder, and nothing for a model with none.
    #[test]
    fn the_weights_beside_a_model_are_mapped_by_name() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-runtime-weights-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("unet-512.onnx");
        std::fs::write(&model, b"graph").unwrap();
        std::fs::write(dir.join("unet.onnx_data"), b"weights").unwrap();
        std::fs::write(dir.join("unet-lora.onnx_data"), b"lora").unwrap();
        std::fs::write(dir.join("LICENSE.txt"), b"text").unwrap();
        let weights = ExternalWeights::beside(&model);
        let mut files: Vec<(String, Vec<u8>)> = weights
            .files()
            .into_iter()
            .map(|(name, bytes)| (name.to_string(), bytes.to_vec()))
            .collect();
        files.sort();
        assert_eq!(
            files,
            vec![
                ("unet-lora.onnx_data".to_string(), b"lora".to_vec()),
                ("unet.onnx_data".to_string(), b"weights".to_vec()),
            ]
        );
        drop(weights);
        let alone = dir.join("alone");
        std::fs::create_dir_all(&alone).unwrap();
        std::fs::write(alone.join("sky.onnx"), b"graph").unwrap();
        assert!(
            ExternalWeights::beside(&alone.join("sky.onnx"))
                .files()
                .is_empty()
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An `ExternalWeights` holding one file of `values`, from an
    /// anonymous map rather than a file beside the model, so that what
    /// a session built with it answers shows whether it read the table.
    fn table_of(name: &str, values: &[f32]) -> ExternalWeights {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut map = memmap2::MmapMut::map_anon(bytes.len()).unwrap();
        map.copy_from_slice(&bytes);
        ExternalWeights {
            files: vec![(name.to_string(), map.make_read_only().unwrap())],
        }
    }

    /// The fixtures' model run on `[1, 2, 3, 4]`.
    fn add(session: &mut Session) -> Vec<f32> {
        let x = ort::value::Tensor::from_array(([1usize, 4], vec![1.0f32, 2.0, 3.0, 4.0])).unwrap();
        let outputs = session.run(ort::inputs!["x" => x]).unwrap();
        outputs["y"].try_extract_tensor::<f32>().unwrap().1.to_vec()
    }

    /// The CPU's sessions are made without the arena that held each
    /// one's largest run between frames ([`cpu_ep`]), and still answer.
    #[test]
    fn the_cpu_runs_without_its_arena() {
        assert!(
            format!("{:?}", cpu_ep()).contains("use_arena: false"),
            "{:?}",
            cpu_ep()
        );
        assert!(Provider::Cpu.dispatch(Path::new("add.onnx"), &[]).is_some());
        if let Err(why) = init() {
            absent_in_test(why);
            return;
        }
        let model =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/external/named/add.onnx");
        let mut session = build_session(
            &model,
            None,
            GraphOptimizationLevel::Level1,
            Provider::Cpu,
            &[],
            &ExternalWeights::default(),
            None,
        )
        .unwrap();
        assert_eq!(add(&mut session), [11.0, 22.0, 33.0, 44.0]);
        assert_eq!(add(&mut session), [11.0, 22.0, 33.0, 44.0]);
    }

    /// GELU fusion is kept off Subject's two files on the CPU where it
    /// has fp16 kernels, and nothing else changes: every other session
    /// has the optimizers it had, Core ML's own among them.
    #[test]
    fn gelu_fusion_is_off_for_subject_on_an_arm_cpu_alone() {
        use crate::registry::{MODELS, SUBJECT, SUBJECT_WEBGPU};
        let subject = [SUBJECT.id, SUBJECT_WEBGPU.id];
        let models = MODELS.iter().map(|m| Some(m.id)).chain([None]);
        for model in models {
            for provider in [
                Provider::Cuda,
                Provider::CoreMl,
                Provider::Npu,
                Provider::WebGpu,
                Provider::Cpu,
            ] {
                for cpu_has_fp16 in [false, true] {
                    let is_subject = model.is_some_and(|m| subject.contains(&m));
                    let expected = match provider {
                        Provider::CoreMl => Some("MatMulAddFusion"),
                        Provider::Cpu if cpu_has_fp16 && is_subject => Some("GeluFusionL2"),
                        _ => None,
                    };
                    assert_eq!(
                        unfused(provider, model, cpu_has_fp16),
                        expected,
                        "{model:?} on {} (fp16 on the CPU: {cpu_has_fp16})",
                        provider.name()
                    );
                }
            }
        }
        for id in subject {
            assert!(MODELS.iter().any(|m| m.id == id), "{id} is a model");
        }
        assert_eq!(
            CPU_HAS_FP16,
            cfg!(any(
                all(windows, target_arch = "aarch64"),
                all(target_os = "linux", target_arch = "aarch64"),
            ))
        );
    }

    /// ONNX Runtime knows the optimizer by the name we give it (it says
    /// nothing of one it does not): the fp32 fixture's Erf GELU, which
    /// it fuses left alone, stays as written with the name disabled.
    #[test]
    fn gelu_fusion_goes_by_the_name_we_turn_off() {
        if let Err(why) = init() {
            absent_in_test(why);
            return;
        }
        let scratch = greycard_core::testing::Scratch::new("gelu-fusion");
        let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/erf-gelu-fp32.onnx");
        // Whether the graph ONNX Runtime ran holds a Gelu, and an Erf.
        let ran = |name: &str, optimizer: Option<&str>| {
            let written = scratch.path().join(name);
            let mut options = Session::builder()
                .unwrap()
                .with_optimization_level(GraphOptimizationLevel::Level3)
                .unwrap()
                .with_optimized_model_path(&written)
                .unwrap();
            if let Some(optimizer) = optimizer {
                options = options.with_disabled_optimizers(optimizer).unwrap();
            }
            drop(options.commit_from_file(&model).unwrap());
            let graph = std::fs::read(&written).unwrap();
            let holds = |op: &[u8]| graph.windows(op.len()).any(|w| w == op);
            (holds(b"Gelu"), holds(b"Erf"))
        };
        assert_eq!(ran("fused.onnx", None), (true, false));
        assert_eq!(
            ran("unfused.onnx", Some(FP16_GELU_UNFUSED)),
            (false, true),
            "{FP16_GELU_UNFUSED} turned nothing off"
        );
    }

    /// Opened as Subject is, by its id through [`open`], an fp16 Erf
    /// GELU gets the fusion turned off where the CPU has fp16 kernels,
    /// and answers. On ARM64 Linux and Windows it is the graph ONNX
    /// Runtime 1.28 should refuse otherwise; elsewhere the test says the
    /// CPU has them, to follow the id to the session, and the graph
    /// opens either way.
    #[test]
    fn an_fp16_erf_gelu_opens_on_the_cpu_as_subject() {
        if let Err(why) = init() {
            absent_in_test(why);
            return;
        }
        let scratch = greycard_core::testing::Scratch::new("gelu-as-subject");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/erf-gelu-fp16.onnx");
        let opened = |model: &str| {
            let remember = Remembered {
                store_root: scratch.path(),
                model,
                hash: "erf-gelu-fp16",
            };
            CPU_FP16_BY_TEST.set(true);
            let loaded = open(
                &path,
                GraphOptimizationLevel::Level3,
                &[Provider::Cpu],
                Some(remember),
                |_| Ok(()),
            );
            CPU_FP16_BY_TEST.set(false);
            (loaded, UNFUSED_LAST.take())
        };
        let (loaded, unfused) = opened(crate::registry::SUBJECT.id);
        assert_eq!(unfused, Some(FP16_GELU_UNFUSED), "the id was lost");
        let mut loaded = loaded.unwrap();
        let x = [-2.0f32, -1.0, 0.0, 1.0].map(half::f16::from_f32).to_vec();
        let x = ort::value::Tensor::from_array(([1usize, 4], x)).unwrap();
        let outputs = loaded.session.run(ort::inputs!["x" => x]).unwrap();
        let (_, y) = outputs["y"].try_extract_tensor::<half::f16>().unwrap();
        assert_eq!(y.len(), 4);
        // 2 * GELU of -1, 0, 1, and 2.
        for (y, expected) in y.iter().zip([-0.31731f32, 0.0, 1.68269, 3.90900]) {
            assert!((y.to_f32() - expected).abs() < 5e-3, "{y} for {expected}");
        }
        // Another model's session keeps the fusion.
        assert_eq!(opened(crate::registry::DEPTH.id).1, None);
    }

    /// A build with the table that fails on WebGPU, and the fallback
    /// after it, leave ONNX Runtime's WebGPU context whole: the session
    /// the fallback made runs, and a session made, run and dropped
    /// beside it does not take the context down under it. With one
    /// provider registration shared by both builds the fallback's
    /// session crashed the process on its first run. Where the
    /// `webgpu` feature is built and WebGPU opens the fixture at all.
    #[cfg(webgpu_ep)]
    #[test]
    fn a_fallback_on_webgpu_leaves_the_context_whole() {
        if let Err(why) = init() {
            absent_in_test(why);
            return;
        }
        // As every session on WebGPU is made, run, and dropped: another
        // test's in ONNX Runtime at once corrupts the heap.
        let _turn = gate::turn(Provider::WebGpu);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/external");
        let unoffered = fixtures.join("unoffered").join("add.onnx");
        let named = fixtures.join("named").join("add.onnx");
        let none = ExternalWeights::default();
        let Ok(mut first) = build_session(
            &named,
            None,
            GraphOptimizationLevel::Level1,
            Provider::WebGpu,
            &[],
            &none,
            None,
        ) else {
            eprintln!("skipped: WebGPU does not open the fixture here");
            return;
        };
        assert_eq!(add(&mut first), [11.0, 22.0, 33.0, 44.0]);
        // The table names a file the graph does not: refused, then
        // built again from the files.
        let mut fallback = build_session(
            &unoffered,
            None,
            GraphOptimizationLevel::Level1,
            Provider::WebGpu,
            &[],
            &table_of("other.onnx_data", &[0.0; 4]),
            None,
        )
        .unwrap();
        assert_eq!(add(&mut fallback), [11.0, 22.0, 33.0, 44.0]);
        drop(first);
        assert_eq!(add(&mut fallback), [11.0, 22.0, 33.0, 44.0]);
        let mut later = build_session(
            &named,
            None,
            GraphOptimizationLevel::Level1,
            Provider::WebGpu,
            &[],
            &none,
            None,
        )
        .unwrap();
        assert_eq!(add(&mut later), [11.0, 22.0, 33.0, 44.0]);
        drop(fallback);
        assert_eq!(add(&mut later), [11.0, 22.0, 33.0, 44.0]);
    }

    /// A model whose weights are in a file it names beside it builds
    /// from the table and answers right; one naming a file the table
    /// does not hold (`add.weights.bin`, with an unrelated
    /// `other.onnx_data` beside it, which is offered) fails with the
    /// table, as ONNX Runtime does not read a file it was not handed,
    /// and is built again from the files. Both add `[10, 20, 30, 40]`
    /// to their input. The fixtures are `tests/fixtures/external`, made
    /// with `onnx`'s `convert_model_to_external_data`. Through the CPU,
    /// which `try_open` keeps off the table, so that the table's path
    /// runs wherever the runtime can be had.
    #[test]
    fn a_table_builds_or_falls_back_to_the_files() {
        if let Err(why) = init() {
            absent_in_test(why);
            return;
        }
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/external");
        for case in ["named", "unoffered"] {
            let model = fixtures.join(case).join("add.onnx");
            let weights = ExternalWeights::beside(&model);
            assert!(!weights.files().is_empty(), "{case}: something to offer");
            let mut session = build_session(
                &model,
                None,
                GraphOptimizationLevel::Level1,
                Provider::Cpu,
                &[],
                &weights,
                None,
            )
            .unwrap_or_else(|e| panic!("{case}: {e}"));
            drop(weights);
            let x =
                ort::value::Tensor::from_array(([1usize, 4], vec![1.0f32, 2.0, 3.0, 4.0])).unwrap();
            let outputs = session.run(ort::inputs!["x" => x]).unwrap();
            let (_, y) = outputs["y"].try_extract_tensor::<f32>().unwrap();
            assert_eq!(y, &[11.0, 22.0, 33.0, 44.0], "{case}");
        }
        // `build_session` takes the table when it suits, not the files:
        // a table holding other weights than the file's gives their sum.
        let model = fixtures.join("named").join("add.onnx");
        let mut session = build_session(
            &model,
            None,
            GraphOptimizationLevel::Level1,
            Provider::Cpu,
            &[],
            &table_of("add.onnx_data", &[100.0, 200.0, 300.0, 400.0]),
            None,
        )
        .unwrap();
        assert_eq!(add(&mut session), [101.0, 202.0, 303.0, 404.0]);
        // And the fallback is what opened the second: with the table
        // alone, ONNX Runtime refuses it rather than read its file.
        let model = fixtures.join("unoffered").join("add.onnx");
        let refused = with_table(
            Session::builder().unwrap(),
            &[("other.onnx_data", &[0; 16])],
            &model,
        );
        let why = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            why.contains("not found from the table"),
            "a table without the graph's file was taken, or refused otherwise: {why}"
        );
    }

    /// A raced entry for `provider`, timed at `shape` in `run_us`.
    fn raced(
        provider: Provider,
        shape: &str,
        run_us: u64,
        outcome: record::Outcome,
    ) -> record::Entry {
        let mut e = record::test_entry(
            "greycard-denoise-best-v20",
            "file-hash",
            provider,
            &format!("{} adapter", provider.name()),
            "CoreML,WebGPU,CPU greycard 0.9.1",
            outcome,
        );
        e.race = Some(record::Race {
            shape: shape.to_string(),
            run_us,
        });
        e
    }

    fn settled(entries: &[record::Entry], shape: &str) -> Option<Provider> {
        settled_race(
            entries,
            "file-hash",
            &[Provider::CoreMl, Provider::WebGpu, Provider::Cpu],
            "CoreML,WebGPU,CPU greycard 0.9.1",
            shape,
            |p| Some(format!("{} adapter", p.name())),
        )
    }

    /// The faster side of a race on record wins the next load, Core ML
    /// on a tie, and only while both sides worked, were timed at this
    /// shape, and still apply.
    #[test]
    fn a_race_on_record_settles_the_next_load() {
        let at = "h=1024,w=1024";
        let worked = || record::Outcome::Worked;
        let core_ml_faster = [
            raced(Provider::CoreMl, at, 206_000, worked()),
            raced(Provider::WebGpu, at, 592_000, worked()),
        ];
        assert_eq!(settled(&core_ml_faster, at), Some(Provider::CoreMl));
        let webgpu_faster = [
            raced(Provider::CoreMl, at, 700_000, worked()),
            raced(Provider::WebGpu, at, 592_000, worked()),
        ];
        assert_eq!(settled(&webgpu_faster, at), Some(Provider::WebGpu));
        let tie = [
            raced(Provider::CoreMl, at, 592_000, worked()),
            raced(Provider::WebGpu, at, 592_000, worked()),
        ];
        assert_eq!(settled(&tie, at), Some(Provider::CoreMl));

        // Another tile, one side alone, an untimed side, a failure, or
        // a stale build: the race is run.
        assert_eq!(settled(&core_ml_faster, "h=608,w=608"), None);
        assert_eq!(settled(&core_ml_faster[..1], at), None);
        let mut untimed = core_ml_faster.clone();
        untimed[1].race = None;
        assert_eq!(settled(&untimed, at), None);
        let failed = [
            raced(Provider::CoreMl, at, 206_000, worked()),
            raced(
                Provider::WebGpu,
                at,
                592_000,
                record::Outcome::Failed {
                    reason: "lost".to_string(),
                },
            ),
        ];
        assert_eq!(settled(&failed, at), None);
        let mut stale = core_ml_faster.clone();
        stale[0].build = "CoreML,WebGPU,CPU greycard 0.9.0".to_string();
        assert_eq!(settled(&stale, at), None);
        // No race in the list: nothing to settle.
        assert_eq!(
            settled_race(
                &core_ml_faster,
                "file-hash",
                &[Provider::WebGpu, Provider::Cpu],
                "CoreML,WebGPU,CPU greycard 0.9.1",
                at,
                |p| Some(format!("{} adapter", p.name())),
            ),
            None
        );
    }

    /// WebGPU is opened unless the NPU is on record as the winner of
    /// their race at this shape, or WebGPU as failing the file; and the
    /// NPU could be opened in its place while the race is still to run
    /// and it has not failed the file.
    #[test]
    fn webgpu_is_opened_unless_the_npu_won_or_it_failed() {
        let at = "h=608,w=608";
        let worked = || record::Outcome::Worked;
        let on = |entries: &[record::Entry], providers: &[Provider]| {
            on_webgpu_by(
                entries,
                "file-hash",
                providers,
                "CoreML,WebGPU,CPU greycard 0.9.1",
                at,
                |p| Some(format!("{} adapter", p.name())),
            )
        };
        let npu = [Provider::Npu, Provider::WebGpu, Provider::Cpu];
        let without = [Provider::WebGpu, Provider::Cpu];
        let race = |npu_us, gpu| {
            [
                raced(Provider::Npu, at, npu_us, worked()),
                raced(Provider::WebGpu, at, 500_000, gpu),
            ]
        };
        let (spare, alone) = (
            OnWebGpu::Opened { spare: true },
            OnWebGpu::Opened { spare: false },
        );
        assert_eq!(on(&[], &npu), spare, "the race is still to run");
        assert_eq!(on(&race(200_000, worked()), &npu), OnWebGpu::Nothing);
        assert_eq!(on(&race(900_000, worked()), &npu), alone, "WebGPU won");
        assert_eq!(on(&race(200_000, worked()), &without), alone, "no NPU");
        let mut other = race(200_000, worked());
        other[0].race.as_mut().unwrap().shape = "h=704,w=704".into();
        assert_eq!(on(&other, &npu), spare, "timed at another shape");
        let lost = || record::Outcome::Failed {
            reason: "lost".into(),
        };
        assert_eq!(on(&race(900_000, lost()), &npu), OnWebGpu::Nothing);
        assert_eq!(on(&race(900_000, lost()), &without), OnWebGpu::Nothing);
        let mut npu_failed = race(200_000, worked());
        npu_failed[0].outcome = lost();
        assert_eq!(on(&npu_failed, &npu), alone, "the NPU failed the file");
    }

    /// What a load writes for its race: a timed run its own, an
    /// untimed success the one on record while it applies, a failure
    /// none.
    #[test]
    fn a_settled_load_keeps_its_race_and_a_failure_drops_it() {
        let at = "h=1024,w=1024";
        let build = "CoreML,WebGPU,CPU greycard 0.9.1";
        let adapter = "CoreML adapter";
        let on_record = raced(Provider::CoreMl, at, 206_000, record::Outcome::Worked);
        let timed = race_to_record(
            Some(Some((0.2155, 1.0))),
            Some(&on_record),
            adapter,
            build,
            at,
        );
        assert_eq!(
            timed,
            Some(record::Race {
                shape: at.to_string(),
                run_us: 215_500
            })
        );
        assert_eq!(
            race_to_record(Some(None), Some(&on_record), adapter, build, at),
            on_record.race
        );
        assert_eq!(race_to_record(Some(None), None, adapter, build, at), None);
        assert_eq!(
            race_to_record(Some(None), Some(&on_record), adapter, "another build", at),
            None
        );
        assert_eq!(
            race_to_record(Some(None), Some(&on_record), "another adapter", build, at),
            None
        );
        assert_eq!(
            race_to_record(None, Some(&on_record), adapter, build, at),
            None
        );
    }

    #[test]
    fn the_winner_goes_first_and_the_other_stays_behind_it() {
        let all = [Provider::CoreMl, Provider::WebGpu, Provider::Cpu];
        assert_eq!(winner_first(&all, Provider::CoreMl), all.to_vec());
        assert_eq!(
            winner_first(&all, Provider::WebGpu),
            vec![Provider::WebGpu, Provider::CoreMl, Provider::Cpu]
        );
        assert_eq!(racer(&all), Some((Provider::CoreMl, Provider::WebGpu)));
        assert_eq!(racer(&[Provider::CoreMl, Provider::Cpu]), None);
        assert_eq!(racer(&[Provider::WebGpu, Provider::Cpu]), None);
    }

    /// The NPU is raced as Core ML is: against the first provider after
    /// it that is not the CPU, the winner first at the next load.
    #[test]
    fn the_npu_is_timed_against_the_gpu_provider_after_it() {
        let all = [Provider::Npu, Provider::WebGpu, Provider::Cpu];
        assert!(races(Provider::Npu, &all[1..]));
        assert!(!races(Provider::Npu, &[Provider::Cpu]));
        assert!(!races(Provider::WebGpu, &all[2..]));
        assert_eq!(racer(&all), Some((Provider::Npu, Provider::WebGpu)));
        assert_eq!(racer(&[Provider::Npu, Provider::Cpu]), None);
        assert_eq!(winner_first(&all, Provider::Npu), all.to_vec());
        assert_eq!(
            winner_first(&all, Provider::WebGpu),
            vec![Provider::WebGpu, Provider::Npu, Provider::Cpu]
        );
        let cuda = [
            Provider::Npu,
            Provider::Cuda,
            Provider::WebGpu,
            Provider::Cpu,
        ];
        assert_eq!(racer(&cuda), Some((Provider::Npu, Provider::Cuda)));
        assert_eq!(
            winner_first(&cuda, Provider::Cuda),
            vec![
                Provider::Cuda,
                Provider::Npu,
                Provider::WebGpu,
                Provider::Cpu
            ]
        );
        // The NPU is never on offer of itself.
        assert!(!Provider::all().contains(&Provider::Npu));
    }

    /// A race weighed by work keeps the faster a unit of work, and the
    /// record keeps each side's time a unit: the NPU at a small tile
    /// against a GPU at a large one is not won by the smaller tile's
    /// shorter run alone.
    #[test]
    fn a_race_weighed_by_work_compares_the_time_a_unit() {
        let at = "h=352,w=352";
        let worked = || record::Outcome::Worked;
        // 0.20 s for a quarter of the work on the NPU, 0.60 s for all of
        // it on the GPU: 0.80 s a unit against 0.60.
        let entries = [
            raced(Provider::Npu, at, 800_000, worked()),
            raced(Provider::WebGpu, at, 600_000, worked()),
        ];
        let settled = |entries: &[record::Entry]| {
            settled_race(
                entries,
                "file-hash",
                &[Provider::Npu, Provider::WebGpu, Provider::Cpu],
                "CoreML,WebGPU,CPU greycard 0.9.1",
                at,
                |p| Some(format!("{} adapter", p.name())),
            )
        };
        assert_eq!(settled(&entries), Some(Provider::WebGpu));
        let entries = [
            raced(Provider::Npu, at, 500_000, worked()),
            raced(Provider::WebGpu, at, 600_000, worked()),
        ];
        assert_eq!(settled(&entries), Some(Provider::Npu));
        // What `open_raced` keeps of each side, and which it keeps.
        let race = race_to_record(Some(Some((0.2, 0.25))), None, "a", "b", at).expect("timed");
        assert_eq!(race.run_us, 800_000);
        let race = race_to_record(Some(Some((0.6, 1.0))), None, "a", "b", at).expect("timed");
        assert_eq!(race.run_us, 600_000);
        assert!(!quicker((0.2, 0.25), (0.6, 1.0)), "0.8 s a unit is not");
        assert!(quicker((0.1, 0.25), (0.6, 1.0)), "0.4 s a unit is");
        assert!(
            quicker((0.6, 1.0), (0.2, 0.25)),
            "0.6 s a unit is, against 0.8"
        );
        assert!(
            !quicker((0.15, 0.25), (0.6, 1.0)),
            "a tie stays with the first"
        );
        assert_eq!(timing(0.6, 1.0), "0.600s");
        assert_eq!(timing(0.2, 0.25), "0.200s (0.800s a unit)");
    }

    #[test]
    fn plan_trusts_a_matching_entry_and_ignores_a_mismatched_one() {
        let entries = vec![record::test_entry(
            "birefnet-lite-2024-fp16",
            "abc123",
            Provider::WebGpu,
            "Test GPU|Vulkan|1.2.3",
            "WebGPU,CPU greycard 0.1.0",
            record::Outcome::Failed {
                reason: "Split node".to_string(),
            },
        )];
        // The exact file, provider, adapter and build: trusted.
        assert_eq!(
            plan(
                &entries,
                "abc123",
                Provider::WebGpu,
                "Test GPU|Vulkan|1.2.3",
                "WebGPU,CPU greycard 0.1.0"
            ),
            Some(record::Outcome::Failed {
                reason: "Split node".to_string()
            })
        );
        // A different adapter, build, provider or file: not trusted,
        // tried fresh.
        assert_eq!(
            plan(
                &entries,
                "abc123",
                Provider::WebGpu,
                "Other GPU|Metal|9.9.9",
                "WebGPU,CPU greycard 0.1.0"
            ),
            None
        );
        assert_eq!(
            plan(
                &entries,
                "abc123",
                Provider::WebGpu,
                "Test GPU|Vulkan|1.2.3",
                "CUDA,WebGPU,CPU greycard 0.1.0"
            ),
            None
        );
        assert_eq!(
            plan(
                &entries,
                "abc123",
                Provider::Cpu,
                "Test GPU|Vulkan|1.2.3",
                "WebGPU,CPU greycard 0.1.0"
            ),
            None
        );
        assert_eq!(
            plan(
                &entries,
                "def456",
                Provider::WebGpu,
                "Test GPU|Vulkan|1.2.3",
                "WebGPU,CPU greycard 0.1.0"
            ),
            None
        );
    }

    /// A provider that worked is not read as one that failed:
    /// `remembered_failure` (and `subject::pick`, which decides off
    /// it) only ever wants to know about a failure, and a `Worked`
    /// entry for the exact file, provider, adapter and build must not
    /// be mistaken for one.
    #[test]
    fn plan_does_not_read_a_worked_entry_as_a_failure() {
        let entries = vec![record::test_entry(
            "birefnet-lite-2024-fp16",
            "abc123",
            Provider::WebGpu,
            "Test GPU|Vulkan|1.2.3",
            "WebGPU,CPU greycard 0.1.0",
            record::Outcome::Worked,
        )];
        assert_eq!(
            plan(
                &entries,
                "abc123",
                Provider::WebGpu,
                "Test GPU|Vulkan|1.2.3",
                "WebGPU,CPU greycard 0.1.0"
            ),
            Some(record::Outcome::Worked)
        );
    }

    /// Drives the same wiring `open` does — a fake store root's file,
    /// read, then handed to `plan` with an adapter identity given
    /// directly rather than asked of real hardware — to check that a
    /// remembered failure is what a launch would find and trust,
    /// without a model or a GPU. `open` itself is not called here:
    /// `Provider::adapter_identity` has no seam to hand it a fake
    /// answer without either adding a test-only override to the
    /// `Provider` enum's real, hardware-backed probes or threading an
    /// adapter override through `open`'s public signature, and either
    /// would contort an API only this one test needs; `plan` is
    /// exactly the decision `open` hands it, so this drives the same
    /// logic with the same data.
    #[test]
    fn a_remembered_failure_on_a_fake_store_root_is_found_and_trusted() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-runtime-plan-fake-store-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        record::write(
            &dir,
            &[record::test_entry(
                "birefnet-lite-2024-fp16",
                "abc123",
                Provider::WebGpu,
                "Test GPU|Vulkan|1.2.3",
                "WebGPU,CPU greycard 0.1.0",
                record::Outcome::Failed {
                    reason: "Split node".to_string(),
                },
            )],
        );
        let before = std::fs::read_to_string(record::path(&dir)).unwrap();

        let entries = record::read(&dir);
        let outcome = plan(
            &entries,
            "abc123",
            Provider::WebGpu,
            "Test GPU|Vulkan|1.2.3",
            "WebGPU,CPU greycard 0.1.0",
        );
        assert_eq!(
            outcome,
            Some(record::Outcome::Failed {
                reason: "Split node".to_string()
            })
        );

        // `open` would `continue` past this provider without ever
        // reaching a write; nothing here touched the file either.
        let after = std::fs::read_to_string(record::path(&dir)).unwrap();
        assert_eq!(before, after);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn without_a_place_to_remember_nothing_is_written() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-runtime-open-no-remember-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        let _ = open(
            Path::new("/nonexistent/model.onnx"),
            GraphOptimizationLevel::Level1,
            &[Provider::Cpu],
            Some(Remembered {
                store_root: &dir,
                model: "test-model",
                hash: "abc123",
            }),
            |_| Ok(()),
        );
        // CPU never has an adapter identity, so nothing is looked up
        // or written for it even with somewhere to write to.
        assert!(!record::path(&dir).exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A fake loader's loads, two of them overlapping: the listener
    /// hears the start once, at the first, and the end once, at the
    /// last; a load after that starts it again.
    #[test]
    fn the_listener_hears_the_first_start_and_the_last_end() {
        let loads: &'static Loads = Box::leak(Box::new(Loads::new()));
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        {
            let heard = heard.clone();
            loads.listen(std::sync::Arc::new(move |on| {
                heard.lock().unwrap().push(on)
            }));
        }
        let first = loads.begin();
        let second = std::thread::spawn(move || loads.begin()).join().unwrap();
        drop(first);
        assert_eq!(*heard.lock().unwrap(), [true]);
        std::thread::spawn(move || drop(second)).join().unwrap();
        assert_eq!(*heard.lock().unwrap(), [true, false]);
        drop(loads.begin());
        assert_eq!(*heard.lock().unwrap(), [true, false, true, false]);
    }

    /// An adapter's identity carries its driver, its version and its
    /// words: a driver update is another adapter to the records, which
    /// is how it clears a card's off-card entry.
    #[test]
    fn an_adapters_identity_carries_its_driver() {
        let id = |driver, info| adapter_identity_of("NVIDIA GeForce 830A", "Vulkan", driver, info);
        assert_eq!(
            id("NVIDIA", "582.66"),
            "NVIDIA GeForce 830A|Vulkan|NVIDIA 582.66"
        );
        assert_ne!(id("NVIDIA", "582.66"), id("NVIDIA", "591.44"));
        assert_ne!(id("NVIDIA", "582.66"), id("nouveau", "582.66"));
    }

    /// The card's own memory is its largest device-local heap: NVIDIA's
    /// BAR window beside a 2 GB card's VRAM is not added to it, nor a
    /// resizable BAR's view of the whole card; a host heap never counts.
    #[test]
    fn the_cards_memory_is_its_largest_device_local_heap() {
        const MIB: u64 = 1 << 20;
        // A 2 GB NVIDIA card on Vulkan: VRAM, the host's, the BAR.
        let nvidia = [(2048 * MIB, true), (16384 * MIB, false), (224 * MIB, true)];
        assert_eq!(card_heap(&nvidia), Some(0));
        // What the card is said to have: 2 GiB, not the 2.2 the sum read.
        assert_eq!(vulkan_card_bytes(&nvidia), 2048 * MIB);
        assert_eq!(
            vulkan_card_memory(&nvidia),
            Some((2048 * MIB, "Vulkan's largest device-local heap"))
        );
        assert_eq!(vulkan_card_memory(&[(16384 * MIB, false)]), None);
        // Resizable BAR: two device-local heaps of the card's size.
        let rebar = [(8192 * MIB, true), (32768 * MIB, false), (8192 * MIB, true)];
        assert_eq!(vulkan_card_bytes(&rebar), 8192 * MIB);
        assert_eq!(vulkan_card_bytes(&[(16384 * MIB, false)]), 0);
        assert_eq!(card_heap(&[]), None);
    }
}
