# §1023. The phase refinement's score on the fit's own planes (2026-12-22)

A focus stack refines each frame's registration by the phase of small
patches (`Refine::Phase`), and scores the frame again where the
refinement put it, so that the residual a stack gates on is the
placing's. `fit_from` did that through `scored_at`, which took the log
of both full planes, brought them down to the finest level the fit
descends to, standardized them, and scored. The fit had built those
planes a moment before: the same log, the same downsampling, the same
moments. Now the fit hands back its finest level's standardized planes
with its answer, and the refined transform is scored on them, by the
same `residual_of` the fit scores its own answer with. `scored_at` is
gone.

The ignored `timing_of_a_stack_at_twenty_four_megapixels` stacks 10
synthetic frames of 8192x5464. On a Ryzen 9 5900X under Windows 11,
rustc 1.100.1, with the process held to a set of cores, the median of 5
runs each, the two builds alternating:

| Cores / threads | Before | After |
| --- | --- | --- |
| 4 / 8 | 49.09 s | 46.39 s |
| 6 / 12 | 40.55 s | 37.55 s |
| 12 / 24 | 32.74 s | 30.53 s |

Ten frames of 6000x4000 took 0.7 to 1.1 s less. Timers put in for the
measurement and taken out again had `scored_at` at 2.3 to 3.4 s of the
ten 45 MP frames, and the score alone at 0.3 to 0.9 s of it.

The output's bits do not change. 252 fits through the old path and the
new gave the same transform, residual, overlap, levels, iterations,
and convergence: three sizes, shifts, an affine move, a Gaussian blur
and a ramp of defocus, six sets of options, and two starting
transforms. A digest of three whole stacks was the same before and
after, at 8 and at 24 threads. Neither was kept as a test.

The two planes are held through the phase refinement: 360 MB at 45 MP.
`scored_at` held up to three planes of that size, so by the code the
most the registration holds does not rise. That was not measured.
