# §1012. Alt's frame step in Develop

**Alt's step, in Develop too.** §1007 left Develop out: there Alt with
the side buttons went back and forward through the screens, which
dropped a frame's edit back into Library. Now, with a frame open in
Develop, Alt with the wheel over the picture or with the side buttons
steps to the previous or next frame and stays, through the arrow keys'
own `step`, Shift adding to the selection as it does for them. The
Original turns back to the edit first, and a crop or a dropper stays in
hand, as under the arrows. Plain side buttons still go back and
forward, and the Settings choice stays about the Loupe and Compare.

**What the wheel keeps.** The brush's size and feather, a patch's size,
a linear's bend over its middle handle, and Ctrl's zoom all take the
wheel before the step does, with Alt held or not.

**A slider that kept the keys.** A press on a slider gives it the keys,
and it keeps them after the release, so that the arrows nudge it. Held
to the side buttons' own rule, Alt's step would do nothing after any
slider use, and "move a slider, next frame" is what Develop is for. So
Alt's step asks `can-mouse-step()`, the side buttons' rule without the
slider's hold, gives the keys back to the window, and steps. A slider
being dragged still stops it, as a text box, a typed value, a sheet, or
a menu does. The plain buttons wait for the slider as before.

**No step under a press.** The window's event hook keeps which of the
left, middle, and right buttons is down, one flag a button, cleared
when the window loses focus. Alt's step is refused while any is, and a
refused side press is swallowed with its release, so a stroke or a
handle's drag never has the frame change under it. The arrow keys are
as they were.

**Testing.** Window tests step by both buttons and the wheel in
Develop and stay there, after a real click and a real drag on a
slider, and are held by a sheet, a text box, a typed value, a held
slider, a press on the picture, a brush stroke, and a curve point; the
wheel on a linear's middle handle bends it and steps nothing. Not yet
tried with a real mouse.
