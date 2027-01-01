# §1150. A picture's focus is scored by its color (2026-12-30)

2026-12-28.

The focus score (§559) and the signature a burst is grouped by (§473)
read a frame as sRGB's 8-bit values. For a picture file those were the
decoded samples turned to 8 bits, whatever the file's profile said and
whether or not the samples were linear floats. A float TIFF, a JPEG XL
whose decoder hands over floats, and a HEIF whose space is named by code
points alone were judged on linear light read as sRGB's curve.

**What it did.** Five frames of 24 to 45 megapixels, each as an sRGB
JPEG and as a TIFF of linear floats. The two should score alike. The
score is 0 to 1, and two frames more than 8 levels apart by signature
are not one burst:

| Frame | sRGB JPEG | Floats, before | Signature, before | Floats, now |
| --- | --- | --- | --- | --- |
| a7 III, ISO 400 | 0.649 | 0.708 | 8.7 | 0.649 |
| X9, ISO 6400 | 0.485 | 0.462 | 9.0 | 0.485 |
| D850, ISO 64 | 0.618 | 0.607 | 11.9 | 0.618 |
| S1R II, ISO 3200 | 0.560 | 0.621 | 18.2 | 0.561 |
| RX1R, ISO 6400 | 0.504 | 0.473 | 20.6 | 0.503 |

The error has either sign, so frames changed places under the Focus
sort, and none of the five float files would join a burst with the same
frame's JPEG.

**What it does now.** `read_preview` takes a picture to sRGB through
`ToSrgb` by the file's profile, as its thumbnail is taken, and floats
are taken as linear. A file of 8 or 16 bits with no profile, or with
sRGB's, is read as it was, to the bit. A raw's preview is read as it was
too: it is taken as sRGB's.

**Memory.** Samples that are not sRGB's are now copied to RGB at their
own depth on the way, but for RGB floats, read where they are. The check
before the decode, `beside_rgb8`, has no such copy: a profiled 8-bit
JPEG holds 9 bytes a pixel now, and it counts 6.
`PictureDecoder::beside_srgb8` counts the copy. A HEIF's own check
counts it already.

**What is scored again.** A score kept has no version, so schema 45
clears the scores and looks of the formats that may decode to linear
floats: TIFF, JPEG XL, and HEIF. All of them go, though only some
change, since a row does not say what its file's samples are.

A JPEG and a PNG are never floats. Under a profile that is read and is
not sRGB's their scores move too. That takes in a grey file under a grey
profile (#1144), by how much was not measured. For three wide RGB ones,
on the same five frames, it is this much at the most:

| Profile | Score | Signature |
| --- | --- | --- |
| Display P3 | 0.0009 | 1.3 |
| Adobe RGB | 0.0081 | 2.4 |
| ProPhoto RGB | 0.0172 | 6.7 |

Those kept stay until the file changes. A burst of such files looked at
partly before and partly after can therefore split, of the three most
likely under ProPhoto RGB. Clearing them would decode every JPEG of
a library again, about a quarter of a second for 24 megapixels (single
runs on a busy machine), for the few under such a profile.

**Tests.** `a_picture_is_judged_by_its_color_not_its_coding` writes one
picture as an sRGB PNG, a TIFF of linear floats, and a 16-bit TIFF under
a gamma of 1.8, and holds the three within 0.002 of the score and one
level of the signature. `a_schema_44_library_scores_its_float_pictures_again`
is the step. `a_picture_is_counted_at_what_reading_it_holds` holds the
new count against the allocator.
