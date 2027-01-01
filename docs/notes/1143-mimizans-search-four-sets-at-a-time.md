# §1143. Mimizan's search and factors, four sets at a time (2026-12-30)

Mimizan's search for the prior (§927) tries one prior after another. For
each it builds the 36x36 covariance of every set of bins it looks at,
factors it, and solves the set's windows against the factor. The bank's
factors (§935) are the same covariance and the same factoring. Both took
one set at a time, and both run on the CPU on the GPU path too.

They now take four sets of one row side by side. An entry of the matrix
is `[f64; 4]`, one double for each set, and every step of the arithmetic
is done on the four together (`set_matrix`, `cholesky_blocks`,
`evidence_row`). A row whose count of sets does not divide by four
repeats its last set to fill the last group, and the repeats are left
out of the sums. The search's starts, steps, and rounds are as they were.

**The bits.** Each set has the operations and the order it had alone,
and nothing is fused into a multiply-add, so the output is the same to
the bit. The tests keep the code of one set at a time as the reference
and compare bits: the search's rows in the base copy and in the AVX2
copy, on one to nine sets, and the factors with their powers and log
determinant. With the subtraction in `cholesky_blocks` changed to
`mul_add`, both tests fail.

**The AVX2 copy.** The base target's registers hold two doubles, AVX2's
four. The search's row runs through `CpuCopy` ([the
note](one-way-to-pick-an-avx2-copy.md)), which picks the AVX2 copy when
the processor has it. The bank's factors have the base copy only. In a
prototype on six cores, the GPU path without the AVX2 copy took 2.9% and
3.6% longer on the two raws below.

**Four, not eight.** Eight sets, also compiled for AVX2, made the search
4 to 8% faster on one core and 2 to 4% on four. On six cores eight was
not faster: the X-T5's search alone was slower in every round, and the
other rounds went both ways. On twelve cores one raw's search was about
15% slower.

**One version of the arithmetic.** The factors could have stayed at one
set, `[f64; 1]`, in the same generic code. That made them 5 to 7% slower
than before, so they take four as well.

## Measured

A Ryzen 9 5900X and a Radeon RX 7800 XT under Vulkan, on Windows 11. Two
40-megapixel raws, from an X-T5 and an X-H2. The medians of four rounds,
the program before and after in turns, with one round of the X-H2 on six
cores dropped for other load on the machine:

| | cores | X-T5 before | X-T5 after | X-H2 before | X-H2 after |
|---|---|---|---|---|---|
| Demosaic, GPU path | 4 | 2.18 s | 1.85 s | 2.56 s | 2.01 s |
| Demosaic, GPU path | 6 | 1.88 s | 1.66 s | 2.06 s | 1.77 s |
| Demosaic, GPU path | 12 | 1.69 s | 1.57 s | 1.81 s | 1.67 s |
| The search | 6 | 0.59 s | 0.44 s | 0.68 s | 0.46 s |
| The factors of 21 priors | 6 | 0.194 s | 0.141 s | 0.260 s | 0.185 s |

The CPU path shows no gain. On six cores the X-T5 frame went from 19.74
to 19.48 s, which is within the noise: the search and the factors are a
small part of it. The outputs' hashes were the same before and after on
every run.

Not measured: a processor without AVX2, ARM, and frames of another size.
