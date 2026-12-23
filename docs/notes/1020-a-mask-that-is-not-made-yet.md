# §1020. A mask that is not made yet (2026-12-22)

A learned shape (Subject, Background, Sky, a Landscape kind, a People
part, Depth) is in the edit the moment its button is pressed, and its
raster comes from the worker seconds later. Between the two the shape
drew as nothing and only the status line said why ("finding the sky"),
with no movement beside it and nothing on the shape itself: the mask's
sliders did nothing and the panel looked finished.

**What waits.** A shape waits while its ask is out and unanswered
(`panel::mask::pending`): in `develop.asked`, not in `masks_failed`,
which the row's warning says already, and not in `quiet`. The quiet
asks are a raster kept drawn across a reopen and asked for again, and
a try again of one that failed; the user is shown nothing of either,
here as on the status line. A Depth shape waits while the frame's one
map is out, whichever Depth shape asked. A shape whose model is still
to be downloaded does not wait in this sense: the offer and the
download say so themselves.

**Where it shows.** Three places, all from one function run after the
draw's asks (`show_pending`), so a shape just added says so on the
frame that asked for it:

- its row among the mask's shapes, a throbber where a failed shape
  has its warning: a quarter of a ring in the accent turning once a
  second, as the jobs' ring turns while it cannot say how far it is;
- its mask's row in the ADJUSTMENTS list, the same throbber, since
  the shapes' list shows only the chosen mask's and can be folded
  away;
- the status line's bar, which until now ran for a develop alone. It
  also runs while the picture is looked over for the Landscape button
  or the People menu (`finding`), from the moment the worker is asked
  and not while the press waits on a download.

The throbbers are read by a screen reader as the row's description, "This
mask is being made." Nothing is painted over the picture: the mask's
overlay goes up when the find lands, and anything before it would be
in the way of the picture.

The lines that say a find is under way end in three dots now
("finding the sky..."), as `docs/ui-words.md` asks of work in
progress.

**The masks of other frames.** A paste or a sync of a learned mask
onto many frames leaves each frame's raster to be made for its
pictures (`Job::MasksFor`), behind everything else and only while no
frame is open in the editor. Nothing said it was going on. The worker
now says how many frames still wait as it takes one up and as it puts
one down (`Outcome::MasksWaiting`), and the window keeps one row for
them on the jobs list, "Find masks on other frames": its total grows
by the frames queued since it began, a frame made or found wanting
counts as done, and it ends when none is left. While a frame is open
the queue is held, and the row waits, dimmed, as a job queued behind
another does (`Job::held`), counted among the pending beside the ring.
It has no Stop: each frame is seconds, and the queue gives way to the
editor by itself.

A frame whose masks could not be made (a model missing) counts as
done without turning the row red; the log has why, and the frame is
asked again when a model is fetched.

**A shape's row lights its shape all the way across.** The row's
hover paints its shape alone in red, but its switch, its invert and
its × were beside the row's touch area, not inside it, so the paint
went as the pointer reached one of them, and an invert pressed there
could not be judged without moving off the button and back. They are
inside it now, as a mask's row has its switch and bin, and the row
keeps its hover over them. The switch's press also refreshes only its
own list, as the invert's does, since the whole panel shown again
makes the rows anew and the one under the pointer loses its hover.
