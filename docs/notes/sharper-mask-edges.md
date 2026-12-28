# Sharper Object, Subject, and Background masks

An Object mask was soft and wide round anything small in the frame, a click
after the first often did nothing, and a Subject's edge had a halo on solid
things. Each has a cause of its own, and a part of this change to itself.

## An Object looked at close up

SAM answers on a square of 256 cells whatever it is shown. An object a tenth
of the frame across gets 25 of them, and an edge a cell or two wide is a halo
on the picture. So a small object is looked at again in a crop of the
picture's own pixels, two and a half times its size: round its box, or, for a
click, round what the first look found (`greycard_ai::object`). The answer is
held to the crop's own color edges by the guided filter and laid back where
it was cut from. A crop most of the frame across is not taken, since it would
show SAM what it has seen.

The crop's place and size are rounded to a coarse grid, so a click that moves
what was found by a little finds the crop it had, and its embedding.

## Each click changes the place it is on

SAM asked of all the clicks at once gives another mask each time: a click
could undo an earlier one, or do nothing because the model had left that place
out for all that. Now the first box or click says what the object is, and each
one after it changes the place it is on and nothing else (`object::clicks`). A
click that takes away has nothing to take from alone, so it asks for no mask.

One click is on a part, on what that is a part of, and on the whole thing, and
SAM often rates the three all but alike. The larger is taken then. The outlines
that was set on are of whole things, so they do not say what it costs someone
after a part, who has a box and the clicks that take away.

## Fine edges

**On an Object**, the Subject model (BiRefNet lite) looks at the part of the
picture SAM's mask is in, and gives the edge: twigs, hair, and the gaps
between them, which are finer than SAM's cells. It cannot be told what is
meant, so its matte is held to the mask. It counts only where it saw the same
thing; it gives the edge only where its subject ends near the mask's; and what
it leaves out goes only where that is the background's color
(`object::edge`). Without the model, or where it sees something else, the
mask keeps SAM's edge.

**On a Subject or a Background**, most of the softness was not the model's but
the guided filter's over all of its matte. The filter is there for hair, whose
strands are finer than a cell of the model, and on everything else it only
blurs an edge that came out clean. It is kept to where the matte is undecided
over a wide band, and there each pixel is also told subject from background by
its color (`greycard_ai::hair`).

A subject small in the frame is looked at again close up, as an Object is, and
the second matte is held to the first. A second pass at full resolution was
tried before and was worse. This one is taken only where the part looked at is
under three quarters of the frame's longer side across, since past that it
sees what the first did. Where the two disagree on what the subject is, the
first stands.

## Older edits, and the format

`fine` is a field of the three shapes, left out when it is off, at level 43.
A Subject or a Background saved before has it off and is the same mask as it
was. New ones start with it on, and the switch in the shape's card is
remembered for the session.

An Object's mask is another even with it off, since the close look and the
clicks are not a choice: a saved one is made again with its own clicks when
its picture is next opened or exported (`key::OBJECT_PIPELINE`). A brush
painted to mend the old edge stays, and may show at the new one.

## While it runs

The mask with SAM's edge is shown while the finer one is drawn
(`Outcome::MaskSoFar`), and an ask nobody waits for any more is let go before
its next long run (`worker::masks::no_longer`). One more click goes on from
the mask before it, so it lets nothing go.
