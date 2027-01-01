# §1155. The profiled denoise on a picture (2026-12-29)

NOISE said "raw only" on a JPEG, a PNG, or a TIFF (§602 left it so;
issue 446). The learned denoiser needs a mosaic, but the profiled one
works on RGB. What a picture lacks is the noise model, which a raw's
develop measures on its mosaic.

## The model

`noise::rendered_noise` measures the picture itself, in linear values,
with `estimate_picture_noise`, which until now served the grain of a
fill. It reads the noise on a luma and two chroma axes, since after a
demosaic, a matrix, and a camera's color smoothing the channels' noise
is no longer independent. The denoise wants a line a channel and takes
the channels as independent, so the axes have to become one line:

- The luma axis's line, as if every channel had it. On a grey grain a
  channel's own variance is a third of the luma's, and a model of the
  channel's own leaves most of the grain.
- The mean of the three axes', a channel's own variance, where that is
  the larger at mid grey: the color is then the noisier, and the luma's
  line would leave it.

Tried on a drawn scene, gamma-coded and rounded to 8 bits, at Strength
1, as PSNR in dB against the clean one, at a noise of 0.01 and of 0.03:

| Noise | Before | Luma's line | Mean's line |
|---|---|---|---|
| Independent | 40.0, 30.5 | 45.5, 38.8 | 45.3, 38.6 |
| Color at 0.3 of the luma | 43.9, 34.5 | 51.0, 43.3 | 47.7, 40.1 |
| Blurred, color at 0.5 | 50.7, 41.8 | 53.4, 45.9 | 52.7, 44.4 |
| Grey | 44.6, 35.2 | 51.6, 43.4 | 47.9, 40.1 |
| Color at twice the luma | 35.2, 25.7 | 36.0, 26.9 | 41.6, 34.4 |

The larger of the two is the better one in every row. This is a drawn
scene, not a camera's JPEG.

The luma's line is up to three times the variance a channel has, so the
share it has goes to the denoise as `kept`, as a demosaic's does. Left
at 1, the inverse corrected for noise that was not there and lifted two
of six Fujifilm JPEGs by about a level of 255 on average; with it, by
under half of one.

One line for the three channels also means a blue noisier than the
green is not told apart. Noise is a straight line in level on a sensor
and not after a tone curve, so the line is a fit there, not a law.

## Texture

Read as a fill's grain is, from the quietest quarter of the blocks at
each level, one of the six JPEGs came out wrong: a dark forest floor of
moss at ISO 2500, where a quarter of the blocks is still moss. It read
0.025 at mid grey, over a plain wall at ISO 3200 (0.022), and lost the
fine detail of its shadows at Strength 1, and some at 0.5.

So the denoise's reading (`Quiet::Least`) takes the quietest fiftieth of
each level's blocks, and takes it twice: of all of them, and of the ones
whose four quarters are about as noisy as each other, as grain is and a
leaf is not. Texture only adds variance, so the lower of the two is
kept. The fill's reading is as it was.

Tried on 25 Fujifilm JPEGs, mostly textured, reduced three times to be
rid of their own noise, with coarse grain of a known strength put in:
what was read over what was put in, at mid grey, for the middle frame,
the third-quarter one, and the worst.

| Read from | Middle | Third quarter | Worst |
|---|---|---|---|
| The quietest quarter | 1.79 | 5.68 | 10.77 |
| A twentieth | 1.49 | 2.88 | 6.86 |
| A fiftieth | 1.40 | 2.68 | 5.90 |
| A fiftieth, the lower of all and even | 1.38 | 2.68 | 5.82 |

On a plain ramp it reads 0.97 of the truth. Reduced so far, the texture
is finer than a camera's file has it. On the files as they are the moss
reads 0.011 and keeps its detail, and frames of plain grain read within
7 percent of what they did.

The mosaic's own guard, a line held under its quiet bins where they
climb with level (`under_quiet_bins`), was tried on top and left out: a
tone curve bends the bins too, and it took a frame of dry grass from
0.0074 to 0.0029.

A frame with no plain block at some level still reads high there, and
Strength is the way out.

## Drawings, patches, and skies

Three drawn frames came out wrong with that alone, and have a rule each.
Errors are in levels of 255 against the clean frame, at Strength 1.

- Lettering on flat grey, a screenshot. Blocks that do not vary at all
  were left out, so the lettering was all there was to read: a clean page
  came out 32 levels wrong. More than a twentieth of the blocks still now
  means no noise, unless the others are as alike as grain and enough
  of them even across, which is a photo on a mat: camera grain has a
  fifth of its blocks even or more, lettering a twentieth, and a
  seventh in the most regular we drew. Blocks a quarter
  black or more are not read. A textured photo on a wide flat mat is
  taken for a drawing and left alone.
- A grainy frame with a strip blurred, a 25th of it. The strip was the
  quietest fiftieth at every level, and the frame was not denoised. Grain
  is as strong in every block: in two grainy camera JPEGs a level's middle
  block mostly has 1.1 to 1.25 times its quarter one's variance, and in
  the moss 2 and more. In a level that even, up to a tenth of the
  blocks four times quieter are left out. The error is 7.7 before the
  denoise and 1.3 after, as without the strip.
- Fine texture under a plain bright sky. The fill's guard against
  made-up highlights dropped the sky as too quiet, and the texture came
  out 12 levels wrong. The guard is the fill's alone now.

Of 39 Fujifilm JPEGs, 37 read within 3 percent of what they did, and two
5 percent lower.
A strip of real sky under a tenth of a level whose texture is as even as
grain is still taken for a patch, and a sky only some four times quieter
than the texture does not hold the line down at darker levels.

## Where it runs

First of all, on the picture as it was decoded: before the turn, so a
kept base still turns without a develop, and before the white balance,
so the noise measured is the file's own. The reduced develop leaves it
out, as it does on a raw. The GPU runs the same shader from the same
model, and a card that declines hands the picture back as it was.

A picture's color outside the working space is below zero in a channel,
which a raw's camera RGB never is, and the variance-stabilizing
transform does not come back from far below zero: such a sample would
come out bright. What is below zero is held out, and added back after.

`greycard develop --denoise` takes a picture too.

## What moves

A picture file that had the profiled denoise in its edit, by a preset
or a sync, now shows it. `picture-decode-2` makes the pictures kept of
picture files again; 1 was never released, so no release's files are
made again twice. The process stays 18, which is not released either.

The learned tiers rest on a picture, and the section says "learned: raw
only".

## Not done

A linear (demosaiced) DNG still has no model (issue 674): it could take
this one. A scan's film grain is coarser than the denoise expects of
noise, and is not what this is for.
