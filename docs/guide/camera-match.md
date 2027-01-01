# Fitting your camera's look

Every raw file carries a JPEG the camera made from it, in the picture
style you had set: Canon's Faithful or Standard, Fujifilm's Provia or
Reala Ace, Nikon's Neutral, Sony's Standard, Panasonic's Natural,
Olympus's Natural.
**Fit this camera's look...** learns that rendering from your own raws
and keeps it as a look you can put on any frame. Use it when you like
how your camera's JPEGs look and want that as a starting point for
your raws.

Nothing is shipped: every fitted look is made on your machine, from
your frames.

## What a fitted look is

greycard develops a sample of your frames, lays each camera JPEG over
greycard's own version of the same frame, and learns the difference
in color and tone. The result is a look like any other in the
**LOOK** section, with a **Strength** slider.

There is one look for each camera body and picture style, named for
both, such as "Canon EOS R6 Mark II Faithful". Faithful and Standard on
the same body are different looks, because the camera renders them
differently.

The look sits at the end of the edit, after your sliders. With the
sliders at their defaults you get the camera's picture. After you move
a slider, you get the camera's rendering of the changed picture.

## What frames it needs

- **Canon `.CR3`, Fujifilm `.RAF`, Nikon `.NEF`, Sony `.ARW`,
  Panasonic `.RW2`, Olympus and OM System `.ORF` and `.ORI`,
  Hasselblad `.3FR`, Leica M11 `.DNG`, or Ricoh GR `.DNG` raws.**
  greycard reads the picture style, a Leica's film style, or a GR's
  Image Control from these. A Hasselblad has
  none, only the camera's own rendering, so its frames whose JPEG is
  sRGB group by the body alone. A Leica is read only from an M11's own
  DNG; another Leica, or a DNG another program wrote, is not fitted
  yet. A Ricoh is read from a GR III, GR IIIx, or GR IV's own DNG; a
  Pentax body is not fitted yet. Other makers' raws, and Canon's older `.CR2`, are not fitted
  yet. A library
  indexed before a maker was read reads that maker's frames again on
  its next pass.
- **About 20 frames or more** of one body and one style. A group is
  sampled down to about 40, or up to 80 when too few of those line up
  with their JPEGs. A JPEG with in-camera grain or a strong film
  simulation does not make a group fail. A group under 20 can borrow
  a look (see below) or is skipped.
- **The scene-adaptive settings off**, where you can. These change the
  camera's JPEG from scene to scene, so a frame shot with them on
  teaches the look less. They come in two kinds, below.
- **Variety.** Frames from many shoots, places and light make a better
  look than one session. The sample takes a few frames from every
  folder first for this reason. In the library, a group whose sample
  is all from one folder gets no table ("all from one folder, so the
  fit would be narrow"); a backup copy of a folder counts as the same
  folder. Fitting **This folder** fits it anyway, and says it will be
  narrow.

### The adaptive settings

Settings that bend the style's tone per scene leave the frame in its
style's group. Once a group has 20 frames with them off, the rest are
left out; a group with fewer uses frames with them on to make up its
sample.

| Camera | Tone settings |
|---|---|
| Canon | Auto Lighting Optimizer, Highlight Tone Priority |
| Fujifilm | Dynamic Range above 100% (set, or chosen by Auto), D-Range Priority, Highlight Tone or Shadow Tone not at 0, Color not at 0 (on color simulations), Color Chrome Effect, Color Chrome FX Blue, a white balance shift (except on a body whose raw already has the shift: the X-H2 and the GFX100RF) *(a DR100, DR200, or DR400 recipe of 20 or more frames with the same Color, Color Chrome, Highlight/Shadow Tone, and white balance shift settings gets its own named group and look, preferring DR100 frames when 20 or more exist; see [Fujifilm settings](#fujifilm-settings))* |
| Nikon | Active D-Lighting, Contrast or Saturation set to A |
| Sony | Dynamic Range Optimizer (any level or Auto) |
| Panasonic | Intelligent D-Range (Intelligent Exposure on older bodies) |
| Olympus and OM System | Gradation at High Key, Low Key, or Auto, Highlight & Shadow Control (or the midtones) not at 0 |
| Ricoh GR | Highlight Correction (On, or Auto when the camera applied it), Shadow Correction (any level or Auto), an Image Control parameter moved off 0, a white balance shift |

Settings that render in place of the style, or draw over it, take the
frame out of every group: it was not rendered in that style, so it is
never used, and the menu counts it with the raws that have no fixed
picture style. So does a style that adapts to the scene itself.

| Camera | Settings that replace the style |
|---|---|
| Canon | the Auto picture style |
| Ricoh GR | the HDR Tone Image Control |
| Nikon | the Auto Picture Control (and a custom one built on it), a scene mode, the Auto, scene and effects positions of the mode dial |
| Sony | the scene modes, Intelligent Auto and Superior Auto, Auto HDR, a Picture Effect |
| Panasonic | the scene modes and Intelligent Auto, the Auto photo style, HDR, a creative filter (Filter Settings) |
| Olympus and OM System | the i-Enhance and e-Portrait picture modes, Color Creator, the Color and Monochrome Profiles, a scene mode, an Art Filter, a frame the camera merged from several (HDR, Live ND, Live Composite, focus stacking, High Res Shot) |

A setting greycard cannot read or does not recognize takes the frame
out of every group too, so a frame is never taken as fixed on a guess.

## Fitting a look

1. Open a frame, ideally from the camera you want to fit.
2. In the **LOOK** section, press **Fit this camera's look...**.
3. Choose where to look for frames: **Library** (every root of your
   [library](library.md)) or **This folder**. The library is the
   default when you have one, since it holds the most variety. A
   folder fits too, with the note that the fit will be narrow; in the
   library, a group whose frames are all from one folder gets no look.
4. Read the list. Each line is one body and style: how many frames it
   has, how many have the adaptive settings off, and what the fit will
   do with it.
5. Untick the groups you don't want. **Fit** counts the ticked groups
   ("Fit 3 groups").
6. Press **Fit**.

The list fills in as greycard reads each frame's picture style, and
the line under it counts the frames read ("Reading picture styles:
120 of 800"). A folder outside your library is read from the files
themselves, which on a network share takes a few seconds for a few
hundred frames. macOS's `._` files beside the raws are passed over.

In **This folder** scope, greycard also picks up Fujifilm JPEGs
(`.jpg` or `.jpeg`) saved beside `.RAF` files, such as exports from
Fujifilm X RAW Studio, when their filename matches the raw's stem
(`DSCH2175.jpg`) or starts with the stem followed by `_`, `-`, a
space, or `(` (`DSCH2175_CN.jpg`, `DSCH2175(1).jpg`). Each JPEG is
checked against its raw's embedded JPEG for the same camera,
timestamp, uncropped aspect ratio, sRGB color space, and base white
balance; third-party editor exports are skipped. One raw contributes
at most once to each style or recipe group, so you can export several
different film simulations or recipes from the same set of raws into
one folder and fit each of them in a single run.

Each group's result appears as a line when it is done. When the run
ends, the new looks are in the LOOK section's list. **Fit** then
stays off and **Close** is highlighted, since fitting the same groups
again would give the same looks. Tick or untick a group, change where
to look, or turn **Replace existing looks** on or off, and **Fit**
comes back.

### What the lines say

| Line says | Meaning |
|---|---|
| fits on N of them | Enough frames: it gets a look of its own |
| too few; borrows the look fitted on X | Under 20 frames, but another body with the same style has enough: it gets that body's look under its own name |
| skipped | Too few frames and nothing to borrow, every frame from one folder (in the library), or a look it should not replace (the reason follows) |
| not chosen | You unticked it |
| read only, for a borrow | Unticked, but a ticked group borrows from it, so its frames are still developed |

A borrowed look is not as close as a look of the body's own, but close
when the bodies share a sensor or a generation.

The ticks you leave are remembered for the library and for each
folder.

### Replacing looks you already have

By default a run leaves an existing look alone when it would be worse
to replace it: a look you put in the `fitted` folder under the same name
([Where looks are kept](#where-looks-are-kept)), a body's own look that
a borrow would replace, or a look fitted from more frames. The group's
line says so. Turn on **Replace existing looks** to replace them
anyway.

### How long it takes

Each frame is developed and compared several times, a few seconds a
frame, so a group of 40 takes a few minutes and a library with many
bodies and styles can take much longer. A bar fills across the whole
run, with the count of frames done and the group under it; while a
group's look is fitted, the bar holds and the words count the frames
held out. **Stop** ends the run after the frame in hand, or after the
group whose look is being fitted; the groups already done are kept.
The run is also a job on the jobs list at the right of the top bar,
with the same bar and words; the square on its row is the same Stop.
You can close the menu while a run is going. It keeps running in the
background, and opening **Fit this camera's look...** again returns to it.

### Reading the result

A fitted group's line reads like "fitted on 38 frames, ΔE 0.013 held
out over every frame (0.011 fitted)". ΔE is how far the look lands from
the camera's JPEGs: smaller is closer, and figures around 0.01 to 0.02
are typical. The held-out figure is the honest one: it is measured on
frames the look did not learn from.

The line also says how many frames "did not register" (the JPEG would
not line up with the raw) and, for each lens, how the corners differ
from the camera's JPEG. That last figure is the camera's own
vignetting correction against greycard's; the look does not change it.

## Using a fitted look

Pick it in the **LOOK** section like any other look, and use
**Strength** to take it part way. A preset can carry it.

The look gives you the camera's color and tone, not its brightness.
Camera JPEGs come out at their own exposure from scene to scene, so the
fit leaves brightness to the **Exposure** slider.

A look fitted on frames whose camera JPEGs are black and white (a
Monochrome or Monotone style) turns every color grey, saturated ones
too. It keeps the camera's tones, and for the colors your frames show,
the shade of grey the camera gives each; a color they never show takes
greycard's own lightness for it. A sepia or other toned style is
fitted as a color look.

At full **Strength** a black and white look renders grey whatever the
color controls do: the black and white section, tint, grading, and
the color curves all come before the look, so any toning is lost.

A look fitted on one body works on another body's frames. It is not
swapped for that body's own look. When the look was fitted on another
body than the open frame's, the section says "fitted on" that body.

### The look list

Once you have fitted looks, the list is grouped:

- **None**;
- the open frame's body, open and marked "this camera";
- every other body with a fitted look, folded, with a count;
- **General**: film looks and any other `.cube` or `.png` look you
  added.

Click a heading to fold or open it.

### One table per display curve

A fitted look is learned under one **Display curve** (in the
**LIGHT** section), **Per channel** or **AgX**, and applies only to a
picture on that curve. A look can hold one table for each.

Each fitted look's row names the curves it has ("per channel · AgX").
A look with nothing for the open picture's curve is dimmed. If you pick
it, the section says it is off for this picture and offers **Refit
under AgX...** (or under per channel). That opens the menu for just
that look's group, and the run adds a table for the picture's curve
beside the one the look has.

A refit needs the look's frames in the scope. If none are there, the
menu says so and **Fit** stays off.

A new camera recipe group also carries a pencil button on the menu so
you can give it a name of your own (such as "Reggie's Portra") before
its first fit. If you rename an existing fitted look with **Rename...**
in the **LOOK** section, later runs for the same camera and style
update it in place under your name.

### Removing a look

Pick the look and press **Delete this look...**. The menu lists its
files and says how many pictures in this folder (or the library) use
it. **Move to the trash** removes every table of the look together.

Pictures that used it show the look as "(missing)" and render without
it. Their edits are not changed, so putting the files back brings the
look back.

## Where looks are kept

In a `greycard/looks` folder under your data folder: `~/.local/share`
on Linux, `~/Library/Application Support` on a Mac, `%APPDATA%` on
Windows. New fitted looks go in the folder `fitted` inside it, apart
from the LUTs you put there yourself. A fitted look is a `.cube` file,
and a table for AgX sits beside it with `.agx` before the extension.
Copy them along with the look, in the same folder, to use it on another
machine.

A look fitted by an earlier version is at the top of `looks`. It is
still read there, and fitting it again replaces it in place. You can
leave it where it is: moving it into `fitted` makes edits that use it
show it as missing.

## Fujifilm settings

Fujifilm `.RAF` files carry three separate kinds of camera settings,
and greycard handles each at its own stage so one fitted look stays
reusable across shoots:

| Stage | Fujifilm setting | Where it acts |
|---|---|---|
| 1. Raw decode | White balance (and WB shift on `X-H2`, `GFX100RF`) | Camera white balance before your sliders |
| 2. Capture lift | Dynamic Range (`DR200`, `DR400`, `DR Auto`) and D-Range Priority (`Weak`, `Strong`, `Auto`) | Exposure zero and highlight shoulder before your sliders |
| 3. Fitted look | Film simulation, recipe settings, D-Range Priority tone curve, and unshifted WB shift | Look table at the end of Develop, reusable across DR settings |

- **White balance and white balance shift** run at raw decode, from
  the raw's own gains. On bodies whose raw already carries the camera's
  white balance shift (`X-H2` and `GFX100RF`), the shift is not part of
  the look. On other Fujifilm bodies (such as `GFX 50R`, `X-Pro2`, and
  `X-Pro1`), the raw opens unshifted, so a nonzero shift counts as part
  of the recipe (`WB R+x B-y`).
- **Dynamic Range (`DR200`, `DR400`, `DR Auto`) and D-Range Priority
  (`Weak`, `Strong`, `Auto`)** are applied per frame as a capture lift
  before your edit sliders and before the look: `+1` stop into the
  highlight shoulder for `DR200` and D-Range Priority `Weak` (or `Auto`
  choosing `Weak`), and `+2` stops for `DR400` and D-Range Priority
  `Strong` (or `Auto` choosing `Strong`). Fitted looks therefore stay
  out of the DR setting: a DR100 look applied to lifted DR200 or DR400
  frames lands close, with slightly brighter highlights on some recipes.
- **Film simulation and recipe settings** (`Color`, `Color Chrome
  Effect`, `Color Chrome FX Blue`, `Highlight Tone`, `Shadow Tone`,
  and, where unshifted in the raw, white balance shift) go into the
  fitted look. A recipe with 20 or more frames across DR100, DR200, or
  DR400 gets its own named group, preferring DR100 frames when 20 or
  more exist. **D-Range Priority** (`Weak`, `Strong`, or `Auto`
  choosing either) also locks Highlight and Shadow Tone to `0` and
  applies its own stronger tone curve on top of the capture lift, so it
  gets its own group in the fit. Spatial settings (`Clarity`, `Grain`,
  `Sharpness`, `Noise Reduction`) are ignored by the fit.

### What to shoot for a Fujifilm look

- **20 to 40 frames across several folders and lighting conditions.**
  Include neutral tones (greys, whites, pavement, walls) across
  brightness levels so the grey check can tell genuine film-simulation
  toning from an invented cast.
- **Prefer DR100 when building a look** if you have enough frames.
  When a recipe has fewer than 20 DR100 frames, lifted DR200 and DR400
  frames of the same recipe fill the group automatically.
- **Keep D-Range Priority off** unless you specifically want a separate
  D-Range Priority look.
- **Using Fujifilm X RAW Studio afterward:** in **This folder** scope,
  you can export sRGB JPEGs of other film simulations or recipes beside
  the `.RAF` files and fit them in one run (see [Fitting a
  look](#fitting-a-look)). On `X-H2` and `GFX100RF`, start from
  unshifted raws if you plan to change white balance shift in X RAW
  Studio.

### What to check before pressing Fit

- Read the group lines in the **Fit this camera's look...** menu
  before pressing **Fit**: confirm your recipe split out under its own
  name rather than falling back into the base simulation group with
  `0 with the adaptive settings off`.
- Use the pencil button beside a new recipe group in the menu if you
  want to give it your own name before its first fit.
- When fitting from X RAW Studio JPEGs in **This folder** scope, keep
  the exports in sRGB, uncropped, and at the raw's base white balance.
  Because X RAW Studio leaves the raw's white balance gains untouched,
  on `X-H2` and `GFX100RF` a raw shot with a white balance shift only
  pairs with an external JPEG carrying the same shift; an unshifted raw
  (or any body whose raw opens unshifted) learns any external shift as
  part of the look.

## Limits

- Picture styles are read from Canon CR3, Fujifilm RAF, Nikon NEF, Sony
  ARW, Panasonic RW2, and Olympus and OM System ORF and ORI, and
  film styles from a Leica M11's own DNG, and Image Controls from a
  Ricoh GR's own DNG. A
  Hasselblad has one rendering, the camera's own: a 3FR whose JPEG is
  sRGB is fitted under the body's name, one in another color space is
  not fitted.
- Canon's per-style contrast, saturation and color tone settings,
  Fujifilm's Clarity, a Nikon Picture Control's
  sharpening, contrast, saturation and hue steps, Sony's contrast,
  saturation and Creative Look settings, a Panasonic Photo Style's
  own adjustments, an Olympus Picture Mode's saturation, contrast,
  and sharpness, and a Leica film style's Contrast and Saturation are
  not read, so a group may mix frames shot with
  different settings.
- Panasonic writes the same code for Standard and for its custom
  styles, so they share one group, "Standard or Custom", and a fit may
  mix them; a high held-out error on that group is the sign. Photo
  styles the camera writes that greycard has no name for (some newer
  ones, such as the Leica looks and the cine styles) are not fitted.
- A GR's Image Controls are fitted for Standard, Vivid, Positive
  Film, Retro, and Negative Film. The monotone styles, Bleach Bypass,
  and Cross Processing are named but not fitted yet: greycard cannot
  read their settings. A Custom slot or a user mode records
  its base Image Control and its own settings, so its frames group
  under the base, and a slot with any setting moved is not fixed.
- Sony's Picture Profiles are not read, so a frame shot under one may
  still group under its Creative Style.
- A look fitted under **AgX** lands a little further from the camera
  than one fitted under per channel, since the camera's own tone is
  closer to per channel.
- A fit that would tint greys is not written, and its line says
  "refused: the fit would tint greys it never saw". Fitting from more
  shoots, with neutral things in them, is the way past it.

For how the camera match was measured, see
[camera-match.md](https://github.com/jessolmstead/greycard/blob/master/docs/camera-match.md).
