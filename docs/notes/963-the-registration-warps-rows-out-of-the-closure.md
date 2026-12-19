# §963. The registration warp's rows out of the closure

§165 found where the lens correction's rows lost time. Rayon hands a
`par_chunks_mut(..).enumerate()` closure its row from memory, so after
every write through the row the compiler reads again what the closure
captured. The backlog named the warps in `register.rs` as the next
place to look.

`warp_interleaved` wrote its rows that way. Its closure read the
source, its size, the transform, the edge, and the kernel through its
captures. Each row is now `warp_row`, `#[inline(never)]`, with all of
them as arguments, as `resample_row` is in the lens correction. The
arithmetic of a row is the same lines.

The ignored `a_45_mp_warp` warps an 8256x5504 frame of three channels
by a similarity. At 4 threads on a Ryzen 9 5900X under Windows 11,
rustc 1.100.1, Lanczos-3 took 1.06 s instead of 1.23 s: the median of
7 runs each, the two builds alternating. Bilinear stayed at 0.18 s,
within the test's 10 ms. Cubic is not timed there. A focus stack warps
each frame with Lanczos-3, so a stack of 45 MP frames saves about
0.17 s a frame at 4 threads. A bracket merge warps with its recipe's
kernel.

The output's bits do not change. A digest of the bits of 144 warps was
the same before and after the change: 1, 3, and 4 channels, four
transforms, the three kernels, and the three edges. The digest was not
kept as a test, since the row's code did not change. We did not read
the assembly: the cause is §165's, and only the time is measured here.
