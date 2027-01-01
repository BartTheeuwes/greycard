# §1146. A mask's bands made again after a fill (2026-12-30)

A mask's Texture, Clarity, Structure, and Dehaze put back what a removal
had taken out: a ghost of the object, at -100 as at +100, and none at 0.
Opening another photo and coming back cured it.

**Why.** The window shows its picture before its fills and makes them
one a round after it (§569). The masks' bands are made of the patched
picture, so the first round's were of the picture with the object still
in it. A walk keeps the bands by the steps to that picture, and the
retouch step is the same whether its fills were made or left. The next
round took the old bands for its own. The picture the refined masks are
made against was kept the same way. An export of the open frame starts
from what the window kept, and wrote the ghost too.

**The rule.** Where the retouch runs, the walk lets go of the bands and
of the refined masks' picture. A walk that starts past the retouch keeps
them, so with the fills made a slider costs nothing more. A round that
makes a fill makes the bands once more, and so does each develop while a
fill is still to make, where it starts before the retouch: the patched
picture is not started from then. `Kept::drop_unmade` was the other
place for it, but it covers only the walks whose caller thinks of it.

The bands made on a thread beside the walk cannot bring old ones back.
That thread is started after the retouch of its own walk, its bands are
kept only at that walk's end, and a walk that ends early drops them.

**How to reach it.** A mask with Texture off 0, then a Fill; or a Fill
under such a mask made again, as after a move of the white balance.
