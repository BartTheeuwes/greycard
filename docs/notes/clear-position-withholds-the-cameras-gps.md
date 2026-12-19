# Clear position withholds the camera's GPS (2026-12-11)

[The GPX note](geotagging-from-a-gpx-track.md) left a gap: Clear position took off a position set here, and then
the camera's own GPS, or another tool's in the XMP beside the frame,
showed again and went into every export. A frame could not be made to
say nowhere short of Metadata: None, which drops the author, the
copyright and the rest with it. Someone who clears a position expects
no position, the way Lightroom's Remove Location does.

## Three states, not two

A frame's position as said here was a place or nothing. It is now
`Option<Place>`, `Place` being `At(Position)` or `Withheld`:

- **None**: nothing said here. The XMP's, else the camera's, stands, as
  before.
- **At**: this place, over both.
- **Withheld**: no place, the XMP's and the camera's held back with it.

Clear position (`Change::Position(None)`) now withholds, on every frame
chosen, whatever each showed. Undo puts back what was said before,
nothing included, so the camera's GPS shows again; Paste position or a
geotag gives the frame a place. Nothing but undo goes back to "nothing
said": a menu item for that ("Use the camera's position") was weighed
and left out until someone asks, since the camera's place can be
pasted as any other once copied from a frame that shows it.

An enum, not a flag beside the position: the two could never disagree
(a place and withheld at once), and every reader of the field had to
say which of the three it meant, which the compiler then checked.

## On disk

The `.gcd` writes a withheld position as `"position": "withheld"`
beside the place's `{"lat": .., "lon": ..}`. It holds the same level
as a place (file level 23, [the GPX note](geotagging-from-a-gpx-track.md)), which no released build has, so no
level was added. A word this build cannot read is no position, as before.

The XMP writes `greycard:Position` as `none`. Our own GPS tags, the
ones written beside a place of ours, go with it; another tool's
(digiKam's, darktable's, with no `greycard:Position` of a place beside
them) stay, so the file the two tools share keeps that tool's word for
that tool. Whether the tags are ours is read from the file's
`greycard:Position` being a place, not merely there, so a second save
over our `none` does not take theirs. Read back, `none` is withheld,
and `gps_beside` gives no position for such a file. Theirs that a
place of ours went over before the clear are written back from
`greycard:OtherGPS` ([the GPX note](geotagging-from-a-gpx-track.md)), so a clear after a paste leaves the
file with their word as it was before the paste.

## In an export

`Rights` gains `position_withheld`. With no place, the EXIF writer
leaves the camera's GPS directory out, and the export's worker does not
ask the XMP beside the source for one (`Rights::says_where`). A withheld position
alone is nothing to write, so a picture with no source tags writes no
EXIF for it. The export's fingerprint names it, so Overwrite if changed
writes again a file exported before the clear.

## In the window

A withheld frame shows no position and has none to copy. Clear is
offered while the frame right-clicked shows a position, its camera's
or an XMP's included, or a frame chosen has a place set here; the rest
of the selection is asked of the sidecars alone, as before, so a menu
over thousands of frames reads no file.

## Tests

Edit: withheld written as its word and read back, a word it does not
know no position, a clear withholding a frame with a place and one
with nothing said, the selection's shared place blind to withheld, the
floor held by both. XMP: withheld over our GPS takes it out and over
digiKam's leaves it, written twice the same, a place set again over it.
Core: a withheld export with the camera's GPS in its source has none,
nothing of its own to write, and stands over the settings' rights.
Render: withheld said. Engine: the
fingerprint changes with it; an export of a withheld frame beside an
XMP with GPS, from a source with the camera's, has none. Window: a
clear on a frame showing its camera's position withholds it, offers
nothing more to copy or clear, and undo gives the camera's back.
