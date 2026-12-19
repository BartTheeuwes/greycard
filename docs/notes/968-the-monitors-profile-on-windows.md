# §968. The monitor's profile on Windows

"System" in the MONITOR section read colord on Linux and ColorSync on
a Mac (§428), and on Windows it listed no monitor, so the viewport
fell back to sRGB. A wide-gamut screen then showed every color too
saturated unless its ICC file was picked by hand (§137).

`display::system_monitors` now reads Windows' own associations. The
`Monitor` list it returns is the one colord and ColorSync fill (model,
primary, profile path), so the picker, the per-monitor choice, and the
profile's parsing are unchanged.

**Which displays.** `EnumDisplayDevicesW` lists the GDI displays
attached to the desktop (`\\.\DISPLAY<n>`) and says which is the
primary. `QueryDisplayConfig` with `QDC_ONLY_ACTIVE_PATHS` gives each
active path's adapter LUID and source id, and
`DisplayConfigGetDeviceInfo` gives the path's GDI name (to match the
two lists), the monitor's EDID name, and its Advanced Color state. A
display with no EDID name is "Display <n>"; two with the same name are
"<name> (Display <n>)", so the remembered choice names one of them. If
the configuration cannot be read, every display is still listed, by
number, through its device context alone.

**Which profile, in order.**

1. `ColorProfileGetDisplayDefault` (mscms; Microsoft gives Windows 10
   build 20348, so Windows 11 clients have it and no Windows 10 client
   does, 22H2 being 19045), keyed by the adapter LUID and source id, for `CPT_ICC` and
   `CPST_STANDARD_DISPLAY_COLOR_MODE`, in the scope
   `ColorProfileGetDisplayUserScope` says the display uses: the
   user's when "Use my settings for this device" is on, else the
   system's. These are the calls Windows' own Color Management
   settings are built on, and the only ones that take the display
   configuration's ids rather than a device string we would have to
   guess the form of. The answer is a file name, joined onto the
   color directory; the string the call allocates is freed with
   `LocalFree`. Both functions are looked up with `GetProcAddress`, so
   the editor still starts on Windows 10 (our floor), where they are
   missing.
2. Outside Advanced Color, `GetICMProfileW` on a device context of the
   GDI display (`CreateDCW(<display>, NULL, NULL, NULL)`): a full
   path, on every Windows. On Windows 10 this is the step that
   answers.
3. Neither: no profile, the monitor is listed without one, and the
   output is sRGB, as before.

We passed over `WcsGetDefaultColorProfile`: its device name for a
monitor is a PnP string whose expected form (DeviceID or DeviceKey of
the monitor, with or without the interface flag) differs between
sources, and the two calls above cover what it would.

The color directory is `GetColorDirectoryW`, also looked up at run
time: Microsoft says it may be unavailable in future releases, and an
import that Windows drops would stop the program loading. Without it
we use `GetSystemDirectoryW` and `\spool\drivers\color`. mscms.dll is
loaded from System32 once for the run, and nothing in it is imported
at link time.

Buffers grow to the size each call asks for, so a long path is read
whole; all strings stay UTF-16 until they become an `OsString`, so a
non-ASCII path or one with an unpaired surrogate comes through as
Windows has it. A failed call is a `warn` in the log and the next step
of the chain, never a panic.

**HDR and Auto Color Management.** When a display's
`advancedColorEnabled` (HDR) or `wideColorEnforced` (Auto Color
Management on an SDR display) bit is set, the desktop composes in a
wide space and converts an SDR window's pixels from sRGB to the
panel itself. Our window is an ordinary 8-bit SDR surface, so the
right thing to send is sRGB; converting to the panel's profile first
would convert twice and wash the colors out. Such a display is listed
with no profile and the log says why. The exception is an app set,
in its compatibility settings, to "Use legacy display ICC color
management": Windows then takes our output as already in the
display's space, and `ColorProfileGetDisplayDefault` answers with the
profile to convert to, so under Advanced Color we still ask it and use
what it gives. Only the device context is not asked there, since it
cannot tell the two cases apart. This is the conservative choice: a
later change that presents a wide or HDR surface would read
`CPST_EXTENDED_DISPLAY_COLOR_MODE` instead.

**The log.** One line per display:
`Windows: PA279CRV (primary): C:\Windows\System32\spool\drivers\color\x.icm (display default)`,
or `(device context)` for the fallback, or `no profile`, or the
Advanced Color reason. The panel's note reads "PA279CRV's profile from
Windows".

**Tests.** The choice of profile (the display default, then, outside
Advanced Color only, the device context, each asked only when needed,
empty answers as none), the join onto the color directory (a bare name, a
trailing separator, a full or `\\?\` path kept, no directory, a path
past MAX_PATH with characters outside the BMP), the display number,
and the naming and primary-first order are platform-independent and
run on Linux. The Windows module compiles and passes clippy for
x86_64-pc-windows-gnu here, with C build scripts stubbed; none of it
has run. The ordering of the bits in the Advanced Color word, the
scope call's behavior with per-user settings, whether
`ColorProfileGetDisplayDefault` returns a bare name for every
association and answers under Advanced Color only with the legacy
setting, and what `wideColorEnforced` reports under Auto Color
Management (on Windows 11 24H2 above all) are read from the headers and documentation as we know
them, and wait on the first run on a Windows machine.

**What it is not.** The window's own monitor is still a guess, the
primary, as on the other two systems. With two monitors where only one
has a profile, System uses that one's profile whichever screen the
window is on, as colord does; the picker or sRGB is the way out.
