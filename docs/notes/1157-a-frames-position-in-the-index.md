# §1157. A frame's position in the index (2026-12-30)

Issue 354 asks for a map, which draws a pin for every frame in a
folder at once. The index already keeps the camera's GPS (§969) for
the geotag sheet, but a place set in greycard lives in the sidecar and
another tool's lives in the XMP beside the frame. Answering where
every frame is still meant opening files. Storing the resolved
position in the index row is the first piece of the map, and it lets
the filter find frames with or without a position right away.

## What the row holds

Four columns sit beside the camera's `gps_lat`, `gps_lon`, and
`gps_alt`:

- `sidecar_lat`, `sidecar_lon`, and `sidecar_alt` hold the place the
  sidecar sets (`Place::At`), or another tool's position from the XMP
  beside the frame (`xmp::Own::gps`) when the sidecar says nothing.
  "Sidecar" here follows `sidecar_hash`: the `.gcd` and the XMP beside
  the frame.
- `sidecar_pos_removed` is 1 where the position was removed in
  greycard and the sidecar withholds it (`Place::Withheld`, §970).

Three virtual generated columns (`pos_lat`, `pos_lon`, and `pos_alt`)
resolve the position from those over the camera's: none when withheld,
else the sidecar's, else the camera's. That matches the order the
window already shows (§969) and states it once in SQL (`pos!`), so the
filter and later map queries cannot disagree. Because the columns are
virtual, nothing is stored twice, and a pass that learns a frame's
camera GPS updates its resolved position with no second write.

Another tool's position is never copied into the sidecar (§969). The
row follows the XMP: a pass that sees the XMP change reads its
position again, and a pass that finds the XMP gone drops it.

`write_meta` fills the columns from the summary the pass already
built. When the sidecar sets no position, `summary_of` reads another
tool's position through `xmp::Own::gps` from the XMP bytes the pass
already holds, reusing the adoption's parse when there was one so the
file is not read again.

## The schema step

Schema 46 (`POSITION_FROM`) adds the seven columns empty. Where the
migration adds them, `WHEN_ADDED` clears `sidecar_hash` on rows that
had one so the next pass reads every sidecar and XMP once more and
picks up places set before the upgrade. No frame file is opened for
it. `has_column` switches to `pragma_table_xinfo` because
`pragma_table_info` omits generated columns and the migration would
otherwise try to add them twice.

Measured on an M1 Pro MacBook's local disk with a release build and
10,000 frames (5,000 with a `.gcd` and 2,500 with only an XMP), a pass
over the unchanged folder took 0.35 to 0.41 s, and the pass after the
migration, which reads the 7,500 sidecars again, took 0.55 to 0.61 s.
This was not measured on a network share, where it does one read per
`.gcd` and one per XMP, like the migration that re-read keywords for
their paths.

## In the filter

The filter language adds `has:gps` and `has!=gps`. The filter bar adds
a **GPS data** facet with two values, **Has GPS data** and **No GPS
data**. It is counted from the index like **Camera** and **Lens**, and
like **File type** its row is marked inert when every frame gives the
same answer. A single value held out is described as the opposite
value ("no GPS data" for **Has GPS data** held out) because the facet
has only two values.

The filter says GPS for coordinates so it cannot be mistaken for
Location, which the window uses for place names (Sublocation, City,
State/Province, Country) and which is planned as a group of filter
columns of its own. For the same reason `has:position` and
`has:location` are refused. The filter counts a position set by hand
as GPS data too. The filter description uses separate catalog strings
("has GPS data" and "no GPS data") rather than lowercasing the chip
labels in code, because some languages capitalize nouns. On the
command line, `--filter gps:paris` stays as a plain word search,
matching the text field, because the filter language uses `has:gps`.

## Left

- Nothing reads a folder's positions out of the index yet. That
  belongs to the follow-up map work.
- A frame has no row until its folder is indexed (or if the index
  could not open). Until then the chips do not count it and `has:gps`
  passes it, matching **Camera**, **Lens**, and **Style**.
- A place set in the window reaches the index row when its sidecar is
  next read into the index, as a rating does.

## Tests

- `greycard-library` index tests cover the full precedence order
  (sidecar over XMP over camera GPS, including no altitude clearing
  the camera's altitude, withholding, and reverting), XMP-only updates
  and removal without writing to `.gcd`, and upgrading a schema 45
  library without opening frame files.
- `greycard-library` filter tests cover `has:gps`, `has!=gps`,
  refusing `has:position` and `has:location`, and SQL generation.
- `greycard-ui` tests cover the GPS data facet's chips and
  descriptions, leaving `gps` tokens in the CLI text field, and an
  inert GPS data row not hiding the missing-EXIF note when narrowed
  counts land.
