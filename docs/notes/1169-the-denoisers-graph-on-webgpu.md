# §1169. The denoiser's graph on WebGPU (2026-12-31)

A Radeon RX 9070 XT on Windows (WebGPU on D3D12) took 14.2 s for the
best tier on a 40 MP X-Trans frame, and 7.1 s on a 24 MP Bayer one,
where an RTX 5070 Ti was measured at 2.9 s for a 24 MP frame (§508's
backlog line). We looked for where the time went, and took out what was
not arithmetic. The answers are the same, byte for byte.

## Where it went

ONNX Runtime's profile of one 1200-sample tile of `xtrans-best`: 255 ms
a run, of which the shaders are 183. In the rest the GPU waits on the
CPU, and the CPU is in the operators that make a large tensor,
10 to 20 ms each, whatever they compute. The provider keeps freed
buffers for the next run in buckets by size, and lets the largest go: a
tile of 624 samples, whose largest tensor is 156 MB, ran the same with
every buffer kept, and one of 720, at 207 MB, ran in 64 ms rather than
90. The network's last layers hold 96 planes at full resolution, 553 MB
at the default tile, so each is allocated and cleared by the driver
again in every tile.

Of the shaders, the last convolution took 24 ms for little arithmetic:
three planes out, where the provider's quick shader is for multiples of
four.

## What changed

`graph.rs` makes the graph over as WebGPU opens the file, so the pinned
files stay as they are and no new ones are published. Its header has
the three changes: the leaky ReLU before the pixel shuffle, the mosaic
joined through a convolution that copies it, and a fourth plane of
zeros. Each is exact. It knows the denoisers by how their graphs end
and leaves any other model alone. A Bayer one is made over only on an AMD
card (see "On an NVIDIA card"). If what it made fails to build or to
run its warm-up, the file is opened as before, still on WebGPU.

The tile is fitted to the frame (`Tiling::fitted`). Every tile is run
whole, so a frame just over a whole number of them paid for a row that
was mostly mirrored. It is only made smaller, for the card's memory,
only where that saves a twentieth of the work, and the margin stays.
Core ML and the NPU, whose sessions take one shape, keep theirs.

A tile's samples are put into the stabilized space and back on every
core.

## Measured

On the RX 9070 XT, whole runs without the load, before and after:

| Frame | Tier | Before | After |
|---|---|---|---|
| X-Trans, 7728x5152 | Best | 14.2 s | 9.2 s |
| X-Trans, 7728x5152 | Balanced | 9.5 s | 5.5 s |
| X-Trans, 7728x5152 | Fast | 5.5 s | 3.4 s |
| Bayer, 6048x4032 | Best | 7.1 s | 4.7 s |

At the best tier, the answer was compared byte for byte on both frames
between the file's own graph and the one made over, and between the
fitted tile and a smaller one: identical each time.

### On an NVIDIA card

A reviewer ran an RTX 5070 Ti under Linux (Vulkan), the median of three,
the first version of this against the code before it. The answers were
identical there too. The last column is the new code with the file's own
graph.

| Frame | Tier | Before | After | File's graph |
|---|---|---|---|---|
| X-Trans, 40 MP | Best | 12.3 s | 7.5 s | |
| X-Trans, 40 MP | Balanced | 7.4 s | 4.0 s | |
| X-Trans, 40 MP | Fast | 4.2 s | 3.0 s | |
| Bayer, 24 MP | Best | 3.9 s | 5.7 s | 4.3 s |
| Bayer, 24 MP | Balanced | 2.2 s | 2.9 s | 2.2 s |
| Bayer, 24 MP | Fast | 1.6 s | 1.6 s | 1.5 s |
| Bayer, 33 MP | Best | 5.6 s | 8.0 s | 6.2 s |

So the Bayer files are opened as they are but on AMD's cards, the only
ones they were measured to gain on: here, at one tile, 6.5 s to 4.6 at
the best tier and 4.4 to 3.0 at the balanced. Other makers' are not
measured and keep the file. What is left, 3.9 s to 4.3, was taken for the
tile, cut from 1024 to 1008 for under 3 percent less work, which is why
it now has to save a twentieth; that was not measured on that card.

Why the graph loses there is not known. It is not the size of the
largest tensor alone: the balanced tier loses too, at 374 MiB, and on the
RX 9070 XT the new graph won at every tile from 672 to 1024. The loss
grows with the last layers' planes, some 58 ms a tile at the best tier
and 29 at the balanced. The three changes were timed apart on the
RX 9070 XT, best tier, a tile of 1008, the second of two runs:

| Changes | Bayer, 6048x4032 | X-Trans, 7728x5152 |
|---|---|---|
| None, the file's graph | 6.2 s | 6.6 s |
| ReLU | 5.5 s | 6.5 s |
| Join | 6.8 s | 5.8 s |
| Fourth plane | 5.9 s | 6.3 s |
| ReLU and join | 4.9 s | 5.4 s |
| ReLU and fourth plane | 5.1 s | 6.2 s |
| Join and fourth plane | 6.4 s | 5.5 s |
| All three | 4.5 s | 5.1 s |

The join is what the mosaics differ on. Alone it costs Bayer time and
saves X-Trans the most of the three, and it helps Bayer only with the ReLU
moved, so it is the first to suspect on the other card. That card was
also on Vulkan, where these ran on D3D12, so the cause may be the backend
and not the maker: AMD under Linux was not tried, and is made over.

The run's peak on the card over the loaded tier, from DXGI's count of
this process's use read every 2 to 5 ms, one run each, 24 MP frames at the
best tier and the default tile:

| Frame | Before | After |
|---|---|---|
| Bayer, 6048x4032 | 4.07 GiB | 3.45 GiB |
| X-Trans, 6000x4000 | 5.05 GiB | 3.48 GiB |

The guard's figures (`greycard-engine`, `ai/memory.rs`) stay as they are.
With the tile not fitted, its worst case, the new graph's peak was within
them at 1024, 512, 384 and 256 for each tier tried, but for the Bayer best
at 256: 0.46 GiB where they allow 0.45, before the margin of 0.5. The
Bayer fast tier was not tried. The process's RAM did not change to speak
of (1.32 GiB to 1.33 on X-Trans, 0.89 to 0.91 on Bayer).

## Weighed and left

- **Keeping every buffer** (`storageBufferCacheMode` `simple`): 166 ms
  a tile rather than 192, on the new graph. The mode is one for the
  process, so every model's largest buffers would stay on the card for
  the session, where the remove and the editor need the room.
- **fp16**: 204 ms a tile against 255 on the old graph, but with every
  buffer kept, 169 against 170 on the new one: here its gain is smaller
  buffers, not quicker arithmetic. It changes the answer.
- **Dawn's Vulkan backend**: not in the library greycard ships on
  Windows ("No supported adapters").
- **A smaller tile alone**, under the size the buckets keep: the margin
  costs what the buffers save.
