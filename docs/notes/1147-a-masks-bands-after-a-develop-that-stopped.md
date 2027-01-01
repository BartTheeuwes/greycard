# §1147. A mask's bands after a develop that stopped (2026-12-30)

Move the white balance of a photo whose mask has Texture, and move the
sharpen before that develop is done: the mask's Texture was gone, and
stayed gone through every move of the sharpen.

**Why.** On a device the masks' bands are made on a thread beside the
walk, and are kept when the walk ends. The picture before the sharpen is
kept as the walk passes it, before the bands have landed, so its point
holds none. A walk that starts there takes the bands kept beside it.
Where the first walk stopped at the sharpen, for a newer develop or for
want of room on the card, its bands went with it. The next walk started
past their tap, found none, and drew the mask without its Texture,
Clarity, Structure, and Dehaze.

**The rule.** A point past the bands' tap serves a walk only where the
bands are to be had, in the point or beside it (`Kept::point_serves`).
Else the walk starts at the patched picture and makes them. That costs
the bands once, after a develop that stopped. With the global Detail
section, its dehaze, or the effects on, those steps lie between the
patched picture and the sharpen, and run again too. The patched picture
itself is not made again.

The CPU's walk was never wrong: it keeps no point between the bands and
its end that a develop starts from.
