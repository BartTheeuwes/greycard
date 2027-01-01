# §1170. Light goes on before the tonemapper (2026-12-31)

2026-12-26. **What was wrong.** With Film on, a gradient at −1.35 EV
over a sky turned it a flat grey. The film spends the picture's own
Exposure, but a mask's Exposure went on in the finish, on the print. The
print holds a bright sky near paper white with little color left in it,
and a stop off paper white is grey. The same Exposure on the whole
picture gave a blue sky with its clouds.

A mask's Detail went on the print too, and there it was wrong outright.
Its bands, its haze, and the haze's airlight are measured on the scene,
so a mask's Dehaze took the scene's airlight off a print, and a pale sky
came out brighter. The picture's own Detail section has always run
before the film.

**The rule.** What stands for light goes on before the tonemapper,
whichever tonemapper it is. That is a mask's Exposure and white balance,
and a vignette in the scene; and a mask's Texture, Clarity, Structure,
Dehaze, and Sharpen, which work on the scene as the picture's own do. A
mask's Output sharpen is of the finished picture and stays after. Under
the per-channel curve, AgX, and a camera profile's curve it always held:
the finish puts them on before the curve. A film is a tonemapper too,
and it runs before the finish, so the rule broke there alone. A vignette
on the picture as shown is not light, and stays after.

**How.** `Edit::film_light` says what light a film takes besides the
scene's exposure: the masks that carry an Exposure, a white balance, or
a Detail, with nothing else of their looks, and the scene's vignette
with the geometry its frame is cut by. Where there is any, the stage
list has a `FilmLight` stage between the kept developed picture and the
film. `greycard_render::film_light::expose` does its arithmetic: the
finish's own Detail, mask weights, white matrix, and gain, in the
finish's order. The finish and the shader put no gain, no local white,
and no mask's Detail on a print. They still count the masks' exposure
where Shadows, Midtones, and Highlights read a region, as they count the
film's own stops (§1013).

The masks' bands are made on a thread beside the walk. The stage waits
for them, where the walk's end did. They then have no reader after the
film, so an export carries none through its crop and resize, and the
window puts none on the card.

The stage is on the CPU alone, so there is no second version to hold to
it. The film takes a picture in memory wherever it runs.

**What a mask reads.** The same weight has to come out before the film
and in the finish after it, or a mask's light and its tone sliders would
cover different places. So under a film a Luminance or Color mask reads
the scene from before the Detail section, where it read the print, and a
Refine edge is made at the film's stops. Such a mask now covers the same
place with Film on as off.

**Learned masks.** An export makes them before the film and hands the
same rasters to the finish. The reduced develop reads them from the
cache, and leaves the frame for later if one is missing. The window
makes masks after its picture: it prints with those it has, or with the
last one drawn, and reports what it went without
(`FillReport::film_waits`). It prints once more when that mask lands,
and the edit's pictures wait for that print.

**In the window.** A mask's light under a film now takes a print to
show, as Exposure does. Many tools can move it (the sliders, a shape's
handles, a brush, Opacity, the vignette, the crop under a vignette), so
none of them is asked. Each drawn frame compares the light shown with
the light last sent (`film_light_when_due`), and asks for one print at a
time. A crop being dragged waits until it is let go.

Another slider held at fit under a film, Exposure say, prints a picture
reduced to about the size it is shown at. The stage lights that one too,
with the masks and the vignette placed on the whole picture's pixels, as
the viewport places them. A mask's own slider is not reduced: its moves
take the quick print of the window's first round.

**What moves.** An edit with Film on and any of this renders
differently, and so does one whose mask over the print reads the
picture. `key::FILM_LIGHT` is in those edits' keys and no others, so no
other cached picture is made again.

**Measured.** On a frame of a river under a pale sky, a patch at the
top, sRGB levels, by the command line's export:

| | before | after |
| --- | --- | --- |
| Film, the mask at −1.35 | 134, 142, 144 | 158, 190, 209 |
| Film, Exposure at −1.35, no mask | 158, 189, 209 | 158, 189, 209 |
| Film, neither | 205, 217, 220 | the same picture |
| No film, the mask at −1.35 | 161, 188, 217 | the same picture |
| Film, Dehaze +50 in a mask over the whole frame | 224, 237, 239 | 194, 215, 221 |
| Film, the picture's own Dehaze at +50 | 194, 215, 221 | the same picture |

**Left.** The tone sliders, the picture's own and a mask's, still act on
the print, where §1013 put them. The stage copies the developed picture
at full size for each print, also while a drag prints small.

**Testing.** The render crate holds a mask's Exposure and white and the
vignette's stops to the picture's own under the per-channel curve, AgX,
and a stand-in film. The walk holds a whole-picture mask to the same
Exposure through a made film, on the CPU and the device. It also holds a
range mask to one picture in the window and an export, and has a learned
mask made once. The viewport's test holds the shader to the finish over
a print, with this light set and without. For Detail, the render crate
holds the picture lit here to the one the finish lights itself under a
curve. The walk holds each of the five sliders, in a mask over the whole
picture, to the picture's own through the film, on the CPU and the
device.
