# §959. A row for each lens fault

The Lens section had a switch for the profile, three for its
corrections, sliders by hand for two of them further down, and the
defringe's eleven controls, all on show whether they did anything or
not. On a mosaic raw the Chromatic aberration switch was greyed (§581)
while the measured correction ran, with no way to turn that off.

Now each fault is a group, under a rule and its name: the corrections
there are for it, and the controls that act under them. Distortion and
Chromatic aberration are Auto or Manual; Vignetting is Off or Auto;
Defringe is Off or On.

The Profile switch stays over the groups, as Lightroom's Enable Profile
Corrections: it turns everything the profile drives off and on in one
click, the amounts by hand kept, which the section's own switch does
not do (it stops the defringe and the amounts too). While it is off
each group keeps its choice and reads Manual, the amounts being all
that acts, and the choices come back with it. An Auto picked while it
is off turns it on, and the other groups come back as they were: the
switch shows that it did.

Scale to fit stays a switch, under the distortion whose empty edges it
hides: it is no fault of the lens. The Scale slider shows with it off.

## The modes

Auto has the amounts by hand on top of the automatic correction, since
one that is nearly right wants a nudge, and starting over in Manual
would throw it away. They are named Extra there. Manual is the amounts
alone, and at zero it is no correction, so neither row has an Off.
Vignetting has no amount in the edit, so its Auto shows none.

The distortion needs nothing new in the edit: its switch off is Manual.
The aberration does, since nothing turned the measurement on the mosaic
off: `lens.ca_mode`, `auto` or `manual`, left out until Manual is
picked. Left out is Auto, and what every earlier edit means, so no
sidecar, develop key, or picture moves.

Where the profile has no data the row reads Manual, or Off for the
vignetting, and the stored choice stays, as the greyed switches kept
theirs.

An earlier build would run the measurement Manual holds back and drop
the field, so a file with a mode holds feature level 29 and opens
there read-only.

In a preset, the mode goes with either half of the aberration. A source
with no mode leaves a picture at Manual there, unless it carries the
automatic correction's switch on: it asks for it then. A copy or a preset
from a mosaic raw at Auto always does, though an older edit has that
switch off: the row showed Auto.

The defringe's hue windows and its dropper are under Advanced options,
folded each time the window opens: the measured windows suit most
fringes, and they are seven of its controls.

## The picker's lists

Slint keeps a popup inside the window by moving it, so a Maker or Lens
list with too little room under its button was drawn over the button
and the rows round it, the more so the lower the panel was scrolled.
`IconChoice` now picks the side as it opens: under the button where the
list fits or has the more room, else over it, and cut to that side,
where it scrolls. Every list of that kind has it, the crop's, the
export's, the import's, and the language's too.

The picker's inputs are the panel's size (`compact`, 26 px) and not the
sheets' 32 px.

The picker is folded under the line that names the lens in force,
which opens and shuts it. A frame whose lens has a profile opens with
it shut, since nothing there wants picking; one with none opens with it
open. That is decided once the frame's lens is read, not while it is
(the line would say nothing yet), and a click keeps its choice for the
frame until another is opened (`lens-picker-set`).

The line sets the lens's name in bold and where its profile came from
after it in the panel's quieter words. A choice the profile cannot give
is struck through as well as greyed, its tooltip saying why, and a
screen reader hears it as off, with the same words as its description: greyed
alone, it read as a choice not made rather than one not to be had. Every
`Segmented` strikes through an option it cannot give.

## The measurement

`Edit::settings` leaves out the mosaic's aberration correction at
Manual, so the viewport, the export, and the reduced develop all
follow. The profile's aberration does not step in for it: the mode
stops both. The section's own switch still leaves the measurement
running, as before, unless the mode says otherwise.

A merge follows the edit its frames are walked under, and its recipe
says `off` when none was fitted (`CaFits::under`). Made again, it
follows that recipe, whatever the frame's edit has come to say since.
