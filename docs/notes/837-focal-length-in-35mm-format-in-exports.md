# §837. FocalLengthIn35mmFormat in exports

An exported JPEG, PNG, WebP, or TIFF carries the source's exposure
tags through `rawler`'s `RawMetadata::write_exif_tags`, which omits
`FocalLengthIn35mmFormat` (`0xA405`). Without it, viewers such as
iOS Photos show only the physical focal length and drop the 35 mm
equivalent.

## What we read and write

`greycard_core::decode::focal_length_35mm` reads `0xA405` from the
source file's EXIF IFD using `style`'s bounded reader—for TIFF-based
raws and TIFFs, JPEGs, PNGs (via the `eXIf` chunk, where it comes
before the picture data), Fujifilm RAFs (via the embedded JPEG), and
Canon CR3s (via `CMT2`). Values of `0` (meaning unknown in EXIF) are
treated as absent.

Export paths (`greycard-engine` and `greycard-cli`'s `develop`) pass
the value through `Origin` and `Provenance` to `exif::fill`, which
writes `ExifTag::FocalLengthIn35mmFormat`. The source's value is
copied as shot, even when the exported picture is cropped, matching
how `FocalLength` is carried.
