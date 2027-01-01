# §1108. A panorama as large as memory allows (2026-12-28)

§530 held a panorama to 100 MP, a guess made before anything was
measured, until a merge in strips. A camera of 102 MP could then merge
next to nothing: three of its frames came to 11608x21016, 244 MP, and
were refused on a machine with 60 GB. We measured the merge, took out
what it held for nothing, and hold it to the machine's memory instead.

## What it holds

The walk's peak is one frame's, whatever the canvas. The blend's is the
canvas and one frame. Bytes a pixel, before and after:

| Held | Scales with | Before | After |
|---|---|---|---|
| The walk: the raw, its develop, the planes matched on | one frame | 40 to 51 | the same |
| Each frame's reduced copy, floats at an eighth, until they are placed | every frame | 0.19 | the same |
| The bands: RGB and a weight in floats, over the levels | the canvas | 21.3 | 21.3 |
| The reduced canvas: owners, RGB, and distance to the edge | the canvas | 0.3 | 0.3 |
| A frame's warp, beside its samples read back | one frame | 28 | 28 |
| How far each sample is inside its frame, kept past its use | one frame | 4 | gone |
| The frame before, whole, for the noise | one frame | 12 | the overlap alone |
| This frame, whole, for the next one's noise | one frame | 12 | the overlap alone |
| The fill past the frame's edge | one frame | 40 to 60 over the frame | 14 |
| The pyramid's expansion, a plane beside each level | one frame | 12 | gone |
| The collapse's expansion, and the weights through it | the canvas | 17 | gone |
| The canvas cut to its crop | the canvas | 12 | in place |
| The file's samples beside the panorama's | the canvas | 12 | in place |
| The writer's strips in hand | the canvas, where it is wide | up to 28 | held to the blend's |

None of it changes a pixel: the arithmetic is the same, done where the
samples are. Five merges (three real frames on a plane and on a
cylinder, and three made-up sets) are the same file to the byte as
before, and the fill, the pyramid, and the collapse are tested bit for
bit against the forms they replace.

The strips were a surprise. The writer packs one a thread, and holds
about 28 bytes a pixel of each while it does. A wide panorama is few
strips, so 32 threads had nearly all of it in hand at once, and the
write was the merge's peak. Now as many are packed at once as fit in
what the blend was let have.

## Measured

Frames made up at 24, 60, and 103 MP through the tests' own scene, a
camera turned 35 degrees a frame about a 30 mm lens, merged by the
release command line, a process a merge; the peak is the kernel's
(`VmHWM`), in units of 10^9 bytes. 32 threads.

| Frames | Panorama | Before | After | Reckoned, over what was held | Time |
|---|---|---|---|---|---|
| 2 of 24 MP | 29 MP | 3.0 | 1.7 | 1.5 | 3 s |
| 4 of 24 MP | 49 MP | | 2.1 | 2.0 | 7 s |
| 8 of 24 MP | 93 MP | 5.4 | 3.2 | 3.1 | 14 s |
| 2 of 60 MP | 72 MP | 7.3 | 3.7 | 3.7 | 8 s |
| 4 of 60 MP | 125 MP | refused | 4.5 | 5.0 | 16 s |
| 2 of 103 MP | 127 MP | refused | 5.4 | 6.4 | 14 s |
| 3 of 103 MP | 174 MP | refused | 6.8 | 7.6 | 20 s |
| 4 of 103 MP | 221 MP | refused | 7.6 | 8.7 | 30 s |
| 8 of 103 MP | 416 MP | refused | 11.5 | 13.4 | 64 s |

At 24 MP the process holds 0.4 when the blend begins, and 1.0 to 1.2 at
103 MP; the reckoning is over that. A fit to six of the runs gives 21.8
bytes a pixel of the panorama, 20.3 of one frame, and 0.65 GB. It lands
within 4.1% on the three held out (4 of 60 MP, and 3 and 8 of 103 MP).
A term for the number of frames in one's place came out below zero:
the count costs nothing but the canvas it adds.

The frames are made up, so this proves the memory and that such a set
goes through; it says nothing of how a real set of this size aligns.

## With the learned denoiser

The walk again with each tier, the network kept on the CPU
(`GREYCARD_MODELS_CPU`), two made-up Bayer frames made again from their
recipe: the resident peak while the frames are read, in units of 10^9
bytes.

| Frame | None | Fast | Balanced | Best |
|---|---|---|---|---|
| 24 MP | 1.0 | 1.4 | 2.0 | 2.6 |
| 60 MP | 2.3 | 3.1 | 3.1 | 3.4 |
| 103 MP | 3.8 | 5.1 | 5.1 | 5.1 |

Two things stand behind it, never at once. The network runs in tiles,
so its working memory is the tier's whatever the frame: 0.9, 1.4, and
2.1 GB, beside some 22 bytes a pixel. After it the plain demosaic is
made beside the network's picture, one picture more than a plain walk
holds: about 50 bytes a pixel, the larger of the two on a large frame. A
focus stack asks a flat 190 bytes a pixel, from the fast tier at 24 MP.

On the CPU the walk asks for 68 bytes a pixel, or for 24 and the tier's
working memory and a tenth, whichever is more. Where the network runs is
read from the denoiser once loaded, just before its first frame, since a
card offered is not always what a load settles on.

- **On a card with memory of its own** we take the network's to be the
  card's, and ask for the 68 alone. Reasoned, not measured.
- **On a device that shares the machine's memory** (an integrated GPU,
  any Mac, an NPU) we ask for the 68 and, over it, what our card table
  says the run needs at its tile (`denoise_needs_of`: 2.6, 3.7, and
  4.7 GB for the Bayer tiers at 1024). A session on the GPU keeps its
  buffers after a run, so there the two are held together. Never less
  than on the CPU. The table is a discrete card's, not measured on
  shared memory.
- **Shared is anything not known to be a card.** The adapter must say it
  is a discrete or virtual one, and the machine must not be a Mac; an
  adapter of no known kind counts as shared. With two GPUs the adapter
  is our guess at the one ONNX Runtime took, as elsewhere.
- **An X-Trans tier is taken for its Bayer one**, not measured: we had
  no weights for it. On a card it takes a sixth to a third more at this
  tile, which on the CPU the reserve would hold; the card table has its
  own figures, so on shared memory it is asked for as itself.
- **Frames with no mosaic**, a linear or a monochrome DNG's, run no
  network, and are asked for as a plain walk.

## The limit

`merge::pano::wants` reckons the blend from its buffers: the bands, and
the costliest frame's work from where the frames truly lie, or the
file's writing where that is more, and a tenth over. `room` refuses
what does not fit in what the system says is available, as a focus stack
does, but only by a figure it read (`ram::measured_available`), and
with 1 GB of it left over. It is asked once the crop is known, before
the bands are made, when the frames walked are let go.

- **The walk is asked for too**, at 56 bytes a pixel of a frame, or what
  the learned denoiser makes of it, on the first frame read and before
  it is walked.
- **The 1 GB is a reserve**, for a reckoning a little short and for a
  develop that starts after the check. Past the memory the system swaps
  or ends the process, so there is no error to catch later. A refusal
  counts it in what it says is needed, rounds that up, and rounds what
  is free down, so the two never read the same.
- **Where the system says nothing**, the limit is the old 100 MP.
- **500 MP is the most, whatever the memory.** Our reader takes a linear
  DNG to 536 MP, and the file is a classic TIFF whose offsets end at
  4 GiB.
- **The canvas before its crop** is still held to 1600 MP, for a fit gone
  astray or a broken recipe, and a recipe's crop is checked without
  overflow.

| Free | 2 frames of 102 MP | 8 frames of 102 MP |
|---|---|---|
| under 6.8 GB | refused at the walk | refused at the walk |
| 8 GB | 136 MP | 136 MP |
| 10 GB | any | 222 MP |
| 12 GB | any | 307 MP |
| 18 GB | any | 500 MP |

Two such frames cannot make more than 207 MP. With the learned denoiser
the walk of them wants 8.1 GB, and on shared memory 10.6 to 12.7 by the
tier.

## After the merge

The 221 MP and the 416 MP panoramas open and export in full, on the CPU,
at peaks of 12 and 22 GB. That is more than the merge: a machine may
make a panorama it is short of memory to edit. One past the device's
textures is developed on the CPU and drawn reduced (§683).

## Left

- **A refusal before the walk of a set with too large a canvas.** The
  canvas is not known until every frame is placed. It matters less now.
- **The spilled frames are 12 bytes a pixel each on disk**, 10 GB for
  eight of 103 MP, beside the output, and nothing asks for the room.
- **A merge made again knows its canvas from the start**, and is still
  asked for it only once its frames are walked.
- **A merge in strips** would take the bands off the canvas: the crop's
  rows blended in slabs with the coarsest band's reach (some 512 rows)
  between them, each frame's spill read by rows, the file's strips
  written as they come (the writer takes a whole image now), and the
  headroom, which scales every sample, found in a pass of its own
  first. Past 500 MP it also wants a BigTIFF and a reader for it.

## On a Mac (2026-12-29)

Three 102 MP frames merged to 223 MP on a Mac of 24 GB peaked at
17.1 GB, where the check had asked for about 9.3 GiB over what was
held. The check's own sums top out near 11 GB for that merge and
Linux peaks at 6.3 to 7.7, so the rest is something only a Mac does.
The likely cause, modeled and not measured: the Mac's allocator keeps
large blocks after they are freed, and its footprint counts them. The
model peaks at 8.3, 15.6, or 18.2 GB by how many freed blocks it
keeps.

So the merge now gives freed memory back to the system between its
steps, on a Mac as it did on Linux, and tries once whether a freed
block really leaves the footprint. If it does not, the merge asks for
the write on top of the blend: 16.6 GB free for that merge, where
10.8 is asked when memory comes back. A reading that fails asks for
the most. The log says what is held and which way the try went.

None of it has run on a Mac; the two system calls there are checked
for type only.
