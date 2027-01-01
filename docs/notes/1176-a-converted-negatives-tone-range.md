# §1176. A converted negative's tone range (2026-12-30)

Midtones and Highlights did nothing on a camera scan with the film holder in the frame, cropped out or not. Both are placed by the frame's own range (§250), read on the whole frame. The holder is opaque, so it converts to light some ten stops over white, and past a hundredth of the frame it was the range's top: the sliders then acted on tones far over anything in the picture. On a synthetic scan with a holder over 5% of each side the top read 12.9 stops over grey where the same scan without it reads 2.0. Whites, whose pivot hangs from the same range, stood off too; Shadows has a fixed ramp and did not.

**The range is the picture's.** A converted negative's range is read only on the cells its auto points are measured on (§937, §983): inside the crop, or with none inside the picture area found in the holder, and never on the holder itself. `negative::picture_cells` gives them, read on the scan before the conversion, with manual points as with auto. The guide plane itself is still the whole frame's; only its median and top are read in the cells (`Guide::range_within`).

**A photograph is as it was.** §250 reads the whole frame so that a crop does not move the tones, and that holds: everything in a photograph's frame is the scene. A negative's auto points follow the crop already, so its tones moved with a crop before this. A negative with no holder and no crop reads the whole frame, to the bit.

**A turn.** The cells are laid from the picture's corner, so a negative with manual points is now converted again at a quarter turn, as one with auto points was, rather than its kept picture turned.

**What changes.** A converted scan with a holder or a crop, edited with Midtones, Highlights, or Whites, opens different: the sliders now do what they say.

**Left.** The learned highlight fill's correction of the range (§719) is measured on the scan and added to the positive's, where the stops run the other way. It is off by default and is not touched here.

The pictures kept of such edits are made again by `negative-range-1`, the
marker an edit takes when it converts a negative and sets Highlights,
Midtones, or Whites.
