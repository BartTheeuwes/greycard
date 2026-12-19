# §973. Keyword paths in XMP and exports (2026-12-19)

Issue 505: keywords with levels, `Places/Scotland/Skye`, as Lightroom,
digiKam, and darktable keep them. Before this, we read only a packet's
flat list (`dc:subject`) and wrote only that. A Lightroom file's
hierarchy reached us as loose leaves, and our next write deleted
`lr:hierarchicalSubject` from the file.

## A path in the meta

A keyword stays one string; a `/` separates its levels. Only what is
typed into one of our fields is split there (`meta::keyword`): spaces
around a level and empty levels are dropped, so `Places / Skye/` is
`Places/Skye`. A typed `\/` is a slash within a level and `\\` a
backslash. A word from a file is one level whatever it holds
(`meta::literal`), so `AC/DC`, `f/2.8`, and a URL stay words, kept
escaped as `AC\/DC`. Chips, notices, and the filter's chips show the
word with its escapes read. Two keywords differing only in case are
one, under Unicode's lower case. The filter's `keyword=` finds a
parent's frames by its paths, and the completions offer a path by any
of its levels.

## What is read and written

We write three properties and keep them in step:

- `dc:subject` gets the flat words: every level of every keyword,
  parents included, as Lightroom exports them, each once.
- `lr:hierarchicalSubject` gets every keyword with its levels joined
  by `|`, written only when some keyword has a parent or a slash of its
  own, so a list of plain words is written as it always was. Plain
  words go in too, so the list reads back whole and in order.
- `digiKam:TagsList` (levels joined by `/`) is rewritten where the
  file has one and never added.

Reading takes the paths first (Lightroom's and darktable's `|`,
digiKam's `/`), then the flat words that are not a level of a path.
A path whose leaf `dc:subject` lacks means one of two things, and the
packet's last writer decides. Adobe's toolkit leaves out a keyword
whose Include on Export is off, so there the path stands and is
written back outside the flat list. Every other writer puts every leaf
in `dc:subject`, so there the missing leaf is one a flat-only tool
removed, and the stale path does not bring it back. Other tools' own
tags (darktable's, digiKam's internal ones) are neither read nor lost.
An unchanged list leaves the file's three properties byte for byte, so
a Lightroom sidecar whose `dc:subject` holds the leaf alone is not
ours to tidy. Exports write the same flat words and paths.

## Schema 38

Rows holding keywords, rows with an XMP beside them and no `.gcd`,
and rows whose embedded words name keywords are read again once, since
a build before held the leaves where the file has paths. One miss is
accepted: an embedded packet with paths and no `dc:subject` (only
`lr:hierarchicalSubject` or only `digiKam:TagsList`) was read as no
keywords then and is not read again by the step. Adobe's tools always
write `dc:subject` and digiKam writes both, so we expect none; a
re-index reads one.

## No edit level

The `.gcd` keeps a keyword as the same string it always was. An older
build reads `Places/Skye` as one word, keeps it verbatim, and writes it
back unchanged, so nothing is lost on a round trip and no level is
raised. The gap is cosmetic: an older build shows an escaped word as
`AC\/DC`, backslash and all, and writes it so to the flat list.
