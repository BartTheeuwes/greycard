# Culling and rating

Culling is the first pass over a shoot: rate the frames, pick the
keepers, reject the rest, and clear the rejects out of the way. This
chapter covers ratings, flags and color labels, culling mode, the
lightbox, the rejects folder, and deleting frames.

## Ratings, flags and labels

Every frame can carry:

- **a rating**, 0 to 5 stars
- **a flag**: pick, reject, or none. A pick shows a flag on the frame's
  tile and in the Loupe, a reject a red X
- **a color label**: red, yellow, green, blue or purple

Set them with the keys or from the frame menu. The keys work in the
grid, the Loupe, and Develop alike.

| Key | Does |
|---|---|
| 1 to 5 | Set the rating |
| 0 | Clear the rating |
| P | Pick |
| X | Reject |
| U | Unflag |
| 6, 7, 8, 9 | Red, yellow, green or blue label; press again to clear it |

Purple has no key; set it from the frame menu.

**Right-click** a frame in the filmstrip, the grid or the picture for
the frame menu. **Rating** and **Label** are submenus, and **Pick**,
**Reject** and **Unflag** are on the menu itself. A check mark shows
what the frames already have.
**Turn left** and **Turn right** turn a frame the camera recorded the
wrong way up, as **[** and **]** do.

### On several frames

The keys and the menu act on every selected frame (Ctrl+click or
Shift+click to select more than one, Ctrl+A for every frame shown).
A label key on a mixed selection sets the label on all of them; press
it again to clear it from all.

A rating, flag and label belong to the file, so a frame and its
[versions](presets-and-history.md#versions-of-a-frame) share them: set
one on a version and every cell of that file follows.

### Shift capture time

When a second camera's clock was off, its frames sort in the wrong
place among the first camera's. Select every frame from that camera
(the **Camera** column in the [filter](library.md#metadata) does it in one
click), right-click one, and choose **Shift capture time...**. Type
the difference, such as `+0:05:00` for a clock five minutes slow, or
`5m`, `-1h`, `30s`; or switch to **Set this frame to** and type the
time the named frame was really taken, and the others move by the
same difference. **Apply** shifts them; **Clear shift** takes every
selected frame back to the time its camera wrote.

The raw is never changed: the shift is saved beside the rating, and
the camera's own time is kept. The capture time under the frame's
name in the panel shows the shifted time, marked "(shifted +5:00)".
An export's EXIF carries the shifted time, and so does the `.xmp`
with **Write XMP sidecars** on. Ctrl+Z takes a shift back, as it does
a rating.

Sorting and the Date column need the library index, so they follow a
shift for frames under one of your
[roots](library.md#roots-your-library): there a list sorted by capture
time puts the frames in their new places, and the Date column counts
them on their new day. Frames the index does not hold keep their
place.

### Geotag from a GPX track

With a GPX file from a GPS logger or a phone's tracker, select the
frames it covers, right-click one, and choose **Geotag from GPX...**.
**Choose files...** picks one track or several; the line beside it
says when the track starts and ends, in UTC.

**Camera time zone** is the zone the camera's clock was on: **Same as
this machine**, taken at each frame's own date, or a zone chosen. A
camera left on summer time is on summer time's zone.

**Clock correction** is for a clock that was off, in the form **Shift
capture time** takes. **Match within** is how near in time a point must be
(five minutes to start). A frame taken between two points within that
time is placed between them; one with a point on one side only takes
that point; one with none stays as it was. A track has a point every
few seconds, so a wrong zone often still matches, at another place
along the route.

The menu says how many frames match, how many are outside the track,
and how many already have a position, which they keep unless **Replace
existing positions** is on; each frame's line says what will happen to
it. The line of a frame left as it is sits on an orange band. A line on a blue band is a frame Geotag will write: click it to
leave that frame out, and click it again to put it back. A frame that
has a position says how far the track's place is from it; one whose
position would move more than 50 m has its line in red, as worth a look
before it is replaced. Nothing is written until the button,
**Geotag *n* frames**, and Ctrl+Z takes the whole run back.

A frame's position is the one set here, or else one another tool wrote
in its `.xmp`, or else its camera's GPS. The METADATA section shows it
under Country. **Copy position** on the frame menu takes the position
of the frame right-clicked; **Paste position** puts it on the
selection; **Clear position** leaves the frame with no position at
all: none shown, and none in its exports, not even its camera's GPS or
another tool's from its `.xmp` (both stay in their files; Ctrl+Z or
Paste position gives the frame a position again). The position goes
into the `.xmp` with
**Write XMP sidecars** on, and into every export's EXIF unless the
export's **Metadata** is **None**.

### How they show

Each thumbnail shows its stars and its flag on the line under its
picture, in the grid and the filmstrip, and you can click them there
(see [What a thumbnail shows](library.md#what-a-thumbnail-shows)). A
labeled frame's whole cell is tinted toward its label's color in both,
so a run of red frames stands out. A rating, flag, or label key also
says its word, such as "3 stars", at the bottom of the window for a few
seconds, in every view, and so does undoing one. In Develop a badge with
the flag, the stars, and the label shows over the picture for a moment
after a key, and stays while the filmstrip is hidden.

A star rating given in the camera shows on the frame and goes into its
first sidecar. A rating in an XMP beside the raw stands over the
camera's, and a rating you give stands over both.

Ratings, flags and labels are saved in the frame's `.gcd`. With
**Write XMP sidecars** on in Settings, ratings and labels go into the
XMP too, for Lightroom or darktable. A reject with no stars is written
as a rating of -1, as Bridge and darktable spell it; a pick is written
in a field of greycard's own that other apps do not read.

## Keywords, a title, and a place

The **METADATA** section holds the frame's **Title**, **Caption**,
**Keywords**, and place: **Sublocation**, **City**, **State/Province**,
and **Country**. It lives in Library's right panel (**I**), beside the
grid and under **VIEW** in the Loupe, and in Develop's
**Info** tab at the bottom of the right tool strip. Info starts with the
frame's card: its name, when it was taken (with an asterisk if you
shifted the time), and the exposure. Click it for the camera, the size,
and the full time. The same card heads the Loupe's right panel, above
**VIEW**. In Develop the card is one line, the exposure, and a click
opens the name and the rest under it. The card stays open or shut as
you last left it, in all three places and the next time greycard
starts.

Type a title and press **Enter** or **Tab**, or click a frame, to keep it;
**Esc** puts back what was there. In the Keywords field a comma or
**Enter** ends a word, which goes on at once and shows as a chip under
the field's label; the **x** on a chip takes it off. A slash puts a
keyword under another: `Places/Scotland/Skye` is Skye under Scotland
under Places. Type `\/` for a slash inside a word (`AC\/DC`) and `\\`
for a backslash. As you type, words already in your library that
start with the same letters are offered under the field, and then the
paths with a level that does: **Up** and **Down** move through them, and
**Tab**, **Enter** or a click takes one. **Esc** leaves the field, and
the keys are rating keys again.

Both act on every selected frame, as a rating does. With several
selected, a keyword only some of them carry is dimmed (click its word
to put it on the rest), and titles that differ show as **Mixed**; a
title typed there replaces all of them. **Ctrl+Z** takes back a
keyword or a title like a rating.

The caption and the place fields work as the title does. All of them
are written into the frame's [exports](export.md#metadata) too.

Keywords and the title are saved in the `.gcd`, and with **Write XMP
sidecars** on they go into the XMP as well. The filter's **Keyword**
column and its `keyword:` term find the words you add, and
`keyword=Places` finds every keyword under Places too.

## Culling mode

You cull in Library's **Loupe**, one frame large, and in **Compare**,
two or four side by side. From the grid, double-click a frame or
press **E** or **Enter** for the Loupe, and
**C** for Compare. On the camera's JPEG, moving from frame to frame
is instant: nothing is developed. A frame you have edited shows its
edit instead, as it does in the grid.

A switch at the end of Library's toolbar chooses between its views,
**Grid**, **Loupe**, and **Compare**, with **Lightbox** after them.
The toolbar is over all of them, with the filter, **Sort**, and the
**Rejects** menu. **/** or **Ctrl+F** opens the grid with its filter
bar.

**G** or **Esc** goes back to the grid. From there **E** opens the
Loupe on one frame, and **C** opens Compare, on the frame you were
on; greycard remembers the frame for the next session too. **D** or
**Enter** goes to Develop on that frame, on the tab you were on
before, and **Develop** on the module strip does too. **Library** on
the strip, or **Ctrl+1**, comes back from Develop to the view you left
Library in.

The panels are Library's, the same as beside the grid: the roots, the
folders, and the collections on the left, and the scopes, the frame's
card, **VIEW**, and **METADATA** on the right. **I**, or the **Info** icon at
the right edge, shows or hides the right panel. The first time you
open the Loupe or Compare the right panel opens with it; after that it
is one panel for the grid, the Loupe, and Compare, open or closed as
you last left it in any of them, and it stays that way next session.

The grid has no culling mode of its own. The rating, flag and label
keys work there as everywhere, and with [Move on](#move-on) turned on
a key moves to the next frame in the grid too.

### The picture

**Picture** in the right panel's **VIEW** section says which picture
you are looking at, **Camera JPEG** or **Developed**; click the other
to switch. In Compare, **Side by side** under it sets how many frames,
**2** or **4**, as **V** steps them. greycard remembers the switch.

- **Camera JPEG** shows each frame's own embedded JPEG, as the camera
  made it.
- **Developed** shows each frame as greycard develops it, with the same
  keys, **Move on**, and Ctrl+Z for your ratings. Use it to check your
  edits at full size, or for a second pass over a shoot you have edited.
  In the Loupe each frame takes a moment to develop, as in Develop, and
  the camera's JPEG stands in until it does.

The scopes at the top of the panel read whichever picture is on
screen, so they stay in place as you switch
([The histogram and the scopes](scopes-and-color.md#the-histogram-and-the-scopes)).

In Compare on **Developed**, each frame is drawn from the picture
greycard keeps of its edit, made in the background as the grid's
are; the camera's JPEG stands in until it is. A frame with no edit
is developed as Develop would open it, and the camera's JPEG stands
in until that picture is made. With the thumbnail cache off
(**Keep up to** at 0 in Settings) there is nowhere to keep that
picture, and the frame stays on the camera's JPEG. Zoomed in past its
fit, a frame is drawn from the camera's full JPEG: the developed
picture is only the size of the view.

### In the Loupe and Compare

Under the file name at the top of the panel, the Loupe shows the body
and lens, then the focal length, aperture, shutter and ISO, as Develop
does. In Compare, they are the chosen frame's. They fill in once
greycard has indexed the folder.

- **← →** move between frames. A mouse's back and forward side
  buttons do the same, wherever the pointer is, when
  [Mouse side buttons](settings.md#mouse-side-buttons) is set to
  **Previous or next frame**. With **Alt** (Option on a Mac) held,
  they do it whatever that is set to, and so does the wheel over the
  picture, a frame a click: up for the previous, down for the next.
  Add **Shift** to add each frame to the selection. **Alt** does the
  same in Develop.
- **Space** zooms to 1:1 to check focus, and back. On a CR3, CR2,
  NEF, ARW, RAF, RW2, ORF, or ORI raw it
  zooms where the camera focused, when the file says where; **Z**
  does the same at 3:1. A frame zoomed in past its fit in Compare,
  and the Loupe on **Camera JPEG**, show the camera's full JPEG,
  versions of one frame excepted. On **Developed** a Compare frame
  shows its developed picture again at its fit.
- On the camera's JPEG the zoom stays as you move between frames, and
  a frame of another size opens centered; **Developed** opens each
  frame at fit or fill, whichever you chose last. With **Settings > Interface > Keep the zoom between
  frames** on, both keep the zoom, on the same spot of a frame of any
  size, or where you left it on a frame you zoomed or panned on
  earlier.
- **Shift+J** paints the sharpest parts of each frame green, to see
  at a glance where the focus landed
  ([Focus peaking](scopes-and-color.md#focus-peaking)).
- Select two to four frames in the grid (**Ctrl**-click or
  **Shift**-click) and press **C** to open them side by side, the
  open one pinned. **E** opens the Loupe on the open one alone.
- **C** (or **R**) in the grid, the Loupe, and the lightbox opens Compare with
  the open frame pinned on the left, and **E** in Compare goes back to
  the Loupe. With other frames chosen, they go beside it in the order
  of the grid, as many as four tiles hold. With none, the frame after
  it does. **V** in Compare steps between two and four frames. Click
  a frame in Compare to choose it.
- In Compare, **C**, or the pin beside **Side by side** in the
  **VIEW** panel, unpins the frame and pins it again
  ([Pinning one frame](#pinning-one-frame)).
- **[** and **]** turn the selected frames a quarter left or right,
  for a shot the camera recorded the wrong way up, as **Turn left**
  and **Turn right** on the frame menu do. They work in the grid and
  in Develop too, unless a brush or a repair tool is in hand, when
  they size it. In culling nothing is developed.
- **Ctrl+Z** and **Ctrl+Shift+Z** undo and redo your rating, flag, and
  label changes from this session. They don't touch any edit. In
  the grid the same keys take back a rating, flag, or label too
  when it was the last thing you did, and bring back a frame the
  filter hid. In Develop they reach only the open frame's rating,
  flag, and label changes, plus the one that hid a frame and moved
  you here, as long as you have not moved since; undoing it brings
  that frame back. A change over several frames is undone whole, or
  for the open frame alone when another of them changed since.
- **Enter** or **D** goes to Develop on the frame you are on. **Esc**
  goes back to the grid.

A word at the bottom of the window confirms each key, such as the new
rating. When the key makes the frame fall outside the filter, a longer
message says so and why, such as "IMG_0001 rated 0 and hidden by the
filter (1 star or more); Clear the filter to see it". The **×** on
either puts it away sooner.

### Pinning one frame

To find the best of a burst, pin the best so far in place and go
through the rest beside it. Press **C**: Compare opens with the open
frame on the left, marked **Pinned**, at two frames, or at as many as
you have chosen. At four, the pinned frame takes the top left. **2**
and **4**, or **V**, switch between two and four without unpinning it.
Then:

- **← →** go through the frames the filter shows beside the pinned
  one, which stays where it is.
- **↓** swaps the pinned frame with the open one.
- **↑** pins the open frame in place of the pinned one, and brings
  in the next. At the last frame the one it replaces comes in beside
  it.
- **\\** opens the pinned frame, or the one beside it, without
  moving either.
- Hold **Shift** while you zoom or pan to move the open frame alone.
  Let go and the frames move together again, each from where it was.
  A fit brings them all back to the same view.

The open frame is the one marked as chosen, so ratings, flags,
labels, and **Move on** are its own. To rate the pinned frame, click
it: it stays where it is, and the next arrow goes back to the frames
beside it. **Space** and **Z** zoom all of them to the same spot, and
the status line names the pinned frame.

**C** or the pin again unpins the frame, and Compare goes back to
frames next to each other. So do going back to one frame, leaving the
Loupe and Compare, and a filter that hides the pinned frame.

### Comparing versions

To choose between a frame's
[versions](presets-and-history.md#versions-of-a-frame), right-click it
or one of its versions and choose **Compare versions**. Compare opens
on the original and its versions alone, side by side, each tile its
own edit: two up for one version, three up for two, four up for three
or more. With more than three versions, the first three are shown and
the status line says how many were left out. Each tile's name reads
like "IMG_0001 (Warm)", and the status line names the chosen version.

Press **Delete** on a version's tile to delete that version, after a
confirmation; the view closes up on the rest. To keep a version as
the frame's own edit, use **Swap with the original** on it. An arrow
or a click past the file's cells ends the comparison.

### What the status line says

In the Loupe and Compare the status line says what you are looking at:
"the camera JPEG", "a small camera preview" when the camera stored only
a small one, "the camera's JPEG beside the raw" for a [raw and its
JPEG](library.md#a-raw-and-its-camera-jpeg), or "the edit" for an edited
frame. For a frame on a drive that is offline or on the network, culling
shows "the local preview" greycard keeps of it, so you can cull frames
that aren't reachable right now, or are slow to read.

### Move on

**Move on after a rating, flag, or label**, in **Settings** ›
**Library** under **CULLING** and at the foot of **VIEW** in the
Loupe and Compare, steps to the next frame after each key, so rating
a shoot is one key a frame. The two switches are one setting: flip
either and the other shows it. It is off until you turn
it on, and acts only when one frame is selected. It acts in the Loupe
and Compare, either picture, and in the grid, but not in Develop. In
the lightbox it acts only while it is open over the Loupe.

## The lightbox

The lightbox is for judging a set as a whole: whether a run of frames
holds together in color and tone, before you send it out. It shows
each frame large and as edited, on the canvas you chose under
**MONITOR** (black unless you changed it), with nothing else drawn
on the frames: no names, no badges, no marks. A
[stack](#stacks)'s badge is the one exception, so a closed stack is
not taken for a single frame.

Press **L** in the grid, the Loupe, or Develop, or click **Lightbox**
in the view switch at the end of Library's toolbar. The lightbox lays out whatever the grid shows,
as the filter leaves it and in the grid's
[order](library.md#sort-order): a folder, a root, a
[collection](library.md#collections), or only your picks (the
**Pick** chip, then **L**).

Library's toolbar stays over it, as over the grid, the Loupe, and
Compare: the filter at its left, and at its right the **Rejects** menu,
**Sort**, the **Tile size** slider, and the view switch with
**Lightbox** lit. Click **Grid**, **Loupe**, or **Compare** there to
leave the lightbox for that view.

The [export queue](export.md#the-export-queue)'s lightbox keeps a bar of its own over
the frames, with the frame you are on, how many frames there are, and
**Tile size**. Move the mouse and it comes up; leave the mouse still and
it fades after two seconds.

In the lightbox:

- The **Tile size** slider, **+** and **−**, or **Ctrl+wheel** while
  [Resize with the wheel](settings.md#resize-with-the-wheel) is on,
  set how many frames go across, from two to six: right is fewer and
  larger. It starts at four, and greycard keeps your choice for the
  next session. The lightbox's count across is kept separately from
  the grid's cell size: changing one leaves the other as it was.
- The arrow keys, **Home**, and **End** move through the frames. A ring
  marks the frame you are on, and a thinner one the rest of the
  selection.
- **Return**, or a double-click, opens the frame in the Loupe.
  **Return**, **Esc**, or **L** there bring you back to the lightbox
  where you were.
- The rating, flag, and label keys work as everywhere.
- **Ctrl+Shift+S** syncs the frame you are on onto the rest of the
  selection: choose the frame that is right, Ctrl+click the ones that
  stand out, and sync. The frame menu has the same as **Sync 3 frames
  to** *frame*...
- In a collection in its hand order, a drag still reorders it.
- **Tab** shows or hides the left panel.
- **Esc**, **G**, or **L** leave for the grid, as do **Grid** in the
  view switch and **Close lightbox** on the frame menu. With several frames
  selected, the first **Esc** goes back to one.
- **E** leaves for the Loupe on the frame you are on, **C** for
  Compare, and **D** for Develop.

A frame you have edited shows its edit; one you haven't shows the
camera's JPEG. While a new picture of an edit is being made, after a
sync for example, the tile keeps its last picture dimmed. A tile with
no picture yet says "Developing".

## Stacks

A stack puts several frames of one folder behind one: a burst, a
bracket, five tries at one expression. The grid, the filmstrip,
culling, the lightbox and the filter then see one frame, the stack's
top, until you open it.

- **Make one:** select the frames (Ctrl+click, Shift+click) and press
  **Ctrl+G**, or choose **Stack 3 frames** on the frame menu. The frame
  you are on goes on top. The frames must be in one folder, and a
  collection's view makes none.
- **The badge:** a closed stack's top carries a layers mark and how
  many frames it holds, at the right of the line under its picture.
  Click it, or press **S** in the grid, to open the stack: its frames
  follow the top, marked "2/5" and so on, on a band of their own in
  the grid and the filmstrip. The top frame keeps the button, which
  reads "1/5". Click it or press **S** again to close the stack. In
  the Loupe and Compare **S** is the soft proof, so open a stack
  there by its badge on the filmstrip.
- **Stack bursts** on the frame menu finds the bursts in the folders
  you are looking at, frames taken up to two seconds apart that look
  alike, and stacks each one, closed, with its sharpest frame on top,
  by the same focus score the Sort menu's **Focus** sorts by.
  A focus bracket from an Olympus or OM System camera is stacked by
  the shot numbers the camera wrote, however far apart its frames
  were taken and however much they differ, in shot order with the
  first shot on top.
  Frames already in a stack are left as they are. The first time it
  reads each frame's embedded preview, which takes about a minute for
  a card of raws, longer for Fuji's large previews; the index keeps
  what it learned, so the next time is quick.
- **Set as top of stack** on the frame menu, or **Shift+S** in the
  grid, puts a frame on top. **Shift+[** and **Shift+]** in the grid
  move the frame you are on up or down in its stack; moved to the first
  place, it is the top. **Remove from stack** takes the selected
  frames out; a stack left with one frame is no stack. **Unstack**, or
  **Ctrl+Shift+G**, undoes it.
- **Compare stack** on the frame menu opens culling on the stack's
  frames side by side, two, three or four up.
- What you do to a closed stack, a rating, a flag, an export, a
  delete, Add to collection, is done to its top alone. A closed stack
  passes the filter when its top does, and the filter's counts leave
  out the frames behind it.
- **Move rejects** moves every rejected frame of the folder, including
  rejected frames behind a closed top. A frame moved out, or deleted,
  leaves its stack; Move back brings it back as a frame of its own.
- Stacks are kept with your collections, and travel with them
  ([Where collections are kept](library.md#where-collections-are-kept)).
  A stack whose frame you rename in its folder follows it, and so does
  one whose folder you rename under a root of the library, open or
  closed; a frame moved to another folder leaves its stack.

`greycard library list` shows a closed stack's top alone, marked
"stack of 3"; `--stacks expanded` lists every frame.

## The rejects folder

Rejecting a frame only flags it. To get rejects out of the way, move
them into a `rejects` folder inside their shoot's folder. Nothing is
deleted.

The actions are on the **Rejects** menu, an icon in Library's toolbar,
over the grid, the Loupe, and Compare. Rest the pointer on it for the
count, such as "12 rejects", or just "Rejects" when there are none.

### Move rejects

**Move 12 rejects...** moves every frame flagged reject in what you are
viewing, whatever is selected. It asks first: "Move the rejects?",
with the count and where they go. **Move** (or Enter) moves them;
**Cancel** (or Esc) doesn't.

- Each frame takes its `.gcd` and its XMP with it.
- In a view of several folders (all roots, or a root or folder with
  **With subfolders** on), each reject goes into the `rejects` folder
  of its own folder.
- A frame on a drive that is offline is left alone.
- A file is never written over. If the `rejects` folder already has a
  file of that name, the frame stays where it is, and the status line
  says so.

With no rejects the item reads **No rejects to move** and is greyed out.

### Move back

Open the `rejects` folder, select the frames you want back, and use
**Move back to** *folder* (or **Move 3 frames back to** *folder*). It
is on the frame menu and the **Rejects** menu, whenever part of the selection is in a `rejects`
folder. The frames go back into the folder above with their sidecars,
and their reject flag is taken off so the next Move rejects won't send
them out again. It does not ask first: nothing is written over.

### Delete rejects folder

**Delete rejects folder...** deletes the frames in the rejects folder,
and the folder itself once it is empty. It always asks first (see
[Deleting frames](#deleting-frames)).

What it covers depends on the view:

- **One folder:** that folder's `rejects` folder.
- **All roots, or a root or folder with With subfolders on:** every
  `rejects` folder that view lists frames in. The menu says how many
  frames and folders, such as "Delete 30 frames from 3 rejects
  folders?".

Frames on an archive are left out unless you are viewing that archive
itself, and the menu says how many it left alone. Delete those from
the archive's own view.

### Remove rejects from an archive

When you have an archive, the menu also offers **Remove rejects from**
*archive*... for each one. It finds the archive's copies of this
folder's rejects and moves them into a rejects folder on the archive,
or deletes them. It works on one folder at a time. See
[Archives](archives.md).

## Deleting frames

**Delete...** on the frame menu, or the **Delete** key in the grid,
the Loupe or Develop, deletes the selected frames from
disk. On a Mac, the key marked delete (⌫) does the same.

Both deletes ask first. The menu names how many frames and sidecars,
and from which folder. If you have an archive, it also says whether
the frames have a copy there.

Deleting a frame takes its versions with it. To delete one version
and keep the frame, see
[Versions of a frame](presets-and-history.md#versions-of-a-frame).

- A frame's `.gcd` and its XMP go with it. Nothing else in the folder
  is touched. An XMP a raw shares with its JPEG (`IMG.xmp` beside
  `IMG.CR3` and `IMG.JPG`) is kept.
- **Move to the trash** is the default, and Enter presses it. You can
  restore the frames from the system trash.
- The delete runs in the background, and the status line says when it
  is done. A frame on another drive may be copied into your home
  trash, which takes a while for a large set.

If the trash refuses a frame, the delete stops there. The frames
before it are in the trash; that frame and the ones after it stay
where they were, and the status line says which files went. The next
time, the menu also offers **Delete permanently**, which can't be
undone. Enter never presses that one. Where there is no trash at all,
the menu says "No trash here: this is permanent."

## Back and forward

**Alt+←** and **Alt+→**, the two arrows at the left of the top
bar, or **Back** and **Forward** in the **View** menu go back and
forward through the screens you have seen, like a
browser's back and forward buttons. Each change of view (grid,
Loupe, Compare, or lightbox) or module (Library or Develop) is a
step, and so is opening another folder. Moving between frames is not
a step, and going back leaves you on the frame you are on. Only a
step that opens another folder returns to the frame you left that
folder on.

Going back to a Compare of a file's versions, or of a stack, compares
the same frames again.

A mouse's back and forward side buttons do the same, in every module
and view. To have them move between frames in the Loupe and Compare
instead, set [Mouse side buttons](settings.md#mouse-side-buttons) to
**Previous or next frame**, or hold **Alt** as you press them.
**Alt** makes them move between frames in Develop too.
