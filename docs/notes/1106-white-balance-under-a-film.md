# §1106. White balance read under a film (2026-12-28)

**What was wrong.** With Film on, the picture the window draws is the
film's print. Auto white balance and the Neutral dropper took its pixels
for the scene's and undid the camera's gains on them. The film has its
own colors and curves, so the white came out wrong, and it moved at every
press, as each new white made another print. On a black and white film
every pixel is grey already, and both did next to nothing. Pick hue under
Defringe read the print too, though the pass runs before the film.

One raw, Auto pressed three times, its light at 5525 K with Film off:

| Film | First | Second | Third |
|---|---|---|---|
| Off | 5525 K | 5525 K | 5525 K |
| Portra 400 | 7040 K | 6385 K | 6199 K |
| Ektar 100 | 7303 K | 6712 K | 6508 K |
| Velvia 100 | 7999 K | 6914 K | 6474 K |
| Double-X | 12534 K | 12548 K | 12562 K |

**Auto reads the scene, which comes with the print.** `BeforeFilm` held a
histogram of a grid of the scene (§1093). It now keeps the grid as well,
the one the viewport reads with no film, about 512 points across and some
2 MB, beside the regions' plane. Nothing is developed again, and the
answer is the one with Film off.

**The droppers have Film off while they are out.** They want one place at
full size, which a small grid does not have. Sample film base and Pick
hue already develop the picture without what they must not read
(`edit_to_develop`), so Neutral and Pick hue have Film off the same way:
the click waits for that develop, the hint says that Film is off, and
putting the dropper down brings it back. The edit is not touched. With
Film off Neutral asks for no develop, as before.

**Cull drawn developed** put the dropper down and kept the frame on
screen as the dropper had it. It now develops it again, which mends the
same gap for Pick hue and Sample film base.

**Left.** A mask's white acts on the print, so its Neutral still reads
the print. The curve's, the mixer's, and the wheels' droppers act on it
too. A Color mask's dropper reads what the mask reads, the print.
