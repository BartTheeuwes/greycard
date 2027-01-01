# §1165. Noise in clumps (2026-12-31)

A raw at ISO 51200 kept blotches of color under every denoiser (issue
1199).

**The cause.** Its noise is not each photosite's own. Neighbors of one
color share some of it, so it comes in soft clumps 4 to 16 pixels wide,
in blue most. We measure a site's noise against those same neighbors, so
what they share cancels and the level reads low. Both denoisers take that
level: they clear the fine grain and keep the clumps as detail. Whether
the camera or the decoder makes the clumps we do not know.

**What we read.** `develop::clumps` reads each color four ways. The first
three read the same for noise of a photosite's own:

- a site against its four neighbors of its color, as the noise measure
  does;
- a site against the four twice as far, where little is shared: over the
  first, "the site";
- the mean of a cell of 4 by 4 such sites (8 pixels) against the four
  cells round it, times sixteen: over the first, "the cells";
- how far what each cell differs by goes with the other colors', or
  against them: "together", the size of a correlation.

That frame reads:

| | red | green | blue |
|---|---|---|---|
| The cells | 1.39 | 1.33 | 1.77 |
| The site | 1.08 | 1.12 | 1.15 |
| Together | 0.00 | 0.01 | 0.02 |

**What we tried first.** We took green for clean and raised red and blue
where they led it at the cells. The frame's green is clumped too, so
nothing was raised. Each color now goes by its own readings.

**The gate.** Texture reads high at the cells as well, and a raw always
has some. On a noisy frame the site tells most of it apart: from one
neighbor to the next but one, texture changes by little beside the noise.
A texture that repeats every dozen pixels, corduroy or brick over most of
the frame, reads high at the site too, but it moves the colors together,
or against each other where it is dyed.
So the raise comes in with each of these:

| | nothing at | all of it at |
|---|---|---|
| Green sigma at mid grey, before the white balance | 0.012 | 0.016 |
| The site | 1.03 | 1.07 |
| The cells | 1.1 | 1.2 |
| Together | 0.2 | 0.1 |

That frame's sigma is 0.037. A full-frame body's at ISO 1600 is about
0.006, so an ordinary frame costs nothing and keeps its level to the bit.

A color is raised by what its cells read, up to five times the site's
excess and 2.5 in all. At each level we read the flattest quarter of the
32-pixel tiles, and a color's tiles are chosen by the other colors: chosen
by its own, they would be those whose noise happened to be low.

These were steps at first (site 1.05, cells 1.2), and without the last.
Stripes 14 pixels wide were then raised 2.5 times, and Profiled took more
than half their contrast; now they are not raised. And of 24 draws of one
scene with clumps at two thirds, red was raised in 11, by up to 1.26, and
not at all in 13, so a burst could change its grain from frame to frame.
It now goes from 1.04 to 1.16 over 24.

**On our raws.** 94 Bayer raws at ISO 40 to 1600, with noise put on them,
by the electrons at the white: 139 is that frame's noise, 280 about a stop
less, 700 reads 0.0165 and so is about the least that is raised in full,
and 1300 reads 0.012, the least we look at. The clumped noise is smoothed
by weights that give that frame's readings. The median of red, green, and
blue, and in brackets the most (for clumped noise the least, but for
together):

| | the cells | the site | together | raised |
|---|---|---|---|---|
| Independent, 139 | 1.01 1.02 1.01 (1.11 1.31 1.14) | 1.00 1.00 1.00 (1.09 1.15 1.06) | 0.03 0.03 0.03 (0.19 0.22 0.21) | 0 |
| Independent, 280 | 1.00 1.02 1.01 (1.15 1.39 1.22) | 1.00 1.00 1.00 (1.14 1.24 1.10) | 0.03 0.04 0.03 (0.27 0.29 0.32) | 0 |
| Independent, 440 | 1.01 1.02 1.01 (1.19 1.47 1.30) | 1.00 1.00 1.00 (1.18 1.25 1.12) | 0.05 0.06 0.04 (0.34 0.37 0.37) | 0 |
| Independent, 700 | 1.01 1.03 1.01 (1.27 1.57 1.41) | 1.00 1.00 1.00 (1.25 1.36 1.17) | 0.04 0.06 0.04 (0.44 0.45 0.46) | 0 |
| Independent, 1000 | 1.01 1.03 1.01 (1.40 1.81 1.68) | 1.00 1.01 1.00 (1.30 1.41 1.21) | 0.05 0.07 0.05 (0.50 0.52 0.54) | 0 |
| Independent, 1300 | 1.01 1.03 1.01 (1.50 2.02 1.74) | 1.00 1.01 1.00 (1.33 1.45 1.25) | 0.05 0.07 0.05 (0.56 0.57 0.59) | 0 |
| Clumped, 139 | 1.33 1.37 1.75 (1.24 1.26 1.58) | 1.08 1.11 1.13 (1.06 1.08 1.10) | 0.02 0.03 0.02 (0.14 0.17 0.14) | 94 |
| Clumped, 280 | 1.35 1.38 1.79 (1.26 1.26 1.60) | 1.08 1.11 1.13 (1.06 1.08 1.10) | 0.02 0.03 0.02 (0.21 0.22 0.23) | 93 |
| Clumped, 700 | 1.35 1.39 1.80 (1.26 1.27 1.60) | 1.08 1.11 1.13 (1.06 1.08 1.10) | 0.03 0.04 0.03 (0.34 0.36 0.35) | 88 |
| Clumped, 1000 | 1.36 1.40 1.80 (1.26 1.27 1.61) | 1.08 1.11 1.13 (1.06 1.08 1.10) | 0.04 0.05 0.04 (0.41 0.42 0.42) | 87 |

We count a raise of 1.005 or more. Of independent noise, two frames at 139
and one at 440 take less than that. The clumped frames left are texture
from edge to edge, and there are more of them the less the noise. At 1000
the sigma is 0.0132, so the raise is under a third of what it would be in
full.

As they are, with no noise put on them, the 94 read 0.0073 at most, so the
sigma keeps them all out; their texture reads up to 12 at the cells and 2.5
at the site. It has to: 25 would be raised by the other three, by up to
1.5. So the band has to stay above 0.0073; a trial at 0.0100 still raised
none. None of these is a real
frame of high ISO: the set has none.

**The sigma's band** was 0.018 to 0.022 at first, set when the site and the
cells were steps and nothing asked whether the colors move together: at
700 electrons two textured frames then passed the other two. With that
asked they do not. A frame of issue 1199 at ISO 12800 reads 0.0186, its
green and blue 1.30 and 1.44 at the cells, and was raised by a seventh of
what its readings give. It now takes all of it, 1.30 and 1.40; its red, at
1.03 at the site, takes none.

**What takes it.**

- Learned and Profiled take the raised level, every color of it. With
  green left as measured every one leaves more error in the lightness,
  and all but Fast, which leaves a little less, more in the color.
- Profiled's strength and its patch distances follow green's sigma, and
  so the raised one.
- A photosite has less noise than the raised level says. Profiled's
  inverse corrects for the noise, so the photosite's share of the level
  goes to it in `kept`, as the demosaic's does. Learned's inverse makes no
  such correction.
- The dual demosaic's threshold and the hot-pixel repair keep the level
  as measured: both hold a pixel against its near neighbors, where what
  they share cancels.
- The CA correction reads the noise on X-Trans alone, which we do not
  look at, nor monochrome frames.

**What is left.** The error against the frame without the noise, clumped
noise at 139, on two Canon frames and a Sony, before and after:

| | color, 4 px | color, 16 px | color, 64 px | lightness, 1 px |
|---|---|---|---|---|
| Canon 1, Profiled | 3.85, 2.55 | 2.28, 1.72 | 1.04, 0.98 | 2.27, 1.79 |
| Canon 1, Fast | 7.14, 5.23 | 2.81, 2.53 | 1.06, 1.40 | 3.82, 3.64 |
| Canon 1, Balanced | 5.46, 3.63 | 2.51, 2.38 | 1.29, 1.75 | 2.95, 3.12 |
| Canon 1, Best | 6.23, 3.67 | 2.63, 2.08 | 0.96, 1.04 | 3.06, 2.93 |
| Canon 2, Profiled | 4.26, 3.53 | 2.55, 2.30 | 1.07, 1.06 | 2.38, 2.09 |
| Canon 2, Fast | 7.39, 5.70 | 3.11, 2.83 | 1.10, 1.36 | 3.52, 3.40 |
| Canon 2, Balanced | 5.56, 4.12 | 2.68, 2.45 | 1.11, 1.24 | 2.65, 2.91 |
| Canon 2, Best | 6.47, 3.95 | 2.81, 2.24 | 0.97, 0.95 | 3.01, 2.81 |
| Sony, Profiled | 3.03, 2.19 | 1.80, 1.44 | 0.67, 0.64 | 2.01, 1.75 |
| Sony, Fast | 5.32, 3.64 | 2.18, 1.86 | 0.75, 0.93 | 2.87, 2.62 |
| Sony, Balanced | 4.11, 2.68 | 1.92, 1.63 | 0.85, 0.89 | 2.33, 2.43 |
| Sony, Best | 4.48, 2.71 | 1.98, 1.53 | 0.70, 0.64 | 2.57, 2.45 |

A sixth to two fifths less color at 4 pixels. Canon 2 is textured, and so
raised by less than its clumps. At 64 pixels Fast leaves a quarter to a third
more, and Balanced over a third on one frame: a cast in the shadows that
is there without the raise, and that it about doubles, not blotches. At 1
pixel Balanced has 4 to 10% more error in the lightness. A raise
past what the cells read clears more color still, but that is a stronger
denoise, not a truer level.

On that frame itself the raise is 1.39, 1.33, and 1.75. In its flattest
window the spread of a* and b* after a box average of 4 pixels goes from
3.03 to 1.94 in Profiled, 4.85 to 1.66 in Fast, and 3.05 to 1.83 in Best.

**Process 18**, not yet released, takes this too, and the edited
pictures' recipes go to 0x8027 and 0x8028. The denoise is before the
masks' tap, so on a clumped frame with a denoiser on, the picture a
learned mask is made from changes a little; as when the profiled denoise's
inverse changed (process 11), its raster keeps its key. `DEVELOP_RECIPE`
7 and 9 were raised for a change of the noise level, but those reached the
hot-pixel repair, on by default, and so nearly every raw. The key is made
without a decode, so every frame's edited pictures are made again once,
though only a clumped frame's differ. The learned denoiser's cache is
keyed by the level itself.

**Not done.** A frame that is texture from edge to edge keeps its clumps:
we cannot tell the two apart there. A pattern in one color alone, or blobs
each of a hue of its own, still passes for clumps where it fills about four
fifths of a noisy frame, and loses detail. Clumps lower the sigma we ask for
first, so the most smoothed raws are the likeliest to be left. The shadow
cast at 64 pixels could be held to the input's own means. The learned
tiers could be trained on clumped noise. `cargo run -p greycard-ai
--example noise_clumps -- --residue FILE` prints each reading and what is
left before and after.
