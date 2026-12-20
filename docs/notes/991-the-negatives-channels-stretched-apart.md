# §991. The negative's channels stretched apart

With §983's points, a camera scan of a color negative still showed
two faults that did not come from the points: purple shadows, and a
field of yellow specks in the sky and on a white tent.

## Purple shadows: one gamma for three channels

§937 turned density into scene light with one gamma for all three
channels, `10^(d / GAMMA)`, and set each channel's black and white
in that light. A film's channels need not share a contrast. Over
grey patches of the scan, red's density rose 0.765 as fast as
green's, and blue's 0.879 as fast, 0.334 above it. Stretched with
green's gamma, red's shadows came out 1.7 times green's: a grey pan
read red at 3.3 times green in the export.

The points already know each channel's contrast: the span from black
to white is the channel's density range over the same picture. We
now normalize each channel's density between its own points and
apply one curve, of green's contrast, to all three:

```text
s = (white_g - black_g) / GAMMA
e = s * (d + shift - black) / (white - black)        measured points
e = s * (d - black) / (white - black) + shift / GAMMA   manual points
positive = (10^e - 1) / (10^s - 1)
```

`d` is density over the base, `shift` the balance and exposure in
density. Black maps to 0, white to 1, past white rises unclipped and
under black holds at 0, as before. Green is the reference because it
carries most of the light, and because a fixed reference keeps one
channel's points from changing another's curve; a median of the
three spans would switch reference as points move.

When the three spans are equal, as manual linked points and black and
white film always are, the slope is `1 / GAMMA` and this is §937's
formula, rearranged. So the change is for color film on auto or
unlinked points.

The sliders. Measured points are measured with the shift, as before,
so it cancels: under Auto, balance and exposure still move nothing
visible. Manual points stand in the film's density and the shift is
added after the normalization, so a stop is a stop in every channel
whatever its span. Putting the shift inside the normalization would
have made a stop of red balance 1.3 stops on this film.

An exponent is held at 15: manual spans far apart (0.05 against 4)
would otherwise overflow.

On the scan, red settled at once: the grey patches read red at 0.7
to 0.9 of green, from 2.75 to 3.4. Blue did not: its 0.1th-percentile
black sat 0.09 under where grey would put it, and its white above,
both set by colored content (the yellow of a bottle and sand thin in
blue, a sky and a shirt dense in it). The shadows read navy, blue 2.3
to 4.0 times green.

## The points through the neutral axis

On color film we now set red's and blue's measured points toward
the film's neutral axis, from green's, which stay its percentiles:
grey at green's black is black in all three, and likewise at white.
The axis is red's and blue's density each as a line against green's,
fitted over the same cells the points are read from, so the crop,
the holder and its band, light past the film, and the reduced
picture are as for the points.

Grey lies along a line; colored content lies off it. Each fit goes
through the medians of 16 bands of green's range, so a wide shadow
weighs no more than a highlight, by Theil-Sen (the median of the
pairwise slopes), so one band bent off the line, the film's toe in
the deepest shadows, does not tilt it. A cell is near a line within
0.03 of density, about twice a cell's own scatter on the scan. Before
any fit, the candidates are the cells near the line through the
channel's percentile points:

1. Each channel alone, from that line, three times. Red settles; blue
   stays near its percentiles, because its colored cells lie along
   the same line.
2. Each channel from the cells near the other's line: a sky's or a
   shirt's cells sit near blue's first line but far from red's, so
   red's line picks blue's neutrals, and blue's red's.
3. Both lines from the cells near both, twice.

A step with too few cells to draw a line keeps the line it started
from, and the next steps go on. Each step used to end the fit when it
found no line, and the points fell back to the percentiles at once,
even where the last steps would have found grey: blue's percentile
line lifted 0.03 off a frame of grey sent them there in one step.

The trust in the axis is a weight from 0 to 1, and red's and blue's
points are the percentile points moved that share of the way to the
axis's: 0 is the percentile points exactly, 1 the axis's. A pass or a
fail would flip the look as a crop edge crosses a threshold: a grey
strip at 7 percent of the frame beside a blue wall moved blue's points
0.09 of density when the crop's edge moved one cell. Each test ramps
instead, across about the noise a crop of a few percent moves it by:

| test | weight 0 | weight 1 |
|---|---|---|
| share of the cells near both lines | 4 % | 7 % |
| bands of 16 filled, a band counted by its cells up to the least | 7 | 9 |
| either slope | under 0.55, over 1.6 | 0.65 to 1.4 |
| the band medians' stray (median distance) | 0.025 | 0.015 |
| farthest a point moves from its percentile | 0.25 | 0.15 |

The weight is the least of the five, not their product: each test
bounds the trust on its own, two half-met tests should not quarter it,
and the least names the one that holds it back, which the log says.
On that one fixture, stepping the crop's edge a cell at a time now
moves no point more than 0.02. On a reviewer's 7 percent strip, the
ramps with the reach's first ramp (below) moved a grey card 0.075 of
a stop a step at most, where pass or fail moved it 0.26; with the
reach's wider ramp it is 0.20 again, at one cell where the wall
behind the strip takes 0.14 of the weight and the next gives it back.

The reach is a cap on the damage a wrong axis can do, not a test that
tells a right one from a wrong one. Two sets of scenes disagreed: in
ours the walls taken for grey moved the points more than the good
scenes did, in a reviewer's the good moves were the larger (red 0.2
where a red wall set its percentile; 0.07 to 0.13 on walls taken for
grey). We first ramped it from 0.12 to 0.18; that took the axis from
the reviewer's best scenes and bought little on their walls, so it
ramps from 0.15 to 0.25. The scan moves 0.09 and keeps a weight of 1.

What remains discrete is which cells a step counts near a line: a
hard edge at 0.03. When a crop moves one cell, a step can settle on
another solution. On a reviewer's scene of mixed neutrals, grey over
40 percent of the frame beside a sky and a yellow over 30 each, blue's
percentile line lies nearer the yellow, and the fit from it settled
on the yellow or the grey by one cell: blue's line went from 0.879 x
green + 0.334 to - 0.112 and the weight from 0.88 to 0, moving the
points 0.143 of density and a grey card 0.33 stops in one step, where
the percentiles alone move it 0.04. In a forest over 95 percent of
the frame beside a grey strip, blue's first step leaves the foliage
for the grey between a crop edge 37 and 38 cells of 512 in, the
weight going from 0 to 0.29 and blue's black 0.06 of density. We
tried counting cells softly, fully within 0.02 and not past 0.04: on
our scenes it did not shrink the steps (that forest's largest went
from 0.063 to 0.080) and the stage's tests ran four times as long, so
we kept the hard edge.

Instead the fit runs from three starts a channel: the line through
its percentile points, and that line moved 0.1 either way for red and
0.15 for blue, whose colored content sets its percentiles further
from grey. Each start runs the first step, and starts that end on the
same line count once; the second and third steps run for each pair of
a red and a blue line, and each pair that ends on lines of its own is
a candidate with its own trust. The candidate from the percentile
lines counts as the one fit did. The others, its rivals, share the
weight it leaves. Each candidate stands by its share of the cells
near both its lines times its trust squared; a rival under 0.8 of the
best standing has no say, rising to an equal say at the best, so two
of nearly equal standing share and a crop that tips one past the
other moves the axis gradually. A rival counts by its trust, scaled
from none at 0.75 to all at 0.9. The lines blend by those parts.

The two rules came from the scenes. Weighed by kept share alone, a
blue wall beat the grey strips it has more cells than, at a trust of
0.13; standing by share times trust squared keeps the grey. Counted
at their whole trust, rivals took walls and foliage in light and
shade for grey once the grey left the crop, which the percentile
lines had missed: our 7 percent fixture kept 0.71 of the weight on
its wall with the strip gone, and a reviewer's forest 0.5 on its
foliage, a grey card half a stop further off than the percentiles
put it. Those rivals reach 0.5 to 0.75 of trust, a grey that the
percentile fit lost 0.88 or more. The cost is up to nine fits where
there was one: the stage on the scan takes 1.85 s against 1.67 s in a
debug build, and the stage's tests 19 s against 5.

Over 80 one-cell steps of each scene, the largest step of a point,
in density, and of a grey card, in stops, on a reviewer's 21 scenes:

| scene | percentiles | one start | three starts |
|---|---|---|---|
| neutral mixed | 0.010, 0.039 | 0.143, 0.325 | 0.015, 0.041 |
| forest, 5 % grey | 0.080, 0.450 | 0.120, 0.928 | 0.139, 0.928 |
| red wall, 8 % grey | 0.210, 1.047 | 0.238, 1.557 | 0.238, 1.557 |
| strip, 7 % | 0.010, 0.039 | 0.033, 0.203 | 0.033, 0.203 |
| strip, 20 % | 0.010, 0.039 | 0.043, 0.103 | 0.043, 0.103 |
| fog | 0.010, 0.336 | 0.010, 0.131 | 0.010, 0.131 |
| snow | 0.010, 0.023 | 0.011, 0.001 | 0.011, 0.001 |
| red concert | 0.010, 0.014 | 0.010, 0.014 | 0.010, 0.014 |
| the other 13 | 0, 0 | 0, 0 | 0, 0 |

and on ours, the points only:

| scenes | percentiles | one start | three starts |
|---|---|---|---|
| walls, neutral mixed, red wall, portrait, fog, snow | 0.010 | 0.010 | 0.010 |
| forest, 5 % grey | 0.010 | 0.063 | 0.063 |
| forest, grey strip at the left | 0.170 | 0.141 | 0.141 |
| flat forest, grey strips of 3, 5, and 8 % | 0.19 to 0.20 | 0.15 to 0.18 | 0.15 to 0.18 |

0.010 is the percentiles' own step, one bin. Neutral mixed is fixed.
In the reviewer's forest the grey now holds while its strip is in the
crop; where the strip leaves (24 cells) the axis has no weight, and
the card goes in one step where the percentiles put it, 0.93, which
one start did over two (0.93, then 0.45). What three starts leave:
the red wall's steps at 14, 21, and 25 cells, 0.054 to 0.074 of
density and 0.25 to 0.35 stops where the percentiles hold still, are
the first candidate's cells near both lines falling under the share
ramp's foot at the hard edge, its weight 0.24 to 0.34 to 0 and back,
as with one start; the 7 percent strip's 0.20 is its wall, as above;
our forest's 37 to 38 step is a rival under 0.75. A rival switch
between two populations of nearly equal standing remains, spread
over the say's ramp. Our forests show more than before the
wider reach because it lets their axes in; the percentiles alone
step 0.17 to 0.20 there as the strip leaves the crop.

The fixture history, for the record: the test of a grey ramp among a
sky 0.3 denser in blue and a yellow 0.25 thinner passed at full trust
under the first, 0.25 pass or fail. Under the 0.12 to 0.18 ramp it
failed, and we softened its colors to 0.15 and 0.12 to make it pass,
which hid what the tighter reach cost. It has its original colors
again, and its own test: the axis is found, moves blue's points past
the reach's ramp, gets 0.6 of the weight, and the grey comes out blue
1.37 times green at 0.2 down the ramp (1.87 from the percentiles
alone). The softer colors are a second test, at full trust and grey.

The weight does not catch one color in light and shade. Such a
surface lies along a line parallel to grey, and the fit takes it for
grey; the reach bounds the move from the percentiles, not from the
truth. On our synthetic scenes, a grey card's error in stops (red,
blue) against conversion through the film's true axis:

| scene | percentiles | reach 0.12 to 0.18 | now |
|---|---|---|---|
| blue wall 70 %, no grey | +0.45, -0.21 | +0.45, -0.21 | +0.45, -0.21 |
| blue wall 70 %, 30 % grey | -0.02, -0.03 | 0, 0 | 0, 0 |
| wall 85 %, blue 1.4 times grey | 0, +0.02 | 0, -0.51 | 0, -0.51 |
| wall 85 %, blue 1.6 times | 0, +0.02 | 0, -0.71 | 0, -0.71 |
| wall 85 %, blue 1.8 times | 0, +0.02 | 0, -0.62 | 0, -0.90 |
| wall 85 %, blue 2 times | 0, +0.02 | 0, -0.30 | 0, -0.93 |
| snow, blue shade | +0.32, +0.41 | +0.21, +0.27 | +0.02, +0.03 |
| forest, 5 % grey | +0.36, +0.51 | +0.36, +0.51 | +0.36, +0.51 |
| red wall, 8 % grey | -0.04, -0.03 | 0, 0 | 0, 0 |
| neutral mixed | +0.01, -0.01 | 0, 0 | 0, 0 |
| portrait | -0.13, +0.07 | -0.11, +0.05 | -0.11, +0.05 |
| fog | -0.01, -0.17 | 0, -0.14 | 0, -0.14 |

Three starts leave every row as one start did. On a reviewer's scenes
the same limit: a blue wall over 70 percent, percentiles +0.16, -1.04
and the axis +0.79, -1.35 at a weight of 1; walls over 85 percent with
blue 1.2 to 2 times grey, percentiles -0.29 in red and -0.20 to -0.66
in blue, the axis 0 in red and -0.30 to -1.20 in blue. Three starts
change two of their scenes: underwater, +2.82, -1.26 from the
percentiles, comes to +2.50, -0.63 at a weight of 1, where one start
had none; a sunset's blue goes from +0.32 to +1.30 at 0.89. Its ground,
white under tungsten, lies along a line parallel to grey, and one
start's weight of 0 came from its bands, at exactly 7, the ramp's
foot; a rival finds the same ground in more bands. Our 70 percent wall's whole axis would put the
card +0.75, -1.20 off; its reach, 0.32, holds its weight at 0. We
tried cheap guards: a narrower slope range does nothing, since a
wall's slopes are the film's; a second population parallel to the
axis shows on the scan too, 8 percent of its cells in 11 bands,
against 15 percent on the 85 percent walls; halves of the cells agree
on a wall that spans both. None separated the bad scenes from the
good ones, so we kept none.

Measured points still carry the shift, so under Auto the sliders
still move nothing visible: the cells are read after the shift, and
the lines with them.

On the scan the axis comes out red 0.769 x green - 0.009 and blue
0.938 x green + 0.290. A line through seven grey patches is red 0.765
and blue 0.872 + 0.335: red agrees; blue's fit runs 0.02 to 0.04 warmer
than the patches in the shadows, all along its cells, so it is what
the frame's near-greys say, and we did not tune the method to the
patches. The grey patches' blue to green came down from 2.3 to 4.0 to
1.35 to 2.24; with the patches' own line it would be 0.93 to 1.5 in
the same export, so part of the blue left in the shadows is the axis.
The rest is likely the shadows themselves: near black the positive
is a ratio of two small numbers, so a blue residual of about 0.02 of
density at the film's toe makes blue 1.5 times green on a patch 0.05
of green's density over black. Tent and sand are
grey within 4 percent. Blue's span shrinks with its black raised, so
the blue's grain shows a little more in the shadows.

Typing the measured points into the manual fields would not give the
same picture: the shift enters each differently, and the manual point
that matches is `measured - shift + shift / (GAMMA * slope)`, where
`slope` is the channel's exponent per density, `s / (white - black)`. An action that copies them, should one
be built, has to convert them so.

## Yellow specks: noise taken to zero

A twentieth of a percent of the blue samples in the developed picture
were at zero, nearly all alone among their neighbors, in the densest
blue: sky and tent. The camera's own demosaiced blue held almost none
there; the move into the working space takes a dim blue's noise to
zero or under. The conversion read each as the density ceiling, a
positive hundreds of times past white, and the export's downscale
rang a yellow ring around each. The bad-pixel repair works on the
mosaic, where these samples are not zero, so it is not the place.

Before the log, a sample whose value, at least the floor, times 4
stands under 6 or more of its 8 neighbors in its own channel, and at
whose pixel no other channel dips at half that, is replaced with its
neighbors' median. The numbers are from the scan. No red or green
sample in it sat under even half of 5 of its neighbors, at any scene
detail: a lens draws nothing that steep a sample or two wide, so 4
keeps a factor of two to spare. Asking 7 of 8 left 172 of the 10,990
zeros, in small clusters, each still a ring; 6 leaves 33, and takes
12 samples in 10,000 of the blue. Asking a median of the ring (5 of
8) would take a dense spot two samples wide. The other channels'
check keeps a glint or a wire one sample wide, which is dense in all
three, where these specks are blue's alone; it took nothing on the
scan. By design it takes detail one sample wide in one channel alone:
a red point a pixel across, or a line a pixel wide 0.7 denser in one
channel. On the reduced picture the viewport shows, that is saturated
thin detail 2 to 4 pixels wide at full size (red text, a neon tube,
colored lights at night), taken in the viewport only.

One pass, reading the picture as it came: eight comparisons a
sample, and a sort of eight only for the few taken. On a reduced picture a speck is averaged
into its box first, is mostly not taken, and thins its box by its
share of the light: 0.12 of density for a lone speck in a box of 2
by 2, and about 0.25 for a pair in one box, 1.6 stops of blue in
that viewport pixel. The worst differences measured were 1.60 stops
at 2 by 2, 0.91 at 3 by 3, and 0.29 at 4 by 4: sparse faint blue dots
in a sky at 50 percent zoom, invisible fit to the screen. Viewport and
export differ there by that, no longer by a speck hundreds of times
past white.

We did not add a soft cap on the positive far past white. A cap low
enough to hide a speck through a downscale would take the headroom
of real highlights that the tone tools after the stage need, and
with the specks gone nothing on the scan stands that far past white.

On the scan the sky and tent are clean but for a few rings, from the
clusters left.

## The key

Every converting edit renders differently, manual points too, so a
new marker, `negative-convert-1`, is in the key of every edit whose
section converts, and the process is 16. An edit with the section
off, or a slide, keeps its key.
