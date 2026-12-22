# §1008. The profiled denoise faster on the GPU

The profiled denoise's run on the GPU is about a fifth faster at its
defaults. Most of it is the means kernel (`means` in `greycard-gpu`'s
`denoise.wgsl`), and the rest is the plan, which measured the same
thing again on every run.

All of it was measured on Windows, in release builds, on an AMD Radeon
RX 9070 XT on Vulkan, the card §999 measured on. Unmeasured on Metal,
DX12, and integrated cards.

## Where the time was

A 40 MP run at the defaults (the hybrid: the means, then the wavelets)
took about 480 ms. Timed a part at a time, on the made-up frame of
`op_timing`:

| Part | Time |
|---|---|
| The means kernel | ~195 ms |
| The read back | ~78 ms |
| The wavelets | ~45 ms |
| The upload | ~38 ms |
| `Plan::new` | ~26 ms |
| The scan for the frame's peak | ~15 ms |
| The pyramid and the finish | ~8 ms |

Inside the means, taken out one at a time: the two patch sums and their
weights were ~75 ms; filling the map of differences was ~64 ms, though
taking out only its arithmetic saved nothing, so that time was the
loop's shape and not its work.

## The means kernel

**The 3x3 patch unrolled.** The automatic patch radius is always 1
(`nlm::auto_patch_radius`). `pair_weight` summed the patch in two loops
whose length is only known when the kernel runs, so they were not
unrolled. At radius 1 it now calls `pair_weight_3`, the same nine reads
and sums written out, the center's difference read once. A larger
patch keeps the loops. 195 ms to 144.

**The map filled in order.** §999 filled the map a column and a row a
thread, 16 apart, where it had divided each index by the map's side.
The map is 16 plus the offset plus the patch margin each way, about
22 by 22 at the default search, so the second pass along each axis
left more than half the threads idle: four passes for under two
passes' work. The map is now filled in its own order, 256 entries a
pass, which divides each index by the side again, three times a thread
at most. On this card that division costs less than the idle threads
did. 144 ms to 135.

The answer's last bits move: the compiler rounds the unrolled sums its
own way. The means are as near the CPU's reference as before, 2.15e-6
of the frame's largest value on the frame below, and the device tests
hold them to 1e-4.

**Measured** with `means_timed` in `greycard-gpu/tests/denoise.rs` on a
Fujifilm RAF, 6000x4000, at the default search: the median of nine runs
after a warm-up, upload and read back included.

| | Before | After |
|---|---|---|
| The means alone | 0.258 s | 0.222 s |

## The plan

`Plan::new` takes the hybrid's wavelet strengths from
`nlm::residual_band_ratios`, which measures what the means leave in
each band by running them over a field of unit noise 512 pixels square:
~26 ms, on every plan, on the CPU and the GPU alike. Its answer depends
on the means' settings alone, so the last eight answers are kept, keyed
on the channels, the patch radius, the scattering, the center weight,
the strength, and the search. A plan made again (every preview, and the
GPU's run) does not measure it again.

## Not done

- The workgroup's memory is the device's default 16 KB, and the means
  fill it: 12 KB of the tile in the stabilized space and 4 KB of map.
  A second map, to take one of the two barriers out of each pair, or a
  taller tile would need the device asked for 32 KB, which every op's
  device would then ask for.
- The read back and the upload are now about 115 ms of the 40 MP run.
  The wavelets' bands could read back while the next band runs, at the
  cost of another picture a band on the card.
