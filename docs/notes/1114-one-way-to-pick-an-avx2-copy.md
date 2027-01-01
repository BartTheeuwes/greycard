# §1114. One way to pick an AVX2 copy (2026-12-28)

The non-local means' `accumulate` and the wavelets' `tap` each have an
AVX2 copy, picked when the program runs (§1035). Each carried its own
check of the processor, its own `unsafe` call, and its own function
compiled for AVX2. Issue 929 asked for one helper, and both loops now
use it: `CpuCopy` in `develop/cpu.rs`.

**What it is.** A small `Copy` value that names a compiled copy, the
base one or the AVX2 one. `CpuCopy::best()` asks the processor, and
`run` takes a closure and runs it compiled for that copy. The AVX2 value
exists only where the processor has AVX2, so the one `unsafe` call is in
the helper and the loops have none. The tests take a copy as a value,
and compare the two without `unsafe` or a `cfg` of their own.

On ARM the helper has only the base copy. NEON is part of the base
target there, so the base copy may already use it.

**What it cannot check.** The closure, and every function of ours
that its hot loops call, must be `#[inline(always)]`. One left out of
line is compiled for the base target only, and the AVX2 copy calls that.
The bits stay right and the speed is lost, so no test tells. The
helper's comment says so. A new loop needs each copy timed, and its
assembly read for calls to functions of ours.

**The bits.** The same to the bit, by the two tests that compare the
copies and by the outputs' hashes before and after.

**The assembly.** In a release build with Rust 1.101.0, the functions
compiled for AVX2 are the same before and after, with the same counts of
instructions and the same calls. The closure cost no inlining.

## Measured

A Ryzen 9 5900X on Windows 11, each op alone on the CPU, the program
before and after in turns. "Again" is a second copy of the program from
before, which shows the noise. Medians:

| | threads | before | after | change | again |
|---|---|---|---|---|---|
| Means, A7 III | 4 | 1732 ms | 1714 ms | -1.0% | -0.1% |
| Means, A7 III | 6 | 1217 ms | 1214 ms | -0.3% | +0.6% |
| Means, A7 III | 12 | 1214 ms | 1200 ms | -1.2% | -1.4% |
| Means, D850 | 6 | 2370 ms | 2332 ms | -1.6% | -0.6% |
| Wavelets, A7 III | 4 | 1667 ms | 1688 ms | +1.2% | +0.7% |
| Wavelets, A7 III | 6 | 1232 ms | 1248 ms | +1.2% | -1.1% |
| Wavelets, A7 III | 12 | 1124 ms | 1133 ms | +0.8% | +0.1% |
| Wavelets, D850 | 6 | 2409 ms | 2395 ms | -0.6% | -0.5% |

Ten rounds for the A7 III at 4 and 6 threads, five for the rest. Those
two were measured twice: the first time another build ran beside some of
the runs, and at 4 threads one program differed from its own copy by up
to 48% in a round. The table has the second time.

The changes are the size of the noise. A cost of about 1% in the
wavelets is not ruled out by the times, but the assembly shows no cause
for one.

Not measured: a processor without AVX2, and ARM.
