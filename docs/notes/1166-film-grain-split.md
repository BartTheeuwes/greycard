# §1166. The film grain's luma and chroma apart (2026-12-31)

A color film draws a random grain in each of its three dye layers, so
its grain is colored, and the Film section's one Grain amount scales all
of it. **Split grain**, under that slider, gives the grain's brightness
and its color an amount each. It is off by default, and off the print is
what it was, to the bit.

## What is brightness and what is color

The obvious split is of the density: the part of the grain common to the
three dyes, and what is left in each. We measured it on five real stocks
before building it, and it does not do what the sliders would say. A
print's luminance is about 0.3 cyan, 0.6 magenta, and 0.1 yellow, not a
third of each, so on a grey 55 to 69% of the grain's brightness stays in
the "color" part. Color grain alone would still look like grain.

So we weigh the dyes as the print does. When the film is set up, we move
each layer's density a little about a middle grey and read what the print
does: how much each layer weighs in the luminance (`w`), and the change
of density that moves the luminance and leaves the color alone (`n`,
scaled so `w · n` is 1). A density change `x` then has the brightness
`w · x`, which `n (w · x)` carries, and the rest is color. At that grey
it is exact to the first order.

The grey is the one that prints to a middle tone (the luminance a film's
exposure is matched to, L\* 59), found by halving. It is not the scene's
mid grey: the film's Exposure moves where that prints, and at −3 it is
near black, on the paper's toe, whose balance says nothing of the tones
that show. Read there, no chroma left Portra 400 more color noise than
the whole grain has.

One pair of weights serves every tone, and the balance of a film on a
paper drifts along the greys. Over an Exposure of −3 to +3, on greys that
print from L\* 25 to 80, Portra 400, Gold 200, and Velvia 50 keep at most
5% of the color noise with no chroma and 9% of the brightness noise with
no luma. Nearer black or white, where the grain is weak, it is up to 27%
and 13%. The worst pair we know of, Vision3 500T on Crystal Archive Type
II at −3, keeps 29% of the color at L\* 27 and 60% at L\* 6.

A strong color prints one layer on its curve's toe, and more is left of
each in the other (below). Weights for each color would need a table for each film and paper on
both the CPU and the GPU; we left that.

## How it meets the amounts

An amount has two rules, a blend up to 100% and a wider swing past it
([§1042](1042-film-halation-and-grain-amounts.md)), and the split keeps
both by not touching them. The print's density is the brightness of the
picture grained at the one amount and the color of the picture grained
at the other, each made as the one amount makes it. So the softening
that comes with the grain is split too: Luma softens the picture's
brightness, and Chroma its color.

Both come off the same random numbers, so the pattern stays put as
either slider moves. Where both amounts are at or under 100% one draw
serves both; past it the layers are drawn once for each swing, and the
grain takes about twice as long. With the two amounts alike the stage is
the unsplit one and runs its code: the split is never left to cancel out
in arithmetic.

The weights come from the model, which uses the platform's own math
library, so a split grain is the same over tiles and threads but may
differ in a last bit between platforms, as the picture before it does.

The GPU needed no new kernel: the blend is the scatter's, and the sums
are the bounces' kernel without its division. The brightness is gathered
into one plane as each dye is made, so a print still holds nine planes.

## Black and white

A black and white film has one emulsion, and a color film on black and
white paper one color, so there is no color to split. The switch and
Chroma are dimmed there and keep what they hold, as the Paper menu does
for a slide, and Luma is the whole grain. The Effects tab's GRAIN section
rests while the film lays any grain that shows: with Luma at 0% on such a
print, it is back.

## Measured

`crates/greycard-film/tests/grain_split.rs`, ignored as it reads the film
download: the whole print, every pass on, at a 24 MP frame's pitch, in
CIE L\*a\*b\* against the print without grain.

On a mid grey patch, each noise against the unsplit grain's:

| Luma, chroma | L\* noise | a\*b\* noise |
|---|---|---|
| 100, 50 | 100% | 50% |
| 100, 0 | 100% | 1% |
| 50, 100 | 50% | 100% |
| 0, 100 | 2 to 3% | 100 to 101% |

For Portra 400 on Portra Endura that is 2.77 L\* and 9.13 a\*b\*
unsplit, and 0.07 a\*b\* with no chroma.

The mean moves no further than the unsplit grain moves it, which is up
to 0.5 L\* (Velvia 50) and 0.4 a\* on these stocks. With chroma at 0 the
mean stays within 0.04 of neutral. With chroma at 200% it moves by up to
1.1 (Portra 400, in b\*), as the paper's curve bends a wider swing.

On a ramp of six strong hues over five stops, 26 to 32% of the a\*b\*
noise is left with chroma at 0, and 22 to 34% of the L\* noise with luma
at 0. Those are averages, and single colors are worse: a deep red, a stop
and a half under, keeps 66% and 64% on Portra 400, and 83% and 72% on
Provia 400X, the worst we measured with chroma at 0. A magenta there
keeps 74% of its L\* noise on Provia. A skin tone keeps 9 to 15% at mid
grey's level, and up to 32% and 40% a stop and a half either side. Part of the first is not the split's: a color that gets lighter
or darker moves in a\*b\* too.

## In the file

One number, `film.grain_color_amount`, left out where the grain is not
split. The switch and the amount from before are then the brightness's.
Turning the split off drops the number: what is hidden does nothing, and
the split starts again from the Grain amount, with no jump.
Any number holds feature level 49, the two amounts alike among them,
since a build before it would drop the split on a write.
