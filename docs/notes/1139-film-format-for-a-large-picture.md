# §1139. A film format picked for a large picture (2026-12-30)

A format for the film (§1122) fixed the soft panorama for whoever finds
the menu. Film now starts at a larger format by itself when it is first
switched on for a large picture.

**What we hold constant is the film under one pixel.** Grain, halation,
and scatter are microns on the film, so how soft Film is at 1:1 depends
only on that pitch: the format's long edge over the picture's. A frame of
24 megapixels has 5.8 µm at 35 mm and one of 60 has 3.7, and we take
those as sharp enough. The light scattered in the emulsion reaches five
or six, so the smaller the pitch, the more pixels it spreads over. The
pick is the smallest format that leaves a pixel at least 3.5 µm.

| Long edge, pixels | Format | Film under a pixel |
|---|---|---|
| up to 10000 | 35 mm | 3.5 µm and up |
| up to 16000 | 6 × 6 | 5.6 to 3.5 |
| up to 20000 | 6 × 7 | 4.4 to 3.5 |
| up to 24000 | 6 × 9 | 4.2 to 3.5 |
| up to 34285 | 4 × 5 | 5.0 to 3.5 |
| beyond | 8 × 10 | 7.1 and down |

The limits are worked out from the formats' long edges
(`greycard_engine::film::format_for`), not typed. The 244 megapixel
panorama, 21016 pixels wide, gets 6 × 9. A 100 megapixel medium format
raw, 11648 wide, gets 6 × 6. Past 70000 pixels no format holds 3.5 µm and
the largest has to do.

**The size is the develop's, before the crop.** The film's pitch is set
before the crop (§1122), so a crop does not change how sharp a pixel is,
and a pick by the cropped size would be wrong for it. Nor would it hold:
the crop can be opened again later. A turn swaps the sides and leaves the
longer one. A desqueeze stretches the picture after the film, so it does
not count.

**It is written once, with the stocks.** The first switch-on already
names the stocks in the edit, and the format goes in with them, in the
same history step, which says so: "Film on, Film format 120 (6 × 9)". Undo
takes it all back. After that the edit has its film, and a format left
out means 35 mm, as level 45 has it. So every edit made before this
prints as it did, switched off and on included, and 35 mm picked by hand
on a panorama stays. No new field and no new level.

**A preset, a paste, and a sync.** One that names a format lays it. One
that names none, onto a picture with no film yet, takes the format that
picture's size picks, so a film made on single frames goes onto their
panorama without going soft. A picture that has a film, on or off, keeps
its format under the new stocks, as the switch keeps it: 35 mm there may
have been picked by hand, and nothing in the file says it was not.

A file leaves 35 mm out, so a film at 35 mm always reads as naming none.
Two things follow. 35 mm picked by hand on one panorama does not carry to
another with no film, and has to be picked there. And a film at 35 mm no
longer takes a picture at a larger format back to 35 mm, as it did when
the film was laid whole. The window, `--preset`, an import, and
`greycard presets --apply` all do this.

The size comes from the open or the raw's header, never from a decode for
this alone. Merges are DNGs and count as raws. A file that will not say
its size gets 35 mm.

**What does not pick.** The default preset for new edits is laid on one
start shared by every raw, before any file is asked its size. A film in it
is 35 mm at every size, as it was.
