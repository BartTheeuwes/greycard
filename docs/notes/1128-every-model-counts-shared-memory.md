# §1128. Every model counts shared memory (2026-12-29)

Where the GPU shares the machine's memory (Apple silicon, a processor's
own graphics) no card figure is ever read, so every guard but the
generative remove's let its model run without a look (issue 181). Now
they all count the room the remove counts since §871, and let the same
things go as §1111.

## One reckoning

`room_beside` is the remove's sum, taken out of `fit_removal` and called
by both: the editor's allowance (two thirds of the memory less 2 GiB)
less the open frame and its sharpen, the shelf counted as gone, and off
Apple's hardware no more than half the machine or what the system could
give less 2 GiB. A model is asked for its peak, with no margin over it,
as a removal is.

With no open frame known (an export, a merge, the command line) the room
is the whole allowance.

A card with a free figure, and one without on a discrete adapter, never
reaches this code. A test holds each guard to its old answers there.

## What goes first

1. The open frame's learned pair, before a mask or a fill. A mask's goes
   only as its model is about to run, so one kept from before costs
   nothing. A develop never lets it go, and does not count it: a walk
   that comes to the network has dropped the pair of the edit before.
2. The shelf's oldest bases, by as much as the model is short.
3. Every WebGPU session, and only if the whole shelf is not enough. ONNX
   Runtime returns the memory only when the last one closes, so they go
   together, each to load again at its next use. Not while a merge runs.

Then the denoiser takes the largest smaller tile that fits (512, 384, or
256), and runs at the smallest if none does. The masks and LaMa run all
the same, and the log says how much they are short.

## Why nothing goes to the CPU

On a card a mask that does not fit goes to the CPU. On shared memory that
is the same memory. We measured the CPU's peaks on x86 Linux with eight
cores, against the peaks we count for WebGPU:

| Model | CPU, GiB | WebGPU, GiB |
| --- | --- | --- |
| People (SAM 3) | 8.3 | 4.5 |
| Depth | 2.1 | 2.0 |
| LaMa | 1.9 | 2.2 |

People would take nearly twice as much, and the other two would save
nothing worth a slower run. Subject, SAM, and Sky were not measured on
the CPU. Refusing would want words the window does not have, and §1111
chose to run for the same reason.

## What each model does

Reckoned by the code and by a second script apart from it, beside an open
frame with one other base on the shelf, and the same for Apple's hardware
and for others whose system can give all but 4 GiB. "Short" runs that
many GiB over after all has gone.

| Machine | Frame | Sky 0.9 | Subject 6.0 | SAM 2.5 | People 4.5 | Depth 2.0 | LaMa 2.2 | Best denoiser 3.9 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 8 GB | 45 MP | short 0.7 | short 5.8 | short 2.3 | short 4.3 | short 1.8 | short 2.0 | tile 256, short |
| 8 GB | 102 MP | short 1.5 | short 6.6 | short 3.1 | short 5.1 | short 2.6 | short 2.8 | tile 256, short |
| 16 GB | 45 MP | fits | short 0.5 | fits | fits | fits | fits | tile 1024 |
| 16 GB | 102 MP | fits, shelf goes | short 4.1 | short 0.6 | short 2.6 | short 0.1 | short 0.3 | tile 512 |
| 24 GB | either | fits | fits | fits | fits | fits | fits | tile 1024 |
| 36 GB | either | fits | fits | fits | fits | fits | fits | tile 1024 |
| 64 GB | either | fits | fits | fits | fits | fits | fits | tile 1024 |

With a fill's models still held (8.6 GiB), the end is the same and the
question is what goes for it:

| Machine | 45 MP | 102 MP |
| --- | --- | --- |
| 8 GB | the fill's models, for every model | the same |
| 16 GB | the same | the same |
| 24 GB | for Subject, SAM, People, and the denoiser; the shelf is enough for Depth and LaMa | for every model |
| 36 GB | kept | kept; Subject asks the shelf |
| 64 GB | kept | kept |

The peaks are those of §610, taken on a card; none is measured on shared
memory. What an idle session holds is from there too, rounded up.

The denoiser on Core ML has one tile size. Its peak is unmeasured, so
room is made for WebGPU's figure, and it runs. On the Neural Engine, and
for any model on the CPU, nothing is counted. The learned highlight fill
runs in our own code on the CPU and Enlarge is a plain resize, so neither
has a guard.

## The hand test

On a Mac or a machine with an integrated GPU, 16 or 24 GB if possible,
with a raw of 45 MP or more:

1. Open the raw with the learned denoiser on. Look for
   `the learned denoiser at a tile of 1024: … GiB free for it beside the
   editor on unified memory, … GiB at its peak`, or `on Core ML at a tile
   of`. The line ends with the machine's memory and what the system could
   give.
2. Step through a few raws, make a Best fill, then add a Subject mask, a
   Person mask, and a Depth mask. Each has a line of the same form:
   `the Subject model:`, `the People model:`, `the Depth model:`. The
   fill's models show as `held by other models' sessions`.
3. Where it was short, look for `the open frame's learned pair let go`,
   `of the shelf's bases let go`, and `every WebGPU session let go first`.
   `short still, with nothing more to let go` gives what it ran over.
4. Note greycard's memory and the swap in Activity Monitor at each step.
   The peak above the resting figure, against `at its peak`, says whether
   the peaks we count hold there.

A discrete card's log has none of these lines.

## Not run, and open

None of this has run on shared memory: no Mac, no integrated GPU.

- An export does not count the open frame or its own picture, so its room
  is generous.
- What the system could give does not count the shelf or the pair, which
  would add to it, so off Apple's hardware a busy machine can step the
  denoiser down with bases still on the shelf.
- A denoise made at a smaller tile is found on the disk only once the
  model is loaded and room made for it.
- The denoiser loads before it asks, so its weights are in memory when
  the others are let go.
- The denoise of the next frame ahead of time still does not run on
  shared memory; it could now count a share too.
