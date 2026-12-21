# Compress history (2026-12-06)

A run of small moves on one control fills the History panel with rows
that say the same thing: four "Vignette" rows and two "Grain" rows in a
row, none of them saying what changed, each costing one of the fifty
places the history keeps. darktable answers this with "compress
history stack", one entry a module at its final state. This does the
same for greycard's history, a setting at a time (issue 436). It rests
on [one setting a history step](one-setting-per-history-step.md), which
makes each step one setting to begin with and gives the settings their
paths. What a row says is left as it is; that is a separate request.

## Putting settings back

`greycard_edit::setting` gains `put_back`, which makes an edit with
some settings at another edit's values, by the same paths `moved`
finds them by, and is what Compress history builds its states from;
and `outermost`, which keeps of a set of settings only those no other
holds, so a mask moved whole and its Exposure moved alone are one
setting in a run. The test that moves every leaf of a populated edit in
turn now also puts back what it found, both ways: either edit is made
of the other exactly, so no path reads or writes the wrong place.

## What it does

In the frame's menu, above Clear history, on the open frame's version
on screen. Each setting is left with one step, its last value's, even
where its steps stood among other settings': Exposure, Shadows,
Exposure, Saturation, Shadows, Exposure is three steps. Chosen against
darktable's, which keeps the module's place: the settings go in the
order each last moved, so the newest row is still the setting touched
last and Undo after the compress takes back the setting moved most
recently. A setting a run moves and brings back where it started goes
with its steps.

It works on the history below the current state, a run at a time
between the states it leaves where they are: the first one, the
current one, one an export or a hand-over was made from, one a job
still to finish holds (as a switch flipped back keeps them), one
waiting on the frame's shape, and either side of a step with words of
its own (a preset, a sync, a paste, a snapshot restored) or of a
structural one. Each of those is one act on many settings or one the
others hang on; an Exposure before a preset and one after it stay two
steps. A run is left alone unless it comes out shorter, so a second
compress does nothing, and the menu greys the item out.

The states a run comes to are made anew, settings only, nothing
rendered: each is the run's last state with the settings still to move
put back at the run's first state's values, the last of them the state
that ends the run, which stays with its id. With every setting put
back the result must be the first state again, or the run is left as
it is. A new state's id hangs off the state before it, as a step's
does; no state left in place changes its id, so the picture and the
records on states stay. Each state taken out leaves a tombstone, as
[Clear history](760-clear-history.md)'s do, and the snapshots and what
was undone stay.

Undo right after takes the compress back whole, its tombstones lifted;
Redo puts the compressed history back as it was rather than computing
it again. Both are held as Clear history's are, for the session, and
gone at a step, a move through the history, or a join.

Each swaps one whole history for the other, so a record that lands
between them would go with the history it landed on: an export queued
at the compress that finishes before the Undo, or one that finishes
between the Undo and the Redo. So before each swap the export and
hand-over records are carried onto the history coming back, state by
state, by id, each once. A record can only land on a state both
histories hold: the state a job still out holds stays where it is with
its id, a state with records stays too, and an export made meanwhile is
made from the current state, which neither history holds and neither
swap touches. One that finds no state all the same is said in the log.

## The menu's check

The frame menu asks whether there is anything to compress each time it
opens. Building the states is the dear part: each is a round trip of
the whole edit through JSON (`put_back`), and on a mask of many brush
strokes that is tens of milliseconds a state. So the work is split. A
run is planned from what each step moved alone: which settings it is
made of, and whether that comes out shorter. The menu asks the plan,
and stops at the first run found shorter; the states are built only
when Compress history is chosen. Timed on a mask of 50-point brush
strokes under 30 steps of three settings (release build), the menu's
check took 5.8, 58, and 186 ms at 100, 1000, and 3000 strokes, and now
takes 0.5, 2.2, and 5.8 ms, `moved` over the steps. The compress itself
is as before, 11, 108, and 380 ms, once, when chosen.

A plan does not know that a state would fail to build, which
`put_back` never does for two states with the same masks and patches
and which is checked all the same; the menu would then offer a
compress that leaves that run as it is, and says so in the log.

## The join

A compressed copy and the copies of the sidecar that still have the
steps meet in the usual ways
([one frame in two places](233-one-frame-in-two-places-the-sidecar-on-both-copies.md)):

- The routine case, the other computer's copy untouched since: it is
  behind by its revisions, and takes the compressed copy whole. A join
  either way is the compress, with nothing recorded again.
- The other copy edited since and saved before the compress was: the
  compressed copy is the newer, its history first, the other's edit
  after it, and its current reconciled, as for any two copies edited
  apart.
- The other copy edited since and saved after: it is the newer. The
  tombstones take the old steps out of it, its edit is kept, and the
  compressed states come in as the older copy's own branch, its
  current recorded again at the branch's end and the newer's
  reconciled after it. The new states hang off a state the other copy
  has, but the states after them were made from the states taken out,
  so the join cannot tell them from an edit made apart. Nothing is
  lost and nothing taken out comes back; the history reads as two
  copies edited apart, which they were. A look renamed meets the same
  join (§724). Rewriting the parents of the states after a run, to
  chain them through it, was considered and left: a state's parent is
  what it was made from, and two copies would then hold one state
  with two parents.
- The other copy with no edit of its own, but a rating or another
  change outside the edit, saved after the compress: it is the newer by
  its save, and the two went their own ways, so the archive joins them
  rather than copy one over the other. Its line, the old steps taken
  out, stands inside the compressed one, with the same current state,
  but the walk would still read the compressed states as the older
  copy's own branch and record the current twice. So the join first
  asks whether the newer copy's line is the one behind: every state of
  it in order among the other's, nothing outside them the other lacks
  (the test a whole copy is behind by), the same current state, and
  that state hung off one taken out, which only a compress leaves.
  Then the two change places, and the join is the compressed history,
  the rating with it. Without the last two conditions a later copy
  that went back to an earlier state would lose its place on top
  (§233), and a join met again would keep the repeats an earlier one
  drained, and not converge.
- A third copy with the old steps, met after the first two joined:
  the tombstones travelled, and nothing taken out comes back.

The join's checks ([§757](757-history-capped-at-the-read-and-the-join-checked.md))
run on each of these pairs. As for Clear history, 0.13 ignores the
tombstones, so there the old steps can come back from a stale copy;
the edit is never lost.

## Tests

In `greycard-edit`: `put_back` and `outermost`, and every leaf of a
populated edit moved and put back; a compress of the six steps above,
with the ids, the parents, and the tombstones; a history with nothing
to compress; a setting brought back; the preset, the export, the job,
and the mask added each staying where they are; undone steps and
snapshots kept; Undo and Redo twice over; an export and a hand-over
landing after the compress, and more after its Undo, on their state
through the Undo, the Redo, and the Undo again; a compress saved and
read back; the four joins, with the join's checks; and the compressed copy
joined with an older one that still has the steps, untouched or rated
before or after the compress, either way round and again once the join
is written to both, ending with the compressed history, no step lost
or doubled. In the window: the frame menu's Compress history, greyed
out on a fresh frame, then compressing, undone, and redone.
