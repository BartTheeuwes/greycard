# §999. The non-local means faster on the CPU and the GPU

The denoise's non-local means are faster on both sides. On the CPU
(`develop::nlm`) they take 1.45 s on a 24 MP frame where they took
3.00 s. On the GPU (`means` in `greycard-gpu`'s `denoise.wgsl`) the
kernel's own time is about 0.13 s where it was about 0.17 s.

All of it was measured on one Nikon Z NEF (6048x4032), on Windows, in
release builds. The CPU is a Ryzen 5 5600X with 12 threads; the GPU is
an AMD Radeon RX 9070 XT on Vulkan. Neither side is measured on a Mac
yet.

## The CPU

The means were the largest op on the CPU by twice over: the dual
demosaic was next at 1.33 s and the sharpen at 0.66 s. Each figure
below is the median of five runs of the `nlm` op in
`develop/timing.rs`.

Only the first change moves the output, and only by the order of a sum.
The rest leave it the same to the bit, checked by the harness's digest
of the output after each one.

| Step | Median |
|---|---|
| Before | 3.00 s |
| The patch's window summed whole | 2.86 s |
| With the AVX2 copy below | 2.67 s |
| Each tile's input and sums as planes | 1.99 s |
| The 3x3 window summed in the weight's loop | 1.86 s |
| A new difference row and the window's slide in one pass | 1.45 s |

**Where the time was.** Taking out the two accumulation loops left
1.60 s of 2.67, so they were 40%. Taking out the weight polynomial
saved 0.2 s. The rest was the rows of differences and the box sums.

**The window summed whole.** The horizontal box sum ran along the row as
`run += vsum[x + span] - vsum[x]`: fewer additions, but one chain of
them, each waiting on the last, which no vector width shortens. Each
window is now summed whole, in a row pass a term. This is the one change
that moves the output: a running sum and a whole one round differently.
The tests hold the means to the reference at 1e-5, and they pass.

**Planes.** The frame interleaves its channels, so the difference rows
and the accumulation read three floats a pixel and add into a `[f32; 4]`
a pixel, a loop that goes a pixel at a time. Each tile now copies its
input, as far as an offset and a patch reach (about 150 KB at the
default search), into one plane a channel, and keeps its sums as four
planes. Each loop is a run of plain floats and vectorizes across
pixels. The operations on each value are the same ones in the same
order. `Window::at` checks in a debug build that every read is inside
the copy.

**Fewer passes.** At the automatic 3x3 patch the window's three terms
are summed inside the weight's own loop, so `hsum` is not written and
read back. A larger patch keeps the separate passes. The difference row
entering the vertical window is made in the same pass that slides the
window onto it, `vsum + (new - old)` as before.

**AVX2.** On x86-64 with AVX2, `accumulate` runs a copy of itself
compiled for AVX2 (`#[target_feature]`, picked at run time by
`is_x86_feature_detected!`): eight floats a step where the base target
takes four. §128 and §164 declined this as the engine's first x86
assumption. It is offered again because it changes nothing but the
width: Rust never fuses a multiply and an add on its own, so each lane
does the same operations in the same order, and the output is the same
to the bit with it or without it, measured. A machine without AVX2, and
every ARM Mac, runs the code it ran before. On its own, before the
planes, it was 7% slower (3.22 s); with them it is 12% of the means
(2.25 s without it, 1.99 s with it).

**What did not pay.** All three channels of a difference in one loop
instead of a pass a channel, and the accumulation's four streams in one
loop: no change past the runs' spread. The second is back to a pass a
stream.

## The GPU

The kernel now takes the search's offsets in pairs, `d` and `-d`, as
the CPU's means have since §551.

**The pair.** The pair `(q, q + d)` weighs the same whichever pixel is
the center, so the map of `-d`'s squared differences is `d`'s moved by
`d`, and the weight `-d` gives a pixel `p` is the one `d` gives `p - d`.
The kernel walked all 224 offsets of the default window one at a time:
a map of the tile's differences with its patch margin, a barrier, the
weights, a barrier. It now walks the 112 before the zero offset. Each
one's map covers the tile and the tile moved back by `d`, with their
patch margin, and each pixel reads both of its weights from it. That's
half the maps and half the barriers. The map grows from 576 floats to
1024, which holds the widest pair the halo allows (a side of 16, the
search, and twice the patch radius). `means_fit` counts the offset in
the side. The map is also filled a column and a row a thread, 16 apart,
where it divided each index by the map's side.

The sums run in a new order, so the answer's last bits move. It is as
near the CPU's reference as before, 4.23e-7 of the frame's largest
value on this frame, and the device tests hold it to 1e-4.

**Measured** with the new ignored test `means_timed` in
`greycard-gpu/tests/denoise.rs`. Each figure is the median of nine runs
after a warm-up, with the CPU under 7% and the GPU's busiest engine
under 0.5% just before each. A run covers the upload and the read back,
which don't change with the kernel, so the search radius of 1
(8 offsets) stands for that fixed cost:

| | Before | Paired |
|---|---|---|
| Default search (224 offsets) | 0.306 s | 0.268 s |
| Search 1 | 0.132 s | 0.141 s |
| The kernel's share, the difference | ~0.174 s | ~0.127 s |

About 27% of the kernel's time, 1.37 times as fast. At a search of 1
the paired kernel is 9 ms slower, which is either its larger map or
noise. Unmeasured on Metal, DX12, and integrated cards.

## What is left

- On the CPU, FMA would shorten the weight polynomial's chain, but it
  rounds differently, so a frame's means would differ between
  processors with it and without it. Not done. The wavelet chain's taps
  (§164) are the other place an AVX2 copy might pay; unmeasured.
- On the GPU, each pixel still sums its patch's 9 differences for each
  of its two weights, and a pixel and its partner in the tile both
  compute the weight they share. Weights made once over the region,
  with a third barrier, would remove that.
- On the GPU, the upload and read back are now more than half of a run,
  at about 0.13 s.
