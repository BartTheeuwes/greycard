# §1009. The open frame's thumbnail with a film on

A save of the open frame makes its pictures from the develop in hand,
not a fresh one. Without a film, that is the developed picture the CPU
walk keeps, or, on a device, the texture on screen. A film breaks both.
It runs last, on a picture in memory. So on a device the develop ends
at the print in memory, with no texture to read back, and the
developed picture is not kept. The save found nothing and kept nothing,
and the tile showed the camera's picture. On the CPU, the kept
developed picture is the scene before the film. We keep it there so
that a move of the film walks again from it. The save made the
thumbnail from that scene, so it showed the picture without its film.

The print exists once, as the half floats sent to the window. The
window does not keep them. It uploads them and lets them go, unless the
card is lent to the worker, and then it holds the same `Arc`. So a
clone of that `Arc` held by the worker is not shared memory. It is one
more picture of the frame's size, eight bytes a pixel (about 490 MB at
61 MP). We hold it anyway, for four reasons:

- It is the print itself, as the window shows it. A second copy made
  some other way could drift from it.
- It needs no work at the develop. The reduction to the thumbnail's
  size happens on the keeping thread, at a save.
- The memory policy charges it to the open frame: eight bytes a pixel
  of memory while a film acts (`Cost::printed`).
- It goes when the next develop starts, when the frame is shelved, and
  with the frame. A fill round is the exception: it keeps the print
  until the round ends, then replaces it with its own. A develop
  without a film never holds one.

A copy reduced at the develop would cost less. But the crop is not
part of the develop, and a crop made after the develop asks for more
of the frame than that copy holds.

A drag's quick print is smaller than the frame and is not the edit's
picture, so nothing is held for it. A save then waits for the settle,
as it waits for the settle of a texture sharpened only as far as the
window showed it.
