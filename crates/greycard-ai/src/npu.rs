//! The NPU: Intel's, run through OpenVINO's execution provider for ONNX
//! Runtime, which Intel publishes as a plugin ONNX Runtime registers
//! (the notes' NPU section).
//!
//! Where this machine has an Intel NPU ([`found`]) and the plugin is in
//! the model store ([`offered`]), the learned denoiser is offered the
//! NPU before the GPU, and [`crate::runtime::open`] times the two on a
//! tile and keeps the faster, as it times Core ML against the GPU on a
//! Mac; the race is remembered, so a later load opens the winner alone.
//! There is nothing to turn on but its download; [`OFF_VAR`] keeps the
//! NPU off. The plugin is offered only on a machine with an NPU
//! ([`wanted`]), so no other download grows, and never fetched unasked:
//! it is a new publisher's, under its own license, which is shown
//! before it comes. The editor offers it after a develop the denoiser
//! answered, **Download all** takes it, and so does `greycard models
//! --fetch all`; until it is here the denoiser runs where it ran
//! before.
//!
//! The denoiser alone: the NPU compiles a graph for shapes fixed at the
//! load, as Core ML does, and computes at fp16 whatever the file, so its
//! answers pass the checks the fp16 file's do. The other models' shapes
//! are free (the remove's size, SAM's prompts), or they have not been
//! tried on it.
//!
//! The plugin is registered with ONNX Runtime once a process, by the
//! first load it is offered to ([`register`], from
//! `Denoiser::from_store`), from the store that load reads, and stays
//! registered. ONNX Runtime then puts a session handed no provider of
//! its own on the NPU, so a session on the CPU asks for the CPU by name
//! (`runtime::build_session`). A process that exits with the plugin
//! registered aborts as it ends, after its files are written; the
//! editor and the command line never exit that way once ONNX Runtime is
//! loaded ([`crate::runtime::end`]). A test lets it go first
//! ([`unregister`]).
//!
//! On Windows on x86-64 only for now: Intel's Linux wheel needs the
//! NPU's user-space driver beside it, and has not been tried.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use ort::session::builder::SessionBuilder;

use crate::registry::Runtime;
use crate::runtime::Provider;
use crate::store::Store;

/// The provider's name: the plugin registers its devices under it.
pub(crate) const EP: &str = "OpenVINOExecutionProvider";

/// The variable that keeps the NPU off when set to anything but `0` or
/// empty: Intel's provider is neither fetched nor offered, and the
/// denoiser runs where it ran before.
pub const OFF_VAR: &str = "GREYCARD_NPU_OFF";

/// An Intel NPU, as its driver names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Npu {
    /// "Intel(R) NPU" on the Core Ultra it was tried on.
    pub name: String,
    /// Its driver's version.
    pub driver: String,
}

/// This machine's Intel NPU, its driver running: asked of the system
/// the first time, without loading anything of ONNX Runtime's.
pub fn found() -> Option<&'static Npu> {
    static FOUND: OnceLock<Option<Npu>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let npu = look();
            match &npu {
                Some(n) => log::info!("an Intel NPU: {} (driver {})", n.name, n.driver),
                None => log::debug!("no Intel NPU here"),
            }
            npu
        })
        .as_ref()
}

/// Whether [`OFF_VAR`] keeps the NPU off this run.
pub fn off() -> bool {
    crate::runtime::switched_on(std::env::var_os(OFF_VAR).as_deref())
}

/// Whether the NPU can be offered at all this run, the store and the
/// models' providers aside: an Intel NPU is here ([`found`]),
/// [`OFF_VAR`] does not keep it off, Intel's provider did not refuse to
/// register ([`register`]), and the NPU has not failed a tile
/// ([`let_go`]).
pub fn usable() -> bool {
    found().is_some()
        && !off()
        && !LET_GO.load(Ordering::Relaxed)
        && !matches!(
            *REGISTERED.lock().unwrap_or_else(|e| e.into_inner()),
            Some(Err(_))
        )
}

/// Intel's provider, where this machine wants it and `store` lacks it:
/// what is offered for download. `None` with no Intel NPU, with
/// [`OFF_VAR`] set, where no plugin is published for this platform, or
/// with the plugin in the store whole. Whether the denoiser would be
/// offered the NPU is asked apart (`denoise::npu_on_offer`).
pub fn wanted(store: &Store) -> Option<&'static Runtime> {
    let plugin = crate::registry::openvino_npu()?;
    (found().is_some() && !off() && offered(store).is_none()).then_some(plugin)
}

/// What [`offered`] found in a store, by the store's root: the plugin's
/// library, or nothing where it is not there whole. Looked at once a
/// store, the library's hash being checked; [`look_again`] forgets it.
static IN_STORE: Mutex<Option<(PathBuf, Option<PathBuf>)>> = Mutex::new(None);

/// The plugin's library, where the NPU is offered: an Intel NPU is here
/// ([`found`]), [`OFF_VAR`] does not keep it off, and `store` holds
/// Intel's provider whole ([`Store::have_runtime_whole`]).
pub fn offered(store: &Store) -> Option<PathBuf> {
    let plugin = crate::registry::openvino_npu()?;
    if off() || found().is_none() {
        return None;
    }
    let mut held = IN_STORE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((root, library)) = held.as_ref()
        && root == store.root()
    {
        return library.clone();
    }
    let library = store
        .have_runtime_whole(plugin)
        .then(|| store.runtime_library(plugin));
    *held = Some((store.root().to_path_buf(), library.clone()));
    library
}

/// Look in the store again at the next [`offered`]: a fetch has brought
/// the plugin.
pub fn look_again() {
    *IN_STORE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// `given` with the NPU first, where it is `offered` and `given` runs
/// the models off the CPU: the providers the denoiser is loaded on.
/// Unchanged where the models are kept on the CPU
/// ([`crate::runtime::MODELS_CPU`]) or the CPU-only runtime is the one
/// loaded, `given` being the CPU alone then.
pub(crate) fn first(given: &[Provider], offered: bool) -> Vec<Provider> {
    if offered && !given.contains(&Provider::Npu) && given.iter().any(|&p| p != Provider::Cpu) {
        std::iter::once(Provider::Npu)
            .chain(given.iter().copied())
            .collect()
    } else {
        given.to_vec()
    }
}

/// `given` without the NPU.
pub(crate) fn without(given: &[Provider]) -> Vec<Provider> {
    given
        .iter()
        .copied()
        .filter(|&p| p != Provider::Npu)
        .collect()
}

/// The plugin's registration, made once a process: its handle, kept so
/// a test can let it go, or why it could not be made, kept so it is not
/// tried again at every load.
static REGISTERED: Mutex<Option<Result<ort::ep::ExecutionProviderLibrary, String>>> =
    Mutex::new(None);

/// Set once the NPU has failed a tile this run: no later load is offered
/// it ([`usable`]). Not remembered past the run, as a provider that
/// fails a load is: a tile can fail for a passing cause (the NPU waking,
/// its driver restarting), and the record would keep the NPU off until a
/// new driver, plugin or build.
static LET_GO: AtomicBool = AtomicBool::new(false);

/// Intel's provider registered with ONNX Runtime's environment from the
/// plugin at `library`, once a process: a later call, whatever library
/// it names, answers as the first did, and a failure is not tried again
/// (the NPU is then not offered, [`usable`]). A process that has
/// registered it ends through [`crate::runtime::end`], or lets it go
/// first ([`unregister`]).
pub fn register(library: &Path) -> Result<(), String> {
    // ONNX Runtime loaded first, as a session's build loads it: the
    // environment the plugin joins is its.
    crate::runtime::init().map_err(|why| why.to_string())?;
    let mut held = REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(made) = held.as_ref() {
        return made.as_ref().map(|_| ()).map_err(Clone::clone);
    }
    let started = std::time::Instant::now();
    let made = ort::environment::Environment::current()
        .and_then(|env| env.register_ep_library(EP, library))
        .map_err(|e| e.to_string());
    match &made {
        Ok(_) => log::info!(
            "{EP} registered from {} in {:.0} ms",
            library.display(),
            started.elapsed().as_secs_f64() * 1000.0
        ),
        Err(why) => log::warn!("{EP} would not register from {}: {why}", library.display()),
    }
    let answer = made.as_ref().map(|_| ()).map_err(Clone::clone);
    *held = Some(made);
    answer
}

/// Let the plugin go, every session on the NPU dropped first: for a
/// test, whose process ends by its own exit, where a plugin left
/// registered aborts it. The next load offered the NPU registers it
/// again.
#[doc(hidden)]
pub fn unregister() {
    let made = REGISTERED.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(Ok(library)) = made
        && let Err(e) = library.unregister()
    {
        log::warn!("{EP} would not unregister: {e}");
    }
}

/// The NPU failed a tile: no later load this run is offered it
/// ([`usable`]).
pub(crate) fn let_go() {
    if !LET_GO.swap(true, Ordering::Relaxed) {
        log::warn!("the NPU failed a tile; no denoiser is loaded on it again this run");
    }
}

/// `builder` with OpenVINO's provider on the NPU, the plugin registered
/// before ([`register`]). The provider takes what of the graph it can,
/// the CPU the rest.
pub(crate) fn on_npu(builder: SessionBuilder) -> ort::Result<SessionBuilder> {
    let registered = matches!(
        *REGISTERED.lock().unwrap_or_else(|e| e.into_inner()),
        Some(Ok(_))
    );
    if !registered {
        return Err(ort::Error::new(
            "Intel's OpenVINO provider is not registered",
        ));
    }
    let env = ort::environment::Environment::current()?;
    let npus: Vec<_> = env
        .devices()
        .filter(|d| {
            d.ep().is_ok_and(|name| name == EP)
                && d.hardware_device().ty() == ort::memory::DeviceType::NPU
        })
        .collect();
    if npus.is_empty() {
        return Err(ort::Error::new("OpenVINO's provider finds no NPU"));
    }
    Ok(builder.with_devices(npus, None)?)
}

/// The NPU as the provider record names it: its name and driver, and
/// the plugin's id, so a new driver or plugin is tried and timed afresh.
pub(crate) fn identity() -> Option<String> {
    let npu = found()?;
    let plugin = crate::registry::openvino_npu()?;
    Some(format!("{} driver {} {}", npu.name, npu.driver, plugin.id))
}

/// Whether a device instance id is an Intel PCI device's.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn intel(id: &str) -> bool {
    id.to_ascii_uppercase().starts_with("PCI\\VEN_8086&")
}

/// The device setup class Windows files an NPU under, "Neural
/// processors" (`GUID_DEVCLASS_COMPUTEACCELERATOR`).
#[cfg(all(windows, target_arch = "x86_64"))]
const COMPUTE_ACCELERATOR: &str = "{f01a9d53-3ff6-48d2-9f97-c8a7004be10c}";

/// The first Intel device of the NPU's class whose driver is running,
/// asked of the configuration manager.
#[cfg(all(windows, target_arch = "x86_64"))]
fn look() -> Option<Npu> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_GETIDLIST_FILTER_CLASS, CM_GETIDLIST_FILTER_PRESENT, CM_Get_DevNode_Status,
        CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_LOCATE_DEVNODE_NORMAL,
        CM_Locate_DevNodeW, CR_SUCCESS, DN_STARTED,
    };
    use windows_sys::Win32::Devices::Properties::{
        DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_DriverVersion, DEVPKEY_Device_FriendlyName,
    };
    let class: Vec<u16> = COMPUTE_ACCELERATOR.encode_utf16().chain([0]).collect();
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut len = 0u32;
    // SAFETY: `class` is a NUL-ended UTF-16 string that outlives the
    // call, and `len` a place for its answer.
    if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, class.as_ptr(), flags) } != CR_SUCCESS
        || len == 0
    {
        return None;
    }
    let mut list = vec![0u16; len as usize];
    // SAFETY: `list` holds the `len` UTF-16 units the call above asked
    // for; what is written is NUL-ended ids, the last one empty.
    if unsafe { CM_Get_Device_ID_ListW(class.as_ptr(), list.as_mut_ptr(), len, flags) }
        != CR_SUCCESS
    {
        return None;
    }
    list.split(|&c| c == 0)
        .filter(|id| !id.is_empty())
        .find_map(|id| {
            let text = String::from_utf16_lossy(id);
            if !intel(&text) {
                return None;
            }
            let id: Vec<u16> = id.iter().copied().chain([0]).collect();
            let mut node = 0u32;
            // SAFETY: `id` is NUL-ended and outlives the call.
            if unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) }
                != CR_SUCCESS
            {
                return None;
            }
            let (mut status, mut problem) = (0u32, 0u32);
            // SAFETY: both are places for the answer, about the node
            // just located.
            let asked = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) };
            if asked != CR_SUCCESS || status & DN_STARTED == 0 {
                log::info!("{text}: an Intel NPU whose driver is not running (problem {problem})");
                return None;
            }
            let name = property(node, &DEVPKEY_Device_FriendlyName)
                .or_else(|| property(node, &DEVPKEY_Device_DeviceDesc))
                .unwrap_or_else(|| "Intel NPU".to_string());
            let driver = property(node, &DEVPKEY_Device_DriverVersion).unwrap_or_default();
            Some(Npu { name, driver })
        })
}

/// A string property of the device at `node`, if it has one.
#[cfg(all(windows, target_arch = "x86_64"))]
fn property(
    node: u32,
    key: &windows_sys::Win32::Devices::Properties::DEVPROPKEY,
) -> Option<String> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CR_SUCCESS,
    };
    use windows_sys::Win32::Devices::Properties::DEVPROP_TYPE_STRING;
    let (mut ty, mut size) = (0u32, 0u32);
    // SAFETY: with no buffer the call only says, in `size`, the bytes
    // the property takes.
    unsafe { CM_Get_DevNode_PropertyW(node, key, &mut ty, std::ptr::null_mut(), &mut size, 0) };
    if size == 0 {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    // SAFETY: `bytes` holds the `size` bytes asked for.
    let asked =
        unsafe { CM_Get_DevNode_PropertyW(node, key, &mut ty, bytes.as_mut_ptr(), &mut size, 0) };
    if asked != CR_SUCCESS || ty != DEVPROP_TYPE_STRING {
        return None;
    }
    let wide: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .collect();
    let text = String::from_utf16_lossy(&wide);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Nowhere else is Intel's provider published.
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn look() -> Option<Npu> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_npu_goes_first_only_where_offered_and_the_models_leave_the_cpu() {
        let gpu = [Provider::WebGpu, Provider::Cpu];
        let with = [Provider::Npu, Provider::WebGpu, Provider::Cpu];
        assert_eq!(first(&gpu, true), with);
        assert_eq!(first(&gpu, false), gpu);
        assert_eq!(first(&with, true), with, "not twice");
        assert_eq!(first(&[Provider::Cpu], true), [Provider::Cpu]);
        assert_eq!(first(&[], true), []);
        assert_eq!(without(&with), gpu);
        assert_eq!(without(&gpu), gpu);
    }

    #[test]
    fn only_an_intel_pci_device_is_taken_for_the_npu() {
        assert!(intel(
            r"PCI\VEN_8086&DEV_B03E&SUBSYS_19391025&REV_04\3&11583659&0&58"
        ));
        assert!(intel(r"pci\ven_8086&dev_7d1d&subsys_00000000"));
        assert!(!intel(r"PCI\VEN_1022&DEV_1502&SUBSYS_00000000"));
        assert!(!intel(r"ACPI\INTC1085\0"));
        assert!(!intel(""));
    }

    /// An empty store offers nothing, and wants the plugin exactly where
    /// there is an Intel NPU and a plugin for this platform; neither is
    /// asked of a store again until told to look again.
    #[test]
    fn an_empty_store_wants_the_plugin_only_where_there_is_an_npu() {
        let root = greycard_core::testing::Scratch::new("npu-store");
        let store = Store::at(root.path());
        assert_eq!(offered(&store), None);
        let here = found().is_some() && crate::registry::openvino_npu().is_some() && !off();
        assert_eq!(wanted(&store).is_some(), here);
        look_again();
        assert_eq!(offered(&store), None);
    }

    /// Asserts only where an Intel NPU is found; elsewhere, CI among
    /// them, there is none to name.
    #[test]
    fn an_npu_found_is_named() {
        if let Some(npu) = found() {
            assert!(!npu.name.is_empty());
            assert!(identity().is_none_or(|id| id.contains(&npu.name)));
        }
    }
}
