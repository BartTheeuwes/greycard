# Fuzzing

libFuzzer targets, through cargo-fuzz, over the text (and a few
binary formats) greycard reads from files it did not write. Each target asserts
more than "never panics": whatever a reader accepts writes as JSON (or
XMP, or filter text) and reads back the same, so a value the editor
can read but not write again, such as a float that is not finite, is a
crash.

| Target               | Reads                                                        |
|----------------------|--------------------------------------------------------------|
| `sidecar_json`       | an edit sidecar, `.gcd`                                      |
| `join_json`          | two sidecars of one frame, a NUL between them, joined        |
| `edit_json`          | one edit, migrated from its schema                           |
| `preset_json`        | a preset, `.gcp`, and the edit it makes                      |
| `lightroom_xmp`      | a Lightroom preset or XMP sidecar, through the mapper        |
| `lightroom_template` | an older Lightroom preset, `.lrtemplate`, through the mapper |
| `lightroom_table`    | a catalog's develop settings table, its curves, and crop     |
| `pp3`                | a RawTherapee profile                                        |
| `xmp_meta`           | the rating, flag, label, keywords, text, and GPS of an XMP   |
| `gpx`                | a GPX track, its segments in time order                      |
| `filter`             | the filter language, printed back and parsed again           |
| `dng_opcodes`        | a DNG's opcode list, its gain maps applied to a buffer       |
| `dcp`                | a DCP camera profile, its map and look table on pixels       |
| `focus_point`        | a raw's head to its focus point, every maker read            |
| `canon_modes`        | a Canon maker note to its capture modes and own white presets |
| `camera_rating`      | a raw's head to the rating its camera wrote, and its stars   |
| `maker_note_lens`    | a Panasonic's or an Olympus's maker note to its lens's name  |
| `camera_frame`       | a raw's head to its camera frame: an ORF's, a DNG's mask     |
| `dng_shape`          | a DNG's tags to its raw image's size, the read held to a cap |
| `dng_preview_pieces` | a DNG's preview from its pieces, matched to the whole file's |
| `half_copy`          | a raw's bytes to whether it looks half-copied, never a panic |
| `picture_head`       | a picture's head, a HEIF's boxes among them, as a listing does |
| `tiff_budget`        | a TIFF's directories, judged before anything reads them      |
| `xml`                | an XML text, its attributes and namespaces counted, then parsed |
| `lut`                | a look table: a `.cube`, or a HaldCLUT's PNG                 |
| `icc`                | an ICC profile a picture embeds                              |
| `camera_style`       | a raw's head to the style its camera was set to              |
| `carried_set`        | a set or a stack as a folder carries it, written and reread  |
| `jxl_picture`        | a JPEG XL opened as a picture, its samples finite            |

The seeds in `corpus/<target>/seed-*` are taken from the crates' own
tests and fixtures (`canon_modes`'s notes by the core's ignored
`write_mode_seeds` and `write_white_seeds`, with `GREYCARD_MODES_SEEDS`
naming the folder).
What a run adds to a corpus is ignored by git.
`tiff_budget`, `icc`, and `camera_style` have none yet.
`picture_head` has none committed: its seeds (a JPEG and its EXIF for
each maker whose note names a lens) are built by the core's ignored
`write_picture_head_seeds`, with `GREYCARD_PICTURE_SEEDS` naming the
folder, `corpus/picture_head` to run from them.
`camera_frame` has none committed: its seeds (a tiled mask and a
striped one with a packet crop) are built by the core's ignored
`write_camera_frame_seeds`, with `GREYCARD_FRAME_SEEDS` naming the
folder, `corpus/camera_frame` to run from them.
`dng_preview_pieces`'s seeds are small hand-built DNGs, written by the
core's ignored `write_dng_preview_seeds` with `GREYCARD_PREVIEW_SEEDS`
naming the folder; it writes larger `probe-*` files beside them, of
bulk values the walk leaves out, which are not committed.
`dcp` has none: a camera profile is not ours to commit, so the target
lays each input over a small profile it builds itself
(`greycard_core::testing::dcp`). Without cargo-fuzz, the same checks
run over mutated copies of that profile as an ignored test:

```sh
GREYCARD_DCP_FUZZ_SECS=600 cargo test -p greycard-core --lib mutated_profiles -- --ignored
```

`GREYCARD_DCP_CORPUS` adds a folder of profiles to start from, and
`GREYCARD_DCP_ARTIFACTS` is where a failing input is written.

`join_json`'s checks (`greycard_edit::sync::join_check`) run in the edit
crate's tests too, over pairs made by hand and a few hundred mutated
ones; `GREYCARD_JOIN_SWEEP` sets how many:

```sh
GREYCARD_JOIN_SWEEP=20000 cargo test -p greycard-edit --lib mutated_copies
```

## Running

cargo-fuzz needs a nightly toolchain. CI pins one by date, and
cargo-fuzz's version, in `.github/workflows/fuzz.yml`; use the same:

```sh
rustup toolchain install nightly-2026-10-01 --profile minimal
cargo install cargo-fuzz --locked --version 0.13.2
```

From the repository's root, a target for a minute:

```sh
cargo +nightly-2026-10-01 fuzz run -s none filter -- -max_total_time=60
```

`-s none` builds without the address sanitizer. The code under test
is safe Rust, so the sanitizer would find little a panic does not,
it slows every run, and it reserves terabytes of address space, which
`ulimit -v` refuses. Debug assertions and overflow checks stay on.
`cargo fuzz list` names the targets.

## A crash

libFuzzer stops at the first failure and writes the input to
`fuzz/artifacts/<target>/crash-<hash>`. Run it alone to see the
panic, and make it as small as it goes:

```sh
cargo +nightly-2026-10-01 fuzz run -s none <target> fuzz/artifacts/<target>/crash-<hash>
cargo +nightly-2026-10-01 fuzz tmin -s none <target> fuzz/artifacts/<target>/crash-<hash>
```

Then put the minimized input, inline, into a unit test in the crate
whose reader took it, named for what it found, beside the reader's
other tests; fix the reader; and run the target over the artifact
again to see it pass. A small input worth keeping as a seed goes in
the corpus as `found-<what>`. The artifacts themselves are never
committed.
