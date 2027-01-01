# §1135. A fill gives way to a develop (2026-12-29)

A Fast or Best fill in hand ran to its end before a develop asked for
was begun (§569): up to 36 s at 1024 for a slider moved, or another
frame opened, under it. A fill whose patch had gone from the edit was
already dropped at its next UNet call (§1041), and so was one at a quit.
Any other now gives way at that call too.

**Put aside, not dropped.** Between two UNet calls all a removal has is
its latents and the encoded window, half a megabyte at 1024. We keep
those, and the same fill asked again goes on from the call it had
reached. So no call is made twice, and nothing has to decide whether a
develop moved the fill's window before it may stop it: a slider that
leaves the window alone costs the fill nothing but a pause.

We weighed letting such a develop wait for the fill, as before. It would
never waste a load, but it is the very wait the fix is for.

**What it goes on with.** What was put aside is known by a hash of all
the answer is made from: the window's own pixels, the hole, the seed's
noise, the sampler, the size, and the UNet. The print a kept fill is
known by (§566) is rounded, and would let a fill begun in one picture
end in a slightly different one. Anything else begins its own fill and
leaves what was put aside where it is, so a white balance tried and put
back goes on as well. One is held, the last put aside, in memory alone.
It outlives the frame: the frame opened again goes on with it. It is
never a fill: nothing goes in the fills kept in memory or on the disk
until the last step, the decode, and the finish are done, and the mark
of a fill in the making (§1041) goes when it is put aside.

**No thrash.**

- For a develop of the frame, a fill makes one call at least each time
  it is gone on with. It ends in 24 rounds at the most, however often a
  slider is nudged.
- Once put aside it waits until the editor has been quiet for 0.8 s, as
  a save's pictures do. A drag has one pause, not a UNet opened between
  each two of its develops.
- Each time in a row it is put aside again, that wait doubles, to 6.4 s.
  Someone who edits every few seconds would otherwise wait out a UNet
  opened at each edit, more in all than for the fill run through (below).
  A fill landed, or a frame opened, starts it from none again.
- For another frame's open it makes no call: nobody is looking at it.

**What else asks.** The Original shown puts a fill aside too. No develop
after it lists the fills again, so the round is kept due. A quit still
drops the fill. An export's fill is never asked: only the window's own
round sets the question. An export of the open frame may go on with what
the window put aside, which saves it those calls.

**Patch is as it was.** LaMa's fill is one call, or a few tiles, and has
nothing to go on from. A develop still waits for it.

## Measured

The worker, with a test's graphs in place of the model and each UNet
call made to take 100 ms. From the end of the call the develop was asked
in to the develop landed:

| Asked in call | Before | After |
|---|---|---|
| 2 of 24 | 2,375 ms | 46 ms |
| 12 | 1,364 ms | 40 ms |
| 23 | 267 ms | 42 ms |

On a busy machine single waits reached 490 ms. What is saved is the
calls left and the decode: of §569's 36 s for a fill at 1024, most of it
for a slider moved early on.

A user who goes on editing for a minute, a develop so long after the
last landed, with a UNet that opens in 4.6 s and calls of 1.25 s, about
§569's card at 1024. All the seconds are the editor's, from a run at a
seventh of them. In all, what the develops waited, and when the fill
landed:

| A develop each | Before | 0.8 s of quiet each time | Doubled |
|---|---|---|---|
| 1 s | 39 s, at 37 s | 56 s, at 94 s | 24 s, at 95 s |
| 2 s | 36 s, at 36 s | 50 s, at 96 s | 21 s, at 97 s |
| 3 s | 34 s, at 36 s | 43 s, at 97 s | 17 s, at 97 s |
| 5 s | 32 s, at 36 s | 22 s, at 89 s | 12 s, at 99 s |
| 8 s | 29 s, at 36 s | 4 s, at 84 s | 13 s, at 91 s |
| 12 s | 25 s, at 36 s | 7 s, at 67 s | 5 s, at 79 s |

The longest single wait was 24 to 36 s before, and 1 to 9 s doubled. A
fill under a busy user lands later than it did: that is what the edits
got.

The model itself, on the CPU at 512, its sessions dropped and opened
again between: put aside after 1, 12, and all 24 calls it ended in the
bits it had run through, with 23, 12, and no calls made after and the
encoder not run again.

## What it costs

- A UNet not held is opened again when the fill goes on: §569 has 3.6 to
  6.0 s of loads a fill, most of them its. The worker lets a held one go before any develop, as
  the develop may load the denoiser. Keeping it where the develop loads
  nothing would save that; we did not, as it wants measuring on a card.
- A load in hand is not stopped, nor the encoder. A develop asked for
  as a fill begins waits for both and one call.

## Not checked

The window with the model on a card, and on a Mac: how long the wait and
the UNet's second opening are there, and that WebGPU's or Core ML's
answers are the same to the bit across a second opening.
