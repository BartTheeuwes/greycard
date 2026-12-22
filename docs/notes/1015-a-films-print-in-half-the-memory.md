# §1015. A film's print in half the memory

A film's print (§928) made its planes as it went and kept every one to
the end, for the next stage to use again. It also held its input
picture, which only the first stage reads, and made its output beside
all of it. At 102 MP that came to 82 bytes a pixel, 8.3 GB, and on
unified memory it came on top of everything the editor holds (§1014).

## What we did

- **Planes given back go when they are in the way.** The busiest stage,
  the couplers' spread, has nine full-frame planes in use at once. While
  a run holds no more than nine frames' worth, a plane given back waits
  for the next to ask, as before. A new one that would pass that lets
  the idle ones go first, the coarse grids' before the frame's.
- **The input goes once the film is exposed to it**, with three planes
  made. The print takes the picture rather than borrowing it.
- **The output is made last**, once only the three planes it is packed
  from are left.

The card takes a texture back only when nothing in flight reads it. So
each let-go first sends what is recorded and waits for it; without that
the new planes would be made beside the old.

The peak is nine planes, 36 bytes a pixel at any size. We ask the card
for 48 where its free memory is known, down from 96, so a discrete card
with less room prints on the device where it went to the CPU.

## Run

On an M5 with 24 GB, the made film at 8736 by 11648, the test process's
peak footprint fell from 12.6 to 8.0 GB, and at 24 MP from 2.9 to 2.1.
The prints are the same to the bit at both sizes. The time did not move:
3.6 to 3.7 s at 102 MP and 1.0 s at 24 MP, once the rates are known.

In the editor, on the same Mac with 102 MP frames under Portra 400, a
whole print peaked at 14 GB where it had reached 19, and the one after a
removal (§1014) at 9 to 13 where it had reached 23. A set's export of
two such frames beside the open one peaked at 17.

## What is left

The 48 is unmeasured on a discrete card, whose driver may be slower to
take memory back. One that runs short there prints on the CPU, as before.

A print in bands would go under nine planes. The CPU's already renders a
rectangle of the frame (`Film::render_rect`), so the overlaps are known;
the device's kernels read the whole frame, and would need its edges, the
coarse grid's cells, and the random draws placed by the band.
