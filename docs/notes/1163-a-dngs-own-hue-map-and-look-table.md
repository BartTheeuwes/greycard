# §1163. A DNG's own hue map and look table (2026-12-31)

*2026-12-31*

Issue 1222. A phone's DNG can carry its maker's color as tables, a
`ProfileHueSatMap` per illuminant and a `ProfileLookTable`, beside the
matrices. §808 opens such a file with its own render, but read only its
tone: the gain table map, the curve, and the exposure. The color stayed
ours.

## What we did

- **Read.** The decode takes the two maps, the look table, and their
  encodings off IFD 0 into `DngTags::tables`, in the types a DCP's
  tables have (§122, §639). `Profile::from_frame` puts them on the
  file's own profile, each map beside the matrix of its illuminant,
  whichever order the file has them in (a Galaxy's first is D65).
- **Applied with the file's own render, and only with it.** `finish`
  takes the file's own profile where the edit asks for that render
  (`DevelopSettings::gain_table`) and names no profile in its place. The
  tables go through the stages a DCP's do (`MapStage`), in §808's order:
  the hue map, the gain table map, the look table. The stage is the
  CPU's in the window and the export alike, as it was.
- **Where the look table is read.** At the file's own exposure, as the
  gain table map is, not at our baseline. An exposure under zero is the
  exception: §808 renders it as a ramp in the tone curve, which comes
  after the table, so the table is read at zero stops.

A file with tables and no gain table map (a Pixel 4a's, or a camera's
DNG out of Adobe's converter) has no render of its own to put them on,
and develops as it did. So does an edit made before §808, and one with
the switch off. No new words, and nothing new in the edit.

## An untrusted file

rawler leaves out a tag whose bytes run past the file. The counts are
held to each other here, by the check a DCP's tables go through:
three dimensions, 1024 at most on an axis, as many entries as they
ask, each a finite number within the cap. A look table that fails is
left out alone. Two hue maps are one pair, blended by the light, so
where either fails both are left out: one alone would act at every
temperature. The log says which, and the file renders as it did
without it. A second map whose bytes run past the file is the one case
we cannot see: rawler drops the tag, and the file reads as one with a
single map.

## The pictures kept

An edit with the file's own render on, on a file with tables, moves.
It is before the masks' tap, so the DNG decode is `dng-decode-4` and
every DNG's thumbnails, previews, mask bases, and kept fills are made
again once, as at §962. Process 18 is not released yet, so it takes the
change in.

## Measured

The reference is rawler's render of the same tables
(`dng::profile_render`), which the develop matches within 2e-5 at a stop
up, at none, and at a stop down.

No openly licensed DNG with both the tables and a gain table map was at
hand. A Pixel 4a's (raw.pixls.us, CC0) has the tables, 90x30x1 for
each of two illuminants and 36x8x16, and no gain table map, so a copy was given a
map of gain one, which offers the render and moves no pixel by itself.
Against the file's embedded preview, by §808's measure, "hue+chroma" being
ΔE00 with our L* replaced by the preview's:

| | EV | ΔE00 | hue+chroma |
|---|---|---|---|
| without the tables | -0.75 | 8.67 | 5.52 |
| with them | -0.70 | 8.17 | 4.92 |

What is left there is mostly tone: the 4a's local tone mapping is not
in its file. Three files with no tables measure the same before and
after: an iPhone 12 Pro's (its own map, +0.06 EV and 2.41), and a
Pixel 4 XL's and a Pixel 6 Pro's with the same map of one.

## Left

- A Pixel 9's frames, whose 9 to 13 ΔE00 §808 measured, with their own
  gain table map: `a_phones_dng_opens_with_its_files_tone` measures a
  folder of them.
- The tables of a file with no render of its own, on the embedded
  route: a converted DNG's forward matrix is made for its hue map
  (issue 1229).
- `BaselineExposureOffset`, and a third illuminant's map
  (`ProfileHueSatMapData3`), are read by nothing.
