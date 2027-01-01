# §1136. Tethering on Windows through the system's camera driver (2026-12-29)

On Windows `nusb` can open a camera only after its driver is swapped for
WinUSB, with a tool such as Zadig, and then Explorer and the maker's own
software no longer see it. We will not ask that of anybody. Windows
already has a driver for cameras, and Windows Portable Devices (WPD), its
interface, passes any PTP operation through it, the makers' own included.
`transport::wpd` is a `Transport` over that, and `tether_probe` uses it
on Windows. **It compiles. It has never run, on Windows or with a
camera.**

**What we use.** Microsoft's "MTP extension" commands: begin an operation
without data, with data to read, or with data to write; read or write in
pieces; end, which brings the camera's answer. No session is opened or
closed by us, for the driver has one. The dependency is the `windows`
crate at the version the tree already carried, for `windows-sys` has no
COM interfaces.

**Three files, one of them for Windows alone.**

- `transport/driver.rs` is one transaction in those steps, over a trait.
  A transfer once begun is always ended, whatever went wrong, or the next
  one sticks. A refusal by the camera counts for more than the driver's
  own error, which often comes with it. It is tested on every system.
- `transport/relay.rs` is a thread that owns the driver. WPD's calls have
  no deadline, so the caller waits with one, and cancels from outside
  when it passes. A call that does not end even then leaves the camera
  marked as hung, and the caller goes on. Also tested everywhere.
- `transport/wpd.rs` is the COM calls and nothing else.

**COM.** Each thread that speaks to WPD is one we start and put in the
multithreaded apartment, so the caller's thread, a window's own perhaps,
is not touched. The relay's thread makes the device, calls it, and lets
it go before it leaves its apartment. Only `Cancel` comes from another
thread, and the device is of the class that allows that
(`PortableDeviceFTM`).

**Two layouts.** By one report the driver may answer GetDeviceInfo itself:
the functional mode in one byte, the vendor text counted another way,
Microsoft's vendor number, and the object info rebuilt too. The report
does not say how the text is counted. We therefore try the ways it could
be, and believe one only where the whole dataset agrees to its last byte
and lists the operation that was just answered. The standard's layout
comes first, and what fits none is read by it as before. In the object
info only the texts are looked for in another form: of other changes to it
we know nothing. The trace uses the same reading, for a layout misread
would print the serial number as if it were something else. Of a layout we
do not know it shows only the first numbers and the list of operations,
enough for us to work it out from a tester's file.

If the driver's device info leaves out the makers' operations, those it
lists on request are added.

**What stays private.** A device's path in Windows can hold the serial
number, so it is neither shown nor traced, and an error of Windows' is
told by its number alone. The name a phone's owner gave it is never asked
for.

**The probe.** `--list` opens nothing. `--info` sends GetDeviceInfo
(0x1001) and GetStorageIDs (0x1004), and off Windows the session's two
(0x1002, 0x1003); a test holds it to that. On Windows the list also names
the driver that holds each camera, for a maker's program can put its own
there, and WPD then does not see the camera. On Windows `--follow` and
`--fuji` print first that no camera has met them there.

**A Nikon that froze.** There is a report of a D750 that never finished
0x9207 with 1 as its second parameter, a frame to the memory alone, and
had to be switched off. That is what we send for it, on every system. We
have one report and no camera, so we keep it, but the probe warns first,
goes on only at an Enter, and takes no other setting in the same run, so
that nothing of ours is left to put back.

**Not done.**

- Events. Our Canon, Nikon, and Sony parts poll with an operation and
  fall back on events only where that gives nothing, so the transport says
  that none came.
- Parameters are sent as `VT_UI4`, as in Microsoft's sample. One report
  wants `VT_UINT`. We do not try the other by ourselves, for a release
  sent twice is two photos.
- What the driver does with a transfer we stop early, with Explorer open
  on the camera, or after a sleep.
- A camera whose whole device is on WinUSB is not in `nusb`'s list, which
  looks for the camera's interface. `--winusb` finds only one that is part
  of a composite device.

**Sources.** Microsoft's
[Supporting MTP extensions](https://learn.microsoft.com/en-us/windows/win32/wpd_sdk/supporting-mtp-extensions)
and the pages of its commands,
[IPortableDevice](https://learn.microsoft.com/en-us/windows/win32/api/portabledeviceapi/nn-portabledeviceapi-iportabledevice),
its [Cancel](https://learn.microsoft.com/en-us/windows/win32/api/portabledeviceapi/nf-portabledeviceapi-iportabledevice-cancel),
and [CoInitializeEx](https://learn.microsoft.com/en-us/windows/win32/api/combaseapi/nf-combaseapi-coinitializeex);
the PTP standard (ISO 15740) for the datasets. The reports are the public
notes of [canon-shutter-wpd](https://github.com/mkov-dev/canon-shutter-wpd)
(the layout, the parameters' type) and
[scanny](https://github.com/ipalopezhentsev/scanny) (the D750, the ended
transfer). We took facts from them and no code.
