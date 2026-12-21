# §994. Pinned RGB readouts

RGB readouts indicate the color and luminance at chosen points on the
picture.

The scope's picture is already read back in the export color space.
Pinned readouts sample the same small area of that reduced picture as
the scope's pointer readout, including its selection weighting, rather
than starting a full-resolution GPU readback for every point after every
edit. Both pick the area's pixel nearest its mean, so a selected value
remains on the scope's trace. They are approximate; they are not a
3×3 average of full-resolution pixels.
R, G, B and L are shown as 0–255 levels and update as the edit changes.
L is the scope's Rec.709 luma of the encoded channels.

Points are held in source coordinates so they follow the picture through
zoom, pan, and geometry changes. They belong to the open photo only and
are not written into its edit or sidecar. In Develop, the picture's
right-click menu adds a readout; a readout's right-click menu removes
that readout or all of them, or switches all readouts between L only and
RGB and L. The display choice applies to new readouts and remains
in effect across photos for the current run. Multiple readouts can be
pinned at once. Dragging the card or crosshair moves the sampled
point; moves outside the picture leave the last valid point.

A tool's handles take the press over a readout: with Crop, a mask, or
Retouch up, a press where a handle and a readout's crosshair overlap
moves the handle. In the split view a readout cannot read the Original,
so it is hidden while it sits on that half, and none can be added or
dragged there.
