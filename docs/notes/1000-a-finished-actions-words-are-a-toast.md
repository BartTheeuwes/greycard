# §1000. A finished action's words are a toast

The status line already knows which of its words report a finished
action ("export canceled", "preset saved", "copied the settings of
IMG_0001"). `panel::plate` puts those up as `Said::Done`, and they
went down by themselves after four seconds. This change shows them as
a toast at the bottom center of the view instead, for the same four
seconds. A mark's word, which Cull said over the picture, and a
frame hidden by the filter go to toasts too (below). Nothing else the
status line says moves.

## Why

Where a finished word showed depended on the view. Over a picture it
was on the plate at the bottom left. Over the grid it was a line of
small grey text in the Library bar. A toast is in the same place in
every module and view, and it reads as an answer to what was just
done.

It also frees the status line. A finished word used to cover the
line for four seconds, and the plate had to remember what to put back
under it. Now the line keeps what it stands on (a warning of what the
last develop went without, or nothing) while the toast is up.

## What is a toast and what is not

The rule is `plate`'s, unchanged. A call site says what kind its
words are, and nothing reads the kind off the text.

- `Said::Done` and `say_done`: a toast.
- `Said::Stays` and a plain `set_status`: the status line, until
  something replaces it. That is progress, a warning, and a failure.

A word with a tail of what was left off ("pasted to 2 of 3 frames; 1
could not be written") is still a warning, through `done_unless`, and
stays on the line.

Whether the other warnings and failures should be toasts too is a
separate question. They stay up on purpose, so they would need a longer time
or a way to keep them, and each of about four hundred call sites
would have to say which kind it is.

## Finished words that were still on the line

Eight call sites said a finished action's words with a plain
`set_status`, so the words stayed until replaced. They go through
`say_done` now and are toasts like the rest: "{name} is ready" (a
model's download and the film data's), "the lens profiles are ready",
"filter saved as {name}", "deleted the saved filter {name}", "{name}
restored" (History's two other paths, the first already was one), and
"move canceled" (the chooser's and the confirm sheet's).

## A mark's word

In Cull (Library's Loupe and Compare) a mark's word went over the
picture for 1.2 seconds in a plate of its own: a rating, flag, or
label key's ("2 stars", "Pick", "Red"), a keyword's, a title's, a
capture time's, and a position's. Over Library's grid and the
lightbox the plate is not drawn, so the same key said nothing there,
nor anywhere out of Cull. Now the word is a toast in every view, and
the plate over the picture is gone. In the develop view the frame's
badge still flashes after a key.

A position's paste and clear say their own toast ("pasted the
position of {name} onto {n} frames", "No position") in place of the
key's word, and Copy position says "copied the position of {name}" or
that the frame has none. Cull's shorter words for these ("Position
copied", "No position to copy") are no longer used.

A mark's toast is in a slot (`toast::Slot`) for its kind. The next
word of the same kind takes the last one's toast down, so 1, 2, 3
pressed in a row shows "3 stars" and not three toasts. A rating and
a flag are different slots and both stay up. The toast stays up
four seconds where the plate stayed 1.2, and a slot keeps a culler
who presses on from reading a stale one.

An undo or a redo of a mark ("Undo: Unflagged") was over the picture
in Cull and on the status line until replaced out of it. It is a
toast now in every view, in the mark's own slot, so it replaces the
toast for the action just undone.

A mark that takes frames out of the filtered list ("IMG_0001 rated 0
and hidden by the filter (1 star or more); Clear the filter to see
it") was on the status line until replaced. It is a warning toast
now, up eight seconds, in the mark's slot, and off the status line.
The mark's own word does not go up as well. It is the first warning
put up as a toast.

## The status line under a toast

`say_done` sets the status line to what it stands on and pushes the
toast. It used to do the first of those four seconds later. So a
finished word still takes the progress line of the action it ends
("choosing a folder to open...") off at once, and never brings back
an earlier word.

A develop's landing with a finished word in it (`plate::landed`)
puts the word up as a toast and the line without it on the status
line. The words were joined before, as "Muted Slide applied; no
denoise: no version for it".

An undo, a redo, a history row, or a reset takes the last finished
word's toast down (`plate::take_down`), as it took the word off the
line before. The word may no longer describe the state on screen.

## The toasts

`toast::Toasts` belongs to the window (`State::window`). Each toast
has its own timer, so two said a second apart go down a second apart.
At most three are up, the newest lowest, and one more takes the
oldest down. The same words said again go to the bottom with their
time started over. A develop that lands its words on the first round
and again on the settle shows one toast.

`ToastHost` is laid over the view between the side panels and above
the filmstrip. Only a toast itself takes the pointer, so a click
beside one reaches the picture or the grid. A sheet is drawn over the
toasts, as over the rest of the window. Over a sheet, a toast still up
from the action before could cover one of the sheet's controls and
take its click. Its words are
in the theme's medium size (13 px) and wrap inside a toast 420 px
wide at most. A toast has a close button, named "Dismiss" for a
screen reader, and its words are read as text.

A toast is of a kind (`toast::Kind`): a finished action's words, a
warning, or a failure. A warning and a failure have a mark and a
border in their color and stay up eight seconds, since they say why
something did not happen. A frame hidden by the filter is the only
warning put up as a toast, and nothing puts up a failure yet. That
kind is there so the first failure better said as a toast does not
need the component changed.

## Tests

`toast::tests` covers the queue: a toast's time, each toast's own
clock, the longer time of a warning and a failure, the same words
said again, the oldest taken down, a slot's last toast taken down, and the close
button. `cull::tests` covers a key's toast in and out of Cull, its
undo, and the warning for a frame hidden by the filter.
`history::tests` covers a mark's undo and redo. `plate::tests` and
the before and after view's tests in
`beside` cover what the status line says under a toast. The tests
that read a finished word off the status line now read it off the
newest toast (`testing::toast`).
