# §990. The shelf's frees off the worker

A learned pair or a frame the shelf lets go of on a step was freed on
the worker, between the open and the develop. At 45 MP the pair is two
pictures of 512 MiB and a frame one, plus its decode, and freeing a
block that large costs time for every page of it in memory. On
`d360bd69` the pair's free in `Kept::shelve` took 45 to 102 ms at
45 MP; that was the first return being slower after the pair stayed
behind (#789). Since the pair is kept while the shelf has room, the
free comes where the shelf lets go: a put that cannot keep the pair,
and the fit, pairs first and then frames.

**What a step lets go of is now freed on a thread of its own.** The
shelf the worker makes (`Shelf::user`) holds a `LetGo`: a thread,
"greycard let go", fed by a channel. `put_decoded`, `take`, and `fit`
hand it what they let go: a pair (`Kept::drop_pair` hands the pair
back as a `DroppedPair`), a frame with its decode, or what a frame
kept that the shelf did not take. The thread ends once the shelf is
dropped and the last of what it was given is freed. Where no thread
can be made, and on a shelf made in a test, everything is freed in
place.

A frame the shelf declines (a stand-in no open would take, a
picture's base, or no base) lets go of what it holds on the device first, on the worker
(`Kept::forget_device`, as `Kept::shelve` does for a frame put), and
only what it holds in memory goes to the thread. Its upload and device
pictures are then gone before the next develop asks the card for room,
as they were when the whole frame was dropped on the worker.

Three places still free in place, because what follows them needs the
room: `size_for` (the budget shrank for the frame being opened),
`room_to_make` (a prefetch makes a base right after), and
`let_go_oldest` (a removal is short of memory).

Timed on a Canon EOS R5 frame of 45 MP under the Balanced tier, on an
AMD Radeon RX 7800 XT under Vulkan, on `d6410ca6` with and without the
change. The gap is from the open to the shelf's line in the log; the
develop is from the step to the frame that shows it. Lowest to
highest, ms:

| Step | Gap before | Gap after | Develop before | Develop after |
| --- | --- | --- | --- | --- |
| First return, a shelf of 1,200 MB (the pair goes) | 67–87 | 26–28 | 248–269 | 207–218 |
| First return, a shelf of 7,680 MB (nothing goes) | 25–27 | 25–26 | 204–208 | 203–208 |
| A step that lets pairs go, 4,096 MB | 47–136 | 22–27 | 1,558–1,726 | 1,532–1,810 |
| A step that lets a pair and a frame go, 4,096 MB | 84–122 | 22–25 | 1,595–1,741 | 1,531–1,608 |

The shelf holds the same frames, pairs, and bytes after every step
either way. The cost is that what was let go stays held until the
thread frees it, a little after the step; that was not timed.

Not changed: what `Kept::shelve` drops as a frame goes on the shelf
(the masks' bands, the sharpen's delta, the fill's fields) is still
freed in place. Not measured: a frame under masks, 24 MP, and any
other machine or card.
