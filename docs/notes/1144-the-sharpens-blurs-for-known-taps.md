# §1144. The sharpen's blurs for a known number of taps (2026-12-30)

The CPU sharpen's Richardson-Lucy iterations spend most of their time in
two small loops of `develop/sharpen.rs`: `blur_rows` and `blur_columns`,
the two passes of a Gaussian that each iteration runs twice. Both took
the kernel as a slice, so the compiler did not know how many taps to
add. In `blur_rows` it then worked one pixel at a time: a sum of floats
has a fixed order, and the only loop left to widen was the sum itself.

`kernel` makes five widths: 3, 5, 7, 9, and 13 taps. Each now has a
copy of the loops with the number known when it is compiled. The
compiler unrolls the taps and works several pixels at a time, each
pixel's taps still added in the same order; the machine code was read
for x86-64 alone. The output is the same to the bit, and there is no
`unsafe` and no check of the processor.

`blur_rows` keeps its loop as it was, inlined with a slice of fixed
length. `blur_columns` made one pass over the output row for each tap;
for the five widths, `blur_columns_of` makes one pass in all. A camera
merge's kernel can have other widths, up to 25 taps, and takes the old
loops.

## What it gives

The harness in `develop/timing.rs`, a release build at `ceda345c`
without the change and with it, on a Ryzen 9 5900X under Windows. The
capture rows are its `sharpen` op; the output sharpen and the single
widths were ops added for the measurement and not kept. Seven rounds,
the two builds alternating, one run each a round. Medians in
milliseconds, 12 threads on 6 cores:

| Sharpen | Frame | Before | After | |
|---|---|---|---|---|
| Capture | Sony A7 III, 24 MP | 607 | 455 | -25% |
| | Nikon D850, 45 MP | 1089 | 790 | -27% |
| Output, 3 taps | 3000x2000 | 151 | 109 | -28% |
| | 4128x2752 | 277 | 191 | -31% |

With 6 threads, one to a core, the four took 22 to 26% less. The output
rows are the frames reduced by a whole factor and sharpened at the
radius of an export's Standard, 0.55. The capture sharpen at a fixed
radius on the 24 MP frame, for each width:

| Taps | Before | After | |
|---|---|---|---|
| 3 | 603 | 434 | -28% |
| 5 | 623 | 461 | -26% |
| 7 | 679 | 490 | -28% |
| 9 | 743 | 524 | -29% |
| 13 | 887 | 613 | -31% |

The new build was the faster one in every round, and the digest of the
output was the same. No other processor was measured.

The capture sharpen gains where it runs on the CPU. An export to a
smaller size gains with a card too, since its output sharpen
(`greycard-render/src/export.rs`) always runs there.

`the_blurs_add_every_widths_taps_in_order` holds both passes to the
plain sum over the clamped taps, to the bit, for every odd width from
3 to 25.
