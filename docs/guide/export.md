# Exporting

An export writes a frame as a JPEG, PNG, TIFF, WebP, or JPEG XL under its edit. This
chapter covers the Export menu, export presets, exporting several
frames, the export queue and exporting from the command line.

greycard never changes the raw. The export is a new file.

## Opening the Export menu

- Click the **Export** button at the right of the top bar, and choose
  **Export...**.
- Press **Ctrl+Shift+E**.
- Right-click a frame and choose **Export...**.

With two or more frames selected, the menu's title says **Export 3
frames**, and each frame is written under its own edit.

### Export again at once

**Ctrl+E** exports the selected frames with the menu's choices as they
stand, where **Output folder** and **Subfolder** say, at once:
the menu does not open. The first time, before any export has gone
out from the menu, **Ctrl+E** opens the menu instead, as
**Ctrl+Shift+E** does.

Enter presses **Export** unless a field or a control has the focus.
Esc presses **Cancel**, or first cancels a preset name or a queue
clear in hand.

### The Export button

The **Export** button at the right of the top bar opens a menu from any
module. Its title shows how many frames are selected. The button is
dimmed when no export can start (no frame selected, the Export menu
open, a frame developing, or an export already running).

| Row | What it does |
|---|---|
| **Export...** | Opens the Export menu (same as **Ctrl+Shift+E**). |
| **Export with the last settings** | Exports immediately using the Export menu's current settings (same as **Ctrl+E**). Shown once you have exported from the menu at least once. |
| **Small JPEG** | Exports a JPEG at quality 92 with a 2048 px long edge. |
| **Full-size JPEG** | Exports a JPEG at quality 92 at the original resolution. |
| A preset | Exports with that preset. Up to three are shown (most recently used first), with the rest under **More presets**. |

**Small JPEG**, **Full-size JPEG**, and presets saved with an **Output
folder** open the folder chooser first (starting at the last export
folder). Picking a folder starts the export, and an **Output folder**
chosen in the Export menu becomes that one too; canceling exports
nothing. Presets saved as **Beside each original** export at once.

Quick exports and preset exports from this menu do not change the Export
menu's settings, so **Ctrl+E** continues using whatever you configured
there. All other options on the two quick exports use the menu's
defaults.

If a menu export fails validation (such as an empty watermark or a
missing folder), nothing is written and the Export menu opens on those
settings with the error message.

Use the arrow keys to navigate the menu, Enter to activate a row, Right to open
**More presets**, and Esc to close it.

## The menu, row by row

| Row | Choices | Default | What it does |
|---|---|---|---|
| **Format** | **JPEG**, **PNG**, **TIFF 8-bit**, **TIFF 16-bit**, **WebP**, **JPEG XL** | JPEG | JPEG for sharing. PNG is lossless. TIFF 16-bit keeps the most tonal detail, for printing or further work in another editor. TIFF 8-bit is the same file with 8-bit samples, dithered as a PNG is. WebP is lossless too, and smaller than a PNG; it takes no side longer than 16383 px. JPEG XL up to a **Quality** of 95 is about half the size of the JPEG and keeps detail much as it does, but smooths fine color noise more; at 98 and 99 it keeps more and saves less, and at 100 it is lossless at 16 bits; fewer programs open one. |
| **Quality** | 50 to 100 | 92 | JPEG and JPEG XL only. Higher is a larger file with fewer artifacts. A JPEG XL at 100 is lossless, and much larger than at 99. |
| **Long edge** | **Full**, **4096**, **2048**, **1024**, **Custom** | Full | The size of the picture's longer side, in pixels. A number larger than the picture leaves it as it is; **Enlarge** makes it larger. |
| **Enlarge** | **Off**, **1.25x**, **1.5x**, **2x** | Off | Shown with **Full**. Makes the export that much larger on each side, for a large print, and the menu shows the size that comes out. It spreads the picture's pixels over more of them and adds no detail. An enlarged export over 200 megapixels is refused, and so is a WebP over 16383 pixels on a side. |
| **Pixels** | a number | 1600 | Shown with **Custom**. The menu shows the size that comes out, such as 1600 × 1067. |
| **Sharpen** | **Off**, **Low**, **Standard**, **High** | Standard | Sharpens the picture after it is made smaller or enlarged, since both soften it. It does nothing at **Full** size with **Enlarge** off, and the label is dimmed then. A frame whose edit has an [Output sharpen](develop.md#output-sharpen) takes that instead, and the menu says so. |
| **Color profile** | **sRGB**, **Display P3**, **Rec.2020**, **Adobe RGB**, **ProPhoto RGB**, **Gray Gamma 2.2**, or a profile from **Add color profile from a file...** | sRGB | sRGB for the web and most screens. Display P3 for recent phones and Macs. Rec.2020 for the widest color. Adobe RGB for a print lab or a workflow that asks for it; it has its own gamma, and the file's profile says so. ProPhoto RGB for a workflow that works in it. **Add color profile from a file...** exports to an RGB matrix ICC profile you load; see [A profile from a file](#a-profile-from-a-file). Gray Gamma 2.2 writes one grey channel; see [Grey](#grey). |
| **Embed profile** | on or off | on | Writes the color profile into the file, so other programs show its colors correctly. Leave it on. Outside sRGB, and in a JPEG XL, the color is always written, and the switch shows on and greyed. |
| **Metadata** | **All**, **No edit**, **None** | All | What the file says about where it came from. See below. |
| **Subfolder** | a folder name | empty | A folder to put the files in, inside the **Output folder**. See [Into a subfolder](#into-a-subfolder). |
| **Name** | a pattern | `{name}` | What each file is called. See [The file's name](#the-files-name). |
| **If it exists** | **Increment**, **Overwrite**, **Overwrite if changed**, **Skip** | Increment | What happens when a file of that name is already there. See [When a file is already there](#when-a-file-is-already-there). |
| **Reveal in file manager when done** | on or off | off | Shows what was written in your file manager as the export finishes. It is kept for every export, and is not part of a preset. |
| **Watermark** | **Off**, **Text**, **PNG** | Off | A mark laid over the picture. See [Watermark](#watermark). |
| **Border** | **Off**, four colors, **Picture average** | Off | A band of color around the picture. See [Border](#border). |
| **Output folder** | **Choose...** | the last folder chosen | Where **Export** writes, at the foot of the menu. See [Where the files go](#where-the-files-go). |

### A profile from a file

**Add color profile from a file...**, under the color spaces, opens a
chooser for an ICC profile, and the export is made in it. Each profile
you load stays on the list as a row of its own, by its description, and
the last five are kept. A profile that is not an RGB matrix profile is
refused, and the status line says "not loaded" and names the file.

### Eight bits

A JPEG, PNG, TIFF 8-bit, or WebP has 256 levels a channel, so a smooth
gradient such as a sky can band. These exports are dithered, with
noise too fine to see, so it does not. A JPEG is dithered at
**Quality** 95 and above, where its compression keeps the dither; below
that it is rounded.

### Grey

**Gray Gamma 2.2** writes every picture as a greyscale JPEG, PNG,
TIFF, or JPEG XL under a grey profile, for a print or a page that asks for one.
Color in the picture is dropped: toning, the light tint in grain, and
a watermark in color all become their grey. A picture made black and
white looks the same as in sRGB, one channel in place of three.

A WebP has no greyscale form, so it is written as grey in sRGB.

The picture on screen keeps its color; only the file is grey.

**Edit in** writes sRGB, in color, when a grey space is chosen. A grey
export opened in greycard shows the tones it was exported with.

### Metadata

- **All**: the camera's details (camera, lens, settings, date) and the
  edit that made the picture. Where the file names no lens, the one
  greycard found or you picked is named.
- **No edit**: the camera's details, without your edit. Use it for a
  picture you hand on without your recipe.
- **None**: nothing but the color profile. The camera, the time, any
  location, and your author and copyright are left out.

Under **All** and **No edit**, the frame's star rating and color label
go in too, as Lightroom writes them (`xmp:Rating` and `xmp:Label`); a
reject is not written. The frame's title, caption, and place from its
**METADATA** section (a sublocation, a city, a state or province, and
a country) go in as well. A GPS position a geotagger such as GeoSetter
wrote into the frame's XMP sidecar goes into the file's GPS tags in
place of the camera's; one that only repeats the camera's position
keeps the camera's GPS tags as they are. A Nikon raw whose camera recorded the time
only in its World Time setting keeps its time zone.

### Watermark

Choose **Text** to type a line, such as "© Name", and pick
**White** or **Black**. Choose **PNG** and click **Choose...** to
pick a PNG; its transparency is kept.

Click a square in the 3 × 3 grid to place the mark (bottom right by
default). Then set:

- **Size**: the mark's width, 1 to 50 % of the export's long side
  (15 % by default).
- **Margin**: the gap from the edge, 0 to 10 % (2 % by default).
- **Opacity**: 5 to 100 % (60 % by default).

Because size and margin are a share of the long side, the mark looks
the same on a 2048 px export as on a full-size one. On a narrow crop it
shrinks to stay inside its margins.

The export stops, and says why, rather than write an unmarked file when:

- the text is empty or no PNG is chosen
- a character has no font that can draw it, such as a color emoji

Text is set in the system's sans-serif font.

### Border

A border frames the picture in a band of one color, as a mat does a
print. Click a swatch to turn it on: **White**, **Light grey**, **Dark
grey**, **Black**, or **Picture average**, which takes the picture's own
average color. **Off** takes it away.

**Width** is a share of the picture's long side, 0.5 to 25 % (5 % by
default), so a preset frames a 2048 px export and a full-size one
alike. The border is added outside the picture, never cut into it,
so the file is larger than **Long edge** by the band on each side. The
line under the slider gives the file's size: "Added outside the
picture; the file is 2252 × 1569."

A watermark goes over the border, and its margin is measured from the
file's edge, so a small margin puts it in the band, where a signature
on a framed print goes. To keep it on the picture, make the margin
wider than the border.

The border is not shown in the viewport. An export preset keeps it.

## Export presets

A preset keeps every choice on the menu under a name, such as "Web
2048" or "Print".

- **Save as...** at the top of the menu asks for a name. Press
  **Save**. If a preset of that name is there, the button reads
  **Replace**.
- **Preset** picks a saved one. **None** is no preset.
- **Delete** removes the preset shown.
- "(edited)" beside the name means the menu no longer matches the
  saved preset. Save it again to keep the change.

A preset keeps its **Subfolder** too, so a Web preset can write into
`web` and a Print one into `print`, and whether the files go beside each
original or in the **Output folder**. Which folder that is belongs to
the menu, not to the preset. Presets are kept in the settings file.

## Where the files go

### The output folder

At the foot of the menu, above its buttons, **Output folder** says where
**Export** will write. It writes there at once, without asking, for one
frame or a set.

Until you choose a folder it says **Beside each original**: each frame
goes into its own raw's folder. **Choose...** picks one folder for all of
them. It is kept, after a restart too, so a day's exports land in one
place. **Reset**, beside a chosen folder, goes back to **Beside each
original**.

**Choose...** opens on the folder shown, or on the last one you chose
after a **Reset**. If that folder is gone, as on an unplugged drive, it
opens on the nearest folder above it that is still there.

If the folder is missing or can't be written to when you press
**Export**, the status line says so and the chooser opens. Choose
another and the export goes there; cancel and nothing is exported.

### The file's name

By default each frame is written under its own name with the format's
extension: `IMG_0001.CR3` becomes `IMG_0001.jpg`. **Name** holds a
pattern, text with these tokens in it:

| Token | Becomes |
|---|---|
| `{name}` | the source file's name, without its extension |
| `{num}` | the last number in the source file's name, `0042` of `IMG_0042`; nothing for a name with no digits, and a `-`, `_`, space, `.`, or `/` beside it goes too |
| `{seq}` | the frame's number in the export, from 1, as wide as the last number needs (`01` to `12` for twelve frames) |
| `{seq:101}` | the same from 101; `{seq:0001}` is at least four digits wide |
| `{total}` | the number of frames in this export set, without leading zeroes |
| `{date}` | the day it was taken, as `2026-10-31`; with no capture date, the day the file was last written, and with no file, today |
| `{yyyy}`, `{mm}`, `{dd}` | the year, month, and day on their own, as `2026`, `10`, and `31` |
| `{hours}`, `{mins}`, `{secs}` | the capture time's hour, minute, and second, each two digits |
| `{ms}` | the capture time's milliseconds, three digits; `000` when not recorded |
| `{date:%Y%m%d}` | the day by `%Y`, `%y`, `%m`, and `%d` (`%%` for a `%`): `20261031` |
| `{date:%Y%m%d-%H%M%S}` | the time it was taken too, by `%H`, `%M`, and `%S`: `20261031-143005`, so frames from several cameras sort by time; midnight when only the day is known |
| `{camera}` | the camera's make and model, as the import shows it, or "Unknown camera" |
| `{title}` | the frame's **Title** from METADATA, or the original file name for a frame without one |
| `{folder}` | the frame's folder under its [library root](library.md#roots-your-library), such as `Travel/2024/Corsica`; nothing for a frame in the root itself, and a `-`, `_`, space, `.`, or `/` beside it goes too |

So `Trip {date} {seq}` names a set of twelve `Trip 2026-10-31 01.jpg`
to `Trip 2026-10-31 12.jpg`. The day is the capture time with any
[time shift](culling.md#shift-capture-time) applied. The line under
the field shows the first frame's file as the pattern names it. A
pattern with an unknown token, an unclosed `{`, or nothing left in it
names each frame as `{name}` would; the line shows that name in
yellow, and the log says why. The pattern is kept in a preset and
for **Ctrl+E**.

The time tokens use the shifted capture time too, keeping its recorded
fraction. With no capture date, the time is the file's modification
time and `{ms}` is `000`. `{name}` keeps the source's name instead,
including any time it was named with at import.

For `{ms}`, greycard reads the source file's metadata even when the
frame is in the library index, which stores times only to the second.
This extra read can slow naming, especially for files on a network drive.

`{total}` counts the batch when it is queued, including any frames later
skipped or not written. Each queued batch has its own total. Use
`({seq} of {total})` to number an export set, such as `(01 of 12)`.

A frame with no title has its original file name in the title's place:
`{date}_{title}` writes `2026-10-31_Dusk.jpg` for a frame titled Dusk and
`2026-10-31_IMG_0001.jpg` for one with no title. Frames that share a
title are numbered: `Dusk.jpg`, `Dusk-1.jpg`. A title too long for a file
name is cut, and the rest of the pattern is kept.

A `/` in the pattern makes a folder under the destination:
`{yyyy}/{mm}/{date}-{name}` writes `2026/10/2026-10-31-IMG_0001.jpg`,
and `{date:%Y}/{camera}/{name}` writes
`2026/Canon EOS R5/IMG_0001.jpg`. The line under the field shows the
path. The folders are made as the files are written. Except for
`{folder}`, only a `/` you type makes one: a `/` inside
what a token becomes, as in `{date:%Y/%m}`, is written `_`. A pattern
cannot lead out of the destination.

`{folder}/{name}` makes your library's folders again in the **Output
folder**. With `~/Pictures` a library root,
`~/Pictures/Travel/2024/Corsica/IMG_0001.ARW` exported to
`/mnt/backup/Photos` is
`/mnt/backup/Photos/Travel/2024/Corsica/IMG_0001.jpg`. Keep the `/` after
it: in the file's own name the levels are joined with `_`, so
`{folder}-{name}` writes `Travel_2024_Corsica-IMG_0001.jpg`. A frame that
is under no library root has the name of the folder it is in. Frames of
two roots go into one tree, so folders of the same path in both are one
folder there.

Two frames of one name, such as a raw and its camera JPEG, or two the
pattern names alike, are told apart with `-1` on the second
(`IMG_0001-1.jpg`), `-2` on a third.

In the frame's own folder an export takes the frame's own name, and
never the place of a file greycard cannot prove it wrote, whatever
**If it exists** says and however you export. Beside the camera's own
`IMG_0001.JPG`, the raw's export is `IMG_0001-1.jpg`, and the next
export finds that file again. An export you have since retouched and
saved in another program is yours: the next export goes beside it. A
number that is another raw's or version's name is passed over, so
`IMG_0001-1.jpg` stays free for `IMG_0001-1.CR3`.

greycard proves a file by the size and hash it notes in the frame's
history at each export. An export with `--no-sidecars`, or with a
setting such as `--exposure` in place of the frame's edit, is not noted,
so there each run adds another file.

Under **Metadata: None** nothing in a JPEG tells it from the camera's,
so one with the raw's very name is written `IMG_0001.greycard.jpg`.
Before 0.16.0 every export into the frame's own folder was named that
way. Those files are left as they are, so the first export of such a
folder writes every photo again, under **Skip** too.

A file of that name already there follows **If it exists** (below),
for one frame as for a set.

### A version of a frame

A [version](presets-and-history.md#versions-of-a-frame) is written
with its name after the frame's: the version Warm of `IMG_0001.CR3`
becomes `IMG_0001-Warm.jpg`. Characters a file name can't hold become `_`.
The export is recorded in the version's own history, and the status
line and the queue name it "IMG_0001 (Warm)".

### Into a subfolder

Type a folder name in **Subfolder**, such as `export` or `export/web`,
and the files go into that folder, made when needed, inside the place
**Output folder** shows:

| **Output folder** | **Subfolder** | Frames from three shoots go into |
|---|---|---|
| Beside each original | empty | each shoot's own folder |
| Beside each original | `web` | three `web` folders, one in each shoot |
| `~/Exports` | empty | `~/Exports` |
| `~/Exports` | `web` | `~/Exports/web` |

Tokens such as `{yyyy}` go in **Name**, not **Subfolder**; a subfolder
name with `{` or `}` is refused.

A line under the field says so: "Saved in web beside each original." or
"Saved in web in the Output folder." It shows the name as it will be
used, so `./export//web/` shows as `export/web`: spaces around the name,
a leading `./` and doubled slashes are cleaned away.

The name must go down from the folder it is made in. A full path, or
one with `..`, is refused: the reason shows under the field in yellow, and
**Export** is dimmed until the name is fixed.

## When a file is already there

**If it exists** decides:

- **Increment** writes beside it as `IMG_0001-1.jpg`.
- **Overwrite** replaces it, whatever it is, a file that another
  program puts at the name while the frame is being developed too. In
  the frame's own folder it replaces only a file greycard wrote and
  nothing has changed since; beside any other it writes a new one.
- **Overwrite if changed** passes over a file that is already what
  this export would write, and writes over a file greycard made that
  is out of date, such as after you edited the frame, without asking.
  A file greycard did not make, or cannot prove it made, is asked
  about on the menu below, where **Keep both** writes beside it. The
  queue and the command line do not ask: they write beside it, and the
  next run passes over or updates that new file rather than adding
  another. greycard proves a file by the frame's own export record, so
  it cannot prove an export made before 0.14.0, one changed since by
  another program, or one from the command line with `--no-sidecars` or
  with a setting such as `--exposure` in place of the frame's edit.
  Under those two, each run adds another copy. A file that another
  program puts at the name while the frame is being developed is
  treated the same way. A frame whose last export was
  made without something its edit names, such as a model that was not
  downloaded, is never passed over.
- **Skip** leaves it and writes nothing. In the frame's own folder it
  does so only for a file greycard wrote and nothing has changed since;
  beside any other it writes the export.

Under **Overwrite**, greycard first checks for files it would replace;
under **Overwrite if changed**, for files it cannot prove it made.
If any are there, a menu lists every one by its full path and asks:

- **Keep both** (the default, and what Enter does) writes each new
  file beside the old one under the next free name. It never writes
  over an earlier copy, so answering it again adds another file.
- **Overwrite**, in red, replaces them. Only a click reaches it.
- **Cancel** or Esc exports nothing.

## While it runs

The status line shows progress. Press Esc to finish the frame in hand
and leave the rest. In every view, a running export also shows on one
card, with a bar, its count and a **Stop** that does the same.

Each export is also a job on the jobs list, at the right of the top
bar: its frames and where they go, how far it has got, and a square
that stops it as Esc does. An export where a frame did not
go stays on the list, in red, until its **×** dismisses it or you quit.
Its row names each frame that failed and says why.

When it is over, the folder button on the card shows what it wrote in
your file manager: the file itself, or the folder of several (the first
one's, if they went to more than one). Turn on **Reveal in file manager
when done** in the Export menu to have every export do so by itself,
unless you stopped it.

If an edit uses something this computer has not got, such as a
Subject mask whose model is not downloaded, the file is still written
without it, and the status line says so.

## The export queue

The queue keeps exports to run later, such as a day's picks to send
once you are done editing.

1. Set up the menu as for an export.
2. Click **Add to queue**. The batch goes where **Output folder** and
   **Subfolder** say now. Nothing is exported yet.
3. Repeat for other frames or other presets.
4. When ready, open the Export menu and click **Export the queue**.

What is kept for each batch:

- the frames, each under its edit as it was when queued (later changes
  to a frame are not used)
- the menu's choices and the preset's name
- the destination

The foot of the menu lists the batches, one row each with its preset
(or format), its frame count, and its folder, above a count such as
"2 batches, 3 frames queued". The bin at a row's end removes that batch
at once, without asking, except the batch being exported. The queue
survives quitting and restarting, and never runs on its own.

When it runs:

- Batches are sent in the order they were added.
- **Stop** on the card, or Esc, stops after the frame in hand. The rest stay
  queued.
- A frame whose file is not there, such as on an unplugged drive,
  stays queued and is named in the status line.
- A destination folder or a watermark PNG that is not there stops the
  queue, with the reason. Nothing in it is lost.
- A frame that fails leaves the queue. The jobs list names it and
  says why.
- It does not ask before replacing files: each batch uses the **If it
  exists** choice it was queued with.

**Clear** empties the whole queue after asking.

While the queue runs, the status line counts across the whole run,
such as "exporting 3 of 12", and the line at the end counts every
frame it sent.

### The queue in the grid

Click **EXPORT QUEUE** in Library's left panel to see every queued frame
as a tile. The tiles are grouped under a heading for each destination,
such as "JPEG quality 92, long edge 2048, sRGB, to edited beside each
original", with how many frames go there. Batches whose choices and folder
read the same share a heading. A frame queued twice shows twice.

- **Delete**, or **Remove from queue...** in the frame menu, takes
  the selected frames out of the queue after asking. Their files are
  not touched. A batch left with no frames goes. The frames of the batch
  being exported stay.
- While the queue runs, the frame being written shows a running bar.
- Double-click a tile, or press **E**, to open the frame as it will
  export: under the edit it was queued with, not its edit now. The
  filmstrip shows the queued frames in the grid's order, without the
  headings. **G** goes back to the queue's grid. A line at the top of
  the right-hand panel says the frame is queued for export.
- **Library** and **Develop** in the left module strip leave the
  queue's view, back to what you had open before it, on the same frame,
  with its tools.
- Editing is off in the queue's view, in the grid and the Loupe alike.
  Develop's tabs, the presets, the history, and the snapshots are
  hidden. Undo, paste, sync, versions, turns, and presets do nothing,
  and the frame menu dims them. Zoom, Fit, the scopes, soft
  proof, and the rating, flag, and label keys still work, as does
  Library's Loupe. **Export** is for the queue's run here: an export of the
  selected frames does nothing.

## Edit in another app

To finish a frame in another editor, add its app once with **Add...**
under **Settings > Export > Edit in**: an application on a
Mac, a program on Windows, and a program or its desktop entry
(`.desktop`) on Linux. The frame menu then offers **Edit in...**; with
two or more apps, **Edit in** opens a submenu of them by name. An app
no longer on the disk is left out of the menu but stays on the list
until you take it off with **×**.

**Edit in...**, or an app in the submenu, exports the frame
right-clicked, with its edit (a version as itself), as a 16-bit TIFF
at full size in the color space the Export menu holds. The file goes
beside the raw, named after it with `-edit`, such as
`IMG_0001-edit.tif`, or `IMG_0001-edit-1.tif` when that is taken.
greycard then opens it in the app. If the app will not start, the
status line says so; the TIFF stays, to open in the app yourself.

When the app saves the file, greycard indexes it and shows it beside
the raw as a frame of its own, in the raw's stack if it has one or in
a new stack of the two, opened. Each later save shows too, a second
or two after the app has finished writing it, in the strip, the
grid, and Develop when the file is open there, under any edit you
gave it in greycard. Each export adds a line to the
frame's **HISTORY**, as any export does.

The app must save over that same file for the edit to come back and
stack. Saving to a file of its own instead, such as Affinity Photo's
`.afphoto` or Evoto's own export, leaves the TIFF as greycard wrote
it. In a folder under a watched root, the TIFF is listed as soon as
it is written and joins the stack at the app's first save.

### A raw-first tool

A tool that develops raws itself, such as DxO PureRAW, wants the raw and
not a TIFF. On its row under **Settings > Export > Edit in**, choose
**Raw** in place of **TIFF**. **Edit in** then exports nothing: it
starts the app with the raw's own path, and the frame's **HISTORY** gets
a line, "Sent to" and the app's name, once the app has started. **The
app corrects the lens**, on its row, says whether the files it hands
back have the lens corrected already. A raw app is greyed in the menu
for a JPEG, a TIFF, or a DNG that is no camera raw.

Each row also takes a name, shown in the menu in place of the
program's own, and arguments to start it with. Arguments are words as
typed, with a pair of double quotes around one that holds spaces;
`{file}` stands for the files, and without it they come last. No
shell reads them. A desktop entry on Linux takes none. On a Mac, an
app that is already running gets the files but none of the arguments.
Settings saved by this version lose the raw apps, and the names and
arguments, if 0.13.1 opens and saves them.

## An export in History

Each export adds a line to the frame's **HISTORY**, such as
"IMG_0001.jpg · Web" in italics, with the time. It sits on the state
the file was made from. Hover over it for the full path; click it to
go back to the look you sent out.

The line goes when its state leaves the history (undone and replaced,
or pushed past the history's limit). To keep a look for good, add it
under **SNAPSHOTS**.

## From the command line

An export can run from a terminal or a script, with no window and no
desktop, so it also runs over SSH. Where the machine has a GPU, it
develops there as the editor does, and the file is the one the editor
would write. Without one it runs on the CPU. Add `--cpu` to run on the
CPU anyway: the file then comes out the same on every machine.

```
greycard export IMG_0001.CR3 out.jpg --export-preset "Web 2048"
greycard export IMG_0001.CR3 IMG_0002.CR3 out/
greycard export ~/Pictures/shoot out/ --all
```

The file is written under the frame's saved edit, and the export is
added to its history, as in the window. An unedited raw exports from the
[default preset](settings.md#preset), as the window shows it. The frames come first, then
where they go.

| Path or flag | What it does |
|---|---|
| `FILE` last | Writes one frame to `FILE`. Its extension (`.jpg`, `.png`, `.tif`, `.webp`, `.jxl`) sets the format; another extension, or one of the frames, is refused. In the raw's own folder, a `FILE` already there that greycard cannot prove it wrote stays, and the export takes a numbered name beside it, which is printed. |
| `FOLDER/` last | Writes into a folder: one that exists, or a path ending in `/`. Each frame keeps its own name. |
| Several frames | Writes each into the folder. A folder among them needs `--all`. |
| `--also 2,5,7` | With a folder: adds more frames from the opened folder, counted from 0 in the folder's order. |
| `--all` | With a folder: writes every frame of the opened folder, in the folder's order. Give the folder's path; not with `--also` or `--preset`. |
| `--export-preset NAME` | Uses a saved export preset. Without it, the menu as you last left it. |
| `--long-edge N` | Long side in pixels. Never enlarges. |
| `--on-exists WHAT` | `increment`, `overwrite`, `overwrite-if-changed`, or `skip`. |
| `--version-name NAME` | Exports each frame's version of that name instead of the frame's own edit, recorded in the version's history. Into a folder, the file is named `IMG_0001-NAME.jpg`. A file you give without that version stops the run. With `--all`, a folder's frames without it are left out, each named on the terminal, and the run exits 2; it stops only when none of them has it, or when a frame's sidecar can't be read. It can't be used with `--no-sidecars`. |
| `--filter 'TERMS'` | Exports only the frames that pass the filter, written as in the [filter bar](library.md#typing) and quoted as one argument: `--filter 'flag:pick rating>=3'`. It takes the terms a frame's own sidecar answers: `rating`, `flag`, `label`, `name`, `keyword`, `kind`, and plain words; `camera:`, `iso`, `date`, `missing` and the other terms that need the library are refused. On a folder it needs `--all`, and it can't be used with `--no-sidecars`. The rest are left out, a file you give among them, and the last line counts them; the run exits 0. A filter no frame passes stops the run, and so does a frame whose sidecar can't be read. With `--version-name`, the filter picks the frames and then the version is looked for in each; versions share their frame's rating, flag and label. |
| `--preset NAME` | Applies a develop preset first, saved as a step in the history of the frame opened: the file given, or in a folder the one you last had open. Not with `--all`; lay a preset over many files with `greycard presets --apply NAME <files>`, then export. |
| `--cpu` | Develops on the CPU alone, without the GPU. Slower, and the same file on every machine. The editor's `--export` takes `--cpu-ops` for this. |
| `--exposure EV`, `--develop-temperature K`, `--agx` | Change this export only, on the frame opened (with `--all` or several frames, on every frame). Not saved to the frame. `--exposure 0` sets the exposure to 0. |
| `--no-sidecars` | Reads and writes no `.gcd`: each frame exports as an unedited one, a raw from the [default preset](settings.md#preset) if there is one, and nothing is recorded. |
| `--sidecar-folder` | Writes the `.gcd` into the hidden `.greycard` folder for this run. |
| `--xmp-sidecars` | Also writes an XMP beside the raw for this run. |
| `--author NAME`, `--copyright TEXT` | The author and copyright notice written into each file for this run, over the frame's own, the settings', and the camera's. `--author ""` leaves the camera's for this run. |

**Author and copyright.** Every export can name you and carry your
notice: EXIF Artist and Copyright, and in the XMP `dc:creator` and
`dc:rights`, in JPEG, PNG, TIFF, WebP, and JPEG XL. Set them once, for the
window's exports and the command line's alike, in **Settings**,
**Export**: **Author** and **Copyright**, taken on Enter or as the
menu closes, and written into the next export. Or for one run with
the two flags. Separate several authors with `;`. Yours replace what
the camera wrote; with neither set, the camera's stay as they were.
A creator or a copyright that another program, such as Lightroom, wrote
into the frame's `.xmp` goes over yours in Settings for that frame, and
the two flags go over both. The copyright status, the usage terms and their web page,
the creator's e-mail, website, phone, and address, and whether the
picture may be used for data mining go from there into the XMP too.
Under **Metadata: None** nothing is written, yours included, even
with the flags; the run says so.

An export preset with a border writes the border; there is no flag of
its own for it.

Give a folder, rather than a file, to use `--also` or `--all`.
The **Subfolder** field is not used from the command line: the path you
give decides.

The last line on the terminal says how it went, and the exit code says
the same:

| Code | Meaning |
|---|---|
| 0 | Every frame written as its edit asks (or skipped, under `skip`). |
| 1 | A frame was not written, or the run could not start. The reason is given. |
| 2 | Every frame was written, but some without something the edit names that this computer has not got, such as a look or a downloaded mask model, or with `--all --version-name` some of a folder's frames were left out without the version. Each is named. |

On Windows the program is `greycard.exe`.

For this release the editor still exports the same way, as
`greycard-ui FRAME --export OUT` with the flags above; that form goes
in a later release. With it, a flag that needs a window, such as
`--snapshot`, stops the run with the reason.
