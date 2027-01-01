# §1121. One camera, one name, and one lens (2026-12-29)

A Sony names itself `SONY` in a JPEG and the decoder names its raw
`Sony`, so the Library's Camera column listed the body twice (issue
225). A Canon was worse, "Canon EOS R6m2" beside "Canon EOS R6 Mark II",
and so were lenses: "RF50mm F1.2 L USM" in the JPEG's EXIF is "RF 50mm
F1.2L USM" in the decoder's table.

## Where the name is made

A row keeps the file's strings. We name at read time, in
`greycard_core::names`: `camera` and `lens` give the name shown,
`camera_key` and `lens_key` what two names are compared by. SQLite gets
the four as functions, each answer kept, since a library holds a few
hundred names over all its rows. The facets are counted by a `GROUP BY`
on the column as it was, and the spellings joined after it.

We considered cleaning the names as they are indexed. That would leave
every existing row wrong until its file was read again, and would lose
what the file said. Named at read time, an existing library is right at
its next start, with no migration and no file opened, and a decoder
update that names a body better needs nothing either.

## The rules

They undo spelling and never guess.

- **A camera** is looked up in the decoder's table by its letters and
  digits, under each make and model the table has for it, as the EXIF
  spells them and cleaned. The word "Mark" is left out of the lookup: an
  earlier decoder wrote "EOS R5 II". A body the table lacks keeps its
  own name, and only its case and spaces are folded. A body sold under a
  name a region (EOS 800D, Rebel T7i, Kiss X9i) keeps the one its files
  say: the table has each as a name of its own.
- **A lens** is compared by its words in order. "F2.8", "f/2.8", and a
  "1:2.8" after the millimeters are one word, "4.0" is "4", and brackets,
  bars, and hyphens go. Sigma's "| Art 019" and "A014" are the table's
  "| A".
- **The maker's name** before a lens is dropped only for a lens in the
  table whose name still tells its maker without it. "Samyang AF 14mm
  f/2.8 EF" and "AF 14mm f/2.8 EF" stay two: the table has a Rokinon of
  that name too.
- A key two entries of the table claim answers for neither.

Tests run every body and lens of the table through the rules, and check
that the only names to merge are respellings.

Two names of one lens stay two where only knowledge joins them: a
Tamron's "E 18-300mm F3.5-6.3 B061" and its "Di III-A VC VXD" name, an
Olympus lens as a Panasonic body abbreviates it ("OLYMPUS M.17mm F2.8"),
a lens named by its specification alone ("24-70mm f/2.8").

## Filters already saved

A chip matches by the key, so one saved as "SONY ILCE-7M4" finds the
raws too. `camera=` and `lens=` compare by it as well, and `camera:` and
`lens:` look in the file's own spelling and in the one shown. A filter
holding both spellings lights the one chip, and a press takes both off.
`make:` and `model:` ask for the file's own words, as before.

The Info card, the METADATA section, and `greycard library list` show
the same names. Sidecars, exports, and an export's name pattern keep the
file's.
