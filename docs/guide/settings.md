# Settings

**Settings** holds the choices that belong to your computer
rather than to a picture, in eight categories down its left side:
Interface, Library, Filmstrip, Editing, Export, Models, Keys, and
About. Click one, or press the up and down arrows or Ctrl+Tab, to show it; Tab goes
on into its rows. Each category is a few groups, each under a heading
in capitals. It opens at the category you left it at. It also
lists the lasting choices you make elsewhere: the canvas, the monitor and
soft proof profiles, and the export's format and color space. A
change in either place shows in both. This chapter lists each choice
in the order Settings shows it, then where greycard keeps its files.

Open it with **Settings** at the bottom of the left strip or on the
menu bar's **Edit** menu (on a Mac, the **greycard** menu), or press
**Ctrl+,**. Close it with **Done**, Esc, or a click outside. A number
you typed is taken when you press Enter or close the menu; anything
but a whole number puts the field back as it was.

## Interface

### Scale

How large greycard draws its type and controls, as a percentage of
the scaling your system already applies: 100 (the default) is the
size your system's own display scaling gives, 150 is half again as
large, and 75 is smaller. Type a whole number from 50 to 300; it is
taken on Enter or when the menu closes, and anything else puts the
field back.

The change applies the next time greycard starts, and the menu says
so until then. The whole window scales, panels and menus alike;
a picture at 1:1 still shows one pixel of the image on one pixel of the
screen. With the `SLINT_SCALE_FACTOR` environment variable set,
greycard draws at that factor instead, and the menu says so. A
capture taken with `--snapshot` or `--screenshot` is drawn at the
system's scale whatever the setting, so it looks the same on every
machine; set `SLINT_SCALE_FACTOR` for one at another size.

### Theme

The window's panels and text in **Charcoal** (default), a mid
**Grey**, or **Light**, changed at once; the blue accent is the same
in all three. **Lambda** is Charcoal with an orange accent and grey for
a slider or a switch at rest; the marks drawn on the picture stay
blue. **Studio** and **Studio Light** are a dark and a light pair of
cooler greys under a deeper blue, with white over it. The picture's
surround keeps its own **Canvas** setting, so the theme never changes
what a picture is judged against.

### Scroll bars

**Fade** (default) draws a list's or a panel's bar as a thin thumb
and lets the grid's and the filmstrip's fade away a moment after you
stop scrolling. **Stay** keeps every bar drawn, its track too, so a
panel that holds more below always shows it. Either way a bar widens
under the pointer.

### Scroll bar size

How thick every scroll bar is: **Thin** (default), **Medium**, or
**Wide**, changed at once. A wider bar is easier to see and to grab;
the filmstrip grows a few pixels taller to keep its bar off the
frames.

### Language

The window's language: **System** (default) follows your system's, or
pick **English** or a translation, each shown in its own name, such
as **Français**. An unknown saved language falls back to the system's language.
The change takes effect the next time greycard starts. When the list
has Japanese, Chinese, or Korean, Linux needs Noto Sans CJK to show
them, from your distribution's package for it (`noto-fonts-cjk` on
Arch, `fonts-noto-cjk` on Debian and Ubuntu,
`google-noto-sans-cjk-fonts` on Fedora); without it their text shows
as boxes.

### Workspace

#### Canvas

The surround behind the picture, **Black**, **Dark grey**, **Mid
grey**, **Light grey**, or **White**: the same choice as the swatches
beside **Canvas** in the Edit tab's **MONITOR** section, and as
**Shift+L**, **Ctrl+B** and **Ctrl+Shift+B** set it.

#### Show actual pixels at 200% and above

Off by default: past 100% the picture is magnified smoothly. On, each
pixel shows as a crisp block at whole zooms (200%, 300%, 400%), as an
export writes it. See [Develop](develop.md).

#### Keep the zoom between frames

Off by default: in Develop each frame you move to opens at fit or fill,
whichever you chose last, and the Loupe on the camera's JPEGs keeps the
zoom, centering a frame of another size. On, moving to another frame
keeps the zoom in Develop and in the Loupe, on either picture: fit stays
fit, and 1:1 stays 1:1. The view lands on the same spot of the next
frame, say 30% across and 60% down, so a burst shows the same detail,
and a frame where you zoomed or panned yourself earlier in the session
comes back where you left it. Compare is not affected. See
[Develop](develop.md) and [Culling](culling.md).

#### One section open at a time

Off by default. On, opening a section of the right panel folds every
other section of its tab, so the one you are working in has the room.
The Edit, Crop, Masks, Retouch, Effects, and Film tabs and Library's
right panel each fold their own, but a section on both Edit and Masks
(Light, Color, Curves, Mixer, Grading, Tint, and Detail), or on both
Effects and Masks (Grain), is folded or open on both at once. The left
panel's sections are not touched. Turning it on folds all but the
section you opened last. A section you open by its title is scrolled into
view as the others fold: all of it if it fits, else from its title.

#### Show the menu bar

Linux only, and off by default: whether the menu bar stays drawn at
the top of the window. Off, a tap of **Alt** shows it for one pick.
**Ctrl+M** and **View** › **Menu bar** turn the same switch.

#### Keep the selected frame centered in the filmstrip

Off by default: the filmstrip scrolls only far enough to show the
selected frame and one either side. On, the selected frame stays in
the middle and the others move past it.

#### Reset section order

Puts the sections of every tab and of the left panel back in their first
order, after you have dragged them around. It can be pressed once
something has moved.

### Color management

#### Monitor

The monitor's color profile, the same choice as the **MONITOR**
section's, with a chosen file's path and **Choose...** under the row
when it is **File**.

#### Soft proof

The profile and, on the row under it, the intent, **Perceptual** or
**Relative**, the soft proof shows the picture through: the same
choices as the **SOFT PROOF** section's, which still turns the proof
on and off.

## Library

### Start in

Where greycard opens when you start it without naming a folder.

| Choice | Opens |
|---|---|
| **Last folder** (default) | The folder of the frame you last had open |
| **Chosen folder** | The folder you pick in the chooser it opens, shown under the row |

Click **Chosen folder** again to pick another. If that folder is gone,
say on a drive that is unplugged, or empty, greycard opens the last
folder instead. A chosen folder that holds only folders opens as it
does from the folder tree when it is a root or under one: its folders
as tiles, or everything under it with **With subfolders** on. Under no
root, the last folder opens.

With **With subfolders** left on, **Last folder** opens the folder you
had open, with everything under it, when it is a root or under one.

greycard opens where you left off: Library's grid, Library's Loupe,
or Develop. A file you open greycard with opens in Develop.

### Show the filter bar

On by default. Turn it off and the filter leaves Library's toolbar, and
the grid or the frame takes the room of its sections. A filter you set
stays on, so the grid may show fewer frames than the folder holds; turn
the bar back on, or use the filmstrip's filter, to see or clear it.

### Cell size

The grid's cell, in pixels, from 96 to 512; 176 by default. Type a
size and press Enter, or close the menu. The toolbar's **Tile
size** slider, **Ctrl+wheel**, **+**, and **−** change it too, and the
row shows where they left it. On a window too narrow for two frames
across at this size, the grid lays them out smaller; the row keeps the one
you set.

### Resize with the wheel

On by default. Turn it off and **Ctrl+wheel** scrolls the grid and the
lightbox as the wheel alone does, never resizing them. **+** and **−**
still resize.

### File names, Ratings and flags, Edit badges, Divider lines

What each thumbnail in the grid displays. The same options appear on
right-click of a frame in the grid (under **Grid options**) and under
**View › Grid options** in the menu bar. See
[The grid's display options](library.md#the-grids-display-options).

| Row | Default | What it does |
|---|---|---|
| **File names** | On | Shows the filename and file kind above each picture. Off makes every row shorter. |
| **Ratings and flags** | Below the frame | Sets where stars and flags appear: **Below the frame** (the line under the picture), **On the frame** (compact bottom-left badge, shortening every row), or **Hidden**. Without the line below, stack buttons move onto the thumbnail. |
| **Edit badges** | On | Shows top-right status icons for edits, crops, denoising, and collections. |
| **Divider lines** | Off | Shows a 1 px divider between neighboring thumbnails, boxing each one. The pointer's highlight, a selected photo's grey ground, and a color label's tint then fill the box with square corners. |

### Double-click opens

Where a double-click on a frame in the grid opens it:
**Loupe**, the default, or **Develop**. With **Alt** (**Option** on a
Mac) held, a double-click opens it in the other one. A double-click on
a frame in the filmstrip does the same in Library.

### Back to Library

Which view Library shows when you come back to it from Develop:
**Last view**, the default, is the grid, Loupe, Compare, or lightbox
you left it in. **Grid** always opens the grid.

### Culling

#### Move on after a rating, flag, or label

Off by default. On, a rating, flag, or label key steps to the next
frame in Library's grid, Loupe, and Compare, while one frame is
selected; not in Develop. The same switch is at the
foot of **VIEW** in the Loupe and Compare. See
[Move on](culling.md#move-on).

#### Clear a rating by pressing its key again

Off by default: a rating key sets its rating, and pressing it again
changes nothing. On, pressing **3** on a frame that has 3 stars clears
them, as a label key clears its label. With several frames selected,
the key clears the rating only when they all have it.

### Sidecars

#### Edits go

Where a frame's edit file (its `.gcd`) is written.

| Choice | Where |
|---|---|
| **Beside the raw** (default) | `IMG_0001.CR3.gcd` next to `IMG_0001.CR3` |
| **Hidden folder** | a hidden `.greycard` folder inside the shoot's folder |

Both travel with the shoot when you copy the folder. greycard reads an
edit from either place, so changing this loses nothing. An edit file
saved by a newer greycard may not open in an older one (see
[Where your edits live](library.md#where-your-edits-live)).

Changing it moves nothing by itself. Each frame's edit moves to the
new place the next time it is saved, so a folder tidies itself as you
work through it.

#### Move the open frames' sidecars

Shown when frames are open. It says how many of their edit
files are in the other place. Click the button, then **Move 12
sidecars** to confirm, and they all move at once.

#### Write XMP sidecars

Off by default. Turn it on to share ratings, labels and keywords with
Lightroom or darktable: greycard then also writes a standard `.xmp`
beside each raw. An `.xmp` that is already there is read either way.

Picks and rejects have no standard XMP field. greycard writes them
in a field of its own, which other programs do not read, and a reject
with no stars also as a rating of -1.

### RAW+JPEG

#### JPEG beside a raw

**One frame** (default): the camera's JPEG beside its raw
(`IMG_0001.JPG` beside `IMG_0001.CR3`) goes with the raw as one frame,
its kind reading **CR3 + JPG**. **Separate frames**: each JPEG is a frame of its own,
with its own rating and its own sidecar, and moving or deleting the raw
leaves it where it is. The open folder changes at once. See
[A raw and its camera JPEG](library.md#a-raw-and-its-camera-jpeg).

### Thumbnails

A line each for the thumbnails and for the local previews says how
many are kept, their size against the limit, and the percentage, such
as "312 · 2.5 MB of 300 MB · 1%", with a bar under it that fills as
the limit nears. With the cache off, or while it is still counted, one
line says so instead.

| Item | Default | What it does |
|---|---|---|
| **Clear** | | Empties the cache, the pictures of edited frames included. Each folder's thumbnails are made again when it next opens, and an edited frame's in the background. |
| **Keep up to** | 300 MB | Room for the grid's and filmstrip's thumbnails, about thirty thousand frames at one size. When full, the ones used longest ago go. 0 turns the cache off. |
| **Previews up to** | 8192 MB | Room for local previews of the frames in your library, about 0.5 MB a frame. They let you cull a shoot on a drive that is unplugged or on a slow network. 0 keeps none. |

A folder you open again fills in at once from the cache, even after you
move or rename it.

### Missing frames

When a frame's file is deleted or moved away outside greycard, the
library keeps a record of it for when it turns up again. This says how
many such frames there are and since when the oldest has been missing.
**Forget missing frames** lets their records go; it asks once first, and
touches no file.

greycard looks at the disk again before it forgets anything. A frame
that may be on a drive that is offline, or that is on a network folder,
is not in the count and is kept; a line under the count says how many
there are. Nothing is offered while the library is being indexed. A
forgotten frame whose file comes back is read as a new one, its edit
and rating with it if its sidecar is there.

### Network folders

#### Rescan network folders

On by default, with **Rescan every** at 10 minutes. A library folder
on a network share can't be watched for changes, so greycard looks it
over this often instead. Turn the switch off, or type 0 minutes, and a
share is looked over only when greycard starts. Folders on your own
drives are watched and need no rescan.

## Filmstrip

Controls how the filmstrip lays out thumbnails and which overlays it shows. The same options appear on right-click of the filmstrip bar, empty strip space, or a thumbnail (under **Filmstrip**), as well as under **View › Filmstrip** in the menu bar. See [The filmstrip's layout](library.md#the-filmstrips-layout).

| Row | Default | What it does |
|---|---|---|
| **Layout** | Flexible-width tiles | **Flexible-width tiles** adapts each tile to its frame's aspect ratio. **Fixed-width tiles** gives every frame the same tile width. **Edge-to-edge** places frames side by side at their own aspect ratios with no text rows. |
| **Divider lines** | On | Shows a 1 px divider between neighboring thumbnails. |
| **File names** | On | Shows the filename and file kind above each tile. Off and greyed out under Edge-to-edge. |
| **Ratings and flags** | Below the frame | Sets where stars and flags appear: **Below the frame** (tile bottom row), **On the frame** (compact bottom-left badge, shortening the filmstrip), or **Hidden**. Under Edge-to-edge, Below the frame is greyed out and ratings appear on the frame. Without a bottom row, stack buttons move onto the thumbnail. |
| **Edit badges** | On | Shows top-right status icons for edits, crops, denoising, and collections. |

## Editing

### New edits

What a frame starts with before you have touched it.

#### Preset

The default preset: what every raw you have not edited starts from.
**None** by default. Pick any preset in your list, one with **Display
curve** set to AgX or with your usual **Sharpen**, say, and every
unedited raw follows at once, the open folder's too. Nothing is written
for them, and they still count as unedited.

A raw you exported from the window keeps the start it was exported
with, though it counts as unedited too.

Your first change to a frame records its whole start with it. From then
on the frame keeps what it has: choosing another preset here, or
changing this one, never moves an edited frame.
**Reset to original** goes back to the start the frame had, the preset
included.

A few things a preset can carry are left out of the start: masks, a
camera profile, a lens picked by hand, and a white balance saved from a
JPEG or TIFF. JPEGs
and TIFFs do not take the default preset. The grid keeps showing the
camera's own picture of a frame until you edit it.

Renaming the preset's group or moving it to another keeps it chosen.
Removing it from the list sets this back to **None**. If its file is
missing or cannot be read, raws start without it until it is back.

`greycard export` starts unedited raws the same way. `greycard develop`
does not. See
[From the command line](export.md#from-the-command-line).

A frame edited over a default preset opens read-only in a greycard
older than 0.16.

#### Lens corrections on new edits

On by default: whether a raw's new edit starts with the **LENS**
section on. Changing it reaches every raw you have not edited, the
open folder's too; a raw with an edit keeps its own. See
[Lens](develop.md#lens).

#### Crop

The aspect a frame's crop opens at when the frame has no crop of its
own: as you press **Crop**, **Draw**, **Level**, **Verticals**,
**Horizontals**, or **Four lines** on the Crop tab, or move to another
frame while you crop.

| Choice | The crop opens at |
|---|---|
| **Original** (default) | The frame's own shape, so dragging a corner keeps it |
| **Last used** | The aspect you last picked from the **Aspect** list, on any frame, this session or an earlier one. Turn **Portrait** against the frame, a tall crop on a wide frame, and later crops open that way up too; turn it back and each crop follows its frame |
| **Free** | Any shape |

Opening the crop changes nothing in the frame's edit until you drag,
draw or pick an aspect, with one exception: under **Last used** at a
ratio, pressing **Crop** crops the frame to it at once. A frame you
move to while cropping is not cropped until you touch its crop. A
frame you have already cropped keeps its crop and its aspect. See
[Cropping](crop-and-retouch.md#cropping).

#### Retouch

What makes a new Fill, **Patch**, **Fast**, or **Best**: the same
choice as the buttons above the Retouch tab's list. See
[Fill and its model](crop-and-retouch.md#fill-and-its-model).

### Presets

Says whether any of the develop presets that come with greycard are
missing from your list. **Restore** puts back the ones you removed.

## Export

### Defaults

#### Format

The format an export is written in, the same choice as the Export
menu's **Format** row.

#### Color

The color space an export is written in, the same choice as the Export
menu's **Color profile** row.

### Edit in

The apps the frame menu's **Edit in** opens a frame in, one a row by
name, in the order you added them. **Add...** picks another; **×** takes
one off. Each can have a name of its own, **TIFF** or **Raw** for what
it is handed, and the arguments it starts with. For a **Raw** app, **The
app corrects the lens** says whether its files come back with the lens
corrected. See [Edit in another app](export.md#edit-in-another-app).

### Metadata

**Author** and **Copyright**.

Your name and your copyright notice, written into every export: EXIF
Artist and Copyright, and the XMP's `dc:creator` and `dc:rights`.
Separate several authors with `;`. Taken on Enter or as the menu
closes; the next export carries them. Empty is none, and the camera's
own stand. **Metadata: None** writes neither. See [From the command
line](export.md#from-the-command-line).

## Models

**Folder** shows where the models are kept: the cache folder by
default (see
[Where greycard keeps its files](#where-greycard-keeps-its-files)),
which is on the system drive. The models take several GB, so on a
small system drive pick another with **Choose...**; **Use default**
goes back to the cache folder. If the old folder holds models,
greycard asks **Move the models there?** **Move** copies each model's
files, checks them, and only once all of them are there deletes the
old copies. A model file the new folder already has at the same size
is kept, one of another size is replaced, and the two small records
greycard keeps beside the models are merged. Nothing else in either folder is touched. If any file fails to
copy, nothing is deleted and the models stay where they were. On
Windows an old copy still in use cannot be deleted: it stays in the
old folder, to delete by hand once greycard is closed.
**Leave them** uses the new folder and leaves the old one as it is.
The change takes effect at once, and the command line uses the same
folder. Neither button works while a download or a move runs. A
folder that is the current one under another path, or inside it, or
holding it, is not taken.

greycard leaves a small `.greycard-models` file in a folder you
choose. If the chosen folder cannot be found, say on a drive that is
unplugged, the line says **Cannot find** it and every model shows as
not downloaded until it is back. greycard never makes the folder
itself, and never falls back to the cache folder.

Every model greycard knows, under what it is for (**MASKS**,
**REMOVE**, **DENOISE**), with its license, its size, and where it
stands: in the store, downloading, or skipped, with why. On Windows
with an Intel NPU, the last line under **DENOISE** is Intel's OpenVINO
provider, which the learned denoiser runs on there. **Download all**
downloads every model this computer can run that is not in the store
yet, one at a time; the button shows how much that is. Without a GPU
with WebGPU, or on a card too small or without 16-bit floats, the
generative remove is skipped; of the Subject model's two copies, only
the one this computer uses comes. Where the AI features are off until
ONNX Runtime for the CPU is downloaded, Download all takes it first,
as it does Intel's OpenVINO provider where it is listed.
If one download fails, its line says why and the rest go on. Each
download is also a job on the jobs list at the right of the top bar
from the moment it is asked for, by percent once it starts coming.
Each model's full license is written beside it in the store. A download
cannot be stopped once it has started. On a Mac, Download all also
prepares Core ML for Sky and the denoiser, so their first use is as
quick as the next, and brings the Depth model's Core ML file.

**FILM**, below the models, is the film and paper stocks of Develop's
[Film section](develop.md#film), about 14 MB, with their licenses and a
**Download** of their own. **Download all** does not bring them.

## Keys

Every key you can move, under the heading of its group: click an
action's key, then press the new one. See
[Keys](../user-guide.md#keys).

### Mouse side buttons

Under **MOVING AROUND**, below the keys for going back and forward,
**Mouse side buttons in Loupe and Compare views** sets what a mouse's
back and forward side buttons do there. Everywhere else they go back
and forward through the screens you have seen, as **Alt+←** and
**Alt+→** do (see [Back and forward](culling.md#back-and-forward)).

- **Go back or forward**, the default: the same as everywhere else.
- **Previous or next frame**: they move between frames as ← and → do,
  and with **Shift** held they add to the selection.

**Reset to defaults** sets it back to **Go back or forward**.

With **Alt** held, the side buttons move between frames in the Loupe,
Compare, and Develop whatever this is set to, as **Alt** and the wheel
over the picture do.

## About

Under **UPDATES** the version you are running, **Support greycard**,
and the check for a newer one, then the folders greycard keeps its
files in (see
[Where greycard keeps its files](#where-greycard-keeps-its-files)).

### Updates

#### Check for a new version at launch

On by default. At most once a day, greycard asks GitHub whether a newer
release is out, sending only its version number. If there is one, a
button with an arrow shows in the top bar: click it, then the version's
row to open the release page, or the row's **×** (**Not now**) to put
that version away. Nothing is downloaded or installed.

Turn the switch off to stop the check. **Check now** checks at once,
whether the switch is on or off.

#### Support greycard

Beside the version, **Support greycard** opens greycard's Ko-fi page
in your browser, where you can leave a tip.

## Not in Settings

Some choices live where you use them, and are remembered from one
session to the next:

- **With subfolders**, in the left panel's folder tree
  ([Library](library.md))
- the Export menu's other choices and export presets, and the folder
  exports go to ([Exporting](export.md))
- how many frames go across the lightbox
  ([Culling](culling.md#the-lightbox))
- whether the window closed on Library's grid, and the **Picture**
  switch in the Loupe's **VIEW** section
  ([Culling mode](culling.md#culling-mode))
- the grid's sort order, for each kind of view
  ([Sort order](library.md#sort-order))
- **Fine edges**, for new Objects, and for new Subjects and Backgrounds
  ([Masks](masks.md))

## Where greycard keeps its files

Your edits are beside your raws (see [Edits go](#edits-go)). Everything
else is in these folders. Deleting a cache folder costs only time:
greycard makes it again, and downloads models again when needed.

| What | Linux | macOS | Windows |
|---|---|---|---|
| Settings, export presets, the export queue | `~/.config/greycard` | `~/Library/Application Support/greycard` | `%APPDATA%\greycard` |
| Develop presets | `~/.config/greycard/presets` | `~/Library/Application Support/greycard/presets` | `%APPDATA%\greycard\presets` |
| Library index and its list of folders | `~/.local/share/greycard` | `~/Library/Application Support/greycard` | `%LOCALAPPDATA%\greycard` |
| Collections | `~/.local/share/greycard/collections` | `~/Library/Application Support/greycard/collections` | `%LOCALAPPDATA%\greycard\collections` |
| Looks (fitted ones in `fitted`) | `~/.local/share/greycard/looks` | `~/Library/Application Support/greycard/looks` | `%APPDATA%\greycard\looks` |
| Camera profiles (`.dcp`) | `~/.local/share/greycard/profiles` | `~/Library/Application Support/greycard/profiles` | `%APPDATA%\greycard\profiles` |
| Thumbnails and local previews (cache) | `~/.cache/greycard/thumbs` | `~/Library/Caches/greycard/thumbs` | `%LOCALAPPDATA%\greycard\thumbs` |
| Downloaded models (cache, or the folder chosen under [Models](#models)) | `~/.cache/greycard/models` | `~/Library/Caches/greycard/models` | `%LOCALAPPDATA%\greycard\models` |
| Saved masks and denoiser results (cache) | `~/.cache/greycard/masks`, `~/.cache/greycard/denoise` | `~/Library/Caches/greycard/masks`, `.../denoise` | `%LOCALAPPDATA%\greycard\masks`, `...\denoise` |
| Lens database (cache) | `~/.cache/greycard/lensfun` | `~/Library/Caches/greycard/lensfun` | `%LOCALAPPDATA%\greycard\lensfun` |
| Logs | `~/.local/state/greycard` | `~/Library/Logs/greycard` | `%LOCALAPPDATA%\greycard\logs` |

The settings file is `settings.json`, the export queue
`export-queue.json` and the library index `library.sqlite`. The
current log is `greycard-ui.log`, and the three runs before are kept as
`greycard-ui-1.log` (the latest), `greycard-ui-2.log`, and
`greycard-ui-3.log`.

The window opens as it was closed: its size, whether it was
maximized, and its place, unless its monitor is gone or the place is
off the screens (Wayland lets an app ask for no place, so there only
the size and the maximize). Closed in full screen, it opens in full
screen, and leaving it returns to the window it was before. The
settings file keeps it, on this machine alone.

A settings file that will not parse, a hand edit with a typo say, is
moved aside as `settings.json.bad` and the run starts on the defaults.
A fresh file holding the defaults reappears at the first write, the
launch's update check included.

The library index is kept out of the cache, because rebuilding a large
library takes a long time.

On Linux, and on any system where they are set, the standard
`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and
`XDG_STATE_HOME` variables move these folders.

`GREYCARD_MODELS_CPU=1` runs the learned models on the CPU alone,
without the generative remove; the picture itself keeps the GPU. Set
it when starting greycard, for a GPU too slow for the masks and the
denoiser.

`GREYCARD_NPU_OFF=1` keeps the learned denoiser off an Intel NPU, and
greycard then neither offers nor downloads anything for it. Set it
when starting greycard, to compare the NPU with the graphics card, or
for a picture that looks wrong only on the NPU.

`GREYCARD_SHADER_VARIANTS=off` draws the picture through one general
shader rather than the quicker ones built for each kind of edit. Set
it to tell whether those are behind a freeze or a crash on your
graphics driver.

`GREYCARD_HELD_REDUCE=0` develops the whole picture while you hold
Texture, Clarity, Structure, or Dehaze with the picture at fit, rather
than the smaller one that keeps up with the drag. Set it if a pattern
shows only while you drag. On a Qualcomm Adreno this is already so, and
`GREYCARD_HELD_REDUCE=1` brings the smaller picture back.

On Linux under Wayland, `WGPU_BACKEND=gl` in the environment is set
aside for the run, since the window cannot start on it there, and the
log says so. Other values, and other systems, are left alone.
