# Crop and retouch

The **Crop** tab frames the picture: crop, straighten, turn and
correct perspective. The **Retouch** tab removes dust, blemishes and
small distractions. Both work on one frame at a time. Sync and paste
copy the crop and the straighten to other frames only when **Crop** is
checked on their menu, and never the turns, the perspective, or the
retouch.

## The Crop tab

The tab has three sections: **CROP**, **ROTATE** and **PERSPECTIVE**.
**Reset all**, at the bottom, puts all three back at once; the reset
arrow in a section's header puts back that section alone.

### Cropping

1. Click **Crop**. The whole frame shows, with the area outside the
   crop shaded and a rule-of-thirds grid inside it. The button now
   reads **Done**. **Guides** picks another guide for the grid's
   place: the golden ratio, the golden spiral, diagonals, triangles,
   or none. **O** steps through them, and **Shift+O** turns the
   spiral and the triangles. The choice is the editor's, not the
   picture's.
2. Adjust the crop:
   - Drag a corner or an edge, or just outside one, to resize it.
   - Drag inside the rectangle to move it.
   - Drag on the shaded part of the picture to draw a new crop from
     where you press.
   - Drag outside the picture, on the canvas around it, to turn the
     picture about the crop's center, as the **Angle** slider does;
     hold **Shift** to turn it finer. When you are zoomed in so far
     that no canvas shows, use **Angle** or **Level**, or zoom out.
   - Click **Draw**, then drag anywhere on the picture, inside the
     crop too, to draw a new one the same way. This is the way to
     start over when the crop already fills the frame. Draw lets go
     after the one drag, or when you press Esc.
   - Hold **Alt** as you drag, inside the rectangle too, to draw a
     new crop without the button. Some desktops keep Alt and a drag
     for moving windows; use **Draw** there.
   - To move the picture, zoom in with the mouse wheel, then hold
     **Space** and drag, or drag with the middle button. The crop
     stays as it is.
3. Click **Done**, press Esc, or switch to another tab. The picture
   shows cropped. With **Draw**, **Level**, or a guide in hand, the
   first Esc puts it down and the next leaves the crop.

**Aspect** holds the crop to a shape:

| Aspect | Meaning |
|---|---|
| **Free** | Any shape. |
| **Original** | The frame's own shape. |
| **1:1**, **3:2**, **4:3**, **5:4**, **7:5**, **16:9**, **16:10**, **65:24** | That ratio. 65:24 is the XPan panorama. |
| **Custom** | Type your own ratio as width:height, such as `7:3`. |
| A ratio you typed | A ratio typed in **Custom** and accepted, with Enter or by leaving the box, joins the list, between the ratios above and **Custom**, latest first, and stays. Eight are kept. |

A frame with no crop of its own opens its crop at **Original**, so
dragging a corner keeps the frame's shape; only opening the crop
leaves the frame's edit as it was. The **Aspect** row in
[Settings](settings.md#crop) changes that: **Last used** opens every
uncropped frame at the aspect you last picked from the list, kept
from one session to the next, and **Free** at any shape. A frame you
have cropped keeps its own crop and aspect, and **Reset all** puts a
frame back to no crop.

The button beside **Aspect** turns the crop on end or lays it down: 3:2
becomes 2:3, and back. Its icon is drawn in the shape the crop holds,
and its words say what a click makes it, such as "Stands 3:2 up as
2:3". It works the same way under **Original**, a ratio, and
**Custom**. Under **Free** the crop can be any shape, and a square is
the same either way up, so there the button is greyed.

A ratio picked when the aspect was **Free** or **Original** starts the
way the frame is: tall on a frame shot on end, wide otherwise. A ratio
picked over another stays the way up you left it.

When you pick another ratio or turn the crop, it takes the new shape
around the same center and keeps about the same area, so turning it
twice gives back the crop you had. When you change the angle, the crop
stays where it is if it still fits; if not, it shrinks to fit around the
same center. While the **Angle** slider or one under **Perspective**
moves, by drag, wheel, or key, a grid lies over the picture so a horizon
or an edge can be brought level or upright against its lines; it goes
when the slider rests.

**Past the edge** lets the crop reach past the picture after a rotation
or a perspective correction. What the picture does not cover is
exported black.

**Fill the corners**, under it, fills what the picture does not cover
instead, with the same model as Fill. While you crop, or move a slider,
the picture is mirrored into the corners; the fill is made when you are
done. A thin corner of sky, grass, or wall fills well. A deep one
can look soft. Where the fill cannot be made, because its model is not
downloaded or memory is short, the corners stay black.

### Straightening

In **ROTATE**:

- **Level** gives you a ruler. Drag along something in the picture
  that should be level or upright, such as a horizon or a wall. The
  picture turns to straighten it. greycard takes whichever is nearer:
  level or upright.
- **Auto level** does the same by itself: it finds the longest straight
  line near level or upright, a horizon or a wall, and turns the
  picture to it. Nothing happens when no line stands out.
- **Angle** turns the picture by hand, −45° to +45°.

### Turning and mirroring

The row of four icon buttons in **ROTATE** (rest the pointer on one
for its name, "Rotate left: part of the edit" and so on):

- turn a quarter left
- turn a quarter right
- mirror left to right (**Flip**)
- mirror top to bottom (**Flip vertical**)

These are part of the edit, and **Reset all** undoes them.

A frame the camera recorded the wrong way up is fixed somewhere
else: right-click it and choose **Turn left** or **Turn right**, or
press **[** or **]**. That turn is not part of the edit: **Reset all**
leaves it, and it acts on every selected frame.

### Perspective

Use this when the camera was tilted, so that the sides of a building
lean in, or a facade shot from one side narrows toward one end.

**Vertical** and **Horizontal** (each −40° to +40°) correct the tilt
by hand.

The guide finds them for you:

1. Click **Verticals** or **Horizontals**.
2. Drag a line along an edge in the picture that should run straight
   up (or straight across), such as the side of a building.
3. Drag a second line along another such edge, away from the first.

greycard sets the angle and the tilt so that both lines run true. If
the two lines tell it nothing (the same line twice, for example), the
status line says "the guide needs two different lines" and the tool
stays in your hand. Escape puts **Level** or a guide down.

**Four lines** corrects both ways at once, for a facade shot from below
and from one side:

1. Click **Four lines**.
2. Drag along two edges that should run straight up.
3. Drag along two edges that should run straight across.

This sets the angle, **Vertical**, **Horizontal**, and **Shear**
together, so that all four lines run true. The order does not matter:
you can also go round a window's frame, one side after another.
**Stretch** stays where you set it. The line at the top of the picture
says what to draw, then asks for each next line. If the lines cannot be
used, the status line says why and you can draw again; when only the
last two were at fault, the first two are kept. A tilt past 40° stops
there, and the pair that asked for it still leans a little.

**Auto** finds the lines by itself: the long straight edges near
upright and near level, such as a building's sides and its windows'
sills. When both kinds agree, it sets what **Four lines** would; when
only one kind does, it sets the angle and that kind's tilt, as
**Verticals** or **Horizontals** would, and leaves the other tilt and
**Shear** at zero. Edges that do not meet at
one point, such as the two sides of a corner seen at once, are left
out. If it finds nothing it can use, nothing changes and the status line
says so; trace the lines with a guide instead. A second click changes
nothing.

**Strength** (0% to 100%) sets how much of the tilt correction shows.
At 100% the lines stand fully upright. Lower, they keep some of the
lean they were shot with: at 80% a fifth of it. A tall building often
looks more natural with its sides still leaning in a little. The guides
and **Auto** still find the whole correction, and **Strength** decides
how much of it you see. It does not change **Stretch** or **Shear**.

A strong correction can leave the picture out of proportion, a tower
too tall for the building under it. Two more sliders put that right:

- **Stretch** (−140% to +140%) makes the picture wider, or taller when
  negative, by that much.
- **Shear** (−20° to +20°) leans the picture's sides and its top and
  bottom toward each other, drawing it out along one diagonal.

A stretch does not undo the correction: lines it stood up stay up.

**Desqueeze** is for pictures shot with an anamorphic lens, which come
out of the camera squeezed along the frame's long side. Pick the
squeeze your lens is named by (**1.33×**, **1.5×**, **1.8×**, or
**2×**), or **Custom** and type it, from 1 to 3. The picture is made
exactly that much longer and its short side stays as it is: a 6000 ×
4000 frame at 1.33× exports at 7980 × 4000. A frame shot upright is made
taller instead. The crop, the masks, and the retouching stay where they
are on the picture, and a crop with a fixed aspect is fitted to that
aspect again. **Off** shows the frame as the camera recorded it.

**Desqueeze** is copied with **Lens** in a paste, a sync, or a preset,
since it belongs to the lens and not to the framing. A paste or a sync
from a frame at **Off** turns it off; a preset saved at **Off** leaves
each frame's own.

Correcting perspective leaves empty corners. Crop them away
afterward.

## The Retouch tab

**RETOUCH** has three tools:

| Tool | What it does | Use it for |
|---|---|---|
| **Heal** | Copies texture from nearby, matched to the color and light of the spot. | Dust, blemishes, small spots on even surfaces. |
| **Clone** | Copies another part of the picture as it is. | Repeating a pattern or edge exactly. |
| **Fill** | Makes up new content from what is around the area. | Removing a small object where nothing nearby would match. |

The section's switch turns every repair off at once, for a before and
after.

### Making a repair

1. Click **Heal**, **Clone**, or **Fill**. The pointer shows the
   repair's size and where its soft edge begins.
2. Click on a spot, or drag over a longer flaw.
3. Click the tool's button again, or press Esc, when you are done. With
   **Fill**, press Enter first: the first Esc drops what is painted.

**Heal** and **Clone** repair as soon as you let go. **Fill** waits, so
you can cover a large or awkward area in several strokes first:

1. Paint over what you want gone, in as many strokes as it takes. Each
   is outlined, and nothing is made yet.
2. Press Enter, or click **Generate** under the Fill's buttons. Strokes
   that touch become one fill; strokes apart become fills apart, so
   each can be removed on its own later.
3. Keep painting the next area while a fill is being made.

Only Enter or **Generate** makes a fill. Until then the strokes wait on
their frame: put **Fill** down, go to another tab or frame, and they
are there when you come back and take **Fill** again. They are not part
of the edit, so an export leaves them out, and quitting drops them.

Enter, Esc, and Ctrl+Z work on the strokes only in the Develop view,
where they are drawn; in the grid, the lightbox, the crop, and culling
they keep their own meaning. Ctrl+Z takes back the last stroke. Esc drops
everything painted and keeps **Fill** in hand; Ctrl+Z next brings it
back, if nothing else was done in between. One Generate is one step of
the history, however many fills it makes.

To add to a fill, choose it in the list first: strokes that touch it
join it, and it is made again as one area. With no repair chosen, a
stroke over an old fill makes a new one on top.

While a tool is in hand, the mouse wheel changes the size, one step a
click; a touchpad scroll changes it by as many steps as the same
distance on a wheel. Ctrl with the wheel still zooms. To move the
picture without putting the tool down, as when working over dust at
200%, hold **Space** or **Shift** and drag.

For **Heal** and **Clone**, greycard chooses where to copy from. To
change it, choose the repair in the list with the tool in hand. Two
pins show the repair and its source, joined by a line. Drag the source
pin to copy from somewhere else, or the repair's pin to move the
repair.

For a straight stroke, click once, then Shift+click: the tool draws a
line between the two. Each further Shift+click goes on from the last
end. A Shift drag still moves the picture.

### The repair's settings

**Size**, **Feather** and **Opacity** show while a tool is in hand,
and set the next repair. With a Heal or Clone chosen in the list, they
change that one instead. A fill chosen with a tool in hand is left
alone: the sliders, the wheel, and the bracket keys set the brush. To
change a fill, put the tool down and choose it: the sliders show for
it, and it is made again when you let go of one.

- **Size** (0.2% to 30% of the frame). On a fill of several strokes,
  every stroke grows or shrinks with it.
- **Feather** (0 to 100%, default 30%): how soft the edge is.
- **Opacity** (0 to 100%, default 100%): how strongly the repair
  covers what is under it.

### The repair list

Each repair is listed by its tool and a number, such as "Heal 1" or
"Fill 2".

- Click a repair to choose it. Its outline and the start of its soft
  edge are drawn on the picture.
- The bin icon on the chosen row deletes it.
- Escape lets go of the chosen repair.

### Fill and its model

**Fill** runs a learned model. It takes a second or more to fill an
area, and the status line says when it is working ("the fill model is
at work on Fill 3").

The model downloads the first time you choose **Fill**: about 210 MB,
once. greycard shows you its license first. If a sidecar with a fill
opens on a machine without the model, the area is left as it was until
the model is downloaded, and the status line says so.

A fill that did not run keeps a warning sign at its row in the list,
and the picture shows as it was under it. If it could not be made, a
click on the sign tries again. If it waits for its model, a click
fetches the model.

There are two engines. LaMa fills on any machine and at any size. On a
machine with a GPU, the generative remove makes up what was behind what
you remove, working in a window around the area up to 1024 pixels a
side; a bigger window is scaled down to it and back, however large.

Two kinds of fill go to LaMa instead. A long, thin stroke across a very
large window, such as a wire across a high-resolution frame, is one
LaMa sees in more detail than the remove would. And a window more than
4096 pixels on a side that the remove cannot make on this machine is
made by LaMa rather than left as it was: when the card has no room for
it, there is no GPU it runs on, its model is not downloaded, or its run
fails. The status line usually says so while LaMa works.

On a card short of memory, a smaller fill, in a window up to 2048
pixels, runs at 512, softer in fine texture, rather than not at all.
One in a window from 2048 to 4096 pixels needs the card's room for
1024; without it, its row says why and suggests **Patch**.

With **Fill** in hand, or a Fill chosen in the list, three buttons above
the list say what makes it:

- **Patch** fills from the picture around the area, at once, on any
  machine.
- **Fast** runs the generative remove in four steps: a few seconds, but
  rougher on large areas. It is a further 390 MB beside the remove.
- **Best** runs the generative remove in full, 25 steps.

The choice changes the Fill chosen and is kept for the next one, and
**Settings** has it too, under **Editing**. Before you choose, it is
Best, or Fast on a machine whose GPU shares its memory, where Best takes
a minute on a recent Mac and up to four on an M1, and Fast a quarter of
that; the first fill after a launch adds the model's load, a minute or
so on an M1. Where the GPU shares 16 GB or more, the load starts the
moment you take **Fill** in hand, so it runs while you draw. The status
line says "preparing..." while it lasts, as it does whenever a model
takes more than a moment to load. Choosing one whose model is not
downloaded offers the download; choose it again once it is here. On a
machine without a GPU the two removes are greyed, and the tooltip says
why. So they are on a graphics card with less memory than the remove
needs, 6.3 GiB: the tooltip says "Needs 6.3 GiB VRAM, 4.0 available.
Use Patch." with your card's figure, a new Fill is **Patch**, and a
Fill already marked Fast or Best is left as it was. A card big enough
but busy right now (another program holding its memory) leaves the
fill as it was too, once greycard has let go of what it can, and the
status line says the same sentence with the memory free. An export
of the frame is not written on a card too small, and says the same; on
a busy card it lets go and waits a little, and is written if the card
frees up. The
generative remove's models are 16-bit, so the GPU must run
16-bit floats in its shaders: NVIDIA cards before the GTX 16 and RTX
20 series (a GTX 1080, say) cannot, and a fill asked of them fails at
once with the log saying so; **Patch** still works there. A Fill drawn
before a model arrived keeps what made it until you choose again.

The generative remove is a second download, 5.5 GB under the CreativeML
Open RAIL++-M license, offered once the first time you choose **Fill**
with LaMa in hand. **Not now** keeps LaMa. A fill it made opens on a
machine without it, or without a GPU, left as it was.

Every fill takes on the picture's grain, measured around the area, so
it does not stand out as a smooth patch.

A frame with several generative fills to make shows its picture as
soon as it develops, each fill still to come outlined faintly where it
will go, and the fills land one by one after it. The status line
counts them ("Fill 5, 4 of 15") and its bar shows the one being made.
Leaving for the Library pauses them; coming back goes on.

A fill the generative remove made has **Another** on its row in the
list: each press makes a new version of it, and undo takes you back to
the last one.
