# §1134. A film's print from the picture before it (2026-12-29)

With a film on, the Exposure acts before it, and the tone sliders are to
follow. A move of any of them prints the film again. We left the print's
own passes alone and cut the work around them.

**While a slider is held** the print is of the picture reduced to about
the size it is seen at (§934). The picture it prints now stays on the
card through the drag, the print is written straight into the texture the
window draws, and only the guide's coarse cells are read back. Before, a
move ran the Detail section again, sent the picture up, read the print
back, and sent it up once more. What the drag shows is the same reduced
print as before.

**At the release** the whole frame is printed, and the picture is the one
a develop from nothing makes, to the bit.

- The window's walk with a device lent keeps the picture the film prints
  (`Keep::Developed`), so a move of the Exposure or of the film starts
  there. It used to run the Detail section and the sharpen again. A move
  of anything before that picture makes it again, as ever.
- The print is written on the card as the window's texture beside the
  copy read back (`film_print_shown`), so it is not made half floats in
  memory and sent up again. The texture is what `Halves::from_image` of
  the copy is, to the bit.
- The print is still read back, since the guide at rest is measured from
  it in memory. The cells the card makes differ by about a millionth of
  a stop: good enough for a drag, not for a picture we promise exact.

A frame under a film on the card then holds twelve bytes a pixel in
memory, the picture before the print, where it held eight, the print's
half floats. A save reads the print from the texture. Where the CPU
prints, with a device lent or without, nothing changes.

**What we tried and left out.** Most of a print is blurs, the halation's
and the couplers'. Reading each workgroup's span once into shared memory,
rather than every tap from the texture, gives the same sums with a
fraction of the reads, but on the software renderer it was a fifth to
two fifths slower, and we had no real card to say otherwise. Skipping the
mirroring away from the edges was lost in the noise. The blurs are as
they were.
