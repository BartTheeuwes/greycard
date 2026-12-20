# §980. The pair kept while the shelf has room

§978 left the learned denoiser's pair behind when a frame goes on the
shelf, so a 45 MP frame takes 604 MiB there and not 1,629. The cost
was the first move of the strength after a return: about 1.1 s with
the denoiser's answer in the disk cache, 10.5 s without, where a blend
of a kept pair is 0.26 s. On a shelf with room to spare, that cost
bought nothing.

**The pair is now an extra.** `Kept::shelve` keeps it again, and the
shelf counts it apart from the rest of the frame. The rule:

- A frame goes on with its pair when the frame with it fits the budget
  on its own; under the one-base budget of a machine whose memory is
  not known, it goes on without.
- When the shelf needs room, every pair goes before any frame, the
  least recently left frame's first, so the newest keeps its own
  longest. Only then do frames go, in the order they always did. A
  frame whose pair went is what §978 shelves.
- This holds wherever the shelf lets go: the fit after a put and after
  the budget is sized again at an open (`GREYCARD_SHELF_MB` only sets
  the budget the fit reads), a prefetch's room to make a base, the
  removal's let-go on unified memory (never the open frame's pair),
  and what a prefetch asks a put would push out, which counts the
  bases alone.
- A return takes what is there: with the pair, the first move of the
  strength is a blend, as before §978; without, it makes the pair
  again, as after.

Since a frame goes only when the bases alone are over the budget, the
shelf holds the same frames, in the same order, as it would with no
pair on it, for any sequence of frames and any budget; a test walks
budgets from one base to six frames with their pairs and checks it.
What the shelf counts is what it keeps: a pair's bytes are what
letting it go frees, so a base blended at an end of the strength,
which is one of the pair, counts once. The log's line for the shelf
says how many pairs it holds.

Nothing changes for a frame not under the learned denoiser, or in the
picture.

Not measured: the timings on a real card (the tests run on the CPU
with a stand-in network), how often a 16 GB or a 64 GB machine's
shelf keeps a pair over a real walk of a folder, and memory pressure
outside the shelf's own budget while pairs are held.
