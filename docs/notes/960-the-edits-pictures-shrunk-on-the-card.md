# §960. The edit's pictures shrunk on the card

A save of the open frame makes its edit's pictures (the 2048 and the
made sizes) from the texture the viewport shows. The picture is wanted
a whole factor smaller, at least 2048 on its long edge, but
`read_back_reduced` read the whole texture back, a band of rows at a
time, and averaged each band on the CPU. On a 40 MP X-T5 frame that is
5152 by 7728 texels of four half floats, 318 MB over the bus, for a
reduced picture of 1717 by 2576 in full floats, 53 MB. The read back
runs on the worker's thread, so a slider taken up while it runs waits
for it.

## Shrunk before the read back

`Context::read_viewport_shrunk` in greycard-gpu averages the texture by
the factor on the card (`shrink.wgsl`, a thread an output pixel) into a
picture in full floats, and reads that back with the banded read the
other ops use (§831). Each output pixel is the mean of a whole block,
added row by row as `greycard_render::reduce::reduce_halves` adds them,
and the texels past the last whole block are left out as it leaves
them. The CPU's path stays, as `read_back_reduced_on_cpu`: it is the
reference the card's is tested against, at sides the factor does not
divide, and it is the fallback when the card cannot shrink (no room for
the reduced picture, a pipeline it will not build). A lost device is
not retried on it.

Measured with the ignored `the_edit_s_pictures_of_the_samples` on two
X-T5 frames, factor 3, best of three, nothing else running:

| frame | whole, reduced on the CPU | shrunk on the card |
|---|---|---|
| XT501742 | 728 ms | 91 ms |
| XT501748 | 625 ms | 74 ms |

The test's own device read back slower than the editor's log shows for
the same frame (168 ms); the ratio, about eight, is the bytes'.

## Not done: encoding in parallel

The keeping's "kept" time (about 120 ms) is almost all JPEG encoding,
not the cache's writes. Encoding the five pictures side by side gained
nothing (119 ms against 118, 122 against 135): the 2048 is nearly all
of it, and the `image` crate's encoder is scalar. A faster encoder is
what would shorten it.
