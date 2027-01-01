# Presets, history and several frames

This chapter covers the left panel's **NAVIGATOR**, **PRESETS**,
**SNAPSHOTS** and **HISTORY** sections, versions of a frame, and how
to give one edit to many frames at once.

## The navigator

**NAVIGATOR** shows the whole frame, in Develop and in Library's Loupe.
When you are zoomed in, a rectangle marks the part in view. Click or
drag in it to move the view, and double-click to go back to fit (or
fill). At fit or fill, a click zooms to your own zoom about that spot.
While a raw develops, it shows the camera's preview, as the view does.
While you crop, it shows the picture cut to the crop as you drag, and a
click lands where it falls inside the crop. It stays at the top of the
left panel, in sight however far the lists under it scroll.

The row under its heading holds the zooms: **FIT** or **FILL**,
**100%**, and your own zoom, with the one the view is at lit. See
[Moving around the picture](develop.md#moving-around-the-picture).

## Presets

A preset is a named part of an edit: some sections of it, such as
**Light** and **Grain**, or single sliders of a section, such as
**Dehaze**, with your settings. Applying one replaces those sections
and sliders of the frame's edit and leaves the rest alone.

### Applying a preset

Click a preset's name in **PRESETS**. It lands as one step in the
history, so Ctrl+Z takes it back whole. With several frames selected,
it lands on each of them (see
[Several frames at once](#several-frames-at-once)).

### The presets that come with greycard

greycard comes with 78 presets, in ten groups:

| Group | What is in it |
|---|---|
| Black and White | Color filters, infrared, and toned prints |
| Cinematic | The color of films |
| Creative | Stronger looks |
| Diffusion | A mist filter's glow |
| Essentials | Starting points: bright, flat, punchy, soft |
| Film | Slides, negatives, and instant prints |
| Landscape | Light, season, and weather |
| Portrait | Skin, by the light it is in |
| Urban | Streets, by day and by night |
| Vintage | Faded and aged prints |

They were made by [c-s-1](https://github.com/c-s-1), who gave them to
the public domain (CC0 1.0). [What each preset
does](#what-each-preset-does) has a line on each.

They are built from the ordinary sliders, so you can see and change
everything they set.

Four of them carry masks that a [learned
model](masks.md#models-download-on-first-use) makes. **Fog** and
**Instant Flash** use Depth, a download of about 1.34 GB (669 MB more on
a Mac). The two **Blue and Yellow Polarizer** presets use Sky and
Landscape's Water, about 96 MB. If the model is not downloaded,
applying one offers it, as adding the shape by hand does. Until you
have it, those masks change nothing: Fog and Instant Flash apply the
rest of their settings. The Polarizers do all their work in masks, so
they only put **Color**, **Black and white**, and **Color grading**
back to their defaults. **Not now** leaves the
masks in the list; apply the preset again to be asked again.

On a picture with no sky or no water in it, that mask is empty and
changes nothing. The status line says so, and the mask stays in the
list for you to remove. The Polarizers also warm or cool the
highlights outside the sky and the water, so on such a picture they
still tint every highlight.

A preset with no masks leaves the frame's masks alone. To take Fog's
off again, undo it, or remove its mask in **MASKS**.

If you used greycard before these came with it, the three film presets
it had, Muted Slide, Red-Filter Mono, and Warm Negative, stay in your
list above the groups. They are now yours: greycard no longer puts one
back once you remove it. A preset of yours with the same name as one
of these also stays, and ours is left out.

### What each preset does

| Group | Preset | What it does |
|---|---|---|
| Black and White | Classic Silver | Balanced black and white with fine grain |
| Black and White | Cyanotype | Blue monotone with milky highlights |
| Black and White | Fine Grain Low Contrast | Soft curve and very fine grain |
| Black and White | Green Filter Mono | Lighter foliage |
| Black and White | Infrared Mono | White foliage, dark skies, and a glow |
| Black and White | Orange Filter Mono | Darker skies and forgiving skin |
| Black and White | Platinum Tone | Long soft scale with warm highlights |
| Black and White | Reportage Push | Coarse grain and hard contrast |
| Black and White | Selenium Tone | Cool violet shadows |
| Black and White | Sepia | Warm brown tone with soft edges |
| Cinematic | Bleach Bypass | Muted colors and harsh contrast |
| Cinematic | Cold Thriller | Muted, green-blue, and subdued |
| Cinematic | Day-for-Night | Turns daylight into blue moonlight |
| Cinematic | Faded Seventies | Soft, faded print with yellow-brown warmth |
| Cinematic | Indie Muted | Dim, lifted, and subdued |
| Cinematic | Neon Night | Blue and magenta night mood with pink lamp glow |
| Cinematic | Print Film Warm | Rich contrast with warm highlights |
| Cinematic | Silver Noir | Hard black and white with deep shadows |
| Cinematic | Split Tone Magenta-Cyan | Pink highlights and cyan shadows |
| Cinematic | Teal and Orange | Teal shadows with warm skin and highlights |
| Creative | Dark Fantasy | Dim, violet shadows and golden light |
| Creative | Duotone Amber | Violet shadows and amber highlights |
| Creative | Duotone Teal | Teal shadows fading to cream |
| Creative | False Color Infrared | Red foliage and cyan skies |
| Creative | High-Key Pastel | Very bright, pale, and soft |
| Creative | Painterly Soft | Smoothed detail with a gentle glow |
| Creative | Plastic Lens | Heavy vignette and cross-shifted color |
| Creative | Solarized | Black and white with partly reversed tones |
| Creative | Toy Camera | Faded, hazy, and grainy with dark corners |
| Diffusion | Black Mist | Soft bloom and gentler contrast, with neutral colors |
| Diffusion | Golden Mist | Warm haze with a golden glow around bright areas |
| Essentials | Bright & Airy | Brighter, open, and cool |
| Essentials | Flat Matte | Lifted blacks and soft highlights |
| Essentials | High Key Clean | Bright tones with protected highlights |
| Essentials | Low Key Moody | Dark and quiet with detail in the shadows |
| Essentials | Punchy Standard | More contrast, clarity, and vibrance |
| Essentials | Soft Daylight | Slightly warm, gentle contrast |
| Film | Cross-Processed Negative | Green shadows and yellow highlights |
| Film | Expired Negative | Magenta shadows and faded highlights |
| Film | High-ISO Negative | Coarse grain and lifted shadows |
| Film | Instant Classic | Cool shadows and milky blacks |
| Film | Instant Flash | Flash light that fades with distance |
| Film | Instant Warm | Yellowed whites and a gentle fade |
| Film | Peel-Apart Instant | Muted, faded color |
| Film | Slide Pushed | Hard contrast and larger grain |
| Film | Slide Vivid | Saturated color and deep blacks |
| Film | Slide Warm | Golden midtones and dense blues |
| Film | Tungsten Balanced | Calms warm indoor light |
| Landscape | Alpine Crisp | Clear, cool mountain air |
| Landscape | Autumn Color | Stronger reds, oranges, and golds |
| Landscape | Blue and Yellow Polarizer Blue | Imitates a blue and yellow polarizer, blue position |
| Landscape | Blue and Yellow Polarizer Gold | Imitates a blue and yellow polarizer, gold position |
| Landscape | Blue Hour Ambient | Deep, calm blue after sunset |
| Landscape | Clear Day | Less haze and a deeper sky |
| Landscape | Coastal Blue | Fresh blue and turquoise |
| Landscape | Fog | Fog that thickens with distance |
| Landscape | Golden Hour | Warm low-sun light |
| Landscape | Harsh Midday | Tames hard light and deep shadows |
| Landscape | Spring Pastel | Light, soft greens |
| Landscape | Storm Drama | Heavy skies with strong clouds |
| Landscape | Sunset Glow | Rich orange and magenta evening light |
| Landscape | Winter Grey | Quiet, cold, and muted |
| Portrait | Backlit Flare | Glow, raised shadows, and haze |
| Portrait | Backlit Portrait | Opens a face against the light |
| Portrait | Creamy Portrait | Soft highlights and pastel color |
| Portrait | Direct Flash Look | Punchy contrast and cool shadows |
| Portrait | Editorial Contrast | Deep shadows and restrained color |
| Portrait | Low-Key Studio | Dark surround and sculpted midtones |
| Portrait | Warm Portrait | Golden skin and a soft glow |
| Urban | Afternoon City Warm | Gold light with teal-blue shadows |
| Urban | Concrete Neutral | Muted color, neutral greys, and structure |
| Urban | Gritty Street | Hard, faded, and very grainy |
| Urban | Rainy Pavement | Cool tones and glossy contrast |
| Urban | Subway Fluorescent | Green fluorescent cast and grimy shadows |
| Vintage | Eighties Consumer | Cyan shadows, magenta highlights, and bold color |
| Vintage | Nostalgia Matte | Sepia fade with a vignette |
| Vintage | Old Postcard | Muted color, crisp detail, and paper tint |
| Vintage | Sun-Bleached Print | Heavy fading and washed color |

### A default preset

To start every raw from a preset without applying it, choose it under
**Settings > Editing > New edits > Preset**. See
[Settings](settings.md#preset).

### Saving your own

1. Edit a frame until you like it.
2. Click **+** on the **PRESETS** header and choose **Save current
   settings as preset...**.
3. Give the preset a name.
4. Check what it should carry. The sections are listed in the
   Edit tab's order, each a heading with its parts under it
   (Detail: Texture, Clarity, Structure, and Dehaze), each part with its
   own check.
   The heading's check takes or leaves the whole section, and shows a
   dash when only some of it is checked. They start checked where
   your edit differs from the defaults, so the preset holds what you
   did and nothing else. **Check all** and **Uncheck all** set every
   check at once.
5. Press **Save**.

Under a name a preset already has, in any group, a line says so and the
button reads **Replace**. It writes over that preset, which keeps its
group and its star. **Enter** in the name goes to the button; press it
again to replace.

The menu works from the keyboard too: **Tab** moves from check to
check, **Space** or **Return** turns the one with the focus ring, and
**Esc** closes the menu without saving.

The parts are each section's sliders, or the few settings that make
one control: a curve's channel, one band of the color mixer, one
grading wheel. **White balance**, **Display curve**, **Color tint**,
**Look**, **Noise**, **Sharpen**, **Demosaic**, and **Camera profile**
have no parts; each goes whole.

Some sections are never checked for you, because they belong to one
picture more than to a look: **White balance**, **Lens**,
**Demosaic**, **Camera profile**, and **Masks**. Check them yourself if
you want them. Under **Masks** each of the frame's masks is listed by
name, so a preset can carry one mask alone, and **Replace masks** or
**Add to masks** says whether the preset's masks take the place of a
frame's own or join them. A mask a frame already has is not added
twice.

A slider carried alone leaves the rest of its section, and the
section's switch, as the frame has them. A preset never carries the
crop, the straighten, or the retouch. **Display curve** is a section
of its own, not part of **Light**, so a **Light** preset leaves each
frame's curve as it is.

A preset's **Noise** carries the noise reduction but not the learned
denoiser, which each frame sets from its own ISO.

### A preset with a camera profile

A camera profile is made for one camera. A preset that names one lays
it only on frames from that camera, the frame on screen included. The
rest of the preset still applies, and the status line names the frames
the profile was left off. If you want the profile anyway, pick it in
**CAMERA PROFILE**, which warns "Made for X, not Y." but lets you.

### A preset with a look

A preset can carry the **Look** section. It names the look, so the
look's file has to be on the machine where you use the preset.

### Importing presets, including Lightroom's

Click **+** on the **PRESETS** header, choose **Import preset...**,
and choose one file or several:

- a greycard preset (`.gcp`), from another machine or another user;
- a Lightroom or Camera Raw preset (`.xmp`), or an older Lightroom
  develop preset (`.lrtemplate`, from before Lightroom Classic 7.3).

A Lightroom preset comes across as a starting point, not an exact
match, because Lightroom's sliders work on a different tone pipeline.
These come across: exposure, contrast, highlights, shadows, whites,
blacks, white balance, the tone curves (point and parametric), the HSL
mixer, vibrance and saturation, black and white with its mix, split
toning and color grading, texture, clarity and dehaze, sharpening (on
or off only), luminance noise reduction, the post-crop vignette, grain
and the lens profile switch.

These do not: color noise reduction, defringe, the global color grade,
calibration, a camera profile that is not Adobe's, masks, the
Transform panel (a preset can only ask Lightroom for an Upright, and
its sliders mean something else on every size of frame; a
[catalog](import.md#a-lightroom-classic-catalog) keeps what Lightroom
worked out for each frame, and that does come across), and, in a
preset of Lightroom's 2010 or 2003 process, Brightness, Contrast,
Recovery, Fill Light, and Blacks (named as Lightroom's file names them,
Shadows). Once the
import is done, greycard names any of them the file set, so you can do
them by hand: on the status line for one short preset, or in a small
list when you chose several or the list is long.

A file is left out, and greycard says why, when it is not a preset,
when it cannot be read, or when the list already has a preset of that
name. To bring in a new copy of a preset you have, remove the old one
first.

A Lightroom preset keeps its Lightroom group: it goes into a group of
that name in **PRESETS**. One without a group stays out of any
group. From the command line, `greycard presets --import` also takes
a folder: its presets go into a group of the folder's name, and the
presets in each folder inside it into a group of that folder's name.

### Favorites and groups

Rest the pointer on a preset and a star shows at the end of its row.
Click it to make the preset a favorite: the star stays filled, and the
preset is listed under **Favorites** at the top of **PRESETS** as well
as in its own place. Click the star again to take it off. Favorites
are remembered from one session to the next.

Presets can be sorted into groups, each a section of the list under
its name. The presets in no group come first, after the favorites,
with no heading. Click a heading to fold its section away or open it
again; **Favorites** folds too.

Right-click a preset for:

- **Add to favorites** or **Remove from favorites**, as the star does.
- **Move to group**: one of the groups, or **New group...**, which asks
  for the new group's name.
- **Rename...**, which asks for the new name. A name another preset
  has, in any group, is refused as you type it. The presets that come
  with greycard have no **Rename...**; one you have saved over does.
- **Remove from group**, which puts it back among the presets in no
  group.

Right-click a group's heading and choose **Rename group...** to give
it another name. A group that has no presets left in it goes away.

A renamed preset keeps its group and its star, and stays the default
preset or the import's **Preset** if it was. The steps it left in a
frame's history keep the name it had then. A script that applies it by
name needs the new one.

A preset's name is still its own across all the groups: saving or
importing under a name the list has finds that preset wherever it is.
Applying a preset by name, from the command line or an import's
**Preset**, finds it in whichever group holds it.

Each group is a folder inside the presets folder (below), so you can
also make, rename, or fill one in your file manager. A preset moved
from one group to another keeps its star; one moved there by hand,
outside greycard, loses it.

### Removing a preset

Click the bin at the end of its row, then **Remove**. A preset that
came with greycard does not come back by itself. To get it back, open
**Settings** and press **Restore** under **PRESETS**. It puts back all
the missing ones, each in its group, and leaves yours alone.

### The preset file

Presets are kept as `.gcp` files in a `greycard/presets` folder under
your configuration folder (`~/.config` on Linux, `~/Library/Application
Support` on a Mac, `%APPDATA%` on Windows). Copy that folder to take
them to another machine.

Each preset file is plain JSON, one preset per file. You can open it in a
text editor; keep a copy before changing it by hand. For example, this
shortened preset carries only the exposure slider:

```json
{
  "version": 10,
  "name": "Lift exposure",
  "sections": [],
  "parts": ["light.exposure"],
  "edit": {
    "version": 10,
    "light": { "exposure": 0.5 }
  }
}
```

`version` identifies the edit schema, `name` is the name shown in the
list, and `edit` holds the settings. `sections` names the whole
sections to apply; `parts`, when present, names individual controls.
Here `parts` selects exposure, so the other Light sliders are left
alone. A whole `light` section would apply its other settings too.
`masks`, when present, says whether carried masks replace the frame's
or join them; without it they replace them.

The JSON can be read outside greycard, but its settings describe
greycard's own controls, not a universal preset format. Other editors'
controls work differently and need a translation. The
[preset format reference](preset-format.md) describes the fields,
including local adjustments and masks.

A preset that carries single sliders, or whose masks are added to a
frame's, needs greycard 0.6 or later. An older version reads it as its
whole sections only: it leaves out the single sliders, and its masks
replace a frame's own instead of joining them.

## Snapshots

A snapshot keeps the whole edit of a frame under a name, so you can try
something else and come back.

- **Take snapshot**, on the **+** menu of the **SNAPSHOTS** header,
  keeps the current edit as "Snapshot 1", "Snapshot 2", and so on, and
  opens the name for typing. Type a name and press Enter, or click
  anywhere else to keep what you typed. Esc keeps the old name.
  While you type, moving the pointer over the picture doesn't take the
  keys away from the name.
- **Hover** over a snapshot to see it in the picture without changing
  anything.
- Each row has three icons: the arrow restores the snapshot, the
  pencil renames it, and the bin removes it. Rest the pointer on one
  and the status line says what a click does.
- Restoring is a new step in the history, named "Snapshot: " and the
  name, so Ctrl+Z undoes it.
- A **click** on the row restores it too, after a moment's pause, so
  that a **double-click** can rename it without restoring it first.

Snapshots are kept in the frame's `.gcd` with its edit, and they are
never dropped as the history grows.

## History

**HISTORY** lists every step of the frame's edit, newest at the top.
The bottom row, "Original", is the edit the frame started with. On a
version, the section's head names the version, and the history is
that version's own.

A step is recorded once the controls have rested for a moment. A
drag of a slider is one step however long you hold it still along the
way: nothing is recorded while you hold it, and the step comes a
moment after you let it go.

A step is one control. Move the Exposure and then the Shadows and
that is two steps, however quickly you go from one to the other. Keep
moving one slider, by pressing **+** or **-** or turning the wheel, and
it stays one step at its last value until you pause for a moment.

Each step is named for what it did:

| A step from | Reads like |
|---|---|
| One slider | "Exposure +0.50" |
| One control of a section | "Film halation 50%", "Vignette feather 75%" |
| A section's switch | "Color tint off" |
| A section's Reset | "Color tint reset" |
| One grading wheel | "Color grading shadows 40°" |
| The grading's harmony | "Color grading harmony Triad", then "Color grading harmony 60°" for a turn, by the anchor's hue |
| Several sections | "Light, Curves off, Grain 50%" |
| A preset | "Preset: Golden Hour" |
| A preset on a selection | "Preset ×3: Golden Hour" |
| A sync | "Sync from IMG_0001.CR3" |
| A paste | "Paste from IMG_0001.CR3" |
| A snapshot | "Snapshot: Evening" |

A step in a mask starts with the mask's name, such as "Lamp: White
balance on".

- **Click** a row to go back to that state. The steps after it stay,
  muted, until you change something, as with undo. Click a muted row
  to go forward to it again.
- **Hover** over a row to see that state in the picture without
  changing anything.
- **Ctrl+Z** undoes a step, **Ctrl+Shift+Z** or **Ctrl+Y** redoes it.
  A rating, flag, or label you gave this frame after the last step is
  undone first, and so is one that hid a frame and moved you to this
  one, as long as you have not left it since. Marks on other frames
  are left for Library. Out of Library's Loupe
  the **Undo** and **Redo** buttons step the edit alone.
- **\\** (backslash) shows the frame as it was, its Original, under the
  edit's crop and at the same zoom, and the status line says
  "Original". Press it again, or press any other key or change
  anything, to see the edit.
- **Y** shows the Original beside the edit: the Original on the left,
  labeled "Original" as \\ labels it, and the edit on the right, at the
  same zoom and the same place: the wheel, Space, Z, and a drag in
  either half move both. Y and \\ share one Original a frame: the first
  to need it makes it, as \\ does, the bar running meanwhile, and the
  other shows it at once. The edit stays live, so you can
  move a slider and compare as you go. **Shift+Y** switches between
  side by side and one picture split by a line, the Original left of
  it, which you drag across; the status line then says "Original".
  The view stays on as you go from frame to
  frame. Press Y or \\ to leave it; it also goes off when you crop,
  place or paint a mask, retouch, pick with a dropper, or leave
  Develop.
- **Reset to original**, in the section's head while the edit is not
  the Original, puts the edit back there as one step, "Reset to
  Original", which Ctrl+Z takes back. It is there with the section
  folded too.
- **Compress history**, in the frame's menu, leaves each control
  with one step, at its last value, even when other controls' steps
  came between: Exposure, Shadows, Exposure, Shadows, Exposure becomes
  Shadows then Exposure. The controls go in the order you last moved
  them. A preset, a sync, a paste, a snapshot restored, a mask or a
  repair added or removed, and a step you exported from stay where
  they are, and the steps on either side of them are compressed
  separately. The picture and the snapshots stay as they are. Undo
  takes it back until your next edit or until the folder is closed. A
  copy of the sidecar on another computer drops the same steps when
  the two are synced; if that copy was edited meanwhile, its edit is
  kept, and the history shows the two as edits made apart.
- **Clear history**, in the frame's menu, takes every step out of the
  open frame's history but the Original and the current state. The
  picture and the snapshots stay as they are, and the sidecar gets
  smaller. Undo takes it back until your next edit or until the
  folder is closed. A copy of the sidecar on another computer drops
  the same steps when the two are synced.

The history keeps the last 50 steps, plus "Original". Use a snapshot
for a state you want to keep for good.

### Exports in the history

Each export adds a row on the state it was made from, in italics with
an export mark: the file name, the export preset if you used one, and
the time ("IMG_0001.jpg · Web 14:32"). Hover over it for the full path
and date. Click it to go back to the edit that was sent out. An
export row goes away with its state if that state leaves the history.

## Versions of a frame

A **version** is a second edit of the same raw, kept beside the
first: a warm one and a cool one, a color one and a black and white,
a wide crop and a tight one. Where a snapshot is a state you can go
back to inside one edit, a version is a picture of its own. It has its
own cell in the filmstrip and the grid, its own thumbnail, its own
history and snapshots, and its own export. The raw is not copied; the
versions live in the frame's `.gcd`.

### Making one

Right-click a frame and choose **New version**, or press **Ctrl+'**
(⌘' on a Mac). The new version starts as a copy of the edit you were
on, opens at once, and asks for a name with "Version 2" filled in:
type a name and press Enter, or press Esc to keep "Version 2". Its
history starts with one row, "From the original" (or "From" the
version it was copied from).

**New version from the original** starts as an unedited frame does
instead: from greycard's defaults, or a raw from your
[default preset](settings.md#preset) if you have one. It is for an edit
that has nothing to do with the first.

The version's cell sits right after the frame's, with its name on a
tag at the top left of the picture. In the grid, the name above the
picture is the file's.

### What a version shares

Everything in the edit is the version's own: the crop, the white
balance, every slider, every mask. The rating, the flag, the label,
the keywords and the quarter turn belong to the file, so the frame
and all its versions share them. Choose between versions by deleting
the ones you don't want, or by swapping the one you like into the
frame's own place, not by rating them.

### The version's menu

Right-click a version's cell for:

- **Rename version...**
- **Swap with the original** trades the two edits whole, each with
  its history and snapshots. The version keeps its name, and now holds
  what the frame held.
- **Delete version...** asks first ("Delete the version Warm of
  IMG_0001.CR3?"), then removes that version alone. It can't be
  undone. **Delete** over a selection of versions does the same; over
  a frame, it deletes the file and its versions with it.
- **Compare versions** puts the frame and its versions side by side
  in culling (see [Comparing versions](culling.md#comparing-versions)).

### Versions and everything else

- A paste, a sync or a preset acts on the version you chose, and
  leaves the frame's own edit alone.
- An export of a version is named with the version's name, as
  `IMG_0001-Warm.jpg`, and is recorded in that version's history. See
  [Exporting](export.md#a-version-of-a-frame).
- A version can be put in a collection on its own (see
  [Collections](library.md#versions-in-a-collection)).
- `has:versions` in the filter finds the frames that have one.

## Several frames at once

### Selecting frames

| To | Do |
|---|---|
| Add a frame, or take it out | **Ctrl+click** it |
| Select every frame from the open one to another | **Shift+click** it |
| Add that run to the selection | **Ctrl+Shift+click** |
| Move one frame along and add it | **Shift** with an arrow key, in the filmstrip or the grid |
| Select every frame from the open one to the first or last | **Shift+Home** or **Shift+End** |
| Select every frame shown | **Ctrl+A** |
| Go back to one frame | A plain click, a plain arrow, or **Esc** |

Selected frames are highlighted in the filmstrip and the grid. The
frame on screen has the brighter outline.

### What acts on the selection

- ratings, flags, labels and the [ ] turns;
- a preset click, one history step on each frame;
- **Sync...**, copy and paste settings;
- **Export...**, which writes every selected frame (see
  [Export](export.md));
- the right-click menu.

### Sync settings

Sync copies the open frame's edit onto the other selected frames.

1. Edit one frame.
2. Ctrl+click or Shift+click the others.
3. Press **Sync 4 frames to this one...** at the top of the right
   panel (it says how many), **Sync...** on the **+** menu of the
   **PRESETS** header, or
   **Ctrl+Shift+S**.
4. Check the sections to copy, and press **Apply**.

A **middle click** on the Sync button at the top of the right panel
syncs straight away, without asking, on the sections your last sync
or paste took (every section but Masks and Crop before there was
one). It
always sets, never shifts (see [Set or shift](#set-or-shift)), so a
second click changes nothing.

A **middle click** on a frame in the filmstrip or the grid does the
same from that frame, open or not: its edit goes onto the other
selected frames, the open one included. A frame outside the selection
goes onto the whole selection. The same frame stays open and the same
frames stay selected.

Every section starts checked except **Masks**, because masks are drawn
around one picture's subject, and **Crop**, because a crop is usually
one frame's own. The menu lists what a preset's does, and Crop: a
heading a section, its parts under it, the open frame's masks by
name, **Check all** and **Uncheck all**, and the same keys. Uncheck a
slider and only the rest of its section goes; check a single mask and
only that mask goes. **Replace masks** (the default) takes each
frame's own masks away; **Add to masks** keeps them and puts the
copied ones after. A Subject, Background, Sky or People mask carries
what it asks for and is made again for each frame, from that frame's
own picture.

- **Crop** brings the crop, its aspect and the straighten, as the same
  share of each frame. On a frame that stands the other way (portrait
  against landscape) the crop turns with it, and a fixed aspect stays
  that aspect on a frame of another shape. A frame with a perspective
  correction keeps its own straighten and takes the crop alone.
  **Crop** starts unchecked every time the menu opens.
- The turns, the flips, the perspective and the retouch are never
  copied. **Desqueeze**, for an anamorphic lens, goes with **Lens**.
- A camera profile goes only to frames from the same camera. The status
  line names any frame it skipped.
- **Noise** brings the learned denoiser and its blends along, unlike a
  preset.
- Each frame gets one history step, "Sync from" the open frame, so
  Ctrl+Z on that frame undoes it.

While the menu is open, the arrow keys and undo do nothing, so the
frames it names are the frames it syncs.

#### Set or shift

**Temperature**, **Tint** and **Exposure** each have **Set** and
**Shift** at the top of the menu:

- **Set** (the default) gives every frame the open frame's value, as
  above.
- **Shift** moves each frame from its own value by the open frame's
  difference from where it started: Temperature and Tint from its
  as-shot white balance, Exposure from 0 EV. This is Lightroom's Quick
  Develop: if you warmed the open frame from as shot, every frame gets
  as much warmer from where it was, rather than all taking the open
  frame's value.

Temperature shifts by the same step in mired (a million over the
kelvin), which is how far a change looks alike at any light. A step is
fewer kelvin on a warm frame than on a cool one: the open frame warmed
300 K from 4800 K moves a frame at 3000 K about 115 K and one at
6500 K about 560 K. The menu says the step and what it comes to at a
few lights.

A frame at **As shot** that is shifted becomes a custom white balance
at its own as-shot light, moved. If the open frame is at As shot, it
has moved nowhere, so with either of Temperature and Tint on Shift
every frame's white balance stays as it is. If the open frame isn't a
raw, or its raw doesn't record its white balance, Temperature and Tint
are set instead, and the menu says so. The choices are greyed while
their section is unchecked, and greycard remembers them. A paste and
a middle click have no shift: they set.

### Copy and paste settings

- **Ctrl+C** copies the open frame's whole edit.
- **Ctrl+V** opens the same menu, titled **Paste settings from** the
  copied frame, over the selected frames. Check what to paste and
  press **Paste**.

The checks start as your last sync or paste left them, but for
**Crop**, which starts unchecked, and masks
checked by name check the copied frame's masks of the same name. A
paste
follows the sync's rules: the crop goes only when **Crop** is checked,
the retouch stays each frame's own, and each frame gets one step, "Paste from" the frame you
copied. The frame you copied from is left as it is.

The copy stays inside greycard until you quit. It does not use the
system clipboard, so Ctrl+C in a text field still copies text.

### The right-click menu

Right-click a frame in the filmstrip, the grid or the picture for a
menu. On a Mac, Control+click does the same.

In this order, each shown where it applies:

- **Add RGB readout**, on the picture in Develop (see [Pinned RGB
  readouts](scopes-and-color.md#pinned-rgb-readouts))
- **Copy settings of** the frame you right-clicked
- **Paste settings from** the copied frame **onto** the selected
  frames (greyed until you have copied something)
- **Sync 4 frames to** the frame on screen, with more than one frame
  selected
- **Reset to original**, every selected frame's edit back to the
  Original, one step on each (see [History](#history))
- **Compress history** and **Clear history** (see
  [History](#history)); **Clear history** is greyed unless the history
  has a step between the Original and the current state
- **New version** and **New version from the original**, and on a
  version **Rename version...**, **Swap with the original**, and
  **Delete version...**; **Compare versions** on a frame that has
  versions (see [Versions of a frame](#versions-of-a-frame))
- **Stack 3 frames**, and the other stack items (see
  [Stacks](culling.md#stacks))
- **Merge to HDR**, **Merge to panorama**, and **Merge to focus
  stack** (see [Merging frames](merge.md))
- **Lightbox**, or **Close lightbox** (see
  [the lightbox](culling.md#the-lightbox))
- **Rating**, **Pick**, **Reject**, **Unflag**, **Label**
- **Shift capture time...**, **Geotag from GPX...**, and **Copy**,
  **Paste**, and **Clear position** (see
  [Culling](culling.md#shift-capture-time))
- **Turn left** and **Turn right**
- **Add to collection**, and **Remove from** each collection the frame
  is in, in any view (see [Collections](library.md#collections))
- **Go to folder**, which shows the frame in its own folder, selected,
  when you are looking at a collection, a search, or All roots
  (it is left out when that folder is already shown)
- **Reveal in file manager** (on Linux it opens the folder without
  selecting the file)
- **Export...**, or **Export N frames...** over a selection
- **Edit in...** (see [Edit in another
  app](export.md#edit-in-another-app))
- **Move back to** a folder, for frames in a rejects folder (see
  [Culling](culling.md))
- **Move to folder...**
- **Back up to** or **Bring back to**, for library roots with an
  archive (see [Archives](archives.md))
- **Delete...**, last, which asks first as the Delete key does

The menu bar's **Frame**, **Edit**, and **File** menus have most of
these too, for the selected frames.

On a selected frame, the menu acts on the whole selection. On a frame
that is not selected, that frame is opened first and the menu acts on
it alone.
