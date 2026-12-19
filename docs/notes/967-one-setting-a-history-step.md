# §967. One setting a history step (2026-12-06)

A run of small moves on two controls in quick succession was one step
of the history: the save timer records the panel once it has rested
for `SAVE_MS`, so the Exposure and then the Shadows moved within 800 ms
were one step, named "Light", and Undo took both back. This makes each
setting moved a step of its own. It is also what a compress of the
history would rest on (issue 436): a history whose steps are one
setting each can be shortened a setting at a time. What a row says is
left as it is; that is a separate request.

## What a setting is

`greycard_edit::setting` says which settings two edits differ in, by
where each sits in the edit as JSON, as the sparse writer's rules go by
path ([states that are never rewritten](724-states-that-are-never-rewritten.md)):
the Exposure is `light/exposure`, a mask's Exposure
`adjustments/#7/look/light/exposure`. A field added later is a setting
of its own with nothing to list, and `moved` names every field of the
edit, so a new one does not compile until it is one or is said to be
none (the process, the schema's version, and the placing are none).

The path stops at a value that is no object or list; at an object
whose keys differ between the two edits or whose `kind` or `mode`
does, since a tagged enum's variant or a field left out at its default
makes its fields mean nothing apart; and at a list, but for a list of
items by `id` (the masks, the repair patches), which is looked into
item by item. A list of those whose ids differ (an item added, removed
or reordered) is *structural*: the other settings' paths go through
it. The geometry and the camera profile are one setting each, since a
turn, a straighten, or a perspective refits the crop, and a profile
brings its tone curve.

A test moves every leaf of an edit with a mask, a patch, a crop, a
custom white balance, and the fields left out at their defaults, one at
a time: each move is found, the same either way, by a setting whose
path leads to the leaf or holds it.

## One step a setting

`schedule_save`, which every change to the panel goes through, keeps
the panel as the last change left it and what that change moved. When
a change moves a setting the one before it did not, the panel as it
was is a step owed, recorded before the panel is, as the rest would
have recorded it (see the costs below for why it is owed and not
recorded there and then). A setting
that holds or is held by one the change before moved is the same one:
a drag of the Temperature off As shot moves the white balance's mode at
its first move, one setting, and its temperature after, a setting
inside it; compared for equality, that drag was two steps, which two of
the white balance's tests caught. A slider dragged moves the same
setting at every move and is still one step at its last value, held
however long ([one drag, one step](888-one-drag-one-step.md)); a change
that moves several at once (a section's Reset, Auto, a picked white) is
one step too. A pause of `SAVE_MS` still ends a step of keys or wheel
turns, so two runs on one slider a second apart are two.

What the panel was is a step only on the state it was made over: the
frame, its current state's id, how many states its line has, and which
is current, all as they were. An undo back to the state a change was
made over (its record of the panel first) leaves the id as it was and
the count not; without the count, the next change recorded the panel
from before the undo again, which the test caught.

The steps owed are recorded by whatever records the panel next: the
save's rest, or an undo, a history click, a preset, a frame left. All
of them go through `panel_state`, which records the steps owed first
(`record_owed`), oldest first, as the rest records. So an undo before
the rest takes back the last setting moved and not both. Where the line
has moved since they were owed (another frame, a step recorded or
undone, the sidecar read again), in culling, or while the panel is not
the frame's own, they are let go, and the panel's step holds what they
moved, as before this change.

## What the step waits on, and what lands under it

A step owed is the save's record, made for an earlier change, so it
waits on what the save's rest waits on (`rest_waits`, which the timer now asks too): a film's
grey match still out (`film::waits`), and a learned shape waiting on
its download's answer. Recorded with the match out, the film's step
had no base, and the base came in with the next setting's step; with
the shape, an undo could bring back a shape its declined download
takes out. While either is out no step is owed: the two changes are
one step, recorded when the wait is over, as before this change.

Waiting is not enough on its own. Some things are worked out off the
panel and written into its edit after the change that asked for them,
while the panel stays live: the film's base when its match comes back,
the learned denoiser's blend from the ISO when a fresh raw's first
develop lands, a heal's or a clone's source chosen by the develop
(`take_sources`), and an export's lens seed on the open frame. The
panel as the last change left it, and the steps owed, did not have
them, so those steps went without and the next change's step brought
them in: an undo of the Shadows changed the denoise strength. Each now
goes through `edit::landed_under_panel`, which writes it into the
panel's edit, the panel as the last change left it, and every step
owed. The AI remove's
fills and the AI denoiser's output are pixels and write nothing into
the edit; a learned mask's shape is the download wait above.

## Costs

The panel was already read at every change, for the history's and the
sections' Reset to original; it is now read once there and handed to
both. What the step adds is the comparison of that edit with the last
one, section by section with `==` first, so a slider's move costs the
one section's JSON, and a mask's the one mask's.

Timed on a mask of brush strokes, 50 points each, the first build of
this was slow where it mattered. A mask's JSON is made by printing it
and reading it back, its strokes and all, and that at every move, both
sides; and the step was recorded the moment another setting moved,
which makes the state's id from the whole edit's JSON. Two changes:

- A mask's shapes are kept out of its JSON, the same empty list on
  both sides, and compared as they are (`setting::adjustment`). A shape
  carries no id, so shapes that differ are one setting,
  `mask/components`, as the JSON finds them; a test holds the two
  ways to the same answer over shapes moved, added and gone, alone and
  with the mask's other fields.
- The step is owed, not recorded, while the hand is on the controls,
  and recorded before the panel is (above).

`panel::mask::tests::a_move_in_a_mask_of_many_strokes_timed`, ignored
and run by hand in release, times the window's whole handling of a
move (`view_changed`), as the median of 200 moves, and the record the
rest makes after. On master, on the first build of this, and as built:

| strokes | master | first build | as built |
|---:|---:|---:|---:|
| 10 | 0.010 ms | 0.16 ms | 0.028 ms |
| 100 | 0.017 ms | 1.3 ms | 0.046 ms |
| 1000 | 0.090 ms | 13.7 ms | 0.23 ms |
| 3000 | 0.26 ms | 49 ms | 0.64 ms |

Two sliders in turn, a step owed at every turn: 0.86 ms a move at 3000
strokes as built, against 282 ms on the first build, which recorded
there and then. The rest then records each step owed. Four moves in
turn on a short history, at 3000 strokes, rest in 335 ms, about 84 ms
a step; master's rest, one step, takes 91 ms. A record's cost is the
line's own (`Line::push_recorded`, the state's id among it), and it
grows with the history: 200 turns within one rest, a history of 200
heavy states recorded at once, rest in 40 s. One step a setting makes
more steps, and each costs what a step always has.

To time it on a real picture, the log sums up each rest at debug (`-vv`,
or `RUST_LOG=greycard_ui::panel::edit=debug`): how long the changes
since the last rest took to find the settings they moved, and what the
panel was editing, as `history: settings moved checked in 0.61 ms
median, 0.74 ms max, over 47 changes; mask #7, 3000 strokes`, or
`global`. Without debug the clock is not read.

## Tests

In `greycard-edit`: the settings' paths, the masks and patches by id,
a structural change, a field left out at its default, the whole
sections, a setting holding another, and every leaf of a populated
edit moved and found. In the window: two sliders within the rest are
two steps and one slider is one, a rest splits a run, and an undo
between leaves nothing stale to record; nothing is recorded while the
hand moves, and an undo before the rest records the step owed first.
A mask's shapes kept out of its JSON give what its JSON gives. The
log's sum at each rest says the global look or the mask, its strokes
counted, and nothing is timed without debug. A
setting moved while a film's
match is out waits with it, one step with the base; a match back
before another setting moves is in the film's step; and the ISO's
blend landing between two settings is in the first one's step, the
second moving its setting alone.

## Left open

- What a row says for a step that moved several controls of one
  section ("Light") is unchanged; one step a setting makes that rare.
- A record's cost grows with the history on a heavy mask, master's
  too; where in `Line::push_recorded` it grows was not looked into.
- The retouch section is still compared as one JSON: a patch's slider
  costs every patch's strokes. Not timed.
- The shape's wait and a repair's source landing between two settings
  have no test of their own; they take the same two paths as the
  film's match and the ISO's blend.
