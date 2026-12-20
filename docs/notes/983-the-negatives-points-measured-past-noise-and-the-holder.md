# §983. The negative's points measured past noise and the holder

§937's automatic black and white points were the 0.1th and 99.9th
percentiles of density over every pixel, inside the crop where one
is set. A camera scan of a color negative showed two ways that
fails.

## Noise set the white

A negative's blue is dim: under the orange mask the base reads about
a quarter of the red's, and a dense highlight a thirtieth of that.
At full size a few samples in ten thousand of such a blue are zero
or at the floor, from noise and the demosaic, and each reads as
density 4. Read pixel by pixel, they are the blue's densest content,
and its white landed at 1.96 where its picture's densest is 1.33:
a yellow-green cast. Plain noise does the same in a milder way: the
log of a noisy small number leans dense, so the percentiles widen
with noise, and most in the densest, dimmest channel.

We now read the points off the picture box-averaged into a grid of
512 cells along the long edge, averaged in transmittance as the scan
light adds up. Averaging before the log removes the lean; a stray
zero is one of some two hundred pixels in its cell at 36 megapixels.
On the scan, the blue's 99.9th percentile falls as the box grows
and settles from a box of 8 pixels on; red and green move by under
0.01. A grid of the frame's shares, rather than a box of so many
pixels, is the same cells at every size, so the viewport's picture
and a full-size export measure the same thing: a test holds a
picture binned by 2 and 3 to its full-size points within 0.02.

Why this suits thin and dense negatives alike: on a thin negative
the transmittance is high and the noise small next to it, so the
average changes nothing a percentile would see; on a dense one the
noise is large next to the signal and the average is what keeps it
out. Leaving floor samples out alone would not do: noise lifts the
white well above the floor too. A median would be robust as well,
but it does not add up light as the scan does, and a mean of cells
is one pass.

The price: bright detail smaller than a cell, about 14 pixels at 36
megapixels, no longer sets the white. Street lights or stars in a
night frame used to: read pixel by pixel, such a frame's white sat
at their density, near 1.5; on the grid they are averaged with the
dark around them, the white falls to the frame's broad highlights
(about 0.35 to 0.45 in one we tried), and the frame renders much
brighter, the lights past white. That is the trade we chose: a 0.1
percent percentile is meant to be set by a tenth of a percent of
the picture, not by a few pixels.

## The holder set the points

With no crop, a scan in a black film holder reads the holder at 3 to
4 of density, a third of the frame here, and the white lands on it:
the picture comes out nearly black. Inside the holder there are a
dense lip, a clear unexposed border, and a sliver of light past the
film's edge.

Each cell is read against the frame's clearest film (the 99.9th
percentile of the cells' transmittance, not the base, so a fallback
base finds the holder too). A cell 2.5 or more denser in every
channel is the holder: a color negative's densest content stays
under that in red and green. More than 0.05 brighter in any channel
is light past the film; within 0.15 in every channel is clear film.
In a holder, with no crop, the clearest film is read a second time
from the cells inside the rectangle the holder leaves, short of a
band of 3 percent along its sides: a band of light past the film
along the holder's edge, often more of the frame than the percentile
reaches, would otherwise stand for the clearest film, the clear
border would not be found against it, and the border would set the
black.

The holder's cells are never measured. When they are at least a
thousandth of the frame, and no crop is set, we look for the picture
area: lines are peeled from each side while half their cells are the
holder or light past the film; a band of 3 percent is left out
inside every side, for the blurred edge and a lip; then lines nine
tenths clear are peeled as the border, up to 8 percent of the side,
and another band inside it. When no line is the holder's (its
corners alone show, say), there is no rectangle to trim inside, but
its edge is as blurred: the cells within the same band of any holder
cell are left out, and nothing else. An area under a tenth of the
frame is not trusted, and the frame is measured whole. Only the
statistics leave these out; the conversion converts the whole
picture.

## What remains

A crop that takes in a sliver of the holder is not searched; the
crop is taken as the person's word. Light past the film along the
holder's edge is found while it stays within the 3 percent band
inside the holder's rectangle, whatever share of the frame it is;
wider, or light through the film inside the picture area (pinholes,
a torn edge) over a thousandth of the area, stands for the clearest
film, and a clear border is then not recognized and sets the black,
as before. Under a thousandth, such light is left out. A slightly
turned holder's edge is a few cells wide, which the 3 percent band
covers; a frame turned much more is not squared.
