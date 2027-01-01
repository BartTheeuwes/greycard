# §1115. A grey profile is read (2026-12-28)

2026-12-28. Issue 1137.

greycard wrote a grey export under a grey profile (§751) and read the
file back as if under sRGB's curve. The file was right and the picture
on screen was not: under gamma 2.2 a tone of 5.1 of 255 opened as 13.5,
12.8 as 20.6, and 25.5 as 31.4, in every format that carries the
profile. The same held for a grey scan or another program's grey file.

**What is read.** An ICC profile whose data is grey and whose
connection space is XYZ: its one curve, `kTRC`, by the reader a matrix
profile's curves go through. The curve is put on the three equal
channels the decode makes, over sRGB's primaries and D65. Any primaries
would do, since equal channels are neutral under all of them. The white
stays the one these files had, so Temperature starts where it did.

**One place.** `transform_of` is where the decode, a thumbnail, and
the Loupe learn a file's curves, so all three agree. A JPEG XL whose
floats are in the file's own values takes the curve in its own reader,
and takes the same one. §1053 says a grey PNG's profile is not read;
it is now.

**Both ways.** Gamma 2.2 opened too light. Adobe's Dot Gain 20% opened
too dark: a sample of 102 of 255 is 124.6 under it, and was shown as 102.

**Edit in stays sRGB in color** when a grey space is chosen. §751 gave
our reader as the reason, which no longer holds. The toning does: one
grey channel would drop it before the other program has the picture.

**What is not read.** A grey profile to Lab: its curve goes to
lightness, not to light. It is taken as sRGB, as any profile we cannot
read is, and the picture's space says so.

**What is made again.** Pictures already in a library with a grey
profile develop differently, which is what §751 held this back for. The
old picture was wrong, so none of it is kept:

- Thumbnails and previews of picture files, by `PICTURE_STEP` 2. While
  a file is out of reach, the one kept under step 1, or from before the
  steps, stands in.
- Pictures of an edit, fills, and mask bases on picture files, by
  `PICTURE_DECODE` in the key, as a DNG's are by `DNG_DECODE`. Those of
  every picture file are made again once, though only the ones with a
  grey profile change: the key is made from the name, without a read of
  the file. No raw's key moves.

An edit made by eye on such a picture was made on the lighter shadows,
and now shows them darker. It is part of process 18, which has not been
in a release.

**Tests.** `an_export_opens_with_its_tones` writes six greys from 0.02
to 0.8 in every space and in JPEG, PNG, both TIFFs, and JPEG XL, and
opens each: within one level of 255.
