# §969. Geotagging from a GPX track (2026-12-06)

Asked for in issue 318 by a tester leaving digiKam and darktable for
greycard: frames placed on a GPX track by when they were taken, the
camera's zone and a clock that was off allowed for, a tolerance, and a
preview before anything is written. The sketch and its answers are on
the issue; this is what was built. No map: a map fetches tiles, which
is a decision of its own about the network, and the matching is useful
without one.

## The position in the sidecar

`Meta::position`, written as `{"lat": 50.8296124, "lon": -0.857104,
"alt": 3.2}` and left out when there is none. It is the export's own
position (`exif::Position`, §895): whole ten-millionths of a degree
(about a centimetre) and millimetres, so the meta stays `Eq`, a value
hashes as it is written, and what the sidecar holds is what the export
writes. A place off the globe or a value that is not a number reads as
none, and an altitude outside what §895 believes as no altitude, the
place kept. Two copies join it as a field of its own (§233), with its
own time in `meta_at`.

A build before it drops the field on a write, so it raises the write
floor (§734's rule) as a field outside the states: file level 23 in
`FILE_LEVELS` (`levels::POSITION_LEVEL`), entered in the sidecar
census beside the location's words. Levels past it landed first
(22 the hot pixel repair's, 24 the Negative section's), and 23 was
kept for this.

## The XMP

The position goes where every other tool looks: `exif:GPSLatitude` and
`exif:GPSLongitude` as `DD,MM.mmmmmmk` (six places of a minute, finer
than the sidecar keeps), `exif:GPSAltitude` and `exif:GPSAltitudeRef`
with an altitude, and `exif:GPSVersionID`. Beside them it goes as
`greycard:Position` in decimal degrees, which is what is read back as
the frame's position, exactly as written.

Another tool's GPS is shown and not taken: reading it into the meta
would put the new level on every frame geotagged elsewhere at its next
save, and that frame would open read-only in an older build. So the
GPS tags are greycard's to rewrite or take out only while the frame has
a position here or the file carries `greycard:Position`, the time
shift's rule for the dates (§354). A clear here then takes greycard's
tags out, and a digiKam position stands until one is set here.

A place set here over another tool's tags keeps theirs, as written,
in `greycard:OtherGPS` (`GPSLatitude=50,49.776720N;...`, one a tag),
and when the place goes, undone to nothing said here or cleared, their
tags are written back from it and it goes. Before, a paste over a
digiKam frame and an undo left the file with no GPS at all: digiKam's
word was lost for digiKam too. A second place over the first carries
the kept tags on, so only the first place's write ever takes them.
`Packet::gps` reads the tags apart for the window, through §895's
`exif::Position::from_xmp`, so the window and the export read one
coordinate the same way.

## The camera's GPS in the index

The geotag sheet has to know which frames have a position already, and
reading a raw's head for each frame chosen is slow on a share. So the
index keeps the camera's GPS (`Probe::gps`, from rawler's GPS
directory) in three nullable columns, `gps_lat`, `gps_lon`, `gps_alt`.
A fix the camera marked void, and 0,0 exactly, which a body with a GPS
and no fix writes, are no position. The schema goes to 36. The step
reads every row's head again once, but only where it adds the columns
(`WHEN_ADDED`): a library a build of this schema wrote, and an older
one marked back, has them filled already.

## What the window shows, and the export

A frame's position as the window shows it is the one set here, else
its XMP's, else its camera's. The METADATA section has a read-only
Position line under Country, Mixed over frames that differ. The XMP of
the frame on screen is read for it; the rest of a selection is taken as
far as the window has read it, so a click over a large selection on a
share reads no file.

The geotag sheet needs every frame's: it opens on what the window
knows (the sidecar, the XMPs kept, the index's rows), and reads the
rest on a thread of its own, each frame's XMP not kept yet and the
head of a frame the index has no row for, for its camera's time.
Nothing is planned, and Geotag stays off, until they land; a read for
a sheet closed or asked for again since is let go. The GPX files
chosen are read on a thread of their own too, since on some platforms
the file chooser answers on the window's.

An export writes the same position into its EXIF's GPS directory over
the camera's, through §895's `Rights::position` and its writer. The
position set here rides in the frame's words from the window; with
none set or withheld here, the export's worker reads another tool's
from the XMP as §895 has it (`queue::Frame::take_position`), never the
window. A position that is the camera's own keeps the camera's whole
directory, as §895 decided. It is in the export's fingerprint (§817)
only when there is one. Metadata: None writes no EXIF and so no
position. With nothing set here or in the XMP, the camera's directory
is copied as before.

## Matching

`greycard_edit_io::gpx` reads the track: every `trkseg`'s timed points,
by local name so GPX 1.0 and 1.1 read alike, a point with no time or no
place passed over, a time with no zone taken as UTC, a file capped at
256 MiB. Several files join, segment by segment.

`greycard_edit_io::geotag` places a frame. Its capture time is its
camera's wall clock with its shift on it; the sheet's correction is
added; the camera's zone is taken off at that wall time, this
computer's zone read at each frame's own date so a shoot across a
summer time change is right. Within one segment and never across a
break: points either side within the tolerance are interpolated, the
short way across the date line; otherwise the nearest within it;
otherwise the frame is not on the track. Over segments, a place between
two points wins over a lone nearer one.

## The sheet

Geotag from GPX... on the frame menu, over the selection: Track and
Choose files..., Camera time zone (this computer's, or a fixed one,
half hours and the four quarter hours), Clock correction in the time
shift's form, Match within (five minutes by default), and Replace
existing positions, off. The owner's ruling on the issue chose this
switch over a setting and a dialog. The preview counts the frames that
match, those outside the track, and those that keep a position or have
it replaced, and lists each frame with what happens to it; the button
says how many it places. Nothing is written until Geotag. The run is
one step for culling's undo, each frame its own place (`Change` stays a
change over the whole selection; `meta_each_into` and `set_meta_each`
give each frame its own).

Copy position takes the position the frame right-clicked shows; Paste
position sets it on the selection, over whatever each had, since it is
an explicit act and undo covers it; Clear position takes off the
position set here, and the camera's own stays in the raw.

## Left for later

- A map, and a tracker's API (Dawarich, GeoPulse) in place of a file.
- The camera's own `OffsetTimeOriginal` as the zone each frame is
  read in, where the file has one: a pull request of its own.
- The track seen in time and drawn, with no map under it: a pull
  request of its own, since a map is coming and the track belongs on
  it.
- The clock correction worked out from a frame of a clock and the time
  it shows: a pull request of its own.
- A Lightroom catalog's GPS taken on import.
- Clear position cannot take the camera's GPS out of an export; only
  Metadata: None does.
- The window keeps an XMP's position for the session once read; one
  another tool changes meanwhile is seen at the next launch.

## Tests

Edit: a position written to six places and left out when none, read
loosely and held to the globe, joined as a field of its own, raising the
write floor to 23 and back; a change set and cleared, each frame its
own, shared or Mixed. XMP: written where other tools look and read back
exactly, every hemisphere and below the sea, another tool's shown and
never taken and left as it was by a star pressed here, every spelling of
a coordinate. GPX: times to the millisecond in every zone, segments in
time order, 1.0 and 1.1 alike, files joined and capped; a fuzz target.
Matching: interpolated, nearest, outside, never across a break, the date
line, the zone at the corrected time, the plan and its counts. Core: a
GPS directory read back as itself, no fix as none, a position written
over the camera's in every export path. Library: the camera's GPS in the
row and the entry, and a schema 34 library learning it once. Window:
copy, paste, clear and undo over a selection; the sheet's preview as its
fields move; Geotag as one step undo takes back; an export placed from
the sidecar, the XMP, and the camera.
