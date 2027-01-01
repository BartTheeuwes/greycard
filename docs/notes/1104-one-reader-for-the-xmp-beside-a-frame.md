# §1104. One reader for the XMP beside a frame (2026-12-28)

Several places want a word from the XMP beside a frame. The index pass
hashes its bytes and takes its meta. The editor's open and the cull
view take its meta. The METADATA panel and the geotag sheet ask it for
another tool's position (§969). Each went to the file by itself:
`xmp::bytes_of` for the bytes, then `xmp::read` for the packet. The
bytes are kept for the length of one look where a `Kept` is in place
(`greycard_core::kept`), but a parsed packet was kept nowhere, so every
new question about a frame's XMP was one more parse of it, and one more
read wherever no `Kept` was in place.

A culling tool's shared `IMG.xmp` already had an owner. `xmp::beside`
reads and parses it once into `Shared`, and the index pass hands that to
the adoption "so the shared XMP is not read and parsed twice". The
frame's own XMP was only a path in the same struct.

## The frame's own XMP, read once

`xmp::Beside::own` is now an `Own`: the path, the bytes as `bytes_of`
gave them, and the packet, parsed the first time somebody asks for it.

- `xmp::beside` reads the bytes. Both of its callers read them straight
  after it before, so no look at a frame reads more than it did.
- The adoption (`adopt_beside`) takes the bytes and the packet from the
  `Own`. A file whose mark says it was taken already is still not
  parsed, since the packet is made only when asked for. The reads that
  catch a mark up (place, keyword paths, credit, lost letters) ask the
  same packet, where each parsed the file again.
- `Own::gps` is the one reading of another tool's position, with the
  rule §970 gave it: none when the file withholds one. `gps_beside` is
  `Own::at(path).gps()`.
- The index pass keeps the `Beside` it found (`SidecarNow::beside`),
  hashes the `Own`'s bytes, and hands the whole of it to the adoption. It
  no longer builds a second `Beside` from clones.

A caller that needs another field of the frame's XMP adds a method to
`Own` and asks what the pass already holds.

## What changes for a frame

Nothing a user sees. Two things differ underneath.

- In the index pass the meta is now taken from the same bytes the hash
  was made over. Before, the adoption asked `bytes_of` again. With a
  `Kept` in place that gave the same bytes, and with none it read the
  disk a second time, so a file written between the two reads was
  hashed as one thing and read as another until the next pass.
- The index pass lets the XMPs' bytes go once a frame is summed up
  (`SidecarRead::summed`), where it held the shared one's until the
  batch was written. The row's write asks the hash and nothing of them.

## Left as it is

- `xmp::position_beside`, the export's reading of a position, keeps its
  own walk of the packet (`said_position`) and its own rule for which
  file speaks: the frame's XMP, then the `IMG.xmp` a raw shares with its
  JPEGs, culling tool's or not. The window and the index read the
  frame's own XMP alone. Bringing the export under `Beside` means
  choosing one rule, which is a change of behavior and not this one's.
- The Lightroom import (`lightroom/beside.rs`) picks its XMP by another
  rule, the newest that holds `crs:` settings, and reads the develop
  settings out of it. It still goes through `bytes_of`.
- `bytes_of` is still the one place an XMP beside a frame is read from
  the disk, with its size limit.

## Tested

`a_look_at_a_frame_reads_its_xmp_once` in `xmp.rs`: with no `Kept` in
place, finding what is beside a frame, adopting it, and asking its
position reads the file once, and a second look at a file already taken
does not parse it. The adoption's, the index's, and the position's own
tests pass unchanged.
