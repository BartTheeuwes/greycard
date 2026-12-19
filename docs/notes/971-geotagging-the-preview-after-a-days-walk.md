# §971. Geotagging: the preview, after a day's walk (2026-12-11)

Asks from the tester of [§969](969-geotagging-from-a-gpx-track.md)'s sheet, after using it on a day's walk,
and a second round after trying the first.

## A frame left as it is

The line of a frame the geotag leaves as it is, off the track or with
no capture time, sits on a pale orange band, its words in the body's
color, so the ones to look into are seen down a long list without
reading each line.

## A larger sheet

The sheet is wider, 868 pixels, and its type a step larger than the
panels' (14 px for the settings and messages, 13 for the lines, 18 for
the title): it is read through, not
glanced at. Its height is what it asks or the window less a margin,
whichever is less, the frames' list giving up its room first, down to
three lines.

## Copy and paste said

Copy position said what it took on the status line; Paste position
said nothing outside Cull, where a culling key's word goes up over the
picture. Paste now says on the status line where the position came
from and on how many frames it went, before the paste lands, so a
frame the paste takes out of the filtered list is said after it.

The tester asked for the copy's word larger. The status line is one
plate every message in the window shares, at one size, and one message
larger than the rest would say it mattered more than they do. In Cull,
where a paste and a culling key already put their word up over the
picture, a copy now does too, "Position copied" or "No position to
copy"; elsewhere the status line says it as before.

## A frame left out by hand

With Replace on over frames that mostly have positions, the tester
wanted to keep some of them as they were, and the switch is all or
nothing; with it off, a frame on the track that should not be placed
(a photo of the car park the logger was left in) had no way out short
of leaving the sheet and choosing again. Each line Geotag writes now
sits on a blue band, and a click on it leaves its frame out: the band
goes, the line says so, and the count and the button drop by one. A
click on it again puts it back. A screen
reader hears each line as a check, on while the frame is written.

Leaving out is a fifth outcome of the plan (`Outcome::LeftOut`), laid
over it by `geotag::leave_out` from the set of frames the sheet keeps,
so the counts, the lines and Geotag itself follow from the plan as
they did. The set outlives every change of the fields: a zone
tried, a correction typed or Replace turned on leaves out what was
left out. A line Geotag would not write anyway, kept or off the
track, takes no click.

## How far a position moves

A line that replaces a position said only that it did, and the tester
could not tell a camera's GPS fixed a few metres better from a frame
placed on the wrong side of town. It now says how far the track's
place is from the one the frame has, along the ground (great circle
on the Earth's mean radius, `geotag::distance`): whole metres under a
kilometre, kilometres to a tenth past it. One moving further than
50 m has a red `!` before its name and its words in red, and the
summary counts those over every frame, past the lines shown. A frame
keeping its own position says how far the track's is too, as a reason
to turn Replace on or not, unmarked since nothing moves.

Fifty metres is past a street's width and past what a phone's or a
camera's GPS wanders in the open, so a move that far is to another
place, not the same one fixed better; under it, a replacement is the
noise of two receivers. The sheet keeps each frame's position as shown
(set here, an XMP's, or its camera's) rather than whether it has one,
to measure from.

## What a geotag says when it is done

The status line said "Geotagged 212 frames" and nothing of the
frames that had a position already, which the sheet counted and then
closed over. It now adds, in the words signed off on the issue,
"Replaced the position on 12 frames" or "Kept the image's position on
12 frames", whichever happened, so a run that touched positions says
so after the sheet has gone.

## Tests

Window: the lines of frames left as they are marked off; a click on a
line leaving its frame out and putting it back, through every change
of the fields; a move said in metres and marked past fifty; a geotag
saying what became of the positions there were; a paste saying where
from and on how many, and a copy said over the picture in Cull alone.
