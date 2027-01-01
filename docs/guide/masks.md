# Masks

A mask limits an adjustment to part of the picture: a brighter face,
a darker sky, a warmer lamp. You build masks on the **Masks** tab.
Each mask has its own shapes and its own sliders, and the global edit
on the **Edit** tab stays under all of them.

## Quick Brushes

A Quick Brush creates a named mask with an adjustment already set, so
you can start painting straight away.

1. Open a picture and choose the **Masks** tab.
2. Choose **New mask**, then **Quick Brush**, then a brush. On a
   picture with no mask yet, the **Quick Brush** button under the
   shapes has the same brushes:

   | Quick Brush | Starting adjustment |
   |---|---|
   | **Exposure (-)** | **Exposure** -1 EV |
   | **Exposure (+)** | **Exposure** +1 EV |
   | **Highlights (-)** | **Highlights** -2 EV |
   | **Highlights (+)** | **Highlights** +2 EV |
   | **Midtones (-)** | **Midtones** -2 EV |
   | **Midtones (+)** | **Midtones** +2 EV |
   | **Shadows (-)** | **Shadows** -2 EV |
   | **Shadows (+)** | **Shadows** +2 EV |
   | **Saturation (-)** | **Saturation** -50% |
   | **Saturation (+)** | **Saturation** +50% |
   | **Clarity (-)** | **Clarity** -50 |
   | **Clarity (+)** | **Clarity** +50 |

   The brushes do not have keyboard shortcuts yet.
3. Paint over the picture. **Show overlay** starts off so you can see
   the adjustment; switch it on, or press **O**, to see the red mask.
4. Change the brush's **Size**, **Feather**, **Opacity**, or operation
   as needed. These changes apply to later strokes, not ones already
   painted. Change the mask's adjustment or other local sliders to
   adjust the whole painted area, including earlier strokes.

Each Quick Brush has at most one associated mask per image. To return
to it, choose the brush again from the menu, or select its named mask
in **MASKS** and then the brush shape under it. The image's last-used brush
settings and local adjustments return with it; they do not change the
starting settings for another image. If the list shows only some rows,
scroll inside it to find the mask.

Changing the brush's settings is not a step in the history: Undo and
Redo leave them as you last set them.

A newly created Quick Brush mask with no stroke is removed when you
leave it. A duplicate or pasted mask that would have the same brush
association stays as an ordinary mask.

User-defined brushes and controls for saving new defaults are not
available yet.

## The Masks tab

- **M** opens the Masks tab, and pressing **M** again hides the right
  panel. **Shift+M** creates a new mask with a **Radial** ready to
  drag on the picture.

With no mask yet, the tab offers every kind of shape as a button:
click one to make a mask with that shape in it. **Paste mask** is
there too while a mask is copied.

Once there is a mask, the **MASKS** list at the top of the tab holds
your masks, and one of them is always chosen. Click a row to choose
it. The sections below edit what you chose. The global edit is on the
**Edit** tab.

You can choose a mask or one of its shapes. **Ctrl+I** inverts the one
you chose, and **Delete** removes it. A mask with a single shape shows
that shape's settings and handles too. With more shapes, click the one
you want to edit.

- The eye at the end of a mask's row switches it on and off. An off
  mask's name is dimmed, and **Show overlay** does not paint it. A hover
  on its row still does.
- The **⋯** and eye buttons appear on the selected mask and the mask
  under the pointer, and stay while that mask's menu is open. Neither
  selects the mask, so the rows stay where they are under the pointer.
- **New mask**, at the list's title, opens a menu of every kind of
  shape. Choose one to make a new mask with that shape in it, named
  for it ("Subject 3"). It takes the sections back to their top. A
  frame can hold up to 16.
- The chosen mask's shapes are listed under its row, with **Add**,
  **Subtract**, and **Intersect** under them: see
  [The shapes list](#the-shapes-list).
  Click the arrow to fold or unfold its shapes. Once the mask itself is
  selected, clicking the rest of the row does the same.
- **⋯** on a row, or a right-click on it (Ctrl+click on a Mac), opens
  the mask's menu:
  - **Rename** puts the name in a field in the row, selected, so you
    can type a name at once. **Enter**, **Esc**, or a click elsewhere
    ends the naming.
  - **Invert mask** (**Ctrl+I**) flips the mask, and **Duplicate and
    invert** puts an inverted copy just below it.
  - **Intersect with** adds a shape that limits the mask to where the
    two overlap.
  - **Duplicate mask** puts a copy just below it with the same shapes
    and sliders, named as a new mask is. **Hide mask** switches it off,
    as its eye does, and **Remove mask** removes it.
  - **Copy mask** copies it, and once a mask is copied the menu offers
    **Paste mask**: see [Masks and other frames](#masks-and-other-frames).
    **Copy masks** copies every mask at once: Paste settings on other
    frames then opens with each mask checked and nothing else, so you
    can uncheck one before pressing **Paste**.
  - **Remove empty masks** removes masks with no shapes, and **Remove
    all masks** removes every mask. Each is one history step.

The list stays put while the sections scroll under it, so another
mask is one click away from any slider. It shows up to six masks plus
the selected mask's shapes (fewer in a short window) and scrolls past
that. Drag its bottom edge to show more or fewer rows, a
row at a time, and double-click it to leave that to the window again.
Click its title to fold it to one line, which names the chosen mask.
**Show overlay** is under the list.

With a mask chosen, you see, top to bottom:

1. **MASK**, headed with the mask's name, with **Invert** at the right
   of its header: **Opacity** and **Refine edge**, then the chosen
   shape's settings.
2. **The mask's own sliders:** **WHITE BALANCE**, **LIGHT**,
   **COLOR**, **CURVES**, **COLOR MIXER**, **COLOR GRADING**,
   **TINT**, **DETAIL**, and **GRAIN**, each headed with the mask's name
   as you typed it ("Sky 1 · LIGHT").

### Naming, Show overlay, Invert, Refine edge, and Opacity

A mask is named for its first shape ("Subject 1", "Linear 2"). Choose
**Rename** in its menu to call it something you'll recognize. A name
you type is kept.

**Show overlay** paints the mask red over the picture, stronger where it
acts more, and as strong as its **Opacity** lets it act. A mask with
no edit yet shows its red: **Show overlay** turns on when you choose it
or give it a shape, and while you are drawing a shape. A Quick Brush
starts with it off instead.

The first move of a slider in the mask's own sections turns **Show
overlay** off, so you see the edit rather than the red. It stays off,
even with the sliders back at zero, until you turn it on, take up a
drawing tool, give a mask with no edit a shape, or choose another mask
with no edit yet. A drawing tool put down with nothing drawn leaves
it as it was before. A shape's settings, such as **Feather** or a
range, **Invert**, **Refine edge**, and the brush leave it as it is,
since those are about the shape.

**Invert**, at the right of the **MASK** header, flips the whole mask:
the adjustment then acts everywhere the shapes are not. It is filled
while the mask is inverted. The chosen shape has the same button at the
top of its settings, which inverts that shape alone.

**O** turns the chosen mask's **Show overlay** on or off.

Rest the pointer on a mask's row in the list and that mask is painted
red too, so the one to fix is found among many; on a shape's row, that
shape alone is, whether **Show overlay** is on or off, and it stays
painted while the pointer is on the row's **⋯**. Moving onto the eye
clears it, so hiding the shape shows at once. On the Retouch tab, a
repair's row draws its outline.

**Refine edge** fits the whole mask's edge to the picture's, after
its shapes are combined and inverted. At 0, the default, the mask is
exactly what its shapes make. Turned up, where the picture has an edge
within reach of the mask's, the mask's edge takes the picture's shape
and softness and is drawn toward it; where the picture is flat, the
mask's edge is smoothed into a ramp. The slider sets the reach: at
100% about 1.5% of the picture's width each way. It reads the
picture's color as well as its lightness, so a red coat against green
leaves of the same lightness still holds the mask. It fits an edge
drawn near the subject's; it does not find one drawn far from it.
It reads the picture from before the Detail section and the capture
sharpen, so a Dehaze or Clarity halo is not taken for an edge.

The edge is found on the masks' own grid, 2048 across whatever the
picture's size: about 4 pixels a step on a 45 MP frame, so at 1:1 the
refined edge is that soft at the least. A Sky made at twice the size
is read at that grid too once it is refined.

**Opacity**, above **Refine edge**, pulls the mask's whole look back:
at 50%, every slider under the mask does half as much, and the mask
itself, as **Show overlay** paints it, is unchanged. It goes with the mask
in a copy, a paste, a sync, and a preset.

### The shapes list

The chosen mask's shapes are listed under its row. Each reads as the
way the shape joins (**+**, **−**, or **∩**) and its kind, such as
"+ Radial". A half-filled circle on a row means the shape is inverted.

- The eye at the end of a shape's row switches it on and off without
  removing it.
- Click a row to choose it and see its settings. **Delete** then
  removes that shape alone. With the mask itself chosen, or on a mask
  with no shape, it removes the mask. With no mask, it does nothing. On
  a Mac, so does the key marked delete.
- The first shape always adds, including a shape that becomes first
  when the one above it is removed.
- **⋯** on a row, or a right-click on it, opens the shape's menu:
  - **Invert** (**Ctrl+I**) inverts that shape alone.
  - **Intersect with** adds an intersecting shape, matching the mask
    menu.
  - **Hide** switches it off, and **Remove** removes it.
- A small turning ring on a row means a model is still finding that
  shape. Until it is done the shape covers nothing and the mask's
  sliders show nothing for it. While its shapes are folded away or
  another mask is chosen, the mask's own row shows the ring instead.
  The status line's bar runs with its words ("finding the sky...").
- A warning sign on a row means a learned shape could not be made. Click
  it to try again.
- If a newly added learned shape finds nothing, it is removed (along
  with its mask if you have not renamed or edited it and hold no tool
  for it), and a message over the picture says what was not found.

Each shape in the selected mask displays a round pin with its icon
over the picture: at a radial's center, a linear gradient's midpoint,
the start of a brush stroke, the center of an AI-detected region, or
along the top edge for Luminance and Color ranges and Fill frame.
Click a pin to select that shape (then press **Delete** to remove it).
Pins and the active shape's handles appear while the pointer is over
the viewport and fade out when it moves to a panel. Pins hide while
placing a new shape.

## Adding shapes

A new mask starts with the shape you chose for it. To add another,
click **Add**, **Subtract**, or **Intersect** under the chosen mask's
shapes and choose the shape. **Subtract** and **Intersect** appear once
the mask has a shape, since the first shape always adds. Each adds a new
shape, even when one of the same kind is selected. Where the panel is
too narrow for the three words, the buttons show their icons alone, and
resting the pointer on one shows its name.

| Join | The mask becomes |
|---|---|
| **Add** | this shape and everything already in the mask |
| **Subtract** | the mask with this shape taken out |
| **Intersect** | only where the mask and this shape overlap |

**Intersect** is how you limit the mask to a place, such as a
**Luminance** shape that only reaches the top of the frame: make a mask
with a **Luminance**, then intersect it with a **Linear**.

Press **Esc** to put a drawing tool down. With no tool in hand,
**Esc** hides a Linear or Radial shape's handles so you can see the
picture. With them away, a drag over the shape pans the picture.
Click its row, or its mask's row, to bring them back. Press **Esc**
again (or once on a shape with no handles) to leave the Masks tab for
**Edit**, which edits the whole picture.

### Fill frame

**Fill frame** covers the picture from edge to edge, in one click. Use
it for an adjustment over the whole picture that stays in a mask: in a
preset, for example, so the main sliders are left where they were. It
has no settings and nothing to drag. With **Subtract** it takes away
everything the mask had before it, and with **Intersect** it changes
nothing.

### Linear

Drag across the picture. The adjustment is full where you start and
fades to nothing where you let go. Afterwards, drag anywhere in the
band between the end lines, or the middle line, to move it. Drag an end
line to move that end alone along the gradient, the other end staying,
so the fade lengthens or shortens on that side. Hold **Alt**
(**Option** on a Mac) while dragging an end line to spread or narrow it
about the middle instead. Some Linux desktops keep Alt and a drag for
moving windows. Hold **Ctrl+Alt** there, which does the same.
The ring on the axis just past the far end turns the gradient about
its middle without changing its width. A drag outside the band moves
the picture. Hold **Shift** during the drag, placing it or turning it
by its ring, to keep its angle to steps of 15 degrees.
Pressing the **middle button** during the drag does the same.

**Curvature** (0 to start, from -100 to +100) bends the gradient into
an arc, to follow a hill or a shoreline, and the fade follows the
curve. Or point at the middle handle and turn the scroll wheel; hold
**Shift** for finer steps. A negative value bends it the other way. On
a steep curve the fade looks slightly narrower.

### Radial

Press at the center and drag outward. Drag anywhere inside the
ellipse, or its center handle, to move it; the pointer turns to a
move arrow there. Drag a handle at the end of either axis to change
that radius. **Feather** (50% to start) is how
much of the ellipse fades out toward its edge. The four dots on the
inner ring are where the fade begins: drag one out to fade less, in
to fade more. With **Feather** near 0% or 100% they stay a little
clear of the other handles, so each can still be grabbed. The four
rings just past the axis ends turn the ellipse without changing its
size. Hold **Shift** to turn it in steps. Hold **Shift** during the
drag, placing it or moving an axis handle, to keep it a circle.
Pressing the **middle button** during the drag does the same.

### Brush

Choose **Brush** and paint. The brush stays active while a brush shape is
selected, so selecting its row or pin lets you add more strokes to it.
Selecting its mask does not, even when the brush is the only shape.
Select another shape or mask, leave the Masks tab, or press **Esc** to
put the brush down.

| Setting | Does |
|---|---|
| **Size** | the brush's radius, as a share of the picture's width; the scroll wheel changes it too, one step a click, and a touchpad scroll by as many steps as the same distance on a wheel |
| **Feather** | how much of the radius fades; Shift and the scroll wheel change it too, the same way |
| **Opacity** | the most one stroke lays down, however often it passes over a spot; lift and stroke again to build up |
| **Add**, **Subtract**, **Erase** | add to the mask by the opacity, take from it by the opacity, or clear what the brush itself did, completely, under the brush |

**Subtract** takes away from the whole mask under the stroke, whatever
the shapes before the brush gave there, so a brush over a Sky,
Subject, or Luminance shape cuts it. **Erase** clears only the brush's
own strokes, added or subtracted. A brush added with **Subtract**
puts this row on **Subtract** until the brush is put down.

Press the **middle button** during a stroke to make it a straight
line from where it began to where you let go. Or click once, then
Shift+click: the brush draws a line between the two, and each further
Shift+click goes on from the last end. A Shift drag still moves the
picture.

With the brush in hand, **[** and **]** make it smaller or bigger,
**Shift+[** and **Shift+]** take the feather down or up by 0.05, as
does Shift with a click of the wheel, and **Ctrl+[** and **Ctrl+]**
the opacity.

### Subject and Background

**Subject** finds the main subject with a learned model. **Background**
is everything the Subject mask leaves out. Neither needs drawing: one
click makes it. A mask with both costs one run of the model.

**Fine edges**, in the shape's settings, is off to start. Turned on, it
gives solid things a crisp outline, and tells loose hair and fur from
what is behind them by color. A subject that is small in the frame gets
a second, closer look, which takes a few seconds longer. The mask you
have stays up meanwhile. Each shape has its own switch. How you leave it
is remembered: the next new Subject or Background starts the same way,
also after you restart greycard.

### Sky

**Sky** finds the sky. It refuses a frame where it finds none rather
than inventing one; a message over the picture says "no sky found". To
correct a Sky shape, select it and press **Pick** in its settings, then
click sky it missed to add it, or right-click what isn't sky to remove
it.

It works least well on sky seen through a window or behind dense
blossom.

On a frame wider than 6144 pixels, as from a 45 or 100 MP camera,
the Sky mask is made at twice the size, so twigs, wires and the rims
of leaves against the sky keep a clean edge at 1:1.

### Landscape

**Landscape** looks over the picture once and offers what it found,
largest first, in a menu: **Water**,
**Foliage**, **Mountain**, **Building** and **Sky**, each with the
share of the frame it covers ("Foliage 33%"). Only what it found is
offered; with nothing found there is no menu, and a message over the
picture says "no landscape found". Choose one to add it to the mask,
joined as you asked. Press **Esc** to add none.

Each is a shape edged from the picture: water and foliage follow the
color line along their edge, mountains and buildings a softer one.
**Foliage** keeps off the sky that **Sky** finds, so the open sky
between branches stays out of it. These shapes take no clicks: to
take something out of one, subtract a brush, or intersect it with
another shape.

### Object

Choose **Object**, then click the thing you want or drag a box around it,
and right-click what should not be in it. A right-click takes away from
what is selected already, so alone it does nothing. To add more clicks to
an Object shape later, select it and press **Pick** in its settings. The
first click leans toward the whole of a thing: for a part of it, drag a
box around that part, or right-click the rest.

Each click after the first changes the place it is on and leaves the
rest of the mask alone. Click a piece that is missing, a gap that was
cut out by mistake, or a second thing, small or large, to add it;
right-click a piece that should not be there to take it off. On
something a later click added, up to about a third of the mask, a
right-click takes off all of it, and another click there brings it
back; for a part of it, subtract a **Brush**. The mask you have stays
up until the new one is ready. Where a click brings in too much, such
as the person behind a bag, undo it. Then, or where a click gets
nothing, drag a box around the piece, or paint it in with a **Brush**.

**Fine edges**, in the shape's settings, is off to start. Turned on, it
draws the outline again with the **Subject** model, from a close look at
the part of the picture the object is in, and finds twigs, hair, and the
sky between branches, which the Object model alone fills over. It does
the same for each piece a later click adds. It takes a few seconds
longer each time. How you leave the switch is remembered for the next
new Object, also after you restart greycard. If you do not have the
Subject model yet, it is offered when you turn Fine edges on, and once
each time you start greycard while it stays on; without it the outline
stays as the Object model drew it, and so it does where the Subject
model cannot make out the object. Now and then it cuts out something
that belongs, a dark window or a side in the shade: click that piece to
have it back, or turn Fine edges off for the plainer outline.

### People

**People** opens a menu: **Whole person** at the top, then a person's
parts in three groups:

| Group | Parts |
|---|---|
| Face | Face, Facial skin, Eyebrows, Eyes, Iris, Lips, Teeth |
| Body | Skin, Hair, Hands |
| Clothing | Top, Bottoms, Shoes, All clothing |

**Whole person** takes one person head to foot: hair, skin, clothes,
and usually what they hold. Where **Subject** takes everything that
stands out, people and things alike, Whole person takes the one person
you pick, so on a group you can brighten one person and leave the rest.
Where two people stand so close that the model sees them as one, each
takes their own side of the pair. Someone of whom only a head shows
gets their face. Its edge comes from the Subject model, so loose hair
against the sky is kept as Subject keeps it; where the person touches
someone else, the line between them is the People model's. Without the
Subject model on the machine, Whole person still works with a coarser
edge, and the status line says so. The first Whole person you ask for
offers the Subject model's download.

Clothing goes by where it is worn: **Top** takes a coat and the shirt
under it as one, **Bottoms** whatever is worn below the waist.
**Iris**, **Lips** and **Teeth** look closer, at each face and then
each eye or the mouth, so they take longer than the rest.

On a picture of one person, the shape is made at once, as Subject
is, and it is that person's. On a picture of more than one person,
each face is outlined and the status line says "click the person, or
All people". Click a person to make the shape theirs alone, click
**All people** above the picture to take everyone's, or press **Esc**
to make nothing. On a picture with no one in it, the shape is made at
once and is everyone's.

A People shape keeps who it is of, even when it was made on a portrait
of one person and you were never asked. On the picture it was made on,
that is the person whose face is where it was, however you turn or
edit the picture afterwards; a change of white balance, camera
profile, lens or noise reduction may ask you to click them once, the
face where theirs was outlined more strongly. Pasted or synced onto
another picture, it looks for the same person there by their clothes,
hair and skin, not by where they stood: pasted onto another frame of
the same person, it finds them, though someone dressed very like them
can be taken for them.

When it can't be sure, as on most pictures of several people, the mask
stays empty and the faces are outlined again, the likeliest person
outlined more strongly. When it doesn't find its person at all, as on
a portrait of someone else, it never takes whoever is there: the faces
are outlined, none more strongly, and the status line says "this mask
was made for someone else". Either way, click a person to settle it
for that picture, or **All people** to make that picture's copy
everyone's; press **Esc**, or carry on, and the mask stays empty. If
you were on another tab, the outlines come back when you return to
**Masks**. On a picture with no one in it, the mask stays empty and
the status line says so. Nothing stops a paste or sync onto many
pictures: each one asks when you open it. After a paste or sync onto
several pictures, a person clicked on one of them brings up **Use this
person on all N frames** in the MASK section: press it and greycard
looks for that person on the other pictures that still have the mask
as it came, by their clothes, hair and skin and by where they stood on
the picture you clicked, and gives it to them where it finds them
(each picture's history gets a step, "Person from" the picture you
clicked, that undoes on its own). Where it can't tell, the picture
keeps asking, and the status line counts them ("used this person on 6
of 8 frames; 2 not found"); the cross beside it puts the offer away.
An export with a People
shape that hasn't found its person writes the mask empty and says so
in its result line and the log ("a People mask needs a person picked",
or "a People mask's person isn't in this picture").

A People shape made with **All people** stays everyone's wherever it
goes: pasted onto another picture, it takes everyone there.

On a machine without a GPU, a People shape takes several seconds,
and an iris, lips or teeth about thirty.

### Luminance

A luminance shape takes everything between its **Low** and **High**
lightness, fading out over **Low fade** below and **High fade** above.
A new one takes 70 to 100.

The scale runs from 0 (black) to 100, the brightest the camera
recorded at a global exposure of 0. Middle grey is about 57. The
picture on screen is shown a little brighter than that, so a bright
sky can sit in the 70s. A High of 100 takes in everything above it,
and a Low of 0 everything below. Dragging Low past High pushes High
along, and the other way round.

### Color

A color shape takes one range of hues, set by **Hue** and **Width** and
fading over **Hue fade**. It takes only colors at least as strong as
**Chroma**, fading out over **Chroma fade**, so greys stay out.

A new one starts on skin tones (hair of the same hue comes with it),
with the dropper in hand: click a color in the picture to center it
there, or press **Esc** to keep skin. **Pick** gives you the dropper
again later.

The dropper reads the mean of a square about the point, drawn around
the pointer while you pick. **Sample** beside **Pick** sets its side:
5, 11, 21, or 41 pixels of the picture itself, so at fit on a large
frame even 41 is a small square on screen, a few screen pixels. Take
a wider one on a noisy or textured color. The choice is kept between
runs, not in the edit.

### Depth

A depth shape takes the part of the picture between its Near and
Far distance, fading out over **Near fade** nearer than Near and
**Far fade** farther than Far. A new one takes 0 to 30, with a Far
fade of 10: the near part of the picture, where a subject usually is.

Near and Far are the two handles of one slider, **Range**: the left
handle is Near, the right is Far, and each has its number beside its
end of the track. Each handle works as any slider does: drag it,
click the track to bring the nearer handle there, click its number
to type one, or give it the keys and use the arrows. Double-click a
handle to put it back where a new shape has it, or the word Range
for both.

The scale runs from 0, the nearest thing in the frame, to 100, the
farthest; the sky is always 100. It is the frame's own: 50 is halfway
through that frame's depth, not a distance, so the same numbers can
take different things on two pictures. A Near of 0 takes in the
nearest, and a Far of 100 everything out to the sky, whatever the
fades. Moving Near past Far pushes Far along, and the other way
round.

Depth uses a learned model, which reads one depth map for the whole
frame; every Depth shape on the frame reads the same one. The map
comes from the picture itself, not from any setting: the white
balance, the tone, the profile, the Detail section, a crop, and a
look leave it as it is. The lens correction, a turn, and a Fill on
the frame make it again.

### What Luminance and Color read

Both read the picture as developed, before any mask's own sliders,
the curves or the look, so a mask doesn't shift as you edit under it.
While the Detail section does something (texture, clarity, structure,
or dehaze), they read the picture from before it and before the
capture sharpen, so those sliders don't move them either; with Detail
at rest they read the developed picture, sharpen included. With
**Film** on, both read the picture from before the film, Detail, and
the capture sharpen, and Film is off in the picture while the **Pick**
dropper is in hand. Refine edge always finds its edge on the picture
from before Detail and before the capture sharpen. Exposure moves them.

## A mask's own sliders

Under the mask, **LIGHT**, **COLOR**, **CURVES**, **COLOR MIXER**,
**COLOR GRADING**, **TINT**, **DETAIL**, and **GRAIN** work as they
do on the Edit tab, but only where the mask reaches. **BLACK & WHITE** and
the **Display curve** switch are global only. A mask's tone sliders
act even when the global **LIGHT** section is switched off. Each of
the mask's sections has its own switch, **TINT** included, so you can
compare the mask with and without it, and its own reset arrow
([Sections](develop.md#sections)).

A mask's curve editor shows the picture's histogram behind the curve,
as the global one does.

### Detail in a mask

The mask's **DETAIL** has **Texture**, **Clarity**, **Structure**,
**Dehaze**, and **Sharpen**, the first four as the Edit tab's: smooth
the skin of a face and leave the rest sharp, or clear the haze from a
distant ridge and leave the foreground. It shows in the viewport, the
export, and the thumbnails alike, and its steps land in the history like
any other.

**Sharpen** is a share of the capture sharpen, by the Edit tab's
radius, iterations, and threshold: -100 takes the Edit tab's Sharpen
off under the mask, +100 puts it on once more; with the Edit tab's
Sharpen off, a positive amount sharpens inside the mask alone.

**Output sharpen** is the mask's own, with its own **Radius** and
**Threshold**: a negative amount takes the picture's Output sharpen
away under the mask, and a positive one adds to it there. See
[Output sharpen](develop.md#output-sharpen).

A mask over the whole frame gives the same picture as the global
slider, one slider at a time. A mask's **Dehaze** used together with
the same mask's **Texture**, **Clarity**, or **Structure** comes out a
little differently from the global pair, since the mask reads the haze
before its own detail is applied.

### Grain in a mask

The mask's **GRAIN** has one slider, **Amount**, in the same units
as the Effects tab's [Grain](develop.md#grain) Amount. It adds to or
takes from the picture's Amount under the mask: with the picture at
40%, +40 grains at 80% inside the mask, and -100 takes all the grain
away, so a face stays clean in a grainy frame. With the Effects tab's
Grain off or at 0%, +50 grains at 50% inside the mask alone. The
grain's **Size** and kind are always the Effects tab's.

It is the picture's one grain, only stronger or weaker: across a
feathered edge it fades in and out, with no seam and no second
pattern. Where masks overlap, their amounts add, held to -100 and
+100. Like the picture's grain, check it at 1:1.

### White balance in a mask

Use this for mixed light: a room under lamps with a window, a stage
under two colors of light. Set the global white balance for one light,
then give a mask the other.

The mask's **WHITE BALANCE** section is off until you switch it on at
its title. The first time, it starts at the global white, so nothing
jumps.

- **Temperature** (2000 to 12000 K) and **Tint** name the light under
  the mask.
- **Neutral** gives you a dropper: click something under the mask that
  should be grey. It switches the section on for you.
- The switch keeps the mask's light while it is off: off, the area
  under the mask takes the global white; on again, the mask's own
  light comes back. Use it to compare the two.
- **Double-click** **Temperature** or **Tint** while the section is on
  to put that slider alone back to the global white's value, or with
  **Follow global** on, to no offset. The other slider stays where it
  is, and the section stays on.

There is no **As shot** or **Auto** here. With **Follow global** off,
the values are a light: a mask set to 3200 K stays a 3200 K lamp when
you move the global white balance. With it on, they are an offset
from the global (+25 mired, a tint of +0.002), so a mask made warmer
stays that much warmer when the global moves. The offset is in mired,
so the same number is the same change of warmth at any global; plus
is toward the higher kelvin, as on the Temperature slider. Switching
it either way moves nothing on screen, and the dropper still makes
the patch grey.

Over blown highlights, a mask whose white is far from the global one
can tint them if you pull exposure well down.

## Models download on first use

Subject, Background, Sky, Landscape, Object, People, and Depth use learned models that greycard
downloads the first time you need one. greycard names the model, its
size, where it comes from and its license before anything downloads;
choose **Download** or **Not now**.
To get them all at once, use **Download all** in Settings, Models. The
first time a picture opens, greycard asks once whether to fetch every
model now; **As needed**, the default, leaves each to come when it is
first used.

| Shape | Download |
|---|---|
| Subject, Background | about 114 MB |
| Sky, Landscape | about 96 MB, plus the Object model for a finer edge on Sky |
| Object | about 184 MB, plus the Subject model for Fine edges |
| People | about 1.04 GB, plus the Subject model for Whole person's edge |
| Depth | about 1.34 GB, plus 669 MB more on a Mac |

Each is downloaded once. The first Subject or Background mask of a
session takes a few seconds while the model loads; after that, masks
come quickly. Without the Object model, Sky still works, with a
coarser edge, and clicks can only remove sky.

Until a shape's model is there, or if it fails, greycard does not know
where the shape is, so the mask leaves alone everything the shape could
have kept out. A gradient with a Subject subtracted from it, or an
inverted Subject, then changes nothing; what you add to the mask after
that shape still counts. It is the same in an export, which says what
was missing. Once the model is there, the mask is made in full.

A learned mask that a Fill lies over is made again on the retouched
picture, so a person a Fill took out leaves the Subject mask too; a
Heal, a Clone, or a Fill elsewhere leaves it alone.

### On an older processor

The models run on ONNX Runtime, and the copy that comes with greycard
needs a processor with AVX2 (most Intel Core processors from 2013 on, and
AMD's from 2015 on). On an older one, on Linux or Windows, greycard
still starts and edits as usual, but the first time you ask for a
learned mask, the eraser or the learned denoiser, greycard
offers Microsoft's own ONNX Runtime instead: a 139 MB download from
nuget.org, of which about 24 MB on Linux and 16 MB on Windows is kept
beside the models, under the MIT license. It
runs the models on the CPU alone, so they are slower than on a GPU,
and the status line says so ("on CPU (slower)"). **Not now** leaves
the AI features off for the session, and the status line says why.
From the command line, `greycard models --fetch onnxruntime` fetches
it; a `greycard export` on such a machine before it is fetched writes the
picture without the learned masks and exits 2, naming it.

### When Windows blocks ONNX Runtime

Smart App Control, on in some copies of Windows 11, refuses files
nobody has signed, and the copy of ONNX Runtime that comes with
greycard is one. The rest of greycard works, and the first time you ask
for a learned mask, the eraser, or the learned denoiser, greycard says
that Windows blocked it and offers Microsoft's own, which is signed:
the same download as above, 139 MB and 16 MB kept. A company's rules
for its computers can block it the same way, and the same offer comes
when Windows cannot load greycard's copy for any other reason.

The models then run on the CPU alone, and the generative remove, which
needs the GPU, is off. greycard tries its own copy again at every
start, so once Windows lets it load, the GPU is back with nothing to
undo.

### On Windows on ARM

No copy of ONNX Runtime comes with greycard on Windows on ARM, so
there it is the same on every processor: the first time you ask for
a learned mask, the eraser, or the learned denoiser, greycard offers
Microsoft's ARM64 build, 139 MB from nuget.org and 16 MB kept, under
the MIT license. The models run on the CPU alone, and the status line
says so. **Not now** and `greycard models --fetch onnxruntime` work
as above.

### On an Intel Mac

The copy of ONNX Runtime that comes with greycard on an Intel Mac is
built without the graphics path the other platforms use, and nothing
is downloaded for it. The learned denoiser and the Sky and Landscape
masks run through Core ML, on the Mac's GPU or its CPU; Subject,
Background, Object, People and LaMa's fill run on the CPU alone. The
generative remove needs that graphics path, so its two buttons are
greyed, as on a machine without a GPU.

## Masks and other frames

Masks are drawn around one picture, so syncing settings onto other
frames leaves them out unless you check **Masks**, or one mask under
it by name. **Replace masks** takes each frame's own away; **Add to
masks** keeps them and puts the copied ones after. See
[Presets and history](presets-and-history.md).

To copy one mask to another frame without Sync settings, choose **Copy
mask** from its menu in **MASKS**. On the other frame, choose **Paste
mask** from any mask's menu, or click **Paste mask** if the frame has no
masks. It goes onto the open
frame and every other selected frame, after their own masks,
as **Add to masks** does; a frame that has it already is left as it
is. Each frame takes it as one step of its history, "Paste from" the
frame it came from. **Copy mask** leaves the copied settings of
**Ctrl+C** as they were.

A Subject, Background, Sky, Landscape or People mask copied onto another frame is
made again for that frame, from that frame's own picture. A paste of
masks onto the frame on screen shows at once.

The other frames' masks are made in the background, so their
thumbnails show the edit: a job, **Find masks on other frames**, counts
the frames on the jobs list at the right of the top bar. It runs while
the grid or Cull shows, and waits, dimmed, while a frame is open in
Develop or the Loupe, where the model's time goes to that frame.
