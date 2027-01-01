# §1129. An HDR merge asks for its memory (2026-12-29)

A panorama asks the machine for its memory before it starts (§1108), and
a focus stack does too. An HDR merge (§523) started whatever was
selected. We counted what it holds, took out what it held for nothing,
and gave it the panorama's check.

## What it holds

Counted by the allocator, in bytes a pixel of one frame, over what was
live before. The number of frames is not in it: each is let go before
the next is read.

| Step | Holds | Before | After |
|---|---|---|---|
| Kept throughout | the reference 12, its clip mask 1, the sums 16, the CA fit 2 | 31 | 31 |
| Read and develop a frame | 30 to 34 over that, and up to 2.7 MB a thread | 61 to 65 | the same |
| The same, by Mimizan | 242 to 246 over that | 277 | the same |
| Fit its move, resample it | the frame 13, the fit's planes | 71 | 64 |
| Judge what moved | the frame 13, marks and blur 16 | 60 | 60 |
| The deghosting's lists | up to 20 a frame, 512 MB in all | and up to twice that while made | their size |
| Blend, finish | in place | 47 | 47 |
| Write | the file 12, a copy 12, a strip a thread | 74 at 10 MP on 32 threads | held to the merge's |

RCD holds 36 over what is kept, and a frame already demosaiced 33 to 44,
by its file's compression.

Three things came out, and none changes a bit of the file:

- the fit standardizes its finest planes where they are, 7 bytes a
  pixel less at its peak (panoramas and focus stacks run the same fit);
- the deghosting's lists are made at their counted size, where each
  thread's part grew by doubling beside the whole;
- the CA fit is let go before the writing, 2 bytes a pixel, and the
  strips packed at once are limited as a panorama's are.

Sixteen brackets (still, moved, with a mover, flickering, and mostly
clipped, of two, three, and nine frames, deghosted and not, one of them
X-Trans) and a panorama are the same files to the byte as before, on 1
thread and on 32.

## The reckoning

`merge::room` takes the largest step and a tenth over. For three frames
or more, by a demosaic other than Mimizan:

    1.1 x (66 bytes x pixels + 3 MB x threads + lists)
    lists = 20 bytes x pixels x (frames - 2), 512 MiB at the most

At a small size, where the lists are the larger part, the judging of the
last frame, 60 and the lists of all but the reference, can be the most.
Mimizan is 281 in place of 66, a frame with no mosaic 76, and the learned
denoiser is the panorama's walk over the 31.

The test runs eleven brackets at sizes from 0.15 to 1.4 MP, on any number
of threads. What is held is never over the reckoning. It is more than
half of it where the lists are off or nearly full and the demosaic is the
default. With the lists nearly empty it can be less than half on a small
frame, since nothing says how full they will be before the frames are
read. On a real one it is not: at 24 MP the lists are a quarter of what
is reckoned, and at 102 MP a fourteenth. The first merge of a process
also makes some 25 MB of tables, and the strips packed at once were seen
to hold 3% over their figure; the reserve below covers both.

## The check

The policy and the words are the panorama's: the memory the system says
is available, 1 GB of it left over, asked with the first frame read and
before it is walked. A machine that does not say is not asked. The
figures go to the log.

Where the allocator keeps what it is given back (a Mac may), the merge
asks for more: 12 bytes a pixel and a quarter of the walk, for what a
frame's freed blocks do not serve for, and the writing's. Where it gives
back once told, as the try says (§1108), the writing's is left out: the
merge tells it after each frame and before the writing, so what is kept
does not add up. Mimizan's search keeps two fifths of its walk there.
Both are set by a model of such an allocator in the test; nothing was
measured on a Mac.

| Frames, three or more, 16 threads | Free memory asked | Given back when told | Kept |
|---|---|---|---|
| 24 MP | 3.4 GB | 3.9 GB | 5.1 GB |
| 40 MP X-Trans | 4.6 GB | 5.5 GB | 7.1 GB |
| 45 MP | 5.0 GB | 5.9 GB | 7.7 GB |
| 102 MP | 9.1 GB | 11.2 GB | 14.4 GB |
| 40 MP X-Trans, by Mimizan | 14.1 GB | 18.6 GB | 18.7 GB |
| 40 MP already demosaiced | 5.0 GB | 6.0 GB | 7.6 GB |

So the check does not limit the number of frames. With all of 16 GB
free, frames of up to 197 MP pass, and with all of 64 GB, up to 858 MP,
in any number. A large selection of loose frames is a long merge, not a
large one.

## What the editor holds goes first

The window's editor holds memory it can make again, and the system
counts it as in use. After a cull on a 16 GB machine that is up to
3.2 GB of frames left on the shelf, and a merge told the user to close
other programs for it. Panoramas and focus stacks did the same.

Now all three ask the editor first. A merge that fits lets nothing go.
One that is short has the worker let go in the order a fill short of
shared memory does (§1111, §1128), reading what is free after each:

1. the open frame's learned pair, 24 bytes a pixel;
2. the shelf: its learned pairs, its decodes with no base, then its
   bases, the oldest first, by as much as the merge is short and 64 MB
   over, so a reading that falls a little meanwhile does not refuse it;
3. the models' sessions, only if the whole shelf was not enough. On a
   card of its own WebGPU's stay, since their memory is the card's. They
   stay too while fills wait to be made, and while the merge runs a
   learned denoiser on the same context.

Then it is asked again, and refused only if it still does not fit, in the
same words. The log has what went and what is short after.

The worker answers between two jobs, so nothing goes from under a develop
in hand; a prefetch gives way to it. A merge waits up to 30 s for the job
in hand to end, then takes its ask back and is held to what is free. Until
the merge is over nothing is prefetched and the shelf holds no more than
it was left, or a neighbor would take the memory back.

**What it costs.** The open frame's base stays, so it draws as before.
A move of its denoiser's strength makes the pair again, from the answer on
the disk. A frame let go is developed again when it is opened, two seconds
or more at 45 MP, and a session loads again at its next use, 1.5 to 10 s
for the remove's.

**Where freed memory is kept.** The worker tells the allocator to give
back after each step, as the merge does between its own (§1108), and we go
by what the system then reads. The shelf goes a little at first, some
256 MB or a fiftieth of the machine's memory, whichever is more, since a
Mac says what is free in hundredths. Where that is not seen to come free
no more of the shelf follows it. Once some is, the rest goes as it is
needed.

What a merge of 45 MP frames finds on 16 GB, with 6 GB taken by the system
and other programs, the shelf full, the open frame at 1.0 GB (2.4 where the
GPU shares the memory), and 2.1 GB for the rest of the editor. Reckoned,
not measured:

| GPU | Asked | Free before | Free with the shelf let go |
|---|---|---|---|
| A card of its own | 5.0 GB | 4.8 GB, refused | 8.0 GB, made |
| Shares the memory | 5.0 GB | 3.4 GB, refused | 6.6 GB, made |
| A Mac, given back when told | 5.9 GB | 3.4 GB, refused | 6.6 GB, made |
| A Mac that keeps it | 7.7 GB | 3.4 GB, refused | refused |

A learned pair is 1.1 GB more. At 102 MP the merge asks 9.1 GB and is
still refused there.

## A focus stack by Mimizan

A focus stack was asked for at 115 bytes a pixel by any demosaic. By
Mimizan it holds 291 to 293, and is now asked for at 323, a tenth over.
Every other demosaic holds 85 to 88, and asks what it did.

## A panorama's walk by Mimizan

A panorama was asked for its walk (§1108) at 56 bytes a pixel whatever
the demosaic. Under Mimizan the walk holds 251, and is now asked for at
276, a tenth over: 12.1 GB free for 40 MP frames, where 3.3 was asked.
With the learned denoiser the network's picture is beside it, 12 more.
Every other demosaic holds 33 to 42, and asks what it did. The blend
that follows is asked for as before.

## Left

- **The deghosting's lists can pass their budget.** The pending list is
  held to what the ledger leaves, and the ledger to the whole budget, so
  together they can reach twice it. The 1 GB reserve covers that. Holding
  them to one budget would change such a merge's pixels.
- **A panorama's walk on a Mac** is asked for at what is live, not at
  what such an allocator keeps, which is more by half again.
- **The window's previews** in culling, 256 MB at the most, stay. So do a
  processor's sessions beside a card that holds some, and those on the
  thumbnails' threads that run on the processor.
- **None of the letting go has run on a Mac, on Windows, or with a real
  model's session.**
- **The focus stack's check** leaves no reserve and takes the whole of
  the memory for what is free where the system does not say.
- The learned denoiser's part is the panorama's figure, not counted here.
