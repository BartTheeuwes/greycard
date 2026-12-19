# §975. A range slider, for a Depth shape and a negative's points

A Depth shape's Near and Far were two sliders with a fade's slider
between them, each pushing the other when it passed it. They are one
window on one scale, and the two rows did not show it: the eye had to
put the two numbers together to see what was taken. They are now the
two handles of one slider, with the fill between them the part taken.
The NEGATIVE section's Black and White points, two densities on one
scale that kept each other apart the same way, are one slider too.

**The control.** `RangeSlider`, beside `EditSlider` in
`kit/slider.slint`. The name is that of the filter's range slider,
which §893 left without a user and which was then taken out; nothing of
it is kept. That one sat on a row of stops and asked its owner for a
move when the hand let go; this one holds two values of the edit and
moves them as they are dragged, as every slider of the panel does.

**Each end is a slider.** Everything a hand does to an `EditSlider` it
does to an end here, and by the same code where the code could be
shared (`ValueField`, `Steps`, `SliderKeys`, `SliderHold`, `Typing`):

- a press on a handle grabs it and moves nothing inside the dead
  zone; Shift moves it a tenth as far;
- a press on the track brings the nearer end to the pointer and drags
  on, the nearer being the one on the pointer's side of the middle
  between the two;
- each end has its number, and a click on it types one; Up and Down
  nudge from the field, and Tab goes from the low number to the high
  and on to the next slider's;
- each handle takes the keys, by a press or by Tab: the arrows, plus
  and minus, Shift for the big step and Ctrl for the fine one. Comma
  and period go to the other end first and then to the slider before
  or after, so the row is one slider among the panel's
  (`SliderKeys`), entered from above at its low end and from below at
  its high;
- the wheel moves the end with the keys, or with Shift and neither
  focused the end nearer the pointer;
- a press to its release is one hold for the history (§888), so a
  drag is one step.

What `EditSlider` has and this has not: a logarithmic track, a tinted
one, a foot out of reach (`lowest`), and a reset that is the owner's.
No range needs them yet.

**Two handles under one press.** A new Depth shape with Near pulled up
to Far, or both at 0, has its handles on one spot. The drag's way
picks: left is the low end, right the high. Whichever way it goes,
that is the end that can go there without pushing the other.

**An end pushes the other.** As the two sliders did, and as the guide
says: the low end is never over the high. The other choice, an end
that stops at the other, would make a typed number land somewhere
else than typed. A slider with a `gap` keeps its ends that far apart
by the same push: the negative's White stands 0.05 over its Black,
which the edit has always held it to whatever the two sliders said,
so the panel now shows the points the edit has.

**Double-click.** On a handle, or on the track (whose first click has
brought the nearer end under the pointer), that end goes back to its
default; on the label, or on two handles at one spot, both do. One
default for the pair would have taken a Near set on purpose with it
whenever Far was put back.

**Where the numbers are.** The high end's is where every slider's
number is. The low end's is at the foot of the label's column, beside
the track's start, so each number is by its end and the track lines
up with the tracks of the sliders around it. Both in the value's
column would have left 22 px a number, too little for "0.35" or to
type in. The low number takes 28 px of the label's column at rest,
which at the Develop tab's 82 px leaves the label 40, and 44 px over
the label while it is typed in.

**The words.** A Depth shape's row is "Range", the negative's
"Points". "Near" and "Far", "Black" and "White" stay as the handles'
names for a screen reader and their fields, and "Near" and "Far" in
the fades' labels.

**What stays two sliders.** Luminance's Low and High are the same
pair as Near and Far, and are next. The lens blur's Focus and Focus
range are not a pair of ends: the edit holds a focus and a relative
depth about it, each on the hundredths its slider shows, so two ends
would not read back as set (an end typed as 20 can come back 21), and
a Focus on Auto has no place to draw them at.
