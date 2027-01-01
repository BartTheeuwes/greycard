# §1110. The selection in the Grid and the filmstrip (2026-12-28)

A selection in the Library grid was hard to see. The current frame had a
2 px ring in `accent-text`, but the rest of the set had 1 px in
`accent-muted`, the accent at 25%, which is close to nothing over a dark
picture. §687 left the grid's set marks alone because its plate carried
the set then. The three-line cell (§988) took the selection's ground off
the plate and put the ring round the picture, so the faint ring became
the set's only mark.

Now (grid.slint) a cell in the set has a ground and a full ring.

The ground is neutral, two more steps of the hover's grey: `set-veil`
for the set and `current-veil` for the current frame, with the hover's
veil over either. Lightroom Classic marks a selection the same way. The
accent at 15% (`selection`, the ground the grid had before §988) was
tried in mockups and dropped: on the sheet it is the color of an
unselected blue label's plate, and it puts the accent beside every
selected picture.

The ring is 2 px at full strength for every frame in the set. It is the
accent, or the label's color on a labeled frame. A labeled cell in the
set drops its plate's tint, so the selection's grey reads the same on
every cell and the label is not washed out under it. An unselected
labeled cell is tinted as before.

Since the ring is the same for the set and the current frame, the ground
alone says which frame is current. That is why the second step is large:
on Charcoal the veils are white at 14% and 29%, 14 L* from the sheet to
the set and 14 L* on to the current frame. Lightroom's steps measure 24
and 14. Its first step was not copied, because the ring already says
selected here and a set that bright outshines the pictures on a dark
sheet.

The second step stops where the cell's name is still 4.5:1 with the
grid's hover veil over it. That is the 29% on Charcoal, which Lambda
shares, and black at 15% and 33% on Light. Grey's sheet is lighter than
Charcoal's, so steps that size put its current cell on a mid grey where
the name read at 3.5:1, and Grey has white at 9% and 19%. Studio's
sheet is darker than Charcoal's and Studio Light's lighter than
Light's, and each has about its neighbor's steps in L*: white at 12.5%
and 27%, black at 15% and 31%.

The veils are translucent, and a cell in an open stack sits on the
stack's band. So a cell in the set puts the sheet under its veil (the
panel's surface in the filmstrip), as a labeled cell's tint already
covers the band, and the set's grey is the same in a stack and out.

An unset star or flag under the pointer is drawn in `text-muted`, which
is lost on the set's grounds. On a cell in the set it is `set-quiet`,
the text's color at 70%: 3:1 on Charcoal's current cell under the
pointer, and still fainter than a set glyph. An unset star is fainter
again off the pointer on a plain cell, and not on one in the set. The
reject's red is close to those greys in lightness (1.0:1 on Light's
current cell), so in the set it is the text's color: the X is still the
reject's shape. The file type and the stack's count take the text's
color in the set too. Each of the four widgets takes this as one
property, `lit`.

An open stack's control on its top member has a translucent fill of
the accent. Over the set's grey that came out lighter, and its count
read at 4.5:1 on Charcoal's current cell and 4.0:1 under the pointer.
On a cell in the set the control puts the cell's plain ground under the
fill, and the count keeps its contrast.

A rejected or offline picture is drawn faint, so it took on the set's
grey and looked fogged. In the set it has the sheet behind it (the
panel's surface in the filmstrip) and fades as it does out of the set.

On Light and Studio Light the set's grounds are mid greys, about as
light as the label colors: red on Light's current cell is 1.0:1, so a
labeled ring was told from its ground by hue alone, and the ring is the
only place a cell in the set shows its label. Stepping those palettes
lighter was tried and dropped: hover darkens there, so a hovered
current cell came within 2 L* of the set's, and Studio Light's sheet
has no room above it. A cell in the set has a 1 px line outside its
ring instead, `Theme.ring-edge`, the text's color at 60% on the two
light palettes. It is a color of the palette, transparent on the dark
ones, so no widget asks which kind of palette is on. In the filmstrip a
wide picture's ring fills its cell from side to side, so the line lies
in the divider's gap, and with the dividers off it is drawn above and
below the ring only.

The lightbox rings the cell, not the picture, and has no plate. Its set
took the same 1 px ring. It is 2 px now, in the filmstrip's
`selection-ring` on the dark and grey grounds, and `accent-dark-muted`
on white. Its current frame is as it was.

The filmstrip does the same (strip.slint) where its cell has a line to
make it a plate, `StripLook.plate`: the veils over the panel's surface,
no tint in the set, the full ring in the accent or the label, the
glyphs' colors, and the ground behind a faint picture. A cell with no
lines, or a fitted one, has no plate, so it keeps the two ring
strengths in the accent and the label's band under the picture, as the
lightbox keeps its rings.

The grid and the strip take these rules from one place, `CellFit` in
thumb-chrome.slint: `plate-base`, `plate-veil`, `ring-color`, and
`faint` with `picture-opacity`. Each passes its own ground (the sheet,
the surface) and whether its cell has a plate. The lightbox's ring
stays in grid.slint, since its grounds are the viewport's.

No test: the change is colors and a border's width. The grid's and the
strip's existing tests pass.

Open: a blue label's ring is close to the accent's blue, and in Lambda a
red or yellow one is close to the orange.
