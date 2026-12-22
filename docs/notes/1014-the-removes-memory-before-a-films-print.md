# §1014. The remove's memory given back before a film's print

On a 24 GB Mac with a 102 MP frame open, a generative remove and then a
film took the process to 23 GB. Two large holders met. The remove keeps
its UNet open between fills, and with what ONNX Runtime's WebGPU context
caches for it, that is about 8.6 GiB. A film's whole print asks for 96
bytes a pixel at its peak, 9.1 GiB at that size.

Each has a guard, and neither saw the other:

- The print asks the card for room first (`ai::op_room`). Unified memory
  has no free figure, so there the print always runs.
- The remove's sessions are looked at when a round of fills is over and
  when the frame is left (§826). At a round's end they are kept short of
  real pressure, so that several removals in a row load the UNet once.
  On leaving, they were kept because another model's session shared the
  context, and letting the remove's go alone returns nothing.

## What we did

The walk tells the models before the device prints a film
(`Models::film_ahead`), with what the print holds. On unified memory,
where a removal has run since its sessions last went, the worker lets
every WebGPU session go if the print does not fit beside them.

- **Both figures are asked.** The system said it could give 9 to 14 GiB
  through all of this, because a Mac counts what it could compress as
  free. So the editor's own account (§826) is asked as well, and either
  one short is enough.
- **Every WebGPU session, not the remove's alone**, for the reason
  above. The worker's other models are lent to each develop for it, as
  they were to a round of fills. Core ML's sessions stay.
- **A set's export too.** It runs on models of its own, while the UNet
  a removal in the window left open is one a process, so its print has
  the window's models at hand to let go, and the open frame, held all
  the while, is counted against it.
- **A drag asks at its own size.** Its quick print is a small fraction
  of the frame, so with room beside the sessions they stay. On the
  machine above there is none, and the first print of any size lets
  them go.

The cost is the next removal's load, nine to fourteen seconds against
the seventy or so it runs, part of it ahead of the fill. With a film on
and more than one fill queued, each fill may pay it, since each round
prints the whole frame.

## Run

On the 24 GB Mac with the 102 MP frame, the footprint read about once a
second: a print with no remove loaded peaked at 19 GB, and the print
straight after a removal at 18, where it had reached 23. The sessions
went just before it. Two whole prints after that peaked at 18 and 19 GB,
and the process came back to 13 at rest. The next removal's UNet took
13.7 s to open, ahead of its fill and beside a print. A set's export
after a removal has been run only where the open frame's own print had
let the sessions go already; the export letting them go is the tests'.

## What is left

The shelf of frames left is not charged for the print. Charging it would
leave no shelf at 102 MP on 24 GB, and every return to a frame would
decode again.

The UNet opened ahead of a removal can still meet a print: it is opened
while the develop before the fill prints, with the shelf not yet let go,
and the process stood at 18 to 19 GB for some eight seconds.
