# §1174. Lossless JPEG XL by the encoder's fast entry (2027-01-01)

jixel has two lossless encoders. `EncodeConfig::with_lossless`, which
§1053 took, chooses a color transform by the picture and holds about 12
times the pixels. `encode_fast_lossless_u16` always takes the same one
and holds less. Quality 100 now goes through the second in sRGB, Display
P3, and Rec.2020.

**What it gives and costs.** The samples are the same to the bit. On
five developed frames of 24 to 45 MP the files are 4 to 7% larger, still
about 0.6 of the 16-bit TIFF. The export's encode went from 733 to 114
ms at 24 MP and from 1,350 to 190 ms at 45 MP (Ryzen 9 5900X, 24
threads). The encoder holds at most 5.2 times the pixels, so the
writer's reckoning counts 6 for it in place of 13. A set then has room
more often for a frame to be written beside the next one's develop.

**Spaces with a profile stay where they were.** The fast entry can carry
a profile, but writes it into a buffer sized for the header without one
(jixel 0.5.17, and 0.6.0 is the same there). In Adobe RGB, ProPhoto RGB,
and Gray Gamma 2.2, a picture of 0.5 or 2 megapixels panicked and one of
5 did not, and a profile from a file may be of any size. When jixel
makes room for it, `is_fast_lossless` is the line to change.

**We write the boxes when there is no metadata.** 16-bit lossless is
past level 5, which is what a reader takes a file without a level box
for. `with_lossless` always says level 10. The fast entry says it only
in the boxes it puts around EXIF or XMP, so without either we put them
there.

**A black and white picture** is written as three equal channels in its
own space. The other encoder turned one into a single grey channel under
the sRGB curve. The new files are 3 to 5% larger.
