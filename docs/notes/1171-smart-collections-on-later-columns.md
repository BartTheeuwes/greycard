# §1171. Smart collections on columns an older build lacks (2026-12-31)

A smart collection keeps its filter's columns by field name (§304), and
a build that does not know a name drops the pick. §1157 added the
**GPS data** column, and a smart collection on it was still written at
version 1, or 3 with a pick held out. 0.15.0 reads both, so it would
open the collection without the pick and list frames the filter leaves
out.

**Version 4.** A smart collection with a pick on GPS data, on or held
out, is written at version 4, which an older build leaves alone. Every
other smart collection keeps the version it had: 1, or 3 with a pick
held out.

**Unknown columns.** From this build on, a smart collection whose
filter has a pick on a column the build does not know is skipped and
logged. This applies to the files in the library's folder and to the
copies carried beside the frames (§493). Without this check, every new
column would need a new version. With it, a later column is written at
version 4 too. Builds before this one skip the version, and this build
and later ones skip a column name they do not know.
`Facet::in_first_shapes` lists the eight columns 0.15.0 has, so a new
column gets version 4 without a change to that list.

**Not covered.**

- A smart collection on GPS data saved by a build between §1157 and
  this one keeps version 1 or 3 until it is saved again. No release
  wrote one.
- Saved filters and the last session's filter have no version, so an
  older build still drops a pick it does not know from them.
- `has:gps` typed in the text field is not a column's pick. An older
  build reports the term as an error and searches for it as a word, so
  the collection lists fewer frames there, not more.
- `Store::save` does not check the file it writes a smart collection
  over. It can replace one this build skipped, when an older carried
  copy of the same collection is taken in, or one a later build wrote
  since the folder was read. That was so before this change.
