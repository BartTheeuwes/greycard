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
- [ ] 'System' follows the monitor the window is on, for two monitors
      with different profiles (issue 53, 2026-10-29)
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
- [ ] Lightroom creative profiles (`.xmp` looks) read with their table,
      by a clean-room decoder from someone who has not read the DNG
      SDK's source, each fact's source written down; until then `.cube`
      is the way in (issue 334)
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
- [ ] Calibration as Lightroom's: a hue and a saturation for each of
      the camera's primaries and a shadow tint, before the develop's
      color work, beside the camera profile (issue 131, 2026-11-11)
- [ ] A look named by its file, not the .cube's TITLE (pixls,
      2026-11-18; issue 224)
- [ ] Fit this camera's look offered from the Library view too, using
      the default display curve when no photo is open (discussion 89,
      2026-12-16)
- [ ] A tick all and an untick all in Fit this camera's look's list of
      groups (issue 706)
- [ ] Fit this camera's look from a JPEG beside the raw (a maker's
      desktop render such as X RAW Studio, Digital Photo Professional,
      or NX Studio) as well as the embedded one, checked against an
      embedded JPEG first (pixls 61420, 2026-12-20)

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
- [ ] "the learned denoiser needs a Bayer or X-Trans mosaic" reaches
      the status line untranslated, and the Noise section says
      "learned: failed to run" where nothing failed (§912)
- [ ] A denoiser for a linear (demosaiced) DNG: the learned one on
      RGB, or the profiled one measuring the file's own noise as the
      roadmap's JPEG and TIFF line does (issue 674)
- [ ] A JPEG's lens found from its own tags and shown with its
      corrections off, so an old camera's uncorrected JPEG is two
      clicks from corrected, not a search (issue 343)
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
- [ ] Fisheye lenses: today every fisheye in lensfun is left out,
      since the distortion code assumes a rectilinear lens. First
      their vignetting and chromatic aberration from the profile, the
      projection left alone; then an optional straighten (issue 364)
- [ ] A mix with the original for the profiled denoise, as the
      learned one's Luma and Chroma: weighed against a lower
      Strength, which keeps edges better at the same grain
- [ ] A fringe wider than Defringe's Radius 5 reaches, as one tester's
      lens makes on a single frame and its merge alike (issue 355)
- [ ] A setting for which lens source From the file prefers, lensfun
      or an LCP (issue 386)
- [ ] A lens named by hand for a frame whose file names none, a
      manual lens, written as the export's LensModel (issue 343)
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
      strength, or the maker's own table is the answer; ties to the
      next line. A tester asks for the strength, 0 to 100, in place
      of the switch (issue 222)
- [ ] Raws rawler decodes that the library does not list: MRW, NRW,
      KDC, DCR, ERF, MEF, MOS, and IIQ; each wants a sample first
      (issue 637, whose CRW is taken)
- [ ] The original Olympus E-M5's ORFs refused with "Couldn't find a
      decoder for make OLYMPUS" in a tester's log; wants a sample
      (pixls 61420, 2026-12-10)
- [ ] A Lightroom preset's Color noise reduction brought across, onto a
      color strength of the profiled denoise once it has one (issue 420)

### Masks, fill, and models

- [ ] Show mask as the mask itself in black and white, white where it
      acts, chosen beside the red, for judging an edge (issue 734)
- [ ] Adding to and taking from an AI mask made obvious: a mask holds
      shapes with Add and Subtract, so a brush stroke can add to a Sky
      mask or cut from it, and an experienced tester could not find
      the way; the Masks tab wants the next shape's entry under the
      mask it joins, with the mode in view. Asked 2026-10-18
- [ ] A picture extended past its edge by the fill: something cut
      off at the frame's edge, or the corners a turn or a perspective
      leaves empty, made up from what is beside them. Rests on the
      crop past the edge below (the empty area is the fill's area)
      and on a model that can make content with picture on one side
      only, which the removal model was not trained for; made at the
      raw's own resolution and noise or it shows (2026-11-14)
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
      resolution along the edge band, as Sky's twice-size pass does
      for wide frames (discussion 51, 2026-10-29)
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
- [ ] A Heal's or Clone's two pins shown as soon as it is made, not
      only once it is chosen in the list; and the source set by a
      second click after the repair is placed, as a tester asked
      (issue 233)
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
- [ ] A toggle that keeps every shape's handles and the repairs' pins off the picture until turned back on; Esc hides the chosen Linear or Radial's for now (an email, 2026-12-13)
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

### Develop tools and film

- [ ] Reset in Color grading with one wheel enlarged clears that wheel
      alone, as Lightroom's does (issue 840)
- [ ] The film data's download says why it failed in English, from the
      engine (film_fetch.rs), on the Settings line: the reason belongs
      in the log
- [ ] Someone with the film data and not its black and white stocks
      (§958) is told only in Settings, not in the Film tab
- [ ] All of the film data in the installer, so the Film tab needs no
      download: we would then redistribute it, license and credit with it
- [ ] Toning for a black and white print (§955): selenium, sepia, a
      cold or warm paper base, added after the print's color is dropped
- [ ] A black and white paper of our own with a grade, 0 to 5, as a
      variable-contrast paper: no black and white paper data exists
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
- [ ] A film format (35mm, 120, 4x5): grain and halation keep their
      size on the film, so they scale against the frame; the format
      is fixed at 35 mm today, and two of the grain's blurs are sized
      in pixels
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
- [ ] Presets compared before applying: two or four applied side by
      side for a moment, or a before/after split for one (issue 419)
- [ ] A Reset that keeps the crop, straighten, and other geometry,
      as Capture One's Reset Except Composition (issue 667)
- [ ] The film's folded table for OkLCh into sRGB: ΔE up to 1.7
      between nodes at 33³ on the compression's creases, 0.27 at
      65³ (§886). Before that path is offered, a larger table for
      it, a smoother chroma limit, or no fold there
- [ ] The perspective in a paste, as a check of its own, for a tripod
      series of one subject: a paste never carries it today, nor the
      quarter turns and the flip (issue 553)
- [ ] A preset that carries metadata fields (caption, a manual
      lens's name) beside the develop settings (issue 343)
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
- [ ] A scale beside the perspective sliders to bring back what was
      pushed out, as darktable has, and the empty corners of a crop
      past the edge kept transparent for a pixel editor (§844;
      discussion 149, 2026-11-14)
- [ ] Perspective fit automatically from the picture's own lines,
      as darktable's rotate and perspective does (pixls, 2026-11-23)
- [ ] An anamorphic desqueeze: the lens's squeeze typed in or picked
      (1.33, 1.5, 1.8, 2.0), stretching one axis exactly, apart from
      the perspective's aspect adjust (issue 212)
- [ ] The crop's numbers shown so one can be typed (discussion 59,
      2026-11-12; issue 221). And what §782 left: a frame whose crop
      was not laid named in the status line, which waits on its words
- [ ] Film grain reduced, not removed, on a camera-scanned negative:
      a tool of its own beside the denoise, made for grain's
      clumps and how they vary with density, at 46 MP and prints a
      meter wide and up (pixls 61420)
- [ ] Scratches and dust found and removed on scanned film (pixls
      61420)
- [ ] Red-eye correction (issue 175): click an eye, or the eyes found
      by the Parts mask, and the red pupil goes dark and neutral
- [ ] A plain blur: a Gaussian blur slider in a mask and in Develop,
      for softening a background by hand (a tester, email)
- [ ] Light leaks: warm light spilled in from an edge, its place,
      color, and strength chosen, made in the program and not from
      scanned overlays
- [ ] Film burn: the overexposed, color-shifted end of a roll across
      part of the frame
- [ ] Borders: a film rebate, a plain mat, or a rough edge around the
      export, the picture scaled inside it or the canvas grown
      (a mat asked again, issue 222); and the typeface of the
      export's text chosen (issue 222)
- [ ] The effects (§874) each in a mask as Grain is (§752), and
      Light leaks and Film burn in the EFFECTS section when built
- [ ] Bloom on a lamp smaller than a reduced develop's pixel: the
      preview blooms it far less than the export (§874); gather
      before the Threshold, or leave it
- [ ] Lens blur's leftovers (§875): the Subject matte for hair; the
      depth made from the filled picture; under a mask; blades; a
      command-line export telling an open window's grid
- [ ] The LENS BLUR section's words are provisional, and Pick
      focus's hint gives no instruction as the other droppers do:
      signed off before 0.15.0 ships (§875)
- [ ] The EFFECTS section's look and words are provisional: judged
      in the app before 0.15.0 ships (§874)
- [ ] SHARPEN's Radius past 2, to 3 (discussion 194)
- [ ] A crop held to a longest side in pixels, to judge what
      resolution a tight crop leaves, as RawTherapee has (discussion
      194)
- [ ] Saturation in the shadows or the highlights alone, with the
      hue held (pixls, 2026-10-24)
- [ ] A default preset applied to every frame on its first open, so
      the tools a user never wants start off (pixls, 2026-10-24;
      asked again as a saved baseline, discussion 59, 2026-10-30).
      The display curve with it, so AgX can be someone's default
      before it is everyone's: an edit then has to write its curve
      from the first change, and a sidecar without one stays per
      channel (2026-11-14)
- [ ] The parametric curve's three dividers show where they sit as
      numbers and take a typed value, beside the drag on the graph
      (2026-11-14)
- [ ] A color negative photographed with a digital camera inverted:
      the film base sampled as the white point, each channel turned
      about it, a curve per film stock later (pixls, 2026-10-28). The
      inversion a stage of its own before the tone tools, so Highlights
      still lightens the highlights of the positive; swapping the
      black and white points, as C1 and Lightroom make one do, turns
      every slider round (reddit, 2026-10-31; issue 244)
- [ ] A pivot for Contrast, so it turns about a chosen grey rather
      than the middle (issue 56, 2026-10-30)
- [ ] Edits made to every selected frame as they are made, the
      sections chosen once (issue 110, 2026-11-09)
- [ ] Dust and scratches on a film scan found and healed in one go,
      each spot listed so a wrong one can be removed or redrawn; the
      camera-scanning workflow alongside digital raws (reddit,
      2026-10-31)
- [ ] A luminance curve beside the channels', bending the tone and
      leaving the color; kin to the master curve on a norm
      (discussion 59, 2026-11-09). Asked for again as the stand-in
      for darktable's tone equalizer, with more bands than Light's
      three (reddit, 2026-11-23); a per-band equalizer preferred to
      the curve (discussion 59, 2026-11-30)
- [ ] A color harmonizer: hues pulled toward a chosen harmony, as
      darktable's (discussion 147, 2026-11-28)
- [ ] The state of every section as the default for new edits: each
      switch and option (the display curve among them), not the
      sliders, set from the open frame; the lens setting (§613) is the
      first of these (discussion 89, 2026-11-10)
- [ ] Dehaze on luminance alone, or a blend between that and the
      color one, so the haze's blue shift is dialed in (discussion 59,
      2026-11-10)
- [ ] A saturation that darkens a color as it deepens it, as
      darktable's does, beside ours, which moves chroma alone; it
      wants a name (pixls, 2026-11-24)
- [ ] A preset previewed while the pointer rests on its row, as a
      look is (§327); a preset needs a develop where a look swaps a
      table (issue 419)
- [ ] A mark on the presets the edit now matches, every section a
      preset carries equal to the frame's, so several may show
      (issue 424); and a key for Reset to Original (issues 423 and
      222)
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
- [ ] The negative conversion moved into the Film tab as a section
      of its own, named for what it does, once PR 627 is merged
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
- [ ] A preset renamed from its right-click menu, and a save under a
      name already in use asks before writing over it (issue 811)
- [ ] A Heal's or Clone's source judged by what is inside it too, not
      only its surroundings, so a strand of hair is not copied onto
      skin (issue 861)
- [ ] Favorite film stocks in FILM, and saved pairs of film stock and
      paper, with groups or labels of the user's own, and a preview of
      a stock on hover in its menu (asked 2026-12-21).
- [ ] A film reference white balance beside As shot, so the film's own
      daylight balance sets the white (issue 255)

### Library, sidecars, culling, and search

- [ ] A Rescan on a root's or folder's right-click menu, for a change
      the watch missed (discussion 837)
- [ ] A rating or label changed on a JPEG or TIFF written into the XMP
      inside the file rather than a sidecar beside it, for library tools
      that ignore sidecars (issue 768)
- [ ] A count while Add in place reads its folder, and files done of the
      total on a root's index row in Jobs (issue 744)
- [ ] The directories rawler parses on its own (CR3 boxes, maker note
      sub-directories, RAF, RW2, Kodak, SR2) are not judged by §954;
      a byte budget for each directory goes upstream to rawler
- [ ] Removing a virtual copy from the open collection lands on the
      next file's first cell, not its matching copy: the reopen selects
      by file, not by cell (issue 742)
- [ ] A sidecar removed by another program is walked as a folder gone,
      over a second each, and the index is not told the frame lost its
      edit; the watcher should know a sidecar's name (issue 714)
- [ ] Say so when a sync program's conflict copy of a sidecar sits
      beside a frame, since the edit may be in it (issue 714)
- [ ] A re-walk skips a folder whose own time has not changed, where the
      file system keeps it; about five round trips a file today (issue
      389, §950)
- [ ] Compare on Developed at 1:1 from the raw's own develop, where
      every tile shows the camera JPEG today, for checking focus on
      bursts (issues 643 and 654)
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
- [ ] The camera's style on the Info card, a line under camera and
      lens (issue 616)
- [ ] A catalog import's Write, and the index pass after it, stopped
      from the window; a word before a root far larger than the
      catalog is added, since the library lists every picture under
      it (a 57,000-frame catalog listed 377,000; Facebook,
      2026-12-13)
- [ ] Edits kept outside the photo folder, in a store of our own,
      for a shoot folder never written to (issue 605)
- [ ] An edit not saved kept in a journal of our own across a quit;
      today it is lost with a line in the log (issue 605)
- [ ] A reset of everything on a frame, its history, snapshots,
      versions, export records, and rating, behind a confirmation;
      today that takes deleting the sidecar (issue 603)
- [ ] The filter's Keyword and File type columns are still counted
      on the window's thread, 13 to 43 ms at 100,000 frames (§906)
- [ ] An `Indexer` dropped without `stop()` leaves its two threads
      waiting on each other with the library open. No product path
      does it; a `Drop` that stops would make it impossible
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
- [ ] Frames renamed on disk from the Library, their sidecars with them,
      by the import's name tokens with a preview (pixls, 2026-12-08;
      issue 711)
- [ ] Filter chips for edited and unedited frames, and for frames with
      and without keywords (pixls, 2026-12-08)
- [ ] A time zone set for a camera that records none, so its frames'
      capture time carries an offset, beside the capture time shift
      (issue 326)
- [ ] A frame renamed on one side of a backup pair keeps its old name
      in the destination's stack copy (§511): a stack's revision
      without file names, or Back up renaming the destination's file;
      the user's call
- [ ] A map: the frames' EXIF GPS on tiles, a click to select them, a
      position given to a frame by hand, and a position copied from a
      frame that has one to frames that do not. Low priority; asked
      again 2026-10-19 (issue 30)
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
- [ ] A color label of its own for each version of a frame, kept in
      our sidecar, the frame's own still the XMP's (issue 431)
- [ ] A setting to show our own develop in the grid for a frame not
      yet edited, in place of the camera's JPEG (discussion 385)
- [ ] The grid's Exported mark telling a stale export from a current
      one, or a filter for it, now that a record knows (§817)
- [ ] The filter bar's Kind row shown disabled, not hidden, where
      the frames hold one kind (discussion 59, 2026-11-22)
- [ ] The library and the caches placed where the user says, off the
      system drive (discussion 51, 2026-10-29; the folders open from
      Settings since §484)
- [ ] The open frame changed within a selection without letting the
      selection go, as Camera Raw's Alt+click and Lightroom's click on
      a chosen frame do (issue 110, 2026-11-09)
- [ ] Low: a window listing all of a file's metadata, the maker
      notes' named values among it (whether the flash fired cannot be
      told from METADATA today); read-only first, the editable fields
      after (2026-11-15)
- [ ] The IPTC fields kept per frame in the sidecar and written into
      exports, GPS with them (issue 106, 2026-11-09; the author and
      the copyright for every export are §652 and §658). The fields
      asked for and not yet in (the caption and the location are):
      headline, usage terms, copyright URL, creator, and the
      creator's address, email, and web address; and by a second
      tester the model's name and age, and the model and property
      releases (2026-11-15). Open: the whole IPTC Photo Metadata
      Standard, or a chosen set
- [ ] The camera's rating taken again on request, for frames that
      already have a sidecar: one action over a selection, which a
      photographer who rates in camera after a first look asked for;
      and a camera's rating read from a JPEG as from a raw
      (issue 276, 2026-11-30)
- [ ] An XMP greycard has not read, meeting a rating given here: it
      is laid over the rating whatever was set (§124); fill only what
      was never set here, by the stamps and no clock. And a frame
      with both `IMG.CR3.xmp` and `IMG.xmp`: one is read and written,
      the other left stale; a mark for each, or one file chosen for
      good. Both the owner's call (issue 229; the branch
      `issue-229-wide` and its review hold a first try)
- [ ] **Read again**, in a root's menu, asks for a pass over it; a
      slow share said in softer words than "isn't reachable"; a
      second look before a root's tiles are dimmed (issue 231; the
      words are the owner's)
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
- [ ] The filter bar's marks (stars, flags, labels, kind, search)
      switched apart from its metadata rows (camera, lens, ISO,
      day); and the setting that hides the bar in the grid leaving
      the CULLING panel's alone, or saying it hides both (issue 123,
      2026-12-06; asked again as Basic and Extended, with the marks
      drawn smaller and a dot under each that has frames, issue 459)
- [ ] The METADATA section's fields chosen in Settings, shown as one
      plain list whatever IPTC section each belongs to (issue 106,
      2026-12-06)
- [ ] A color label set by the mouse on a thumbnail, as stars and
      flags are since §988 (issue 123, 2026-11-12)
- [ ] A record of the frames ever imported, so a frame deleted from
      disk is not copied again from the same card, behind a switch on
      the Import sheet (issues 539 and 645)
- [ ] Eject the card from greycard, perhaps a checkbox in the Import
      sheet that ejects it after a finished import (issue 622)
- [ ] In Cull, a setting for the plain wheel to step to the next or
      previous frame, Ctrl+wheel to zoom (issue 635)
- [ ] A right-click menu on a folder in the tree, with New folder
      making a subfolder on disk (issue 636; a PR was offered)
- [ ] Choosing single frames for an import by hand, from thumbnails
      on the Import sheet (§923; issue 645)
- [ ] `--import` flags for the kinds and days an import takes (§923)
- [ ] A collection that holds other collections as well as frames of
      its own, a tree as folders are (discussion 598)
- [ ] Frames dragged from the grid or the filmstrip onto a collection
      to add them (discussion 862)
- [ ] The window opened before the startup folder is read, and a
      sleeping drive waited for in the background with a banner
      (issue 565; the launch's look is bounded since issue 641)
- [ ] Keys that nudge exposure in 0.1 EV steps from the Loupe and Cull,
      for quick fixes while culling, as Lightroom does with + and -
      (issue 566)
- [ ] A folder renamed from its row under FOLDERS, with its frames,
      sidecars, and catalog rows carried along (issue 99)
- [ ] A GPS position written into a frame's XMP sidecar by another tool
      (GeoSetter, digiKam) read and carried into exports, as the
      camera's own GPS is (issue 574)
- [ ] The filters editable from Cull and the Loupe, not only from the
      Library grid (discussion 602)
- [ ] The focus score shown as a number for a frame, beside the Sort menu's Focus (an email, 2026-12-13)
- [ ] A smart collection's filter edited in place, not saved again as a second collection of the same name (an email, 2026-12-13)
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
      there keeps its name (issue 779)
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
- [ ] A root offline at launch looked at every few seconds until its
      drive is back, whatever the network folders' rescan is set to
      (issue 877)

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
      opacity, as darktable's composite and Snapseed's Double Exposure
      (pixls 61420, 2026-12-18)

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
- [ ] An export into the frame's own folder named without
      `.greycard` where nothing there would be mistaken for it or
      written over, or by a setting (issues 343 and 468). Such a
      JPEG beside its raw is then one frame with it under Raw + JPEG's
      One frame, which pairs by name alone; the pairing tells an
      export from the camera's JPEG since §972 (issue 469)
- [ ] Edit in with a set of frames, for an outside focus stacker
      (Helicon Focus, Shine Stacker), and its result back beside them
      as a merge's DNG is (asked by a tester; a small audience)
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
- [ ] The export's Folder row offers the frame's own folder again
      once a folder was chosen (issues 389, 343)
- [ ] A DNG that carries the edit to another program (issue 352)
- [ ] An export that leaves out the location alone and keeps the rest
      of the metadata (discussion 147)
- [ ] An export names a lens picked by hand even with the correction
      off, so a stand-in profile's name goes out as the lens; and a
      source's LensMake is kept beside a LensModel we fill, where
      they may disagree (§737). The owner's call
- [ ] Renaming files already in the library by a pattern
      (discussion 59)
- [ ] An export color space "as shot": the camera's setting for a raw,
      the file's own profile for a picture (a pixls tester,
      2026-11-22)
- [ ] AVIF and JPEG XL as export formats (a pixls tester, 2026-11-22;
      issue 421). JPEG XL waits on a pure-Rust encoder under a
      permissive license: no CMake or C++ in the build, no AGPL
- [ ] A key for a named export preset (discussion 59)
- [ ] The toolchain that rendered an export embedded in its metadata,
      so opening the export can find the source and reapply the edit
      (pixls, 2026-10-19)
- [ ] A linear DNG among the export formats: the frame demosaiced,
      denoised, and lens-corrected, before the edit, for another
      editor to take; the merges' writer does it already (issue 352)
- [ ] A `{title}` token in the export's Name; open: what the token is
      for a frame with no title (discussion 147, 2026-11-28)
- [ ] Lossy WebP as an export format: the `image` crate's encoder is
      lossless only, so lossy wants libwebp (BSD, a C build) or a
      pure-Rust encoder found; lossless is in (§632; issue 121,
      2026-11-10)
- [ ] A Print module, asked for often: a page with its paper size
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
- [ ] `greycard export --filter`: an unreadable filter's error names
      `--filter`, and the refused term is quoted (§884)
- [ ] A short-side size in the export beside Long edge, for 1080p and
      2160p (pixls 61420, 2026-12-14)
- [ ] Edit in with the unedited original as a second layer, as
      PhotoLab's export to Affinity does (issue 593)
- [ ] An export preset that keeps its Folder too, by a choice in the preset (an email, 2026-12-13)
- [ ] A help button by the export's Name listing its tokens with examples, as the import menu's hint does (an email, 2026-12-13)
- [ ] Edit in with a color space of its own, set under Settings > Export
      > Edit in, in place of the Export menu's (issue 705)
- [ ] A Publish to module in the left sidebar for web services,
      Immich and Flickr among them, after the post-export command
      (discussion 292, issue 265); no service logins in settings
      until it is designed
- [ ] The Export menu kept off the picture or made movable: today it
      sits over the frame in the middle of the window, with no drag
      (Facebook, 2026-12-17)
- [ ] Exported keywords also written where Immich reads tags
      (TagsList, HierarchicalSubject, IPTC Keywords), checked against
      Immich first (issue 351)
- [ ] Several export presets checked at once in the Export menu, in
      groups that check together, each written as its own set on the
      selection (discussion 774)
- [ ] The Apple Photos library as a source on a Mac, as Photomator
      offers Files or Photos (issue 834)
- [ ] A mask marked to be left out of an export, so one frame exports
      with and without it (issue 875)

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

### Platforms, packaging, and code health

- [ ] The right download made easy to pick: a release's files sort by
      processor, so the ARM one comes first for every system and
      nothing says which is which. A "Which file do I want?" table
      with a direct link a row at the top of each release's notes,
      and how to tell an Apple silicon Mac from an Intel one and an
      ARM PC from an x64 one, there and in the guide; the files
      renamed system first only when the Homebrew cask, the Flatpak,
      and the site change with them; one universal Mac disk image
      after that (issues 480, 475, 473)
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
- [ ] The log kept longer: a couple of days' sessions, not the last
      four (issue 398)
- [ ] Maybe: MCP
- [ ] The guide as a PDF with each release (discussion 59,
      2026-11-28)
- [ ] On Linux, greycard started in a systemd scope of its own where a
      user manager runs, and plainly where none does, so an
      out-of-memory kill ends greycard and not the desktop's shell
      (issue 450)
- [ ] The file chooser's starting folder left out when it is a
      Flatpak document path the host cannot see (issue 287; a PR was
      offered)
- [ ] Horizontal stripes for a picture on Intel Iris Xe under DX12
      with a 2021 driver; waits on the reporter's log (issue 628)
- [ ] Windows on ARM: start on DX12 on a Qualcomm Adreno, whose Vulkan driver seems to hang at the window's setup (an email, 2026-12-12), with DXC shipped in the ARM package or the FXC-safe shaders
- [ ] A launch that finds the running instance not answering starts anyway, and a window setup that hangs counts as a death of the graphics card's start (an email, 2026-12-12)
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
      read the shader, and the viewport's 84-field `Params` has no
      layout test (an outside review, 2026-12-21)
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
- [ ] A Favorites tab: a star in a section's heading puts it in a tab
      of the user's own, in an order of its own, remembered between
      sessions (discussion 771)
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
- [ ] Sections switched off in Settings: a list of the Develop
      panel's sections, each shown or hidden, so the panel stays short
      as more are added (a tone equalizer, a color harmonizer). A
      hidden section's values still apply to a frame that has them,
      and the panel says so
- [ ] Before and after: the picture against a chosen history step or
      snapshot under a wipe the pointer drags, a history row's context
      action setting the Before and leaving the frame clearing it, as
      Lightroom's Copy History Step Settings to Before; and the last
      render kept when a section is switched off or on, so Denoise's
      toggle shows its difference at once under the wipe instead of
      after the whole chain runs again; two snapshots side by side
      asked for too (pixls, 2026-11-01; issue 107, 2026-11-09; issue
      100, 2026-11-13; issue 339)
- [ ] The crop's overlays: the grid's line count and spacing chosen
      so a line can sit near a horizon; the golden spiral's squares
      drawn, and a turn of its own for the spiral and the triangles
      (a tester, 2026-12-02)
- [ ] The metering mode and the exposure compensation beside a
      frame's other capture data, in the panel and in the tooltip
      over a frame (§842; a tester, 2026-12-02)
- [ ] History grouped by tool: a run of steps on one tool folded into
      one line that opens, so the timeline reads clean and nothing is
      lost
- [ ] The left pane's width kept for Library and for the Loupe
      apart: narrow while editing, wide in the Library for long
      folder names, where today one width serves both (discussion 59,
      2026-12-03)
- [ ] The zoom and the place looked at kept for each frame through a
      session, so going back and forth between two frames compares
      the same detail (discussion 311, 2026-12-03); and the zoom and
      the place carried to the next frame, to find the sharpest of a
      series at 1:1, as Lightroom does (issue 540)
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
- [ ] The Navigator shows the cropped result while the crop frame is
      dragged, a second size to judge it by, as Lightroom does (issue
      275, 2026-11-29)
- [ ] The crop frame easier to take hold of: an edge is grabbed along
      its whole length today, but a tester found only the corners
      (reddit, 2026-11-14); measure the edges' reach, widen it, and
      show the resize cursor over it; the corners too, which
      answer only within 10 px, fiddly on a trackpad (issue 401)
- [ ] Level quicker to reach in the crop: a key for it, and a drag
      with a modifier or the right button that draws the ruler
      without the button first (reddit, 2026-11-14)
- [ ] The grid header's filters chosen by the user, so one never
      used takes no room (discussion 59)
- [ ] A key that steps frames while a slider or the crop holds the
      arrows (issue 387)
- [ ] A quick region for the scopes on any tab, no mask made, with a
      key to turn it on and off (discussion 59)
- [ ] A mask renamed by a double-click on its row in the list; today
      only by the name field of its section (issue 285)
- [ ] A crop's History row says its size, "Crop (2400 x 1799)", so
      one crop step is told from another (issue 221, 2026-11-28)
- [ ] A question to answer: what a middle click's sync should do
      with masks. Today it takes the last sync's or paste's checks:
      all, none, or the clicked frame's masks of the same names as
      the ones last checked
- [ ] MIDI Controller support
- [ ] A second key for the Original at its own geometry, uncropped
      and unturned, with the view fit while it shows (issue 198); it
      needs a develop of its own, the kept Original being the edit's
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
- [ ] Fit and 100% in one click both ways: the Fit button and the
      navigator go back to the last scale, and a click on the picture
      toggles under every tool (discussion 59, 2026-11-04)
- [ ] A tablet in hand: the brush's size set without a wheel and seen
      while its slider drags, the pen's pressure on the flow, and the
      shortcuts a pen can reach (discussion 59, 2026-11-06)
- [ ] Every cache cleared from Settings, as the thumbnails' is: the
      denoiser's kept results (linear DNGs, up to 8 GB), saved masks,
      and fills, each with what it holds and a Clear; a tester asked
      for the denoiser's to go after an export (pixls)
- [ ] The pick, reject, and unflag keys rebindable in Settings >
      Keys, their Shift forms following (discussion 59, 2026-11-28)
- [ ] A key for each of the panel's tabs, one that opens the next
      section in Develop, and one that jumps to a section by name,
      such as Light or Curves (issue 535)
- [ ] The grid's subfolder tiles sized to their labels, not half a
      cell tall (discussion 602)
- [ ] A setting for a double-click in the grid to open Develop, not
      Cull (discussion 602)
- [ ] A text size apart from the interface's Scale, and less room
      around the controls at 1080p (discussion 602)
- [ ] The jobs list: a backup's Stop shows "stopping"; one row a job, so
      a Stop cannot land on the row below a finished one; a change pass
      on a root's own path leaves that root's waiting row alone (§883)
- [ ] The strip's and the panes' show and hide buttons hidden until
      the pointer nears them, as a preference (discussion 89,
      2026-11-10)
- [ ] The canvas as any grey, a slider beside the five swatches, and
      the width of F's mat a setting (discussion 59, 2026-11-10)
- [ ] The left pane's actions told from its rows: "+ Add a root..."
      and "+ New collection..." read as rows; weight where it helps
      (discussion 59, 2026-11-15)
- [ ] The filter bar folded or closed from the grid itself, by a
      button and a key: today only Settings turns it off (2026-11-15;
      two testers on pixls, 2026-12-06; issue 459)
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
- [ ] A clearer name for the Lens section's From the file, which
      reads as the raw's own corrections (issue 189). The owner's
      wording
- [ ] The actions searchable by name, to run one without hunting
      through the window, with or beside the Mac's menu bar (issue 647)
- [ ] Why V does nothing in Cull on Developed told to the user; new
      words (issue 643)
- [ ] Cull as a mode of its own beside Library and Loupe, with the
      grid's double-click opening whichever the user picks (discussion
      602; PR 638 reworks this)
- [ ] A text label under each icon on the left and right strips
      (discussion 602)
- [ ] A shorter top bar (discussion 602; PR 638 cuts it to 40 px)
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
- [ ] One held key stepping through a chosen, ordered list of sliders
      (A and D to move, the slider's name shown over the picture),
      beside a key a slider (issue 375)
- [ ] One key doing two things, as in Capture One: a short press its
      own action, a hold with the wheel, a drag, or the arrows a
      slider, so sliders need no keys of their own (issue 375)
- [ ] The grading wheels' harmony drawn on the vectorscope, as
      darktable's color harmonizer shows its guides there
      (discussion 769, 2026-12-20)
- [ ] Holding Alt (Option on a Mac) while dragging Whites, Blacks,
      Highlights, or Shadows shows only the clipped areas over a grey
      picture (discussion 859)
- [ ] A held-key variant with one key that steps through sliders the
      user picks and orders in Settings, in place of a key a slider
      (issue 375, 2026-12-21)
- [ ] Shift and a left drag on the picture zooms about the point
      pressed, right in and left out, with no tool in hand (issue 874)

## Leftovers

What a landing or a review left behind, too fine to plan from alone. Read a theme's list before working in that theme, and take what the work passes.

### Color, tone, and camera matching

- [ ] A Fujifilm DR frame's lift, what §775 left: the masks' models
      see the frame unlifted; a merge's output and the command line's
      linear DNG do not carry it; the camera match develops without
      it, and its pairs at these settings register poorly (discussion
      247); Reset to Original reads the RAF's head at each history
      refresh for a frame whose history was trimmed; the other
      makers' modes wait on a file that says by how much (D-Range
      Priority is §823, and its Weak and Strong frames have been sent:
      to be kept as test files)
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
- [ ] The parity sweep past 2000 edits still fails at four of the default seed's first 5000 (2029, 4331, 4771, 4946; 4 to 24 levels, all under color curves, grading, and locals, two of them blacks with a green cast on the CPU), older than the gamut edges' fix; and the op's seam where all three cones are at or under zero remains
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
      fitting thumbnail tried before the picture; the float path's
      second copy in the thumbnail (`to_rgb32f` on one already float)
      dropped; a cap on whole-picture decodes at once; the size mismatch
      reported to libheif with a sample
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
- [ ] The X-Trans demosaic blended with a plain one where the picture
      is flat, as the Bayer dual does: flat noise reads axis-aligned
      on X-Trans (0.72 to 1.09 against Bayer's 1.5 to 1.8), a faint
      maze. Measured in an experiment: the anisotropy gone, 0.2 to
      0.85 s a develop, edges 1 to 4% softer. Deferred: it is not what
      testers see in texture, which is the sharpen (discussion 264)
- [ ] The X-Trans denoiser, what is left (§731): fp16 copies for Core
      ML, and a tier's fetch taking only the network a library needs
- [ ] The hot pixel others test counts a neighbor as lit by ratio and
      sigma alone, so a defect's own bleed into the next photosite
      (about three percent of its excess) spares it; ask the excess to
      be a fraction of the candidate's, measured on the lanterns' one
      recurring site (§229)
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
- [ ] The Sony ILX-LR1 opened: not in rawler's camera table, the
      sensor the a7R V's; upstream (issue 230, 2026-11-28)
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
- [ ] `greycard info` follows a DNG's SubIFDs with no cap on depth or
      count but the offsets seen: slow on a crafted file, never a panic
      (§839's review)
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
- [ ] A Canon CRW has no date, ISO, shutter, or embedded preview here: rawler's CRW decoder reads no EXIF and no preview from the CIFF heap (tag 0x2007 holds a JPEG), so such frames sort after dated ones and their thumbnails are developed; upstream to rawler. `gpr` is in none of the packaging or desktop file lists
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
- [ ] A test that a virtual copy's develop key in the index takes a file's decode version in, for a DNG and an ARW (§981); and a raw with no embedded preview keeps its quick-develop thumbnail across a decode change.
- [ ] Sizes a file claims, checked before rawler allocates (the 2026-12-20 fuzz crash): the raw image of a DNG (data in the file for uncompressed and lossless JPEG, and a cap near a gigapixel), its masks, and a Sinar STI thumbnail are still unchecked; the fix belongs upstream in rawler's decode_strips and decode_tiles, and a patch is written.
- [ ] A root thumbnail over 16 megapixels is refused: check a phone DNG whose only preview is a full-size root (a 48 MP ProRAW), and raise the cap for compressed roots if one is.
- [ ] An RW2's index read logs rawler's JPEG warnings, three a file,
      since only the embedded JPEG's EXIF is fetched and the rest
      reads as zeros; and a Panasonic maker note that sits only in
      that JPEG is still not taken (issue 800)

### Masks, fill, and models

- [ ] A model on the GPU waits while the remove's UNet opens ahead, 9 s
      on an M5, and the wait cannot be canceled when the frame is left;
      a runtime that hangs on a lost device holds the turn for good (§961)
- [ ] `Gated::with` is public and can hand out a session outside its
      turn; an owned output kept past its session would release it
      ungated (§961)
- [ ] The remove's fill of a window past 4096 is softer than its
      surround, made at 1024 and enlarged five to seven times: the
      remove in tiles, or a detail pass over the enlarged fill (§916)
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
- [ ] A Fast fill losing the device on an integrated Radeon (RADV
      Renoir, 27 GiB unified): lost 4.5 s into the UNet's run, the
      fill left unmade; whether a tiled decoder or a UNet not kept
      open avoids it is not known (pixls, a tester's log)
- [ ] A fill too large for the card, refused before the card's budget
      is first read (§799): today that one waits for the walk
- [ ] A radial mask's outline drawn where it acts under a keystone:
      it assumes square axes, so its far side is off at a strong
      tilt; wants the ellipse mapped through the perspective (found
      at issue 291)
- [ ] The parts masks kept by a file's content hash alone: a save
      from another app that leaves the hash as it was (the same
      length, a change past the hashed head) finds the old masks,
      as the edit's pictures did before 0.14.0
- [ ] A part's "pick a person" ask surviving into a new mask: making
      a mask clears the tool in hand but not the ask (found reviewing
      issue 363)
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
      change (§729), about 8 s each on a wide window; make it once when
      Crop closes, the old fill standing in meanwhile. Each crop tried
      also leaves a fill file of about 161 MB that nothing prunes
      (owner held the build 2026-12-22)
- [ ] The editor crashes inside the model runtime when the card runs
      out of memory under a generative removal that was let begin: the
      check passed with 7.7 GiB free for a need of 7.1, another program
      took memory before the load, and the failed allocation was not
      survived (seen 2026-12-22 on Linux, WebGPU). Wants room left
      beyond the need, a check before each model's load, and a refusal
      that says so; a runtime kept in a process of its own would
      survive the rest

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
- [ ] The film is untested with masks, soft proof, and HDR output,
      and has no chapter in the guide beyond the tab's line (§917)
- [ ] A base missing from a preset or a hand-written sidecar is
      matched at each develop and not written back (§911)
- [ ] The film's keys: a key salted in the instant between the
      start's read answering and the flag's set misses the re-read
      until the reducer re-keys it; and `Store::use_for_tests` has
      no caller (§917)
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
- [ ] Grain in an export made larger than the frame: check that it is
      drawn at the export's size and not scaled with the picture (a
      pixls tester, 2026-11-22); unverified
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
- [ ] A luminance range mask on a scene raw is refined with the stored
      Exposure even when Light is switched off; the window and the
      export agree, so only the mask's reach is off
- [ ] The film's data is one store for the whole process, so a UI test
      of a raw under a film cannot run beside the others; the Exposure
      and Light switch tests under the Film use a picture instead
- [ ] The Film tab on every frame (§982): a test that Shift+F opens it on a picture; the tool's translator comment and the Shift+F keys line name only the film look; NEGATIVE shows a drag handle where it is the tab's only section.
- [ ] The Negative's auto points (§983): a leak wider than the holder's edge band, or light through the film over 0.1% of the picture, still stands for the clearest film; bright detail smaller than a cell no longer sets the white; the grid is not mirror-symmetric.
- [ ] The Negative's grey line (§991) takes a warm light on a white ground for grey: a sunset or a tungsten room with little sky loses up to a stop of its warmth in blue, as the percentiles alone lose most of it; no cheap guard held in review.
- [ ] The Negative's grey line (§991) under a moving crop: the points still step when the only grey leaves the crop (0.9 stops in a forest with a 5% grey strip), and by 0.25 to 0.35 stops at three steps beside a wall of one hue; a frame that is one hue reads 0.4 to 1.2 stops off in blue.
- [ ] The Negative's tests (§991) take 19 s where they took 5: the two crop tests convert whole frames and could run on smaller ones.
- [ ] A converted scan (TIFF) can want more warmth than a picture's Temperature gives: the slider stops at +70 mired (12000 K) and a tester's sheet stayed blue there (Discord, 2026-12-22). A wider range for a frame Negative converts touches the slider, `offset_to`, and the hold in the develop, and changes rendering.
- [ ] The Temperature's value on a picture is cut short at its end ("+70 mir...") in the panel.
- [ ] A TIFF has no stand-in while it develops, so the frame before it stays up under the new frame's name until the develop lands; its kept edited picture could stand in, or an empty ground.
- [ ] Film on a frame Negative converts prints the picture a second time; the guide says so, and nothing in the panel does (the owner held standing it down, 2026-12-22).

### Library, sidecars, culling, and search

- [ ] A focus bracket's run (§910) is still split by a picture of
      another name beside a shot, and by a camera HEIF or TIFF of
      the same name: only the same-name JPEG is passed over
- [ ] On a slow share the list's read still reads sidecars for
      files with no row, with no time limit, and waits on the disk
      before the index's rows show: rows first, the disk after
      (issue 615; the folders' and the open frame's looks are bound)
- [ ] A list read resolves each new folder's mount by reading the
      mount table again, a few hundred ms at launch on a big library
- [ ] A pass set aside for saying nothing keeps reading while new
      passes start on the same mount, several walks on one slow
      share at once (issue 615)
- [ ] "isn't reachable" is said of a root whose pass was only set
      aside as slow; it wants words of its own (issue 615)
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
- [ ] The scan clears a row's marks on a stat I/O error, the watcher
      ignores a `.gcd` deleted, and a refused frame on screen is not
      read again after the launch pass (issue 603's review)
- [ ] A rating joined by time lets a machine whose clock runs ahead
      win with its older rating (issue 603's review)
- [ ] A Lightroom root at the path the catalog names is taken on one sampled file being there,
      with no check of sizes; the guess's size check would turn down another library at a
      reused drive letter (issue 497's review)
- [ ] A save rereads the XMP it is about to rewrite whole, with no
      bound (`xmp::stage_dated`); every other read stops at 64 MB
      (§705). Bounding it makes the save of a larger one fail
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
      camera's JPEG beside its raw mapped onto the raw's frame (wants a
      catalog made with JPEGs as separate photos; none held has one); a
      Flip carried, not counted (the Upright transforms are, §789); a camera
      rule passing some cameras carried once the filter has a union of
      terms; a root guessed from a folder holding part of a shoot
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
- [ ] A root looked at again (§787), what is left: a read that
      never returns, a root offline at launch, files failing one by
      one, and a disk that drops while nothing reads it. The log
      from issue 329 showed none of these (§788)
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
- [ ] A root that is another program's package, or lies in one, is absorbed by a parent root added later: its rows are forgotten or go stale by the order of things, and no walk reaches it again; refuse the absorbing (needs words), and the same staleness holds for a frame opened by hand in a package (§920)

- [ ] A Compare tile read too early (§1017): a develop that ends during a tile's first read, or while its second read is in flight, can leave the tile on the camera JPEG until it leaves the tiles and returns; the resend of the worker's tiles does not ask again for a develop the pool turned away meanwhile; after a failed second read a click on the tile no longer retries; no test for a develop ending mid-read, a waiting read dropped by a new list, or a filter change with a stale develop through the real pool; the extra read's cost on a slow share is unmeasured; not tried by hand in a window.
- [ ] Compare on Developed, never-edited tiles (§921): a raw with a
      Lightroom XMP not yet taken shows our default, not Lightroom's
      edit; a change of the lens default leaves the tiles on the
      camera JPEG until the next step; and stepping through
      thousands of them can push edited frames' kept pictures out of
      the cache
- [ ] Keywords read from a sidecar (the 2026-12-20 fuzz failure): `flat_words` and `lightroom_paths` still compare every pair of words on a save; a Lightroom-style packet with a `|` inside a part and parts left out of dc:subject still reads back differently after a write, so the weekly fuzz may report it again; a test for the leaf check in `Said::held` on an Adobe packet.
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
- [ ] Read 2026-12-22, not reproduced: an XMP that will not rename into
      place (held open on Windows) fails the frame's sidecar save too,
      and every later save of that frame
- [ ] Read 2026-12-22, not reproduced: renaming a look replaces an edit
      whose save had failed with the old file on disk
- [ ] Read 2026-12-22, not reproduced: an edit made while a frame waits
      in a slow move is lost when its folder is left and opened again
      before the move lands; a save kept through a move that then fails
      says nothing
- [ ] Read 2026-12-22, not reproduced: Quit from a Mac's menu skips the
      last retry of a failed save and a followed frame's write
- [ ] Read 2026-12-22, not reproduced: moving rejects, Move back, moves,
      deletes, and a look's rename wait on a hung share with no limit
- [ ] Read 2026-12-22, not reproduced: an edit made while a delete runs
      is not saved when the delete fails
- [ ] Read 2026-12-22, not reproduced: Move rejects and Move back only
      log a sidecar that fails to move, and take one of two sidecars
- [ ] Read 2026-12-22, not reproduced: an import landing on an orphaned
      sidecar opens with the old edit
- [ ] Read 2026-12-22, not reproduced: Forget missing drops collection
      references to frames on an unplugged drive that is not a root, and
      `library index --tree --prune` deletes an unplugged drive's rows;
      both want a rule for a drive away against a folder deleted
- [ ] Read 2026-12-22, not reproduced: one failed stat marks a present
      frame missing, and forget asks the disk while holding the write
      lock
- [ ] Read 2026-12-22, not reproduced: accented names do not match
      across Unicode forms, and a name given in another case can make a
      second row
- [ ] Back from Develop to Compare (§1019): when a compared frame was
      filtered out meanwhile, Compare opens afresh, steps to the next
      frame, and leaves the selection at that one frame; the zoom is
      still kept in several forms

### Merge: HDR, panorama, and focus stacks

- [ ] A panorama's cylinder axis is chosen from two span measures 5 degrees apart: a hand-held portrait
      sweep that is short, tilted, and wobbling over about 4 degrees still takes the wrong cylinder and is
      refused (three frames 25 degrees apart, tilted 10, read 499 degrees around), and a portrait sweep with
      `--reference` at an end frame is laid about 340 degrees around. Choose the axis from the plane the
      frames' optical axes sweep, as leveling fits it (issue 681)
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
- [ ] A focus stack of X-Trans frames tested: the synthetic DNG
      writer writes Bayer only (§739)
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
      per-frame learned denoiser offered in the action and the command
      line; the measurement on a real tripod bracket
- [ ] Phase 2's leftovers (§530): a merge in strips so the 100 MP cap
      can go (a 20-frame handheld set is refused only after its walk;
      two shifted 61 MP frames are refused, issue 417; first a
      150 MP merge measured and the cap raised if it holds);
      a sphere; the uncropped canvas; the learned denoise on by default
      once the store offers the tier; the lock check against a merge
      started in the same microseconds
- [ ] Phase 3's leftovers (§612): the merge on a real handheld bracket
      and a hand-stepped focus stack once they are shot; the deghost
      ledger's seam where its hard rejection meets the soft one at the
      reference's clip edge; the budget's row boundary on a mover; the
      4σ test against the demosaic's correlated chroma noise

### Export and interop with other apps

- [ ] A Lightroom import cannot be stopped once it writes: the stop
      is read during the look and once before the write, and Cancel
      does nothing after (PR 578's review)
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
- [ ] Read 2026-12-22, fix in work: Overwrite if changed writes over a
      file greycard did not make from the export queue and the command
      line, and one frame of a set can take a name planned for another
- [ ] Read 2026-12-22, not reproduced: `greycard develop --on-exists
      overwrite` can write over its own source, which export and merge
      refuse

### Speed and memory

- [ ] The shelf's pairs (§980): tests for `room_to_make` evicting two bases while pairs are held and for
      `pushes_out_where` popping a paired frame not kept (both mutations pass today), and a frame whose
      strength a sync changed served from its kept pair, not dropped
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
- [ ] An AVX2-and-FMA path for the wavelet chain's taps behind a
      feature check: about as much again on a desktop, nothing on the
      Mac; declined twice (§128, §164), and the non-local means has
      an AVX2 path since §999
- [ ] `stack.rs`'s warp: rows written the way the lens correction's and
      `register.rs`'s (§963) were, with captured models re-read per
      pixel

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
- [ ] The tests' scratch folders, what the drop guard left: the
      engine's `edited::Rig` drops its guard without stopping the
      worker, which can write the folder again; `Scratch` has no
      `must_use`; and edit-io's `key.rs`, `pp3.rs`, and `looks.rs`
      helpers and the ad-hoc `temp_dir()` uses are not converted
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

### Platforms, packaging, and code health

- [ ] Tests leave their scratch folders in the temp folder: the
      import tests one each a run, and the fill's past-the-cap tests
      28 MB each, which on a tmpfs is memory until the next boot.
      End them with `remove_scratch`, as the index tests do
- [ ] On one Windows PC `dxcompiler.dll` sat beside the editor and
      FXC still compiled the shaders; nothing in the log says which
      compiler loaded or why DXC did not (issue 600)
- [ ] The FXC guard accepts a component write whose index is not
      its counted loop's own counter (§904)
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
      on CI's Linux runner (`a_save_waits_for_its_develop_past_another_job`,
      2026-12-17): the test said ok, then the exit crashed; not seen
      here in the gates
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
      export's record, and a detached save at a move (§720). Only
      the export's record reads the XMP first, and the unreject
      keeps no mark and no turn
- [ ] `sheet-open()` defined from `sheets-up`, one list in place of
      two; the every-sheet focus test made cheaper, 45 s today (§664)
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
      down, and the viewport's 112 `Params` lanes given a layout
      check (an outside review, 2026-11-28)
- [ ] dxil.dll's own terms in the notices: ours is 1.8.2502.11,
      signed by Windows and in no DXC release on GitHub, so likely the
      Windows SDK's; the notices say whose it is and no more (§660)
- [ ] cargo-about from a pinned prebuilt binary where one exists, in
      place of a build from source behind a cache (§660)
- [ ] The rest of the close on a Mac's Quit, which ends the process
      from the event loop: the title's send, an import's stop, the
      worker's stop, and the index's close moved into the loop's
      exiting hook (§449)
- [ ] The engine's `headless::` GPU tests hang now and then when run
      in parallel, on master too; they pass one at a time
      (`--test-threads=1`), which is how the agents run them
- [ ] The indexer's serve loop holds seven pieces of state for
      passes put by, walks kept, and looks owed: one record a job
      if a fourth lifecycle comes (issue 231's reviews)
- [ ] The FXC loop check (PR 822) misses a `loop` with its own break test, a counter started outside the loop's block, an offset of an offset, and a base through a cast.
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
      `panel/filter_presets.rs`, `ai/rasters.rs`, `ai/depth.rs`, and
      `greycard-ai/src/cache.rs`; the export queue's is per process
- [ ] The settings file's other ways to be written over (a review,
      2026-12-21): one missing for a moment at the start reads as a
      first run; one that will not parse and cannot be moved aside;
      and on Windows a read held by a scanner or a sync client stops
      the session's saves, where a short retry would do. The files
      beside it (roots, filter presets, the export queue) are
      unchecked for the same

### The interface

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
- [ ] In-window menus (§907): a parent menu's row lights only after the
      250 ms rest while a submenu is open, and the wheel does not scroll it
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
- [ ] The filter's ranges, what is left (§695): Home, End, Page Up,
      and Page Down with a handle focused change the frame; both
      handles say one label to a screen reader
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
- [ ] A right-click on Compare's pinned picture acts on the frame
      beside it: the viewport's menu takes the open frame, so its
      Export and Edit in go to a frame that was not clicked, as its
      rating and Reset already did (a review, 2026-12-21)
- [ ] Alt's step in Develop, leftovers (§1012): an arrow key pressed
      in the middle of a Heal stroke opens the next frame with the
      stroke live, and its points go into that frame's repair
      (`patch_stroke` is not cleared at an open; before §1012); a test
      for the right button held; `can-visit` written from
      `can-mouse-step`; a try with a real mouse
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
