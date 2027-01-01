# §1161. System follows the window's monitor (2026-12-30)

With two monitors, "System" built the display table for one of them,
the primary unless another was named (§59), wherever the window was.
It also saved the name it had fallen back to as if it had been picked.
A laptop first opened on its own screen stayed on that screen's
profile after it was docked: the window on a Dell U2718Q was converted
through the laptop's `Razer.icm`, up to 151 of 255 from sRGB, and
looked far more saturated than its own export.

So "System" now takes the profile of the monitor the window is on.
winit names that monitor, and each color manager's monitor carries the
same name (`Monitor::id`): the GDI device on Windows, the display id
on macOS, and colord's `XRANDR_name` on Linux against winit's output
name. It is asked on a move, a resize, a scale change, and a redraw,
the last for Wayland, which reports no move. A monitor not in the list
read at the start has the list read again.

A monitor without a profile (HDR, or Auto Color Management) takes
none: the primary's would be wrong on it. Where the window's monitor
is unknown, or colord gives no output name, the primary's is used as
before.

Picking a monitor by name still holds the profile to it, and "Follow
the window" gives it back. The pick is kept as `monitor_pinned`. The
old `display_monitor` is not read: it cannot say whether anyone chose
it, so a monitor picked by hand before this has to be picked again.
