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

A click that takes away on what a later click put in, a second flower, takes all
of it (`Begun::put_in`), up to three tenths of the mask, and a click there has it
back. Asking SAM for a part of it first, a leaf, was tried on 17 such pieces in 8
photos: the click took a third of the piece in the median, and nothing of three,
where this takes .98, and one more seldom had it back. So a part of one
is for a brush.

How much one click may change is held to the size of the mask, or a click on a
missing foot could bring in the floor. Among clicks alone that also stopped a
second thing larger than the first, the trousers after the shirt. So such a
click may begin a thing of its own as a first click does (`Change::Another`),
and what was there stays. It is told what a first click is not: that the shirt
was meant without the rest. So an answer beside the mask goes before one with the
mask in it, though SAM often rates the person .9 and the trousers .4. Where every
answer has the mask in it, the mask was a part, a button and then the shirt, and
the whole is taken. A box says how much is meant, so in one nothing is begun; a
click outside every box is an object of its own already.

Waiting until every answer is too large to be a change was not enough. The click
is also asked about in a close view, 512 pixels of the frame across, which finds
the strap a bag is missing. On a coat in a 24 MP picture it finds a fold, a small
piece and so a change that is allowed, and the coat was never asked for. Size
does not tell the two apart, and SAM's own rating mostly does: .7 to .95 for a
strap or the other shoe, 0 to .5 for a fold. So before a piece rated under .6, or
one that goes on past the side of its view, a thing beside the mask is looked for
on the whole frame, and it goes first unless SAM is much less sure of it still.
Where SAM is sure of the piece only a thing that looks the same in that view may
replace it: the whole of a wire or a coat, and not the sky the wire is in.

A missing piece in front of something SAM knows well can still bring that in: a
click on part of a purse brought in the person who has it, the only thing SAM was
sure of there. And a garment clicked after a bag can bring in the whole person,
as SAM's person has no bag in it. It did in 6 of 12 pairs, all garments a first
click takes the person for too, and in none of 14 after another garment or a shoe,
which SAM's person does have. That click is undone, and a box or a brush does it.

A thing SAM sees in parts still comes in parts: half an open coat, one trouser
leg, the upper half of a globe with a seam. SAM is as sure of those as of a
second shoe, which goes the same way and is right, so the part is added and a
click more adds the rest.

One click is on a part, on what that is a part of, and on the whole thing, and
SAM often rates the three all but alike. The larger is taken then. The outlines
that was set on are of whole things, so they do not say what it costs someone
after a part, who has a box and the clicks that take away.

## Fine edges

**On an Object**, the Subject model (BiRefNet lite) looks at the part of the
picture SAM's mask is in, and gives the edge: twigs, hair, and the gaps between
them, which are finer than SAM's cells. It cannot be told what is meant, so its
matte is held to the mask. It counts only where it saw the same thing; it gives
the edge only where its subject ends near the mask's; and what it leaves out
goes only where that is the background's color (`object::edge`). Without the
model, or where it sees something else, the mask keeps SAM's edge. A piece or a
second thing that a later click finds has its edge drawn the same way, by
itself. It keeps SAM's where the finer one leaves out the very place that was
clicked. What a click fills, gives back, or finds by its color alone has none
drawn.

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

`fine` is a field of the three shapes, left out when it is off, at level 43. A
Subject or a Background saved before has it off and is the same mask as it was.
New ones start with it off too: it loads a second model and takes seconds where
the plain mask takes one, and what is gained shows on hair and twigs more than
on most things. The switch in the shape's card is remembered from one session to
the next (`settings.object_fine`, and `subject_fine` for a Subject and a
Background), so whoever likes them turns them on once.

An Object's mask is another even with it off, since the close look and the
clicks are not a choice: a saved one is made again with its own clicks when
its picture is next opened or exported (`key::OBJECT_PIPELINE`). A brush
painted to mend the old edge stays, and may show at the new one.

## While it runs

The mask last made stays up while a click more is worked out, one is taken back,
or the fine edges are switched (`panel::mask::stays_up`). An Object is known for
the same one by its first click or its first box. Where the new one failed the
last is off the picture until it is tried again, as an export has none then. A
film's print keeps that mask's light until a new one is made.

The mask with SAM's edge is shown while the finer one is drawn
(`Outcome::MaskSoFar`), over the one before only where every click is in it. A
click made meanwhile leaves it up, and the finer one when it lands late is drawn
too, until the mask with that click in it is there (`panel::mask::landed_late`).
And an ask nobody waits for any more is let go before its next long run
(`worker::masks::no_longer`). One more click goes on from the mask before it,
so it lets nothing go.
