# §955. A filter on the lens, and a neutral black and white print

Two things §953 left open for black and white film: the colored
filter a photographer puts on the lens, and the warm print a black
and white negative makes on a color paper, the only papers the data
has.

**The filter scales the film's sensitivity before the exposure table
is built.** `film.filter` is None, Yellow, Orange, Red, Green, or
Blue. The curves are our own model, logistic edges: yellow, orange,
and red pass above 500, 550, and 595 nm; green passes between 480 and
590 nm; blue passes below 505 nm. They are not a maker's measured
curves, and green and blue lack a real filter's far-red leak. The
filter is normalized so a neutral grey keeps its exposure, as a meter
reading through the lens would have it: the mean of the three layers'
exposure to grey is held. On a black and white stock grey is exact;
on a color stock grey takes the filter's tint, as in life. The GPU
reads the same table, so it follows with no shader change. None keeps
the old table untouched. The edit takes level 32.

**A black and white negative on a color paper is printed neutral, in
two steps.** First we solve the enlarger's magenta, yellow, and print
exposure so the matched mid grey prints neutral, as a printer would
dial it in; the solve is made with the enlarger and kept with it. On
Double-X that takes the worst tint across the tones from 10 to 26
(CIEDE2000 from neutral) to between 1 and 7, by the paper: the
shadows and highlights still cross. So, second, the print's color is
dropped in XYZ under the paper's viewing light, its brightness kept,
which leaves under 0.05 everywhere. A print of a black and white
negative is a grey picture; the paper's curve still shapes its tones.
Color stocks take neither step, and a reversal stock is scanned, not
printed. Where the solve cannot reach neutral it falls back to the
paper's own filters and the second step still holds.

The figures are from the three profiles we test with locally; none of
their numbers, nor another program's filter values, is in the tree.
