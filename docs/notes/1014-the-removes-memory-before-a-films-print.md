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
- **A drag keeps them.** Its quick print is a small fraction of the
  frame, and is asked for at its own size.

The cost is the next removal's load, about nine seconds against the
seventy or so it runs. With a film on and more than one fill queued,
each fill may pay it, since each round prints the whole frame.

## Run

On the 24 GB Mac with the 102 MP frame, the footprint read about once a
second: a print with no remove loaded peaked at 19 GB, and the print
straight after a removal at 18, where it had reached 23. The sessions
went just before it. Two whole prints after that peaked at 18 and 19 GB,
and the process came back to 13 at rest. The next removal's load was not
timed.

## What is left

The shelf of frames left is not charged for the print. Charging it would
leave no shelf at 102 MP on 24 GB, and every return to a frame would
decode again. The print itself still holds up to 96 bytes a pixel, and
is most of those 19 GB for its four or five seconds; made in
bands, with an overlap for the halation and the blurs, it would hold a
fraction of that.
