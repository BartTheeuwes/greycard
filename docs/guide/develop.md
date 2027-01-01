# The Edit, Effects, and Film tabs

These three of Develop's tabs, on the strip at the right, hold the
edits for the whole picture. **Edit** (**E**) has the look, the white
balance, the light, the color, and the detail; this chapter goes
through it top to bottom. [Effects](#the-effects-tab) (**Shift+E**)
has the vignette, the grain, and the ways light spreads.
[Film](#the-film-tab) (**Shift+F**) turns a scanned negative into a
positive, and prints a raw as if shot on film.

The strip's other tabs have chapters of their own: see [Crop and
retouch](crop-and-retouch.md) and [Masks](masks.md). For presets and
undo, see [Presets, history and several frames](presets-and-history.md).

## Working with the panel

### Camera preview first

When you open a frame, you first see the camera's own JPEG, marked
"Camera preview", or "JPEG beside the raw" when it comes from the
camera's JPEG file. greycard's develop replaces it a second or two
later. Droppers and drawing tools wait for the develop, but you can
pan and zoom straight away.

### Moving around the picture

- A **click** on the picture zooms to 100% there, or to the zoom you
  last picked from the list under the Navigator's last button, and
  another click goes back to fit or fill, whichever you chose last.
  Zooming by hand does not change where a click goes. **Space** zooms to
  1:1 and back, and **Z** to 3:1. From fit or fill on a CR3, CR2, NEF, ARW, RAF, RW2, ORF, or ORI
  raw, both keys zoom where the camera focused, when the file says
  where.
- A **middle click** on the picture zooms to 200% there, and another
  goes back to where you were.
- The row of zooms under the **NAVIGATOR** heading: **FIT** fits the
  picture (or **FILL**, chosen from its chevron, fills the view with
  it), **100%** shows it at full size, and the last is your own zoom,
  chosen from its chevron (6% to 1600%) or set by zooming by hand. The
  one the view is at is lit. Your choice of fit or fill and the zoom
  you last picked from the list are remembered. Compare and the crop tool always fit. **F11** goes full screen and back. Past
  100% the picture is magnified smoothly. To see each pixel as a crisp
  block, as an export writes it, turn on **Settings > Interface > Show
  actual pixels at 200% and above**: the blocks show at whole zooms (200%, 300%,
  400%, and so on), and zooms in between, such as 250%, stay smooth,
  since blocks there would come out uneven. While it is on, the mouse
  wheel and **+** and **−** step through those whole zooms past 200%;
  a pinch still zooms freely.
- While the camera's preview stands in for a raw still developing, it
  is never enlarged past its own pixels or the fit, whichever is
  larger. A full-size camera JPEG stays at its own 100% even at 200%,
  and a small one no larger than the fit. The developed picture then
  arrives at the zoom you chose, with the spot you zoomed on where you
  zoomed.
- A frame you move to opens at fit or fill, whichever you chose last.
  To keep the zoom from frame to
  frame, as when checking a burst for focus, turn on **Settings >
  Interface > Keep the zoom between frames**: each frame opens at the
  zoom of the one you left, on the same spot, or where you left it if
  you zoomed or panned on it earlier.
- A click on the picture, **Space**, **Z**, and the Navigator's zooms
  glide to their zoom in a fifth of a second, the spot you clicked
  held under the pointer. A wheel, a pinch, or a drag meanwhile takes
  over from where the glide has got to.
- **Drag** to move the picture when you are zoomed in. With a tool in
  hand that takes the drag (a repair, a mask's shape waiting for its
  drag, the crop, its **Draw**, the level, or a perspective guide),
  hold **Space** and drag: the pointer is a hand, the picture moves,
  and nothing is drawn or cropped. **Shift** does the same over a
  repair or a mask's shape, except a Linear or Radial, where it holds
  the shape. A tap of **Space** still zooms. A **middle drag** moves the
  picture whatever is in hand, the tool left as it was, and a middle
  click during any other drag ends that drag where the pointer is.
- A **mouse wheel** zooms a step in or out about the pointer with each
  click. A tilted wheel moves the picture sideways.
- **Alt** (**Option** on a Mac) with the wheel moves to the previous
  or next frame, and so does **Alt** with a mouse's back and forward
  side buttons, even while a slider has the arrow keys. Add **Shift**
  to add each frame to the selection. With a brush or a repair tool in
  hand, the wheel changes its size instead, and over the middle handle
  of a linear mask it bends the gradient.
- A **two-finger scroll** on a touchpad moves the picture, in the
  direction your system scrolls.
- **Ctrl** with any scroll (⌘ on a Mac) zooms smoothly about the
  pointer, with a brush or a repair tool in hand too.
- **+** and **−** zoom a step in or out about the middle of the view.
- A **pinch** on a Mac trackpad, or on a Windows precision touchpad,
  zooms about the pointer. On Linux a touchpad pinch does nothing yet;
  use Ctrl and a scroll.
- **F** puts a mat around the fitted picture, a band of the canvas
  color on every side, to judge exposure and color against. **F**
  again takes it away. Zoomed in, the picture fills the view as
  before. The mat is remembered.

A scroll over an open menu stays with the menu and never zooms the
picture behind it.

### Icon buttons

A button that shows only an icon, such as undo and redo at the top of
the panel, a bin, or the one that puts a panel away, says its name
in a word when you rest the pointer on it: "Undo", "Remove", "Hide
panel". The word goes when you click, press a key, or scroll.

### Sliders

- **Drag** the handle, or click the track to jump there.
- **Double-click** a slider to put it back to its default.
- **Type a value:** click the number at the right, type it in the unit
  shown and press Enter. Escape leaves it as it was.
- **Fine steps:** click a slider, then use the left and right arrow
  keys or the mouse wheel. Each click of the wheel is one step. Shift
  with the wheel moves any slider without clicking it first. Hold Ctrl
  with the arrows or the wheel for finer steps, a tenth of one where
  the number shows it (Ctrl+Shift with the wheel on a slider not
  clicked). Hold Shift while dragging a slider and it moves a tenth as
  far as the mouse does.
- **Clipping preview:** hold **Alt** (**Option** on a Mac) while dragging
  a tone slider in LIGHT or **Dehaze**. For **Exposure**, **Highlights**,
  and **Whites**, the picture turns black and shows only pixels that clip
  to white. For **Shadows**, **Blacks**, and **Dehaze**, it turns white
  and shows only pixels that clip to black. See
  [Clipping](scopes-and-color.md#clipping) for the channel colors. On
  **Threshold** in SHARPEN and OUTPUT SHARPEN, holding Alt shows the
  sharpening mask instead. If your Linux desktop moves the window on
  Alt+drag, hold **Ctrl+Alt** or start dragging first and then press Alt.

### Sections

- Click a section's title to fold it away or open it again.
- Drag a section's title up or down to move the section; a line shows
  where it will land, and Esc while dragging puts it back. Edit and
  Masks share one order, the Effects and Film tabs keep their own, and
  the left panel's lists move the same way. **Reset section order**, in
  Settings under Interface, puts every section back where it started.
- Most sections have a **switch** at the right of the title. Off, the
  picture is as if the section were not there. Its settings stay, dimmed,
  for when you turn it back on. Use it to compare before and after.
- The **reset** arrow at the right of a section's title puts the whole
  section, its switch too, back to what a new edit has, as one step. It
  shows only while the section is off its defaults. On the Masks tab it
  resets the chosen mask's section, never the mask itself.
- Some sections also have a **Reset** button in their body.
- A section marked "raw only" does nothing on a JPEG, PNG, TIFF,
  or JPEG XL.

## Look

**LOOK** is the first section, since a look is usually the first
thing you choose. A look is a color table laid over the finished
picture. It can be a film preset, a LUT you bought or made, or a look
fitted to your camera's JPEGs.

- Click a look in the list to use it. **None**, at the top, uses no
  look.
- Rest the pointer on a look in the list to see it on the picture, at
  the **Strength** set. Move off and the look you chose comes back;
  click to keep the one under the pointer. Nothing is saved until you
  click.
- **Strength** blends the look in, from 0 to 100% (the default).
- **Fit this camera's look...** opens the camera match. See
  [Fitting your camera's look](camera-match.md).
- **Rename...** renames the chosen look. Every picture in the open
  folder, every preset and every snapshot that uses it takes the new
  name. Edits in other folders aren't reached: they show the old name
  as missing, and the old name's files stay until nothing in reach
  still needs them.
- **Delete this look...** moves the chosen look's files to the trash,
  after you confirm.
- The switch at the title turns the look off and on, keeping the look
  you chose and its strength. While it is off, the section is dimmed
  and looks can't be previewed or picked; groups still fold. Turn it
  back on to choose another.
- **Reset**, or the reset arrow at the title, goes back to no look at
  full strength, with the switch on.

Looks fitted by the camera match are grouped by camera, with the
open frame's camera first and marked "this camera". Each fitted look
is made for one display curve. If it has no version for this picture's
curve, the section says so and offers a button such as **Refit under
AgX...**.

To add your own, put `.cube` files or HaldCLUT `.png` files in the
`greycard/looks` folder in your data directory, at the top or in
folders of your own, up to eight deep. The list shows the folders as a
tree, folded until you open them; the folder of the chosen look is
always open. If you have no looks yet, the section names the folder.

A look is known by its place: moving its file to another folder makes
edits that use it show it as missing until it is moved back. **Rename...**
and **Delete this look...** work in a folder as they do at the top, but
not in a folder that is a link to somewhere else.

## White balance

Sets the color of the light, so that whites and greys come out
neutral.

| Control | What it does |
|---|---|
| **As shot** | On by default: the camera's own white balance. Turn it on to return to it, and off again to get back the white you had. |
| **Temperature** | 2000 to 12000 K. Higher makes the picture warmer. |
| **Tint** | −0.05 to +0.05. Positive makes it more magenta, negative more green. |
| **Auto** | Reads the white balance from the picture. On a raw, its arrow opens the presets. |
| **Neutral** | A dropper: click something in the picture that should be grey. |

On a JPEG, PNG, TIFF, or JPEG XL there is no camera white to name, so the two
sliders move the picture from its own white instead: **Temperature**
in mired, plus warmer, and **Tint** as the same Duv difference, both
0 under **As shot**. **Auto** and **Neutral** work the same way, and
a mask's white balance adds to it.

Under **As shot**, **Temperature** and **Tint** show the camera's own
white. Move either and **As shot** turns off by itself, with the
slider where you left it; it is one step in the history, as any
slider's move is. Turn **As shot** back on to go back to the camera's
white. Turn it off again and the white you had before comes back,
while the frame stays open; with none to give back (the frame opened
at **As shot**, or the edit changed some other way since), the sliders
stay at the camera's. After a move, a double-click puts one slider back to the
camera's value and leaves the other where you set it; **As shot**
stays off. Under **As shot** a double-click changes nothing.

**Auto** reads the light from the edges in the picture, so a large
sky or sea does not throw it off. It takes most of the warmth out of
tungsten and candle light; to keep that warmth, set the white by hand.

On a raw, the arrow at the right of **Auto** (or a right-click on it)
opens the presets: **Daylight**, **Cloudy**, **Shade**, **Tungsten**,
**Fluorescent**, and **Flash**. Each sets **Temperature** and
**Tint** to that light and turns **As shot** off, one step in the
history, as **Auto** is. On a Canon raw whose file keeps the
camera's own presets, they are the camera's, as its menu has them. On
any other raw, they are the same light on every camera:

| Preset | Temperature | Tint |
|---|---|---|
| Daylight | 5500 K | +0.003 |
| Cloudy | 6500 K | +0.003 |
| Shade | 7500 K | +0.003 |
| Tungsten | 2850 K | 0 |
| Fluorescent | 3800 K | +0.007 |
| Flash | 5500 K | 0 |

The section does not show which preset you chose; after it, the
sliders are yours to move. A JPEG, PNG, TIFF, or JPEG XL, and a
mask's white balance, have no presets.

Press Escape to put the **Neutral** dropper down.

With **Film** on, **Auto** reads the picture from before the film, and
so does **Neutral**: Film is off in the picture while the dropper is in
hand, and comes back when you put it down. A mask's **Neutral** does
the same.

## Camera profile

You do not need one. The default, **Embedded**, uses the color matrix
the camera maker put in every raw file. That is what most people
develop with.

A DNG can carry more, and greycard applies some of it: the forward
matrix made for the camera, and a phone's corrections for its lens's
dark corners and distortion. A phone's DNG
that carries its own tone rendering (its local tone mapping and tone
curve, at its own exposure; a default curve where it brings none, as a
Galaxy's does) opens with it on, under the switch
**Profile tone curve** below **Embedded**. The phone's own color
tables (a Pixel's color map and look table) go on with it, where the
file has them. Off, or in an edit made
before greycard read it, the frame develops as any raw.

A DCP profile gives Adobe's rendering of your camera, or a profile
made for your own copy of it. Put `.dcp` files in the folder the
section names (`greycard/profiles` in your data directory), loose or in
folders of their own: Adobe's whole `CameraProfiles` folder can be
copied or linked in as it is. The list shows the profiles made for the
open frame's camera, by the name inside each file. The same profile
copied under two file names is listed once; two different profiles
listed with one name show their file names in parentheses.

**Show all cameras**, under the list, lists every profile, grouped by
the camera each was made for: the open frame's camera first, the
others folded under their names. Open a group to choose a profile
made for another camera. The switch only changes the list, and stays
as you leave it.

Where to get profiles:

- **Adobe's own**, free with the DNG Converter or Lightroom. Their
  license does not allow anyone else to pass them on, so copy yours by
  hand: on Windows from
  `C:\ProgramData\Adobe\CameraRaw\CameraProfiles`, on a Mac from
  `/Library/Application Support/Adobe/CameraRaw/CameraProfiles`. On
  Linux, run the DNG Converter once under Wine to unpack them.
- **RawTherapee's**, published by that project for the cameras it
  covers.
- **Your own**, from a ColorChecker shot run through dcamprof or the
  chart maker's tool.

If you choose a profile made for another camera, a warning says so.

From a DCP file, greycard applies the profile's color: its matrices,
its color map, and its look table, which is where Adobe's Camera
Standard, Vivid, Portrait, and the other Camera profiles differ from
each other. (**Embedded** uses the raw file's own matrices only: a
DNG's color map and look table, when it carries them, are applied
only with a phone's own tone rendering, above.) By default it does
not apply a profile's tone curve: brightness and contrast stay with
**Light** and the display curve, so
a Camera profile brings a picture closer to the camera's own in color,
not in contrast.

A profile that carries a tone curve shows a switch under the list,
**Profile tone curve**. On, the profile's curve takes the place of the
display curve for this picture, read at Adobe's exposure for the
camera with the profile's own offset, as Adobe renders it: the
contrast and brightness the profile's author made it with. The Light
sliders still work before it. What the curve takes past white is
white, so use **Highlights** or **Whites** to bring bright skies back
under it. The display curve choice in **Light** is dimmed while it is
on, and a look the camera match fitted is set aside (its row dimmed),
since it corrects a curve the profile's replaces; both come back when
you turn it off. The switch stays with the picture when you choose
another profile with a curve (one without, or Embedded, turns it off),
and travels with the profile in a preset, a paste, or a sync.

A picture you developed with a DCP before greycard applied look tables
keeps its colors. To give it the look table, choose another profile
and then that one again, or lay a preset, a paste, or a sync with a
camera profile on it: anything that puts a DCP on a picture that way
always brings its look table.

## Light

| Slider | Range | What it does |
|---|---|---|
| **Exposure** | −5 to +5 EV | Brightens or darkens the whole picture. |
| **Contrast** | 0.5 to 2 | 1 is neutral. Above 1 adds contrast, below 1 takes it away. |
| **Highlights** | −2 to +2 EV | Darkens or brightens the bright areas. Pull it down to bring back a sky. |
| **Midtones** | −2 to +2 EV | Lifts or sinks the middle of the picture and leaves its black and its brightest areas where they are. |
| **Shadows** | −2 to +2 EV | Lifts or deepens the dark areas. |
| **Whites** | −2 to +2 EV | Moves the white point: where the brightest tones reach white. Down, it also brings lights over white back under it. |
| **Blacks** | −30% to +30% | Moves the black point. |

**Auto**, in the section's header on a raw, sets Exposure, Highlights,
Shadows, Whites, and Blacks from the picture's own histogram, as one
step in the history. It leaves Contrast and Midtones as they are. It
never clips more than the default develop does, and it keeps a night
frame's lights under white. Press it again and nothing changes.
With **Film** on, Auto reads the picture before the film and sets the
sliders for the film's print. It leaves Blacks at zero there, since the
paper has a black of its own.

**Highlights**, **Midtones**, and **Shadows** work on areas, not
single pixels, so the texture inside a sky or a shadow keeps its
contrast.

**Midtones** finds the middle of the frame from the frame itself, as
**Highlights** does: strongest half a stop under its middle tone, it fades
to nothing a stop and three quarters either side, short of where
**Highlights** is strongest. At ±2 the middle moves 0.875 of a stop.
It is not **Exposure**, which moves every tone alike,
nor **Contrast**, which moves the dark and the bright apart around mid
grey; it is closer to the curve's **Lights** and **Darks**, but works
on areas and follows the frame rather than fixed places on the curve.

**Highlights** and **Whites** read how bright the frame itself is.
**Highlights** reaches down into the upper mid-tones, as Lightroom's
does, and **Whites** works from the frame's middle tones upward rather
than from a fixed mid grey, so a face under bright light answers both.
Reach for **Whites** down on a hot spot or a blown sky.
A frame edited with either before 0.7 opens a little differently.

At **Exposure** 0, most raws open at one brightness, measured against
where Lightroom opens two Canon bodies; a body whose own JPEGs sit
clearly apart from the rest (the GFX 100S II) has one of its own. A DNG that
states how bright it should be shown (a phone's, a Leica's, a
Pentax's, or one from Adobe's DNG Converter) opens at that brightness,
as Lightroom opens it. A frame edited before either of these came in
keeps the brightness it had; **Reset** takes it to the new one.

### Display curve

At the foot of **LIGHT**, on a raw, the **Display curve** switch
chooses how the picture's tones and colors are fitted to the screen:

- **Per channel** is the default. Very bright, saturated colors
  shift on the way to white: blue toward magenta, red toward yellow.
- **AgX** takes bright, saturated colors to white more gradually and
  keeps their hue. Neon, stage lights and deep blue skies often look
  more natural.

Sync and paste carry it as a section of its own, **Display curve**,
checked by default beside **Light**; a preset carries it when saved
from an AgX picture. Uncheck it to leave each picture's own. A JPEG
or TIFF, which has no switch, neither takes a curve nor gives one. A
fitted look is made for one display curve; see [LOOK](#look).

## Color

| Slider | Range | What it does |
|---|---|---|
| **Vibrance** | −100% to +100% | Strengthens or mutes colors, more on pale colors and less on skin. |
| **Saturation** | −100% to +100% | Strengthens or mutes every color alike. −100% is grey. |

## Curves

Choose **Parametric** or **Point** at the top. A dot beside either
name, or by a channel's name under **Point**, means that curve has
edits. **Reset** puts back
the curve you are looking at. The histogram behind the curve is the
picture as that curve takes it in, so it holds still while you drag.

### Parametric

Four sliders, each −100 to +100: **Highlights**, **Lights**,
**Darks** and **Shadows**. Each raises or lowers its part of the
tonal range.

You can also work on the graph. Point at a part of the curve, or at
its slider, and the graph shows a band for how far that part can
move, with its name and value at the bottom of the graph. Drag up or
down on the graph to change that part. Hold **Shift** while dragging
and it moves a tenth as far. Double-click it to put it back to 0.

The three dividers between the parts have handles along the bottom of
the graph. Drag a handle to move its divider. Double-click the handle
to put the divider back.

### Point

Pick a channel: **RGB**, **Red**, **Green**, **Blue**, **R/G** or
**B/Y**. The **Red**, **Green**, and **Blue** graphs are tinted with
the color you add by raising the curve and the color you add by
lowering it, stronger toward the corners. Each shows its channel's
histogram as a lighter shade of the ground.

- Click the curve to add a point, and drag it to move it.
- Double-click a point to remove it.
- Drag the black point right along the bottom, or the white point
  left along the top, and every tone beyond it takes that point's
  Out. You can also type an end point's **In**. A click past a slid
  end point adds no point there.
- **Pick** gives you a dropper: click a tone in the picture to add a
  point there, then drag up or down to move it. It stays in hand for
  the next one: **Esc** or **Pick** puts it down, and so does folding
  **CURVES** or using another section.
- The point you last pressed stays selected. Type its position into
  **In** and **Out** below the curve (0 to 255) and press Enter.

**R/G** and **B/Y** tint by brightness without changing it. Raise
**R/G** for red, lower it for green. Raise **B/Y** for yellow, lower
it for blue. For example, lower **B/Y** at the left end to cool the
shadows.

## Color mixer

Changes one range of colors at a time. Click one of the eight color
swatches, then set:

| Slider | Range | What it does |
|---|---|---|
| **Hue** | −30° to +30° | Moves the color toward its neighbor on either side. |
| **Saturation** | −100% to +100% | Strengthens or mutes that color. |
| **Luminance** | −1 to +1 EV | Brightens or darkens that color. |

**Pick** gives you a dropper. Click a color in the picture to choose
its swatch. Drag up or down to change its saturation, or sideways to
change its hue. The dropper is put down when you let go, as the white
balance one is; press **Pick** again for another. **Esc** or **Pick**
puts it down without picking. **Reset** clears every color.

While **BLACK & WHITE** is on, the mixer has no effect. It is dimmed,
and your settings come back when you turn black and white off.

## Black and white

Turns the picture monochrome. Choosing a filter turns the section on.

- **Filter:** **None**, **Red**, **Orange**, **Yellow**, **Green** or
  **Blue**. These work like colored filters on black-and-white film.
  **Red** darkens a blue sky, and **Green** lightens foliage.
- **Swatches and Weight:** pick a color, then use **Weight** to make
  it lighter or darker in grey. The reading is in EV.
- **Strength:** 0 to 3.00x. It scales the whole set of weights, so the
  filter keeps its character and changes only how strong it is.
- **Reset** puts the section back to its defaults.

## Color grading

Three wheels: **Shadows**, **Midtones** and **Highlights**.

- Drag in a wheel to set its color. The angle is the hue, and the
  distance from the center is the strength. Hold **Shift** to keep the
  hue and move only the strength, or **Ctrl** (⌘ on a Mac) to keep the
  strength and move only the hue; Shift wins if both are down. Press
  or let go of either during the drag: the hold starts from where the
  wheel is then, and a line along the hue or a circle at the strength
  shows what is kept.
- The wheel last pressed is in hand, its ring drawn heavier.
  Ctrl-click (⌘-click on a Mac) the picture to set its hue to the
  color there, or Ctrl+Shift-click for the opposite hue; its strength
  stays, and a wheel at zero takes one from the color's saturation.
  The color is read without the wheels and the tint, so a
  second pick on the same spot finds the same hue. Esc, or a control
  in another section, puts it down.
- Double-click a wheel to clear it. One linked by a harmony keeps its
  hue and loses only its strength.
- Click a wheel, or its name, to choose it. The chosen wheel has a
  ring around it and its name in the accent color.
- Click a wheel's name to show it larger for finer control. Click it
  again to shrink it. Either click chooses the wheel without moving
  its point.
- **Harmony** links the wheels' hues by a rule. Choose the wheel to
  start from, then a rule: that wheel is the **Anchor** and keeps its
  hue, and the others take theirs from it.
  - **Monochromatic**: all three at the anchor's hue.
  - **Analogous**: 30° either side of it.
  - **Complementary**: one wheel at the opposite hue, the third left
    free.
  - **Split complementary**: 30° either side of the opposite hue.
  - **Triad**: three hues 120° apart.

  A linked wheel has a tick at its rim for its hue, and its distance
  from the anchor under its name. Change the hue of any linked wheel
  and they all turn together; each keeps its own strength. The button beside the menu swaps the other two wheels, or
  under **Complementary** pairs the other one. **Off** unlinks the
  wheels and leaves their hues where they are.
- **Hue** (0 to 360°) and **Strength** (0 to 100%) set the chosen
  wheel by number. Choose a wheel by its name to fine-tune it from
  where it stands.
- **Balance** (−100 to +100) moves the split between shadows and
  highlights.
- **Reset** clears all three wheels and sets Harmony to Off.

Each change is a step in the history that names the wheel, such as
"Color grading shadows 40°", or the harmony, such as "Color grading
harmony Triad".

## Tint

Tints the whole picture toward one color, as a colored filter would.
A blue tint over a warm scene cools it: colors far from the tint get
duller on the way to it rather than turning into other colors, and
greys take the tint's hue.

- Drag in the ring. The angle sets the hue, and the distance from the
  center sets the amount. Double-click the ring to clear it. Shift,
  Ctrl (pressed or let go of during the drag, with their line or
  circle), and a Ctrl-click on the picture work as on the grading
  wheels.
- **Hue** (0 to 360°) is for fine adjustment. **Amount** goes from 0
  to 100%.
- The small swatch shows what a mid grey turns into.
- The switch at the title turns the tint off and on, keeping its hue
  and amount, like any other section.
- **Reset** clears the hue and the amount and leaves the switch as it
  is. The history calls it "Color tint reset".

## Noise

The row along the top chooses the noise reduction: **Off** (the
default), **Profiled**, or **Learned**. Below it are the chosen one's
controls alone. On a JPEG, TIFF, PNG, or JPEG XL only **Profiled**
runs: **Learned** needs a raw, and the section says "learned: raw
only".

On a Fujifilm X-Trans raw the tiers run networks made for that
sensor, each a download of its own the first time.

On a graphics card that was lost while the learned denoiser ran, the
section says "learned: not on this graphics card" and **Learned**
rests there, so greycard keeps working. **Try again**, beside that line,
gives it back: use it after a driver update, or with other
programs closed. A merge whose frames asked for a tier says "no
learned denoise on this graphics card" after its finished line.

### The learned denoiser

**Learned** shows a row of tiers under the top one: **fast**,
**balanced**, and **best**. Choosing **Learned** comes back at the
tier it last had while the panel was open, else at **balanced**. The
slower tiers clean noise better. **fast** is quickest. **best** can
take a while on a large frame. On an Apple silicon Mac the model runs
through Core ML, which is quicker than the graphics path it used
before; the first run of each tier on a machine takes longer while
Core ML prepares it.

On Windows with an Intel NPU (a Core Ultra processor), greycard can
run the denoiser on the NPU too. It needs Intel's OpenVINO provider:
78 MB from pypi.org, of which about 34 MB is kept beside the models,
under the MIT license. After the learned denoiser's first run, greycard
offers to download it, with its license; **Download all** in Settings,
Models takes it too. Until it is downloaded, the denoiser runs on the
graphics card as before, and **Not now** keeps it there until greycard
is started again. Once it is there, greycard times the NPU against the
graphics card and runs the denoiser on the quicker of the two, which on
the Core Ultra it was tried on was the NPU, two and a half to four
times quicker. The first run of each tier there takes a few seconds
longer, while the NPU prepares it; after that it starts at once.
Beyond the download there is nothing to turn on.

On a graphics card short of memory (a 4 GB card, say), greycard first
lets go of what it can make again, then runs the model in smaller
pieces: the same picture, a little slower. If even the smallest piece
does not fit, the engine's own denoise stands in on screen and the
status line says so; an export of that frame is not written, since it
would not be the picture the edit asks for.

**Luma** and **Chroma** mix the denoised picture with the original,
the brightness and the color on their own. **Luma** below 100% leaves
a little grain; when you first open a raw it is set from its ISO, 35%
at ISO 200 and below, up to 100% at ISO 3200 and above. **Chroma**
starts at 100%, since color noise is rarely worth keeping. Presets
leave both alone.

The learned denoiser also does the demosaic (see
[DEMOSAIC](#demosaic)), so while it is on, the **DEMOSAIC** choice has
no effect.

### The profiled denoiser

**Profiled** shows **Strength** alone, from 0.1 to 3. A new edit starts
at 1; one made before 0.15.0 keeps the Strength it had. It is quicker
than the learned denoiser.

On a raw the noise is measured on the sensor's data. A JPEG or a TIFF
has already been through a camera's or an editor's own processing, so
the noise is measured on the picture as it is. Fine texture all over
the frame can read as noise there: lower **Strength** if it softens.

## Lens

Corrects what the lens does to the picture. On a raw the three
corrections start on; on a JPEG, TIFF, or PNG they start off, since
the file was corrected once already by the camera or the editor that
made it, and each is picked on its own. **Settings > Editing > Lens corrections
on new edits** decides whether a raw's new edit starts with the
section on; a raw that already has a sidecar keeps its own. **Lens**, near the top,
picks whose profile corrects it. **From the file**, the default, is the
lens the file names. **Maker**, above it, narrows the list to one
maker's lenses, or **All**. The field beside **Maker**, **Find a
lens**, narrows it further to the lenses whose name, maker, or another
name for the lens holds every word typed, such as "24-70" or "sigma
art". It lists the best matches as you type. The line under
**Lens** names the profile found and its source, lensfun or an Adobe
profile, or says why none was:

- "no lens profiles on this machine": click **Get lens profiles**.
- "the file names no lens": for example a manual or adapted lens. Pick
  it under **Lens**, or set the corrections to **Manual** below.
- "no profile for" a lens: the database does not know it. Pick it, or
  one like it, under **Lens**.

A compact's file often names no lens, or names it only as a focal
range, but its lens is part of the body: greycard finds it from the
camera. When the database has
several entries for that body, it takes the one that covers the focal
length. A raw gets the entry made from CHDK's DNGs where there is
one, and a JPEG never does, since the camera has corrected it
already. Past that it takes the plain body over a converter, and none
rather than a guess.

### Picking a lens

**Lens** lists the database's lenses that fit the body's mount, then
the Adobe lens profiles (`.lcp`) in the profile folder, by the lens
name inside each. The profile folder is the one that holds your DCP
camera profiles (see [Camera profile](#camera-profile)). greycard
reads an LCP's distortion, vignetting, and chromatic aberration,
matched to the shot's focal length, aperture, and focus distance.
A lens on another mount, on an adapter, appears when you type part of
its name in **Find a lens**, with its mounts after the name.

Where to get LCPs:

- **Adobe's own**, free with the DNG Converter or Lightroom, under the
  same license as their camera profiles, so copy yours by hand: on
  Windows from `C:\ProgramData\Adobe\CameraRaw\LensProfiles\1.0`, on
  a Mac from
  `/Library/Application Support/Adobe/CameraRaw/LensProfiles/1.0`.
  They sit in one folder per maker, and greycard reads the profile
  folder's subfolders, so copy in the folders you need as they are, or
  link in the whole `1.0` folder.
- **Your own**, made with Adobe Lens Profile Creator for a lens no
  database has.

An LCP made on another body is used when the lens database knows
yours, which gives your sensor's size; otherwise only one made on your
body is used.

The lens picked is kept in the edit, and goes with copy and paste and
with presets. A lens that is not
there for this body (one the database lacks, or a profile not on this
machine) is still shown by its name, greyed, and corrects
nothing. An export without it says so.

### The corrections

There is a group for each fault of the lens: **Distortion**,
**Vignetting**, **Chromatic aberration**, and **Defringe**. Its choice
picks what runs, and only the controls that act show under it. In **Auto** the sliders are named **Extra**, and adjust on top of
the automatic correction; in **Manual** they are the whole of it, and at zero nothing is
corrected.

**Profile**, over the groups, turns every correction the profile
makes off or on at once. Each group keeps its choice and its amounts
meanwhile, and reads **Manual** while it is off.

- **Distortion** straightens lines that bow in or out. **Auto** is the
  profile's, and **Extra** adds to it or takes from it; in **Manual**
  the **Amount** acts alone.
- **Scale to fit**, on by default, enlarges the picture just enough to
  hide the empty edges a correction leaves. Turn it off to set
  **Scale** yourself, from 50% to 200%.
- **Vignetting** brightens the darkened corners: **Auto** from the
  profile, or from the file where it corrects its own, as many phone
  and drone DNGs do; **Off** leaves the corners as shot, the file's own
  correction too. It has no amount to set.
- **Chromatic aberration** removes the colored edges toward the
  corners. On a raw **Auto** measures them on the frame itself, with a
  profile or without; on a JPEG, a TIFF, or a linear DNG it is the
  profile's, and **Extra red** and **Extra blue**, in per mille, act
  on top of it. In **Manual** they are **Red / cyan** and **Blue /
  yellow**, and act alone. A merge of raws
  follows its reference frame's choice.

**Auto** is greyed when the profile has no data of its kind, as many
database entries have no vignetting, or when there is no profile;
resting the pointer on it says which. The choice then reads **Manual**,
or **Off** for the vignetting, and its setting is kept for a lens that
has the data. An amount stays from **Manual** to **Auto** and back;
double-click its slider to put it at zero.

### Defringe

**Defringe**, **Off** by default, removes purple and green fringes along
high-contrast edges, such as branches against a bright sky. This is a
different lens fault from the colored edges above. **On** shows
its controls:

- **Radius** (0.5 to 5 px) and **Threshold** (0 to 100) set how wide
  a fringe can be and how strong it must be before it is removed. The
  radius is in the sensor's pixels, so it means the same on a High Res
  Shot, whose merge has more pixels than the sensor, as on a single
  frame.

The colors it looks for are under **Advanced options**, folded until
you click it:

- **Purple** and **Green** each have **Center** (the hue), **Width**
  (how many hues count) and **Amount**.
- **Pick hue** gives you a dropper. Zoom to 1:1 and click a fringe to
  center the nearer of the two on its hue. While you pick, the defringe
  is off in the picture, and so is **Film**.

## Detail

| Slider | Range | What it does |
|---|---|---|
| **Texture** | −100 to +100 | Fine detail: skin, fabric, foliage. Negative smooths it. |
| **Clarity** | −100 to +100 | Larger-scale contrast in the mid-tones. Negative softens it. |
| **Structure** | −100 to +100 | The broadest tonal shapes, gently. Negative flattens them. |
| **Dehaze** | −100 to +100 | Removes haze. Negative adds it. |

**Structure** works at a wider scale than Clarity, about a twelfth of
the picture's long edge: the lit side of a face against its shadow
side, a field against the hill behind it. It is soft by design. A
horizon or a hairline gets no halo, and its effect levels off on
strong contrasts instead of growing with them, so even at +100 it
reads as a quiet separation of tones, never as an HDR look. Like
Clarity, it leaves the brightest highlights and the deepest shadows
alone.

## Sharpen

Capture sharpening restores the crispness lost in the camera. It is on
by default for raws and off for JPEG, PNG, TIFF, and JPEG XL files,
which have already been sharpened once.

- **Auto radius** measures the right radius from the picture. Turn it
  off to set **Radius** (0.4 to 2) yourself, in the sensor's pixels, so
  it means the same on a High Res Shot as on a single frame. With it on,
  the reading shows the measured value.
- **Iterations** (5 to 50, default 10): more passes sharpen harder. A
  frame developed before 0.14.0 keeps the 20 it was developed with.
- **Auto threshold** keeps flat areas, like sky and skin, from being
  sharpened. Turn it off to set **Threshold** (0 to 200%) yourself:
  higher leaves more alone, and past about 100% only strong edges
  sharpen. Either way, what is flat is judged on the picture before
  Texture, Clarity, and Structure, so the grain they lift is not
  sharpened as detail.
- **Show mask** paints in red where the sharpening acts.

## Output sharpen

An unsharp mask on the finished picture, after the tone curve, the
curves, and the look. It crisps edges as they will be seen, where
**SHARPEN** above restores what the camera lost. It does nothing until
**Amount** is above zero, and it sharpens brightness only, so colors
do not fringe.

| Slider | Range | What it does |
|---|---|---|
| **Amount** | 0 to 200% | How strongly edges are sharpened. |
| **Radius** | 0.5 to 3 | The width of the edges it acts on, in pixels of the picture made: an export made smaller or enlarged is sharpened at the same radius as the full frame. |
| **Threshold** | 0 to 10% | Differences below it are mostly left alone, so smooth skin, sky, and noise stay smooth. Raise it if grain sharpens. |

**Show mask** paints in red where the sharpening acts, as SHARPEN's
does: solid on edges, clear on what the Threshold leaves alone, so
you can raise the Threshold until the sky or skin clears.

At the fit zoom you will see little of it, as with the grain; check
it at 1:1.

A mask's Detail has an **Output sharpen** of its own, −100 to +200,
with a **Radius** and a **Threshold** under it. Each shows the
picture's until you move it, and a double-click gives the picture's
back; they act above zero and are off below it.
Below zero it takes the picture's sharpening away under the mask
(−100 is none); above zero it adds, and works with the picture's own
at zero. An export made smaller or enlarged skips the Export menu's
**Sharpen** for a frame with an Output sharpen, the picture's or a mask's, so the
two do not stack.

## Soft proof and monitor

These two sections change what you see on screen, not the edit. See
[Scopes and color](scopes-and-color.md).

## Demosaic

Raw only. This chooses how the sensor's data becomes a full color
picture. The default, **amaze-vng4**, suits almost every frame. Try
another only if you see a problem in fine detail:

- **rcd-vng4** and **rcd** are quicker, and smoother on noisy or
  strongly colored edges.
- **amaze** keeps the most detail.
- **vng4** is soft, but free of the maze-like pattern noise can give
  the sharper choices.
- **bilinear** is the softest.

When a learned denoiser is on, it does the demosaic itself and this
choice has no effect.

### Hot pixels

The row under the method chooses how hard greycard looks for sensor
sites stuck bright or dark and replaces them from their neighbors:

- **Normal**, the default, replaces a site far out from its own
  color's neighbors when the colors round it are not lit, so stars,
  glints and catchlights stay. A stuck pixel on busy texture may be
  missed.
- **Aggressive** is for long exposures and warm sensors, whose
  defects are many and faint. Where a frame has many sure defects it
  also takes the weaker ones, a defect whose glow lights the site
  beside it, and defects a few sites long. On a daylight frame it
  changes little, but it may take a speck of noise in deep shadow.
- **Off** leaves every site as shot.

The row is greyed on a raw with no repair to set: a linear DNG, a
merge, or a sensor layout greycard does not read. The choice is kept
for when it is carried to another frame.

### Fujifilm X-Trans

Fujifilm's X-series cameras (other than the GFX) use an X-Trans
sensor, whose colors are laid out differently. On an X-Trans raw the
section lists only the methods made for it:

- **markesteijn-3-bilinear**, the default, uses markesteijn-3 where
  the picture has detail and a soft fill where it is flat, so a sky or
  a wall keeps fine, even grain instead of short colored streaks along
  the rows and columns. Edges are as sharp as markesteijn-3's.
- **markesteijn-3** makes three passes and keeps more detail than
  markesteijn-1, but leaves the streaks in flat noise.
- **markesteijn-1** makes one pass and takes about half the time.
- **mimizan** separates brightness and color as signals instead of
  filling in missing colors, using a model it fits to each frame. It
  takes much longer than the others: a few seconds a frame on a fast
  graphics card, and about ten times that without one. Earlier
  versions of greycard open a frame that uses it read-only.
- **mimizan-bilinear** uses mimizan where the picture has detail and
  mostly the default's soft fill where it is flat: the most detail of
  any method, with flat areas free of streaks and less colored noise
  than the default's. It takes as long as mimizan. Earlier versions
  of greycard open a frame that uses it read-only.
- **bilinear** is the softest.

A method made for the other kind of sensor, carried by a preset, a
sync or a paste, is left off an X-Trans frame and the status line
says so; the same goes the other way round.

**Auto radius** in **SHARPEN** measures its radius on an X-Trans raw as
on any other. Both denoisers and the hot pixel repair work as on any
raw, and the **Hot pixels** row offers the same choices. The
chromatic aberration correction runs too, fitted across the frame as a
lens's fault is, and clears most purple and green fringes toward the
corners.

## The Effects tab

**Effects**, under Retouch in the right tool strip (**Shift+E**), holds
what is laid over a developed picture: **VIGNETTE**, **GRAIN**,
**BLOOM**, **HALATION**, **DIFFUSION**, and **LENS BLUR**. They work as
the Edit tab's sections do: each folds, moves, has its switch and
its reset, and the tab keeps its own order. A dot beside the tool says
one of them is off its defaults. Bloom, Halation, and Diffusion follow
the crop and look the same at any export size.

### Vignette

Darkens or lightens the edges of the picture as cropped.

| Slider | Range | What it does |
|---|---|---|
| **Amount** | −5 to +5 EV | Negative darkens the edges, positive lightens them. |
| **Midpoint** | 0 to 100% | How far in from the edges it starts. |
| **Feather** | 0 to 100% | How soft the transition is. |
| **Roundness** | −100 to +100 | 0 follows the frame's shape. Positive is rounder, toward a circle. Negative is squarer. |

**Style** picks where the vignette acts. **Natural**, the default,
turns the light down at the edges before the display curve, as a lens
does: a bright sky at the edge rolls through the curve and stays
bright. **Overlay** darkens the finished picture, after the display
curve and any look, as most editors' post-crop vignette does: the sky
darkens with everything else, and colors keep their hue. Positive
amounts under Overlay lighten the edges toward white, which softens
their color.

**Pick center**: click the picture where the vignette is to be
centered. The section's reset puts it back in the middle.

### Grain

Adds film grain. It follows the crop and looks the same at any export
size. At the fit zoom you may hardly see it, so check it at 1:1.

- **Amount** (0 to 200%).
- **Size** (0.1 to 2‰ of the frame's width).
- **Roughness** (0 to 100, default 50): lower draws the grain more
  even, higher gathers it into clusters. The default is the grain as
  it was before the slider.
- **Cubic** or **Tabular**: classic film grain, or the finer and more
  even grain of modern film.

A mask can take the grain away where it reaches, or add more there
([Grain in a mask](masks.md#grain-in-a-mask)).

### Bloom

A lens's glow around bright light. Off at an Amount of 0.

- **Amount**: how strong the glow is.
- **Radius**: how far it reaches.
- **Threshold**: how bright light must be to glow, in stops over white.

### Halation

The red-orange fringe film gives a lamp or a bright edge. Off at an
Amount of 0.

- **Amount**, **Radius**, and **Threshold**, as Bloom's.
- **Hue**: the fringe's color, red-orange by default.

### Diffusion

A mist filter's veil, which spreads all the light a little and eases
the contrast. Off at an Amount of 0.

- **Amount**: how much of the light is spread.
- **Radius**: how far it spreads.

### Lens blur

Blurs the picture by its depth, as a wider aperture would: what is in
focus stays sharp, and the rest blurs more the farther it is from the
focus. It needs the Depth model, which is offered the first time.
Without a graphics card it runs on the CPU, where a move takes a few
seconds on a large frame.

- **Amount**: how strong the blur is.
- **Focus**: the distance kept sharp, near to far. **Auto** takes the
  camera's focus point where the file has one. Double-click the
  slider to go back to Auto.
- **Focus range**: how deep the sharp zone is.
- **Boost**: how much bright lights open into discs.
- **Pick focus**: click the picture where it is to be sharp.
- **Show focus**: shows what is inside the sharp zone.

A sync, a paste, or a preset carries everything but the Focus, which
goes back to Auto on each frame.

## The Film tab

**Film**, under Effects in the right tool strip (**Shift+F**), holds
**NEGATIVE** and, on a raw, **FILM**. NEGATIVE is first, since a scan
is made a positive before any film look, and it works without the film
data. A dot beside the tool says NEGATIVE is off its defaults or FILM is on.

### Negative

Turns a camera scan of a film negative into a positive: the orange
mask comes off, and the tones and colors are turned the right way
round. It works on raw scans and 16-bit TIFFs only; an 8-bit picture
stays a negative. The section starts folded, since most frames are
not negatives. Turn on its switch to convert.

It comes before the tone tools, so **LIGHT**, **CURVES**, and the rest
work on the positive as on any picture. While it converts, **WHITE
BALANCE** acts on the positive too.

- **Film type**: **Color negative**, **Black and white negative**, or
  **Slide**. A slide is already positive and is shown as it is.
- **Sample film base**: a dropper. Click clear, unexposed film: the
  gap between two frames, or the rebate along the edge. The section
  shows the base it read, and that it was sampled. Press Escape to put
  the dropper down. Until you sample, a typical orange base stands in
  on color film, none on black and white, and the section says the
  color (or the tones) is approximate.
- **Base red**, **Base green**, and **Base blue**: the base by hand.
  Moving one makes it a manual base.
- **Exposure**: brightens or darkens the positive, −2 to +2 stops.
  With the auto points on, they follow it and the picture hardly
  moves; it is for points set by hand.
- **Balance red**, **Balance green**, and **Balance blue**: a color
  negative's balance, −2 to +2 stops each. Plus brightens that channel
  in the positive, the opposite of adding filtration in a darkroom.
- **Points**: the black and the white point, the slider's two handles.
- **Auto black and white points**: on by default. The section reads
  the black and white points from the frame, inside the crop when one
  is set, so the film's border and the holder around it do not count.
  Crop to the picture first for the best start. Turn it off to set
  **Points** by hand.
- **Use this base for the roll**: frames of one roll share a base.
  Select the roll's other frames, then press it: the sync menu opens
  with only **Film base** ticked, and the sync gives those frames this
  base, without the rest of the section.

### Film

Raw only. Develops the picture as a film would record it: a color or
black and white negative printed on a paper, or a slide scanned as it
is. The print takes the place of the display curve and the look.

Exposure, a mask's Exposure, white balance, and Detail, and a vignette
in the scene act on the light before the film records it, so a mask
that darkens a pale sky or clears its haze brings its color back. A
mask's **Output sharpen** acts on the print.

It is made for an ordinary photograph. Only middle grey is matched to
the picture without it; contrast, blacks, and color are the stock's and
the paper's own. On a frame that **Negative** converts, the converted
picture is recorded on a second film and printed again, which tends to
look flat.

Its stocks are a download of about 14 MB, taken once. Until it is here
the section names the data, its source, and its licenses, with a
**Download**, the same one as in Settings, Models. When a newer greycard
adds stocks, press **Download** in Settings, Models again; it brings the
new ones alone.

Turn on the switch at the title, then choose:

- **Film stock**, in three groups. COLOR NEGATIVE has the Portra, Gold,
  Ektar, and Vision3 films and others; SLIDE has Velvia, Provia,
  Ektachrome, and Kodachrome in several speeds, with Astia, Sensia, and
  Agfachrome; BLACK AND WHITE has Double-X, Tri-X, T-MAX, HP5 Plus, FP4
  Plus, Delta 3200, and Acros.
- **Paper**, what a negative is printed on: PAPER, PRINT FILM, and
  BLACK AND WHITE. A slide has no paper, so with one chosen the menu is
  dimmed and keeps your choice for the next negative.
- **Filter**, a yellow, orange, red, green, or blue filter in front of
  the lens. It changes how the film sees the scene, so a red one darkens
  a blue sky on black and white film, and a neutral grey keeps its
  exposure. On a color film it tints the picture.
- **Format**, the size of film the picture is taken as: **35 mm**, three
  sizes of 120, **4 × 5**, and **8 × 10**. On larger film the same grain
  and glow cover less of the picture, so it is sharper and smoother. On
  a picture over 10000 pixels on its long side, such as a panorama, Film
  starts at a larger one by itself; you can change it.
- **Exposure**, −3 to +3 EV: a brighter or a darker print.
- **Halation** (0 to 200%, default 100%): the red glow around bright
  light, and the slight softness of light scattered in the film. Some
  films are made to glow very little, and stay subtle even at 200%.
- **Grain** (0 to 200%, default 100%): how strong the grain is, twice as
  strong at 200%. It softens the finest detail a little as it comes in.
  Check it at 1:1.
- **Split grain**: gives the grain's brightness and its color a slider
  each, **Luma** and **Chroma**. The picture stays as it was until you
  move one. Off again, **Luma**'s amount is the whole grain's and
  **Chroma**'s is dropped. Black and white film or paper has no color in
  its grain, so there the switch and **Chroma** are dimmed.

At 0% each is off. Above it, each takes the place of the **HALATION** or
**GRAIN** section on the Effects tab, which rests.

## What happens without a control

One repair runs on every raw and has no setting. (The hot pixel
repair has one: see [Hot pixels](#hot-pixels).)

- **Clipped highlights.** Where one or two color channels clipped,
  greycard rebuilds them from the channels that did not. A blown
  highlight then keeps a natural color instead of taking a cast.

## Downloads on first use

Four Develop features download what they need the first time you use
them. Each shows you its license before it downloads:

- the lens correction database, which is under a megabyte
- the learned denoiser, 5 to 20 MB depending on the tier, and as much
  again for its X-Trans network
- the film data, about 14 MB
- the Depth model for Lens blur, about 1.34 GB, plus 669 MB more on a
  Mac

Each one is downloaded once.
**Download all** in Settings, Models downloads the denoiser's tiers with
every other model this computer runs.

The first time a picture opens, greycard also asks once whether to
fetch every model now or as needed; that question comes first, and the
lens offer at the next picture.

greycard offers the lens database without being asked. The first
time a picture opens and there are no lens profiles on the machine,
it asks whether to download them, since without them no lens is
corrected. If you answer **Not now**, it will not ask again. The **Get
lens profiles** button in **LENS** is there whenever you want them.
