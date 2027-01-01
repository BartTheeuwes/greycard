# §1124. Exposure brackets found and stacked (2026-12-29)

A merge to HDR takes the frames selected (§523), so a card with forty
brackets on it was forty selections by eye. **Stack brackets** finds
them and makes each a stack, beside Stack bursts (§473), which does not:
it groups by time and look, and a bracket's look changes as its
exposures clip.

**The rule.** `greycard_library::brackets::group`, over plain values. A
false bracket is worse than a missed one: a missed one is stacked by
hand as before, and a false one is a merge of frames that do not belong.
So a bracket must have its whole shape:

- Two to nine frames, all of one body, focal length, and orientation.
- Exposures (shutter, aperture, and ISO together) all different and
  evenly stepped, each step within a quarter stop of the mean, which
  allows for rounded shutter speeds and still tells a third from two
  thirds.
- An order cameras shoot: darkest to brightest or back; or the middle
  first and then the rest darkest to brightest, back, outward on both
  sides, or outward on one side and then the other.
- Each frame close behind the last, counted from the end of the longer
  exposure of the two, since cameras differ on which end they stamp. A
  tenth is allowed over it (a nominal 30 s is 32), and as long again
  from a second up, for a dark frame.

**The camera's word.** EXIF's `ExposureMode` is 2 for a frame of an auto
bracket, but not from every camera: a Canon bracket shot in manual says
1, manual, on each frame. Canon's maker note says it plainly, in
BracketMode (FileInfo, element 3), so a CR3's is read as well and goes
first. Frames said to be of a bracket need only the shape: steps from a
third of a stop, ten seconds between presses, pairs too. EXIF's word does
not say what was bracketed, and a camera may write it for the white
balance or the focus, whose exposures only follow the light. So where it
stands alone, and the frames show that the exposure was not stepped (as
under **A guess**), we ask for three frames, two thirds of a stop, and
the middle exposure first. Frames said to
be of none are in none, so exposures dialed by hand on a Canon are
stacked by hand. A frame with the word and one without are never in one
bracket.

**A guess.** With no word either way the frames must also show that the
exposure was stepped, not metered: the compensation moved with it, or
the exposure was manual and the shutter or the aperture alone moved. An
ISO that moved with nothing asking is auto ISO. Steps start at two
thirds of a stop, and frames are two seconds apart at most. Exposures
that only rise or only fall are what a turned dial makes as well, so
those get one second and are refused when the frame before or after
carries the run on or holds its end. A pair gets half a second, known
from the fraction and not from whole seconds or a fraction always zero,
and only from a body that gives its serial number, or two bodies shot at
once would pair up. Beside a long exposure, counting from the end of the
longer of two leaves time to turn a dial, so a guess takes every stamp to
be a start or every one an end, exposures that rise or fall must hold
both ways, and no dark frame is allowed for. That loses falling exposures
of some seconds stamped at their starts. The one second comes from
our test frames: three exposures set by hand a stop apart were two and
three seconds from each other.

**Back to back.** A run is cut into the brackets worth the most, a
bracket worth its count squared, so `0 - + 0` is three and a stray and
not two pairs, and a panorama shot as brackets comes out as one bracket
a view, in order. That is what a bracketed panorama in one step needs:
consecutive groups, each with its frames as shot and its middle exposure
named, the frame `merge::hdr` puts the others on.

**What the index lacks.** It holds the exposures, the compensation, the
program, the focal length, the camera, and the time in whole seconds. It
does not hold `ExposureMode`, Canon's BracketMode, the fraction of a
second, the body's serial number, or the orientation. Whole seconds and
exposures say which frames might be of a bracket, so we read the heads
of those frames alone, on the action's own thread, and keep nothing. We
read the pieces the index reads, some tens of kilobytes to a megabyte a
file, not the whole of a NEF or an ARW.
Columns for them would save that read at the cost of reading every
file's head again; we left the schema as it is.

**Set aside.** A raw's own JPEG or DNG, an export of ours, and a merged
DNG named after a raw beside it are not frames of their own here, and
split nothing. A frame in a stack stays there and splits the run it
stands in.

**The action.** Over the selection when it holds two frames or more,
else the folders listed. Each stack is closed, the middle exposure on
top, the rest as shot, and a bracket that lost a frame while we looked is
not made. Unstack takes one apart, as any stack, and all of them when all
are selected; stacks have no undo. Many stacks are written at once, on
threads: each file waits for the disk, and two hundred in a row held the
window for over a second.

**Measured.** Over our 122 test frames, a real bracket of three at two
thirds of a stop is found, nothing else is, and ten heads are read.

**Left out.** A bracket whose end the shutter's limit cut short is
uneven, and is missed or found less that frame. Other makers' notes have
their own word for a bracket; EXIF's has to do until a reader learns
them. A merge still takes one selection, so stacks are merged one at a
time.
