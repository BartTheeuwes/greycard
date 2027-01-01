# §1153. A TIFF is probed from its directories (2026-12-29)

The index read a TIFF whole twice, for its EXIF and again for its size
and orientation, since its directories can be anywhere in it. Over a
share each file has 20 s to answer (`READ_LIMIT`), and a layered TIFF
of a GB on Wi-Fi does not make that. The pass took the share for gone,
stopped, tried the file once more, and gave it up, with every folder
after it waiting.

`tiff_pieces` reads the directories and their values into a buffer of
zeros the file's length, with the walk a DNG's preview already uses
(`sparse::fetch_tiff`), and the same readers as before parse that. A
TIFF whose walk leaves something out is still read whole, and a read
that fails is an error, not a TIFF that says nothing.

The buffer is the file's length and is let go at once, not pooled: kept
for the pool's 30 s, it was held beside the decode that came next.

Photoshop keeps its layers in one tag (ImageSourceData, 0x935c), most
of the file in the TIFFs that showed this. The walk now passes it over
as it does the other bulk tags. Reading the directories through a plain
file reader instead would not have helped: rawler reads every value a
directory points at, the layers with them.

On 14 layered TIFFs of 0.5 to 1.4 GB the two reads took 0.4 to 0.8 MB
together, where they took twice the file. The parse still copies the
layers' zeros in memory, as it copied the layers before.
