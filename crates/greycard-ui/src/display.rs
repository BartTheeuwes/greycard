//! The monitors the system's color manager knows, and their profiles:
//! colord's on Linux, ColorSync's on macOS, Windows' own on Windows.
//! The display table itself, from the output's profile to the
//! monitor's, is the viewport's.

use anyhow::Result;
use slint::winit_030::winit::monitor::MonitorHandle;

pub use greycard_viewport::display::{
    LUT_SIZE, Lut3d, MonitorProfile, Proof, ProofIntent, ProofProfile,
};

/// Where "System" takes the profile from, for the panel's note.
pub const SYSTEM_SOURCE: &str = if cfg!(target_os = "macos") {
    "ColorSync"
} else if cfg!(target_os = "windows") {
    "Windows"
} else {
    "colord"
};

/// A monitor the system's color manager knows, with its current
/// profile.
#[derive(Debug, Clone)]
pub struct Monitor {
    pub model: String,
    /// The name the window's own monitor goes by here
    /// ([`monitor_id`]): the GDI device on Windows, the display id on
    /// macOS, the output's XRandR name on Linux. `None` when the color
    /// manager does not give it.
    pub id: Option<String>,
    /// Only colord, ColorSync, and Windows say which display is the
    /// primary one, and only their own sort reads this; the field
    /// stays either way so the type is one type.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
        allow(dead_code)
    )]
    pub primary: bool,
    pub profile: Option<std::path::PathBuf>,
}

/// The displays the system's color manager knows, primary first,
/// each with the path of its current profile if it has one: colord's
/// on Linux, ColorSync's on macOS, Windows' on Windows.
#[cfg(target_os = "linux")]
pub fn system_monitors() -> Result<Vec<Monitor>> {
    colord_monitors()
}

#[cfg(target_os = "macos")]
pub fn system_monitors() -> Result<Vec<Monitor>> {
    Ok(monitors_from(
        colorsync::displays(),
        profile_cache().as_deref(),
    ))
}

#[cfg(target_os = "windows")]
pub fn system_monitors() -> Result<Vec<Monitor>> {
    Ok(monitors_from_windows(
        wcs::displays(),
        wcs::color_directory().as_deref(),
    ))
}

/// No color manager we read: no monitor, and the output falls back to
/// sRGB.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn system_monitors() -> Result<Vec<Monitor>> {
    Ok(Vec::new())
}

/// The window's monitor `handle` as [`Monitor::id`] names it.
#[cfg(target_os = "macos")]
pub fn monitor_id(handle: &MonitorHandle) -> Option<String> {
    use slint::winit_030::winit::platform::macos::MonitorHandleExtMacOS;
    Some(handle.native_id().to_string())
}

/// The window's monitor `handle` as [`Monitor::id`] names it: winit's
/// name for it is the GDI device on Windows and the output's on X11
/// and Wayland.
#[cfg(not(target_os = "macos"))]
pub fn monitor_id(handle: &MonitorHandle) -> Option<String> {
    handle.name()
}

/// The monitor whose profile "System" uses. With one `pinned` by
/// model, that one, else (unplugged, or without a profile) the first
/// with a profile. Following the window, the monitor it is on, with or
/// without a profile, since another's would be wrong there; the first
/// with a profile until the window's is known.
pub fn shown_monitor<'a>(
    monitors: &'a [Monitor],
    pinned: Option<&str>,
    window: &str,
) -> Option<&'a Monitor> {
    let named = match pinned {
        Some(model) => monitors
            .iter()
            .find(|m| m.model == model && m.profile.is_some()),
        None => monitors.iter().find(|m| m.id.as_deref() == Some(window)),
    };
    named.or_else(|| monitors.iter().find(|m| m.profile.is_some()))
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn sort_primary_first(monitors: &mut [Monitor]) {
    monitors.sort_by_key(|m| !m.primary);
}

/// One active display as Windows reports it: its GDI number
/// (`\\.\DISPLAY<n>`), the EDID name, whether it is the primary,
/// whether Windows is managing its color itself (Advanced Color: HDR,
/// or Auto Color Management in SDR), and the two ways of asking for
/// its default profile, each asked only if the one before had none.
#[cfg(any(target_os = "windows", test))]
struct WinDisplay<D, I> {
    number: u32,
    name: Option<String>,
    primary: bool,
    advanced_color: bool,
    /// `ColorProfileGetDisplayDefault`: a file name in the color
    /// directory, or nothing.
    default_profile: D,
    /// `GetICMProfileW` on the display's device context: a full path,
    /// or nothing.
    icm_profile: I,
}

/// Where a Windows display's profile came from, for the log.
#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WinSource {
    DisplayDefault,
    Icm,
    /// Advanced Color without a display default: Windows composes in
    /// a wide space and converts our sRGB to the panel itself, so a
    /// profile applied here would be applied twice.
    AdvancedColor,
    NoProfile,
}

/// The profile a Windows display shows through: the display default,
/// else (outside Advanced Color) the device context's, a bare file
/// name taken as one in `color_dir`. Under Advanced Color the display
/// default answers only when the app is set to "Use legacy display
/// ICC color management", and then Windows takes our output as
/// already in the display's space, so that profile is the one to use;
/// otherwise Windows converts from sRGB itself and no profile is
/// right. Each query runs only when it is needed, and an empty answer
/// is no answer.
#[cfg(any(target_os = "windows", test))]
fn windows_profile(
    advanced_color: bool,
    default_profile: impl FnOnce() -> Option<Vec<u16>>,
    icm_profile: impl FnOnce() -> Option<Vec<u16>>,
    color_dir: Option<&[u16]>,
) -> (Option<Vec<u16>>, WinSource) {
    let found = |name: Option<Vec<u16>>| {
        name.filter(|n| !n.is_empty())
            .and_then(|n| in_color_dir(&n, color_dir))
    };
    if let Some(path) = found(default_profile()) {
        return (Some(path), WinSource::DisplayDefault);
    }
    if advanced_color {
        return (None, WinSource::AdvancedColor);
    }
    if let Some(path) = found(icm_profile()) {
        return (Some(path), WinSource::Icm);
    }
    (None, WinSource::NoProfile)
}

/// `name` as a path: as it is when it has a folder or a drive in it,
/// else joined onto the color directory; nothing for a bare name
/// without one.
#[cfg(any(target_os = "windows", test))]
fn in_color_dir(name: &[u16], color_dir: Option<&[u16]>) -> Option<Vec<u16>> {
    let separator = |c: u16| c == u16::from(b'\\') || c == u16::from(b'/');
    if name.iter().any(|&c| separator(c) || c == u16::from(b':')) {
        return Some(name.to_vec());
    }
    let dir = color_dir.filter(|d| !d.is_empty())?;
    let mut path = dir.to_vec();
    if !path.last().is_some_and(|&c| separator(c)) {
        path.push(u16::from(b'\\'));
    }
    path.extend_from_slice(name);
    Some(path)
}

/// The number in a GDI device name, `\\.\DISPLAY12` → 12.
#[cfg(any(target_os = "windows", test))]
fn display_number(device: &[u16]) -> Option<u32> {
    let digits = device
        .iter()
        .rev()
        .take_while(|&&c| (u16::from(b'0')..=u16::from(b'9')).contains(&c))
        .count();
    String::from_utf16(&device[device.len() - digits..])
        .ok()?
        .parse()
        .ok()
}

/// A path from Windows' UTF-16, kept exactly as Windows has it.
#[cfg(any(target_os = "windows", test))]
fn wide_path(wide: &[u16]) -> std::path::PathBuf {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(wide).into()
    }
    #[cfg(not(target_os = "windows"))]
    {
        String::from_utf16_lossy(wide).into()
    }
}

/// The displays as monitors, primary first and the rest in Windows'
/// order. A display without an EDID name is "Display <n>"; two with
/// the same name are told apart by their number, so the remembered
/// choice names one of them.
#[cfg(any(target_os = "windows", test))]
fn monitors_from_windows<D, I>(
    mut displays: Vec<WinDisplay<D, I>>,
    color_dir: Option<&[u16]>,
) -> Vec<Monitor>
where
    D: FnOnce() -> Option<Vec<u16>>,
    I: FnOnce() -> Option<Vec<u16>>,
{
    displays.sort_by_key(|d| d.number);
    let names: Vec<Option<String>> = displays
        .iter()
        .map(|d| d.name.clone().filter(|n| !n.trim().is_empty()))
        .collect();
    let mut monitors: Vec<(Monitor, WinSource)> = displays
        .into_iter()
        .zip(&names)
        .map(|(d, name)| {
            let model = match name {
                Some(n) if names.iter().flatten().filter(|m| *m == n).count() > 1 => {
                    format!("{n} (Display {})", d.number)
                }
                Some(n) => n.clone(),
                None => format!("Display {}", d.number),
            };
            let (profile, source) = windows_profile(
                d.advanced_color,
                d.default_profile,
                d.icm_profile,
                color_dir,
            );
            let monitor = Monitor {
                model,
                id: Some(format!(r"\\.\DISPLAY{}", d.number)),
                primary: d.primary,
                profile: profile.as_deref().map(wide_path),
            };
            (monitor, source)
        })
        .collect();
    monitors.sort_by_key(|(m, _)| !m.primary);
    for (m, source) in &monitors {
        let primary = if m.primary { " (primary)" } else { "" };
        let what = match (&m.profile, source) {
            (Some(p), WinSource::DisplayDefault) => format!("{} (display default)", p.display()),
            (Some(p), _) => format!("{} (device context)", p.display()),
            (None, WinSource::AdvancedColor) => "no profile: Advanced Color is on and the app \
                                                 not set to legacy ICC color management, \
                                                 so Windows converts from sRGB itself"
                .into(),
            (None, _) => "no profile".into(),
        };
        tracing::info!("Windows: {}{primary}: {what}", m.model);
    }
    monitors.into_iter().map(|(m, _)| m).collect()
}

/// The active displays from Windows: GDI's list for the primary,
/// the display configuration for each one's adapter, EDID name, and
/// Advanced Color, and mscms for its profile.
#[cfg(target_os = "windows")]
mod wcs {
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE,
        DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
        QueryDisplayConfig,
    };
    use windows_sys::Win32::Foundation::{BOOL, FARPROC, HMODULE};
    use windows_sys::Win32::Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID, LocalFree,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        CreateDCW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_PRIMARY_DEVICE,
        DISPLAY_DEVICEW, DeleteDC, EnumDisplayDevicesW,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::UI::ColorSystem::{
        COLORPROFILESUBTYPE, COLORPROFILETYPE, CPST_STANDARD_DISPLAY_COLOR_MODE, CPT_ICC,
        GetICMProfileW, WCS_PROFILE_MANAGEMENT_SCOPE,
    };
    use windows_sys::core::PCWSTR;
    use windows_sys::core::{HRESULT, PWSTR};

    use super::WinDisplay;

    type Query = Box<dyn FnOnce() -> Option<Vec<u16>>>;

    /// Advanced Color's bits in `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`:
    /// `advancedColorEnabled` (HDR on) and `wideColorEnforced` (Auto
    /// Color Management on an SDR display).
    const ADVANCED_COLOR_ENABLED: u32 = 1 << 1;
    const WIDE_COLOR_ENFORCED: u32 = 1 << 2;

    pub(super) fn displays() -> Vec<WinDisplay<Query, Query>> {
        let paths = active_paths();
        let api = DisplayApi::load();
        gdi_displays()
            .into_iter()
            .enumerate()
            .map(|(i, (device, primary))| {
                let path = paths
                    .iter()
                    .find(|p| p.device == device)
                    .map(|p| (p.adapter, p.source, p.name.clone(), p.advanced_color));
                let number = super::display_number(&device).unwrap_or(i as u32 + 1);
                let (name, advanced_color) = path
                    .as_ref()
                    .map_or((None, false), |(_, _, n, a)| (n.clone(), *a));
                let default_profile: Query = match (path, api) {
                    (Some((adapter, source, ..)), Some(api)) => {
                        Box::new(move || api.default_profile(adapter, source))
                    }
                    _ => Box::new(|| None),
                };
                let icm: Query = Box::new(move || icm_profile(&device));
                WinDisplay {
                    number,
                    name,
                    primary,
                    advanced_color,
                    default_profile,
                    icm_profile: icm,
                }
            })
            .collect()
    }

    /// mscms.dll, loaded from System32 once for the run; nothing of it
    /// is imported at link time, so a function Windows drops from it
    /// is a missing answer, never a program that will not load.
    fn mscms() -> Option<HMODULE> {
        static MODULE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let module = *MODULE.get_or_init(|| {
            let dll: Vec<u16> = "mscms.dll\0".encode_utf16().collect();
            // SAFETY: a nul-terminated name, loaded from System32 only;
            // the module is never freed.
            let module =
                unsafe { LoadLibraryExW(dll.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
            if module.is_null() {
                tracing::warn!("Windows: mscms.dll not loaded");
            }
            module as usize
        });
        (module != 0).then_some(module as HMODULE)
    }

    /// `name`'s address in mscms.dll, if Windows has it.
    fn mscms_proc(name: &std::ffi::CStr) -> FARPROC {
        // SAFETY: a live module and a nul-terminated name.
        mscms().and_then(|m| unsafe { GetProcAddress(m, name.as_ptr().cast()) })
    }

    type GetColorDirectory = unsafe extern "system" fn(PCWSTR, PWSTR, *mut u32) -> BOOL;

    /// The system's color directory, where a profile's bare file name
    /// lives: mscms' `GetColorDirectoryW`, which Microsoft says may go,
    /// else the System32 folder's `spool\drivers\color`, where it has
    /// always been.
    pub(super) fn color_directory() -> Option<Vec<u16>> {
        // SAFETY: the pointer is cast to the signature windows-sys 0.59
        // declares for GetColorDirectoryW.
        let call = mscms_proc(c"GetColorDirectoryW").map(|f| unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetColorDirectory>(f)
        });
        let dir = call
            .and_then(|call| {
                grown(|buf, size| {
                    // SAFETY: `buf` holds at least `*size` UTF-16
                    // units, so at least `*size` bytes whichever unit
                    // the size is read in; a null machine name is the
                    // local one.
                    unsafe { call(null(), buf, size) != 0 }
                })
            })
            .or_else(|| {
                let mut system = grown(|buf, size| {
                    // SAFETY: `buf` holds `*size` UTF-16 units. The call
                    // returns the length without the nul when it fits,
                    // else the size it needs with it.
                    let n = unsafe { GetSystemDirectoryW(buf, *size) };
                    if n == 0 || n >= *size {
                        *size = n;
                        return false;
                    }
                    true
                })?;
                system.extend(r"\spool\drivers\color".encode_utf16());
                Some(system)
            });
        if dir.is_none() {
            tracing::warn!("Windows: no color directory; a profile's bare name is not read");
        }
        dir
    }

    /// The attached GDI displays, each with whether it is the primary.
    fn gdi_displays() -> Vec<(Vec<u16>, bool)> {
        let mut out = Vec::new();
        for i in 0.. {
            // SAFETY: a zeroed DISPLAY_DEVICEW is valid plain data; `cb`
            // is set to its size as the call asks, and a null device
            // asks for the adapters.
            let mut dd: DISPLAY_DEVICEW = unsafe { zeroed() };
            dd.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if unsafe { EnumDisplayDevicesW(null(), i, &mut dd, 0) } == 0 {
                break;
            }
            if dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0 {
                out.push((
                    until_nul(&dd.DeviceName),
                    dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0,
                ));
            }
        }
        out
    }

    /// One active path of the display configuration.
    struct Path {
        device: Vec<u16>,
        adapter: LUID,
        source: u32,
        name: Option<String>,
        advanced_color: bool,
    }

    /// The active paths, each with its GDI device name; none when the
    /// configuration cannot be read, and then every display is asked
    /// through its device context alone.
    fn active_paths() -> Vec<Path> {
        for _ in 0..3 {
            let (mut n_paths, mut n_modes) = (0u32, 0u32);
            // SAFETY: two valid counts to write.
            let err = unsafe {
                GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n_paths, &mut n_modes)
            };
            if err != ERROR_SUCCESS {
                tracing::warn!("Windows: no display configuration (error {err})");
                return Vec::new();
            }
            // SAFETY: both are plain data, valid zeroed.
            let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> =
                vec![unsafe { zeroed() }; n_paths as usize];
            let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> =
                vec![unsafe { zeroed() }; n_modes as usize];
            // SAFETY: the arrays hold the counts passed; the topology
            // must be null with QDC_ONLY_ACTIVE_PATHS.
            let err = unsafe {
                QueryDisplayConfig(
                    QDC_ONLY_ACTIVE_PATHS,
                    &mut n_paths,
                    paths.as_mut_ptr(),
                    &mut n_modes,
                    modes.as_mut_ptr(),
                    null_mut(),
                )
            };
            if err == ERROR_INSUFFICIENT_BUFFER {
                // A display came between the two calls.
                continue;
            }
            if err != ERROR_SUCCESS {
                tracing::warn!("Windows: no display configuration (error {err})");
                return Vec::new();
            }
            paths.truncate(n_paths as usize);
            return paths.iter().filter_map(describe).collect();
        }
        tracing::warn!("Windows: the display configuration kept changing");
        Vec::new()
    }

    /// `T`'s header set for `kind` and the adapter and id, then filled
    /// by `DisplayConfigGetDeviceInfo`.
    fn device_info<T>(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, adapter: LUID, id: u32) -> Option<T> {
        // SAFETY: each `T` used here is a plain-data DISPLAYCONFIG
        // packet whose first field is the header, valid zeroed; the
        // header's size is the packet's, so the call writes within it.
        unsafe {
            let mut packet: T = zeroed();
            let header = (&mut packet as *mut T).cast::<DISPLAYCONFIG_DEVICE_INFO_HEADER>();
            (*header).r#type = kind;
            (*header).size = size_of::<T>() as u32;
            (*header).adapterId = adapter;
            (*header).id = id;
            (DisplayConfigGetDeviceInfo(header) == ERROR_SUCCESS as i32).then_some(packet)
        }
    }

    fn describe(path: &DISPLAYCONFIG_PATH_INFO) -> Option<Path> {
        let source = &path.sourceInfo;
        let target = &path.targetInfo;
        let gdi: DISPLAYCONFIG_SOURCE_DEVICE_NAME = device_info(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            source.adapterId,
            source.id,
        )?;
        let name = device_info::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            target.adapterId,
            target.id,
        )
        .map(|t| String::from_utf16_lossy(&until_nul(&t.monitorFriendlyDeviceName)));
        // Missing before Windows 10 1703's Advanced Color: then off.
        let advanced_color = device_info::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            target.adapterId,
            target.id,
        )
        .is_some_and(|a| {
            // SAFETY: the union is one u32 either way.
            let bits = unsafe { a.Anonymous.value };
            bits & (ADVANCED_COLOR_ENABLED | WIDE_COLOR_ENFORCED) != 0
        });
        Some(Path {
            device: until_nul(&gdi.viewGdiDeviceName),
            adapter: target.adapterId,
            source: source.id,
            name,
            advanced_color,
        })
    }

    type GetDisplayDefault = unsafe extern "system" fn(
        WCS_PROFILE_MANAGEMENT_SCOPE,
        LUID,
        u32,
        COLORPROFILETYPE,
        COLORPROFILESUBTYPE,
        *mut PWSTR,
    ) -> HRESULT;
    type GetDisplayUserScope =
        unsafe extern "system" fn(LUID, u32, *mut WCS_PROFILE_MANAGEMENT_SCOPE) -> HRESULT;

    /// mscms' display functions, which Microsoft gives as Windows 10
    /// build 20348 and later: on a Windows 11 client, not on any
    /// Windows 10 one (22H2 is 19045). Looked up at run time so the
    /// editor still starts on Windows 10, where the device context is
    /// asked instead.
    #[derive(Clone, Copy)]
    struct DisplayApi {
        default: GetDisplayDefault,
        user_scope: GetDisplayUserScope,
    }

    impl DisplayApi {
        fn load() -> Option<Self> {
            let default = mscms_proc(c"ColorProfileGetDisplayDefault");
            let scope = mscms_proc(c"ColorProfileGetDisplayUserScope");
            // SAFETY: each pointer is cast to the signature windows-sys
            // 0.59 declares for that function (Win32::UI::ColorSystem).
            let api = unsafe {
                default.zip(scope).map(|(d, s)| Self {
                    default: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        GetDisplayDefault,
                    >(d),
                    user_scope: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        GetDisplayUserScope,
                    >(s),
                })
            };
            if api.is_none() {
                tracing::info!(
                    "Windows: no ColorProfileGetDisplayDefault (Windows 10, or before build 20348); \
                     asking each display's device context"
                );
            }
            api
        }

        /// The display's default SDR profile in the scope it uses (the
        /// user's when "Use my settings for this device" is on, else
        /// the system's), as Windows names it.
        fn default_profile(self, adapter: LUID, source: u32) -> Option<Vec<u16>> {
            let mut scope: WCS_PROFILE_MANAGEMENT_SCOPE = 0;
            // SAFETY: a valid scope to write.
            let hr = unsafe { (self.user_scope)(adapter, source, &mut scope) };
            if hr < 0 {
                tracing::warn!("Windows: ColorProfileGetDisplayUserScope failed ({hr:#010x})");
                return None;
            }
            let mut name: PWSTR = null_mut();
            // SAFETY: a valid pointer to receive the name.
            let hr = unsafe {
                (self.default)(
                    scope,
                    adapter,
                    source,
                    CPT_ICC,
                    CPST_STANDARD_DISPLAY_COLOR_MODE,
                    &mut name,
                )
            };
            if hr < 0 || name.is_null() {
                // No profile associated reads as a failure too.
                tracing::info!("Windows: no display default profile ({hr:#010x})");
                return None;
            }
            // SAFETY: a nul-terminated string the call allocated, read
            // once and freed with LocalFree as the call asks.
            unsafe {
                let len = (0..32_768).take_while(|&i| *name.add(i) != 0).count();
                let out = std::slice::from_raw_parts(name, len).to_vec();
                LocalFree(name.cast());
                Some(out)
            }
        }
    }

    /// `GetICMProfileW` on a device context of the GDI display.
    fn icm_profile(device: &[u16]) -> Option<Vec<u16>> {
        let device: Vec<u16> = device.iter().copied().chain([0]).collect();
        // SAFETY: the display's nul-terminated name as the driver, as
        // CreateDCW takes it for one display; no device, port, or mode.
        let dc = unsafe { CreateDCW(device.as_ptr(), null(), null(), null()) };
        if dc.is_null() {
            tracing::warn!(
                "Windows: no device context for {}",
                String::from_utf16_lossy(&device)
            );
            return None;
        }
        // SAFETY: `buf` holds at least `*size` UTF-16 units; the
        // context is live until the DeleteDC below.
        let path = grown(|buf, size| unsafe { GetICMProfileW(dc, size, buf) != 0 });
        // SAFETY: the context made above, deleted once.
        unsafe { DeleteDC(dc) };
        path
    }

    /// A string from a call that takes a buffer and its size and, when
    /// the buffer is short, fails with the size it needs: a path of
    /// any length, without guessing at MAX_PATH. The buffer always
    /// holds as many UTF-16 units as the size says, so it is big
    /// enough whether the call counts in characters or in bytes.
    fn grown(mut call: impl FnMut(PWSTR, &mut u32) -> bool) -> Option<Vec<u16>> {
        let mut buf = vec![0u16; 261];
        for _ in 0..4 {
            let mut size = buf.len() as u32;
            if call(buf.as_mut_ptr(), &mut size) {
                return Some(until_nul(&buf)).filter(|s| !s.is_empty());
            }
            if (size as usize) <= buf.len() {
                return None;
            }
            buf = vec![0u16; size as usize + 1];
        }
        None
    }

    fn until_nul(wide: &[u16]) -> Vec<u16> {
        wide.iter().copied().take_while(|&c| c != 0).collect()
    }
}

/// One display as ColorSync reports it, before its profile is a file.
#[cfg(any(target_os = "macos", test))]
struct Display {
    id: u32,
    main: bool,
    name: Option<String>,
    icc: Option<Vec<u8>>,
}

/// Where the displays' profiles are written: beside the thumbnail
/// cache, under `$XDG_CACHE_HOME` when that is set, else the
/// platform's cache.
#[cfg(target_os = "macos")]
fn profile_cache() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::cache_dir)
        .map(|c| c.join("greycard").join("monitors"))
}

/// The displays as monitors, primary first, each display's ICC data
/// written to `<cache>/<id>.icc` so a profile is a path here as it is
/// from colord. Without a cache, or when the write fails, the display
/// is listed without a profile.
#[cfg(any(target_os = "macos", test))]
fn monitors_from(displays: Vec<Display>, cache: Option<&std::path::Path>) -> Vec<Monitor> {
    let mut monitors: Vec<Monitor> = displays
        .into_iter()
        .map(|d| {
            let model = d.name.unwrap_or_else(|| format!("Display {}", d.id));
            let profile = match (d.icc, cache) {
                (Some(icc), Some(dir)) => match cache_profile(dir, d.id, &icc) {
                    Ok((path, _)) => Some(path),
                    Err(e) => {
                        tracing::warn!("ColorSync: {model}'s profile not cached: {e:#}");
                        None
                    }
                },
                _ => None,
            };
            Monitor {
                model,
                id: Some(d.id.to_string()),
                primary: d.main,
                profile,
            }
        })
        .collect();
    sort_primary_first(&mut monitors);
    for m in &monitors {
        let path = m
            .profile
            .as_ref()
            .map_or("no profile".to_string(), |p| p.display().to_string());
        let primary = if m.primary { " (primary)" } else { "" };
        tracing::info!("ColorSync: {}{primary}: {path}", m.model);
    }
    monitors
}

/// `icc` as `<dir>/<id>.icc`, written only when the file is missing
/// or holds other bytes, through a temporary file renamed over it so
/// a second editor never reads half a profile. True when written.
#[cfg(any(target_os = "macos", test))]
fn cache_profile(dir: &std::path::Path, id: u32, icc: &[u8]) -> Result<(std::path::PathBuf, bool)> {
    use anyhow::Context;
    let path = dir.join(format!("{id}.icc"));
    if std::fs::read(&path).is_ok_and(|old| old == icc) {
        return Ok((path, false));
    }
    std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
    let tmp = dir.join(format!("{id}.icc.{}.tmp", std::process::id()));
    let written = std::fs::write(&tmp, icc)
        .with_context(|| tmp.display().to_string())
        .and_then(|()| std::fs::rename(&tmp, &path).with_context(|| path.display().to_string()));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.map(|()| (path, true))
}

/// The active displays from CoreGraphics, each with its ColorSync
/// profile's ICC data and the name AppKit gives it.
#[cfg(target_os = "macos")]
mod colorsync {
    use std::ptr::NonNull;

    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::NSScreen;
    use objc2_core_foundation::CFRetained;
    use objc2_core_graphics::{
        CGColorSpace, CGDirectDisplayID, CGError, CGGetActiveDisplayList, CGMainDisplayID,
    };
    use objc2_foundation::{NSNumber, ns_string};

    use super::Display;

    // The crate's own binding panics when a display has no color
    // space; this one says so.
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGDisplayCopyColorSpace(display: CGDirectDisplayID) -> Option<NonNull<CGColorSpace>>;
    }

    pub(super) fn displays() -> Vec<Display> {
        let mut ids = [0 as CGDirectDisplayID; 16];
        let mut count = 0u32;
        // SAFETY: the list holds `ids.len()` entries and the count is
        // a valid u32.
        let err = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
        if err != CGError::Success {
            tracing::warn!("ColorSync: no display list (CGError {})", err.0);
            return Vec::new();
        }
        let names = screen_names();
        let main = CGMainDisplayID();
        ids[..count.min(ids.len() as u32) as usize]
            .iter()
            .map(|&id| Display {
                id,
                main: id == main,
                name: names
                    .iter()
                    .find(|(n, _)| *n == id)
                    .map(|(_, name)| name.clone()),
                icc: icc_data(id),
            })
            .collect()
    }

    fn icc_data(id: CGDirectDisplayID) -> Option<Vec<u8>> {
        // SAFETY: a display id from the active list; a null return is
        // handled, and a Copy function's result is ours to release.
        let space =
            unsafe { CGDisplayCopyColorSpace(id) }.map(|p| unsafe { CFRetained::from_raw(p) })?;
        CGColorSpace::icc_data(Some(&space)).map(|d| d.to_vec())
    }

    /// Each screen's display id and localized name; nothing off the
    /// main thread, where AppKit cannot be asked.
    fn screen_names() -> Vec<(CGDirectDisplayID, String)> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Vec::new();
        };
        NSScreen::screens(mtm)
            .iter()
            .filter_map(|screen| {
                let description = screen.deviceDescription();
                let number: Retained<AnyObject> =
                    description.objectForKey(ns_string!("NSScreenNumber"))?;
                let number = number.downcast_ref::<NSNumber>()?;
                Some((
                    number.unsignedIntValue(),
                    screen.localizedName().to_string(),
                ))
            })
            .collect()
    }
}

/// The displays colord manages, primary first, each with the path of
/// its current profile if it has one.
#[cfg(target_os = "linux")]
fn colord_monitors() -> Result<Vec<Monitor>> {
    use anyhow::Context;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::OwnedObjectPath;
    const SERVICE: &str = "org.freedesktop.ColorManager";
    let conn = Connection::system().context("the system bus")?;
    let manager =
        Proxy::new(&conn, SERVICE, "/org/freedesktop/ColorManager", SERVICE).context("colord")?;
    let devices: Vec<OwnedObjectPath> = manager
        .call("GetDevicesByKind", &("display",))
        .context("asking colord for displays")?;
    let mut monitors = Vec::new();
    for path in devices {
        let device = Proxy::new(&conn, SERVICE, path, "org.freedesktop.ColorManager.Device")?;
        let model: String = device.get_property("Model").unwrap_or_default();
        let metadata: std::collections::HashMap<String, String> =
            device.get_property("Metadata").unwrap_or_default();
        let profiles: Vec<OwnedObjectPath> = device.get_property("Profiles").unwrap_or_default();
        let profile = match profiles.first() {
            Some(p) => {
                let profile = Proxy::new(
                    &conn,
                    SERVICE,
                    p.clone(),
                    "org.freedesktop.ColorManager.Profile",
                )?;
                profile
                    .get_property::<String>("Filename")
                    .ok()
                    .filter(|f| !f.is_empty())
                    .map(std::path::PathBuf::from)
            }
            None => None,
        };
        monitors.push(Monitor {
            model,
            id: metadata.get("XRANDR_name").cloned(),
            primary: metadata
                .get("OutputPriority")
                .is_some_and(|p| p == "primary"),
            profile,
        });
    }
    sort_primary_first(&mut monitors);
    Ok(monitors)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("greycard-{name}-{}", std::process::id()));
        greycard_render::testing::remove_dir_retry(&dir);
        dir
    }

    #[test]
    fn a_cached_profile_is_rewritten_only_when_its_bytes_change() {
        let dir = scratch("monitor-cache");
        let (path, wrote) = cache_profile(&dir, 7, b"first").unwrap();
        assert!(wrote);
        assert_eq!(path, dir.join("7.icc"));
        assert_eq!(
            cache_profile(&dir, 7, b"first").unwrap(),
            (path.clone(), false)
        );
        assert_eq!(
            cache_profile(&dir, 7, b"second").unwrap(),
            (path.clone(), true)
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        // Nothing left over from the rename.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_main_display_comes_first_and_each_has_a_name() {
        let dir = scratch("monitor-list");
        let display = |id, main, name: Option<&str>, icc: Option<&[u8]>| Display {
            id,
            main,
            name: name.map(str::to_string),
            icc: icc.map(<[u8]>::to_vec),
        };
        let monitors = monitors_from(
            vec![
                display(3, false, Some("Studio Display"), Some(b"p3")),
                display(1, true, None, Some(b"xdr")),
                display(5, false, None, None),
            ],
            Some(&dir),
        );
        let names: Vec<&str> = monitors.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(names, ["Display 1", "Studio Display", "Display 5"]);
        assert!(monitors[0].primary && !monitors[1].primary);
        assert_eq!(monitors[0].profile, Some(dir.join("1.icc")));
        assert_eq!(std::fs::read(dir.join("3.icc")).unwrap(), b"p3");
        assert_eq!(monitors[2].profile, None);
        // Without a cache, no profile is a path.
        let bare = monitors_from(vec![display(1, true, None, Some(b"xdr"))], None);
        assert_eq!(bare[0].profile, None);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn answer(s: Option<&str>) -> impl FnOnce() -> Option<Vec<u16>> {
        let s = s.map(wide);
        move || s
    }

    fn never() -> Option<Vec<u16>> {
        panic!("asked when it should not have been")
    }

    const COLOR_DIR: &str = r"C:\Windows\System32\spool\drivers\color";

    #[test]
    fn a_windows_profile_is_the_display_default_then_the_device_contexts() {
        let dir = wide(COLOR_DIR);
        let path =
            |(p, s): (Option<Vec<u16>>, WinSource)| (p.map(|p| String::from_utf16(&p).unwrap()), s);
        // The default's bare name is in the color directory, and the
        // device context is not asked.
        assert_eq!(
            path(windows_profile(
                false,
                answer(Some("PA279CRV.icm")),
                never,
                Some(&dir)
            )),
            (
                Some(format!(r"{COLOR_DIR}\PA279CRV.icm")),
                WinSource::DisplayDefault
            )
        );
        // No default, or an empty one: the device context's full path,
        // as it is.
        for default in [None, Some("")] {
            assert_eq!(
                path(windows_profile(
                    false,
                    answer(default),
                    answer(Some(r"D:\Profiles\Écran calibré.icc")),
                    Some(&dir)
                )),
                (
                    Some(r"D:\Profiles\Écran calibré.icc".to_string()),
                    WinSource::Icm
                )
            );
        }
        // Neither: no profile, and the output stays sRGB.
        assert_eq!(
            windows_profile(false, answer(None), answer(Some("")), Some(&dir)),
            (None, WinSource::NoProfile)
        );
        // Advanced Color: the display default still answers when the
        // app is set to legacy ICC color management, and is used.
        assert_eq!(
            path(windows_profile(
                true,
                answer(Some("legacy.icm")),
                never,
                Some(&dir)
            )),
            (
                Some(format!(r"{COLOR_DIR}\legacy.icm")),
                WinSource::DisplayDefault
            )
        );
        // Without it Windows converts our sRGB itself: the device
        // context is not asked, and no profile is applied twice.
        assert_eq!(
            windows_profile(true, answer(None), never, Some(&dir)),
            (None, WinSource::AdvancedColor)
        );
    }

    #[test]
    fn a_bare_profile_name_is_joined_onto_the_color_directory() {
        let join = |name: &str, dir: Option<&str>| {
            let dir = dir.map(wide);
            in_color_dir(&wide(name), dir.as_deref()).map(|p| String::from_utf16(&p).unwrap())
        };
        assert_eq!(
            join("x.icm", Some(r"C:\color")),
            Some(r"C:\color\x.icm".into())
        );
        assert_eq!(
            join("x.icm", Some(r"C:\color\")),
            Some(r"C:\color\x.icm".into())
        );
        assert_eq!(
            join(r"E:\p\x.icm", Some(r"C:\color")),
            Some(r"E:\p\x.icm".into())
        );
        assert_eq!(
            join(r"\\?\C:\long\x.icm", None),
            Some(r"\\?\C:\long\x.icm".into())
        );
        // A bare name with nowhere to look is no profile.
        assert_eq!(join("x.icm", None), None);
        assert_eq!(join("x.icm", Some("")), None);
        // Beyond MAX_PATH, and outside the BMP, nothing is cut.
        let long = format!("{}🎨.icc", "é".repeat(300));
        assert_eq!(
            join(&long, Some(r"C:\color")),
            Some(format!(r"C:\color\{long}"))
        );
    }

    #[test]
    fn a_gdi_device_name_gives_its_number() {
        assert_eq!(display_number(&wide(r"\\.\DISPLAY1")), Some(1));
        assert_eq!(display_number(&wide(r"\\.\DISPLAY12")), Some(12));
        assert_eq!(display_number(&wide("DISPLAY")), None);
        assert_eq!(display_number(&[]), None);
    }

    #[test]
    fn windows_displays_come_primary_first_with_names_told_apart() {
        type Ask = Box<dyn FnOnce() -> Option<Vec<u16>>>;
        let display =
            |number, name: Option<&str>, primary, advanced_color, default: Option<&str>| {
                let default = default.map(wide);
                WinDisplay::<Ask, Ask> {
                    number,
                    name: name.map(str::to_string),
                    primary,
                    advanced_color,
                    default_profile: Box::new(move || default),
                    icm_profile: Box::new(|| None),
                }
            };
        let dir = wide(COLOR_DIR);
        let monitors = monitors_from_windows(
            vec![
                display(3, Some(""), false, false, None),
                display(2, Some("PA279CRV"), true, false, Some("adobe.icm")),
                display(1, Some("PA279CRV"), false, true, None),
            ],
            Some(&dir),
        );
        let names: Vec<&str> = monitors.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(
            names,
            ["PA279CRV (Display 2)", "PA279CRV (Display 1)", "Display 3"]
        );
        assert!(monitors[0].primary && !monitors[1].primary);
        assert_eq!(monitors[0].id.as_deref(), Some(r"\\.\DISPLAY2"));
        assert_eq!(
            monitors[0].profile,
            Some(PathBuf::from(format!(r"{COLOR_DIR}\adobe.icm")))
        );
        // The HDR display is listed, without a profile.
        assert_eq!(monitors[1].profile, None);
        assert_eq!(monitors[2].profile, None);
    }

    #[test]
    fn system_follows_the_window_unless_a_monitor_is_pinned() {
        let monitor = |model: &str, id: &str, profile: Option<&str>| Monitor {
            model: model.into(),
            id: Some(id.into()),
            primary: false,
            profile: profile.map(PathBuf::from),
        };
        let monitors = [
            monitor("Dell", "one", Some("dell.icm")),
            monitor("Laptop", "two", Some("laptop.icm")),
            monitor("HDR", "three", None),
        ];
        let shown =
            |pinned, window| shown_monitor(&monitors, pinned, window).map(|m| m.model.as_str());
        assert_eq!(shown(None, "two"), Some("Laptop"));
        assert_eq!(shown(None, "one"), Some("Dell"));
        // Its own monitor without a profile: no other's is borrowed.
        assert_eq!(shown(None, "three"), Some("HDR"));
        // Not yet known, or not listed: the primary's.
        assert_eq!(shown(None, ""), Some("Dell"));
        assert_eq!(shown(None, "four"), Some("Dell"));
        // Pinned: wherever the window is, and the primary's while the
        // pinned one is away.
        assert_eq!(shown(Some("Laptop"), "one"), Some("Laptop"));
        assert_eq!(shown(Some("Gone"), "two"), Some("Dell"));
    }
}
