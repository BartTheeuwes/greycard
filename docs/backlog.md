# Backlog

What is not on the roadmap: requests nobody has agreed to yet, and
what landings and reviews left behind. Same form as `docs/roadmap.md`,
one line an item, by theme. A yes moves an item to the roadmap's
Planned; a no takes it off, with a word on its thread.

## Asked for, not decided

Requests nobody has agreed to yet. A line here is not a promise.

### Color, tone, and camera matching

- [ ] Canon CR2 in the camera match: the picture style and its adaptive
      settings read from a CR2's maker note, as from a CR3's (issue 855,
      2026-12-21)
- [ ] Camera match: why a fit's lightness falls at mid-grey at all (a
      Classic Neg set at DR100 refused at 0.0052 against the 0.005
      limit) when the current fit should fall by none; waits on more
      Classic Neg sets from testers (PR 715, 2026-12-18)
- [ ] Ricoh GR, the rest (§891): the monotones, Bleach Bypass, HDR
      Tone, and Cross Processing keep their settings in a layout we
      do not read; a Vivid and a Retro frame at the camera's
      defaults, to see every setting read 0 there, and what Retro's
      eighth setting is; the white balance shift's direction; a GR
      IV checked on files
- [ ] A recipe group for a Ricoh custom slot, as Fujifilm's (PR
      580): a tester's everyday look is Negative Film with five
      parameters moved, and fits no look of its own today (issue
      377). Shadow Correction Auto stays out of any fixed group
- [ ] AgX's primaries opened up (the inset's and outset's rotation and
      attenuation, as darktable's primaries tab has): a few named
      starting points first, sliders only if they earn them; a frame
      under hard blue or red LEDs as the test (discussion 319)
- [ ] The gamut stage can raise one channel of a color far outside
      the output space as the color darkens, under Whites or Exposure
      down, by 0.08 to 0.14 of full scale on the grids tried; the
      rail's share grows with headroom. Whites itself raises nothing
      (§759). Making the rail monotone moves every saturated light:
      the owner's call
- [ ] AgX's contrast and white as the feel track's controls (§231): the
      port ships Blender's slope over a range shortened to put white at
      the sensor's clip, about 19 percent more contrast per stop than
      Blender; a second construction keeps Blender's contrast per stop
      (`GREYCARD_AGX_SOFT`, no user control), and the user could not
      pick between them on 33 frames. Decide whether contrast, white
      and the inset's rotation (the reds' warmth, the lanterns) are
      sliders, a preset's, or fixed, by the track's rule. A Mac tester
      (2026-10-20) asks for the slope, the toe, the shoulder, the
      contrast, and the width exposed by hand; a pixls tester
      (2026-10-22) for the pivot and the toe and shoulder powers, as
      darktable's sigmoid has them
- [ ] OpenDRT (jedypod's open display transform) evaluated beside AgX
      as a second display transform, with its parameters, on the
      reference set; asked by the same tester
- [ ] The baseline per body, after §348: the anchor is the user's call
      (the Canons pooled by session gives the GFX 100S II 0.52, equal
      weights 0.59, the R6 Mark II alone leaves it at 0.8, the camera
      JPEG itself takes every body down a quarter to half a stop:
      R5 0.76, R5 Mark II 0.54, R6 0.51, R6 Mark II 0.33, GFX 0.22,
      Z 6 III 0.66); the R6 Mark III and Z 6 III sit past the line by
      frame and want more sessions, the Z 6 III its High Efficiency
      raws; the two anchors read 0.21 apart by session, which §143
      also says, and whether the R6 Mark II's 0.8 is right is
      Lightroom's to say from history pairs of that body; Adobe's
      `BaselineExposure` from a DNG per body as the second yardstick;
      the fitted looks' own brightness (the GFX's 0.16 most); the
      import's offset on unedited frames (now 0.62 stops apart, §342)
- [ ] Idea: AI color grade matching to a reference
- [ ] Fit this camera's look offered from the Library view too, using
      the default display curve when no photo is open (discussion 89,
      2026-12-16)
- [ ] A tick all and an untick all in Fit this camera's look's list of
      groups (issue 706)
- [ ] A soft shoulder when Exposure is raised on a JPEG, PNG, or TIFF,
      which clips at white today (§152); an unedited file stays as it is
      (discussion 926)
- [ ] Light's Auto on a TIFF, JPEG, PNG, or JPEG XL, greyed today on
      anything but a raw; its aim would need tuning for a picture
      already rendered (issue 421)
- [ ] Fit this camera's look says why it scans: it learns a look from
      your raws and their JPEGs, once, and the look is then in LOOK's
      list (issue 941)
- [ ] Uniformity in Point color: the hue, saturation, and luminance in
      the range each pulled toward the picked color by its own amount,
      the skin's texture and shading kept, inside a Skin or Facial skin
      mask too, as Capture One's skin tone tool (discussion 1100)
- [ ] More Fujifilm bodies measured for a white balance shift in the
      raw's gains: the X-Processor 4 bodies and the rest of X-Processor
      5; the X-Pro1 and X-Pro2 do not carry it (PR 959)
- [ ] A white balance shift on black and white camera JPEGs: plain Acros
      barely changes and Acros + R does (GFX 50R), so a shifted one
      keeps its own group; the Ye and G filters and Monochrome are
      untested (PR 959)
- [ ] Camera Landscape on a Canon 60D gives a blue fringe that no
      other profile does and Defringe does not change; measure on the
      reporter's raw (issue 1072, 2026-12-28)
- [ ] White balance's Tint shown and typed as -50 to +50, Duv times
      1000, in the panel, the masks, and the history; saved edits keep
      Duv (issue 1121, 2026-12-28)
- [ ] A color chart found in the photo by itself, outlined with corners
      to drag, and the correction carried to other photos of the same
      light; after the profile from a chart shot (issue 1141)
- [ ] One white balance menu in place of the As shot switch, showing the
      white in force (As shot, a preset, Film reference, or Custom);
      cyberspeck offers to build it, Alan's to look at first (issue
      1078)
- [ ] The Color Grading wheels and the vectorscope sit a quarter turn
      apart (red at the right of the wheels, near the top of the scope):
      whether to turn the wheels to the scope, the scope to the wheels,
      or leave both, is not decided; the owner is used to the wheels as
      they are, as Lightroom's are (issue 1109)
- [ ] The sliders fitted to one photo's own camera JPEG, embedded or
      beside the raw, from the Look section, with no look file made
      (issue 1227, 2026-12-30)

### Raw development: cameras, lenses, and image quality

- [ ] A Panasonic RW2 opens at the aspect chosen in the camera, through
      the camera frame Olympus fills (§681; issue 845); waits on a
      sample at a non-3:2 aspect
- [ ] A staggered mosaic (a Fuji S100FS's 4x2 RGBGBGRG, as a RAF
      or a converted DNG) developed: a demosaic for the staggered
      grid, and the file's `DefaultScale` read. It is refused today
      (§912, issue 556)
- [ ] A DNG's or a camera's `DefaultScale` applied: a picture size
      apart from the mosaic's through the engine, and a resample
      after the warp. A Nikon D1X and a Kodak DC120 develop stretched
      without it (§912)
- [ ] A denoiser for a linear (demosaiced) DNG: the learned one on
      RGB, or the profiled one measuring the file's own noise as the
      roadmap's JPEG and TIFF line does (issue 674)
- [ ] Monochrome sensors supported whole: the color tools out of the
      way on a monochrome file, a greyscale export with a grey
      profile, the DNG's vignette opcodes on one plane;
      a fork's pieces welcome as pull requests (discussion 207). A
      body converted to monochrome still says Bayer in its raw and
      opens magenta, until it is made a DNG outside (discussion 59,
      2026-12-07)
- [ ] Lens cast calibration from a reference frame, as Capture One's
      LCC and Lightroom's flat-field have it: a shot of a diffuser at
      the same lens, aperture, and shift takes the color cast and
      the falloff out of the frames paired with it, or the cast
      alone; for a view camera's movements, which no lens profile
      knows (issue 462)
- [ ] A mix with the original for the profiled denoise, as the
      learned one's Luma and Chroma: weighed against a lower
      Strength, which keeps edges better at the same grain
- [ ] A fringe wider than Defringe's Radius 5 reaches, as one tester's
      lens makes on a single frame and its merge alike (issue 355)
- [ ] A setting for which lens source From the file prefers, lensfun
      or an LCP (issue 386)
- [ ] The Library's Lens filter and `lens:` matching a lens set by
      hand in the edit, marked apart from the recorded one (issue
      604)
- [ ] PEF past the K-1 and K-3 Mark III: an older body, and a Pentax
      camera style reader (issue 197)
- [ ] A learned denoiser's answer the same fresh and from its disk
      cache: the cache's 16-bit store rounds it, so a first develop
      and a later one differ by up to 6 levels of 255 in the shadows;
      the fresh answer through the same rounding, or floats in the
      cache. Changes one path's pixels: the owner's call (§761's
      timing, 2026-11-28)
- [ ] The camera's own vignetting correction is about half of
      lensfun's on the R6 II with the RF 50mm f/1.2: measured against
      the embedded JPEG by the camera match trial
      (`docs/camera-match.md`). Decide whether the profile, a
      strength, or the maker's own table (on the roadmap) is the
      answer. A tester asks for the strength, 0 to 100, in place of
      the switch (issue 222)
- [ ] Raws rawler decodes that the library does not list: MRW, NRW,
      KDC, DCR, ERF, MEF, MOS, and IIQ; each wants a sample first
      (issue 637, whose CRW is taken)
- [ ] The original Olympus E-M5's ORFs refused with "Couldn't find a
      decoder for make OLYMPUS" in a tester's log; wants a sample
      (pixls 61420, 2026-12-10)
- [ ] A Lightroom preset's Color noise reduction brought across, onto a
      color strength of the profiled denoise once it has one (issue 420)
- [ ] A raw that records no as-shot white balance, such as a Canon G3's
      CRW shot on Auto, opened at 5500 K when the flash fired and at a
      grey-world average otherwise, not refused (PR 1158); the flash
      flag read upstream in rawler's CRW decoder, then our pin bumped
      (issue 937)
- [ ] The infrared channel of a four-channel film scan kept, not dropped
      at the read, and used to find dust on dye films (research,
      2026-12-23)
- [ ] A TIFF scan gets no denoise of any kind; grain wants our wavelets
      in density with thresholds from the frame's own grain (research,
      2026-12-23)
- [ ] The Fujifilm X-T6: its sensor has white photosites, so it needs
      a pattern the decoder can name, a demosaic for it, and color from
      a white channel, not only a camera entry in rawler; the learned
      denoise will not fit it either; one sample in hand, its 6x6
      layout and black levels differ from the X-T5's (discussion 988)
- [ ] A preset able to carry the learned denoiser's tier alone, a part
      of its own under Noise in the save menu, unchecked at first; the
      blend stays each frame's own (issue 909)
- [ ] The file's own lens name kept over rawler's table name for the
      other makers it renames (Canon, Nikon, Panasonic, Olympus, Pentax,
      and Samsung), as PR 1065 does for Sony; first find a lens that
      misses its lensfun entry for it (issue 975)
- [ ] A DNG made by Adobe's converter from a Panasonic S5 raw is said to
      show a straight line curved, where the RW2 shows it straight, and
      straight again with the file's warp switched off in the reporter's
      fork: either the warp is applied wrongly or the converter already
      straightened the samples (emails, 2026-12-27 and 2026-12-28);
      waits on the file
- [ ] A DNG's forward matrices left unused while its ProfileHueSatMap is
      not read, so an Adobe-converted DNG is not faded: the pair is
      meant for the tables after it, and we apply the matrices without
      them (issue 1229, 2026-12-30; read from the code, no sample yet);
      the way picked is to read the map for these DNGs too, after PR
      1245, not to drop the matrices
- [ ] The Panasonic FZ1000 II under its North American name,
      DC-FZ1000M2: a second name for DC-FZ10002 in rawler's camera list,
      sent upstream (issue 1244)
- [ ] An iPhone's or iPad's Adobe lens profiles listed for a body
      lensfun lacks, matched by the lens name, which starts with the
      body's model, as the profile's own model says only "iPhone"
      (discussion 1172)
- [ ] An Adobe lens profile's AlternateLensNames read, and matched to
      the lens name in the file (discussion 1172)
- [ ] An Adobe lens profile applied by itself to a raw that lensfun does
      not know and that carries no correction of its own (discussion
      1172)
- [ ] A DNG's DefaultScale read, so a frame desqueezed by another app
      starts with its desqueeze (§1130; a tester's three S5 II X files
      by email, 2026-12-30; being built)
- [ ] A regular pattern in blue areas of an X-Trans raw under Black &
      White's Red filter, with every demosaic but mimizan (issue 1258)
- [ ] Hasselblad CFV 50c: our rawler pin has no entry for it; upstream,
      with a 3FR and an FFF from an owner (issue 1300, 2027-01-01)

### Masks, fill, and models

- [ ] Brush shapes beside the round one, an oval and a rectangle, for
      quick redaction (issue 875)
- [ ] Show mask as the mask itself in black and white, white where it
      acts, chosen beside the red, for judging an edge (issue 734)
- [ ] Adding to and taking from an AI mask made obvious: a mask holds
      shapes with Add and Subtract, so a brush stroke can add to a Sky
      mask or cut from it, and an experienced tester could not find
      the way; the Masks tab wants the next shape's entry under the
      mask it joins, with the mode in view. Asked 2026-10-18
- [ ] A picture extended past its edge by the fill: something cut off at
      the frame's edge made up from what is beside it. The crop can
      reach past the edge since §844, and the corners it leaves empty
      are filled since §1054. The rest rests on a model that can make
      content with picture on one side only, which the removal model was
      not trained for; made at the raw's own resolution and noise or it
      shows (2026-11-14)
- [ ] AI upscaling
- [ ] Maybe: a Fill painted but not generated kept in the sidecar, as
      a row in the list marked not made, so its strokes survive a quit;
      build it if strokes lost at quit are missed
- [ ] A Feather on the learned masks, beside Refine edge (a pixls
      tester, 2026-11-22)
- [ ] A mask's Detail with its own sharpen radius and threshold, and a
      denoise in a mask (a pixls tester, 2026-11-22)
- [ ] A fill from the near surround only, so a logo on a red button
      does not take the blue round it, and a repeated object is not
      drawn again (issue 54, 2026-10-29)
- [ ] A smaller remove brush, and a selection redrawn rather than
      started over (issue 54, 2026-10-29)
- [ ] A mark when a remove's region is filled below full resolution
      (issue 54, 2026-10-29)
- [ ] Subject's edge through hair under an extreme correction: the
      matte is made on a 1024 square and brought up to the frame, so
      wisps and locks come out as a soft band with a light fringe
      against a background pushed near black. A second pass at full
      resolution was tried and is worse, about 20% more error;
      HR-matting is a possible teacher for a small edge model, waiting
      on the blind page (discussion 51, 2026-10-29; research,
      2026-12-23)
- [ ] Luminance, hue, and chroma ranges in one mask shape with a curve
      for each, and chroma as a range rather than a floor, as ART's
      parametric mask; today it is a Luminance and a Color shape under
      Intersect (discussion 59, 2026-10-30)
- [ ] Drawn shapes as masks: a polygon and a curved path with a
      feathered edge, inverted and combined like the rest
      (discussion 59, 2026-11-01)
- [ ] A mask's edge tools beside Feather and Refine edge: grow and
      contract by a radius, a blur, and the holes filled, each on a
      shape and on the whole mask (discussion 59, 2026-11-04)
- [ ] Style brushes, as Capture One has them: a named brush chosen,
      and the first stroke makes a mask of that name with its
      sliders and the brush's size, feather, and flow set; some
      built in, the user's own saved, each on a key if wanted. A
      preset carries a mask today only with its strokes painted
      (issue 458)
- [ ] A large generative fill beside film grain: scaled into the
      1024 window and back, it comes out softer than the scan around
      it (discussion 59, 2026-11-23)
- [ ] A Remove for each downloaded model in Settings, Models, to free
      its space (issue 378)
- [ ] A Cancel for a model download under way, which today cannot be
      stopped once started (issue 378)
- [ ] A toggle that keeps every shape's handles and the repairs' pins
      off the picture until turned back on; Esc hides the chosen
      Linear or Radial's for now (an email, 2026-12-13)
- [ ] A key held to turn the brush to Erase, with a minus on the cursor,
      back to Add on release (discussion 59, 2026-12-07)
- [ ] A second Object shape joined by Subtract or Intersect while an
      Object is the chosen shape: the Object button turns to Pick and
      adds clicks to it, so a mask of one Object can never take a second
      (Facebook, 2026-12-17)
- [ ] A mask that covers the whole frame from the start, with a key for
      it, in place of brushing the frame in (pixls, 2026-12-18)
- [ ] A mask's Opacity set from the masks list, without opening the mask
      (pixls, 2026-12-18)
- [ ] An Object shape pasted or synced finds the thing it picked on
      the other frame, rather than the same spots (issue 770)
- [ ] A preset applied to a mask: the sliders a mask has taken from it,
      faded by the mask's Opacity (issue 873)
- [ ] A mosaic and a solid color in a mask, to hide faces found by the
      Parts mask, with a square brush for the rest (issue 875)
- [ ] A Luminance shape's Low and High as one two-handle range slider,
      as Depth's Near and Far are, the part the mask takes filled
      between them and its fades visible (issue 885, §975)
- [ ] A mask over a sky's edge changes only the sky's share of each
      pixel, by the sky color nearby: in the pilot this did more than a
      truer matte, which alone made the picture no better. It helps
      today's matte when darkening and hurts it when lifting (research,
      2026-12-23)
- [ ] Whether a fill model chosen on a selected patch also sets the
      default for the next Fill, as it does now: one Best on a Mac
      makes every later Fill a minute long (§429)
- [ ] The People and Subject masks on a 4 GB card, which run on the CPU
      today since they need 4.4 and 5.9 GiB: a smaller or further
      quantized model, or part of it on the card; a tester with a GTX
      1650 offers to try builds (issue 1000)
- [ ] An existing mask used as a shape in another, added, subtracted, or
      intersected, without making it again (issue 1007)
- [ ] One switch that turns off all generative AI, and the AI denoise
      with it, for photojournalists (asked 2026-12-19)
- [ ] The mask types as equal tiles, icon over label, in three groups
      (Draw, Detect, Range) with Fill frame below and a button for
      Quick Brush; hidden labels matter less, since after PR 1105 the
      tiles show only on a photo with no masks (issue 1119,
      2026-12-28)
- [ ] Facial skin, then Eyes and Eyebrows, looked for on each face up
      close as Iris and Lips are, so a group photo's faces leave out
      eyes, brows, and lips (issue 1143)
- [ ] AI masks found on one neutral picture whatever the edit,
      brightened when it is dark, white balance as shot, no curves or
      look, so an edit does not change them; measured first, People on
      dark photos to begin with (discussion 1153)
- [ ] Find AI masks for the selected photos when asked, a mark on photos
      whose masks are missing or out of date, and later a setting to
      find them only then and a choice at export (issue 1152)
- [ ] A brush that stops at the picture's edges, an option on the mask
      brush: a stroke covers only what is like the spot under its
      center, so a branch or a beak is painted without spilling over
      (issue 1165)
- [ ] People: 'neck', 'beard', 'mustache', and 'headwear' added to the
      hosted phrase table, without a download of the whole model again;
      then Facial skin ending at the jaw, and Beard, Body skin, and Hat
      as masks (issue 1240)
- [ ] People's menu regrouped as Skin, Head, and Clothing, with clearer
      names, after Alan's look (issue 1240)
- [ ] Object's pick in Retouch: click a thing, such as an overhead wire,
      and Fill removes it; check first that Object finds a thin wire
      (issue 1237, 2026-12-31)
- [ ] A mask brush smaller than 0.2% of the width, for hairs and
      feathers; check first how finely a mask holds so thin a stroke
      (issue 1272)
- [ ] An option for a brush to keep its size on screen, so it gets finer
      on the photo as you zoom in (issue 1272)
- [ ] Black & White in a mask, with the same color weights and filters
      as in Edit, so a color subject stands on a monochrome background
      (issue 1270; yes 2026-12-31)
- [ ] Fill refused for lack of memory offers Patch in its place (issue
      1237)

### Develop tools and film

- [ ] The presets applied to a frame listed in order, each with a switch
      that takes it off and leaves the others and the frame's own
      changes, the last applied winning (issue 893)
- [ ] Reset in Color grading with one wheel enlarged clears that wheel
      alone, as Lightroom's does (issue 840)
- [ ] All of the film data in the installer, so the Film tab needs no
      download: we would then redistribute it, license and credit with it
- [ ] Toning for a black and white print (§955): selenium, sepia, a
      cold or warm paper base, added after the print's color is dropped
- [ ] A black and white paper of our own with a grade, 0 to 5, as a
      variable-contrast paper: the film data's download holds a
      Multigrade paper to start from; not rechecked (§1042)
- [ ] A negative scanned and turned, with no paper, as slides are
      scanned (§953): a black and white one turns neutral; a color
      one wants each layer's slope balanced, as a lab scanner does
- [ ] Dodge and burn in the print's light: a mask changes the
      enlarger's exposure before the paper's curve, so highlights roll
      off as a burned print's do
- [ ] A film look fitted to a reference scan, as the camera match fits
      a camera's picture: exposure, filtration, and paper
- [ ] Push and pull: development changes contrast and grain together;
      ours to model if the data has no curves for it
- [ ] More filters on the lens (§955): the green and blue filters'
      far-red leak; warming, cooling, and conversion filters act as
      white balance does, since the white is adapted to the film's
      light. The tungsten stocks (Vision3 200T, 500T) are in the data
      and not offered: their light's spectrum is missing
- [ ] What the film's model has that the edit does not offer: the
      enlarger's own yellow and magenta, a preflash, the print curve's
      contrast, diffusion on the lens and the enlarger, the push
      profiles' development for black and white
- [ ] Preflash and fog: a small even exposure before the picture, as
      expired film or a flashed print
- [ ] Other film and paper profiles brought in by the user
- [ ] A Reset that keeps the crop, straighten, and other geometry,
      as Capture One's Reset Except Composition (issue 667)
- [ ] The mixer's Luminance sliders read from the wide mean too
      (§802): built on the issue's branch, halves their mottling on
      skin, moves a color edit by up to 19 levels at fine colored
      detail; the owner's call
- [ ] Bezier handles on a curve's points, so a point's reach along
      the curve can be set
- [ ] The perspective guide's two lines kept on the picture with
      ends to drag, the correction following them, until Done: a
      line a little off is nudged, not drawn again (issue 307)
- [ ] The vibrance protection's skin window (§60, 55 degrees plus or
      minus 15) against the 10 to 59 degrees a pale face measured
      (§158): widen it or not; a change to existing edits
- [ ] A dynamic contrast: one slider over Texture, Clarity, and
      Structure, each band's gain eased back where that band is already
      strong, so a flat area gains depth and a busy one is not crunched
      (discussion 95; Nik's Dynamic Contrast is the reference)
- [ ] The Overlay vignette's tonal control (shadows only) and a lift
      of the middle to go with it (§721, discussion 170)
- [ ] A vignette's Amount is never reached in the frame at a high
      Feather: at Midpoint 0.5 and Feather 1.0 the corners get half
      of it and the edges' middles a tenth. Decide whether the corner
      should always get the full Amount; that changes existing edits
      (discussion 170)
- [ ] The pinned RGB readouts (§994) in a unit the user picks (percent,
      8-bit sRGB, Lab), with the sample size settable, the pointer's
      readout too, as RawTherapee's lockable color picker has them
      (issues 277, 353)
- [ ] On a pinned RGB readout (§994), how many stops the spot sits from
      18% grey, and its R−G and B−G, with a loupe while it is placed;
      the sample size is the line above on the readouts' unit (an email,
      2026-12-24)
- [ ] A grey card set in one click: the white balance that makes the
      spot neutral and the Exposure that brings it to middle grey, as
      one step in the history; whether that is 118 in an sRGB file or
      where the display curve shows middle grey, about 148: the asker
      expects 118, with 148 or an offset as an option, and found that
      where the sample sits on the card matters, which several points
      with their R−G, B−G, and stops made plain (emails, 2026-12-24
      and 2026-12-28)
- [ ] A scale beside the perspective sliders to bring back what was
      pushed out, as darktable has, and the empty corners of a crop
      past the edge kept transparent for a pixel editor (§844;
      discussion 149, 2026-11-14)
- [ ] The crop's numbers shown so one can be typed (discussion 59,
      2026-11-12; issue 221). And what §782 left: a frame whose crop
      was not laid named in the status line, which waits on its words
- [ ] Film grain reduced, not removed, on a camera-scanned negative:
      a tool of its own beside the denoise, made for grain's
      clumps and how they vary with density, at 46 MP and prints a
      meter wide and up (pixls 61420)
- [ ] Red-eye correction (issue 175): click an eye, or the eyes found
      by the Parts mask, and the red pupil goes dark and neutral
- [ ] A plain blur: a Gaussian blur slider in a mask and in Develop,
      for softening a background by hand (a tester, email)
- [ ] Light leaks: warm light spilled in from an edge, its place,
      color, and strength chosen, made in the program and not from
      scanned overlays
- [ ] Film burn: the overexposed, color-shifted end of a roll across
      part of the frame
- [ ] Borders: a film rebate or a rough edge around the export, the
      picture scaled inside it or the canvas grown (a plain one is in,
      §314); and the typeface of the export's text chosen (issue 222)
- [ ] The effects (§874) each in a mask as Grain is (§752), and
      Light leaks and Film burn in the EFFECTS section when built
- [ ] SHARPEN's Radius past 2, to 3 (discussion 194)
- [ ] A crop held to a longest side in pixels, to judge what
      resolution a tight crop leaves, as RawTherapee has (discussion
      194)
- [ ] Saturation in the shadows or the highlights alone, with the
      hue held (pixls, 2026-10-24)
- [ ] The parametric curve's three dividers show where they sit as
      numbers and take a typed value, beside the drag on the graph
      (2026-11-14)
- [ ] A color negative's curve per film stock, now that Negative
      inverts one (§937): PRs 314 and 315 hold a first try (pixls,
      2026-10-28; reddit, 2026-10-31; issue 244)
- [ ] A pivot for Contrast, so it turns about a chosen grey rather
      than the middle (issue 56, 2026-10-30)
- [ ] Dust and scratches on a film scan found and healed in one go,
      each spot listed so a wrong one can be removed or redrawn; the
      camera-scanning workflow alongside digital raws (reddit,
      2026-10-31; pixls 61420)
- [ ] A luminance curve beside the channels', bending the tone and
      leaving the color; kin to the master curve on a norm
      (discussion 59, 2026-11-09). Asked for again as the stand-in
      for darktable's tone equalizer, with more bands than Light's
      three (reddit, 2026-11-23); a per-band equalizer preferred to
      the curve (discussion 59, 2026-11-30)
- [ ] A color harmonizer: hues pulled toward a chosen harmony, as
      darktable's (discussion 147, 2026-11-28)
- [ ] The default for new edits, past the one preset of §1046: a
      default preset per camera (stage 2), and a section's switch
      carried by a preset without its sliders (stage 3) (discussion
      89, 2026-11-10)
- [ ] Dehaze on luminance alone, or a blend between that and the
      color one, so the haze's blue shift is dialed in (discussion 59,
      2026-11-10)
- [ ] A saturation that darkens a color as it deepens it, as
      darktable's does, beside ours, which moves chroma alone; it
      wants a name (pixls, 2026-11-24)
- [ ] The white balance picker past the sliders' 2000 to 12000 K, as
      Capture One's goes, for a strong cast: the engine holds no
      limit, the panel's sliders do, so a temperature kept outside
      their range and a rule for what a touch of the slider then
      does (issue 461)
- [ ] The preset import's file picker opened where it last was, not
      in the home folder each time (issue 222)
- [ ] Detail by scale, as RawTherapee's Wavelet Levels and ART's
      Local Contrast curve have it: contrast per detail size past
      Texture, Clarity, and Structure's three fixed bands
      (discussions 45 and 161)
- [ ] A relative sync: the change, not the value, applied across the
      selected frames (issue 106)
- [ ] A strength for a preset, 0 to 100, taking each slider it carries
      part way from the frame's value (issue 222)
- [ ] While cropping at Free, the crop's current ratio shown and the
      nearest common one named, and more named ratios in the Aspect
      list, such as the golden ratio (discussion 588)
- [ ] Every Heal and Clone spot shown on the picture at once, by an
      eye toggle, to find one among twenty without clicking down the
      list (discussion 385, 2026-12-07)
- [ ] Retouching in greycard itself, frequency separation and skin
      retouching among it (issue 346); far out, Edit in covers it
      meanwhile
- [ ] A Heal or Clone chosen by clicking it on the picture, perhaps with
      a held key, so a long repair list need not be scrolled (discussion
      385, 2026-12-16)
- [ ] A repair deleted by a right-click on it on the picture, and the
      Retouch tools kept in view while a long repair list scrolls
      (discussion 385, 2026-12-18)
- [ ] Light's Auto and the white balance's Auto run on every selected
      frame, each from its own picture (issue 699)
- [ ] A raw's Temperature slider spaced in mired, not kelvin, so a step
      looks alike at any light; today it is linear from 2000 to 12000 K
      (issue 719)
- [ ] The Sync menu opening on the last sync's checks, kept across
      restarts, and named sets of checks to pick from; today it opens on
      the defaults and only a paste or a middle click takes the last
      ones, for the session (issue 726)
- [ ] A Heal's or Clone's source judged by what is inside it too, not
      only its surroundings, so a strand of hair is not copied onto
      skin (issue 861)
- [ ] Favorite film stocks in FILM, and saved pairs of film stock and
      paper, with groups or labels of the user's own, and a preview of
      a stock on hover in its menu (asked 2026-12-21).
- [ ] A film reference white balance beside As shot, so the film's own
      daylight balance sets the white (issues 255 and 1078)
- [ ] One scratch clicked and traced along its line, before finding them
      all; dust found in density ahead of the Negative stage, small
      spots healed there (research, 2026-12-23)
- [ ] A curve's selected point moved by the arrow keys, by 1 or by 5
      with Shift, and Tab and Shift+Tab to the next and the last point,
      as Capture One has it (issue 979)
- [ ] The film's grain moves the mean light: at 200% it lifts the tone
      by up to 4.5 8-bit steps, and on Portra 400, VISION3 50D, and
      Velvia 50 the mean swings about once a stop. Find whether the port
      or the profiles cause the swing, then keep the mean (PR 995)
- [ ] How much the RGB point curve's contrast moves saturation, as a
      control beside the curve, from color left alone to today's per
      channel; kin to the luminance curve (discussion 1062)
- [ ] While the curve's dropper is over the picture, a mark on the curve
      shows where that tone sits, before the click (discussion 1062)
- [ ] Flip over a selection: film scanned emulsion side out comes in
      mirrored a roll at a time, and today Flip is one frame at a time,
      since a sync never carries it (Reddit, 2026-12-28)
- [ ] Film on JPEGs, TIFFs, and other non-raw pictures, as spektrafilm's
      video plugins allow (issue 1093)
- [ ] The Color Grading and Tint wheels turned about 80 degrees
      counterclockwise, so a color sits about where the vectorscope
      shows it; the drawing and the drag only, saved hues stay (issue
      1109)
- [ ] The brush Size sliders (Heal, Clone, and the mask brushes)
      logarithmic, so small sizes get more of the travel (issue 54,
      2026-12-28)
- [ ] Sensor dust found and shown as circles on the picture, a
      Sensitivity slider choosing how many, then healed in one history
      step; the detection first, then the interface (issue 1178,
      2026-12-30; yzukerman builds it)
- [ ] Ctrl+Z taking back a preset, paste, or sync on every frame it went
      to, whole or not at all (issue 1251)
- [ ] The Film stock and Paper menus stepped with the arrow keys or the
      wheel without opening them, the panel's own scroll left alone
      (issue 1260)
- [ ] An Auto in PERSPECTIVE that corrects the uprights alone, with an
      action of its own for a key (issue 535)
- [ ] A Whole sensor entry in the crop's Aspect list, on photos that
      open at the camera's ratio only (issue 1271)
- [ ] A right-click inside the crop opens the Aspect list at the
      pointer, the photo's menu staying outside it (issue 1286)
- [ ] Ratios starred in the crop's Aspect list, kept at its top, with a
      key that steps through them (issue 1286)
- [ ] A chosen repair's size and feather changed by dragging on the
      picture, without the sliders (issue 1287)

### Library, sidecars, culling, and search

- [ ] A count while Add in place reads its folder, and files done of the
      total on a root's index row in Jobs (issue 744)
- [ ] Say so when a sync program's conflict copy of a sidecar sits
      beside a frame, since the edit may be in it (issue 714)
- [ ] A re-walk skips a folder whose own time has not changed, where the
      file system keeps it; about five round trips a file today (issue
      389, §950)
- [ ] Compare on Developed at 1:1 from the raw's own develop, where
      every tile shows the camera JPEG today, for checking focus on
      bursts (issues 643, 654, and 933)
- [ ] Hierarchical keywords, the rest (issue 505): parents that only
      organize, left out of exports (Lightroom's ~); aliases written
      with a keyword; a grid of the recently applied; a rename
      carried to every file and its sidecar, on a prompt
- [ ] digiKam's pick labels (accepted, pending, rejected) read as
      flags, and its color labels and keyword tree
      (`digiKam:TagsList`, `lr:hierarchicalSubject`) read and
      written back, exports included (issue 610)
- [ ] A version's tile captioned with the photo's name beside the
      version's own, so it can be told apart in a collection
      (discussion 599)
- [ ] A Lightroom import stopped while it writes, and the index pass
      after it, from the window: today the stop is read during the
      look and once before the write, and Cancel does nothing after.
      Each frame is whole on its own, and a second import leaves
      finished frames alone; needs words (Facebook, 2026-12-13; §1040;
      PR 578's review)
- [ ] Edits kept outside the photo folder, in a store of our own,
      for a shoot folder never written to (issue 605)
- [ ] An edit not saved kept in a journal of our own across a quit;
      today it is lost with a line in the log (issue 605)
- [ ] A reset of everything on a frame, its history, snapshots,
      versions, export records, and rating, behind a confirmation;
      today that takes deleting the sidecar (issue 603)
- [ ] Keywords, title, and caption read from a JPEG's or TIFF's older
      IPTC block and from an XMP packet split across segments, where
      only the one packet is read (§868); and IPTC keywords written on
      export for the programs that read nothing else (issue 382,
      2026-12-11)
- [ ] A count on a root's row while it is walked, which needs words
      (issue 552, §860)
- [ ] A filter term for a version's name, `version:` for contains and
      `version=` for the exact name, in the bar, a smart collection,
      and `greycard library list` (issue 549)
- [ ] Frames renamed on disk from the Library, their sidecars with
      them, by the import's name tokens with a preview (pixls,
      2026-12-08; issue 711; discussion 59)
- [ ] Filter chips for edited and unedited frames, and for frames with
      and without keywords (pixls, 2026-12-08)
- [ ] A frame renamed on one side of a backup pair keeps its old name
      in the destination's stack copy (§511): a stack's revision
      without file names, or Back up renaming the destination's file;
      the user's call
- [ ] A map: the frames' EXIF GPS on tiles, a click to select them,
      and a position given to a frame by hand (copying one from
      another frame is in, §969). Low priority; asked again 2026-10-19
      (issue 30)
- [ ] A slideshow of the grid's frames with a plain cross-fade (a
      tester, email)
- [ ] A click that zooms to 1:1 in Cull's loupe and compare, as it
      does in Develop (asked by a tester); in compare a click chooses
      the frame today, so the zoom needs a gesture of its own there
- [ ] The sidecar written at the oldest schema that holds the edit,
      so an older build reads a newer build's file until a field it
      lacks is used; today a newer version is refused outright
      (migration.rs). Each migration step carries the release it can
      be removed in, checked by a test (an outside review, 2026-11-02)
- [ ] A sidecar's kept copies shown and opened in the window; today
      the cap of four removes the oldest with no word (an outside
      review, 2026-11-28)
- [ ] The process stamp decided before 1.0: any slider move stamps
      the current process on a state, against "until its owner
      updates it", and a stamp once written stays (an outside review,
      2026-11-28)
- [ ] What a tile says under its picture chosen by the user: the
      size in pixels, shutter, aperture, ISO, lens, as Lightroom's
      grid view options have them (pixls, 2026-11-29)
- [ ] A setting to show our own develop in the grid for a frame not
      yet edited, in place of the camera's JPEG (discussion 385)
- [ ] The grid's Exported mark telling a stale export from a current
      one, or a filter for it, now that a record knows (§817)
- [ ] The library and the caches placed where the user says, off the
      system drive (discussion 51, 2026-10-29; the folders open from
      Settings since §484)
- [ ] Low: a window listing all of a file's metadata, the maker notes'
      named values among it; read-only first, the editable fields after
      (2026-11-15)
- [ ] The IPTC fields kept per frame in the sidecar and written into
      exports, GPS with them (issue 106, 2026-11-09; the author and
      the copyright for every export are §652 and §658). The fields
      asked for and not yet in (the caption and the location are, and
      the creator, rights, usage terms, and contact since §1096):
      headline (the creator's address since §1142); and by a second
      tester the model's name and age, and the model and property
      releases (2026-11-15). Open: the whole IPTC Photo Metadata
      Standard, or a chosen set
- [ ] The camera's rating taken again on request, for frames that
      already have a sidecar: one action over a selection, which a
      photographer who rates in camera after a first look asked for
      (issue 276, 2026-11-30)
- [ ] An XMP greycard has not read, meeting a rating given here: it
      is laid over the rating whatever was set (§124); fill only what
      was never set here, by the stamps and no clock. And a frame
      with both `IMG.CR3.xmp` and `IMG.xmp`: one is read and written,
      the other left stale; a mark for each, or one file chosen for
      good. Both the owner's call (issue 229; the branch
      `issue-229-wide` and its review hold a first try)
- [ ] **Read again**, in a root's or a folder's right-click menu, asks
      for a pass over it, for a change the watch missed (discussion
      837); a share only set aside as slow said in softer words than
      "isn't reachable" (issue 615); a second look before a root's
      tiles are dimmed (issue 231; the words are the owner's)
- [ ] The Library's roots in name order, or an order to choose: they
      stand in the order added, which reads as disorder to someone
      who added each shoot as its own root (issue 154, discussion
      59)
- [ ] A saved filter switched on and off from the left pane for
      whatever is open, without the filter bar showing; today a smart
      collection opens the place it was saved from. Covers "raws
      only" (discussion 59, 2026-11-15)
- [ ] Collection sets that fold and unfold under COLLECTIONS: today a
      slash in a name only sorts and mutes the set's name, and a big
      catalog import brings hundreds (discussion 59, 2026-11-23)
- [ ] A pair of other kinds as one frame, as a raw and its JPEG are:
      a scanner's TIFF and JPEG of one name (pixls, 2026-11-24)
- [ ] A favorite: a shortcut in the left pane to a folder inside a
      root, where adding it as a root is refused (discussion 59,
      2026-11-15)
- [ ] A color label as its dot alone in the grid, without the cell's
      tint, by a setting (discussion 59, 2026-11-15)
- [ ] The search field kept when the filter bar is off, by a setting
      of its own (issue 123, 2026-11-11)
- [ ] Single fields chosen for the METADATA section, past the Fields
      menu's four views (§1101; issue 106, 2026-12-06)
- [ ] A color label set by the mouse on a thumbnail, as stars and
      flags are since §988 (issue 123, 2026-11-12)
- [ ] A record of the frames ever imported, so a frame deleted from
      disk is not copied again from the same card, behind a switch on
      the Import sheet (issues 539 and 645)
- [ ] Eject the card from greycard, perhaps a checkbox in the Import
      sheet that ejects it after a finished import (issue 622)
- [ ] In Cull, a setting for the plain wheel to step to the next or
      previous frame, Ctrl+wheel to zoom (issue 635)
- [ ] Choosing single frames for an import by hand, from thumbnails
      on the Import sheet (§923; issue 645)
- [ ] `--import` flags for the kinds and days an import takes (§923)
- [ ] A collection that holds other collections as well as frames of
      its own, a tree as folders are (discussion 598)
- [ ] Frames dragged from the grid or the filmstrip onto a collection
      to add them (discussion 862)
- [ ] Keys that nudge exposure in 0.1 EV steps from the Loupe and Cull,
      for quick fixes while culling, as Lightroom does with + and -
      (issue 566)
- [ ] A folder renamed from its row under FOLDERS, with its frames,
      sidecars, and catalog rows carried along (issue 99)
- [ ] The focus score shown as a number for a frame, beside the Sort
      menu's Focus (an email, 2026-12-13)
- [ ] A smart collection's filter edited in place, not saved again as
      a second collection of the same name (an email, 2026-12-13)
- [ ] A folder opened from the disk outside any root showing a tile
      for a folder whose frames are only further down, which today
      has none (issue 440)
- [ ] While culling a stack's frames, the frame's place in it shown (3
      of 7), so the end of a burst is seen before the next one starts
      (issue 684)
- [ ] Sigma X3F raws (the Merrills) listed in the Library by their
      embedded preview, though not developed, so a folder of them never
      looks empty (issue 706)
- [ ] People, from issue 351's notes: face regions (MWG, box and name)
      written into exports as an option, off by default, never the
      raw's sidecar; a stable person ID behind the names; scanning
      apart from labeling, unknown apart from unconfirmed, bulk
      confirms that never freeze the window (issue 351, 2026-12-19)
- [ ] Each face's box drawn on the picture while naming in the people
      review view, so the person named is plain in a frame of several
      (issue 351)
- [ ] A choice of the name a new XMP sidecar gets, IMG_0001.xmp or
      IMG_0001.ext.xmp as digiKam and darktable write; one already
      there keeps its name; and forced for a raw-plus-JPEG pair, the
      short name going to the raw and the long one to the JPEG, for
      FastRawViewer (issue 779)
- [ ] A raw's camera JPEG parted into a frame of its own for that pair
      alone, from its +JPEG mark, as unstacking does; and the RAW+JPEG
      switch from the Library, for a folder or all (issue 807)
- [ ] A pick read from and written to `xmpDM:pick` (and `xmpDM:good`) in
      an XMP sidecar, beside `greycard:Flag`, so Lap and others see it
      (issue 824)
- [ ] In the filter's text, a test for how a name starts or ends, and an
      OR between tests of different kinds (discussion 837)
- [ ] In the filter's text, a "does not contain" test for words (folder,
      name, keyword), beside != for the exact value (discussion 837)
- [ ] Video clips shown in the grid by name on a plain tile, opened in
      the system's player, so none is missed in a shoot; no playback and
      no thumbnail command (discussion 924)
- [ ] A file's size and its pixel dimensions in the tip over a grid
      picture, and as an optional line on the thumbnail; the index holds
      the size and not the dimensions (issue 928)
- [ ] The Loupe and Compare on Camera JPEG beside a strip that shows the
      edit read as a lost edit: an edited frame shown with its edit
      there too, or Developed as the default; open which (issue 933)
- [ ] An import on All files copies videos and other files greycard
      cannot open too, beside the frames of their day, or the choice is
      named for what it does (issue 946)
- [ ] Files kept online only by OneDrive or iCloud are likely downloaded
      when their folder is indexed: list them without opening them
      (Windows and Mac read, 2026-12-22)
- [ ] The folders under FOLDERS, and the subfolder tiles, from Z to A
      when chosen, so dated folders show the newest first (discussion
      971)
- [ ] A face mode in the Loupe: a key zooms to a face, up and down step
      between the faces, and left and right change frames and stay on
      the same one, found by its place in the frame; the boxes in the
      library index, shared with issue 351 (discussion 983)
- [ ] DNG as an entry of its own in the filter's File type and Type, and
      as `kind:dng`; today it counts as Raw (issue 990)
- [ ] METADATA's Author and Copyright show what the frame's XMP says
      where it says one, since exports carry that over the camera's (PR
      1066, issue 106)
- [ ] All Collections, a row under COLLECTIONS that shows every frame in
      any collection, each once (discussion 862)
- [ ] A field in COLLECTIONS that finds a collection by its name, as Add
      to collection's All collections... has (discussion 862)
- [ ] New smart collection... on the + menu of COLLECTIONS, without
      going through the filter bar first (discussion 862)
- [ ] A smart collection built in a menu from rows of tests, joined by
      and, or, and not, as Lightroom's is (discussion 862)
- [ ] Several folders picked at once in FOLDERS, Ctrl or Cmd+click to
      add one and Shift+click for a run, their frames shown together;
      the actions that take the open folder (import, new folder, the
      watcher) need a rule for several (issue 903)
- [ ] One lens under several spellings in the Lens filter (the owner,
      2026-12-28): a lens is listed by its EXIF name as each file spells
      it, so a camera's raw, its JPEG, a DNG or an export another
      program wrote, and an older firmware each add a row. Group rows
      whose names differ only in case, spacing, or a leading maker's
      name; never merge on a guess
- [ ] The roots' name order shares the names' comparison, numbers as
      numbers and capitals ignored (§1154, issue 1110)
- [ ] Thumbnails for video clips, made by greycard itself, after
      the plain tile (discussion 924, 2026-12-28)
- [ ] In the Import menu's To (§1167), a chosen folder that is in no
      root said so, with an offer to add it (issue 898)
- [ ] A Rebuild index button, in the notice when the index will not open
      and in Settings > Library: keeps the waiting archive writes and
      the sidecars owed to moved frames, sets a damaged file aside as
      .broken (issue 1197)
- [ ] The setting that has a rating key clear on a second press (§1140)
      covering the pick and reject keys too, over a selection only when
      every frame has that flag (issue 1188, 2026-12-30)
- [ ] A Shuffle entry in the Sort menu: a random order that holds
      through filters and restarts until Shuffle is picked again (issue
      1241)
- [ ] A stack made from a collection's view when the selected frames are
      in one folder; a stack across folders stays out (asked on Discord,
      2026-12-30; being built)
- [ ] darktable's color labels (darktable:colorlabels) read from an XMP
      that has no xmp:Label, and kept in step when greycard writes one;
      a frame with several colors there takes one (issues 1188 and 725)
- [ ] The guide warns by Hidden folder that a sync program may pass over
      folders whose names start with a dot, and names Beside the raw for
      that case (issue 725)
- [ ] Saving a smart collection checks the file it writes over, so one a
      later build wrote, or one this build skipped, is not replaced (PR
      1257)
- [ ] Reset to original on a raw edited before the default preset was
      chosen goes to today's default preset, as if never edited, the
      history's Original row agreeing (discussion 1243, 2027-01-01)
- [ ] A filter for frames with an exact copy elsewhere under the roots,
      archives left out, and a way to see and go to the other copies; in
      a folder opened once, compared with the roots; nothing is deleted
      (discussion 1290, 2027-01-01)
- [ ] Tethering, asked for beyond the first version: names from tokens
      with a counter that can be reset, copies to backup folders, a
      see-through layout over the picture, the edit of the frame before
      or of a chosen one on each new frame, with or without its crop,
      and live view with camera settings, focus steps, and the negative
      inverted (issue 1280)
- [ ] Import counts a frame as already there only under To or the
      library's current roots, not in a removed root or a folder only
      opened (issue 1291, discussion 827, 2027-01-01)

### Merge: HDR, panorama, and focus stacks

- [ ] A focus stack corrected by hand: a region taken from a chosen
      frame, as Canon DPP and Shine Stacker offer (issue 134)
- [ ] A panorama from pictures (JPEGs, TIFFs), not raws alone, for a
      set whose raws are gone (a tester's email, 2026-11-29)
- [ ] A stitch for a sheet copied in parts: the film shifted under a
      fixed camera wants a flat, shift-only fit and no projection
      (discussion 59, 2026-11-23)
- [ ] A panorama's alignment adjusted by hand where the fit is
      slightly off (discussion 59, 2026-11-23)
- [ ] A summary of the frames of a focus stack that hold sharp detail,
      as ReeStack's "In focus: 18–53 (of 1–79)", for picking the frames
      to merge (issue 508)
- [ ] A second frame laid over the picture with a blend mode and
      opacity, as darktable's composite and Snapseed's Double Exposure;
      or several, each with its own mode (Add, Average, Lighten,
      Darken) and place, keeping its own edit (pixls 61420, issue 1149)
- [ ] A finished merge makes the filmstrip jump in Develop and is not
      selected: hold the strip still, and select the new file when its
      frames are still the selection (issue 1297, 2027-01-01)

### Export and interop with other apps

- [ ] A JPEG's estimated file size shown as Quality moves, and a maximum
      file size a JPEG is fitted under (discussion 758)
- [ ] Edit in... in the frame menu before any app is set, choosing
      it adding one on the spot (issue 593)
- [ ] Lightroom catalogs older than Classic 15.2 imported, Lightroom
      6's first; today any schema but the two tested is refused,
      and it waits on a catalog to read (issue 613)
- [ ] A preview of the border and the watermark before the export,
      in the Export menu or over the picture (discussion 606)
- [ ] A resolution field in the export menu, for those who want
      another figure than the 300 every export says (issue 555)
- [ ] Export to a table (LUT) ICC profile the user loads; a matrix
      profile is in (discussion 193)
  - ProPhoto as a working space: no (§84). It stays an output space and
    an intermediate inside the operations defined in it
- [ ] The export destination from tokens, with the date and the
      frame's folder, so `~/Raw/2026/2026-10-22_shoot` exports to its
      twin under `~/Edited` (a pixls tester, 2026-10-22; the name
      pattern landed, §494)
- [ ] Edit in handing a raw-taking app a raw we cannot read, an
      unknown camera's: the hand-over needs no decode (PR 322's
      thread)
- [ ] A plugin protocol, after 1.0 and only on demand: an executable
      given a rendered file or a mask over JSON on stdin and stdout, a
      process boundary rather than in-process code, so a plugin's
      license and crashes stay its own
- [ ] A `{lens}` token and other EXIF fields in an export's and an
      import's names, the camera's model alone, and the file's date
      chosen over the capture date (issue 382; the camera's number
      is `{num}`, §876)
- [ ] A running counter in an import's names, 0001 to 9999 and round
      again, kept between imports and across days, beside
      `{date-seq}`'s per-day one (issue 382, 2026-12-12)
- [ ] A DNG that carries the edit to another program (issue 352)
- [ ] An export that leaves out the location alone and keeps the rest
      of the metadata (discussion 147)
- [ ] An export names a lens picked by hand even with the correction
      off, so a stand-in profile's name goes out as the lens; and a
      source's LensMake is kept beside a LensModel we fill, where
      they may disagree (§737). The owner's call
- [ ] An export color space "as shot": the camera's setting for a raw,
      the file's own profile for a picture (a pixls tester,
      2026-11-22)
- [ ] AVIF as an export format (a pixls tester, 2026-11-22; issue 421)
- [ ] A key for a named export preset (discussion 59)
- [ ] The toolchain that rendered an export embedded in its metadata,
      so opening the export can find the source and reapply the edit
      (pixls, 2026-10-19)
- [ ] A linear DNG among the export formats: the frame demosaiced,
      denoised, and lens-corrected, before the edit, for another
      editor to take; the merges' writer does it already (issue 352)
- [ ] Lossy WebP as an export format: the `image` crate's encoder is
      lossless only, so lossy wants libwebp (BSD, a C build) or a
      pure-Rust encoder found; lossless is in (§632; issue 121,
      2026-11-10)
- [ ] A Print module, asked for often, and being built by a
      contributor (edbaak, said 2026-12-24): a page with its paper size
      and margins, one picture or a grid of them (a contact sheet)
      with cells and gutters, each fitted or filled; the printer's ICC
      profile and rendering intent, with a soft proof of the result on
      screen and its out-of-gamut colors marked; sharpening for the
      print's size and paper; saved layouts; sent to the system's
      print dialog, or written as a PDF or a JPEG at the printer's
      resolution for a lab (discussion 59, 2026-11-23, and since)
- [ ] A Subfolder that climbs from the raw's folder, such as `../Output`
      beside a Capture One session's Capture folder, revisiting §242's
      refusal of `..` (issue 487)
- [ ] Edit in handing a raw-taking app its files as a list in a
      temporary file, as DxO PureRAW expects, removed once every result
      is back (issue 208)
- [ ] A short-side size in the export beside Long edge, for 1080p and
      2160p (pixls 61420, 2026-12-14)
- [ ] Edit in with the unedited original as a second layer, as
      PhotoLab's export to Affinity does (issue 593)
- [ ] An export preset that keeps its Folder too, by a choice in the
      preset (an email, 2026-12-13)
- [ ] A help button by the export's Name listing its tokens with
      examples, as the import menu's hint does (an email, 2026-12-13)
- [ ] Edit in with a color space of its own, set under Settings > Export
      > Edit in, in place of the Export menu's (issue 705)
- [ ] A Publish to module in the left sidebar for web services,
      Immich and Flickr among them, after the post-export command
      (discussion 292, issue 265); no service logins in settings
      until it is designed
- [ ] The Export menu kept off the picture or made movable: today it
      sits over the frame in the middle of the window, with no drag
      (Facebook, 2026-12-17)
- [ ] Exported keywords also written as `digiKam:TagsList` and IPTC
      Keywords, for Immich, checked against Immich first;
      `lr:hierarchicalSubject` is written since §973 (issue 351)
- [ ] The Apple Photos library as a source on a Mac, as Photomator
      offers Files or Photos (issue 834)
- [ ] A mask marked to be left out of an export, so one frame exports
      with and without it (issue 875)
- [ ] Month and weekday names in a {date:FMT} token, full and short, in
      an import's folders and in names; open: the window's language or
      English (issue 935)
- [ ] A 16-bit TIFF export is 8% larger than its raw samples; Deflate in
      place of LZW would save about 22% (research, 2026-12-24)
- [ ] A tag added in Immich, written only to `digiKam:TagsList`, read
      back as a keyword despite §973's last-writer rule (discussion 292)
- [ ] An option to keep the export menu open after Add to queue
      (PR 908, 2026-12-28)
- [ ] A text and a PNG watermark on one export, each with its own
      place, size, margin, and opacity (issue 1126, 2026-12-28)
- [ ] The event typed once at import: an Event field and an {event}
      token for Folders and Name, then kept with the photo as IPTC's
      Event Name, for an export's name too, and written into exports
      only when asked (issue 1150)
- [ ] A larger Export view with previews, or Export as a page of its
      own, beside the quick Export menu and on the same preset tree;
      chaminaud's concept, opengeek's sketch (PR 908, 2026-12-29)
- [ ] The IPTC fields of a frame's XMP that greycard does not know,
      carried into its exports: headline, credit line, source, job
      title, and instructions; named one by one, or passed through as
      they are (data mining and the contact's address and phone since
      §1142; issue 1182, 2026-12-29)
- [ ] The Event Name and the Digital Source Type of a frame's XMP
      carried into its exports, with the other IPTC fields (issue 1182,
      2026-12-30)
- [ ] A Custom choice for an export's Metadata: groups to keep or leave
      out (camera and lens, exposure, date, location, serial numbers,
      creator and copyright, title and keywords), kept in the export
      preset; covers the location alone (discussion 1236)

### Speed and memory

- [ ] A card that loses its device at every start remembered (issue
      490: a 4 GB GTX 1650 lost 8 s into each start on 66 MP
      frames, so the window closes and opens again on the CPU every
      time): after a loss at start, the next starts go straight to
      the CPU's ops until the driver or the card changes, with a
      way back in Settings
- [ ] A setting for how much memory greycard may use, as darktable has,
      and less held while browsing on a 16 GB laptop (pixls, 2026-12-08)
- [ ] The fp16 denoisers on WebGPU, measured 2026-11-01 on an RTX
      5070 Ti with tools/denoise/compare.py (§508): 1.3 times
      quicker (v20 2.9 to 2.1 s, v19 1.1 to 0.8 s), PSNR 57 to 68 dB,
      99.9th percentile 0.015 to 0.03 stops in every band, three
      times Core ML's difference though still invisible; kept at
      fp32 for now, the user's call. CUDA unmeasured, no toolkit on
      the machine
- [ ] The develop's base kept on disk, so a frame left and opened
      again on a small card is quick without its neighbors' bases
      held in memory (discussion 59, 2026-11-04)
- [ ] Developing from a local reduced copy, as Lightroom's Smart
      Previews, so a frame on a slow share is read in full only to
      export (issue 725)
- [ ] Our pinned rawler decodes a Panasonic S5 II RW2 about 20 to 30%
      slower than rawler 0.8.0 on one thread; one Huffman stream
      decoded on all cores, NEF first, would be a speed-up to send
      upstream. FlashRaw was compared by reading alone, and the advice
      is not to take it on (issue 927, 2026-12-24)
- [ ] A Vulkan pipeline cache kept on disk, for drivers that keep none
      of their own (research, 2026-12-22)
- [ ] A wider copy of the develop's loops (AVX-512, SVE2) only with a
      timing that shows it pays (PR 1145)
- [ ] The develop's `accumulate` and `tap` looked at for ARM (NEON),
      where only AVX2 has a copy of its own (PR 1145)
- [ ] On a Mac with 102 MP raws and Film on, a slider drag draws at 205
      to 250 ms a frame and some drags draw nothing until let go; a
      slider turned by the wheel lags more (the owner's M5, 2026-12-28)
- [ ] The Develop panel's own scrolling stutters while Film is on and
      develops run (the owner's M5, 2026-12-28)
- [ ] In Develop, a quick reduced picture of a frame just opened while
      the full one is made, by itself and with no setting, so stepping
      through large raws on a slow machine is not a wait at each (issue
      1175, asked as a lock on the preview's resolution)
- [ ] After the masks' light moves before the film (PR 1011): a held
      Exposure drag with a mask's light on makes the lit picture anew
      each move and loses the scene kept on the card, so keep the lit
      picture between moves; and with a Luminance or Color mask, each
      look slider moved while a film-off dropper is out asks for one
      extra develop (found reviewing PR 1011, 2026-12-30)

### Platforms, packaging, and code health

- [ ] The right download made easier to pick, past the roadmap's
      table: the files renamed system first, only when the Homebrew
      cask, the Flatpak, and the site change with them, since a
      release sorts them by processor and the ARM one comes first; and
      one universal Mac disk image after that (issues 480, 475, 473)
- [ ] A release every two weeks with a freeze two days before, and
      patch releases between; the rhythm published in the README,
      CONTRIBUTING, and on the site
- [ ] Review rights on an area for a contributor who knows it, and
      the house rules written as a maintainer's guide
- [ ] Funding looked at again: GitHub Sponsors beside Ko-fi, toward
      CI minutes
- [ ] The site's and the README's pictures of the window taken in
      Lambda, and a poll of which theme people use
- [ ] A Flatpak on Flathub: the AppImage's contents under the
      freedesktop runtime, the GPU, the roots and the model cache as
      portals or holes, the ort dylib and the models fetched into the
      sandbox's cache; the one install path Linux testers ask for
      first, and where the other open editors are found (an outside
      review, 2026-11-02)
- [ ] The models kept with the data, not the cache, and carried
      over once at start: a Mac's cleaner tools empty Caches and
      cost a long download (issue 378); the owner's call
- [ ] A Windows install for all users: an -AllUsers switch on the
      installer that elevates itself, puts the program under Program
      Files, and writes the common Start Menu folder, the machine's
      Path, the file associations under HKLM, and an entry under the
      machine's Uninstall key, with uninstall.cmd taking the same
      switch; today GREYCARD_PREFIX puts the files there and the rest
      stays the one user's. The setup (§619) is the one user's too.
      Asked again in discussion 178.
      Asked 2026-10-19. Two testers would rather unzip anywhere,
      as RawTherapee ships, than install: the zip runs in place today
      from bin\, and the guide says so; keep it beside the installer
- [ ] Maybe: MCP
- [ ] The guide as a PDF with each release (discussion 59,
      2026-11-28)
- [ ] On Linux, greycard started in a systemd scope of its own where a
      user manager runs, and plainly where none does, so an
      out-of-memory kill ends greycard and not the desktop's shell
      (issue 450)
- [ ] Horizontal stripes for a picture on Intel Iris Xe under DX12
      with a 2021 driver; waits on the reporter's log (issue 628)
- [ ] Windows on ARM: start on DX12 on a Qualcomm Adreno, whose Vulkan
      driver seems to hang at the window's setup (an email,
      2026-12-12), with DXC shipped in the ARM package or the FXC-safe
      shaders
- [ ] DX12 ran an Adreno X1-85 with no lost graphics card where
      Vulkan lost it on 0.15.0; why 0.15.0 loses it and 0.14.1 did
      not is unknown, the graphics crates being the same (issue 951)
- [ ] A window setup that hangs counts as a death of the graphics card's
      start (an email, 2026-12-12)
- [ ] A Vulkan device whose driver reports conformance 0.0.0.0
      (Asahi's on an M1) is hidden by wgpu, and
      `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=1` lets it through:
      decide whether greycard allows such a device itself, falling
      back if it fails (issue 381)
- [ ] On panvk (Mali-G610, RK3588) the start waits about two minutes
      after the GPU is picked, likely the viewport's pipelines
      compiled with no pipeline cache; a surface reconfigure and a
      GPU readback also timed out there (issue 381)
- [ ] A portable switch for the Windows .zip: a marker file beside it
      keeps settings, library, cache, models, and logs in a Data folder
      there; the library's roots are full paths, so a new drive letter
      still means adding them again (issue 687)
- [ ] On a Mac, the folder chooser's button named for what it does: Move
      to folder shows the system's Open, and rfd has no way to set it
      (issue 932)
- [ ] A release skips the Mac tests its branch already passed; and our
      own Mac for release and master jobs, if re-runs (PR 1202, §1152)
      are not enough (issue 1201)
- [ ] The log tells of a window that stops answering for over a second,
      from a thread of its own, and times the GPU's setup, the sharpen's
      and dehaze's first builds, and any save step over 100 ms on the
      window's thread (research, 2026-12-22)
- [ ] A hidden flag that runs the local contrast at reduced sizes
      against the CPU, by kernel kind and submission split, and logs
      what differs, to name what an Adreno computes wrongly (issue 739)
- [ ] The log's first line gives the time of day, so a log can be set
      against the system's own (issue 897)
- [ ] CI's Mac tests tried on another image for a few days, and GitHub
      asked about the refusals since 2026-12-22 (CI report, 2026-12-24)
- [ ] Mac tests on pull requests only when asked for, always on master,
      if reruns are not enough (CI report, 2026-12-24)
- [ ] A GPU lost again under --cpu-ops starts greycard once more drawing
      in software, the rung a refused device already has (§781), rather
      than saving and quitting (issue 951)
- [ ] A switch in Settings to develop on the CPU, as --cpu-ops does for
      one run, for a graphics card that freezes or misbehaves (issue
      1037)
- [ ] A Radeon Pro 455 (2 GB) on macOS 15 through OpenCore Legacy
      Patcher freezes the whole Mac at a raw's first develop on the
      card, with no error in the log; --cpu-ops avoids it. The patched
      driver or the memory, not known (issue 1037)
- [ ] A test that exports a small CFA DNG and a 16-bit TIFF of the
      test's own writing through greycard export, over the whole range
      of each Light slider, and holds the 16-bit results to kept ones on
      Linux (PR 1096)
- [ ] greycard does not start on some Macs with OpenCore Legacy Patcher:
      wgpu 30 asks for Metal shader language 3.2 by the macOS version
      and the patched compiler stops at 3.1; a patched wgpu-hal that
      steps down, until a release has wgpu PR 10725 (issue 1151)
- [ ] On Windows 11 with 0.15.0 the picture stopped following the edit
      on one Olympus raw: sliders moved, a luminance mask's overlay did
      not show, and Exposure changed nothing, until another frame was
      opened and this one opened again; not reproduced by the reporter,
      no log yet (an email, 2026-12-29); waits on their log
- [ ] The index's old schema steps cut at a floor, schema 26: libraries
      from before 0.14 are read again, not stepped up; about 245 product
      and 1,420 test lines, little ongoing work saved; after the Rebuild
      index work (issue 1197) carries owed sidecars over, with a real
      schema 18 test file and a changelog line (a contributor's ask;
      versioning measure, 2026-12-31)
- [ ] Reader versions in the index (§1162): not tried on a real
      library, on real raws, on Windows or a Mac, or with two builds
      open on one index at once; an older build already open can clear
      the marks with its old reader (2026-12-30)
- [ ] Edit format versions 1 to 3 never shipped: their upgrade code,
      about 280 lines, can go once the owner's sidecars are checked for
      them; the index history comment of 258 lines can shrink any time
      (versioning measure, 2026-12-31)
- [ ] The line for a missing ONNX Runtime says greycard was moved away
      from its own files and how to put it right, not the script for a
      build from source (issue 1246)
- [ ] Three batch tests in greycard-library fail on a slow Windows
      machine at the default thread count, because a batch ends at its
      one second (PR 1250); names asked for
- [ ] Windows Smart App Control refuses onnxruntime.dll, which our build
      links and nobody signs: ask SignPath to sign it and
      webgpu_dawn.dll; the offer of Microsoft's CPU runtime is in
      (§1172) and wants a try on a PC with Smart App Control on, with
      its start-up cost and whether Windows repeats its notice at each
      start (issue 1264)
- [ ] The Windows installer offers a tick box to put a greycard shortcut
      on the Desktop, so nobody moves the program there by hand (issue
      1246)

### The interface

- [ ] A thumbnail's version name on the marks' dense plate in their
      brighter text, legible over busy pictures and in a small
      filmstrip (issue 847)
- [ ] An open choice list with tighter rows, or more of them before it
      scrolls: Aspect's eleven or more entries scroll past ten today
      (issue 770)
- [ ] The failure messages rewritten so they survive translation, after
      the patterns in issue 792: the rules in ui-words.md first, then
      the pieces glued at run time, then by area, then the German
      catalog (issue 792)
- [ ] Opening the crop keeps the current zoom and position, so Draw can
      start a crop at that magnification (issue 770)
- [ ] Rulers along the picture's edges with guides dragged from them,
      hidden or cleared at will, and the crop's margins read in pixels
      or percent (discussion 759)
- [ ] The camera's JPEG shown in Develop on a key, as the Original
      is on the backslash (pixls, 2026-12-13)
- [ ] A press beside a slider's handle scrubbing the value from where it
      is, not jumping to the press; tried on a touchpad before deciding
      (pixls, 2026-12-07)
- [ ] A theme chosen at the first launch, each shown as a small
      preview, Charcoal the one already picked; Lambda's place as
      the default looked at again at 1.0
- [ ] The panels on the other side, or all on one side, for a
      left-handed desk (discussion 192)
- [ ] Failures as a dialog queue, not a status line: a failed outcome
      today becomes "failed: {message}" in the status bar
      (deliver.rs); a queue of typed errors with a kind, the frame it
      concerns, and a next step (retry, open the log, report), shown
      one at a time and never lost under the next status. A sidecar
      that could not be written gets its own recovery sheet (an
      outside review against CalibRaw, 2026-11-02)
- [ ] Default folds: a set of sections folded by default; and the
      scopes folded away on a small screen, their space to the panel
      (the sections' order is dragged since §689). Asked by a tester
      beyond it: a section hidden outright, and named layouts of
      sections for a kind of work
- [ ] The crop's overlays: the grid's line count and spacing chosen
      so a line can sit near a horizon; the golden spiral's squares
      drawn, and a turn of its own for the spiral and the triangles
      (a tester, 2026-12-02)
- [ ] The metering mode and the exposure compensation in the tooltip
      over a frame, as in the panel since §1048 (§842; a tester,
      2026-12-02)
- [ ] History grouped by tool: a run of steps on one tool folded into
      one line that opens, so the timeline reads clean and nothing is
      lost
- [ ] The left pane's width kept for Library and for the Loupe
      apart: narrow while editing, wide in the Library for long
      folder names, where today one width serves both (discussion 59,
      2026-12-03)
- [ ] The white balance's Auto button showing the preset last chosen
      from its menu: a tester took the menu for a drop-down and saw
      it "restore to Auto" (pixls)
- [ ] The sort shown as a labeled control: today it is the arrows at
      the end of the filter's row, and a tester who found a shoot in
      reverse order found no way to turn it. Asked 2026-10-18
- [ ] A loupe over the picture, as Aperture had: a round glass that
      follows the pointer over the fitted picture or a tile, at a
      magnification the user picks, for checking focus and noise
      without zooming the whole view (pixls, 2026-11-29)
- [ ] Flexible dual monitor support; color management per display.
      Testers' first version (discussion 235, 2026-11-28): a second
      window with the open picture alone, its own zoom and pan, the
      crop's handles on the main window and the result on the second;
      later the grid, the lightbox, or a reference photo there
- [ ] Level quicker to reach in the crop: a key for it, and a drag
      with a modifier or the right button that draws the ruler
      without the button first (reddit, 2026-11-14)
- [ ] A key that steps frames while a slider or the crop holds the
      arrows (issue 387)
- [ ] A quick region for the scopes on any tab, no mask made, with a
      key to turn it on and off (discussion 59)
- [ ] A crop's History row says its size, "Crop (2400 x 1799)", so
      one crop step is told from another (issue 221, 2026-11-28)
- [ ] A question to answer: what a middle click's sync should do
      with masks. Today it takes the last sync's or paste's checks:
      all, none, or the clicked frame's masks of the same names as
      the ones last checked
- [ ] MIDI Controller support
- [ ] A toolbar of common actions, the set the user's, with the
      menu bar (pixls, 2026-10-22)
- [ ] The clipping warnings as a pair of plain buttons, with the
      toolbar (pixls, 2026-10-24; issue 227)
- [ ] The download progress shown where it cannot be missed while a
      dialog has the window greyed out (discussion 51, 2026-10-28)
- [ ] The status area clear of the picture, or dismissable; the scroll
      bars at their hovered size always (asked again, discussion
      602); the Export sheet's text crisp at 1080p (discussion 51,
      2026-10-29)
- [ ] A preset dragged onto a group's header or into its rows moves it
      there, beside the right-click's Move to group: a drag past a
      threshold so a click still applies, a drop on a folded header
      counted, a drop on Favorites as the star, and the list's pane
      creeping when the drag nears its edge (2026-11-06)
- [ ] The guide's worked example of each fade (Feather, Flow,
      Luminance, Color), numbers checked against the code
      (discussion 59, 2026-11-01)
- [ ] Crop's rows folding under "One section open at a time" like
      the rest (discussion 59, 2026-10-30)
- [ ] A click on the picture that toggles Fit and the last scale under
      every tool (discussion 59, 2026-11-04)
- [ ] A tablet in hand: the brush's size set without a wheel and seen
      while its slider drags, the pen's pressure on the flow, and the
      shortcuts a pen can reach (discussion 59, 2026-11-06)
- [ ] Every cache cleared from Settings, as the thumbnails' is: the
      denoiser's kept results (linear DNGs, up to 8 GB), saved masks,
      and fills, each with what it holds and a Clear; a tester asked
      for the denoiser's to go after an export (pixls)
- [ ] A key that opens the next section in Develop, and one that jumps
      to a section by name, such as Light or Curves (issue 535)
- [ ] The grid's subfolder tiles sized to their labels, not half a
      cell tall (discussion 602)
- [ ] A text size apart from the interface's Scale, and less room
      around the controls at 1080p (discussion 602)
- [ ] The jobs list: a backup's Stop shows "stopping"; one row a job, so
      a Stop cannot land on the row below a finished one; a change pass
      on a root's own path leaves that root's waiting row alone (§883)
- [ ] The canvas as any grey, a slider beside the five swatches, and
      the width of F's mat a setting (discussion 59, 2026-11-10)
- [ ] A key that folds the filter bar's open sections, or puts the bar
      away; each section has a button in the bar since §893, and only
      Settings turns the whole bar off (2026-11-15; two testers on
      pixls, 2026-12-06; issue 459)
- [ ] Report a problem on a Mac leaves the log's folder behind the
      browser, where a new user does not look for it: the two side
      by side, or a word in the form's place (issue 301)
- [ ] Full screen from the library grid by a key, F as elsewhere:
      today it takes the lightbox and a double click (pixls,
      2026-12-06)
- [ ] Presets given more room on the left: a tab of its own or a
      list dragged taller, or moved into the right panel beside the
      looks, judged after the left pane's rework (issue 133,
      2026-11-12)
- [ ] Choose a color grading wheel without enlarging it or moving
      its point: the name chooses, the icon beside it enlarges
      (discussion 166)
- [ ] The actions searchable by name, to run one without hunting
      through the window, with or beside the Mac's menu bar (issue 647)
- [ ] A text label under each icon on the left and right strips
      (discussion 602)
- [ ] A neutral grey accent, or a theme with one, so no blue sits at
      the edge of view while editing (discussion 385, 2026-12-07)
- [ ] Themes of one's own: colors, font, size, and corner radius, saved
      as a file and shared; the UI font chosen alone among them
      (discussion 59, 2026-12-07 and 2026-12-16)
- [ ] Keys that step each side through hiding its panel, then its icon
      toolbar, then showing both, and the same for the top bar, as
      darktable's Shift+Ctrl+T and B do (discussion 602, 2026-12-17)
- [ ] The scopes in a section of their own with an icon, every scope one
      height, and that height dragged taller or shorter (issue 709)
- [ ] Shortcuts that work with any non-Latin input (Russian, Greek, and
      the rest; Korean has a table of its own): keys are matched by the
      text a press types, and Slint passes no physical key, so this
      waits on a request upstream (issue 720)
- [ ] Panels floating and resized freely, as Capture One's (pixls 61420,
      2026-12-18)
- [ ] A key that turns the Look section's switch on and off, as S does
      the soft proof (pixls 61420, 2026-12-18)
- [ ] A translation file loaded at startup in place of the built-in
      catalog, so a translator can see their work in the program without
      a build (an email, 2026-12-16)
- [ ] A crop shrunk by a turn grows back to the size set when the
      angle comes back and it fits again (issue 770)
- [ ] Tabs of one's own in Develop, named, with sections chosen from
      Edit, Effects, and Film, built-in tabs hidden, and the tabs
      reordered (discussion 788)
- [ ] A setting for the plain wheel to zoom the picture, in either
      direction, for a Mac's smooth-scrolling mouse (issue 793)
- [ ] The Info tab's size line shows the size after the crop, as an
      export at full size writes it (issue 801)
- [ ] A focused slider marked more plainly than the thin ring on its
      handle (issue 804)
- [ ] A key held while dragging a crop's corner switches between the
      shape Aspect holds and a free one, for that drag, as Capture One
      does (issue 770)
- [ ] Text crisp at a Scale other than 100% on a 1x display, as a
      Mac on a 1440p monitor runs (issue 809)
- [ ] One key doing two things, as in Capture One: a short press its
      own action, a hold with the wheel, a drag, or the arrows a
      slider, so sliders need no keys of their own (issue 375)
- [ ] The grading wheels' harmony drawn on the vectorscope, as
      darktable's color harmonizer shows its guides there
      (discussion 769, 2026-12-20)
- [ ] Shift and a left drag on the picture zooms about the point
      pressed, right in and left out, with no tool in hand (issue 874)
- [ ] The Shift drag zoom, taken up in the middle of a pan: Shift
      added while panning starts the zoom, and let go it pans again,
      all in one drag (issue 874)
- [ ] A history step under the pointer that changes film, denoise, or
      Detail shown as it would be, by a develop that gives way; today
      the old develop stays up with a note (research, 2026-12-23)
- [ ] The menu bar shows a shortcut on a single key without taking the
      key from the window, and one the user gave to an entry that has
      none wired, such as Grid or Side by side (§993, discussion 902)
- [ ] An open choice list shows a scroll bar when it holds more than it
      shows, and so does a menu taller than the window: Aspect shows
      ten entries and Custom is the eleventh, with nothing to say it
      is there; Scroll bars: Stay reaches neither (issue 934)
- [ ] A second window, what it takes (research, 2026-12-25): each
      Slint window makes its own graphics device today and textures
      cannot cross devices, so first a short trial of making the
      device ourselves at launch against a plain window on Slint's
      device; then the view's state apart from the app and the draw
      closure split, before a picture-only second window
- [ ] The second window's trial (2026-12-25, Linux and headless
      only): our own device at launch works but risks every start; a
      plain winit window on Slint's device works but can never hold
      Slint controls; a second Slint window on the first one's device
      works with a 77-line patch to Slint's winit backend, which means
      carrying that crate or Slint taking the patch. In all three the
      second picture stops when main is covered, being drawn in main's
      draw. Not tried on two real monitors, a Mac, or Windows
- [ ] The second window built behind a hidden switch on a branch
      (2026-12-25): the open picture on main's device, its own zoom,
      full screen, drawn while main is minimized. Waits on a hand
      test on two real monitors. It takes main's monitor profile, goes
      soft at 1:1 in some drags while main is at fit, shows nothing
      in Cull, and has no menu entry, shortcut, or remembered place
- [ ] Until the second window is decided, tethering and the Print
      module add nothing to the viewport's draw closure and read no
      zoom straight from the app (research, 2026-12-25)
- [ ] Develop's right column back at its top when another photo opens,
      as an option, or each photo's own place in it kept (issue 987)
- [ ] The panels' and the filmstrip's edges held still while Crop is
      open, or giving way to a crop edge beside them, so a drag there
      takes the crop (issue 1001)
- [ ] Fold all in a right-click menu on a section's title, folding every
      section of the tab; after PRs 776 and 856, which work on the same
      sections (issue 913)
- [ ] A right-click on a slider puts the cursor in its number, as
      darktable's does; on a two-handle slider, the nearer handle's
      number (issue 914)
- [ ] A film chosen and then switched off has no reset arrow until Film
      is on again; Reset to Original still clears it (a review,
      2026-12-28)
- [ ] The color grading wheels drawn more saturated, so the hues are
      easier to tell apart, with the tint's ring and the Hue sliders'
      tracks to match (issue 1155)
- [ ] A held key on a click of a section's title: one folds every
      section of the tab, another all but the one clicked; beside the
      menu's Fold all (issue 913)
- [ ] Two windows writing presets at the same instant are not locked
      against each other: a save landing mid-rename can leave the old
      name as a second preset, and a double-click on Save can replace a
      name another window has just taken (§1138's review); the import
      refusals still say "there is a preset called X already" where the
      sheets say "Another preset is already named X"
- [ ] After a pick in the menu bar's Frame > Flag or Frame > Label the
      window likely loses the keys, as Frame > Rating did until §1140
      (found by reading; the cure there was root.menu-done() after
      each); with the rating key set to clear, a key pressed twice fast
      on an unrated frame sets and then clears it
- [ ] Buttons dragged between the side strips and the top bar, removed,
      and brought back, in one stored layout with today's as the
      default; Alan's RFC, in four stages (discussion 1209, 2026-12-30)
- [ ] Moving the open frame within the view (panel/move_frames.rs) never
      reopens it under its new path, so its sliders may not develop
      until it is opened again (found by reading in issue 1211's review,
      not run); a held fill still shows no words, since fills have no
      jobs row; with the strip hidden, previews made ahead in the Loupe
      follow the last rows shown, not the current frame
- [ ] Shortcut schemes: ready-made sets close to other editors', saved,
      exported, and imported from Settings > Keys (issue 1228,
      2026-12-30)
- [ ] The merges under one Merge entry in the frame's right-click menu,
      as Frame > Merge has them in the menu bar (PR 1174, Alan)
- [ ] An optional header bar on Linux and Windows: our own window
      decorations with the top bar, and maybe the menu, in the title
      bar, as on a Mac (discussion 818; the owner said yes there,
      2026-12-30)
- [ ] The filmstrip placed at the side of the window as well as the
      bottom, and tabs in the left panel as on the right (discussion
      1128)
- [ ] A recents button in the header of Library's left panel, opening
      the recent folders, as in Alan's mockup (discussion 1238,
      2026-12-31)
- [ ] A double tap of a key as a shortcut of its own, as in darktable: a
      tap takes the tool, a double tap its picker or its Auto; after the
      shortcut schemes (discussion 1259, 2026-12-31)
- [ ] Settings with one row layout on every page, label left and control
      right, a title bar with a close button, and settings that do not
      apply hidden, in four parts (issue 1261)
- [ ] A setting that lets a two-finger scroll pan the picture with a
      brush or a repair tool in hand, the size on a key and the scroll
      (issue 1284)
- [ ] German glossary: add Belichtungsreihe and Harmonie, promised on PR
      1210; Desqueeze stays Entzerren (c-s-1 says it is the usual term)
- [ ] The scopes bar (PR 1162, reviewed 2027-01-01): turning Proof on
      adds Gamut warning to its right so Proof jumps left under the
      pointer, put Gamut warning left of Proof; the dashed circle's tip
      is the one word Mask; keep Mask, not Selection, at its merge, a
      test and the note included
- [ ] Favorites (PR 776, reviewed 2027-01-01): at its merge carry
      master's film format, one color, and split grain controls into the
      moved Film and Effects sections; dragging the histogram does
      nothing on Favorites even with LIGHT there; with One section open
      at a time, going back to Edit may fold the section just opened on
      Favorites

## Leftovers

What a landing or a review left behind, too fine to plan from alone. Read a theme's list before working in that theme, and take what the work passes.

### Color, tone, and camera matching

- [ ] A Fujifilm DR frame's lift, what §775 left: the masks' models see
      the frame unlifted; a merge's output and the command line's linear
      DNG do not carry it; the camera match's pairs at these settings
      register poorly (discussion 247); Reset to Original reads the
      RAF's head at each history refresh for a frame whose history was
      trimmed; the other makers' modes wait on a file that says by how
      much (D-Range Priority is §823, and its Weak and Strong frames
      have been sent: to be kept as test files)
- [ ] The DR lift measured on real frames (2026-11-30): 18 DR400
      frames of a GFX 100S II sit 0.06 stops under their camera JPEGs
      (sd 0.07), flat from shadow to highlight, and the camera's own
      lift reads 2.0 stops, so the lift stands. Left: DR400 highlights
      keep their detail but at about 0.8 of the JPEG's local contrast,
      a steeper top shoulder to try; and that body at ISO 80 to 100
      (where it writes black 64, not 1024) opens 0.4 stops over its
      JPEG, cause unknown. No DR200 frame was measured
- [ ] The gamut op's cost: 3.3 to 3.9 times the clamp's finish on
      saturated frames (§735)
- [ ] The gamut op's hue drift to a reach of 1.2 (1.07 degrees sRGB,
      1.16 P3, against 0.1) and the neon pink's sRGB-to-P3 hue (1.60
      against 0.5), held to what was measured (§735)
- [ ] Blue stage lights' hue reversals under the gamut op, a little
      over the clamp's on four frames (§735); measure again on more
      sets
- [ ] The guide's lines on Per channel's hue shift toward white, and
      on the clipping lamp's black end, checked by eye under the gamut
      op (§735)
- [ ] A Monochrome look fitted before 0.12.0 is a color table and is
      never offered a refit: flagged in the Camera match sheet where
      its group now reads as monochrome (issue 232)
- [ ] The grey check's seen stretch excuses the fit's change across it,
      not the camera's (§936): up to 0.008 of an invented tint placed
      on the seen greys; measure the camera greys' own change there
- [ ] The grey check on a real Classic Neg. set of 20 frames or more
      (§936): the frames we hold are one to three a body, and are
      refused as before (discussion 247)
- [ ] A camera match's registration, what §783 left: a scale outside
      the search (a copy cropped 12% passes on a third of frames; a
      panorama's frames register 1% off), which a wider scale range
      would cure; no pair rejected by the fit itself; the
      point-sampled resize in the search aliases a 40 MP JPEG
- [ ] The parity sweep past 2000 edits still fails at four of the
      default seed's first 5000 (2029, 4331, 4771, 4946; 4 to 24
      levels, all under color curves, grading, and locals, two of them
      blacks with a green cast on the CPU), older than the gamut
      edges' fix; and the op's seam where all three cones are at or
      under zero remains
- [ ] A renamed fitted look's label, what the fix left: a look borrowed
      from another body reads as its bare name until a refit, then as
      its whole title again; a table from before the header drops out
      of its body's list once renamed; the rename tests' doc at
      look_rename/tests.rs:330 describes an unmarked table as a fitted
      one
- [ ] A develop reduced for the camera match, what the fix left: the
      finish takes the reduced picture's own width as the frame's, so
      the span the mixer, black and white, and color windows read from
      is too wide, and the guide is dropped; passing the full-size
      width through `finish::render` would keep both (the render
      already takes a picture smaller than its frame); no caller reads
      either today
- [ ] A sky with noise over about 35% a pixel brings part of the ridge's
      light band back (§1043)
- [ ] The light sliders' new guide is untried on a real HDR DNG, on the
      finished edit that showed the fault, and by eye in the window
      (§1043)
- [ ] Highlights with Shadows on backlit trees: the outermost 12
      pixels, and branches and railings 10 to 40 pixels wide, come out
      lighter and flatter than their inside (§1043)
- [ ] Highlights and Shadows leave 0.05 stops at a hard edge under
      Dehaze, which runs after their guide's cells are made (§1043)
- [ ] A smooth sky on the steepest part of Highlights' ramp darkens by
      about 0.2 stops toward a dark ridge, over some hundreds of
      pixels (§1043)
- [ ] A Nikon Z5 II raw whose nearby colors run together as Vibrance
      goes up, and whose fitted look comes out more saturated than NX
      Studio by the reporter's word: measure both on that raw (issue
      941)
- [ ] On GNOME with a monitor in HDR or native-color mode the compositor
      converts the window's colors as well, so our display table
      converts a second time and the picture is wrong, today, in the one
      window we have; the color-management protocol says how the
      compositor describes each output, so ask it: no protocol or an
      sRGB output means we convert, anything else means we send sRGB
      (second-window review, 2026-12-27; tried on a private Mutter only)
- [ ] A profile by the camera's own name, leftovers (discussion 1087):
      no real DCP opened, so Adobe's EXIF spelling rests on the
      reporter's word; the decoder's aliases join bodies that are not
      one camera (X2D 100C and CFV 100C, D800 and D800E, P1000 and
      P1100, P25 and P25+, P45 and P45+), so one's profile fits the
      other with no warning; an alias is offered without the short make,
      so sync can leave a fitting profile out; the table's guard test
      tries two of the four spellings; GX7 II and GX80/GX85 stay apart
- [ ] On Linux the grid and the filmstrip draw thumbnails without the
      monitor's conversion, so on a wide-gamut screen the same camera
      JPEG looks darker and stronger there than in the Loupe (found
      2026-12-28); and an embedded JPEG's own color space is never read
- [ ] Fit this camera's look, for a folder with no JPEGs beside its
      raws: the index path counts subfolders' frames when it splits
      recipes (PR 1102's review)
- [ ] A mask's white controls used while the Original shows read through
      the edit's profile by the code, with no test of their own; and the
      Original under a real DCP has not been seen by eye (issue 843, a
      review, 2026-12-29)
- [ ] Camera white balance presets leftovers (§1132): Nikon has no
      preset table we could read in a Z6III or D800 file, a Coolpix NRW
      not looked at; no CR2 and no CR3 body older than the R5 read, so
      Flash's row there is unknown; reduced-size CR2s keep the fixed
      six; a pick on a raw that never decodes waits forever; the fuzz
      target compiled, not run; not tried by hand in the window
- [ ] On a Mac, a monitor picked in MONITOR and plugged in after the
      start may keep the fallback's color tag: `layer_space::prepare`
      does not see that the list of monitors was read again; found by
      reading PR 1233, not seen, accepted for now by the owner
      (2026-12-30)
- [ ] A DNG greycard merges or writes linear from Adobe-converted DNGs
      keeps the forward matrices without the hue map, so once PR 1265 is
      in it is the faded one (review of PR 1265, 2026-12-31); a Pixel 4a
      and a phone DNG with its own rendering off are still to be
      measured with the map on
- [ ] A group's exposures settled together in camera match (PR 1176,
      reviewed 2027-01-01): a frame that fails to measure keeps its
      develop held until the run ends, about 36 MiB each, so long runs
      slow down; the guide's How long it takes does not mention the
      exposure steps or that Stop is heard between them; a borrower's
      frames keep their own-median exposures while the table they borrow
      is fitted on settled ones, so the borrowed look's stated error can
      read too high; Canon, Nikon, and Sony sets not yet run through
      --match-compare

### Raw development: cameras, lenses, and image quality

- [ ] An HDR, a focus stack, and `--dng` output bake the source's gain
      maps in and say nothing, so the profile's vignetting runs again
      on the file: a `shading=corrected` line in the merge's tag, a
      marker for `--dng`, and what the Vignetting row shows there (§962)
- [ ] The Lens section's switch leaves a row's Off in force, for the
      measured CA and the file's gain map alike; decide whether section
      off means no choice was made (§959)
- [ ] Vignetting Off on a phone's DNG brings back the corners' color
      shading with the darkening; a switch of its own for the file's
      map, as RawTherapee and darktable have, if asked for (§962)
- [ ] A HEIF whose embedded preview will not decode, what is left (issue
      479): each tile decodes the whole picture, 2.5 s and 500 to 770 MB
      for a 33 MP frame, eight at once on a 16-thread machine; the next
      fitting thumbnail tried before the picture; a cap on whole-picture
      decodes at once; the size mismatch reported to libheif with a
      sample
- [ ] A Sony `.HIF`'s range flag: libheif's `autocorrect_broken_input`
      names Sony files whose `colr` box and HEVC stream disagree on full
      or limited range, and we decode with it off; needs a sample to see
      whether Develop shows the wrong range (issue 479)
- [ ] lavapipe is 2.7 to 3.8 levels off the CPU on three of the
      widened parity sweep's 8,000 edits (seeds 2, 17, and 20), all
      under a profile tone curve flat at black and at white; a real
      card is within 1.1 on the same edits; cause not found (§702)
- [ ] A float picture already at the half float's limit and pushed
      past it by a GPU stage could become infinite in the viewport's
      texture, black dots at a sun's edge; reasoned, not reproduced
      (§759)
- [ ] The capture sharpen's early stop sits on a knife edge: the
      device and the CPU can stop a 32x32 block an iteration apart,
      and the block moves by up to 3% (§668). A margin past an
      epsilon, or a stop that is continuous across the crossing
- [ ] Texture alone differs by 1.9e-4 between the device and the CPU
      on one monochrome file: the CPU's running sums against the
      shader's window sums, most likely (§668)
- [ ] A monochrome frame, untested: the camera match, and HDR,
      panorama, and focus merges (§668)
- [ ] The GPU aberration tests hold each pass's fit within what the
      reference's own fit moves under one ulp of input, shown on
      NVIDIA and lavapipe; an RX 7700 XT's farthest-tile distance was
      never printed (discussion 89). `check()` still holds the largest
      shifts to a flat 1e-4, and the ignored real-frames test keeps
      its flat share
- [ ] The local contrast's GPU sweep fails one case in a thousand:
      seed 1, case 758, a 55x2547 Steps scene with texture -0.82,
      clarity -1, and structure 1, the GPU 1.3e-4 and the CPU 2.3e-4
      from the f64 port over the 5e-5 limit, on NVIDIA and lavapipe
      alike, on master before §553. The CPU reference is the one off;
      find the term that drifts on a tall thin scene
- [ ] Highlights cannot make clipped light visibly come back (issue
      132, fifteen rounds, 2026-11-17). A region pull reaching over
      white recovers large areas (a sun's disc, a sky) but the trade
      is structural: a gain read wide keeps texture and halos (5 to 13
      levels; darktable's tone equalizer pays it), a gain that follows
      edges flattens what is inside (16 to 48 of 804 cells under
      0.75). The display shoulder is not the lever either: no curve
      adds more than 1 to 2 levels to recovered content, and headroom
      over white costs the white itself. What is left is
      reconstruction before the curve (the learned trial below), and
      for a user today a luminance mask with Exposure down
- [ ] Depth's fill pixels laid in without the file's gain map, as
      the depth picture is made (§808)
- [ ] A DNG's warp on the GPU (§513): 0.4 s a develop at four threads
      on the CPU today, once per base
- [ ] A margin past the default crop demosaiced for a DNG's warp
      (§513): the warp reads the crop alone, so where its source falls
      outside (about 2 px at a Pixel wide's corners) the edge repeats
      as a faint smear; Adobe reads the active area's border
- [ ] The demosaic's direction choices flip on inputs a millionth
      apart (AMaZE, RCD and VNG4 alike), so a frame's GPU and CPU
      chromatic aberration outputs, equal to 1e-5, still export a few
      single pixels dozens of levels apart, which the capture sharpen
      doubles; decide whether a tie-break makes them stable (§264)
- [ ] An Adobe lens profile's off-center optic and its green-channel
      and tangential chromatic terms, unmapped in §497 (a center field
      in core's LensCorrection first)
- [ ] Markesteijn's direction choice ties exactly beside a clipped
      plateau, so an ulp upstream moves pixels at a hard edge against
      clipped light (§733)
- [ ] The mosaic's noise line, what is left (§694): texture confined
      to a band of shadows still reads high, and two X-Trans frames
      read 10 to 20% under their grain
- [ ] The noise estimate on a frame of texture with no flat area, on
      any mosaic (§331)
- [ ] The X-Trans denoiser, what is left (§731): fp16 copies for Core
      ML, and a tier's fetch taking only the network a library needs
- [ ] Exact denoiser tiling, only if a memory budget demands it (§13p)
- [ ] The 5x5 patch at high ISO, only if a print prefers it (§13v)
- [ ] The learned fill's range shift drifts under a lens correction:
      Highlights and Whites read the range up to 0.19 stops off on a
      heavily clipped frame with strong distortion and vignetting,
      0.03 under a DNG warp. Exact: the fill's change carried through
      the geometric stages to the guide's tap (§719)
- [ ] Highlight fills judged blind by eye beside the benchmark's
      error: no fill can match what the sensor never recorded, and
      the smoothness bar may reject fills that look right
- [ ] Past 1:1 a block straddling a turned or perspective source's
      edge shows part canvas and part the clamped edge color, where
      the export has nothing (found reviewing issue 180)
- [ ] What §777 left of the rawler pin: a 12-bit NX1 SRW takes the
      14-bit white and opens two stops dark (upstream has the 12-bit
      mode for the NX500 alone; no sample); a Fujifilm Super CCD raw
      is refused, its staggered layout not handled; tungsten frames
      on the bodies with new matrices unmeasured
- [ ] DNG previews, what is left: JPEG XL, tiled, and 9 to 16 bit
      previews are passed over for the next one (§952); upstream,
      rawler's `preview_image`
      takes the first preview listed, and a public
      `apply_linearization` would spare consumers the table
- [ ] The lens match (§723), what is left: a lens name with no line
      word on a body of another line; Sigma's and Tamron's own line
      words; the database's 36 bare-number names
- [ ] A DNG's own render with no ProfileToneCurve takes rawler's default
      curve, which darkens below about 0.116 where Adobe's default
      does not: a Galaxy frame's shadows sit deep, unmeasured against
      the phone's preview (§839, issue 457)
- [ ] A DNG whose gain table is present and will not parse starts a new
      edit with its own render on, falling back to the display curve;
      the probe counts presence, the decoder a parse (§839's review)
- [ ] Adobe-resaved DNGs carrying a gain table, a curve, and Adobe's
      private data are offered their own render since §839: untested,
      no such file at hand
- [ ] No test shows a DNG's OpcodeList2 GainMaps applied exactly once
      under the own render: the fixture's gains are one (§839's review)
- [ ] A GoPro HERO9's GPR clips near 15550 under a declared white of
      16383, so a clipped sun turns magenta; read the clip level from
      the frame (§846)
- [ ] A GoPro's fisheye has no lensfun profile, so a GPR opens
      uncorrected (§846)
- [ ] A Canon CRW has no date, ISO, shutter, or embedded preview here:
      rawler's CRW decoder reads no EXIF and no preview from the CIFF
      heap (tag 0x2007 holds a JPEG), so such frames sort after dated
      ones and their thumbnails are developed; upstream to rawler.
      `gpr` is in none of the packaging or desktop file lists
- [ ] The Aggressive hot pixel repair dims a small, sharp, strongly
      colored light on Bayer (other colors at a tenth or less of the
      lit one, blur under about 1.5 photosites): its rule for a
      defect's bleed cannot tell the two apart. Measured on made
      lights, not yet on real frames (PR 609)
- [ ] A linear DNG we write from a tagged DNG (`develop --dng`) opens
      at its body's brightness, away from its source: the writer
      should carry the maker's tag apart from our headroom, in a
      private tag as merges do (§931)
- [ ] A merge or stack of tagged DNGs loses its lift on Reset and on
      a new version from the Original (§931)
- [ ] The DNG neutral rests on the R6 Mark II's 0.36 alone: read an
      Adobe DNG of an R5 Mark II for its tag; looks fitted on
      DNG-shooting bodies were fitted at the old brightness (§931)
- [ ] A test that a virtual copy's develop key in the index takes a
      file's decode version in, for a DNG and an ARW (§981); and a raw
      with no embedded preview keeps its quick-develop thumbnail
      across a decode change.
- [ ] A root thumbnail over 16 megapixels is refused: check a phone
      DNG whose only preview is a full-size root (a 48 MP ProRAW), and
      raise the cap for compressed roots if one is.
- [ ] An RW2's index read logs rawler's JPEG warnings, three a file,
      since only the embedded JPEG's EXIF is fetched and the rest
      reads as zeros; and a Panasonic maker note that sits only in
      that JPEG is still not taken (issue 800)
- [ ] The highlight fill's retraining, where it stands: keep hl-1.
      Retuned whole-region weights win on simulated clips and not on
      real brackets, and their hard edge needs training, not tuning; a
      coarse light field and training on real brackets or HDR sources
      are untried (research, 2026-12-23)
- [ ] Real brackets for the highlight fill: the archive holds 21 sound
      pairs in 14 scenes, 8 with a clipped core to score, all Bayer,
      too few to train on or to prove a 10% change, which needs about
      30 scenes. On the 8, hl-1 scores 0.093, the retune 0.103 to
      0.105, and no learned fill 0.161. A shot list of 60 scenes is in
      the report (research, 2026-12-24)
- [ ] hl-1 climbs too far toward a clipped region's center, 0.10 to
      0.42 stop in 5 of 7 real scenes where the truth falls or stays
      level; the dark frame may clip at a sun's disc too, so check
      before trusting it (research, 2026-12-24)
- [ ] The highlight fill's validation set held frames that leaked from
      training; score the next round on the cleaned set (research,
      2026-12-23)
- [ ] A Bayer CA fit from votes on a small patch can still pass as a
      lens, with shifts up to 3.9 px in a random test (§1039)
- [ ] The CA's lens shape has no tilt, so a lens softer on one side is
      fitted only on average (§1039)
- [ ] Why RawTherapee's automatic CA strays less than ours did, from the
      same polynomial, is not known; the solver is ruled out (§1039)
- [ ] jxl-oxide, which decodes a DNG's JPEG XL tiles, drew blocks of one
      good file black and white: report it with a synthetic file
      (research, 2026-12-24)
- [ ] "the learned denoiser needs a Bayer or X-Trans mosaic" reaches
      the status line untranslated, and the Noise section says
      "learned: failed to run" where nothing failed (§912)
- [ ] A refused CA fit, or too few tiles, also leaves the lens
      profile's CA off; stand the profile down only when a correction
      was made (§1039)
- [ ] One color's refused CA fit drops both; judge red and blue apart
      (§1039)
- [ ] Nothing measures how near a CA fit is to refusal, where the GPU
      and the CPU could part; report that margin beside the gate's
      (§1039)
- [ ] Strong lateral CA that is not a cubic can lose the extreme
      corners on Bayer, whose tiles the reweighting drops (§1039)
- [ ] X-Trans still skips the CA's color guard when its second pass is
      refused, and still falls back to the polynomial where no lens
      fits, which can run to the limit (§1039)
- [ ] The Bayer lens fit holds a one-pixel-sharp synthetic frame to
      0.3 px where the polynomial held 0.15; 3x3 medians on the votes
      fixed it and hurt real raws (§1039)
- [ ] Automatic CA leaves red about 0.2 pixels over-corrected along
      one ridge, from one lens shape for the whole frame (§1043)
- [ ] A cut Panasonic raw of the old unpacked kind that still holds
      enough bytes for its decoder now opens scrambled with no
      message, where an honest count used to refuse it; the decoder
      cannot tell either (2026-12-25)
- [ ] The Panasonic refusal in 0.15.0 is not confirmed on a real
      file: one reporter file's size, camera, and header tags would
      settle whether the count or a cut copy was the cause (pixls,
      2026-12-25)
- [ ] The Nikon Z9's white level: rawler has 15520, Adobe 15892 (0.04
      stops); a blown Z9 frame's highest sample settles it, and the fix
      goes upstream (issue 148)
- [ ] A lens entry that carries the file's own lens code wins over a
      fuzzy match on the name: a DNG we write from a Sony raw carries
      only the file's lens name, which for some Tamron lenses finds an
      older model's profile where the raw finds the right one (PR 1065's
      review; worked out from the lens database, no real file tried)
- [ ] A lone +inf or huge finite photosite on a linear float frame or a
      merge stays a white dot, since only NaN is repaired; on a mosaic
      it is left to the hot pixel pass. No fuzz target feeds float DNG
      samples, and no real float DNG holding NaN was tried (§1119)
- [ ] A Panasonic or Olympus JPEG edited before 0.11.0 (§608) has lens
      corrections on in its sidecar, found no lens then, and is now
      corrected though the camera mostly corrected it already: few
      pictures, but silent; a rule at the sidecar read (process under
      18, lens from the file's note, no EXIF lens) would keep them as
      they were (issue 343's review)
- [ ] A Panasonic raw whose custom white balance happens to record blue
      exactly equal to green loses its tint (the black and white fix of
      issue 984 takes the white from red alone); rare, and Temp and Tint
      mend it. Kept previews of such frames on a library a master build
      already opened are remade only when the edit changes
- [ ] Colored rims around bright stars: Defringe takes only part of them
      (PR 1203)
- [ ] Noise in clumps, left over (§1165): a pattern in one color alone
      over most of a noisy frame still passes for clumps and loses
      detail; heavily smoothed raws may fall under the level floor; the
      learned denoisers leave a green cast in the shadows at the coarse
      scale, which the raise about doubles; X-Trans and linear raws are
      not measured; no real high-ISO raw but the reporter's was tried
- [ ] Fujifilm's own lens tables (PR 1249, reviewed 2026-12-31): every
      older RAF edit offers the Lens reset, which on a file without
      tables only raises the level; a new RAF edit takes the new level
      even with no tables; a merged DNG whose .gcd is lost opens on
      lensfun though its tag has the tables; in-camera aspect modes are
      untested
- [ ] Noise in clumps, the learned tiers (issue 1199's four later
      frames, 2026-12-31): on an ISO 32000 frame Best leaves more coarse
      color in the deepest shadow patch after the raise than before,
      while brighter patches gain; holding the network's coarse color to
      the input's is the likely fix
- [ ] Noise in clumps, the lowered floor (§1165, 2026-12-31): the cache
      recipes were left alone, so a build of master from before it may
      keep edited pictures of a clumped frame until the edit changes;
      `white_noise_is_not_raised` runs at the loud level only; no scene
      pins the floor, only number checks; no real high-ISO raw of our
      own is in the survey
- [ ] A DNG's radial vignetting opcode (PR 1277, reviewed 2027-01-01):
      an HDR, a focus stack, and `--dng` bake the correction in
      unmarked, so a lens profile's vignetting runs again on that file,
      as with gain maps (§962) but stronger; a hand-picked lens keeps
      its profile vignetting on such DNGs, so they are corrected twice;
      the lifted gain is held at the clip
- [ ] A body's brightness learned from the user's DNGs (PR 1010,
      reviewed 2027-01-01): Reset's original wipes the learned number on
      DNGs, so a merge of unedited frames counts as changed and Reset
      shifts its brightness; two matching raws are refused, and Library
      includes archive roots, so a backup archive stops the learning;
      Learned is already the denoiser's word and needs a translator
      context; a panic's text reaches the window; no lossy or linear
      Adobe DNG was tried

### Masks, fill, and models

- [ ] The card asked before each load (§1027): not run on a real card,
      Windows, or macOS; the hand tests on the 16 GB card are owed
      (the note's table says what each load asks); whether the next
      model reuses the last one's cached buffers is unmeasured; an
      encoder or UNet short beside a merge is still refused, and a
      decoder loaded short beside one can still crash as before
- [ ] A model on the GPU waits while the remove's UNet opens ahead, 9 s
      on an M5, and the wait cannot be canceled when the frame is left;
      a runtime that hangs on a lost device holds the turn for good (§961)
- [ ] `Gated::with` is public and can hand out a session outside its
      turn; an owned output kept past its session would release it
      ungated (§961)
- [ ] The remove's fill of a window past 4096 is softer than its
      surround, made at 1024 and enlarged five to seven times: the
      remove in tiles (the detail pass is in, §1109, and the fill is
      still softer than the photo)
- [ ] The reduced develop may show LaMa's kept fill until the full
      develop has remade it by the remove (§916)
- [ ] The models folder's move, what is left (§833): a kept file
      judged by more than its size; the old copies swept after a
      crash between the settings write and the deletes; a Cancel on
      the offer; a word when the settings would not save; the other
      workers' sessions dropped so Windows can delete every old copy
- [ ] A fill on a denoised frame still gets a little more grain than
      its surround (1.2x at two blocks on an overcast sky after §574,
      where the window's bins mix sea and rock with the sky): the
      quiet quarter of a mixed bin reads high on a denoised frame.
      The parked mosaic noise cap is under AI masks and fill (§398);
      a fill whose own grain exceeds the surround's (3x with the
      profiled denoise) wants smoothing, not grain. Harness in
      target/captures-2026-10-26/fill-grain
- [ ] The fill's level match past §447 and §448: the picture's own
      texture read past the window's 32 px margin so a pattern with a
      30 to 45 px period cannot move a correct fill; a contact shadow
      wider than the 8 px gap, which leaks; the middle's quadratic
      fitted with one octant left out and shrunk by that octant's
      error, so a sun's glow deep in a wide hole cannot move the fill
      2 percent at a spot; a shadow wider than the carry and shallower
      than the fit, still lifted 1 percent
- [ ] A thumbnail's and a strip picture's AI mask made again under
      the frame's fills, as the viewport's is: where a fill covers
      part of the shape the two can differ
- [ ] An AI mask made again under fills goes stale when a fill is
      remade at another size (512 against 1024), or when a fill that
      does not overlap the shape changes the picture it was found on
- [ ] WebGPU can still run unasked after an NPU fails to open or is
      let go mid-run, beside a nearly full card (§1029)
- [ ] An NPU that lost its race is not used when the card is short of
      the small load (§1029)
- [ ] Raise `DENOISE_PEAK_1024` from 3.85 to 4.2: best at 1024 is
      asked with 0.28 GiB of margin, not 0.5 (§1029)
- [ ] The denoiser's NPU paths and the command line's CPU fallback at
      tile 512 have never run on a real NPU or with the real network
      (§1029)
- [ ] A card that does not report its free memory (RADV, Macs,
      integrated GPUs) is never asked, so a full one can still crash a
      fill or a mask (§1029)
- [ ] ONNX Runtime's WebGPU provider corrupts the heap when a buffer
      fails to allocate, where an error would let our CPU fallback
      run: report it upstream (§1029)
- [ ] LaMa's asks are one card's and one driver's figures; with 2.2 to
      2.7 GiB free it now takes the CPU where the card used to do
      (§1029)
- [ ] A Fast fill losing the device on an integrated Radeon (RADV
      Renoir, 27 GiB unified): lost 4.5 s into the UNet's run, the
      fill left unmade; whether a tiled decoder or a UNet not kept
      open avoids it is not known (pixls, a tester's log)
- [ ] A fill too large for the card, refused before the card's budget
      is first read (§799): today that one waits for the walk
- [ ] A radial mask's outline drawn where it acts under a keystone: it
      is one ellipse through the center's two half axes, so its far side
      is off at a strong tilt; wants the ellipse mapped through the
      perspective (found at issue 291)
- [ ] The parts masks kept by a file's content hash alone: a save
      from another app that leaves the hash as it was (the same
      length, a change past the hashed head) finds the old masks,
      as the edit's pictures did before 0.14.0
- [ ] "Needs a GPU with WebGPU" said where the cause is the AI runtime:
      `on_webgpu` asks only whether the runtime offers WebGPU, so a
      processor without AVX2 or a runtime not yet loaded blames the
      card; a reason of its own wants new words (Facebook, 2026-12-17)
- [ ] The surface fill (§943) under a vignette with a sharp knee inside
      the hole: a little worse with the pass than the model alone
- [ ] The surface fill (§943) refuses a band of known picture thinner
      than about a tenth of the hole's depth, and the model's ghost
      stands
- [ ] The surface fill (§943) gains nothing over a rippled backdrop,
      where the band does not decide the surface
- [ ] A Fill whose window the crop cuts is made again at every crop
      change (§729), about 8 s each on a wide window; make it once
      when Crop closes, the old fill standing in meanwhile, and serve
      a kept fill again when the new crop only shows more of the same
      picture. Each crop tried also leaves a fill file of about 161 MB
      that nothing prunes (owner held the build 2026-12-22; fill
      report, 2026-12-22)
- [ ] The editor crashes inside the model runtime when the card runs
      out of memory under a generative removal that was let begin: the
      check passed with 7.7 GiB free for a need of 7.1, another program
      took memory before the load, and the failed allocation was not
      survived (seen 2026-12-22 on Linux, WebGPU). Each load now asks
      first (§1027), with no room kept beyond the need by the owner's
      choice; a runtime kept in a process of its own would survive
      the rest
- [ ] The log says which part of a kept fill's key differed when the
      fill is made again (fill report, 2026-12-22)
- [ ] A mask that fails for a tile is noted under the edit it was asked
      for, not the one read, so the newer edit's tile stays behind with
      no mark (read 2026-12-22, not reproduced)
- [ ] A frame can start waiting for a model just after it arrived, and
      then waits for the next fetch or a restart (read 2026-12-22, not
      reproduced)
- [ ] Kept masks and fills are named by the standard library's hasher,
      which promises nothing between Rust releases: use the denoise
      cache's hash at the next version bump (audit, 2026-12-22)
- [ ] Subject asks 6.5 GiB free, so an 8 GB card with a photo open often
      runs it on the CPU, about 14 s: profile its 5.9 GiB peak and
      shrink it (research, 2026-12-22; issue 889)
- [ ] The learned X-Trans denoiser's loads on the card are asked for by
      figures not measured on it (§1029)
- [ ] A Fast fill can stay on the CPU for a card that is short only of
      memory greycard itself holds (§1029)
- [ ] The evening of a large fill reads its box twice, so it is slower
      there; not timed on a quiet machine (§1041)
- [ ] A pointer resting on a history step can start a mask's model, and
      drops the edit's own learned masks where the step lacks them
      (research, 2026-12-23)
- [ ] Fill: the buffers left, about 90 bytes a pixel of the box, taken
      by tiles too; and a stroke's box cut into parts along its
      length, so a border is several small windows (§1041)
- [ ] Heal and Clone: their buffers follow the stroke's box as a
      Fill's did (§1041)
- [ ] Fill: an export short of the system's memory does not wait for
      it, as one short of the card does (§1041)
- [ ] Fill: where the card is short, LaMa's older fill made under
      another crop can be served, and an export of it is not marked as
      stepped down (§1041)
- [ ] Fill: the memory check sees no cgroup limit and counts no swap,
      and a small LaMa fill now needs about 1.2 GB available even on
      the GPU (§1041)
- [ ] Fill: one round the whole edge of a 300 MP picture still needs
      about 32 GB; the crash mark's tests are unrun on Windows and the
      Mac; nothing tried in the app or on a real card at landing
      (§1041)
- [ ] Fill: where noise varies across the frame, as after a
      vignetting correction, a fill can get too little grain
      (2026-12-25)
- [ ] Fill: a hole along the whole top or left edge can drift in
      level; try turning the window over before adding a margin
      (2026-12-25)
- [ ] Fill: one level gain serves the whole hole, so a fill crossing
      bright sky and dark ground can stay a little dark in the sky
      (2026-12-25)
- [ ] Fill: the level match still stands down on many textured holes
      at a frame's edge (2026-12-25)
- [ ] Fill: export LaMa again without the spike at its first pixel,
      and drop the margin that hides it (2026-12-25)
- [ ] Fill: borrowed detail can leave a trace of a second outline on
      brick.
- [ ] Fill: water and mixed snow and rock still come back soft where
      little detail is borrowed.
- [ ] Fill: heavy grain of a coarse kind, as a denoise can leave in
      lifted corners, may still be borrowed as texture; it looks
      harmless.
- [ ] Fill: some fine texture is judged smooth and gets little or no
      borrowed detail (low-contrast or noisy stucco, grass in shade,
      fabric or fine sand filling the frame); the noise figure reads
      texture that fills the frame as noise.
- [ ] Fill: faint scuffs on snow in a noisy corner lifted three times
      or more; one noise reading for the whole window is too low for
      the corner.
- [ ] Fill: no test holds the engine's passing of the noise figure to
      the borrowing, nor the roughness comparison between places.
- [ ] Fill: in lifted plain-sky corners the fill's grain is weaker
      than the grain round it.
- [ ] `cargo clippy -p greycard-ai --all-targets -- -D warnings`, that
      crate alone, stops on two one-armed matches (`depth.rs`,
      `fill.rs`); the workspace run does not see them.
- [ ] The real-model LaMa tests pass and then their process dies on
      exit, in Dawn's teardown called from ONNX Runtime (§338); the
      app and the command line leave another way and do not crash
      (2026-12-25)
- [ ] Corners: quality by angle: good at 2 degrees; at 5, soft on
      buildings and close foliage; at 10, murky on them and on grass,
      with joints on wires and a slight cyan in bright sky deep in
      the corner (§1054)
- [ ] Corners: a frame never opened, one the switch was pasted to
      among them, shows the camera's picture in the grid until it is
      opened, even with its strips on the disk; ask for the reach
      first, and read the strips kept (§1054)
- [ ] Corners: the strips on the card are not lent to a removal short
      of card memory, as the window's pictures are (§1054)
- [ ] Corners: where the card has no room for the strips the view is
      black while the export fills (§1054)
- [ ] Corners: a whole side is filled where the crop shows only its
      two ends; filling the shown parts alone would be quicker (§1054)
- [ ] After a round of fills that borrowed the window's card memory
      the picture stays in memory, 8 bytes a pixel, until the next
      develop, with the corners' switch off too (§1054)
- [ ] Corners: the memory asked is up to 0.7 GiB short at 100 MP and
      10 degrees when the strips are read from disk (§1054)
- [ ] Corners: untried at landing: a real card shortage and a real
      memory refusal, Windows and the Mac, saved previews against
      master's, and stepping, undo, and paste in the running app; no
      mark in an export's metadata, by the owner's word (§1054)
- [ ] Black and white in the viewport is up to 28 levels off the CPU
      under a rotation, with or without the corners' fill (§1054)
- [ ] An empty answer in the middle of a stroke costs two Undos: the
      first leaves the stroke's first point (PR 961, a review,
      2026-12-26)
- [ ] Two new learned shapes in one mask that both find nothing leave
      an empty mask under the first one's name, and a shape drawn next
      keeps that name (PR 961, a review)
- [ ] "Not now" on a download for a shape below one that removed
      itself leaves that shape listed, masking nothing (PR 961, read
      only)
- [ ] After an Undo brings back an earlier shape, the chosen shape's
      row stays at its old place, so the panel shows the neighbor
      (confirmed on master, 2026-12-26; masks are PR 1113)
- [ ] An Object asked for under Subtract, undone until its mask is
      empty, makes a Subtract first shape at the next press; a Sky's
      Pick with the Sky itself undone makes a new Sky without that pick
      (a review of PR 961; the same on master)
- [ ] The models' weights on an AMD card (§1080) are untried on a real
      Radeon: the Discord reporter offered to run a master build with
      Resizable BAR off; the fault is to be reported to ONNX Runtime and
      Dawn; an Intel discrete card stays as it was, since its kernel
      driver gives no free-memory figure; and a mask model held on the
      card leaves a later remove less room (83 s against 75 s, one run
      each)
- [ ] Log each model call's time, as the AMD report had to be timed by
      hand (§1080)
- [ ] New mask pressed while "finding the people..." is still working
      drops that part and leaves the message up (a review, 2026-12-26)
- [ ] Undo of a preset that replaced the masks can leave the preset's
      brush size on your own Quick Brush mask; only the next stroke is
      affected (a review of §1079's follow-up)
- [ ] A Quick Brush size changed just before its mask is deleted is lost
      on Undo: the mask comes back with the size last saved
- [ ] Joining two copies of a sidecar, one with its history compressed
      and the other saved later with only a new brush size, keeps the
      old size; the later copy's settings should be carried over in
      `join_line` (a tried fix is in the review's files)
- [ ] The golden ids have no edit with a Quick Brush, so nothing pins
      how one is written or its state's id; add one at the next schema
      bump
- [ ] Subject on an ARM64 CPU, leftovers (§1083): nothing has run on
      ARM64, so a tester's Subject, Background, and People masks are the
      proof (issue 1068); CI has no ARM64 test leg; the user guide and
      README say AI features run on the CPU there with no word that it
      is untried for each mask; the option goes when the runtime reaches
      1.31, which fixes the fusion itself
- [ ] A Best fill at a scale of 1.00 is still a little softer than its
      surround; the borrowed detail tried there with the real model
      (§1109)
- [ ] The borrowed detail of a Best or Fast fill has not run in the app
      on a GPU, nor with the real Fast model, and broken rock gains
      little (§1109)
- [ ] A kept fill remade after a cleared cache or on another machine
      comes with the newer detail and the export changes with nothing
      said (§1109)
- [ ] The guide's masks page says that a mask's Shadows and Highlights,
      added to the picture's, stop at the slider's limit (issue 1181)
- [ ] Three test processes of greycard-ai ended in a crash at exit on a
      5070 Ti after every test had passed (the unit tests and the remove
      tests, real model on the card; §1135's run), which fits the exit
      crash headless.rs describes; not checked without the fill change
- [ ] On lavapipe the learned X-Trans denoiser's balanced and best tiers
      fail with an ONNX Runtime error in a Conv (the ignored model
      tests; master does it too, the fast tier passes), and on a 5070 Ti
      processes that used the models often crash as they exit after
      their tests pass, old builds included (card runs of PRs 1203 to
      1206, 2026-12-30)
- [ ] Fill: on shared memory a Fast or Best fill is never refused,
      however short: the check before it counts its pictures, not the
      remove's 5.8 to 6.5 GiB, so a 16 GB laptop with an Iris Xe can
      still be killed when the row is pressed. Refuse it, or make it at
      512, where the system cannot give its peak even with all let go
      (issue 1237, §1041, §1111)
- [ ] The Masks list after PR 1105 (§1159): a painted Quick Brush picked
      up from its shape's row or pin turns the red overlay on, from its
      menu it stays off; removing a shape selects the one above and
      brings the brush up if that is a Brush; after undoing a shape's
      removal a Brush row can be selected with the brush down; no test
      steps frames with the brush in hand; keyboard focus in the list,
      and the guide's "Show mask" wording
- [ ] Adding a Color shape on a frame that refuses the change
      (read-only, or waiting on its shape) still takes up the dropper,
      with Film off and no shape; Esc gets out. Arm the dropper only if
      the shape stayed (PR 1011's review, 2026-12-31)
- [ ] A mask's shape actions (PR 1248, our fixes reviewed 2026-12-31):
      on a brush begun with Erase, the menu's Convert words are stale
      after a Subtract stroke until the next refresh (call
      `shapes::show_modes` when a stroke ends); a brush that cuts by its
      strokes still reads + Brush in its row
- [ ] The shipped presets and a mask that waits for its model (§1173,
      reviewed 2026-12-31): while a shape is being made the film holds
      the mask back but the finish does not, so a mask with both light
      and color shows half of itself for those seconds; no test runs the
      worker's own call with the real People model; nothing checks a
      preset's output for a not-a-number going into the finish (after
      glow, clarity, and dehaze) or entering `finish_pixel_output`
      before its clamp; the contributor's longer page for each preset
      (settings, stronger and weaker values, tips) is not in the guide,
      only a line each
- [ ] Parts found on each face enlarged (PR 1292, reviewed 2027-01-01):
      a face over about three quarters of the short side renders and
      encodes the whole full-size picture again though the preview is in
      hand; a small face's wider crop makes the neck fade longer in
      library pictures than in the export; nothing stops the work
      between faces, so ten faces on a CPU hold the worker over a
      minute; every test uses a stand-in model

### Develop tools and film

- [ ] The Light sliders over a film's print, leftovers (§1013):
      Midtones does not reach a face well over a dark frame's median,
      with Film or without (a fixed middle for a print, or §661's bell
      for every picture, which would move existing edits); Blacks'
      ramp reads the print's own luminance; Whites' target over a
      print is a rendered picture's, 3.27 stops over grey where a
      print's white is 2.47; the droppers read the print's pixel;
      the Whites pivot has no floor on a very dense slide; Whites
      tried on a real film's print
- [ ] A closed frame's thumbnail lays a film's grain at the reduced
      size, about 2.4 times rougher than the open frame's print
      reduced, so a tile changes look when the frame is left (§1009,
      2026-12-21)
- [ ] The film data's download (§915): the Settings line, if open
      while the start's read of the pack is under way, keeps
      Download off until it is shown again
- [ ] The film data's download (§915): a pack whose files pass but
      which does not read, as with a profile added by hand, fails at
      every click with no way out but the folder
- [ ] The film data's download (§915): refused where the cache
      folder takes no file lock, while a model's goes ahead unlocked
- [ ] A film carried by a preset or a paste to a machine that
      cannot print it is not shown or flagged in the panel; it
      wants words (§917)
- [ ] The library index's stored develop key takes the film as
      written, so on a machine with no pack a row read from the
      index alone misses until its sidecar is read (§917)
- [ ] The film is untested with masks, soft proof, and HDR output (§917)
- [ ] A base missing from a preset or a hand-written sidecar is
      matched at each develop and not written back (§911)
- [ ] The film's keys: a key salted in the instant between the
      start's read answering and the flag's set misses the re-read
      until the reducer re-keys it (§917)
- [ ] The film on the GPU, what §928 left: the unfolded path for
      an encoded output with glare or the unsharp mask (declined to
      the CPU today), and the tables held by the model's parts in the
      engine (6.6 MB uploaded again each print)
- [ ] The film's GPU print is unmeasured on an integrated card: on
      lavapipe a submission ran 313 to 615 ms against the 250 ms
      budget while the rates were learned (§928)
- [ ] The film shader reads cell 0 for a NaN coordinate where the
      reference returns NaN; unreachable while the scene's entry
      turns a NaN pixel black (§909)
- [ ] The film's grey match probes with the output's encoding off;
      a folded render with it on lands grey slightly off (§905)
- [ ] A `GreyFit` does not say which exposure it moves, so one
      matched for a print and applied to a scan goes unnoticed; the
      scanned clamp's direction and the match under the print's
      exposure compensation are untested (§905)
- [ ] The film meter's test values are worked by hand, not taken
      from a run of upstream (§905)
- [ ] Texture after its looser edge guard (§841): halos at a hard edge
      are 0.32 stops at +100 against 0.12 before, and a denoised deep
      shadow is doubled as before; a shadow fade like Clarity's would
      hold the second. Tried on wildlife frames, which the measurement
      had none of
- [ ] The curve's dropper under a mask: the picked tone leaves the
      masks out (`finish::pick`), so where a mask changes exposure or
      its own curves the point lands off the tone picked in the global
      editor
- [ ] Stretch's and Shear's sliders finer near zero: the range is
      ±140 for a Lightroom import's sake, and a hand's use is under
      25 (§803, PR 336)
- [ ] Structure's strength judged on real frames (§507): +100 reads
      as about Clarity +35; the gain is one constant (1.5; the review
      suggests 2.5 to 3, or epsilon 0.1 with 2)
- [ ] The film's data is one store for the whole process, so a UI test
      of a raw under a film cannot run beside the others; the Exposure
      and Light switch tests under the Film use a picture instead
- [ ] The Film tab on every frame (§982): a test that Shift+F opens it
      on a picture; the tool's translator comment and the Shift+F keys
      line name only the film look; NEGATIVE shows a drag handle where
      it is the tab's only section.
- [ ] The Negative's auto points (§983): a leak wider than the
      holder's edge band, or light through the film over 0.1% of the
      picture, still stands for the clearest film; bright detail
      smaller than a cell no longer sets the white; the grid is not
      mirror-symmetric.
- [ ] The Negative's grey line (§991) takes a warm light on a white
      ground for grey: a sunset or a tungsten room with little sky
      loses up to a stop of its warmth in blue, as the percentiles
      alone lose most of it; no cheap guard held in review.
- [ ] The Negative's grey line (§991) under a moving crop: the points
      still step when the only grey leaves the crop (0.9 stops in a
      forest with a 5% grey strip), and by 0.25 to 0.35 stops at three
      steps beside a wall of one hue; a frame that is one hue reads
      0.4 to 1.2 stops off in blue.
- [ ] A converted scan (TIFF) can want more warmth than a picture's
      Temperature gives: the slider stops at +70 mired (12000 K) and a
      tester's sheet stayed blue there (Discord, 2026-12-22). A wider
      range for a frame Negative converts touches the slider,
      `offset_to`, and the hold in the develop, and changes rendering.
- [ ] The Temperature's value on a picture is cut short at its end
      ("+70 mir...") in the panel.
- [ ] A TIFF has no stand-in while it develops, so the frame before it
      stays up under the new frame's name until the develop lands; its
      kept edited picture could stand in, or an empty ground.
- [ ] Film on a frame Negative converts prints the picture a second
      time; the guide says so, and nothing in the panel does (the
      owner held standing it down, 2026-12-22).
- [ ] A preset holds no feature level, so an older greycard drops a
      newer field without a word, as it does the film's amounts (§1042;
      format read, 2026-12-22)
- [ ] Dehaze turning a picture blue on a Qualcomm Adreno: ours by design
      or the same fault, not settled (issue 739)
- [ ] Hand tests owed for the default preset: an AgX default over an
      open folder, back to None, an import preset on top, `greycard
      export` against the window's, and a slow default (§1046)
- [ ] Hand tests owed for Film's Halation and Grain on real frames,
      among them a contrasty black and white print, whose midtones Grain
      at 200 can brighten (§1042)
- [ ] A film print draws a thin light rim along a dark ridge by itself,
      with Highlights at zero (§1043)
- [ ] A Heal's source picked by us is dropped if the repair changed
      meanwhile, which may be why some are saved with none (issue 861)
- [ ] The film data's download says why it failed in English, from the
      engine (film_fetch.rs), on the Settings line: the reason belongs
      in the log
- [ ] Someone with the film data and not its black and white stocks
      (§958) is told only in Settings, not in the Film tab
- [ ] The film's folded table for OkLCh into sRGB: ΔE up to 1.7
      between nodes at 33³ on the compression's creases, 0.27 at
      65³ (§886). Before that path is offered, a larger table for
      it, a smoother chroma limit, or no fold there
- [ ] Bloom on a lamp smaller than a reduced develop's pixel: the
      preview blooms it far less than the export (§874); gather
      before the Threshold, or leave it
- [ ] Lens blur's leftovers (§875): the Subject matte for hair; the
      depth made from the filled picture; under a mask; blades; a
      command-line export telling an open window's grid
- [ ] Lens blur's Pick focus hint gives no instruction as the other
      droppers do (§875)
- [ ] Film: every stock shares one crystal size, and only the layers'
      curves are the stock's; for the grain rebuild (§1042)
- [ ] Film: a mask's Grain at -100 does not remove the film's own
      grain (§1042)
- [ ] A window export records an unedited raw's start, so it no longer
      follows the default preset or the lens switch, though it counts
      as unedited (§1046)
- [ ] A preset renamed by hand on the disk, or on another machine, is
      no longer the default one: the setting names its file (§1046)
- [ ] Film: the quick print shown after a click on a slider, or a drag
      developed in full, has weaker grain than the whole print.
- [ ] Film: a held print's grain is about 15% weak at exactly half
      size (the scan's unsharp mask); within 6% at other sizes.
- [ ] Film: on a slow GPU, leaving a photo before its whole print lands
      can leave its tile on the camera's picture until made another way.
- [ ] Dehaze at +100 turns the sky bright cyan on a second Adreno X1-85,
      under DX12 as under Vulkan: the same photo under --cpu-ops tells
      our math from the chip's (issue 951)
- [ ] The Film tab on a JPEG or TIFF shows NEGATIVE alone and does not
      say that FILM needs a raw; it wants words (issue 1093)
- [ ] Four lines (§1088): levels drawn on two facades of a corner are
      still accepted with a wrong answer about as often as before, the
      hints are provisional words, and no real photo was tried
      (2026-12-27)
- [ ] Heal (§1094): a long stroke drawn tight to its blemish takes on
      its color inside the soft edge; leave the inner half of the soft
      edge out of the blur's weight, as the rim does (not tried)
      (2026-12-27)
- [ ] Heal (§1094): a stroke over something very bright, foliage against
      sky, can blow out there (8 of 914 clean strokes visibly worse);
      small repairs cost about twice the time; two older tests use the
      test-only `low` and no longer check the whole Heal (2026-12-27)
- [ ] Light's Auto with no film almost never sets Blacks: with no fully
      dark pixel it reads the -16 floor and the answer rounds to zero
      (`auto_light_on`) (2026-12-27)
- [ ] Light's Auto under a film (§1093): the grey table ends at -5
      stops, which caps a slide's Shadows near +0.58, and Whites reaches
      its true aim only if the press knows the print's real colors,
      which needs the film's model (2026-12-27)
- [ ] Film's Format (§1122): its words are provisional; whether the
      history step names the format, as "Film filter red" does; whether
      6 × 9 stays beside 6 × 7; and whether Film picks a larger format
      by itself when first switched on for a picture over 10000 px. The
      CPU print takes 1.1 to 1.4 times 35 mm at a panorama's pitch; no
      real stock, real card, or 244 MP picture was tried
- [ ] Desqueeze leftovers (§1130): a desqueeze along the other side, for
      a tall panorama, a lens turned in its mount, or a near-square
      frame; the grid's camera preview shown desqueezed before the
      edit's own picture is made; paste and sync of Lens from a frame at
      Off clear a frame's desqueeze; not tried on a real anamorphic raw,
      a real card, or by hand; the viewport maps, cull sizes, the
      backslash and beside views, and the pp3 and Lightroom paths were
      read, not tested
- [ ] The film print's blurs through shared memory, set aside in §1134
      as slower on lavapipe, ran about 10 % quicker on a 5070 Ti (a
      whole 24 MP print 72 against 80 ms): worth reopening, timed on
      real cards only
- [ ] A film export on the GPU differs from --cpu-ops in scattered
      single pixels with grain on (12,000 of 305 million samples past 1
      % on a 102 MP frame; it looks like grain tipping, not proved, and
      predates §1134)
- [ ] In the crop's 16 px band outside each side a slip of a pixel or
      two resizes the crop, since handles have no drag threshold, and a
      click there neither zooms nor opens the frame menu; a draw dragged
      back to its start leaves the smallest crop (§1137's review)
- [ ] The crop's new draw, turn, and resize cursors (§1137) and its
      drags were never tried by hand, on a touchpad, on a Mac, or on
      Windows
- [ ] Film's format by size (§1139): the default preset for new edits
      never picks, so a film in it is 35 mm at any size; a 35 mm film
      pasted onto a frame at a larger format no longer takes it back to
      35 mm, since the file leaves 35 mm out and cannot say it was
      meant; the 3.5 µm limit behind the sizes was worked out, not
      judged by eye on a real panorama
- [ ] In Cull, switching Film on over a frame that has its own film,
      when the last-opened frame has none, replaces that frame's stocks
      with the defaults (panel/cull.rs control_over_frame; found by
      reading in §1139's review, older than it)
- [ ] Light's Auto over a selection (PR 1256, reviewed 2026-12-31):
      frames behind a stack folded during the run are skipped and said
      to be missing; the press reads every never-developed raw on the
      window's thread; offline frames count as failed; Auto for
      `greycard export` was to be looked at once it is in (issue 896)
- [ ] Perspective lines that stay to be edited (PR 1278, reviewed
      2027-01-01): the ROTATE and PERSPECTIVE sections' own resets do
      not clear the lines as Reset all does; Four lines after Verticals
      takes the old pair as its first two with only "Now the next line"
      as a cue; a line's handle can cover a crop handle under it;
      untested together with Auto vertical (PR 1275)
- [ ] Light's Auto over a selection (PR 1256, our commits reviewed
      2027-01-01): while the ISOs are read presets, pastes, and a
      frame whose sidecar is still unread wait, with no Stop and no
      give-up, so a dead mount holds them; Swap with the original during
      the read is not seen as a change; a raw offline at
      the press and back before the reads land, or whose ISO read
      failed, is developed at the default denoise strength, which is
      then seeded for good; the hover also shows over the export queue's
      view, where the press does nothing; no test for a folded stack or
      a large selection
- [ ] A negative's tone range key (negative-range-1, reviewed
      2027-01-01): `FILM_LIGHT` is missing from `keys_made_under` in
      greycard-edit-io and from its test's list, so a later raise of it
      alone leaves old keys in the index; Midtones, auto points, and a
      mask's slider are tested through the predicate only, not the key;
      the render gate has no case with a Negative, so it cannot see a
      change like PR 1207 move pixels

### Library, sidecars, culling, and search

- [ ] An offline folder looked for until its drive is back, leftovers
      (issue 877): a launch look that finds a root online after a read
      marked it offline walks it but leaves its tiles dimmed until the
      browser is rebuilt (as before the fix; give `take_launch` what
      `take_built` has); a watcher build trusts a look made before
      its watches were set, so a drive gone meanwhile is brought back
      for a moment; a mount folder that stays, empty, when unmounted
      reads as online; a look that never returns delays noticing a
      share; the hand-off to the event loop and real mounts on macOS
      and Windows are untested
- [ ] A focus bracket's run (§910) is still split by a picture of
      another name beside a shot, and by a camera HEIF of the same
      name: the same-name JPEG, TIFF, and PNG are passed over (PR 1217)
- [ ] On a slow share the list's read still reads sidecars for
      files with no row, with no time limit, and waits on the disk
      before the index's rows show: rows first, the disk after
      (issue 615; the folders' and the open frame's looks are bound)
- [ ] A list read resolves each new folder's mount by reading the
      mount table again, a few hundred ms at launch on a big library
- [ ] A pass set aside for saying nothing keeps reading while new
      passes start on the same mount, several walks on one slow
      share at once (issue 615)
- [ ] After a pick on a share (issues 615, 648): a picture file
      (TIFF, JPEG, HEIF) still keeps the picture before, as its local
      preview is not asked; an offline frame's open starts no
      stand-in; the Navigator keeps its last image while the view is
      empty; the strip's thumbnail is not used as a stand-in; a
      hidden row waits empty though its picture is held
- [ ] A sidecar deleted by hand on a share, of a frame the index
      has one on record for, is refused until a pass clears the
      row, a marks-only frame now among them; a pass takes a
      share's stale "not found" for gone, with no listing check
- [ ] The sidecar joins in `archive.rs` and `sync.rs`
      (`save_unchecked`) read and merge on their own, past
      `rows::take`'s guard: to be read against a sidecar out of reach
- [ ] A rename over a sidecar another program briefly holds is
      retried on Windows only; a Mac on a share may want the same
      for EBUSY, EACCES, and EPERM, once a log shows it (issue 605)
- [ ] The fallback from F_FULLFSYNC to fsync covers three error
      codes; a share that refuses with another fails the save at
      its flush (issue 605)
- [ ] A sidecar deleted on a network share still refuses its frame
      until a restart; only a local disk is sure enough of "gone"
      to open it as new (issue 603)
- [ ] A staged sidecar write left by a crash (`.NAME.gcd.PID-N.tmp`)
      is never cleaned up, and holds its frame refused once the
      sidecar is deleted; removing it wants a per-platform check
      that the process is dead (issue 603)
- [ ] The watcher ignores a `.gcd` deleted, and a refused frame on
      screen is not read again after the launch pass (issue 603's
      review)
- [ ] A rating joined by time lets a machine whose clock runs ahead
      win with its older rating (issue 603's review)
- [ ] A Lightroom root at the path the catalog names is taken on one
      sampled file being there, with no check of sizes; the guess's
      size check would turn down another library at a reused drive
      letter (issue 497's review)
- [ ] An edit's pictures made from bytes since written over can be
      kept: a save that changes a file only past its hashed 64 KB head
      at the same length, landing while a keeping or a reduced develop
      of the old bytes runs, leaves the old picture in the grid and
      the strip until the edit changes. A "let go" count per path,
      raised under the cache's lock and checked at the store, every
      stat outside it (§635)
- [ ] A kept picture of an angled edit sits up to a quarter pixel off
      the full develop: the reduced develop rounds the frame's size at
      its own scale (`frame_of` in `edited_pictures::make`) where the
      export rounds at full scale, so an odd full size gives a
      different span. Frame the reduced picture over the full frame's
      span. Exports are exact; found on issue 145's review
- [ ] The RawTherapee sheet: a menu entry back into it for a folder
      already answered, and its frame list laid out lazily rather than
      capped at 200 (§340)
- [ ] Lightroom catalog import follow-ups (§337): a catalog row for a
      camera's JPEG beside its raw mapped onto the raw's frame (wants
      a catalog made with JPEGs as separate photos; none held has
      one); a Flip carried, not counted (the Upright transforms are,
      §789); a camera rule passing some cameras carried once the
      filter has a union of terms; a root guessed from a folder
      holding part of a shoot
- [ ] The camera's focus point, the rest (§688, §692): Nikon DSLRs'
      viewfinder points, which need each body's grid; Sony compacts,
      Pentax, and NRW; older Canons' AFInfo and Canon DNGs; Fujifilm's
      exact middle, refused unless a face holds it; the point through
      the lens correction; in-camera aspect and crop modes, refused
      today; among several
      areas in focus the nearest the frame's middle is taken, where a
      face or the largest cluster would be better; culling can show
      the point, and the focus score can be taken there
- [ ] Three copies joined in some orders leave a turn owed that
      another order clears: the meta join keeps the newer copy's
      stamp where both hold one value, and loses where a turn came
      from (§764; 2 walks in 400)
- [ ] ART's `.arp` profiles, what the reader leaves: its black level
      (a slider of ±2, times 2000 of RawTherapee's) and its Saturation
      tool named, not carried; the offer and the sheet say RawTherapee
      for a folder of `.arp` alone, which waits on words
      (pixls, 2026-10-24)
- [ ] The camera's stars, what §776 left: with sidecars off and a
      library from before, a row that a sidecar or XMP rates has its
      raw's head read at every listing, which a pass reading every
      empty row once would end; a frame with neither row nor sidecar
      has its head read twice, for the stars and for a lift (§775),
      which one read in core could serve; a load that read the stars
      does not hand them to the index
- [ ] A root looked at again (§787), what is left: a read that never
      returns, files failing one by one, and a disk that drops while
      nothing reads it. The log from issue 329 showed none of these
      (§788)
- [ ] A thumbnail answer older than the tile's, what is left: where a
      frame sits in two cells (the export queue's view) the frame's
      shared marks can still be set by the older cell's answer, and a
      develop's own picture written into a tile is not stamped.
- [ ] A file given up on a share, what is left (issue 329): the list
      is the session's, so each launch waits out its files once
      (about 40 s each), and keeping it needs a column; no command
      tries one again, only a change to the file or its root taken
      out and put back; a root kept in another form than its
      canonical one is not forgotten with its files; a file that
      changes while even its stat goes unanswered is not read that
      session; a given-up HEIF's head is still read each pass; and
      the tests' 300 and 500 ms limits, tight for a loaded Windows
      runner
- [ ] The window's status kept as the root it is for, not as text,
      so two roots of one name do not take each other's words back;
      and the window's own folder pass set aside told as a root's
      is (§788)
- [ ] Clear history, what is left (§760): on every selected frame;
      and a copy that synced between a clear and its Undo keeps the
      steps cleared (discussion 167)
- [ ] The undo's develop test on a raw under a film is untested (the
      outcome hangs on the film pack's state), and the neighbors'
      `same_base` in the browser is another hand-kept list: `lift`,
      `own_render`, and the display curve are not compared (issue 634)
- [ ] A share that answers the launch's look and then hangs in the
      listing still holds the start; the launch's listing off the
      main thread, as a folder opened later is (issue 641)
- [ ] A root that is another program's package, or lies in one, is
      absorbed by a parent root added later: its rows are forgotten or
      go stale by the order of things, and no walk reaches it again;
      refuse the absorbing (needs words), and the same staleness holds
      for a frame opened by hand in a package (§920)
- [ ] A Compare tile read too early (§1017): a develop that ends
      during a tile's first read, or while its second read is in
      flight, can leave the tile on the camera JPEG until it leaves
      the tiles and returns; the resend of the worker's tiles does not
      ask again for a develop the pool turned away meanwhile; after a
      failed second read a click on the tile no longer retries; no
      test for a develop ending mid-read, a waiting read dropped by a
      new list, or a filter change with a stale develop through the
      real pool; the extra read's cost on a slow share is unmeasured;
      not tried by hand in a window.
- [ ] Compare on Developed, never-edited tiles (§921): a raw with a
      Lightroom XMP not yet taken shows our default, not Lightroom's
      edit; a change of the lens default leaves the tiles on the
      camera JPEG until the next step; and stepping through
      thousands of them can push edited frames' kept pictures out of
      the cache
- [ ] The keys' string (`keys_made_under`) is a list kept by hand: a
      new highlight fill version changes keys without changing it, the
      clear passes over a version's own key, and the index keys a film
      edit without asking whether the pack is there. All are guesses
      only for a frame whose sidecar is out of reach (a review,
      2026-12-21)
- [ ] A move back from rejects, for a frame not opened: an XMP made
      there has no orientation and no shifted dates until the next
      full save, and a frame with no sidecar whose reject is only in
      its XMP gets nothing written (a review, 2026-12-21)
- [ ] Read 2026-12-22, not reproduced: a save kept through a move that
      then fails says nothing
- [ ] Read 2026-12-22, not reproduced: Quit from a Mac's menu skips the
      last retry of a failed save and a followed frame's write
- [ ] Read 2026-12-22, not reproduced: moving rejects, Move back, moves,
      deletes, and a look's rename wait on a hung share with no limit
- [ ] Read 2026-12-22, not reproduced: Forget missing drops collection
      references to frames on an unplugged drive that is not a root; it
      wants the prune's rule for a drive away against a folder deleted
- [ ] Read 2026-12-22, not reproduced: accented names do not match
      across Unicode forms, and a name given in another case can make a
      second row
- [ ] Back from Develop to Compare (§1019): when a compared frame was
      filtered out meanwhile, Compare opens afresh, steps to the next
      frame, and leaves the selection at that one frame; the zoom is
      still kept in several forms
- [ ] An XMP owed to a frame is owed only in memory: rate a photo
      while its XMP is held, have another program add a tag, restart,
      and the read takes the old rating over ours; keep what the XMP
      said, or an owed flag, in the `.gcd`
- [ ] A moved photo's owed edit is never given up when its old folder
      is gone for good, which keeps a Lightroom develop out in the
      window and fails every command-line export of the photo, and the
      log does not say how to clear it; a deleted folder cannot be
      told from a drive not mounted (0.15.1 review)
- [ ] An XMP orientation that mirrors the photo is written over by our
      save, unlogged: leave the property when it cannot be compared,
      or log it
- [ ] A turn another program made on the open photo shows only when
      the photo is next opened
- [ ] An older build that rewrites a `.gcd` while another program's
      turn waits drops the mark, and our next save goes over the turn
- [ ] An aside left behind by a move, and a copy cut by a crash (a
      temporary name, then a rename that replaces nothing), are not
      tried again as a sidecar now is
- [ ] Hand tests owed for the XMP merge and the sidecar retry, with
      darktable or digiKam on copies; nothing was run on Windows or
      macOS
- [ ] A folder opened through a link while frames move into it shows a
      moved frame's old edit until reread; the edit is still written
- [ ] A new photo imported under a name a deleted frame's sidecar
      still holds opens with that edit and rating when the index is
      off or the old photo is forgotten; a camera JPEG beside a
      deleted JPEG's sidecar and the import's backup copy are
      unchecked; a raw whose bytes changed after indexing comes back
      from the card with a new name
- [ ] While another program holds a frame's XMP open, the frame's edit
      is not saved either, nor is any later save of it until the XMP
      is free: chosen, and waits on a decision before it changes (read
      2026-12-22, not reproduced)
- [ ] A quit while another program holds the library's lock leaves a
      move or delete unwritten; a frame moved out of a folder left
      empty then keeps its old row, and the next launch adds a second
- [ ] A saved frame's row that the library's lock keeps out for five
      seconds is only logged, and waits for the next pass over its
      folder
- [ ] A sidecar past 256 MB is written whole with a log warning but is
      not read back; the largest seen is 5.4 MB
- [ ] The command's Lightroom import writes four sidecars at once
      everywhere: give it the window's sixteen on local disks (the
      mount check is in greycard-ui) (§1040)
- [ ] The Lightroom import reads one raw at a time: try several on
      local disks, which wants a spinning disk to test on and more
      memory (§1040)
- [ ] Sixteen sidecars at once is timed on NVMe only: time a spinning
      disk, a USB disk, and an SD card; the mount check's macOS and
      Windows sides are type-checked only (§1040)
- [ ] A `.gcd` deleted while its frame is loaded is written back whole
      at the next save (§1041)
- [ ] A rejects folder already named `Rejects` is not recognized on
      Windows or macOS, so Move back refuses its frames (read
      2026-12-22, not reproduced)
- [ ] A move whose source will not go can leave a second name for the
      file, unsaid, on a volume with no rename that refuses to replace
      (read 2026-12-22, not reproduced)
- [ ] A pass over a local folder can wait without limit on a hung share,
      when it asks whether a moved file's old copy still exists there
      (read 2026-12-22, not reproduced)
- [ ] An archive write owed to a frame whose whole folder was deleted
      outside greycard, or whose copy was never known, waits for good
      and stays in the status line's count, forgotten or not. Forget and
      `--prune` keep owed writes on purpose (§244): a sidecar left
      behind, or a moved frame, still needs them. The catch-up should
      drop one when the folder is gone under a root that answers
- [ ] The archive's catch-up does not check that the file at an owed
      path is still the same photo: with the archive away, a frame
      deleted and another photo given its exact path and edited could
      have its sidecar written to, or joined with, the old photo's
      archive copy (read 2026-12-26, not reproduced)
- [ ] A Lightroom catalog's damaged metadata table is read short,
      unsaid, so some titles and lens tilts are missing (audit,
      2026-12-22)
- [ ] A Lightroom import that fails after the sidecars, on one
      collection's file say, loses its report and skips the collections,
      stacks, and roots left: count the failure and go on (audit,
      2026-12-22)
- [ ] Swapping a version while the filter hides the frame on screen may
      leave Develop with no current frame (read 2026-12-22, not
      reproduced)
- [ ] A followed frame's second save, waiting behind a slow archive, is
      neither written nor noted if its list is left and greycard quits
      (read 2026-12-22, not reproduced)
- [ ] A look's rename can put an older copy of a sidecar over a rating
      given in the same moment, once the list was left (read 2026-12-22,
      not reproduced)
- [ ] A followed frame's save is dropped without a word when the index
      has no row for it (read 2026-12-22, not reproduced)
- [ ] Move back does not say when the reject flag could not be written,
      so the frame goes out again at the next move of the rejects
      (audit, 2026-12-22)
- [ ] A followed frame's local sidecar is caught up once a return, and
      not tried again when that write fails (§244; audit, 2026-12-22)
- [ ] Sidecar small ends: our own queued file kept as another program's
      copy; temporary names not opened as new only; a failed look for a
      sidecar taken as none when copying; a permanent delete that leaves
      a sidecar says so only in the log; Back up chooses the newer XMP
      by file time (audit, 2026-12-22)
- [ ] Move to the trash on a Windows drive with no Recycle Bin, a share
      or a USB stick: find out whether it refuses or deletes for good,
      and offer only the permanent delete there (Windows read,
      2026-12-22)
- [ ] The folder watch may stop Windows from ejecting a drive that holds
      a root (Windows read, 2026-12-22)
- [ ] Card times on FAT and exFAT move by an hour with the clocks on
      Windows, so a whole drive is hashed again (Windows read,
      2026-12-22)
- [ ] A drive that comes back under another name or letter is a new one
      to the library (Windows and Mac read, 2026-12-22)
- [ ] A share mounted inside a local folder is read with no time limit
      on Windows and macOS (Windows and Mac read, 2026-12-22)
- [ ] A photo moved with no row, and not read before a quit, is not
      remembered as owing its sidecar (0.15.1 review)
- [ ] Two photos of the same second, camera, and settings cannot be told
      apart when an owed edit looks for its frame, and a corrected
      camera clock makes one photo two (0.15.1 review)
- [ ] A moved photo that cannot be read for ten minutes is indexed with
      no edit owed to it (0.15.1 review)
- [ ] A photo rewritten in place that holds no capture time drops the
      edit owed to it (0.15.1 review)
- [ ] A program that clears an XMP field by leaving it out cannot clear
      ours, and a label given while XMP writing was off can be replaced
      (§1038)
- [ ] The XMP merge reads each marked photo's XMP once more; not timed
      on a share (§1038)
- [ ] Two failures to put files back in the archive's rejects are said
      only in the log (0.15.1 review)
- [ ] A Lightroom import's Write reads and counts the catalog again
      after Check, 9 s at 200,000 images (§1040)
- [ ] The index pass writes more than its share as a library grows:
      1.8 GB at 50,000 files and 9 to 10 GB at 200,000. A 64 MB
      write-ahead log made it about 20% quicker at 50,000, with a
      third less written (§1040)
- [ ] A shoot folder that is itself a link into a share is taken for a
      local one, so sixteen sidecars go to the share at once (§1040)
- [ ] Two machines with different default presets that each first edit
      their own copy of a frame join as two versions (§1046)
- [ ] How a range in the filter shows while the text holds a list,
      `focal:35,85` (§882)
- [ ] A sidecar removed by another program is walked as a folder gone,
      over a second each, and the index is not told the frame lost its
      edit; the watcher should know a sidecar's name (issue 714)
- [ ] The filter's Keyword and File type columns are still counted
      on the window's thread, 13 to 43 ms at 100,000 frames (§906)
- [ ] An `Indexer` dropped without `stop()` leaves its two threads
      waiting on each other with the library open. No product path
      does it; a `Drop` that stops would make it impossible
- [ ] The focus scores read the photo drive on three threads while a
      frame is being opened; on a slow drive they should wait for the
      open (a tester's log: opens up to 12.5 s; that the scores cause
      it is inferred, issue 889)
- [ ] A frame in a delete still under way can be opened, and ends in a
      file-not-found error in the log (issue 889)
- [ ] An index pass without `--prune` over an unplugged drive marks
      its frames missing
- [ ] The rows of a folder that is truly empty are never marked
      missing, so no prune forgets them
- [ ] `--prune` with no folder forgets the marked frames of an
      unplugged drive that is not one of the library's folders
- [ ] No prune forgets the missing files of a server or share gone for
      good, since its paths answer with an error and not "not there"
      (a `library forget <folder>` command was the lean, not built)
- [ ] A prune has no time limit on its looks at the disk, so a hung
      mount with missing files under it hangs the prune
- [ ] A row marked missing whose file is there but is no frame here (a
      HEIF in PQ or HLG) is kept by every prune
- [ ] The window takes a `.greycard` folder it cannot read for no sidecar
- [ ] Once a damaged list of the library's folders is replaced by a
      saved one with only some folders put back, a prune protects only
      those
- [ ] The Info card's size on Camera JPEG in the Loupe and Compare:
      it is left out there and shown on Developed, so the panel jumps
      by a line (issue 595)
- [ ] A file changed while a walk is stopped, after its row was written,
      stays as it was until the next full pass (§1073, reproduced at
      review)
- [ ] The index pass (§1073): no test that a row passed over by a
      resumed walk is not marked missing; a narrow race on a share could
      leave an edit's key stale (read only); a first pass that takes
      many Lightroom develops still lists the folder for each; untimed
      on a hard disk, a real share, macOS, and Windows
- [ ] An orientation that fails to read when a raw's XMP is first
      indexed is never put right by a later pass (older than §1073,
      reproduced at its review)
- [ ] The user guide promises a × on a waiting index pass in the jobs
      list; no code was found behind it (read only, not tried in a
      window)
- [ ] New folder's name check and the making of the folder run on the
      window's thread and can stall on a slow share: move them to the
      worker (PR 931)
- [ ] A Lightroom catalog imported again makes a second copy of a
      collection since moved or renamed: it is matched by set and name
      (a read of PR 1064)
- [ ] Two windows on one library: a collection's set or name changed in
      one is written back by the other's next save, which joins only the
      frames (a read of PR 1064)
- [ ] Lightroom import: a catalog that trips our own row, byte, or text
      limits says "too large to read" though it is most likely damaged,
      and the test `a_catalog_that_will_not_read_is_said_on_the_sheet`
      passes without the translated mapping (2026-12-27)
- [ ] The sidecar join's checks never ask that tombstones take only the
      states they name: a join broken on purpose to drop one more state
      passed them all; the trial assertion is in the 2026-12-27 fuzz
      review (2026-12-27)
- [ ] A folder renamed while greycard was closed is recognized only if
      the walk reaches the new folder within 10 minutes of finding the
      old one gone, so on a walk of hours a stack may not follow its
      folder: let a rename's halves wait for the walk's end (2026-12-27)
- [ ] A walk begun at a saved place (§1092): which of several identical
      copies takes a moved file's row and stack can differ from a walk
      from the root, and a share that does not answer at launch starts
      from its root (2026-12-27)
- [ ] Tethering's leftovers (§1100): nothing for Nikon or Sony has met a
      camera; Canon's "put back" trusts the camera's OK and does not
      read the value back; the probe's printing can panic on a closed
      pipe and then puts nothing back; after Enter only one
      computer-only file is waited for, so the second of a raw and JPEG
      pair can be lost; a short Nikon frame that ended well is kept and
      deleted from the camera though a second read was possible; an old
      bulb value can block a Nikon release; Canon's finish leaves the
      session open on a failure; a Sony's "NOT put back" for where
      photos go can be wrong; no deadline over a whole call; Ctrl-C and
      an unplug put nothing back; macOS's camera service and Windows's
      driver still stand between the probe and a camera
- [ ] Export's position rule falls back to a shared `IMG.xmp` where the
      window and the index do not (PR 1116's review)
- [ ] Rename version in the Loupe opens its sheet and refuses only after
      the answer, where New version is dimmed (a review, 2026-12-28)
- [ ] Lenses that still list twice after §1121: Tamron code names
      against full names, Leica "1:1.4/35" against "35mm f/1.4", a
      maker's name before a Fuji lens, Olympus and Panasonic
      abbreviations, and a bare "24-70mm f/2.8"; missing camera aliases
      belong in rawler
- [ ] The export name's {camera}, `make:` and `model:`, and camera match
      groups keep the file's own spelling, so a Canon JPEG may still
      group apart from its raw; `camera:R6m2` finds only files that say
      so; a camera or lens pick takes about 0.16 s at 300,000 rows on
      the window's thread, against 0.06 s for ISO (debug build, §1121)
- [ ] Stack undo leftovers (§1126): a Mac's Quit that comes inside a
      turn holding the state does not wait for the stacks' queued files;
      Stack on frames not yet indexed hashes the files on the window's
      thread; the undo history is bounded by 1,000 steps, not by size (a
      step over 5,000 stacks is about 4 MB); an undo also changes stacks
      in a folder not on screen, where a rating's undo skips frames not
      listed
- [ ] A sync, paste, or preset still waiting on its reads when the
      window closes is only logged; for a moment after a `.dcp` is
      replaced in place, a pick can still read the old one (§1127)
- [ ] Leftovers of the start with subfolders (issue 1190): Start in >
      Chosen folder with photos of its own opens from the disk with the
      switch showing off, though With subfolders is on; a start
      restoring a folder with subfolders shows an empty window while a
      slow index opens, and stays empty if the index read hangs for 60
      s, where it should open the last folder; a start whose last photo
      is gone and whose index fails, or has nothing under the kept
      folder, shows an empty window or folder, not the folder chooser;
      not tried in the real window, on Windows, on a Mac, or on a slow
      share
- [ ] Stacks found gone, leftovers (§1126): a session whose stacks
      writer thread would not start still drops a stack found gone
      without showing the list again, when a pass brings only revisions;
      a Lightroom import reads the stacks again without showing the list
      again (`took_up` in `panel/lightroom.rs`), so a stack found gone
      during it may stay on screen until the next relist; no test runs
      the real path from the writer through the event loop to the window
- [ ] Two roots of one name told apart in ROOTS by where each is, as
      Import's To does (PR 1212)
- [ ] An index too old to step up is rebuilt, but the rebuild keeps the
      old `versions` table without `edit_marks`, so row queries would
      fail; no released index reaches this path today, and it must be
      fixed before any floor is set (versioning measure, 2026-12-31)
- [ ] A version's turn still owed when it is saved or swapped (the frame
      could not be measured yet) is later made on the original alone,
      and versions.turn reads 0 until the first index pass after the
      migration; both need a sidecar format change (PR 1088's review,
      2026-12-31)
- [ ] A carried smart collection skipped for a column this build lacks
      is logged as a later build's, without the column's name (review of
      PR 1257, 2026-12-31)
- [ ] Outside sidecar changes (PR 1263, reviewed 2026-12-31), the two
      small ones we offered to take after its merge: our own paste or
      rating over more than 64 frames is heard as an outside change and
      reads the whole folder again; a moved frame whose .gcd is still to
      follow is reread without knowing that
- [ ] Import's To folder offered as a root (PR 1288, reviewed
      2027-01-01): the folder becomes a root even when nothing is then
      copied; with All roots open the end can say to open the folder
      where it should open it; no test covers All roots read again after
      Import is pressed
- [ ] A sidecar changed by another program (PR 1263, re-reviewed
      2027-01-01): every save of ours reads its sidecar again and the
      landing compares both copies as JSON on the window's thread, so a
      paste over thousands of frames could stall the window, unmeasured;
      the log says at info that another program changed the frame even
      for our own save; the note says a lost focus reads the frame again
      and the code does not; the separate drag flags have no test

### Merge: HDR, panorama, and focus stacks

- [ ] A panorama's cylinder axis is chosen from two span measures 5
      degrees apart: a hand-held portrait sweep that is short, tilted,
      and wobbling over about 4 degrees still takes the wrong cylinder
      and is refused (three frames 25 degrees apart, tilted 10, read
      499 degrees around), and a portrait sweep with `--reference` at
      an end frame is laid about 340 degrees around. Choose the axis
      from the plane the frames' optical axes sweep, as leveling fits
      it (issue 681)
- [ ] A masked DNG, the rest (§898): the outside painted white or
      left transparent, not only framed out; a turned crop in the
      file's packet honored (the camera frame has no angle); a DNG's
      DefaultUserCrop through the same frame; a frame under a tenth
      of the picture ignored; whether Lightroom's HDR merges carry a
      mask, which would cost them the automatic lens profile;
      rawler's own full-size mask decode at every open (about 1.8 s
      on a 110 MP panorama) skipped or reused; and the lens panel's
      "no profile for" on a merged frame, where a profile exists
      and is not applied by itself, which needs its own words
- [ ] A merge of camera-framed frames opens at the sensor's aspect:
      a merged DNG carries no maker note (§681)
- [ ] A focus stack's glow round a bright unclipped object, and the
      black middle of a dark object on a bright ground: the wider
      hold harmed crossing hairs and was taken out; its patch and
      scenes are kept (§747)
- [ ] A focus stack of X-Trans frames tested: `write_xtrans_dng`, as the
      HDR merge's tests use it, can now make the frames (§739)
- [ ] A noisy focus stack's faint texture: little is gained at four
      times the noise, and nothing in deep shadows (§740)
- [ ] A focus stack of two to five frames, or of coarse steps, placed
      blind to blur: the guard turns most of their links away, and a
      stack that is mostly blur stays 10 px out (§746)
- [ ] Phase 1's leftovers (§525): the CA fit taken from the frame with
      the most voting tiles rather than the reference, measured on a
      real bracket with a clipped sky (§529); the Highlights pull's aim
      at display white measured on a real bracket (§528); a noise model
      with the merge's steps in it for its readers; a faster Deflate in
      rawler, upstream (libflate does 30 MB/s a thread, §536); the
      per-frame learned denoiser at a first HDR merge, where today it is
      chosen by making the merge again (§537, §541); the measurement on
      a real tripod bracket
- [ ] Phase 2's leftovers (§530): a merge in strips so a panorama
      need not fit in memory (§1108; a 20-frame handheld set is refused
      only after its walk);
      a sphere; the uncropped canvas; the learned denoise on by default
      once the store offers the tier; the lock check against a merge
      started in the same microseconds
- [ ] Phase 3's leftovers (§612): the merge on a real handheld bracket
      and a hand-stepped focus stack once they are shot; the deghost
      ledger's seam where its hard rejection meets the soft one at the
      reference's clip edge; the budget's row boundary on a mover; the
      4σ test against the demosaic's correlated chroma noise
- [ ] A merge does not see a hard link to one of its frames: its check
      compares paths, where develop's also compares the files on Linux
      and macOS (PR 1036)
- [ ] A huge panorama is not checked against memory before it is opened
      or exported, only at the merge (§1108)
- [ ] A panorama refused for memory does not say that turning off the
      learned denoiser would help (§1108)
- [ ] A panorama's memory figures where the GPU shares the machine's
      memory (Macs, integrated cards) are reasoned, not measured (§1108)
- [ ] A panorama merge that is killed leaves its temporary folder, and a
      full disk is reported without the path (§1108)
- [ ] A focus stack takes a failed reading of free memory for the whole
      memory (a review, 2026-12-28)
- [ ] A panorama's memory on a Mac: the give-back between steps and
      its try have not run there (the log's GivenBack or Kept wanted);
      if Kept, a 24 GB Mac refuses the 223 MP merge under 16.6 GB
      free, and large buffers mapped directly would be the next step;
      the try's three goes have no test (§1108, 2026-12-29)
- [ ] Stack brackets (§1124): only Canon is checked on real brackets;
      Sony, Nikon, Fuji, Panasonic, and Olympus/OM rest on EXIF's word
      or the guess; falling brackets of several seconds are missed where
      the camera stamps the start; an even, middle-first set dialed by
      hand within about 2 s a frame is still stacked; a run has no
      cancel; the bracket fields are read from frame heads at each run,
      and keeping them needs a library schema step
- [ ] Merge memory leftovers (§1129): a merge too large even with the
      editor's memory let go still empties the shelf before it is
      refused; a batch of merges short of memory waits up to 30 s for a
      busy worker at each merge; a merge that panics leaves the window's
      merge queue marked as running, and later merges never start (read,
      older than §1129); the refusal is a plain text error a batch
      cannot tell from other failures; nothing was run on a Mac, on
      Windows, or on real raws over 10 MP
- [ ] An HDR merge of frames from different scenes is not refused: a
      failed alignment counts as unmoved and the frames are blended
      anyway (merge/mod.rs check_moved), which Merge to one HDR makes
      easier to reach; refuse, or ask, when the alignment fails (§1133's
      second review)
- [ ] The merge menus' look for brackets (§1133) was never timed on a
      slow share or a 5,000-frame selection, a read hung on a dead share
      cannot be stopped (the item stays Merge to HDR), and for about 150
      ms after a selection change the menu bar can show the old count
- [ ] The merges' own Lanczos warps may leave dark dots beside stars, as
      the lens step did; not looked at (PR 1203)

### Export and interop with other apps

- [ ] An export's encode and write timed in the log beside the
      develop's stages: about a second a frame at 45 MP is unsaid
      (issue 425)
- [ ] Dot Gain 20% as a grey export space, once its curve is compared
      with the profile it is named after (§751)
- [ ] An export's History record matched by the state's id, not by
      the edit as shown: a frame turned after it was queued gets no
      record today (history-step-back's reviews)
- [ ] The 35 mm equivalent focal length kept from HEIC sources, and
      carried by merges and stacks (pull request 454)
- [ ] `with_packet` writes an XMP packet's length as a `u16` unchecked:
      the fields' bounds keep it under 65,504 bytes today, and a guard
      would hold it there whatever is added (issue 498's review)
- [ ] A keyword holding `;` reads as two in Windows' `XPKeywords`; the
      XMP keeps it whole (issue 498)
- [ ] An export writes over only what it made, leftovers (§1024): on
      Windows a held rename is retried for up to 1.8 s without proving
      our stale copy again; a link that appears at a free name at the
      last moment is written through; the last-resort rename, on a
      volume with neither no-replace method, has a gap of two calls and
      is not logged; nothing run on Windows or macOS, nor on network,
      FUSE, or exFAT volumes; no test of the 100-try bound
- [ ] `greycard export` under Overwrite if changed adds a copy at each
      run that keeps no record (`--no-sidecars`, or a setting in place
      of the frame's edit); a refusal needs its words agreed (§1024)
- [ ] Two export names that differ only in how an accent is stored count
      as two in a set and are one file on a Mac: under Overwrite the
      second replaces the first (read 2026-12-22, not reproduced)
- [ ] An exported version with no usable name is numbered by its place
      in the set, so its file name changes with the selection (audit,
      2026-12-22)
- [ ] Edit in cannot start a program given as a Windows shortcut or a
      batch file (Windows read, 2026-12-22)
- [ ] After a panic while a file opens, the export queue's lens and look
      are still the failed file's (0.15.1 review)
- [ ] A command-line export with `--filter` stops the whole run on one
      damaged sidecar
- [ ] A frame with an unreadable `.xmp` holding a Lightroom develop
      not yet taken exports undeveloped (as before this work)
- [ ] `develop` does not see a hard link to its source on Windows: there
      the check still compares paths only (§1075 covers Linux and macOS)
- [ ] `greycard export --filter`: an unreadable filter's error names
      `--filter`, and the refused term is quoted (§884)
- [ ] A retouched export with no mark still goes with its raw where its
      folder's name is no longer the recorded one: renamed, remounted
      under another name, or exported through a link and opened by its
      real name (§972)
- [ ] The same where the record is gone: undone past and edited over
      with a later export elsewhere, Clear history, `--no-sidecars`, or
      the raw it was made from deleted before the other raw of its stem
- [ ] The same where an accented file or folder name is spelled in NFC
      in the record and NFD on the disk: needs a normalizer, which no
      crate of ours depends on
- [ ] A raw's short XMP (`IMG_1.xmp`) stays behind with a retouched,
      unmarked export when the raw moves (Move rejects, Move frames);
      Move back reunites them
- [ ] The delete confirm lists the folder once for each JPEG that
      changed while the sheet was open, on the window's thread: list
      each folder once (a review, 2026-12-26)
- [ ] Proposed: also leave a picture a sidecar records by name in any
      folder when it was not written within a minute of its raw; times
      would only ever keep a file, at the cost of camera JPEGs left
      behind after a copy that lost their times
- [ ] An unmarked JPEG export (Metadata: None) could take the raw's
      plain name if the library told it by the sidecar's record (§1052)
- [ ] An export written within a minute of its raw's own time shows
      folded under it until the index reads it (§972); likelier now
      the names match (§1052)
- [ ] The import's scan takes an export of ours named like its raw
      for the raw's companion: copied with it, not listed (§1052)
- [ ] A numbered export can take the plain name of another picture
      that is not a raw; numbers are kept for raws and versions only
      (§1052)
- [ ] Planning the names of a large set beside its raws is slow: time
      it again, and read a sidecar's recorded names once a set (§1052)
- [ ] The raw's own folder reached by a second mount or drive letter
      is not seen as its own, so the rule for other folders applies
      (§1052)
- [ ] `--no-sidecars` and command-line edits beside the raw add a
      numbered file each run; a list of the files greycard wrote, kept
      outside the sidecars, was proposed (§1052)
- [ ] An unedited photo's list of exports is not capped: a script
      with changing names grows it (§1052)
- [ ] Overwrite into another folder still replaces whatever has the
      name, a retouched export too; consider the proof of §1052 for
      any folder that holds raws
- [ ] Drop the editor's `--export`, `--all`, and `--version-name`;
      waits on a `--no-display-profile` for `greycard export`, which
      three of our tools need to move over
- [ ] JPEG XL lossless at 8 bits, which needs a control (§1053)
- [ ] HDR JPEG XL (PQ, HLG), opened and exported; waits on an HDR
      export (§1053)
- [ ] Judge color noise in a lossy JPEG XL under 99 on high ISO
      frames; jixel smooths what libjxl keeps (§1053)
- [ ] A lossless JPEG XL too big for memory is begun anyway (13
      times the pixels, 7 GB at 102 MP; about 6 times in sRGB,
      Display P3, and Rec.2020 since §1174): refuse it, which needs
      words, or encode in strips (§1053)
- [ ] A JPEG XL's Format row is two rows of three in the export menu
      and Settings, not yet seen on a screen (§1053)
- [ ] A cjxl effort 9 lossless file that names no level can be
      refused for the depth of its tree, the decoder holding it to
      level 5 (§1053)
- [ ] What a picture may hold is half of the machine's memory, not
      of what is free or a container's limit, for every format; and
      a JPEG, PNG, or TIFF opened by hand passes no such check (§1053)
- [ ] Tell jixel its LICENSE omits the JPEG XL Project's copyright (a
      public post, the owner's to make)
- [ ] One body shows as two cameras in the library's Camera filter, its
      raws under the tidied name and its JPEGs, TIFFs, and exports under
      the camera's own: tidy a picture's camera name at the index as a
      raw's is (`decode::cleaned_camera`), with a reread of the rows
      there (§1082)
- [ ] For the 0.15 line, §1082's engine test needs rewriting like the
      lens test beside it (no JPEG XL there, and the writer's older
      names): the pick applies clean and the test does not compile
- [ ] Overwrite answered in the export's sheet, and the file still
      written beside under a new name because we cannot prove the one
      there is ours: the notice saying so goes after 5 s; hold it for
      that one case (issue 1009's review)
- [ ] A failed export's reason on the jobs list can show a full path or
      the worker's panic text, as the status line did; `Set::record`
      copies the whole failure list for every frame, and a failed row
      holds its whole set until its × (§1118, read 2026-12-28)
- [ ] A failed export's row stays after the same frames are exported
      again and go through; the export card still says "(see the log)"
      where the jobs list now holds the reasons (§1118)
- [ ] Revealing an export (§1123): an export queue's run opens one
      folder, the first set's, at its end; an export begun in the moment
      the queue looks for its next set's files is counted with the
      queue's, so the wrong folder could open (read, not reproduced);
      Tab does not reach the export card's buttons; the frame menu's
      Reveal on Linux does not select the file; no real file manager was
      tried on any platform
- [ ] Export presets checked together (PR 908, reviewed 2026-12-31):
      where two would write the same file, a later one set to Skip
      writes nothing and says nothing
- [ ] Fast lossless JPEG XL (PR 1115, reviewed 2027-01-01): no test goes
      over 2,048 px a side, where the file layout changes, nor one of
      hard 0 and 65,535 pixels; comments and the note cite jixel 0.5.17
      or 0.6.0 where the pin is 0.6.1; memory at 102 MP unmeasured

### Speed and memory

- [ ] The shelf's pairs (§980): tests for `room_to_make` evicting two
      bases while pairs are held and for `pushes_out_where` popping a
      paired frame not kept (both mutations pass today), and a frame
      whose strength a sync changed served from its kept pair, not
      dropped
- [ ] On Metal one viewport variant (look table, profile curve, and
      gamut together) draws through the full shader, at the speed
      before variants; unmeasured. The cause reads as Metal's fast
      math, which wgpu 30 cannot turn off: ask wgpu for the switch,
      then drop the bypass (issue 620, PR 657)
- [ ] The sooner prefetch counts its 0.2 s wait from a quick small
      frame's develop, short for a much larger neighbor (§903)
- [ ] A sidecar of many snapshots or versions still costs a whole
      edit each at read, as its history did before §757; no cap, since
      a user can have many of either
- [ ] The settle's last long frames on a slow GPU (§753): the
      threshold search, the delta's read-back, the stages after the
      sharpen, and making the working set, each one submission still;
      and the shown picture held through a settle after the window let
      it go (about 0.8 GB at 102 MP)
- [ ] A preset or a sync reading a whole raw on the window's thread
      for its mosaic (§800)
- [ ] A rawler source built from a caller's own map (§800), so a
      sparse read needs no buffer at all; upstream
- [ ] The shelf on the laptop it was sized for (§755): rest and peak
      at 102 MP on 24 GB, measured (stepping grew the swap by under
      0.5 GB there, from 4.6 GB before, 2026-11-26); and whether the
      frame just left should always be kept where the budget comes to
      none
- [ ] The open frame is held twice, the CPU base beside its upload of
      full floats (1.2 GB each at 102 MP). Not dropped: a retouch, the
      learned masks, an export, a step to the next frame, and a lost
      device all read the CPU base, each paying a readback (0.3 to
      0.6 s at 102 MP on an RTX 5070 Ti) or a develop again (§758)
- [ ] An export leaves the window's device-kept points on the card
      (the sharpen guide's among them, §643) while its denoiser or
      removal asks for room; on a short card the release could drop
      them too, at the cost of the window's next develop (§646)
- [ ] The frame's limit of 200 megapixels, what is left: the detail
      bands frame at the same size, so an export just under it peaks
      near 10 GB (review, 2026-11-20)
- [ ] A picture past the card's textures, the rest (§683): unverified
      on Metal itself; its 1:1 is the reduced picture magnified, where
      tiles would show the real pixels; a card that takes 32768 still
      exports one on the CPU (`WANTED_TEXTURE_DIMENSION` is 16384);
      the learned models' own GPU side is unaudited for the limit
- [ ] A wide mean refused for want of memory stays per pixel until
      the next develop lands; ask again when the lend gives memory
      back (§802)
- [ ] The GPU dual's last traffic (§606): the mosaic goes up twice
      for the AMaZE dual (183 MiB at 45 MP), and the automatic
      threshold's search reads back the full detail result where the
      GPU's lightness would be a third the bytes, if its cube root
      can be held to the CPU's one-step bound
- [ ] The first open of a frame on a machine with no GPU: the
      demosaic (1.2 s at 45 MP) is most of a fresh base's 1.9 s on
      eight threads (§378, §386); with a GPU it runs there (§591, §606)
- [ ] The lens blur's longest submission on an integrated card is a
      third of a second against the quarter aimed at (§922): its
      strips mix kernels whose cost varies with the picture; a rate
      by kernel and size did not help
- [ ] A log of GPU submissions that names the ones over half a
      second and the unfinished ones at a loss, to say which pass a
      lost device was in (issue 434)
- [ ] Tests outside the UI crate still read the developer's own data
      folder (the engine's profiles, lens, and measure tests; edit-io's
      and the CLI's unit tests), and the UI tests still read the real
      config and cache folders; the UI tests' scratch data folder is
      shared by a checkout's runs, so a test that writes there would
      leak, and its path's length still moves the window's layout
- [ ] The tests' ad-hoc `temp_dir()` uses are not converted to the
      `Scratch` drop guard (`rawler_backend.rs` and others)
- [ ] The i915 error dump from issue 434 (Comet Lake, a 60 MP frame)
      shows the card hung inside one compute dispatch of ours, the
      context 30 s into its GPU time: one long dispatch, as §922
      paces against. It does not say which op; the reporter's log
      named the demosaic once, which §922 does not pace. Time the
      demosaic's batches on a weak integrated card
- [ ] A frame whose CA correction fell back to the CPU misses the
      learned denoiser's cache: the key hashes the corrected mosaic
      bit for bit, and the two paths differ in the last bit (issue
      694)
- [ ] The remove's UNet opened ahead while the develop before the
      fill still prints a film, the shelf not yet let go: 18 to 19 GB
      for eight seconds at 102 MP on 24 GB (§1014)
- [ ] The background's memory gate counts no graphics memory: a card's
      own limit can still be passed by several develops at once (§947)
- [ ] The worker thread's reads ahead, mask bases, and depth develops
      are not asked at the memory gate (§947)
- [ ] The open frame is not counted against the background's budget; a
      very large open frame leaves the background its full quarter
      (§947)
- [ ] A sparse read's buffer counts the file's whole length at the
      decoder's gate though only its pieces are touched (§947)
- [ ] Read 2026-12-22, not reproduced: a panic while a grid tile's masks
      are made leaves the tile waiting for the session and drops the
      open frame's base
- [ ] Read 2026-12-22, not reproduced: an out-of-memory error at a
      shader's first build is hidden, and the viewport stays on the CPU
      until a restart
- [ ] Read 2026-12-22, not reproduced: settings pasted onto a frame
      whose earlier edit is still being kept can leave the tile on the
      picture before the paste
- [ ] The masks cache on disk has no limit (§425), and cut-off
      `.partial` cache files are left behind
- [ ] Leaving three edited frames quickly can drop the second's kept
      picture, which is then developed twice (read 2026-12-22, not
      reproduced)
- [ ] Fills are held in memory for each variation tried until another
      file opens (audit, 2026-12-22)
- [ ] A shader variant's build catches validation errors only: one that
      runs out of memory is failed for the session, and in the
      build-at-once mode panics the window's thread (audit, 2026-12-22)
- [ ] A held lens or noise slider gets no reduced develop, as the Detail
      sliders do (audit, 2026-12-22)
- [ ] Subject took 2.5 s every time on one 61 MP frame; not looked into
      (audit, 2026-12-22)
- [ ] Thumbnails were quicker on 16 threads than on the 8 we choose, on
      one 32-thread machine (audit, 2026-12-22)
- [ ] A GPU lost across a sleep leaves greycard on the CPU until a
      restart (Windows and Mac read, 2026-12-22)
- [ ] A frame of the viewport takes about 1 s on a Qualcomm Adreno under
      Vulkan: a cheaper view while a slider is held, if DX12 is as slow
      (issue 739)
- [ ] A lens, profiled noise, defringe, or demosaic move remakes the
      base from the raw samples: a kept point before the lens would
      about halve a lens move, 0.38 s at 24 MP (audit, 2026-12-22)
- [ ] Each GPU stage before the base uploads its input and reads its
      result back, 53 ms a trip at 24 MP and 129 at 45: kept on the
      card between stages, about 0.1 s of a 0.35 s base (audit,
      2026-12-22)
- [ ] GPU pipelines are built on the worker at a control's first use,
      so the first develop is 0.96 s against 0.34 with a new driver
      cache, likely far more on DX12: build the common sets ahead on a
      thread after the first picture (audit, 2026-12-22)
- [ ] A film move takes the picture down, up, down, and up again, 0.08
      of 0.27 s at 24 MP (audit, 2026-12-22)
- [ ] A thumbnail decodes the camera's full-size JPEG, 57 to 78 ms of
      71 a file: a decode at a quarter or an eighth would make them two
      to three times as fast (audit, 2026-12-22)
- [ ] With Sharpen off the viewport's half floats are made on the CPU,
      26 ms against 14 with it on at 24 MP (audit, 2026-12-22)
- [ ] A mask's Clarity is made on the CPU the first time on a frame,
      0.15 s at 24 MP, then 12 to 58 ms (audit, 2026-12-22)
- [ ] The export's finish costs more on pictures with strong colors,
      likely the gamut roll's powf and log2f; the highlight inpaint
      copies the whole mosaic when nothing is clipped; the lens lookup
      runs twice a develop; Clarity with Dehaze on remakes the dehaze
      (audit, 2026-12-22)
- [ ] The first index of a local folder reads its files one after
      another, about 1 ms a raw: several at once, as on a share (§1040;
      audit, 2026-12-22)
- [ ] Read 2026-12-22, not reproduced: on unified memory, a removal's
      models stay held after the run
- [ ] A GPU op that runs out of memory outright (demosaic, lens blur,
      sharpen) tries again without letting the kept models go first
      (performance audit, 2026-12-24)
- [ ] A bench process crashes at its exit, its test passed, once a
      model has run on the GPU; seen twice, not looked into
      (performance audit, 2026-12-24)
- [ ] Lens corrections in one trip, what the review left: the memory
      comment is wrong under about 21 MP, a card short of the second
      picture uploads once for nothing before its trip each, and the
      same bits as a trip each are proven on lavapipe and an NVIDIA
      card, not on Metal (review, 2026-12-24)
- [ ] The older give-backs of model sessions do not look for the
      remove's UNet opening ahead on another thread when the Fill tool
      is taken in hand (§1014), and the film's and the denoise's, which
      does, leaves the moment its sessions are being dropped; ONNX
      Runtime's shared context has no lock. Have `prepare` hold the
      give-back lock for reading while it opens (review, 2026-12-24)
- [ ] A let-go of idle models remembered as no help stands for the
      session even when the same model has come to hold more: compare
      what the process uses of the card too (review, 2026-12-24)
- [ ] A film drag on a card short beside a kept model prints the quick
      size on the CPU until the slider rests; the drag's plan could let
      the model go too
- [ ] With a film on, a small print the CPU makes in a second or two
      has the models let go as readily as a large one, and each fill
      queued after may load the 4.7 GiB model again, 2 to 8 s; a least
      size could weigh the two
- [ ] With Film on, the whole print after a slider's release still
      takes seconds on a slow card (about 11 s at 60 MP on an
      integrated GPU), and a held move at 1:1 is still a whole print
      (issue 972)
- [ ] The held Detail sliders' short pieces (§1081) are untimed on a
      slow real card; if the handle still stutters there, hold Clarity,
      Texture, and Sharpen until the slider pauses (issue 972)
- [ ] The picture before the film kept on the card would save about
      a second a move on a slow card, for about 560 MB at 47 MP
      (issue 972)
- [ ] Slider speed on a Mac is unmeasured: Metal, and swapping on an
      8 GB machine, are still open for issue 972
- [ ] The index thread runs at the same CPU and disk priority as the
      thumbnails, opens, and fills, and does not yield to them; local
      files are read one after another
- [ ] A NEF's thumbnail reads the whole raw; read the preview in pieces
      as for a CR3 or RAF
- [ ] Segments on a frame with headroom still copies the whole frame for
      the CA fit when nothing is clipped (`without_headroom`, PR 1053)
- [ ] A denoise run ahead handed to the open that wants it, where today
      the open restarts it: a slow card can lose 30 s of work at second
      29 (§1076)
- [ ] A run ahead whose model load fell back to the CPU leaves that copy
      for the user's next denoise (`ai/card.rs`, §1076 review); and no
      test yet covers a run ahead with masks pending, fills due, or full
      quiet at the start
- [ ] A Denoise switch from the kept pair, leftovers (§1084): no gain
      with a highlight fill on, after a turn made while Denoise is off,
      or on machines that drop the pair (8 GB, 16 GB shared with the
      GPU); the last finished picture kept as the Original view keeps
      its own would make any section's switch and any undo instant, at
      360 MB on the card (issue 1067); not tried with a real X-Trans
      network or by hand in the window; the gates' seed has no ONNX
      library, so the worker's drop tests pass there without running
- [ ] A device lost after a develop is taken and before it is planned
      leaves the denoiser's pair resting until the next develop; memory
      only, no wrong picture (§1084)
- [ ] A mask row's throbber and the "Developing" bars still draw at
      every refresh while they show; normally seconds, but a model on
      the CPU can take minutes: put them on the jobs' clock (§1099)
- [ ] The stepped ring and bars (§1099) were not seen on a real screen
      or measured on a battery, a spinning disk, Windows, or macOS
- [ ] A list's read says folders "did not answer" when it ran out of its
      6 s before asking them: tell the two apart in the log (Discord,
      2026-12-27)
- [ ] While a pass adds files, the open root's folder tree is built
      twice a word and the first build is often thrown away; on a large
      library it may wait for the pass's end (§1091, 2026-12-27)
- [ ] Opening a roots view counts its frames on the window's thread,
      0.76 s at 400,000 files, for the "reading N frames" line; and a
      count's read that fails is not tried again until the next pass
      (§1091, 2026-12-27)
- [ ] A re-walk still makes about five disk calls a file and reads every
      XMP whole: answer "is there a sidecar" from the folder's listing
      we already have, and skip an XMP whose size and time match (the
      second needs them stored) (§1092, 2026-12-27)
- [ ] A long list (§1098): a re-read with changes still holds the window
      about half a second at 300,000 frames, and a filter change goes
      the same way; rows made only as they are shown would end it, and
      touches every reader of the thumbs. The status line's count before
      a roots view is read is 60 to 280 ms on the window's thread.
      Nothing was timed on a real slow disk, and the compare's fallback
      when no thread can be had has no test (2026-12-28)
- [ ] A fill short of shared memory: a session's first fill may load the
      UNet twice; an export on a Mac gets no room figure; 16 GB machines
      do not yet run one session at a time (24 MP is 1.7 GiB short
      there); none of it run on a Mac, the log's loads figure wanted
      (§1111)
- [ ] Delete look held while a rename is still removing the old files,
      so the old name does not stay in the list; a delete has no Stop,
      and a look of several files can be left with some if one is
      refused (§1125)
- [ ] A sync that moves the white balance reads each target's raw and
      `.dcp` on the window's thread; a look's rename rewrites the
      presets and the open sidecar there, and needs one ordered writer
      for those saves; requests queued behind a sync that waits on a
      hung profile folder wait too, up to 60 s (§1127)
- [ ] Shared memory leftovers (§1128): an export, a develop made aside,
      and a merge do not count the open frame or their own pictures in a
      model's room; off Apple's hardware the shelf is not counted in
      what the system could give, so a busy machine steps the denoiser
      down a tile before letting bases go; a denoise kept at a smaller
      tile is not looked for before the model is loaded; the next
      frame's denoise ahead of time does not run on shared memory; the
      models' peaks are one RTX 5070 Ti's, with no margin for Core ML or
      integrated GPUs, and want measuring on a Mac
- [ ] The trash in batches on macOS (§1149), what is left: never run on
      a Mac, so time 1, 10, and 30 frames on an external drive, and if
      Finder's time is by the file a batch of 32 can pass the two-minute
      Apple event limit and the status would name frames that then go:
      shrink the batch or size it by the last call's time; the archive's
      Remove rejects still goes one entry at a time (issue 1221)
- [ ] Held Detail sliders drawn reduced between half size and 1:1 (PR
      1139, reviewed 2027-01-01): the rule is the same on every card, so
      a card that kept up in full now goes soft while held, the finest
      contrast at 0.61 of the released picture at zoom 0.95; it also
      reaches tight crops and small raws; the grain bounds ran on Metal
      only
- [ ] Sync still reads each target's ISO on the window's thread
      (lay_shifted_over_targets in panel/sync.rs); Auto over a selection
      reads them through rows::after_mosaics since our commits on PR
      1256, and Sync could use the same read; while those ISOs are read
      there is no job row and no Stop, only the reading line

### Platforms, packaging, and code health

- [ ] On one Windows PC `dxcompiler.dll` sat beside the editor and
      FXC still compiled the shaders; nothing in the log says which
      compiler loaded or why DXC did not (issue 600)
- [ ] A display shader that fails to compile ends the run in a
      panic: the viewport's pipeline is made outside an error
      scope. A clean stop with a message wants words (§904)
- [ ] The Windows on ARM package ships no `dxcompiler.dll`, so it
      compiles with FXC always; untried there (§904)
- [ ] A Mac window closed full screen with no folder to reopen comes
      back windowed: the open dialog and the full-screen restore
      fire together
- [ ] On a Mac at 105% scale a glyph of a centered label sits a pixel
      off its row (`text_pixel_grid`), drawn with the system's face
- [ ] Slint asks the card for every feature it has, so wgpu warns of
      `MAPPABLE_PRIMARY_BUFFERS` at every start; ask only for what we
      use, upstream in Slint
- [ ] The join's fuzz target run under libFuzzer: only its checks
      have run, over mutated pairs in a test (§757)
- [ ] A zip install over a setup install on Windows leaves the
      setup's entry in Installed apps after the zip's uninstall (§684)
- [ ] Mesa 26.0.8's lavapipe on Ubuntu 26.04 kills greycard-gpu's
      lens test binary with SIGSEGV after its first test (CI,
      2026-11-07); 26.2.6 here passes. CI runs on ubuntu-24.04 until
      the crash is found, as the release already does
- [ ] A worker test's process killed by SIGSEGV after its test passed,
      on CI's Linux runner
      (`a_save_waits_for_its_develop_past_another_job`, 2026-12-17):
      the test said ok, then the exit crashed; not seen here in the
      gates
- [ ] `the_rejects_folder_a_move_makes_shows_in_the_tree_and_the_tiles`
      timed out once on its 20 s wait for the indexer, in the gates
      beside another build (2026-12-21); it passed in the next run alone
- [ ] A worker test that fails can take the whole test process down
      with SIGABRT, so the run names no cause: seen twice at
      `a_cached_thumbnail_job_finds_what_the_pool_kept` under load
      (2026-11-22). Its wait is longer now; the abort itself is not
      found
- [ ] `.ori` offered to greycard by the system: the Linux desktop
      entry and the Mac's Info.plist do not name it (shared-mime-info
      has no type, Apple's `com.olympus.raw-image` is `.orf`), so it
      wants types of our own. And an import pattern with `{seq}`
      numbers an ORF and its ORI apart (§671)
- [ ] The render gate's fixtures near the thresholds it misses:
      capture sharpen's spike and flat tests, CA's shift blur, and the
      hot pixel threshold
- [ ] `history` and `redo` made crate-private, as the other state
      fields are (§734)
- [ ] The suite in French (`GREYCARD_TEST_LANG=fr`) still fails 386
      tests, none a lookup: 378 assert on English words (status lines,
      notes, labels) and want data compared instead; five measure a
      layout against English word widths
- [ ] A `with_translation_domain` setter in slint-build, patched on
      the fork and sent upstream, in place of the build script
      renaming the package to pick the catalog (§616)
- [ ] The long `run` and `develop_job` in `worker/` and `Look::run` in
      `roots/` cut into functions, a later round after the splits
      (§316, §318, §321)
- [ ] A `State` built without a window, so a test that touches only
      it runs off the window: unmeasured, a study first (§720)
- [ ] "Write the XMP, then the sidecar" is written six times:
      `write_file`, culling's unreject, the batch save, sync, the
      export's record, and a detached save at a move (§720). The
      unreject passes no turn
- [ ] The every-sheet focus test made cheaper, 45 s today (§664)
- [ ] The CPU-only ONNX Runtime's download cut from 139 MB to the
      one library: the NuGet package's entries fetched by range, which
      wants a second path through the store's resume and budget (§778)
- [ ] Report a problem fills in the CPU on Windows on ARM and on ARM
      Linux, where it is left empty (the registry; no model name in
      `/proc/cpuinfo`)
- [ ] The Windows on ARM installer says it is for ARM and names the
      x86_64 one when run on an Intel or AMD PC; today it shows Inno's
      "does not support the version of Windows" (discussion 220). Low
      priority
- [ ] The window's horizon call (`greycard_core::horizon::horizon` in
      panel/crop.rs) moved behind the engine; a core op outside
      develop, so the layering test (§540) cannot see it
- [ ] The eight `too_many_arguments` allows a module-wide grouping
      would take: `worker::masks::On` moved into `ai` for the four
      rasters, the sync's profiles-and-probe pair, a row request
      through `rows` (§561)
- [ ] Slint enums where the window passes strings and ints (an
      outside review, 2026-11-28)
- [ ] The engine's test-only seams (`by_test`, 246 of them) counted
      down (an outside review, 2026-11-28)
- [ ] dxil.dll's own terms in the notices: ours is 1.8.2502.11,
      signed by Windows and in no DXC release on GitHub, so likely the
      Windows SDK's; the notices say whose it is and no more (§660)
- [ ] cargo-about from a pinned prebuilt binary where one exists, in
      place of a build from source behind a cache (§660)
- [ ] The rest of the close on a Mac's Quit, which ends the process
      from the event loop: the title's send, an import's stop, and
      `open_note::quit` moved into the loop's exiting hook; and an idle
      Quit ended at once as on Windows, which also closes the index and
      leaves no shader thread in Metal (§449; the worker's stop is in
      since 2026-12-28, not yet run on a Mac)
- [ ] The engine's `headless::` GPU tests hang now and then when run
      in parallel, on master too; they pass one at a time
      (`--test-threads=1`), which is how the agents run them
- [ ] The indexer's serve loop holds seven pieces of state for
      passes put by, walks kept, and looks owed: one record a job
      if a fourth lifecycle comes (issue 231's reviews)
- [ ] The FXC loop check (PR 822) misses a `loop` with its own break
      test, a counter started outside the loop's block, an offset of
      an offset, and a base through a cast.
- [ ] The FXC guard trusts a counted loop whatever its step or size:
      a step that is not constant, a body that moves the counter, or
      a count FXC gives up on for size all pass, and a dynamic read of
      a vector component is not looked at. The two shaders' fix is
      unproven until a Windows machine without DXC runs the GPU tests
      (issue 600)
- [ ] A launch into a hung editor waits about 25 s before it opens
      its own window, and that window does not listen for launches,
      so each later launch waits again
- [ ] The export queue between two editors: the last writer wins and
      a set queued in both runs twice; a merge needs a lasting id an
      entry and a claim on each while it runs
- [ ] Fixed-name temporary files two editors could cross, in
      `ai/rasters.rs` and `greycard-ai/src/cache.rs`; the export queue's
      is per process
- [ ] The settings file's other ways to be written over (a review,
      2026-12-21): one missing for a moment at the start reads as a
      first run; one that will not parse and cannot be moved aside;
      and on Windows a read held by a scanner or a sync client stops
      the session's saves, where a short retry would do. The files
      beside it (roots, filter presets, the export queue) are
      unchecked for the same
- [ ] README and `where-greycard-fits.md` still count German among the
      unread drafts, and the second still names the editor's `--export`
      where `greycard export` is meant (docs audit, 2026-12-22)
- [ ] The guide names no list of the raw extensions that open, and does
      not say that every export is marked 300 pixels per inch (docs
      audit, 2026-12-22)
- [ ] Command-line parts no guide page covers: `info`, `register`,
      `merge hdr --deghost`, `library index --tree` and `--prune`,
      `library list --sort`, `--count`, and `--paths`, `develop --dng
      --ai-denoise`, and the editor's `--grid`, `--zoom`,
      `--hide-panels`, and display profile flags (docs audit,
      2026-12-22)
- [ ] The README's picture of the window dates from November, before the
      strips and the top bar (docs audit, 2026-12-22)
- [ ] The published 0.15.0 changelog says "catalog sheet" for the import
      menu, is loose on when `--version-name` exits 2, and leaves out
      that Compare on Developed now develops unedited frames (docs
      audit, 2026-12-22)
- [ ] The ignored test `a_thousand_frames_for_the_numbers` prints its
      numbers, then fails removing its folder with the database open
      (audit, 2026-12-22)
- [ ] A folder macOS refuses greycard looks empty: usage texts in
      Info.plist, and the root says why (Mac read, 2026-12-22)
- [ ] Paths over 260 characters on Windows are untried in open, export,
      reveal, and trash (Windows read, 2026-12-22)
- [ ] Two reports owed upstream: Slint losing a pixel turning a size to
      logical and back (issue 848), and winit stopping halfway when a
      window moves between scales (issue 839)
- [ ] Hand tests to add to `release-checks.md`: Windows at 175%, trash
      from a share and a stick, Safely Remove, a long path, folder
      access refused on a Mac, letters through a resize, an online-only
      folder, and sleep and wake (Windows and Mac read, 2026-12-22)
- [ ] About 60 hand-offs back to the window are replaced in the tests,
      so a lost landing passes them all: one shared helper, and one test
      through a real event loop for a save, a delete, and a move (test
      audit, 2026-12-22)
- [ ] Tests for a full disk and an export folder that goes mid-set: the old file whole, nothing partial
      left, and the reason said (test audit, 2026-12-22)
- [ ] Tests for a failed save tried again at the close, a hung save
      beside work in another folder, and Forget missing on a drive never
      added (test audit, 2026-12-22)
- [ ] Bloom, halation, a negative, and film each exported to a file and
      held to the CPU's render; none is today (test audit, 2026-12-22)
- [ ] CI installs exiv2 and libheif, and a test whose tool is absent
      fails there; today about a dozen pass without running (test audit,
      2026-12-22)
- [ ] The Mac and Windows CI legs fail when every GPU test was skipped
      (test audit, 2026-12-22)
- [ ] AMaZE's GPU test allows 0.1 of scale: bound the count in any 16 by
      16 block too (test audit, 2026-12-22)
- [ ] Tests that measure 50 ms to 2 s of wall time, and tests that sleep
      and then assert that nothing happened: count the work instead
      (test audit, 2026-12-22)
- [ ] Tests that check fields or a counter where their name promises a
      file: preset save, the Lightroom write, Overwrite if changed, Keep
      both, version delete, and hot pixels (test audit, 2026-12-22)
- [ ] The ignored real-frame GPU tests go into `release-checks.md`;
      about 90 ignored tests give no reason (test audit, 2026-12-22)
- [ ] CI never compiles the tests with `nikon-he`, nor runs them in
      release mode (test audit, 2026-12-22)
- [ ] The reduced picture taken back on Qualcomm (`held_reduce_faulty`)
      once the driver or our shader is right; the vendor id under DX12
      is from memory (issue 739)
- [ ] No test covers the one line that turns the held sliders' reduce
      off for the window's own adapter (issue 739)
- [ ] The guide says how to overexpose film and print it back down,
      Light's Exposure up and Film's down, and that a mask's Grain lies
      over the film's (research, 2026-12-23)
- [ ] `a_zoom_glides_to_its_level_and_a_wheel_takes_over` failed once on
      a slow Mac runner, with no fix since (CI report, 2026-12-24)
- [ ] The test process crashes at exit after a learned model has run on
      the GPU, 8 of 8 runs; not tried in the app or the command line
      (audit, 2026-12-22)
- [ ] On Windows, the engine's ai::card test
      an_export_waits_for_1024_before_it_falls_to_512 fails and the
      headless export tests lock up in one process (pull request 773)
- [ ] The fuzz workflow's 170-minute limit was sized for thirteen
      targets; there are 22, so 600 seconds a target cannot finish
      (an outside review, 2026-12-21)
- [ ] The minimum Rust version, 1.98 in `Cargo.toml`, is tested by
      nothing: CI builds on stable only (an outside review,
      2026-12-21)
- [ ] `architecture.md` lacks six develop stages and says Defringe
      and Film have no GPU version (an outside review, 2026-12-21)
- [ ] Ten GPU layout tests compare against typed-in numbers and never
      read the shader (an outside review, 2026-12-21)
- [ ] The GPU read-back loop is copied six times and the copies have
      begun to differ: shared before the next GPU op (an outside
      review, 2026-12-21)
- [ ] About 620 lines of per-frame drawing sit inside the window's
      startup, where no test reaches them: a file of their own (an
      outside review, 2026-12-21)
- [ ] `app.slint` holds over a thousand properties, about two thirds
      only passed along: one menu at a time moved to a global, the
      Lightroom import first (an outside review, 2026-12-21)
- [ ] The four package workflows are about three quarters copied
      from `release.yml`: one reusable workflow (an outside review,
      2026-12-21)
- [ ] On a Qualcomm Adreno, the wide filter of Clarity and Structure is
      still computed wrongly at small sizes: a held drag at fit now
      develops in full to avoid it, slower there, but a picture about
      1400 to 2800 px long could still show it at rest or in an export;
      untried on the hardware, and `GREYCARD_HELD_REDUCE` turns the
      switch either way (issue 739)
- [ ] The indexer test of a share back with a pass stuck for good
      timed out once at 20 s under a loaded machine (gates run 585),
      and passed nine times after; its waits may be too tight for a
      busy runner
- [ ] Hand test owed on Windows: the window moved between a 200% and a
      100% monitor (Win+Shift+Arrow, maximized and not) keeps its size
      and its maximize; §1030 landed untried there (issue 839)
- [ ] `ci.yml`'s comment above FILTERSET says none() skips the build
      and the tests and clippy still runs, which is not so on the Mac
      (found reading issue 956)
- [ ] The FXC guard reports a component write by an index passed in as
      an argument, even when the caller passes its loop's counter: it
      does not follow arguments (PR 1052)
- [ ] The test `a_relative_folder_is_asked_as_an_absolute_one` fails in
      a checkout whose path has a space: its mount table needs the space
      escaped (a read of PR 1063)
- [ ] The uniform layout tests in ca.rs, lens.rs, amaze.rs, xtrans.rs,
      xtrans_blend.rs, and film_frame.rs use the shared helper
      wgsl_layout::assert_laid_out, which PR 1073 brought (PRs 1084 and
      1085)
- [ ] Take the zbus exception (RUSTSEC-2026-0724) out of deny.toml and
      .cargo/audit.toml; waits on Slint and accesskit moving to zbus 6
- [ ] A translator's comment in a .slint file over about 76 characters
      breaks scripts/translations.sh: the extractor wraps it without the
      `#.` and msgcat stops; a check for it in CI's catalogs job, which
      passed PR 842 with four such comments
- [ ] `a_label_moves_whole_or_not_at_all` fails on two contributors'
      Macs and passes on CI's (PRs 1064, 1105); a similar macOS text
      failure is reported on PR 908 (2026-12-28)
- [ ] Space's hand in Crop: not tried in the real window or with each
      system's key repeat; a zoom key rebound to a shifted symbol can
      miss its release when Shift is let go first
- [ ] Translations: the drafts marked `# draft` in every catalog wait
      for a native speaker each; three German wordings wait as
      suggestions (the article in the counted panorama and focus stack
      merges, and the sort's Fokus or Schärfe)
- [ ] Translations: the export's progress and finished lines
      (`queue::finished_line`, `progress_line`) and the parts' "on the
      CPU" message still reach the window in English from the engine
- [ ] Translations: nothing drafted was seen on screen; long labels may
      not fit
- [ ] One section open at a time, turned on (issue 669): after a tab
      switch or a restart the section kept is the last in the panel,
      not the last opened, and a tab shown later can fold the one
      kept through its shared sections
- [ ] The Navigator's zooms (§913): Fill is no mode. Space, Z, and a
      click on the picture go back to Fit with Fill chosen, and a
      resize or full screen at Fill overwrites the custom level
- [ ] The Navigator's zooms (§913): a second press during a glide
      reads the zoom in between, so Space twice from Fit ends at 1:1
- [ ] The Navigator's zooms (§913): Space from Fit jumps with no
      glide when the raw has a focus point
- [ ] The Navigator's zooms (§913): the level's label disagrees with
      its menu, 6% reading 6.3% and 66% reading 66.7%
- [ ] The Navigator's zooms (§913): the chevron menus do not open
      from the keyboard, and `zoom-text` is computed and never shown
- [ ] The As shot row at the panel's least width cuts its label in
      French, Dutch, and Brazilian Portuguese now that Auto and
      Neutral share the row; the tooltip has the words. Shorter
      translations, or a slimmer Auto
- [ ] A dimmed Auto in the Light header takes the header's hover
      tint away under the pointer
- [ ] In-window menus (§907): the test of a pick under an open submenu
      checks only that the menus shut, not the flag
- [ ] In-window menus (§907): a parent menu's row lights only after
      the 250 ms rest while a submenu is open, and the wheel does not
      scroll it
- [ ] In-window menus (§907): no test of a dropdown at the window's bottom
      edge, of a resize, or of a scale change with a menu open
- [ ] In-window menus (§907): a menu opened from inside another popover
      would draw offset by that popover's place; none is today
- [ ] In-window menus (§907): Esc closes every level where the system's
      menus close one; `MenuState.cards` is not cleared when menus shut
- [ ] Find a lens's matches brought into the panel's view when they
      open: with the field near the panel's foot they are cut off
      until the panel is scrolled (found by pull request 529's tests)
- [ ] The grid header's bar on one line at 1500 wide with four-digit
      counts: the count or the buttons moved to the header's first
      row; and the header's first row, still clipped at the least
      width with the left pane open (§834)
- [ ] The Rotate slider's refit can carry a crop edge across an edge
      arrow's band, and the arrow hops aside and back under the drag;
      a handle's drag holds the arrows still, a slider's does not
- [ ] The window's size and place are written at a close or a quit
      only, so an editor ended by a signal, a force quit, or a logout
      opens as it was the time before (§623). Low priority
- [ ] The range sliders left in Edit and Masks (the Negative's Points, a
      Depth mask's range): Home, End, Page Up, and Page Down with a
      handle focused change the frame (§695)
- [ ] A screen reader's press while a menu is up: the mask row
      ignores it, as a click only closes the menu; the preset,
      collection, strip, and grid rows have the same guard on a click
      and are unchecked for a press; the press does not close the
      menu (Linux only, where the menu is drawn in the window)
- [ ] In a decimal-comma language a slider's fractional step, minimum,
      and maximum are lost to a screen reader: Slint writes the number
      with the language's separator and reads it back with `str::parse`
      (an upstream issue to file)
- [ ] The develop view's rating badge keeps its spoken label while
      invisible under the grid; a size in French prints "2.5 Mo" with a
      point
- [ ] The curve's backdrop in two corners left by the fix for the
      weighing and the Original: a histogram dispatched under the
      Original can land just after it goes off, and a history row's
      preview replaces the edit's as the Original did
- [ ] Other overlays filled only as a frame draws, as the guide's
      kept line was (issue 307): a mask's picks and boxes when another
      component row is chosen, and the person boxes when the parts
      chooser is escaped, may show one event late where no develop
      follows. Unconfirmed; fill them at the event if so
- [ ] The panel's look, refined as the editor grows (§14); in develop
      order on Develop, Crop, Masks and Retouch tabs since 2026-09-14
- [ ] The keys page's row for the backslash key reworded: a tester
      found the before and after only by trying it (issue 339)
- [ ] The left pane's gaps as a drag that wins: today a drag moves
      room only between a list cut short and one grown past its floor,
      so on a window where every list fits no gap is live (§603). The
      other door holds the two lists where the pointer leaves them,
      blank room under a short one, double-click back to automatic;
      same weights, one rule in the layout. Pick it up if the live
      gaps turn out too rare (2026-11-08)
- [ ] A mask's fourth distinct Output sharpen setting said in the
      window, not only the log (§736)
- [ ] The mask section's name field and its Show mask and Invert row
      do not share a left edge; a mask's row deletes with a bin and a
      shape's with an x: one edge, one glyph (discussion 51,
      2026-10-29)
- [ ] One touch area for a header's reorder drag: the Export queue's
      header carries a copy of `Section`'s (§699)
- [ ] The clipping warning under focus peaking reads the picture
      before the output sharpen (§663)
- [ ] Focus peaking measured once on the full-size picture, against
      the frame's own noise, and shown at any zoom: at Fit a blurred
      frame still paints, ISO 3200 speckles, and a soft-lit face
      paints thinly (§881; issue 513)
- [ ] While the camera's picture stands in, the pointer maps by the
      raw center, under half a pixel off the drawn one (§881)
- [ ] The filmstrip's click mark left on a frame by a right-click
      that did not select it, so a later step onto it does not move
      the strip; and the centered mode's wait skipped while a menu is
      up
- [ ] Alt's step in Develop, leftovers (§1012): a test for the right
      button held; `can-visit` written from `can-mouse-step`; a try
      with a real mouse
- [ ] The Info lines' leftovers (a review, 2026-12-21): a develop
      delivered and not yet drawn writes the last frame's size back
      over an offline frame's; a pick on a slow share whose read is
      given up stays blank though the index has its time; an offline
      frame shows no camera or exposure though the index may hold
      them; and a list left with no frame keeps the last one's lines
- [ ] The surface at the window's true size (§1018): not tried on
      Windows; a second "suboptimal" after a configure still skips the
      frame, so another cause could blank the window; the Develop
      view's texture takes its size through the same cast and can be a
      pixel short; the least size set inside a scale change (issue 839)
- [ ] The camera JPEG setting's hover text says "marked +JPEG"; the
      thumbnail reads "CR3 + JPG" (docs audit, 2026-12-22)
- [ ] The letters' atlas is cleared after a lost frame only on the paths
      we know of (§1018); clear it after any failed frame (issue 876)
- [ ] The German glossary disagrees with its catalog, and the Korean
      catalog's word for a panic wants a native reader (translation
      review, 2026-12-22)
- [ ] The note under a hovered history step leaves out film, effects,
      lens blur, Negative, hot pixels, and the highlight fill, so such a
      step looks wrong and nothing says so (research, 2026-12-23)
- [ ] Second window: the view-following groundwork is in
      (`Renderer::follow`), with only test callers until the window
      lands; the rest waits on a hand test and on the owner's yes to
      a second vendored Slint crate (2026-12-25)
- [ ] Second window, on its branch: the Slint patch's test skips
      silently where there is no weston, as on CI, so a Slint upgrade
      that drops the patch would stay green; fix before landing
      (2026-12-25)
- [ ] Second window, on its branch: a second window fully covered by
      the main one stops drawing until uncovered; untried on macOS,
      Windows, X11, KDE, or a real monitor (2026-12-25)
- [ ] A failed job's reason cannot be copied from the jobs list: Slint's
      plain text is not selectable and the app has no clipboard code;
      `StyledText` is the route (issue 1061)
- [ ] The status line over the picture clips a long message mid-word at
      the view's edge, with no ellipsis (a 928 px plate in a 530 px
      view), and the Library bar cuts its copy after one line (a review,
      issue 1061)
- [ ] No test holds the jobs list's scroll bar clear of the × buttons (a
      review, issue 1061)
- [ ] Loupe keeps the window drawing about 60 frames a second with
      nothing changing, by reading on master and seen in a log as 590
      frames in 10 s with none drawing the viewport: find what asks, and
      stop it (2026-12-27)
- [ ] Last used forgets a kept Portrait when a ratio is picked on a
      frame that already stands that way, so the next wide frame opens
      wide; only the switch should change it (PR 900)
- [ ] A delete landing in the same instant as a newly opened list
      may keep the old list's scroll: `drop_files` lacks the new-list
      guard the stacks' hold has (§592, read 2026-12-28, not tried)
- [ ] On a Mac, Cmd+Q and the menu bar's Quit close as the red button
      does and only the Dock's Quit takes the quit path (the owner's
      M5, 17 quits clean, 2026-12-28); a quit under the learned
      denoiser now waits about one tile, not timed on a Mac at 102 MP
- [ ] Feature level 45 is Film's format, with 43 and 44 promised to open
      pull requests (679 and 1146 both hold 43, so one must move; 1088
      holds 44): before a release those land or give up their numbers,
      since this build would accept a 43 or 44 file from their test
      builds and drop its field on a save (§1122)
- [ ] `a_share_back_with_a_pass_stuck_for_good_…` times out under load:
      1 in 30 at load 20, on master before the stack undo too (the
      indexer's timeout)
- [ ] On Windows a frame on a network share keeps its path in the long
      \\?\UNC form after a start on the last folder, as elsewhere in the
      app; it works, and Explorer or Edit in may still refuse it (the
      plain-form fix covers drive letters only)
- [ ] The MONITOR profile may be applied twice on Wayland where the
      compositor converts for the screen itself: KWin when the output's
      color source is ICC or EDID, and GNOME 50 and later in a monitor's
      sdr-native mode (off by default); read the output's image
      description and convert in the window only where the compositor
      passes sRGB through (read from Mutter 51.2 and KWin sources, not
      measured)
- [ ] Tethering on Windows (§1136) is compiled only and has never run
      there: the first run on a real Windows machine tells whether the
      COM calls work, which device info layout arrives, whether
      parameters go as VT_UI4, and whether Cancel frees a silent call;
      testers get --list and --info only until the owner's Canon passes
- [ ] In the Windows tether transport a cancel sent after 20 s of
      silence can land late and hit the next command
      (transport/relay.rs, Shared::cancel in wpd.rs): settle it before
      --follow goes to any tester (§1136's review)
- [ ] The Windows tether transport reports no events, and --winusb finds
      only cameras that are part of a composite device (§1136)
- [ ] The settings file and the export queue are synced to disk on the
      window's thread (§1141): on a slow or network home it can hitch
      about once a second while choices change, and on Windows a file
      held by another program can stall the window 1.8 s; move both
      writes off the window's thread. Model, runtime, and lens downloads
      still write their own way (greycard-ai cannot reach the writer
      without a new crate edge)
- [ ] §1141 was never run on Windows or a Mac, nor against a real full
      disk, power cut, or read-only folder; a link under a shipped
      preset's name is replaced when its drive is only unplugged
- [ ] The output sharpen's GPU test fails on an M1 Pro at a zero amount
      ('no amount, no change'), seen twice by a contributor; run it on
      the owner's Mac (PR 679, 2026-12-30)
- [ ] A Windows folder name with &, or a space with parentheses, breaks
      the zip install's file associations: the cmd.exe calls lose their
      quotes and register.cmd's own quoting fails, and the install still
      says done (read from the code, 2026-12-31)
- [ ] A test that races its worker: `a_drop_starts_no_queued_build` in
      greycard-gpu's local_contrast failed once on Ubuntu CI on a pull
      request that touches nothing there (PR 1170, 2026-12-31); not
      reproduced
