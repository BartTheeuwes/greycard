# §956. The decode kept on the shelf

A return to a frame whose base is on the shelf skipped the base's
making, but not the decode (#692). Every open decoded the raw file
before it asked the shelf, and the shelf kept only the base: the base
holds its frame by a `Weak`, and the worker's input was replaced. The
prefetch dropped its decode too, so a step onto a prefetched frame
decoded the file a second time.

**The decode now waits beside its base.** The shelf keeps the frame's
`Arc<RawFrame>` and its metadata with the base, and counts the samples
in the same budget: 2 bytes a sample, 89 MiB at 45 MP and 49 MiB at
24 MP. An open asks the shelf first, and takes the kept decode while
the file's path, its stat, and a hash of its ends match the ones its
base was shelved under.
The prefetch keeps its decode the same way, and its estimate and the
idle frame's room count it. A picture that is not a raw keeps no
decode.

On a Canon EOS R5 frame of 45 MP with the learned denoiser, a return
to a shelved frame took 182 ms instead of 512 ms, the median of 10
rounds at a 3072 MiB shelf. Without the learned denoiser, a step onto
a prefetched 45 MP frame took 343 ms instead of 704 ms. The numbers
come from the prototype `5c4167ae` on `95a50a8c`, before the hash
below, on an AMD Radeon RX 7800 XT under Vulkan; #692 has the runs.
The decode's bytes
come out of the budget: at 7680 MiB, 24 MP frames under the learned
denoiser came back from the shelf 8 times in 11 instead of 9.

**What the key trusts.** Before, the decode's own word on the frame
(`FrameId`: the body, the sensor's size, the orientation) was compared
with the shelved base's on every return. A kept decode's word is the
one it said when it was made, so something else has to say the bytes
are the same. On Unix the stat holds the change time and the inode,
which a rewrite in place moves even when it keeps the length and puts
the modification time back. On Windows the stat is the length and the
modification time alone.

So a kept decode is also held to a hash of the file: BLAKE3 over its
length, its first 64 KB, and its last 64 KB, read just before the
decode and again at each open (#692). The first block is where most
raws keep their tags: 215 of 216 raws from eight formats had the
orientation tag there, none further in than byte 610. The last block
is for a DNG whose first directory is written after its pixels, as
greycard's own are: a 96 by 64 DNG from `write_linear_dng` has the tag
260 bytes from its end, and a 92 MB one 296 bytes from its end.
`a_file_rewritten_with_its_time_put_back_is_decoded_again` writes that
tag in place and puts the time back; it fails with the hash left out,
and with the first block hashed alone.

What is not seen, where the stat has no change time: a rewrite that
keeps the length and the time and touches only bytes between the two
blocks. The one raw of the 216 outside the first block, a 48.6 MB DNG
from a MADV QJXJ01FJ, has its tag 807 KB from the end, in neither
block.
