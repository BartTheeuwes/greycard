# Scopes and seeing color right

This chapter covers the tools that tell you what is really in the
picture: the histogram and scopes at the top of the panel, the
clipping warnings, soft proofing, and your monitor's profile. Read it
when you need to judge exposure or color by more than eye, or when
greycard's colors don't match another app.

## The histogram and the scopes

The scopes sit at the top of the right panel, under the file's name,
and stay there while the sections scroll. Pick one from the row under
it:

| Scope | Shows |
|---|---|
| **RGB** | the histogram: how many pixels at each level, dark at the left, bright at the right |
| **Wave** | a waveform: brightness up the scope against the picture's columns across it, so you can see where in the frame the bright and dark parts are |
| **Parade** | the same as Wave, with red, green and blue side by side |
| **Vector** | the colors on a wheel: grey in the middle, stronger color further out, with a line where skin tones fall and 75% saturation targets for the six Rec.709 hues (**R**, **Mg**, **B**, **Cy**, **G**, **Yl**); the **1× / 2×** button in the corner zooms in on the weaker colors, hiding the targets and leaving out colors too strong to fit |

The scope you pick is remembered. The histogram also shows behind the
curve in **CURVES**, on the Edit tab and in a mask.

In the Loupe on the **Camera JPEG**, the scopes read the picture on
screen, not a develop: the camera's JPEG, or a version's own picture
when you compare versions. In Compare they read the selected frame. The
pointer's readout, the clipping squares, and **Mask** are the
develop's, and are not there.

Point at the picture and the scope shows that spot. Its levels, 0 to
255, appear at the top of the scope: **R**, **G** and **B**, and **L**
for its brightness. On **RGB** a line runs through each one; on
**Wave** and **Parade** a dot per channel sits at the spot's place
across the frame; on **Vector** a ring shows where its color falls,
so you can rest the pointer on a cheek and see it against the skin
line. The readout is of a small area around the pointer as the
scopes see it, not of one pixel at 1:1.

With **Mask** on, a spot outside the mask is not counted on the
scope, so its marks show faded and its numbers dimmed: rest the
pointer on the background with a skin mask chosen to see where it
falls against the skin.

The scopes read the picture as it will be written, in the color space
set in the Export menu, not the camera's raw data. For Adobe RGB
they read the value on the sRGB curve, not the file's own gamma, so
the clipping ends are the same and the shadows read differently.

### Dragging the histogram

In Develop's Edit tab, drag left or right on the **RGB** histogram to
adjust the tone zone under the pointer. From left to right, the zones
are **Blacks**, **Shadows**, **Exposure**, **Highlights**, and
**Whites**. Hovering highlights the active zone and shows its name and
value at the bottom left. The matching slider in LIGHT updates live,
each drag records a single history step, and holding **Alt** (**Option**
on a Mac) shows the clipping preview for that zone. Hold **Shift**
while dragging to move the zone a tenth as far, like a slider.
Histogram dragging is inactive while LIGHT is off or a mask is selected.

### Pinned RGB readouts

Right-click the picture in Develop and choose **Add RGB readout** to
keep a spot's R, G, B and L levels on the picture. Add as many as you
need; they update as the edit changes. Drag a readout or its crosshair
to measure a new spot. Right-click either to switch all readouts
between **Show L only** and **Show RGB and L**, remove it, or remove
them all. The display choice also applies to new readouts and lasts
until you quit the app. A tool's handles come first where they overlap a readout, and in the
split view a readout hides while it is on the Original half. Readouts are temporary and go away when you
open another frame.

The values use the same small area of the scopes' reduced analysis
picture as the pointer readout, including **Mask** when it is on.
They are approximate, not measurements of individual full-resolution
pixels. They use the export color space and the same L (Rec.709 luma)
as the scopes, even when that color space is not Rec.709.

### The scopes for one mask

**Mask**, beside the scope choices, makes every scope count only
the pixels in the chosen mask. On a skin mask, **Vector** shows the
skin alone against the skin line; on a face mask, **Wave** shows the
face's level without the background over it.

It works on the **Masks** tab with a mask chosen that has a shape, and
is greyed otherwise. It is off each time greycard starts. While it is
on, the clipping lamps on the histogram follow the mask too. See
[Masks](masks.md).

## Clipping

On the **RGB** histogram, two small squares at the top corners light
when a channel somewhere in the picture reaches black (left) or white
(right).
Their color says which channels clip: red, green or blue for one,
yellow, magenta or cyan for two, white for all three.

Click a square to paint that end's clipping over the picture: blue
where it is black, red where a channel has reached white. Press **J**
to turn both on, or both off. The choice is remembered.

The left square can be lit with no blue over the picture: a channel
is at zero somewhere in a color that is not black, most often a
saturated one at the edge of the output space.

The lamps say what the exported file will clip after the tone curve,
not what the camera's sensor clipped. The painted warning always
covers the whole frame, even with **Mask** on.

### Per-channel clipping preview

Hold **Alt** (**Option** on a Mac) while dragging a tone slider,
**Dehaze**, or the RGB histogram to isolate clipped channels:

| Dragging | Background | Clipped pixels |
|---|---|---|
| **Exposure**, **Highlights**, **Whites** | black | channels at 255: white when all three clip; red, green, or blue for one channel; yellow, magenta, or cyan for two |
| **Shadows**, **Blacks**, **Dehaze** | white | channels at 0: black when all three clip; cyan, magenta, or yellow when red, green, or blue alone clips; blue, green, or red for two |

A colored pixel still has unclipped detail in at least one channel,
which is normal in saturated areas. Releasing Alt or the mouse button
restores the normal view.

## Focus peaking

Press **Shift+J** in Library's Loupe or in Develop, to paint the
sharpest parts of the picture green, and again to take the paint off.
What paints at a spot depends on the picture there and the zoom, not
on what else is in view, so it stays put as you pan: a frame sharp in
one place paints there, a frame sharp throughout paints most of
itself, and a frame with nothing sharp, grain and all, paints little
or nothing. It looks for crisp edges, so a sharp frame of very low
contrast, a soft-lit face, paints only its crispest details, its eyes
and hair. It is taken on the picture as shown, so at 1:1 it finds a
missed focus that Fit hides, and at 200% and above, with **Show actual
pixels at 200% and above** on, it paints along the edges of the sharp
parts' pixels. The choice is remembered.

## Soft proofing

A soft proof shows how the picture will look in a narrower color
space, or on a printer, before you export. Press **S**, or use the
switch on **SOFT PROOF**, near the end of the **Edit** tab.

- **sRGB**, **Display P3**, **Rec.2020**, **Adobe RGB** or **File**: the space to
  proof against. **File** takes an ICC profile, such as a printer's,
  through **Choose...**.
- **Perceptual** or **Relative**: how colors outside the profile are
  brought in. For sRGB, Display P3, Rec.2020 and Adobe RGB the two look the same;
  the choice matters for a printer profile.
- **Gamut warning** paints grey where a color falls outside the
  profile. It is off until you switch it on.

The profile and the intent are remembered; whether the proof is on is
not.

While the proof is on, a small badge in the top left corner of the
picture names it, as in "Proof: sRGB", with "· gamut" added when the
gamut warning is on. Click the badge, or press **S** again, to turn the
proof off. Culling never shows the badge: the camera's JPEG is not
proofed.

## Your monitor's profile

The **MONITOR** section, after SOFT PROOF, sets the profile greycard
uses to show colors on your screen. A line under it says what the
profile changes.

| Choice | Use it when |
|---|---|
| **System** | to use the profile your system has for the monitor the window is on; with several monitors, pick one below to hold it, or turn **Follow the window** back on |
| **sRGB** | your monitor is an ordinary sRGB screen |
| **Adobe RGB**, **Display P3** | your monitor is set to emulate that space in its own menu |
| **File** | you have an ICC profile for the monitor, from a calibrator or its maker; pick it with **Choose...** |

On Windows, **System** uses the profile set for the monitor in
Windows' Color Management. When HDR or Auto color management is on,
Windows converts the colors for the monitor itself, so greycard sends
sRGB and lists no profile for that monitor.

**Canvas** sets the color around the picture: black, one of three
greys, or white. **F** gives the fitted picture a mat of it on every
side.

The keys reach the same choice without the panel, in the Loupe,
Develop, Compare, and the lightbox: **Shift+L** steps to the next
shade, round from black to white; **Ctrl+B** turns the canvas white
to judge a picture meant for a white page or screen, and **Ctrl+B**
again brings back the shade you had; **Ctrl+Shift+B** does the same
with black. With no shade to go back to (white chosen in the panel,
say), the key goes to mid grey. All three can be moved in
**Settings › Keys**.

The monitor choice is remembered. It changes only what you see; an
export is never affected.

## How greycard handles light

You don't need this to edit, but it explains why the sliders behave
as they do.

greycard works on the light the camera recorded, not on screen
brightness. Every slider acts on that light, and only at the very end
does a display curve fit it to the screen. So:

- **Exposure** is a true stop: +1 doubles the light, in the shadows
  and the highlights alike.
- Bright parts keep their detail through the edit; they are rolled
  off gently by the display curve, not cut off at white early.
- Colors stay wide until the end, so a strong color edit doesn't hit
  a wall partway through.

The display curve is either **Per channel** (the default) or **AgX**;
the switch is at the foot of **LIGHT**. See [Develop](develop.md).

For the technically minded: the working space is linear Rec.2020.
