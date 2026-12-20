# §978. The shelf without the learned pair

A frame left behind under the learned denoiser took three pictures to
the shelf: the pair and the base blended from it (#695). At 45 MP that
is 1,540 MiB, just over half of the 3 GiB a 16 GB machine's shelf has,
so the shelf there held one such frame. The pair was kept so that a
move of the strength after the return was a blend, and not the pair
made again.

**The pair now stays behind.** `Kept::shelve` keeps the base and the
patched picture, and a 45 MP frame under the learned denoiser takes
515 MiB. The decode kept beside the base is 89 MiB more, before and
after: 1,629 MiB then, 604 MiB now. A base blended at an end of the
strength was one of the pair already, and is still one picture.
Nothing else reads the pair of a frame on the shelf: the return's
develop starts from the base, as it did.

**What it costs** is the first move of the strength after a return.
Its walk finds no pair, starts from the decode, and makes the pair
again: the prepare, the CA, the denoiser's answer, the plain demosaic,
and the move into the working space. That walk keeps the pair, so the
moves after it are blends again.

Timed on a Canon EOS R5 frame of 45 MP under the Balanced tier, from
the move to the frame that shows its develop, the median of 4 rounds
with the lowest and the highest, on an AMD Radeon RX 7800 XT under
Vulkan, on `e358ce2e`:

| The denoiser's answer | With the pair on the shelf | Without it |
| --- | --- | --- |
| in the disk cache | 262 ms (254 to 268) | 1,118 ms (1,104 to 1,123) |
| no disk cache | 258 ms (251 to 259) | 10.5 s (10.5 to 10.6) |

The second move after the return had a median of 255 to 257 ms in all
four. With the answer on disk the first move spends 0.18 to 0.19 s
reading it, and the rest on the stages around it. With no disk cache
the network runs again, about 9.6 s of the 10.5 on WebGPU.

**When the answer is not on disk.** The cache keeps 8 GiB of answers,
the least recently read going first, and a read counts. The answer for
this frame is 88 MiB, so about 90 of them fit. The answer of a frame
on the shelf was written or read at its last open, a few frames back,
so it is not one the budget lets go. It is missing where the worker
has no cache (the folder could not be had, or the write failed) or
where the files were removed under the editor. The "no disk cache" row
was made that way, by a local patch that runs the worker without one.

**The pair made again is the cache's.** After a return, the first
move of the strength reads the denoiser's answer from the disk cache,
whose 16-bit store rounds it, where the pair kept before was the fresh
answer. So the picture after that move can differ from the one before
this change by up to 6 levels of 255 in the shadows: the same gap a
frame opened again later already has. The returned base itself is the
same bits.

Not measured: a held drag of the strength slider, a 24 MP frame, the
other tiers, and a machine whose network runs on the CPU.
