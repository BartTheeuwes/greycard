# Folders and the library

This chapter covers finding your frames: opening a folder, the ways
of looking at it, the library of folders greycard keeps track of, the
filter, collections, and where your edits are saved.

A folder you open with **Open folder...** is enough to start. The
library is for when your shoots live in a few big folders, on more
than one drive or on a NAS, and you want to browse and filter all of
them in one place.

## Opening a folder

Press **Ctrl+O**, or click the folder icon (**Open folder...**) in the
head of Library's left panel, and choose a folder of raws. Develop's
panel head has no folder icon.

The filmstrip bar's source menu names the open folder and lists the
folders you opened recently, the open one checked (see
[The filmstrip bar](#the-filmstrip-bar)). A folder that is no longer
on the disk stays in the list. Choosing it says so on the status line,
and if its drive is unplugged, "is offline; is its drive
connected?".

greycard runs as one window. A file or folder you open from your file
manager, by double-click or Open With, while greycard is running opens
in that window, which comes to the front; starting greycard again with
nothing to open brings the window up too. On Wayland the compositor
decides whether the window comes forward or is only marked. A
`greycard export`, and any run of the editor with flags, works on its
own and leaves the window alone.

## Library's views and the filmstrip

Library has four views, chosen by the switch at the end of its
toolbar:

- **Grid** fills the window above the filmstrip with thumbnails, for
  browsing and sorting a whole shoot. Press **G**.
- **Loupe** shows one frame large, for culling. Press **E**.
- **Compare** shows two to four frames side by side. Press **C**.
- **Lightbox** lays the frames out large and as edited on the canvas,
  for judging a set side by side. Press **L**. See
  [the lightbox](culling.md#the-lightbox).

The toolbar is over all four: the filter, the status line, the
archive's button (a cloud), the **Rejects** menu, **Sort**, the
**Tile size** slider over the grid and the lightbox, and the view
switch. Rest the pointer on a button for its words. The
**filmstrip** along the bottom holds the rest of the folder. See
[Culling mode](culling.md#culling-mode) for the Loupe and Compare.

**Library** and **Develop** in the left module strip (or **Ctrl+1**
and **Ctrl+2**) switch workspaces, and Library comes back to the view
you left it in, or to the grid with
[Back to Library](settings.md#back-to-library) set to **Grid**. In the
grid, a double-click on a frame, **E**, **Enter**, or **G** opens the
Loupe; **Esc** clears a multi-frame selection, or leaves the Loupe back
to the grid.
**Alt** (**Option** on a Mac) and a double-click in the grid open the
frame in Develop instead, and
[Double-click opens](settings.md#double-click-opens) can make that the
plain double-click's. A double-click on a frame in the filmstrip opens
it the same way from any Library view.

**G** switches between the grid and the Loupe. **E** opens the Loupe
from the grid and from Compare (or the Edit tab in Develop). **D** opens
Develop from anywhere, and **I** opens and closes Library's right
panel (or Develop's Info tab). Beside the grid the right panel starts
closed, and the first Loupe opens it; from then on the grid, the
Loupe and Compare share it, open or closed as you last left it.

In the grid:

- The arrow keys move the selection, and **Home** and **End** go to
  the first and last frame. **Alt+←** and **Alt+→**, the arrows at
  the left of the top bar, or a mouse's back and forward buttons go
  back and forward through the screens you have seen, like a
  browser's (see [Back and forward](culling.md#back-and-forward)).
  A folder you go back to opens on the frame you left it on.
- A **middle click** on a frame syncs its edit onto the other selected
  frames, here and in the filmstrip (see
  [Sync settings](presets-and-history.md#sync-settings)).
- The scroll bar down the right edge, and the one under the
  filmstrip, show where you are in the folder; drag either, or click
  its track to page.
- The **Tile size** slider in the toolbar, beside the size in pixels,
  sets the cell size anywhere from 96 to 512 px. **Ctrl+wheel**, or
  **+** and **−**, step it through six sizes, and the slider follows. On
  a narrow window the slider steps aside, and the largest size is held
  to two frames across. greycard remembers the size. To type one, or to
  stop the wheel resizing, see [Settings](settings.md#cell-size).
- A color label tints the whole cell, in the grid and in the
  filmstrip. A selected frame's cell is a stronger grey, the current
  frame's stronger still, and its label colors the ring round its
  picture. A filmstrip cell with no lines (see
  [The filmstrip's layout](#the-filmstrips-layout)) shows the label as
  a thin colored line under the thumbnail, selected or not.
- Every row of the grid is the same height. A picture sits in the
  middle of its square, so the rows stay where they are while the
  pictures come in.
- A frame greycard can't read says **Unreadable**.
- A version of a frame has a cell of its own right after the frame's,
  with its name on a tag at the top left. See
  [Versions of a frame](presets-and-history.md#versions-of-a-frame).

Drag the left panel's right edge or the right panel's left edge to
set its width, and the filmstrip's top edge to set the size of its
pictures; double-click an edge to put it back. The sizes are kept
between sessions.

### Making room for the picture

Each part around the picture can be hidden, by its key or from the
**View** menu:

| Key | Hides, and brings back |
|---|---|
| **F5** | The top bar |
| **F6** | The filmstrip and its bar |
| **F7** | The left panel |
| **F8** | The right panel |
| **F9** | The module strip at the left and the tool strip at the right |
| **Tab** | All of them; again, the ones it hid |

**Hide panel**, the last button in the left panel's head, and **Hide
filmstrip**, at the end of the filmstrip's bar, do the same with the
mouse.

What you hide leaves a narrow handle on its edge. Click it to bring back
what was there; its words say what that is, such as **Show panel** or
**Show top bar**. The right panel alone leaves none, as the tool strip
is still there: click a tool to open it. While the top bar is hidden,
its handle carries a small bar that fills as a job runs.

Library and Develop each remember which panels and bars you hid, the
next time greycard starts too. The filmstrip is remembered once for the
grid, and once for the Loupe, Compare, and Develop together. The
lightbox hides the bars and shows no handles.

**F11** takes the window full screen and back, in any view; on a Mac
the window's green button does.

### Thumbnails show the edit

An edited frame shows its edit in the filmstrip and the grid, not the
camera's JPEG. Library's Loupe and Compare show the camera's JPEG
until **Picture** is set to **Developed**
([Culling](culling.md#the-picture)). Reset a frame's edit and the
camera's picture comes back. To reset several at once, select them,
right-click one and choose **Reset to original**: each edited frame
goes back to its Original in one step, which its history can undo.

Some frames are edited without being opened: a sync, a preset or a
paste over a selection, an edit joined from another machine through an
archive, or a folder opened with its edits already on disk. Their
pictures are made in the background, for the frames on screen and
near them, and until then they show the camera's. Scroll and the
frames you scroll to are made next. greycard holds this work back
while you edit the frame on screen, so your own develop comes first.
While pictures are being made, the status line says how many are
left.

### What a thumbnail shows

A thumbnail is the same in the grid and the filmstrip, three lines
deep. The grid can hide its two lines of text (see
[The grid's display options](#the-grids-display-options)). The
filmstrip can hide its own, or drop the tiles for the frames alone (see
[The filmstrip's layout](#the-filmstrips-layout)).

- **Above the picture,** the file's name without its extension, cut
  short to the cell, and at its right the file's kind from its
  extension, **NEF**, or **NEF + JPG** on a raw with the camera's JPEG
  beside it (below). In the grid, rest the pointer on a name that is
  cut short to see it whole, or on the picture to see the file's name,
  when it was taken, the camera and lens, and the exposure. In the
  filmstrip, rest it on a thumbnail to see the file's name and when it
  was taken. Either tip shows above the thumbnail, clear of its stars
  and flags.
- **On the picture,** the status icons at its top right corner (below) and a
  version's name at its top left.
- **Below the picture,** the stars at the left, and at the right the
  flag and, on a stack, its button (see
  [Stacks](culling.md#stacks)).

Rest the pointer on a thumbnail and all five stars and both flags
show, faint where they are not set. Click a star to rate the frame
that many, or its own rating again to take it off. Click the flag or
the reject to set it, or again to clear it. As on the frame menu, a
click on a frame in the selection sets the whole selection, and a
click on another frame sets that frame alone without selecting it.

A frame with a color label has its whole cell tinted toward that
color, or once selected, a ring of that color round its picture. A
rejected frame's picture is dimmed.

### The grid's display options

**Right-click** a frame in the grid and open **Grid options** to choose
what each thumbnail displays. **View › Grid options** in the menu bar
and [Settings › Library](settings.md#file-names-ratings-and-flags-edit-badges-divider-lines)
offer the same options.

- **File names** shows or hides the line above each picture. Hiding it
  makes every row shorter, so more rows fit in the window.
- **Ratings and flags** chooses where stars and flags appear: **Below
  the frame**, **On the frame**, or **Hidden**. Choosing On the frame
  or Hidden removes the line below each picture and makes every row
  shorter.
- **Edit badges** shows or hides the status icons in each thumbnail's
  top-right corner (edits, crops, denoising, and collections).
- **Divider lines** draws a thin 1 px line between neighboring
  thumbnails, so each one sits in its own box. It is off by default.
  With the lines on, the highlight under the pointer, a selected
  photo's grey ground, and a color label's tint fill the box with
  square corners.

When placed on the frame, ratings and flags appear in the bottom-left
corner as a compact count and star (**4★**) for display only. Use
keyboard shortcuts, the right-click menu, or the filmstrip bar controls
to change ratings and flags (including while hidden). Whenever there is
no line below the picture, a stack's button moves to the bottom-right
corner of the thumbnail so stacks remain clickable.

When a line is shown or hidden, the grid keeps the selected frame where
it was on screen. The options belong to the grid alone. The filmstrip
keeps its own, and the lightbox does not change.

### Status icons on thumbnails

Small icons sit in the top right corner of a thumbnail's picture, in
the grid and the filmstrip, and grow with the picture:

- **sliders** on a frame whose edit is not the default,
- a **crop** icon on a frame whose edit crops or straightens it,
- **sparkles** on a frame whose edit uses the learned denoiser,
- a **bookmark** on a frame that is in a collection (see
  [Collections](#collections)),
- an **hourglass** while the tile's picture is behind the frame's edit,
  and a **warning triangle** where making it from the edit failed.

Hold the pointer on the icons and the tile says which picture it
shows, "Showing the edit" or "Showing the camera preview", and why a
picture is behind or failed: "Updating to show the edit..." or
"Could not render the edit".

A frame shows every icon it has. A version wears its own icons, and
its own bookmark. A thumbnail has no icon for an exported frame. The
frame's history lists its exports (see
[Exports in the history](presets-and-history.md#exports-in-the-history)).

### A raw and its camera JPEG

A camera set to RAW+JPEG writes two files for each press, such as
`IMG_0001.CR3` and `IMG_0001.JPG`. greycard lists them as one frame,
the raw, its kind reading **CR3 + JPG**. Under the frame's name the
panel says "With the camera's JPEG, IMG_0001.JPG". The pair has one
rating, flag, label, and set of keywords, kept in the raw's `.gcd`.
Moving rejects, Move back and deleting take the JPEG with its raw, and
the delete menu counts the JPEGs. An export writes the raw's develop.

Culling shows the camera's JPEG when it is at least as large as the
preview inside the raw, and a label on it says "JPEG beside the raw".
A JPEG with no raw of its name beside it is a frame
of its own. An Olympus or OM System High Res Shot saves its merge as
`.ORF` and one single frame as `.ORI`: both are frames, and the
camera's JPEG goes with the `.ORF`.

To list the JPEGs as frames of their own, with their own ratings, set
**JPEG beside a raw** to **Separate frames** under **RAW+JPEG** in
[Settings](settings.md#rawjpeg).

## Roots: your library

A **root** is a folder you add to the library, such as your Pictures
folder or a share on a NAS. greycard keeps an index of every frame
under its roots, so it can list and filter them without reading each
file again.

The roots are in Library's left panel, under **ROOTS**:

- **All roots** lists every frame in the library, with the total.
- Below it is a row for each root, with the count of every frame
  under it. Click a row to open the root as a click on it in the
  folder tree does: its own frames with **With subfolders** off,
  everything under it with the switch on.

**EXPORT QUEUE**, a header of its own under **COLLECTIONS**, counts
the frames waiting to be exported; click it to see them (see
[The queue in the grid](export.md#the-queue-in-the-grid)).

To add a root, click **+** on the **ROOTS** header, choose **Add a
root...**, and choose a folder. When the open folder is in no root, the
menu also has **Add this folder**, which adds it in one click. While the
library has no roots, **Add a root...** is also a link under the header.
The Import menu's **Add in place** does the same and opens the folder
(see [Adding a folder in place](import.md#adding-a-folder-in-place)).

Right-click a root's row (Control+click on a Mac) for its menu. The
first line is the root's full path.

- **Rename...** gives it a shorter name in greycard. The folder on
  disk is not renamed. Leave the name empty to go back to the
  folder's own.
- **Use as an archive** marks it as a backup copy of your shoots. See
  [Archives and backup](archives.md).
- **Remove from library** forgets the root. Its files stay where they
  are.

## The folder tree

When you are looking at a root, or a folder inside one, the left panel
shows its folders under **FOLDERS** in Library, beside the grid and in
the Loupe. Develop's left panel does not show the tree. To change
folders there, use the filmstrip bar's source menu or go back to
Library.

- Click a folder to open its frames. Click its triangle to fold or
  unfold it without opening it.
- Right-click a folder for **Make local previews...**, below, or
  **New folder...** to make an empty folder inside it. The new folder
  stays in the tree while it is empty, ready to move frames into.
  Under an offline root or an archive, **New folder...** is grey.
- The count beside a folder is its own frames when it is unfolded, and
  everything under it when it is folded.
- **With subfolders** off (the default) opens a folder's own frames
  only. Turn it on to open a folder with everything under it. The
  frame on screen stays open when it is still in the list. greycard
  remembers the setting.

A folder or root with no frames of its own opens empty, and the
status line suggests **With subfolders**.

### Previews for a whole folder

To cull a shoot on a network share or an external drive once it is
away, make its [local previews](#thumbnails-and-local-previews) first.
Right-click the folder under **FOLDERS** and choose **Make local
previews...**. The menu counts the folder's frames, how many have a
preview already, how many it would make, and the room they take; turn
on **With subfolders** to take in the folders under it. **Make
previews** starts a job on the jobs list, and you can work on
meanwhile. A second run makes only what is missing.

### Room for the lists

The left panel's lists, Folders, Collections, Presets, Snapshots, and
History, share the panel's height. A list that has little to show
gives its room to the others, and folding one does the same. Drag the
gap between two open lists to move room from one to the other; the
split is remembered. Double-click the gap to even the two.

### Subfolder tiles

In the grid, the folders inside the open folder appear as tiles above
the thumbnails, each with the number of frames under it. Click a tile
to open that folder. Right-click it for **Reveal in file manager**.
With **With subfolders** on, there are no tiles, since everything
under the folder is already listed.

A shoot's `rejects` folder shows as a tile and in the tree like any
other folder, so the frames you moved out while culling are one click
away. See [Culling](culling.md).

## Network and offline roots

### A root on a network share

A local root is watched, so a frame added or changed there shows up
right away. A share (NFS, SMB and the like) can't be watched, so
greycard looks it over every 10 minutes instead. Change that under
**NETWORK FOLDERS**, **Rescan every**, in **Settings**, or turn
**Rescan network folders** off (0 minutes does the same) for never.

If a share stops answering, greycard sets it aside after about three
seconds and carries on with your other roots. The status line says,
for a root named Archive, "Archive is offline; showing its last
indexed frames".

After you update to 0.7, the first look over each folder reads every
raw in it once more, to learn what kind of sensor made it. That takes
a millisecond or two a file on your own drives, and a while of quiet
reading in the background on a share. It happens once.

### The loading bar

A view that takes a moment to read shows a bar with what it is doing,
such as "Reading sidecars... 3,400 of 11,711". When it is held up by a
slow share, it says "Waiting on" and names the root. You can keep
working while it reads.

### An offline root

When a root's drive is unplugged or its share is away, its row is
dimmed and says "offline" in place of the count. You can still:

- open it and browse its folder tree, its grid, and its thumbnails,
  an edited frame showing the last picture of its edit greycard made
- filter it and read the ratings, flags, and labels it had
- cull it in the Loupe and Compare, from the local previews
  made while it was there (below)

Developing or exporting a frame needs the raw itself, so wait until
the drive is back.

## The filter

The filter narrows what the grid and the filmstrip show. It sits in
Library's toolbar, over the grid, the Loupe, Compare, and the lightbox.
Its row shows **Text**, **Attribute**, and **Metadata**, the saved
filters, an **×** that clears the filter while one is on, and **Sort**.
Press **Ctrl+F** or **/** to type in it; from the Loupe, Compare, or
Develop that opens the grid.

- Click a name to turn its section on, and again to turn it off. Each
  is on or off by itself; on together, they lie top to bottom: the
  text field, the Attribute row, and the Metadata columns. greycard
  remembers which are on.
- The sections stay open separately over the grid and over the Loupe
  and Compare.
- A section turned off keeps filtering. Its name shows a dot while it
  does, so a filter never hides behind one turned off.

The filmstrip's bar says how many frames are shown, for example "120
of 640 frames". The **×** (**Clear the filter**) shows the whole
folder again.

When a rating, flag, or label key makes the frame fall outside the
filter, it leaves the view and a message at the bottom of the window
says why, such as "IMG_0001.CR3 rated 0 and hidden by the filter (1 star
or more); Clear the filter to see it".

### Saved filters

The bookmark beside the filter saves it under a name you give. The
dropdown next to it names the filter on show: **No filter**, a saved
filter's name, or **Custom filter** once you change anything. Pick a
saved filter from it to put it back on, or **No filter** to clear.

The dropdown's menu also has **Save current filter...** and **Delete**
the saved filter on show, and offers **Save as smart collection...**,
which keeps the filter as a [smart collection](#smart-collections)
instead.

### Attribute

- **Flag**: **Picked**, **Unflagged**, and **Rejected**.
- **Rating**: five stars, with a **≥** / **=** button beside them.
  Under **≥**, clicking a star shows that rating or higher (click it
  again to clear). Click **≥** to switch to **=** to match only that
  rating, or leave no star lit to show **Unrated** frames.
- **Label**: the five colors and **No label**.
- **Type**: **All**, **Raw**, **Not raw**, or one format such as
  **JPEG**. It is the same choice as the **File type** column under
  Metadata, and reads **Mixed** when that column holds a set the menu
  has no name for.

Controls in one group add up (Red or Green), and different groups
narrow each other (Red and 3+). **Ctrl**+click a flag or label
(**Cmd** on a Mac) to hold it out instead: the frames it names are
hidden, and it is drawn red.

### Metadata

Metadata shows columns read from the cameras' data. At first they are
**Date**, **Camera**, **Lens**, and **Keyword**. Each column lists
**All** and then every value, with how many frames have it.

- Click a value to show only it. Click it again to go back to **All**.
- **Ctrl**+click a value (**Cmd** on a Mac) to add it to the values
  picked, or take it off. Values in one column add up, and columns
  narrow each other.
- **Shift**+click a value to pick every value between it and the
  last one picked.
- **Alt**+click a value (**Option** on a Mac) to exclude it: matching
  frames are hidden and the row is drawn red. **Alt**+click again to
  undo.
- **All** takes the column's picks and exclusions off.

**Date** lists years, newest first. Click the triangle beside a year
to show its months, and beside a month to show its days. A year or a
month picked shows every frame taken in it.

A column's counts are the frames the rest of the filter leaves, so
they change as you tick values elsewhere.

Click a column's name to show another facet in it: **Camera**,
**Lens**, **File type** (**Raw**, **JPEG**, **PNG**, **TIFF**,
**JPEG XL**, or **HEIF** where greycard can open one, from the file's name), **Style** (the camera's picture style), **ISO**,
**Focal length**, **Date**, **Keyword**, or **GPS data** (**Has
GPS data** or **No GPS data**). The same menu has
**Remove column**. **+** after the last column adds one, up to six.
greycard remembers the columns you chose.

The columns fill in once greycard has indexed the folder. Keywords are
added in the **METADATA** section (see
[Keywords and a title](culling.md#keywords-a-title-and-a-place)) or brought
in with a Lightroom catalog or an XMP.

### ISO and focal length

In an **ISO** or **Focal length** column, a click picks a range.

- Click a value to show only that value.
- **Shift**+click another value to stretch the range to it.
- **Ctrl**+click values (**Cmd** on a Mac) to pick several that are
  not side by side.
- Click the value again, while it is the only one picked, to take the
  range off. **All** takes it off too.

A range writes its terms into the Text field (`iso>=400 iso<=1600`),
and terms you type there show as the values picked. A frame with no
ISO or focal length in its data, such as a scan, is hidden while a
range is on.

### The filmstrip bar

A bar runs along the top of the filmstrip. On the left, the source
menu shows what the filmstrip and the grid hold. Click it to switch to
**All frames**, a collection, or a recent folder, or choose **Clear
recent folders** to empty that list. Next to it are the count of
frames, how many are selected, and the open frame's name (or the name
of the thumbnail under the pointer).

Scroll the filmstrip with the wheel, the trackpad, or its scroll bar.
Dragging along it with the mouse does not scroll it, so a press on a
thumbnail always selects that frame. As you step along, the filmstrip
keeps a frame in view either side of the selected one; to keep the
selected one in the middle, see
[Settings](settings.md#keep-the-selected-frame-centered-in-the-filmstrip).

While the pointer is over the filmstrip, the center of the bar shows
the flags, stars, and color labels the selected frames share. Shared
marks are highlighted, and mixed ones appear unset. Click a flag, star,
or label to set it on every selected frame, as the keys do. Clicking
the current rating clears it, and clicking a shared label takes it off
all of them.

On a narrow bar, one **Marks** button takes their place and shows the
shared marks (a dash or an empty box where they are unset or mixed).
Click it for a menu with the same flags, stars, and labels, **No
label** too. The menu stays open so you can set several marks in a
row.

**Hide filmstrip**, at the right end of the bar, hides the filmstrip
and its bar together. Click the handle along the bottom edge or press
**F6** to bring them back.

### The filmstrip's layout

**Right-click** the filmstrip's bar (outside its buttons), empty space in the strip, or a thumbnail (under **Filmstrip**) to choose the filmstrip layout and what each thumbnail displays. **View › Filmstrip** in the menu bar and [Settings › Filmstrip](settings.md#filmstrip) offer the same options.

- **Flexible-width tiles** (default) adapts each tile's width to its frame's aspect ratio, with the file name above and stars and flags below. Narrow frames keep a minimum width so text and controls still fit.
- **Fixed-width tiles** gives every frame the same tile width so the row aligns evenly. It fits slightly fewer frames.
- **Edge-to-edge** places frames side by side at their own aspect ratios with no text rows above or below. It fits the most frames in the least height.
- **File names** shows or hides the top line on tile layouts. Hiding it makes the filmstrip shorter and gives more room to the viewport. Under Edge-to-edge it is off and greyed out, and your previous setting returns when you switch back to tiles.
- **Ratings and flags** chooses where stars and flags appear: **Below the frame**, **On the frame**, or **Hidden**. Choosing On the frame or Hidden makes a tile filmstrip shorter. Under Edge-to-edge, Below the frame is greyed out because there is no space below the thumbnail, so ratings and flags appear on the frame instead. Your previous setting returns when you switch back to tiles.
- **Edit badges** shows or hides the status icons in each thumbnail's top-right corner (edits, crops, denoising, and collections) in every layout.
- **Divider lines** shows or hides the thin 1 px divider between neighboring thumbnails.

When placed on the frame, ratings and flags appear in the bottom-left corner as a compact count and star (**4★**) for display only. Use keyboard shortcuts, the right-click menu, or the filmstrip bar controls to change ratings and flags (including while hidden). Whenever there is no row below the frame, a stack's button moves to the bottom-right corner of the thumbnail so stacks remain clickable.

### The filmstrip filter

The filter button at the right end of the filmstrip bar opens a menu
with **Rating** (**≥** or **=**), **Flag**, **Label**, the saved
filters, and **Clear**.

While a filter is on, the button shows what it asks for as icons:
flags, stars, color swatches (an empty box for No label), a magnifying
glass for text, and columns for Metadata. When it is a saved filter,
the button shows its name instead, and on a narrow bar, how many
groups are in use. Click it to change the filter, or its **×** to
clear it.

This is the same filter as the toolbar's: a change in either place
shows in both.

### Typing

Words in the text field find frames whose file name or keywords
contain them. Several words must all match.

You can also type tests, with no spaces inside them:
`camera:R6 iso>=3200 rating>=3`.

| Term | Matches |
|---|---|
| `camera:`, `make:`, `model:`, `lens:` | Part of the body or lens name, such as `lens:RF` |
| `name:`, `folder:` | Part of the file name, or of the folder's path |
| `keyword:` | Part of a keyword |
| `iso`, `focal`, `aperture`, `shutter` | A number: `iso>=3200`, `focal<=35`, `aperture:1.8`, `shutter<1/60` |
| `mm` | The focal length, as `focal`: `mm<=35` |
| `rating` | 0 to 5 stars: `rating>=3` |
| `focus` | The [focus score](#sort-order), 0 to 1: `focus>0.6`; a frame on a network drive has one only if it is a CR3 or a RAF |
| `date` | A year, month or day: `date:2026-09`, `date<=2026-09-21` |
| `flag` | `pick`, `reject` or `none` |
| `label` | `red`, `yellow`, `green`, `blue`, `purple` or `none` |
| `kind` | `raw`, `jpeg`, `png`, `tiff`, `jxl`, or, where greycard can open one, `heif`: `kind:raw`, `kind!=jpeg` |
| `has:versions` | Frames with at least one version |
| `has:gps` | Frames with a position: one set in greycard, another program's in the XMP beside the frame, or the camera's. `has!=gps` is the frames with none |

The tests are:

- `:` means "contains" for words and "equals" for numbers.
- `=` is the exact value, `!=` is anything else.
- `<`, `<=`, `>`, `>=` compare numbers and dates.

A number test with `:`, `=` or `!=` takes several values, with commas
and no spaces between them: `focal:35,85` finds either focal length,
`iso!=400,800` neither ISO. Write decimals with a full stop:
`aperture:2.8`, as `aperture:2,8` asks for f/2 or f/8. The **ISO** and
**Focal length** columns don't show a typed list.

Put a value with a space in double quotes: `lens:"RF 24-105"`.
`!=` leaves out frames that don't record the field at all.

A test greycard can't read, such as `rating>=9`, is searched for as a
plain word, and the status line says what was wrong with it.

**Esc** in the field clears the text and gives the keys back to the
frames. greycard remembers the filter when you quit and restores it
next time.

## Sort order

**Sort**, the arrows at the end of the filter's row, sets the order of
the grid, the filmstrip, culling, and the lightbox. The arrows point
the way the order runs. Rest the pointer on them for the whole of it,
as "Sort: Capture time, oldest first". The menu offers:

- **Capture time**, from each frame's own date in its EXIF, moved by
  its [shift](culling.md#shift-capture-time) when a camera's clock was
  off;
- **Name**, the file's name, capitals and small letters alike and a
  number in it read as a number, so `5112-2` comes before `5112-10`;
- **Rating**;
- **Date edited**, when the frame's edit was last saved;
- **Focus**, how sharp the sharpest part of the frame's embedded
  preview is, from 0 to 1, the sharpest first; the index scores each
  frame just after it lists it, and a frame not scored yet goes last;

and under them which way up: **Oldest first** or **Newest first**
(**A to Z** or **Z to A** for a name, **Lowest first** or **Highest
first** for a rating or focus).

Each kind of view keeps its own order, and greycard remembers them
when you quit:

- **A folder** is by name until you choose otherwise, which is the
  camera's numbering.
- **All roots, and a root or folder with its subfolders,** are by
  capture time, so the frames of two cameras from one day read in the
  order they were taken, wherever their folders are. A smart
  collection opens as one of these and uses the same order.
- **A collection** is in its own order (below), and its menu starts
  with **Hand order** to come back to it.

Frames that tie, such as a burst taken within one second, follow their
names. A frame with no capture time goes last, either way up, and so
does a frame with no edit when you sort by date edited. Date edited
is the last time the frame's sidecar was saved, so a rating given to
an edited frame counts too.

Changing the order keeps the frame you are on selected and scrolls to
it. A closed [stack](culling.md#stacks) sits where its top frame
falls, and an open one keeps its frames together behind the top. A camera's JPEG
beside its raw goes where its raw does, and a
[version](presets-and-history.md#versions-of-a-frame) right after its
frame.

The order is read when the list is: a frame you rate stays where it
is while you cull, and moves to its new place the next time the list
is read, when you choose the order again or open the view again. A
[capture time shift](culling.md#shift-capture-time) is the exception:
a list by capture time is read again as soon as the shift is saved,
since putting the frames in their right places is what it is for.

## Collections

A **collection** gathers frames from anywhere in your library, from
any root and any folder, into one list in an order you choose: a
portfolio, a set for a client, the frames for a print sale. The frames
stay where they are; a collection only points at them.

The collections are in Library's left panel, under
**COLLECTIONS**, below **ROOTS** and **FOLDERS** until you drag them
elsewhere. Each row shows the
collection's name and how many frames it holds. Click a row to open
it; the grid, the filmstrip and the lightbox then show its frames.

### Making one and filling it

- **New collection...**, on the **+** menu of the **COLLECTIONS**
  header, makes an empty one. While there are no collections, the same
  words are a link under the header.
- Right-click a frame (or a selection) and choose **Add to
  collection**, then a collection, or **New collection...** to make
  one with those frames in it. The menu names the collections used
  last; **All collections...** lists the rest, with a field to search.
- **B** adds the selected frames to the collection that is open, or
  else to the last one you added to or made this session. When every
  selected frame is in it already, **B** takes them out. With no
  collection yet, it asks for a name for a new one.
- The frame menu has **Remove from** *collection* for every collection
  the frame is in, in any view, not only while that collection is
  open. The frames themselves are not touched.

A name with slashes, such as `Clients/2026/Cover`, puts the
collection in a set: the list sorts by set, and shows the set muted
before the name.

### Order

A collection opens in its own order, **Hand order** in the
[Sort](#sort-order) menu. Drag a frame, or the selection, in the grid
to move it; a bar marks where it will land.

Any other order from the Sort menu shows the frames that way instead,
without changing the order you made, and greycard remembers it for
that collection. While it is on, a drag does nothing. Choose **Hand
order** to go back.

Right-click the collection's row for its menu:

- **Rename...**
- **Capture order** is a quick way to the Sort menu's capture time,
  oldest first. It is checked whenever the collection is in an order
  you chose, and takes it back to hand order. While the collection is
  open, its row names the order it is in.
- **Delete...** deletes the collection after asking. Its frames stay
  where they are.

### Frames that move

A collection knows a frame by what is in the file, not only by where
it is. Move a shoot to another drive, rename it, or let another
program rewrite its metadata, and the frame stays in the collection.

A frame greycard can't find anywhere in the library is not shown, and
the status line counts it when the collection opens, such as
"Portfolio: 12 frames shown, 2 missing". It is kept, so it comes back
when its shoot does. To let such frames go, right-click the open
collection's row and choose **Forget 2 missing frames**. greycard
looks again before it forgets anything, and keeps a frame on a drive
that is offline or not answering, or one in a folder the library has
not finished reading. The item is not offered while the library is
being indexed.

That lets them go from the collection alone. To clear every missing
frame out of the library's records, see
[Settings](settings.md#missing-frames).

### Versions in a collection

A [version of a frame](presets-and-history.md#versions-of-a-frame)
can be in a collection on its own: **B** or **Add to collection** on a
version's cell adds that version, and the bookmark shows on that cell
alone. The original and its versions can sit in one collection side
by side, each in its own place in the order.

A collection that holds a version can't be read by greycard 0.6 or
earlier, which leaves it alone rather than change it.

### Smart collections

A **smart collection** is a filter kept as a collection. Set up the
toolbar's filter, choose **Save as smart collection...** from the saved
filters' dropdown and give it a name. It covers what
you were looking at: a root, a folder with the folders inside it, or
every root, and the menu says which before you save.

A smart collection shows in the list with a sparkles mark and no
count. Click it to put its filter back on the bar and open the place
it covers. Its row stays lit while the bar shows its filter, and goes
dark when you change a chip. Its frames are whatever the filter finds
at the time, so it fills itself as you rate and label.

### Where collections are kept

Each collection is a small file in a `collections` folder beside the
library index (see [Settings](settings.md#where-greycard-keeps-its-files)).
A copy also goes into the shoot folders it touches, which is how it
reaches another computer through an archive
([Working on two computers](archives.md#working-on-two-computers)).

## Where your edits live

Your edits are saved beside each raw in a `.gcd` file, so
`IMG_0001.CR3` keeps its edit in `IMG_0001.CR3.gcd`. Ratings, flags,
labels and keywords are in it too. To move a shoot to another folder
or machine, copy the `.gcd` files along with the raws. Delete a
`.gcd` file to start that frame's edit over. greycard never changes
a raw.

A frame's versions live in the same `.gcd` (see
[Versions of a frame](presets-and-history.md#versions-of-a-frame)).

A newer greycard may write its `.gcd` files in a form an older one
can't read: 0.13's are refused by 0.12, as 0.12's were by 0.11. An
older version leaves such a frame alone rather than write over it:
it won't open it or change its rating, its status line says why, and
an export of it comes out unedited. A `.gcd` holding only a rating,
flag, label, or turn is the exception: 0.12 still reads it. From 0.13 on, a later version's file opens read-only
where it can be shown at all. Once a version has saved a frame, open it with that
version or a later one. A damaged `.gcd` is left alone the same way;
move it aside or delete it, then open the folder again, to start the
frame over. The library index is newer in 0.13 too: 0.12 can't use
one that 0.13 has opened, and leaves it alone.

If another window or computer changed a `.gcd` since greycard read
it, and the two can't be joined, a save keeps the other copy beside
it as `IMG_0001.CR3.gcd.other` and the status line says so. A save
that fails, on a full or read-only disk, leaves a note counting the
edits not saved; click it to try again.

### A hidden folder instead

If you would rather not see a `.gcd` beside every raw, open
**Settings** at the bottom of the left strip (or press **Ctrl+,**) and
set **Edits go** to **Hidden folder**. Edits then go into a hidden
`.greycard` folder inside the shoot's folder, which travels with the
shoot the same way.

greycard reads a sidecar in either place. Changing the setting moves
nothing by itself: each frame's sidecar moves the next time it is
saved. To tidy the open frames at once, use **Move the open frames'
sidecars** in Settings. It says how many are in the other place
and moves them when you confirm.

### XMP for other programs

To share ratings, labels, and keywords with Lightroom or darktable,
turn on **Write XMP sidecars** in Settings. greycard then also writes
a standard `.xmp` beside each raw. An `.xmp` that is already there is
read either way. A reject with no stars is written as a rating of -1, as
Bridge and darktable spell it; a pick is written in a field of
greycard's own that other apps do not read.

The creator, the copyright and its status, the usage terms and their web
page, the creator's e-mail, website, phone, and address, and whether the
frame may be used for data mining are read from an `.xmp`, kept with the
frame, and written into its [exports](export.md). greycard does not show
the phone, the address, or the data mining, or let you change them yet. A
`.gcd` that holds any of these fields opens read-only in an earlier
greycard.

A JPEG, TIFF, JPEG XL, or DNG that another program saved its title, caption,
keywords, rating, or label inside shows them too. An `.xmp` beside the
file is read in their place, and what you set in greycard stays.

### Lightroom edits in XMP sidecars

When a raw has a Lightroom XMP beside it (`IMG_0001.xmp`) with develop
settings in it and no edit of greycard's, the first time greycard opens
or indexes the frame it brings the edit across as one step in its
history, "Imported from Lightroom", just as a
[catalog import](import.md#a-lightroom-classic-catalog) does.
Lightroom's rating, label, keywords (with their full path), and title
fill whatever greycard has left empty; one you set here stays, unless
the XMP has changed since greycard last read it, when the XMP's wins
as it always has. It writes the frame's `.gcd` then, so it happens
once. A frame with an edit of greycard's is left alone, and an XMP
whose settings are where Lightroom starts a frame brings nothing.

Lightroom Classic writes XMPs only when told to, so one beside a raw
may be older than your catalog. Importing the catalog later replaces
an edit brought from an XMP when you have not edited the frame since:
the develop becomes the catalog's, and so does each rating, label,
keyword list, or title that came from the XMP or is empty. One you
set here stays. A frame you have edited is held back unless you force
the import.

### Profiles from RawTherapee

RawTherapee keeps each frame's edit in a `.pp3` beside it. When you
open a folder that holds them, a line in the left panel says how
many frames have one ("RawTherapee profiles found beside 24 frames"),
counting the frames an import would change and would not hold back
(below). It is offered once a folder: **Not now** puts it away
for good, and so does importing any of the frames. Opening the menu
with **Import...** and canceling it leaves the offer for the next time
you open the folder. Your answer is kept in greycard's settings, not
in the folder. A run started with `--no-sidecars` offers nothing.

A profile named after the raw with its extension replaced
(`IMG_0001.pp3`) belongs to the raw: the camera's JPEG beside it
doesn't take it.

ART's `.arp` profiles are found and read the same way, and imported as
"Imported from ART". ART's own tools, and the settings it keeps
differently (its black level, its saturation, and a white balance set
as multipliers), are listed as having no place here. When a frame has
both, the `.arp` is read and the report names the `.pp3` beside it.

**Import...** opens a menu with what the import would do, a few lines
a frame: the profile and the RawTherapee or ART version that wrote it, what
comes across exactly (the stars, the color label, the trash mark as a
reject, the lens profile's switches, the angle and turns), what comes
across as a likeness (the exposure, the white balance, the crop, the
manual distortion), and what has no place here, by RawTherapee's own
name ("Local Contrast", "Exposure Curve"). The totals sit at the top.
A folder of more than 200 profiles lists the first 200 frames and says
how many more the totals count. The tone curves are never carried:
they do the job greycard's base curve does.

A frame you have developed here is left alone, and so is one whose
stars, label or flag set here the profile would change, so a cull you
made in greycard is never wiped by RawTherapee's unrated profiles.
When there are some, a switch appears, **Write over the N frames
developed or rated here already**. With it
on, the report says what a forced import would set, RawTherapee's
neutral settings included for a developed frame, and what it replaces
of your own culling ("5 stars to 0, the reject cleared"). **Write**
writes the sidecars, one history step named "Imported from
RawTherapee" a frame, which you can undo like any other. The frame on
screen picks up what was written at once. A slider you moved just
before pressing **Write** is saved first, so that frame counts as
developed here.

The import doesn't touch the hand-set chromatic aberration of a frame
unless the profile sets one: a lens profile's correction and the
amounts set by hand are separate.

The command line does the same: `greycard rawtherapee FOLDER` prints
the report, and `--write` writes it (`--force` for the frames
developed or rated here).

### A raw moved by hand

Under a library root, a raw you move or rename in your file manager
keeps its edit, rating, and flag: greycard recognizes the file and
moves its `.gcd` along with it. An `.xmp` is not moved; move it
yourself.

## Thumbnails and local previews

greycard keeps the thumbnails it makes on disk, so a folder you open
again, move or rename fills in at once. Frames under a root also get
a **local preview**, a picture 2048 px on its long side, made in the
background while the drive is there: for the frames you scroll past
in the grid or the strip, and, while you cull in the Loupe, Compare, or the
lightbox, for the frames around the one you are on. It lets you cull
an offline drive, and a shoot on a NAS without reading each raw over
the network. An edited frame's pictures of its edit are kept in the
same cache, beside the camera's.

Both have a size limit under **THUMBNAILS** in Settings:

| Setting | Default | Notes |
|---|---|---|
| **Keep up to** | 300 MB | About thirty thousand thumbnails at one size. 0 turns the cache off. |
| **Previews up to** | 8192 MB | About half a megabyte a frame. 0 keeps none. |

When the cache is full, the ones used longest ago go first. **Clear**
empties it.

The cache is under `~/.cache/greycard/thumbs` on Linux,
`~/Library/Caches` on a Mac and `%LOCALAPPDATA%` on Windows.
