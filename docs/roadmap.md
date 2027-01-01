# Roadmap

Ticked items move to `docs/changelog.md` under their version, so this
file only holds what is not done. One line an item, the notes section in
brackets, and for a blocked item what it waits on and nothing more;
the reasoning lives in `docs/notes.md`. Next is the coming release;
below it is what we mean to build and what waits on something, each
by its theme. Requests not yet decided and the leftovers of landings
are in `docs/backlog.md`: an item moves here when we say yes to it.

## Next

0.15.1: fixes for 0.15.0, picked onto its release line.

- [ ] The fixes picked from master onto the release line, built and
      tested there as one: the Fill's memory (§1041), the card's room
      asked before a learned model, the Qualcomm drag (issue 739), the
      locked library's wait (PR 925), the menu on a keyboard layout
      without a shortcut's key (issue 930, PR 936), and Rust 1.101's
      lints
- [ ] The Mac and Windows checks of `docs/release-checks.md`

0.16.0

- [ ] The default preset, tried by hand (§1046), and the film's
      Halation and Grain amounts (§1042)
- [ ] The Highlights and Shadows guide at an edge (§1043) and the
      lens-shaped CA fit (§1039), both process 18, and the XMP kept at
      a save (§1038), tried by hand


## Planned

What we mean to build, in no order within a theme.

### Color, tone, and camera matching

- [ ] A toned monochrome style (sepia, cyanotype) fitted along its
      one toning curve: detected as not monochrome today, so it takes
      the color fit and can leak color where the set has no samples
      (issue 144, §665)
- [ ] Toning under a monochrome look: the tint, grading, and color
      curves run before the look table, so at full Strength a grey
      look erases them; a stage after the table, or the look routed
      through the black and white section (§665)
- [ ] A per-frame contrast term in the camera match's fit, measured
      first with `--match-compare`: the offset and slope oracle puts the
      held-out ceiling at 0.0131 per channel and 0.0146 under AgX (§238)
- [ ] The camera match's black cut on the camera's side only, or scaled
      to the curve, so a table fitted under AgX sees the toe it crushes:
      a quarter of the deep-shadow blocks per channel keeps are lost
      under AgX (§238)
- [ ] The comparison tool's baseline from one pipeline: render per
      channel from the same linear develop the OpenColorIO renders
      start from, so a difference is the transform's and not the
      export's lens profile, crop or look (§227, §230)
- [ ] The scene-referred tail's remaining parts (§226; the gamut op
      landed as §735): (2) the master point curve on a norm with the
      channels scaled by one ratio, the R, G and B curves per channel;
      (4) the clamp into the curves' range dropped once the curve's
      range is guaranteed. Each behind the comparison over the archive
      sets and its own notes section
- [ ] The camera match's developer runners' constants
      (`fit_lightroom`, `measure_baseline`), fitted under the clamp,
      refit under the gamut op (§735)
- [ ] The color curves' lightness axis near black: the shift is looked
      up by Oklab lightness, a cube root whose slope is unbounded at
      zero, so a few parts in a billion of light at a clipped channel
      read as a lightness near 1e-3 and a curve with a point under 0.05
      turns them into a cast of whole levels; the random parity test
      draws its points from 0.05 for that reason. Decide the axis's
      floor or shape so the curves are stable at black, and lift the
      draw back to the panel's 0.01. §239's fade at black (a shift reads
      light under 2e-6 as black) may be that floor; try the 0.01 draw
      over the seed sweep
- [ ] Camera match follow-ups (§181): the error held out over every
      frame (§240) deciding whether a new fit of the same body from
      another folder replaces the table there, where today more frames
      wins; the per-lens radial report fed into the vignetting
      correction; Sony's Picture Profiles and Panasonic's newer Photo
      Styles (§265)
- [ ] Camera match Refine: the frame on screen, or the selection,
      pinned into a group's sample and the group fitted again, with the
      pinned frames' error and the rest's said before and after; a
      pinned frame that will not register, or has an adaptive setting
      on, refused with the reason. Fast because each frame's block
      pairs are cached under the cache directory, keyed by the frame's
      content hash and a version of the default develop, so a fit over
      a group develops only the frames it has not seen; the held-out
      error over every frame (above) reads the same cache with one
      frame left out each time, and its per-frame list is what says
      which frames to refine with. Never a nudge of the table toward
      one frame: a refined table is still one fit over a sample, so
      the replacement rule still counts frames
- [ ] A DCP's look table read after the edit's Exposure, as DNG has
      it: a 3D table in the viewport's shader and the export's finish,
      under the masks' local exposure. Today it is read where the
      default develop would be, so an edit 2 EV up reads it 6.8° of
      hue off on saturated colors (§639)
- [ ] A switch on the Camera section for a DCP's look table, so an
      old edit can take it without choosing another profile and back;
      new words (§639)
- [ ] An Oppo's linear DNG, likely a gain table with no tone curve as
      a Galaxy's is (§839), wants checking on a file (issue 222); a
      DNG's own hue map and look table now go on with its own render
      (§1163), and three Pixel 9 frames did not come closer to their
      previews with the look table on: 9 to 13 ΔE00 before (§808),
      0.2 to 0.6 more after, greens righter, skies and yellows richer
      than the preview; about half of the distance is misregistration,
      not color; whether the phone makes its preview with that table
      is not known (measured 2026-12-31)
- [ ] A toned monochrome look (sepia, a split tone) passing a
      saturated color's part outside sRGB with its color, as a grey
      look did: told by its output varying little at one luminance;
      a Fujifilm Sepia match is fitted as color and needs the fit's
      side too (issue 232)
- [ ] A looks folder holding a `Fitted` of the user's own, on a file
      system that ignores case (Windows, macOS): the shared folder
      check compares names by case, so every fit is refused with
      "permission denied" (found reviewing §793). The check should
      compare as the file system does
- [ ] Calibration as Lightroom's: a hue and a saturation for each of
      the camera's primaries and a shadow tint, before the develop's
      color work, beside the camera profile (issue 131, 2026-11-11)
- [ ] Lightroom creative profiles (`.xmp` looks) read with their table,
      by a clean-room decoder from someone who has not read the DNG
      SDK's source, each fact's source written down; until then `.cube`
      is the way in (issue 334)
- [ ] Fit this camera's look from a JPEG beside the raw for makers
      other than Fujifilm (Digital Photo Professional, NX Studio);
      X RAW Studio's are in (§1112; pixls 61420, issue 1059)

### Raw development: cameras, lenses, and image quality

- [ ] The maker note's lens name upstream to rawler (§798), then our
      reader removed
- [ ] The profiled denoise's Strength reaching its wavelet stage,
      which runs at its own strength whatever the slider says, so the
      low end leaves the mottling and color noise it asks to keep;
      the default renders as now, other stored values move, so it
      needs a look at renders first
- [ ] A sharper green for the X-Trans CA correction's resample, one
      that uses the red and blue around each site as Markesteijn's
      first step does: the corner fringes are fitted as a lens now
      (§925), and the bench's figure against Bayer's (§343) has not
      been taken again since
- [ ] A tool for a broad out-of-focus color cast: §61's lavender bokeh
      discs, which the defringe cannot reach because the cast is wider
      than any local mean it takes (§74)
- [ ] The learned denoiser on a camera-merged raw (an Olympus or OM
      System High Res Shot, marked by maker-note tag 0x0804): the
      merge leaves noise correlated across neighboring sites of a
      color (0.3 to 0.5 at one step), which the model was never
      trained on and keeps as texture, removing 12 to 60% where an
      ordinary frame loses 75 to 85%; our noise measure also reads
      two to three times low on it, a symptom of the same. Denoising
      a 2x2-binned mosaic and bringing it back removed over 90% in a
      trial; the other way is weights trained on correlated noise.
      The profiled denoise copes better meanwhile (issue 278)
- [ ] Learned highlight reconstruction (§719): a small model trained
      on unclipped frames clipped by the benchmark (§677), 0.063 there
      against opposed's 0.093 with no channel left. Built, and hidden
      behind `GREYCARD_HIGHLIGHT_FILL` until the model work under
      Waiting is through. Left besides: the timing pass on real frames
      at 24, 45, and 100 MP, an X-Trans score, words for an edit
      naming a version the build lacks (and exit 2 from the CLI), no
      "at work" on a frame with nothing clipped, and the switch drawn
      dimmed while Light is off. It invents, so it is an option, off
      by default; the classical fill stays the default
- [ ] A generative fill trained for clipped highlights: the frame
      darkened two stops so the clip is a flat patch in an ordinary
      picture, a fill model trained to paint it, pairs made by
      clipping well-exposed raws; the object remover failed at this
      because it is trained to remove. Judged by eye, blind, not by
      error against the truth; an option like the generative remove.
      After the learned fill ships, and beside it, for clipped regions
      with real structure (clouds, fabric, faces); needing a GPU is
      accepted. A 16 GB card can fine-tune an existing fill model in
      about a day a run, or train a mid-sized feed-forward one from
      scratch on crops in several; a pretrained base's license and
      data want vetting, as the remove's did. First trial: a
      feed-forward fine-tune in a log-encoded space on the regions the
      learned fill marks large and textured, judged blind against it;
      the result cached so the view and the export agree
- [ ] Lens lines the matcher still crosses: Nikon AF, AF-S, AF-I,
      and P; Sigma's DG DN against DG HSM and its Art, Contemporary,
      and Sports; Samsung/Schneider D-XENON onto other mounts; and
      whether Pentax's F and FA Macro 100 share the D FA's optics
      (issue 197)
- [ ] rawler's DNG decoder reads the image data on a dummy read, so a
      DNG's `Stance` costs a decode; report and fix upstream, then
      drop the tag reader in `dng_mosaic` (§322)
- [ ] lensfun calibrates the Sigma 50mm f/1.4 DG HSM Art with a
      distortion k1 of exactly zero (made on a Canon 6D), so it gets no
      distortion correction where Adobe's profile straightens it; measure
      it and contribute the entry to lensfun (§142)
- [ ] rawler's lens database lacks the Sigma 28mm F1.4 DG HSM Art on
      the Canon mounts and the Sony FE 24-70mm F2.8 GM II, and finds
      two definitions for one Canon ID; each decode of such a file
      warns and asks for an upstream issue. Contribute the entries
      to rawler; until then those warnings are kept out of the log
- [ ] AMaZE's direction weights summed stably: where all four sit
      near 0 or 1 the sum cancels and a fast-math driver may differ
      from the reference; it changes renders, so with a process bump
- [ ] The profiled denoise's inverse just past its pole: a value in
      the narrow band above it still comes back far too bright;
      tried first on a real low-noise-floor profile with noisy
      black, and a process bump if the reach widens
- [ ] A lens named by hand for a frame whose file names none, a
      manual lens, written as the export's LensModel (issue 343)
- [ ] Fisheye lenses: today every fisheye in lensfun is left out,
      since the distortion code assumes a rectilinear lens. First
      their vignetting and chromatic aberration from the profile, the
      projection left alone; then an optional straighten (issue 364)
- [ ] A JPEG's lens found from its own tags for older Canons, as it
      now is for Panasonic, Olympus, and OM System (issue 343)

### Masks, fill, and models

- [ ] A relight: a light placed over the scene by its depth, after
      Lens blur and on the same plumbing (§870; pixls 61420)
- [ ] A deblur in a mask: estimate the blur and reverse it, for a
      subject a little out of focus, which a sharpen cannot bring back
- [ ] AI masks, after Sky (§175): a learned sky matte for dense canopies and twigs
      against glare, where the color-line matte fails (needs clean
      data we assemble); more hard negatives
      for the gate (sky-blue walls, a lake reflecting sky with none
      above it, a snowfield filling the frame); the fog's own plateaus
      where the labels are the sky's outline, and full-size noise
      wherever no floor applies (§345; the seeds and the clip still
      read the diluted map, seeding from the kept one made the
      outline worse); the sky's outline at the frame's top
      edge (a block of blue above a tree left to Foliage); the bimodal
      WebGPU prior
- [ ] Landscape masks, after the first four (§335): Mountain cut by
      the found sky at a ridge as Foliage is (the sum dips to half over
      ten raster pixels at a peak); Grass and Rock next, each a group
      the schema already names, after their hard negatives (a wheat
      field, bokeh, a rockface's plants, a concrete ledge), Ground and
      Road after; Cloud, Cliff, Hedge and a field crop by SAM 3 phrase
      (§252), which the labels cannot name; a cap of one group's matte
      by its neighbors' labels; spires the labels' step under-covers;
      more hard negatives for every bar (fog, snowfields, beaches,
      interiors with plants)
- [ ] MediaPipe's iris landmarks as the CPU fallback for the Iris
      part, where the crop cascade takes about 15 s (§252)
- [ ] Describe your own mask: a free-text field beside the presets,
      fetching SAM 3's text encoder on first use (1.4 GB at fp32, its
      fp16 untried), the phrase and its vector kept in the sidecar,
      and "not found" under the cut (§252: phrases for things absent
      topped out at 0.31). After the parts
- [ ] People: several parts asked at once. The menu's parts as
      checks with one button to make them, the person picked once,
      each part still its own shape in the one mask so it can be
      switched off or removed after; today each part is a trip
      through the menu and, on a group, another click on the person
- [ ] People: Hair and the other whole-route parts with an edge as fine
      as Whole person's (§279): Subject's matte cut by the part's
      neighbors (face, skin, top) as the kept cells, or a matte of the
      hair alone
- [ ] People: the solid fill Whole person has, for Top, Hair and the
      other whole-picture parts (§263)
- [ ] A People mask's person found across outfits and days by face,
      from the people confirmed in a shoot (issue 351's third step);
      the embedding in the index, never a sidecar (§253)
- [ ] A removal harness: 20 to 30 cases through Lightroom's Generative
      Remove and through us, blind pairs, scored (§380)
- [ ] A fill carried across a white balance change by the working
      space's 3x3 map where the stages between commute with it, the
      regrain drawn again; short of that, the mapped fill as the
      stand-in a pending patch shows while its fill is made again
      (§569)
- [ ] A fill kept across a change under it, a lens correction among
      them, so twenty fills are not made again for one slider; what to
      show where a kept fill no longer matches (discussion 59,
      2026-11-24)
- [ ] A fill's regrain where the ring around the hole is full of
      detail: a ridge against sky got heavy, blotchy grain in the
      filled sky at 1024 and at 512, the noise estimate reading the
      ring's detail as noise (2026-11-21)
- [ ] An existing fill's model changed in place (LaMa to Fast or
      Best), keeping its path, so a hard outline is not drawn again
- [ ] A fill in hand stopped between UNet calls when a develop is
      asked for, up to 36 s saved at 1024 (§569)
- [ ] A removal harness run with Fast beside Best, and a longer
      low-rate tail or a hole-mean term in the distillation's loss if
      the shards on large holes are worth chasing (§429)
- [ ] A generative fill kept as made, and not made again because the
      fill's version moved
- [ ] A dropper for the luminance window's edges and a swatch of the
      color window beside its sliders (§158)
- [ ] The models' adapter checked for a CPU type as the window's now
      is (§374): ONNX Runtime's WebGPU provider picks its own adapter
      through Dawn, and on a machine whose only Vulkan adapter is
      lavapipe it may run the models as software shaders, minutes a
      frame; the CPU provider is the right one there. Unverified
      either way; a run under VK_DRIVER_FILES naming lavapipe alone
      with a model fetched says which
- [ ] The generative remove on a card too small for it (a 4 GB card
      has Fast and Best greyed, §646), measured 2026-11-15: the fp16
      UNet holds 5.0 to 5.3 GiB on the card whatever the tile, so
      nothing fits 4 GB there. An 8-bit UNet (MatMul weights, a second
      2.9 GB file) runs on the CPU in 5 to 10 GB of RAM, 37 dB from
      fp32, minutes a fill, and on a 6 GB card at full speed inside
      both parity floors; 4-bit fails them. A CPU branch in `Remove`
      with a RAM check, and the file in the registry (issue 153;
      asked for again on a 4 GB card, issue 316)
- [ ] Refine edge at full resolution (§503): the fitted a·Oklab+b
      sent to the finish and the shader and applied per pixel, so the
      edge is finer than the 2048 grid's 4 px at 45 MP and a Sky's
      wide raster keeps its detail; and the filter off the window's
      thread while a slider drags
- [ ] A generative fill's patch holds only sRGB's colors: its window
      is clamped into sRGB on the way to the model and comes back so,
      feather included, where the picture around it keeps the working
      space's (audit, 2026-11-20; discussion 193 asked about gamut)
- [ ] ONNX Runtime's WebGPU Conv is wrong for input channel counts
      that are a multiple of 3 but not 12 (§399); report upstream with
      the reproducer under target/rorem/ortbug
- [ ] A phone's embedded depth read in place of the model's
      estimate, where the file carries one (issue 217)
- [ ] A Heal's or Clone's two pins shown as soon as it is made, not
      only once it is chosen in the list; and the source set by a
      second click after the repair is placed (issue 233)

### Develop tools and film

- [ ] With Film on, the six tone sliders act on the scene, before the film
      (issue 1004, agreed there; iblazhko builds it, asked on the issue
      2026-12-28; the film print's speed is in, §1134): Contrast, Shadows, Midtones, Highlights,
      Whites, and Blacks do the same job with Film on or off, global and
      in a mask, and §1013's print readings go. The Film section gains a
      slider for going past paper white, and perhaps one for going below
      the film's black, since the paper's limits are the film's property;
      Curves stay on the print. The cost is that every one of the six then
      waits on the film's print, so it comes with whatever makes that
      print quicker. PR 1011, its first part, is in (§1170).
- [ ] Grain rebuilt to be the best there is (the owner, 2026-11-29,
      who saw light and dark dots, not crystals, at a high Amount and
      Size). Measured against flat-field scans of four stocks: ours
      is a sparse field of round signed bumps, a few to a cell,
      added to the encoded value: excess kurtosis 1.8 to 5.8 where
      film's is 0.1 to 0.6, channels correlated at 0.93 to 0.99
      where film's are at 0.17 to 0.64, a tone weight that floors at
      55% where film falls to 20 to 40%, and, apart from the look,
      point-sampled below 1:1, so at 25% it keeps 2.8 times the
      strength averaging gives and turns to pixel noise. No editor
      has it right at every scale: darktable's and RawTherapee's are
      one simplex noise through a paper curve, Spektrafilm has the
      variance law and no texture. The design: a multi-scale
      Gaussian field with a closed-form pixel-footprint filter,
      through a mean-preserving level cut in a virtual negative's
      coverage, three partly correlated layers; staged as field and
      footprint, tone, color, controls, then a core shared with
      Spektrafilm. Every edit with grain changes, so a process
      step. Roughness keeps its field and gets a new meaning.
      Wants a step-wedge scan or bracketed grey-card scans for the
      tone curve and the Amount's scale. Report, figures, and
      scripts in the captures of 2026-11-29, grain-research
- [ ] Black and white on a dim, noisy frame still mottles under a
      weight (§802): a wider mean that stops at edges on every level,
      an à-trous of two or three passes into the held texture, where
      the two-level mean tried bled lips into skin
- [ ] The perspective in a paste and a sync, as a check of its own,
      for a tripod series of one subject, and the quarter turns and
      the flip; the crop and its angle go since §782 (§156, issue 553)
- [ ] A mask's Grain with its own Size and kind (§752)
- [ ] Point color, as Lightroom's Color Mixer has it: a color picked
      from the picture with a dropper, then its hue, saturation, and
      luminance shifted, with the range it reaches set on each of the
      three (how wide a hue, how saturated, how bright) and shown as
      a mask while it is set; several points on one frame. Finer
      than the mixer's eight bands: one skin tone or one sky without
      its neighbors. A color-range mask does the picking already
      (the owner, 2026-11-29)
- [ ] A Compress slider in the Light section: the guide plane of §85
      pulled toward mid grey by a strength, so bright regions come
      down and dark ones up together and the texture inside each rides
      on top untouched (Durand and Dorsey's base and detail, with the
      guided plane as the base; no new pass, the plane is cached
      already); an Auto from the frame's range in stops. One slider,
      not a filmic module with a shoulder and a toe. Wanted most for a
      merged bracket written with headroom; the plane's halo, which
      one slider moving it all would make count, is fixed since §1043
- [ ] A mark on the presets the edit now matches, every section a
      preset carries equal to the frame's, so several may show
      (issue 424); and a key for Reset to Original (issues 423 and
      222)
- [ ] A preset previewed while the pointer rests on its row, as a
      look is (§327); a preset needs a develop where a look swaps a
      table (issue 419)
- [ ] Edits made to every selected frame as they are made, the
      sections chosen once (issue 110, 2026-11-09)
- [ ] A preset that carries metadata fields (caption, a manual
      lens's name) beside the develop settings (issue 343)
- [ ] Presets compared before applying: two or four applied side by
      side for a moment, or a before/after split for one (issue 419)

### Library, sidecars, culling, and search

- [ ] The Back up sheet says "N frames already there have newer
      sidecars here" for every sidecar-only item, also when the
      archive's edit is the newer one coming home, or a join
      (`panel/archive.rs`, `sidecars_only`)
- [ ] A look rename still rewrites states, and reaches only the open
      folder's sidecars: looks by id (§724 step 5)
- [ ] A snapshot renamed on one copy returns as two after a join. The
      join by heads: a conflict copy for diverged heads, tombstones
      and the later name winning, and the cap over the joined graph
      (§724 step 7, §734)
- [ ] A newer build's unknown keys carried through this build's save,
      and a value `meta::loose` cannot read kept as it was rather than
      written back as its default: the fields outside the states now
      take a level, which stops an older build writing (§827); the
      carrying is designed there and not built. The same for a rating,
      flag, or keyword an older build writes to a newer build's
      sidecar, which needs the top-level catch-all, and for unknown
      fields inside an edit, or read-only kept (§734)
- [ ] The join knows a reconciled state by its English label
      (`RECONCILED`, matched by prefix and hashed into the state's
      id), so a reworded or translated label changes the merge across
      machines; the Lightroom import reads the label too, and history
      rows stay English under eleven translations. A step's kind as a
      field, a step named by a key, instead (reviews, 2026-11-11 and
      2026-11-28)
- [ ] A sidecar's history stored without repeating what did not
      change: each of the 50 steps of each version is a whole edit
      today, so a frame with brush masks and one virtual copy wrote 28
      MB, 1,021 mask shapes of which 39 differ (pixls, 2026-11-13).
      The writer of history entries as differences, which this build
      reads and never writes (§734)
- [ ] The collections sidebar with thousands of collections: one row
      a collection, 0.4 s a settle at 5,000 (§738)
- [ ] An edit made on another computer arrives when its frame or
      folder is opened: today the archive's copy is compared only
      before our own write to it, or at Back up and Bring back (§244,
      §734)
- [ ] A sidecar or an XMP changed on disk by another program noticed
      while its folder is open, the grid's rating and label following:
      today at the next read of the folder (issue 428)
- [ ] The filter bar's last two chips: a "none" chip for frames with
      no value for a facet (decide it with a library of phone JPEGs in
      hand), and an error row in the index for a file whose hash fails
      so it stops showing under every chip (§168). The all-roots view
      and the filter remembered between sessions are there since §174
- [ ] A file browser of our own for Back up and Bring back, to pick
      the folder on the other side and see what is there, and for the
      other places a folder or a file is chosen
- [ ] Re-map frames untouched since their import: an imported frame's
      history starts at the "Imported from Lightroom" state, so a
      later mapper (a fitted scale, a key newly carried) can be run
      again over every frame whose history holds nothing after it,
      with no edit of the user's moved; the mark the import leaves is
      what makes it possible, so it stays reliable
- [ ] A time zone shift beside the capture time shift: a "Time zone"
      choice in the sheet that moves the local time and the EXIF
      offset (OffsetTimeOriginal, OffsetTimeDigitized, the XMP date's
      zone) together, so the moment stays the same and a camera left
      on home time reads local; the plain shift keeps the offset as
      the camera wrote it, right for clock drift and wrong by the
      shift for a zone, which readers that combine the two will show
      (decided 2026-10-18, kept simple for 0.8.0)
- [ ] Lightroom's healed and removed spots brought across: the
      catalog's `RetouchAreas` (heal, clone, and the Remove tool's
      spots) as our Heal, Clone, and Fill repairs at the same places,
      so a frame cleaned up there is not dirty again here; a Remove
      spot needs a Generate, so it comes across as strokes or is made
      on first open. Until then the import report could count the
      frames whose spots stayed behind
- [ ] The camera's own copyright and artist shown read-only in
      METADATA (discussion 147, 2026-11-14)
- [ ] The focus score taken on the subject where the Subject mask
      finds one, on the frame otherwise (§559); the command line's
      passes scoring too
- [ ] Closed eyes said from the face parts the Parts mask already
      finds (§252), as a term and a mark on the tile, never a reject
- [ ] Pick the best of a burst by pairs: two frames of a stack or a
      selection side by side, the better kept and the next brought in
      against it, until one is left; the winner flagged or rated, the
      rest untouched unless asked
- [ ] A justified layout, each row's pictures scaled to fill the
      width, tried in the lightbox first: it shows a chosen few to
      compare, has no folder tiles and no column for the arrow keys to
      keep, and wastes the most on a portrait among landscapes. The
      grid keeps its fixed cells for the reasons §417 gives until the
      lightbox says whether it is worth their cost (issue 243)
- [ ] From the lightbox straight to Develop on one of its frames, and
      back to the same lightbox: an outlier seen there adjusted and
      compared again
- [ ] Focus peaking in the lightbox: its tiles are Slint images, not
      the viewport's draw, so Shift+J does not reach them (§542)
- [ ] Search by phrase: an image embedding from a CLIP-style model
      (SigLIP 2 a candidate, its license and training data checked)
      computed by the indexer from each preview and kept in the
      library index, never a sidecar; a phrase in the filter field
      ranked against them
- [ ] Suggested keywords from the same embeddings, kept apart from the
      user's own until accepted into the meta section
- [ ] People across a shoot (issue 351, a contributor's design and
      prototype): faces and figures grouped, a review view (cards,
      suggested duplicates, merge, split, "different", a name), a
      confirmed name written as a keyword so other tools see it, a
      Person facet and a `person:` term, and coverage: who has no
      frame at or above N stars. A model suggests and nothing is
      written until the user confirms. Face embeddings may be kept in
      the library index and nowhere else, never a sidecar or XMP
      (§253): off until turned on for a library, with a Forget faces
      that deletes them. Merges, splits, and "different" marks are a
      file a shoot beside the collections, keyed by content hash and
      box, holding no embedding. First the review view and the
      decisions on figures and the color signature, with AuraFace's
      recognizer and SFace measured beside it, not after. The indexer
      pass and the figure crops' embedding are shared with Search by
      phrase
- [ ] A status line and a cancel while Stack bursts reads a big
      root's previews, a minute a card and longer for Fuji
- [ ] The choices an edit looks up, recorded in it: the learned
      denoiser's model beside its tier, and the lens matched
- [ ] At 1.0, prior process versions offered: an edit keeps the
      rendering it was made under until its owner updates it
- [ ] A Lightroom, catalog, or pp3 import follows the other editor's
      own lens-correction switch (`crs:LensProfileEnable`, RawTherapee's
      lens section) instead of our default; the flag off on a lens with
      built-in corrections still means on, and no flag at all falls to
      the Lens corrections on new edits setting (§613)
- [ ] Folders opened outside every root looked at again as a root's
      folders are: opening a folder indexes it, but nothing passes over
      it afterwards, so when it is deleted its rows are never marked
      missing and stay in the index for good (§160's rule covers only
      what a pass reaches); a light look at those folders on the
      launch pass or the network poll, a gone folder's rows marked
      missing
- [ ] A token from a sidecar's load that its save requires: says
      whether the sidecar was read from disk or is a default (§640
      and §645 were this mistake), and lets a save see that the file
      changed under it
- [ ] A second pass over the launch's roots once their watch is up, as
      an added root and one back from a lost disk have; a watch that
      fails to start retried, not only logged (after issue 398)
- [ ] A folder emptied on a local disk told from an unmounted drive:
      the mount points recorded when indexed, as a share's are (§771),
      and only those kept when empty (issue 430)
- [ ] Camera tethering. First a followed folder: each new frame opens
      as it lands, with a preset if chosen, and a raw half written
      waits; the watch works today, the follow does not. Then our own
      PTP layer in Rust, with a transport for each system and no C
      library; the library and a probe are in for Canon (§1095), tried
      on one R6 Mark II, and for Nikon and Sony (§1100), which have met
      no camera yet; the editor does not use them yet
- [ ] A root on a bare mount point dimmed in the window: its look
      has no connection to the library's recorded mount points
      (§771, issue 231)
- [ ] Whole folders moved between roots, as frames are (§853): a
      sequence of frame moves with the subfolders made first, and a
      name already at the destination asks whether to merge (issue 99)
- [ ] A Lightroom catalog import adds as roots only the folders that
      hold the catalog's photos, not Lightroom's top folders whole
      (issue 642)
- [ ] Hierarchical keywords, what is left after the slash paths: a
      tree view of keywords, and a place to rename and move them
      (issue 505, §973)
- [ ] A rating or label changed on a JPEG or TIFF written into the XMP
      inside the file, when asked, for library tools that ignore
      sidecars (issue 768, PR 891)
- [ ] The window opened before the startup folder is read, and a
      sleeping drive waited for in the background with a banner
      (issue 565; the launch's look is bounded since issue 641)
- [ ] The open frame changed within a selection without letting the
      selection go, as Camera Raw's Alt+click and Lightroom's click on
      a chosen frame do (issue 110, 2026-11-09)
- [ ] A color label of its own for each version of a frame, kept in
      our sidecar, the frame's own still the XMP's (issues 431 and 1083)
- [ ] A time zone set for a camera that records none, so its frames'
      capture time carries an offset, beside the capture time shift
      (issue 326)

### Merge: HDR, panorama, and focus stacks

- [ ] A focus stack's spill where one or two channels clip, and on
      X-Trans: the hold wants all three at once, about a fifth of a
      blown area, and fires on no X-Trans frame; tell the clip a
      channel at a time (§747)
- [ ] A luminance range mask on a merge with headroom: lightness
      reads under the reference frame's, 0.49 of it at 3 stops (§741)
- [ ] A bracketed panorama in one step: the selection's frames
      grouped into brackets by their exposure steps, each bracket
      merged, and the results stitched; today each bracket is merged
      by hand first (issue 246)

### Export and interop with other apps

- [ ] A list of marks so text and a logo go on one export; a plate
      or shadow behind text; a bundled font so exports match across
      machines (§157)
- [ ] A key that adds the selected frames to the export queue with
      the sheet's choices as they stand, as Ctrl+E exports them; the
      key is not chosen yet
- [ ] The export queue's rest (§213): a queued set reordered or sent
      elsewhere, and the queued frames marked in the strip and the
      grid; the Folder row, the list, removal, Export the queue, and
      Clear landed (§409, §416, §430)
- [ ] Edit in with a set of frames, for an outside focus stacker
      (Helicon Focus, Shine Stacker), and its result back beside them
      as a merge's DNG is; also for a panorama tool or a keywording
      script (asked by a tester, issue 1056)
- [ ] Edit in on the picture itself, for a TIFF, PSD, JPEG, or PNG:
      a second entry an app, chosen at each send and never a
      setting, that hands over the file and no copy, so layers stay
      and a print makes no file (discussion 324, issues 345 and 346;
      Lightroom's Edit Original). The other app writes, we never do;
      its save shows through the watch Edit in has. Never for a raw.
      Our edit is not in what the app sees and still lies over what
      it saves, which the entry must say; the words are the user's
- [ ] Several export presets checked at once in the Export menu, in
      groups that check together, each written as its own set on the
      selection (discussion 774, PR 908)
- [ ] The Output folder kept per export preset (discussion 774,
      offered to opengeek on PR 1094)

### Speed and memory

- [ ] A slow GPU, integrated or a 2 GB card, runs the learned models at
      a minute or more a frame and stalls the desktop, at any tile
      (§431): time the first tiles and finish on the CPU below a floor
      (issue 181, discussion 168, issue 341). `GREYCARD_MODELS_CPU`
      keeps the learned models on the CPU meanwhile, for a tester's
      timing. One tester's: on a Zen 3's graphics a LaMa fill takes
      5.0 s on WebGPU after 5.6 s to open the model, against 1.0 to
      1.5 s and 0.4 s on its eight cores (pixls 61420, 2026-12-07)
- [ ] After a fill about 2.5 GB more stays on the card and 0.5 GB in
      RAM at 102 MP, likely the retouched picture as a second
      full-size copy with its upload; hold one where possible
- [ ] The learned denoiser's buffers stay on the card for the session
      after one denoise; give them back when idle or hidden
- [ ] The window at rest holds a third of a laptop's GPU on Windows,
      in the Library after a frame was opened (an RTX 5060 Laptop at
      2.3x, discussion 51, 2026-10-29); the same path here draws
      nothing at rest at that scale. The log says since 9680ffd4 when
      the window keeps drawing, with what was on. Issue 104's log
      (2026-11-09) decides it: 660 to 1085 frames a minute at rest in
      the editor, every one for a scope readback, nothing busy
- [ ] A Fast fill on a Windows GeForce RTX 3080 Ti takes 11 to 19 s
      for 24 UNet calls against under 3 s here, and once lost the
      device after a 76 s model load, which the watchdog restarted on
      CPU ops (issue 54, 2026-10-29); the slow path is still to find.
      The 512 UNet is held across a queue since §569 and §578, by the
      card's memory; the branch card-memory's tiers (20 GB decoder
      whole, 24 GB all three) are not taken up
- [ ] After a slider rests the settle's unsplit parts hold the card
      half a second; on an integrated card the sharpen's planes are
      remade at every develop (§745, §753); and a drag's first move
      can meet a prefetch stage already running, up to 1.8 s on an
      Iris Xe, since a stage gives way only at its end (§801)
- [ ] The SAM 3 encoder's session takes 46 s to build on WebGPU (the
      provider's shader compile, not cached across sessions); a tester
      with People masks pays it per picture the card is given back
      (issue 92, §611)
- [ ] A proxy develop for the fit view, as a placeholder and not a
      mode: 2x2 Bayer quads binned to one RGB pixel, shown only while
      the full develop is pending and replaced by it when it lands, so
      the fit view at rest is still the export (§90, §115). The
      camera's JPEG now stands in for the switch (§134), for about
      7 s at 102 MP and 1 s at 24 MP on an M5 (§479): showing it is a
      judgment on those. §270 builds the reduced develop itself, for
      the edited thumbnails
- [ ] The survey's ends for NEF, ARW, RW2 and DNG (§324): the IFD
      chain, EXIF and maker note walked to where they end and read as
      the head, the DNG's directory at its end as the tail, so those
      bodies read kilobytes over a share where today they read whole;
      a size cut through a TIFF is never safe, since a zeroed gap can
      make rawler ask for gigabytes, which aborts and no guard catches
- [ ] The export's finish on the GPU, or the reason it is not written
      down: the demosaic, CA, lens, Detail, dehaze, and sharpen run
      there since §600 and §607, but the finish stays on the CPU while
      the viewport runs its shader twin, which the parity test holds
      to the CPU; tiles at full size, with the CPU as the fallback and
      the reference (an outside review, 2026-11-02)
- [ ] One memory policy: the shelf budget, the focus stack, the
      denoiser's tiles, the remove, and each merge (§1108, §1129) size
      themselves, and unified memory is told from discrete two ways
      (an outside review, 2026-11-28)
- [ ] A new frame read off the card once at import: its probe maps
      and reads the whole ORF or NEF, then the copy reads it again; a
      TIFF-directory head for the probe, or the probe taken from the
      landed copy (found with issue 317)
- [ ] The denoiser's disk cache sized for a shoot: 8 GB holds about
      70 frames at 45 MP, so an export of 300 runs the network again;
      and its write off the export's path
- [ ] An export from the window borrows the window's denoiser, Sky,
      and fill sessions; today it loads a second copy of each beside
      them, twice the card's memory on a small GPU
- [ ] An export batch timed in the window's own queue and on a small
      or integrated GPU, where a tester's job took days (discussion
      59, 2026-11-06); a batch from the command line is timed (§761)
- [ ] Mimizan stays on the processor where the GPU is the slower of the
      two: an integrated Radeon took about 20 s against the processor's 7
      (§935)
- [ ] The film's GPU print in bands, for under the nine full-frame
      planes it holds now (§1015): 3.7 GB at 102 MP

### Platforms, packaging, and code health

- [ ] Inline tests of over 1,000 lines move to files of their own, the
      ten largest first (index.rs is 19,139 lines, 13,425 of them one
      test module); a pure move, after the branches in review land
- [ ] index.rs split into about ten files under index/, index_paths
      (560 lines, 13 parameters) kept whole in that step; after its
      tests move
- [ ] deliver() in panel/deliver.rs (1,679 lines) as one function an
      outcome, Developed and Opened first
- [ ] The worker's run (worker/engine.rs, 3,355 lines, up 610 in nine
      days) given a struct for the open frame, then its job arms moved
      out; alone, in small steps
- [ ] On Metal the window parts from the CPU by up to 33 levels at one
      to five pixels of the parity sweep's small frames, each with
      Black & White, a look table, and masks; skipping Light, the
      point curves, or Black & White clears it. Real frames stay
      within a level. Find the stage on a Mac
- [ ] CI's Mac leg requires no GPU, so the viewport's tests have
      never run on Metal there
- [ ] Homebrew's cask (homebrew-cask, `greycard`) reads each release:
      the DMGs' names, the app's name, and the minimum macOS are its
      contract, and a raised minimum needs the cask edited by hand
- [ ] The editor's window stops drawing on GNOME Wayland after
      sitting covered on another monitor, while clicks go on being
      handled, and comes back minutes later: winit 0.30 waits on a
      frame callback mutter does not send. The log names the stall
      (`window: a press ... no frame since`). A winit patch that
      redraws a window whose callback is held back is on a branch; it
      needs a hosted fork, the notices, a review, and its report
      upstream
- [ ] A window test that finds a control by its label or its place can
      pass for the wrong reason: the panel builds only the sections in
      view, so what it finds depends on the window's height. One failed
      on CI alone at the 0.12.0 cut; the rest want an audit, and ids
      (2026-11-17)
- [ ] `greycard.exe` beside the editor on Windows: double-clicked,
      or run from Win+R, the command line is a console that opens and
      closes. A name or a place that keeps it out of the way (§684)
- [ ] Slint built without its default features, so its OpenGL
      renderer and glutin leave the binary (discussion 168); check
      `cargo tree -i glutin` first
- [ ] The start again on a refused device (§781, issue 288) seen on
      the tester's Intel HD 520: real WARP and DX12 were never run.
      And its cost there: a refused start or two at every launch,
      since nothing is remembered; a memory that cannot strand a
      healthy machine is the open design. A rung that kills the
      process outright still shows no window
- [ ] CI telling a pull request what it lacks: code changed with no
      test, and the changelog, roadmap, or notes index edited
- [ ] A first review of every new pull request written before we
      read it: reachable or not, tested or not, a verdict
- [ ] Replies in batches: drafts by kind approved in one sitting, a
      bot asking for the log and version a bug report lacks, and a
      stale request for information closed
- [ ] A scope page, what greycard is not, written with the roadmap's
      tidy; and the items a pull request is welcome for marked
- [ ] Before anyone else gets write access: the signing and notary
      secrets in a GitHub environment that asks for the maintainer's
      approval, used by the release and package workflows
- [ ] Before anyone else gets write access: master takes changes by pull
      request with a code owner's approval, and a `CODEOWNERS` file
      names who owns which area
- [ ] The AppImage offering to install its desktop file and icon, as
      the tarball's `install.sh` does: without one GNOME has nothing
      to match the window to, shows no icon, and may group it under
      another program (issue 294)
- [ ] The learned tools on a glibc older than 2.38: the bundled GPU
      runtime's `libwebgpu_dawn.so` needs 2.38 where the CPU-only
      runtime needs 2.27, so Ubuntu 22.04 (2.35) may have no learned
      tools at all. Fall back to the CPU-only runtime where the
      bundled one will not load. Reported on 20.04 (issue 294) and
      seen on Linux Mint 21.3, glibc 2.35 (issue 343's log)
- [ ] A size report in CI: the files and functions over a line count,
      printed on every run and compared with master's, as a report and
      not a gate, so growth is seen when it happens; outside the tests
      the largest are the library's index (17,558 lines), the rawler
      backend (9,910), finish (9,442), walk (8,728), and the catalog
      reader (8,374), and the first to split are startup and mask
- [ ] One maker-note container reader: `decode/style.rs` holds three
      TIFF readers, two BMFF walkers, and the Nikon header parsed
      twice, so a bounds fix on untrusted bytes is made more than once
- [ ] The unwraps counted down: about 230 `unwrap` and 380 `expect`
      outside tests, most of them lock `expect`s in the engine and
      the rest in the window and the models; a lock helper that
      recovers a poisoned mutex, `?` with context where a Result
      already flows, and the count printed by the size report so it
      only falls (an outside review, 2026-11-02)
- [ ] `greycard develop` through the stage list: the CLI's develop
      calls core ops in its own order (architecture.md), the one path
      outside `walk`; a `Purpose` for it, so there is one pipeline
      (an outside review, 2026-11-02)
- [ ] The worker's `run` given an `OpenFrame` that owns what is owed
      to the frame on screen: `run` is 1,995 lines with three
      hand-rolled state machines, and each deferred phase costs about
      300 (an outside review, 2026-11-28); 2,745 lines and about
      23 loose variables for the open frame by 2026-12-21
- [ ] `Ai` cut down after its split into `ai/`: 65 fields (102 by
      2026-12-21), 11 of them
      test-only, `Side` repeating seven; a fill ledger, a short's
      state, and the sessions as structs of their own; a request
      struct for the raster chain's eight arguments; `fill_or_run`
      (347 lines) and `raster_of` (262) in parts; the 1024-or-512
      removal choice as named states
- [ ] `finish.rs` cut down: 9,442 lines by 2026-12-24, 7,902 at the
      review, with a four-deep chain of 12-argument functions (an
      outside review, 2026-11-28)
- [ ] The highlight fill's trainer in the repository, since its
      weights ship in every binary (§719), and the X-Trans trainers'
      Python environment pinned (an outside review, 2026-11-28)
- [ ] A fuzz target that reaches the decode, and the sparse readers of
      formats other than a DNG's preview, which `dng_preview_pieces`
      covers (a review, 2026-11-28)
- [ ] The three durable-write variants made one (an outside review,
      2026-11-28); at least eight by a second review's count
      (2026-12-21), some without the disk sync or the Windows retry:
      the sidecar's writer moved into core first
- [ ] Split symbols kept for each release, so a stripped build's
      backtrace can be named (review, 2026-11-11; the read-only tokens
      and SHA256SUMS are §657)
- [ ] SignPath's padded version check changed for a version that is
      not six characters long (1.0.0), in `packaging/signpath` and in
      SignPath's copies (§732)
- [ ] A workflow that refreshes the translation catalogs on master
      after a merge that changes the window's strings, its tools
      pinned; after 0.15.0, and only if the batches leave translators
      behind (master's template may run behind meanwhile; a release
      branch or a tag fails on one)
- [ ] GPU work that runs past a driver's timeout: an Intel UHD hangs
      seconds after the start, an AMD card resets during a generative
      fill (issue 434, pixls 61420)
- [ ] greycard turning its shader variants off by itself on NVIDIA's
      535 driver, where a GTX 1060 froze the whole machine at the
      first frame after one was built (§806; issues 343 and 472): a
      week with `GREYCARD_SHADER_VARIANTS=off` had no freeze. Then the
      tester told that the variable can go
- [ ] The frame count a run's first two minutes log every ten seconds
      taken out again, or kept to the first span
- [ ] The branch names SignPath allows tightened, now that signed
      releases show a tag's request and its ref (§732)
- [ ] Self-update from the editor: when the check (§186) finds a newer
      release, an opt-in Update button on the Settings sheet downloads
      the platform's package, verifies it against the release's
      SHA256SUMS (§657), installs it where the running copy was put
      (rename and relaunch on Windows, the bundle and its quarantine
      flag on the Mac, the tarball's folder or the AppImage on Linux),
      relaunches, and rolls back if the new copy does not start; the
      release page stays a click away. The Windows and the Mac builds
      are both signed now (§732, §440), which it waited on (§186)
- [ ] `GREYCARD_TEXT_SNAP` removed, now that the text fix is confirmed
      on Windows (§773, issue 271); the fix reported to Slint, and the
      copy under `vendor/` dropped when a release carries it
- [ ] A "Which file do I want?" table at the top of each release's
      notes, a direct link a row, and how to tell an Apple silicon Mac
      from an Intel one and an ARM PC from an x64 one, there and in
      the guide (issue 480)
- [ ] The log kept longer: a couple of days' sessions, not the last
      four (issue 398)

### The interface

- [ ] A setting changed by a held key and the wheel, a two-finger
      scroll, a drag, or the arrows, a key a slider, each bound on the
      Keys page, the whole hold one step in the history; its name not
      settled (issues 375 and 804, discussion 303, PR 821; aimed at
      0.16.0)
- [ ] A crop that cannot stay about its own center under Angle or the
      tilts jumps to the frame's middle; step it toward the center
      instead (PR 336, discussion 149)
- [ ] The note of edits not saved is out of sight in the lightbox,
      with every pane hidden, and in the grid while an import's line
      shows; so is the archive's note beside it
- [ ] A sheet's close gives the focus back to the control that had
      it, not the window: a field under a second sheet stops taking
      text until clicked. And Escape closes the top sheet first, where
      today the model sheet over another outlives it (§664)
- [ ] Left for a screen reader: menu items have names but no role
      (Slint has no menu-item role: upstream); pane edges as sliders
      need a name each ("Left panel width", and so on, the owner's
      words) and their size as a value; crop handles and the curve
      need focus, arrow keys, and a value read out; a chip cannot be
      held out by a screen reader's press
- [ ] A CJK region's typeface for a user whose window is in another
      language (from the system's locale), and in the watermark's
      own font collection (§727)
- [ ] Every section switch and button a bindable action in the keys
      table (§390), so a key applies the lens correction or opens the
      crop; a key that applies a named preset beside it
- [ ] A reference view: a frame pinned beside the one being edited,
      the panel live and the reference untouchable, drawn from the
      developed preview the thumbnails keep so it costs no second
      develop; a frame menu entry and a key to pin the current frame,
      the compare's split, replaced by pinning another, cleared by the
      key again, kept across frame changes and not across runs.
      Asked for to match color and exposure across frames (issue
      339; pixls, 2026-12-02). The frame's own Original beside the
      edit, side by side or split, is there since §863. The full version,
      the reference redeveloped at the viewport's size and following
      a proof, waits for someone to ask
- [ ] The UI scale changed live, without a restart: the scale-changed
      event dispatched on the open window, then every cached size
      checked (the window fit, the strip's row heights, the viewport
      texture, the snapshot path), with the factor pinned in the
      screenshot tests. The §377 handler's dispatch is the machinery
- [ ] Draft translations marked in the language picker (an outside
      review, 2026-11-28)
- [ ] Words to judge in the app and sign off, a line a feature:
  - [ ] The two fill words: too large for this card, and Patch at work
        on it (§799)
  - [ ] The Effects tab's name and key, and its sections' look and
        words, Lens blur's among them (§874, §875, §894)
  - [ ] The Library filter (§893): "Your photos will not be affected."
        where the rest of the window says frames
  - [ ] "Keep the zoom between frames", the setting's name (§902)
  - [ ] The Film tab and its key, Shift+F (§911, §917)
  - [ ] The film data in Settings and Jobs (§915)
  - [ ] The Navigator's zooms (§913)
  - [ ] The import's `{total}` token (§914)
  - [ ] The Library toolbar and VIEW (§921): "Pin this photo on the
        left" and "swap the pinned photo" where the rest of the window
        says frames
  - [ ] The Import sheet's choices (§923)
  - [ ] The hot pixel repair (§924)
  - [ ] The vectorscope's target letters (PR 651)
  - [ ] The filmstrip bar (§926)
  - [ ] A failed develop's status line with the sidecar's reason (PR
        691)
  - [ ] The demosaic menu's "mimizan" (§927)
  - [ ] The Negative section (§937)
  - [ ] The Look switch in the history (§938)
  - [ ] The side panels (§939)
  - [ ] The top bar's Export menu (§945): "Choose format, size and
        more" wants its Oxford comma
  - [ ] The four-line guide (§944)
  - [ ] LOOK's line under a running fit (PR 708)
  - [ ] Alt's frame step on the Keys page (§1007, §1012)
  - [ ] The lost-GPU banner (§887)
  - [ ] The filter's reasons for a bad value, in the status bar
- [ ] A tooltip with the whole label where a switch's label is cut
      short, as a slider's has (issue 127, §642)
- [ ] A color and a weight for the crop's guide lines, thin and white
      today and hard to see on a bright picture, the perspective
      guide's and the level's with them, thin on a dense screen (a
      tester, 2026-12-02; issue 307; asked again on reddit,
      2026-12-21)
- [ ] Perspective's Auto moved into the section's header, as Light's
      is, so the section is a row shorter
- [ ] Shortcuts under the Korean input: a table from the 2-set letters
      to the keys under them (issue 720)
- [ ] A Favorites tab: a right-click on a section's heading puts it in a tab
      of the user's own, in an order of its own, remembered between
      sessions (discussion 771, PR 776)
- [ ] Sections switched off in Settings: a list of the Develop panel's
      sections, each shown or hidden, so the panel stays short as more
      are added. A hidden section's values still apply to a frame that
      has them, and the panel says so (discussion 788, PR 856)
- [ ] One held key stepping through a list of sliders the user picks
      and orders in Settings, the slider's name shown over the
      picture, beside a key a slider and chosen in place of it (issue
      375; after PR 821)
- [ ] A second key for the Original at its own geometry, uncropped
      and unturned, with the view fit while it shows (issue 198); it
      needs a develop of its own, the kept Original being the edit's
- [ ] A mask renamed by a double-click on its row in the list; today
      only by the name field of its section (issue 285)
- [ ] The crop frame easier to take hold of: an edge is grabbed along
      its whole length today, but a tester found only the corners
      (reddit, 2026-11-14); measure the edges' reach, widen it, and
      show the resize cursor over it; the corners too, which
      answer only within 10 px, fiddly on a trackpad (issue 401)
- [ ] Before and after: the picture against a chosen history step or
      snapshot under a wipe the pointer drags, a history row's context
      action setting the Before and leaving the frame clearing it, as
      Lightroom's Copy History Step Settings to Before; and the last
      render kept when a section is switched off or on, so Denoise's
      toggle shows its difference at once under the wipe instead of
      after the whole chain runs again; two snapshots side by side
      asked for too (pixls, 2026-11-01; issue 107, 2026-11-09; issue
      100, 2026-11-13; issues 339 and 1092)

## Waiting

Blocked on something outside the code: a file, a hand run, an upstream answer. Each line says what it waits on.

### Color, tone, and camera matching

- [ ] A DNG's forward matrix dropped when it contradicts its color
      matrix and the file has no profile tables, in place of naming
      CHDK (issue 201); waits on Adobe-converted DNGs to calibrate
      the distance, since a profile's pair sits 14 to 20 ΔE apart
- [ ] Color accuracy against a chart: a 48-patch chart shot per camera in
      daylight and under tungsten, kept with the samples, and an ignored
      test that develops each at the default edit and prints the mean and
      worst ΔE per patch, the greys' neutrality and the skin row; the
      first absolute color number, before any matrix work. Waits on the
      chart arriving (ordered 2026-10-13)
- [ ] AgX made the default display curve, after the camera match below
      is refitted under it and §141's baseline and §143's medians are
      re-measured under it: sidecars written before the flip read as
      per channel (a schema rule, so no edited picture moves), a
      picture with no sidecar gets AgX; the viewport timed on an
      integrated GPU and lavapipe first (§231). The match under AgX is
      10 to 20 percent worse than under per channel on the same frames,
      all of it per-frame lightness, and better than today's per channel
      once the exposure match converges (§238), which it does since §240.
      Waits on a refit of the library under it
- [ ] Profile making from a chart shot, after dcamprof (§78)
- [ ] RawTherapee's DCP profiles offered for a fetch: they are made by
      that project under the GPL, so they can be hosted by us as the
      Sky model is and fetched into the profile directory from the
      Camera section for the bodies they cover, a one-click profile on
      Linux before the chart shot exists (§78); with attribution and
      their license shown as lensfun's is. Waits on a tester asking,
      since it covers a fraction of bodies and the chart shot is the
      real answer
- [ ] The default's saturation and the reds' skew, measured under AgX
      once it is the default (§230): the per-channel curve's slope
      added chroma in the mid-tones that read as over-saturated beside
      ACES 2.0 and AgX Punchy (§227), and its yellow skew of bright reds
      is what the eye expects where AgX holds them and they go pink.
      Measure the default develop's chroma by lightness band against
      the camera JPEG and a Lightroom export on the reference set, and
      the reds' hue the same way; Punchy's saturation and the camera
      match's fitted table are the two places to put the answer, not a
      skew of our own. Waits on AgX as the default
- [ ] Reference frames for the feel: eight frames with a Lightroom edit
      each and the greycard values that match, a check of the default
      develop's brightness against the embedded JPEG, a slider response
      weighted to the first third of the travel, an Auto from the
      histogram (§85). Seven frames in and measured (§143); the
      baseline landed from them (§141). Still wanted: Lightroom bases
      for the forest, the torii, the pagoda and the flowers. Start from
      §150: the set, `tools/reference/`, where each control stands and
      what is open
- [ ] Whites and shadows reshaped against the set: whites moves only
      the top where Lightroom's moves the mid-tones, and wants two more
      frames of whites exports; shadows over-lifts the mid-tones of a
      low-key frame; the tops still sit 0.1 to 0.2 stops under
      Lightroom's where they are not the sensor's clip (§143, §145,
      §149, §150). The range decision is made (§315); wants the Lightroom
      whites exports
- [ ] The contrast filters weighted by chroma through the whole range,
      so a filtered sky keeps its gradient instead of going down as one
      flat band (§87). A change to the default look; waits on the
      reference frames
- [ ] The black and white base grey: Oklab lightness, where every other
      editor mixes the channels, so None starts flatter across hues than
      people expect (§87). A change to the default look and to every
      mono edit written; waits on the reference frames
- [ ] The gamut op under AgX (§735): AgX keeps process 1's finish, a
      look table cut per channel at its entry and the output sharpen's
      hold. A trial (2026-11-22, CPU, sRGB) found no clear win: the
      op's top after AgX's rail changes nothing without a look and
      turns hue with one; the op in AgX's place takes about 5% of
      chroma from saturated colors with no look at all. Left as it is
      until a frame of the owner's clips under a look
- [ ] Leica in camera match, the rest: other bodies than the M11
      (an M11-P, M11-D, SL3, or Q3 frame in two styles would say
      whether their notes read the same), and a film style's Contrast
      and Saturation, which the file gives only as lower or higher:
      Saturation scaled chroma by about 13% a step and Contrast was an
      S-curve on one scene, so both could ride on one fitted look
      (§774)
- [ ] The window's own monitor for the profile, without choosing it.
      Waits on the Wayland color-management protocol reaching Slint's
      winit backend (§17)
- [ ] HDR output. The same wait; check each Slint release (§5, §17)
- [ ] Wide-gamut output: a profile away once the compositor says which
      monitor (§17)
- [ ] Blender's sRGB and P3 guard rail lerps the luminance toward the
      opponent-compensated one by its 0.08 power; that step is Eary
      Chow's and his generator carries no license, so the port ships
      darktable's form of the rail, which departs from Blender's sRGB
      table by a 99th percentile of 18 levels on saturated colors
      inside Rec.2020 (§231). Waits on a license from its author, or on
      a derivation of our own from the method

### Raw development: cameras, lenses, and image quality

- [ ] The noise estimate reads up to twice a plane's own
      neighbor-difference variance in deep shadows, on a Bayer frame
      as on a monochrome one (§668); waits on a measurement across
      cameras
- [ ] Dehaze alone still collapses the capture sharpen's threshold
      on a noisy frame (ISO 3200, Dehaze +50: to zero). The guide
      could be taken before Dehaze too, at the cost of changing
      Dehaze-only edits (§643); waits on a measurement
- [ ] The camera's frame on an Olympus High Res Shot: unverified for
      lack of a sample, its note taken only where it passes the
      plausibility and decode-area checks (§681; issue 145)
- [ ] The rest of a phone's DNG (§474, §513, §808): `WarpFisheye`
      and `FixVignetteRadial`. A 48 MP ProRAW and a JPEG XL one are
      unseen: rawler decodes JPEG XL tiles, and asserts where a
      stream's size and its tile disagree
- [ ] Samples below black kept through the demosaic: measured (§549),
      the clamp lifts the darkest 1% by 3% at ten stops under white
      on an ISO 1250 frame, under one raw unit, and dropping it would
      rework four demosaics, the CA passes, and the denoise's
      transform. Waits on an ISO 12800 frame with true black in it;
      `examples/below_black.rs` takes the table again
- [ ] Per-camera hot pixel defect map. Waits on a place for per-camera
      data and a way to take dark frames in (§13s). It is the only
      sound cure for defects that come in pairs, a site and the one
      above or below it of another color: about 170 pairs on a 45 MP
      frame at ISO 6400 reach the learned denoiser and leave colored
      specks (issue 269). In one frame a pair cannot be told from a
      sharp star split between two sites; a rule that repaired pairs
      was built and taken back for that, and
      `a_sharp_point_split_between_two_sites_stays` holds the line.
      A map could also be built with no dark frame, from sites that
      stand out in the same place across a shoot's frames
- [ ] The sharpen's corner radius offset. Waits on a per-lens notion (§21)
- [ ] Segment highlights' rebuild modes. Waits on a frame that shows the
      need (§13o)
- [ ] Nikon High Efficiency, after the stream's own curve (§867):
      Adobe DNG Converter's decode of our frames against ours, as a
      check of our own; HE* from a Z8 or Z9. Waits on a Windows or
      Mac machine for the converter
- [ ] Nikon High Efficiency in the published builds: the JPEG XS
      patent pool charges per copy and exempts nothing (§176); the
      macOS system decoder is the one way around it, and a slim one:
      Nikon's stream departs from the standard (vendor bytes in its
      capabilities, a longer picture header, three bytes a component)
      so a conforming decoder should refuse it, and would return the
      four components, not the mosaic; Apple's RAW engine, if it
      opens the file, gives a developed picture with no mosaic. A
      probe to run on a Mac is kept in the captures of 2026-11-29
- [ ] Canon Dual Pixel RAW's second image read for highlights: it is
      one half of each pixel, a stop darker, so the first stop over
      the clip is measured where the summed image clipped. rawler
      parses the dual track and decodes it only through a
      process-wide environment switch (`RAWLER_CRX_RAW_TRAK`), so
      first a decode parameter upstream; then alignment, the
      half-image's falloff, and a blend held to the clipped regions
      and eased where the picture is out of focus (parallax). CR2
      ignores the index. Wants frames with blown highlights; RawDB
      has R7 dual files (discussion 59, 2026-11-14)
- [ ] A radius in the sensor's pixels (§796) for the merges it leaves
      at 1: an HDR or panorama we make from High Res frames, and
      Panasonic, Sony, and Fujifilm pixel-shift files, which wait on
      the decoder telling them apart
- [ ] A DNG from a raw pre-processor that has corrected the lens,
      corrected again by our profile: PureRAW 6 warps for distortion
      (0.5% at the corners of six M11 frames) and says so nowhere in
      the file, only who wrote it (Software) and that it is linear.
      Start such a frame with the Lens section off, the choice still
      the user's. Nothing tells a corrected file from an uncorrected
      one: a Q2 frame converted both ways has the same tags, sizes,
      crop, and XMP, no opcode list, and differs only in its dates,
      digests, and pixels (discussion 311). So the rule is by who
      wrote it: a linear DNG whose Software is PureRAW starts with
      Lens off. The first edit is built from the index row, which
      keeps neither the Software nor that the DNG is linear, so this
      takes a column and a library schema step; whether a cached
      thumbnail then goes stale is not settled
- [ ] The learned highlight fill is hidden (`GREYCARD_HIGHLIGHT_FILL=1`
      shows its switch). hl-2 keeps hl-1 to regions the training
      reached (§719 1f). Round three's retuned weights lost the blind
      round of 2026-12-24: hl-1 picked in 5 of 18 pairs, the retune in
      none, 13 alike, so hl-1 stays and the retune is dropped. Left
      for model work: a small sun disc, a sky through branches, and a
      blotchy sky in far pieces; a retrain at whole-frame scale on
      real brackets
- [ ] HEIF, what is left (§825): a PQ or HLG file, a Canon's or
      Sony's `.HIF`, tone-mapped and not refused; an HDR file known
      only by its ICC profile, or with a `meta` past the head we read,
      told; a `.HIF` beside its `.RAF` and a HEIC beside its DNG taken
      as a pair; a run on Windows with a libheif installed and on an
      older libheif; AVIF beside it from a pure-Rust decoder
- [ ] Hasselblad beyond the X2D 100C: FFF is not listed, since our
      pin's rawler picks its decompressor by the body and not the
      file, and a Flextight scan is an FFF too; upstream goes by the
      Compression tag since dnglab/dnglab#1026, which waits on a pin
      bump. The X2D II 100C has an entry in the pin, untried, and the
      907X has none; no XCD lens is in lensfun. Upstream, with a
      sample of each (issue 222)
- [ ] Find a lens ranks a body's native mount ahead of adapted ones
      (RF before EF on an RF body), which waits on the mount carried
      in the picker's options (§795)
- [ ] The lens picker's list held back while its popup is open, which
      waits on Slint's ComboBox saying so; and "made under" hashing
      the profile folder's subfolders (§725)
- [ ] Canon headroom (§716) on more bodies and ISOs: the 850D at ISO
      100 holds 0.45 stops and waits on a bracket to show that band
      linear; any other CR3 body needs a frame blown in every channel
      a shutter and ISO
- [ ] Light above the declared white on other makers, small and
      unproven (survey, 2026-11-20): Sony A7R V 0.10 stops at ISO 640,
      Nikon Z6III 0.05 (lossy HE frames only), OM-5 0.04; each waits
      on a bracket. The GFX 100S II's green and blue clip 0.002 to
      0.011 stops under its white (the format's maximum, rawler has no
      entry): the clip flag still catches them, by 0.27% at the
      closest; a measured white upstream would make the margin honest
- [ ] Drop the rawler `[patch.crates-io]`. Waits on a rawler release
      after 0.8.0 with what the pin carries: merged upstream since,
      the Deflate float writer (dnglab/dnglab#896) and GoPro's VC-5
      (#1016) among them; still open, #1023 (Nikon HE), #929 and #1021
      (lens ids), #937 (R8 Mark II), and #1041 (RW2 EXIF) (§524, §867)
- [ ] rawler's RW2 decoder divides by zero on a zero height (§160;
      dnglab/dnglab#850), and its NEF, RAF, and RW2 decoders panic on
      a zeroed tail (#852); both are open upstream, and the survey's
      guard (§324) catches the panics meanwhile
- [ ] The makers' embedded lens corrections, exact where a file carries
      them. Waits on rawler surfacing them (and the Panasonic lens name)
      (discussion 187)
- [ ] rawler reads a Pentax DNG's lens from its maker note; our own
      read (§737) goes when it does. The patch is written; waits on
      the pull request
- [ ] lensfun lacks the smc PENTAX-FA 35mm F2 AL, so a K-1 with it
      finds its body and no profile (issue 197)

### Masks, fill, and models

- [ ] "Finding people" ran forever and the masks broke after, on
      Windows (issue 44): waits on the reporter's log
- [ ] The fill's grain estimate capped by the develop's mosaic noise
      model, built once and parked, its branch since gone (§398): it
      bound on no frame tried, and its flat tile reads silent on a
      clean bright frame. Waits on a fallback to no cap on a silent
      tile, the DCP map modeled, the learned denoiser's leftover
      measured across ISOs, and a frame where it binds
- [ ] Refine edge steps between 0 and 1%: off, then the edge fit over
      its smallest reach, which smooths a speckled range mask at once
      (discussion 59, 2026-11-12); waits on a measurement
- [ ] The GPU Subject model on Windows adapters: its remaining
      Splits need nine storage buffers; an adapter allowing fewer
      falls back to the CPU. Runs on WebGPU on an M5 Mac
      (2026-10-24); check Windows (§159)

### Develop tools and film

- [ ] The license of the film data's three unlabelled files: its
      author was asked on 2026-12-13 to confirm it; one with other
      terms is credited or replaced (§915). Waits on the answer
- [ ] A scene mode for the R, G and B curves: the color curves on
      log-encoded scene values before the display curve, in stops about
      mid grey, as a grading tool (what Resolve's log controls do),
      beside the display-referred curves and not in their place; waits
      on the scene-referred tail above, which decides where the curve
      sits

### Library, sidecars, culling, and search

- [ ] A delete against a rename loses the rename, and three machines
      joining in turn can undo a rename (§734); waits on the join by
      heads
- [ ] The Lightroom mapper, after §342: the scales the fit proposes and
      did not ship (highlights, blacks, the curve, the mixer's bands)
      wait on a second shoot with export history; six exports from
      the catalog of about 280 (the user's, on Windows): a virtual
      copy of one GFX frame and one R5 Mark II frame with every
      develop setting reset, then each with Shadows +50 alone, then
      Highlights -50 alone, into the shoot's export folder so the
      history pairs them, to tell the profile curve's shadow lift
      from the sliders' reach (both bodies sit a stop under Lightroom
      below L 0.3); the mixer's green band against Lightroom's; Adobe's
      `BaselineExposure` from a DNG per body as the generalization
      check; whether an unedited frame of a body takes its offset on
      import (today only edited frames do, so neighbors land 0.9
      stops apart); the refitted Provia, Reala Ace and R5 Mark II
      tables proposed by the fit darken against the no-look render,
      a question for the camera match before they are installed;
      the grading wheels' scale, shipped at two thirds by eye
      (§365), from exports with only the highlights or the shadows
      wheel set, and the lightness curve against Lightroom's
      Blending and per-wheel Luminance, which the mapper does not
      read
- [ ] darktable's XMP history imported as RawTherapee's profiles are
      (§328, §340), if a tester asks
- [ ] A capture zone from a maker note, what is left (issue 326): a
      Canon's TimeInfo (0x0035), whose TimeZone seemed to hold the
      daylight hour already on one R6 II file, so it waits on more
      files; a Nikon JPEG or HEIF, which takes another path; and a
      file with OffsetTimeDigitized alone, whose Original should be
      that and not World Time. A shifted capture time keeps the
      zone, as below
- [ ] A Lightroom catalog macOS will not let us read says only "unable
      to open database file": say that macOS refused and where to
      allow it. Waits on its words (issue 368)

### Merge: HDR, panorama, and focus stacks

- [ ] Next: the re-merge's rename over an open file tried on Windows
      with §558's retry in `promote` (§541, §543)
- [ ] A focus stack's highlights tried on real frames at one
      exposure with a blown area (§743)
- [ ] The focus stack's available-memory readers run on a Mac and on
      Windows: compile-checked only (§709)
- [ ] A focus stack's faint texture tried on a real stack of eight
      frames or more, and its time measured in a release build: the
      bed is the only evidence (§740)
- [ ] A focus stack's placing tried on real frames at one exposure:
      a tripod, fifteen frames or more, a flat textured target at an
      angle, shot both ways (§746; issue 134)
- [ ] A focus stack shot on a rail placed by a shift alone: with a
      fixed objective and the camera moved, every plane is taken at
      one magnification, so the scale we fit for a breathing lens has
      nothing to find and can only mislead on frames that are mostly
      blur. Told from the frames or chosen; waits on a tester's
      reference stack of 400 to 500 frames with Helicon's results
      (email, 2026-11-29)
- [ ] A merge of X-Trans frames under the learned denoiser tried on a
      real bracket, and a focus stack's memory with it measured: the
      190 bytes a pixel is Bayer's (§756)
- [ ] A merged DNG's embedded preview past 1024 px: rawler's
      `DngWriter::preview` shrinks anything wider to fit 1024x768, by
      nearest neighbor; wants a size in dnglab's writer, then a pin
      bump (`merge::PREVIEW_SIDE`)

### Export and interop with other apps

- [ ] A post-export command in an export preset, run with the exported
      paths, so `immich upload` (or any other tool, a Flickr uploader
      among them: issue 265) takes the developed picture; the destination folder for a watched library is the
      pool's naming-and-destination item. The XMP check (§195) is done
      (discussion 292); the command is being built there, in steps
- [ ] Edit in, the rest of it (§499, §577): the edited TIFF's watch
      kept while the file is listed rather than an hour; a DNG any app
      writes within the hour is taken, Lightroom's Enhance among them;
      a slow share starts the app late with nothing on the status
      line; a hand-over is forgotten when greycard closes midway. Try
      the Mac launch on the machine first: nobody has run PR 322 there
      (issue 208)
- [ ] A paragraph in `where-greycard-fits.md` on greycard as the raw
      developer for an Immich library, from the XMP check's results in
      discussion 292: Immich finds the sidecars itself, nests keywords
      split at `/`, and leaves greycard's fields alone when it writes
      back; a tag added in Immich stays in Immich (§973)

### Speed and memory

- [ ] The remove on unified memory (§826), what is left: a 102 MP
      frame on the 24 GB Mac run again on the landed build, the
      sessions seen let go; and an integrated GPU on Linux or Windows,
      which shares memory too and is left as it was
- [ ] The background readers' memory measured on a Mac (§800): the
      log's buffer line beside the footprint, on 100 MP raws
- [ ] §753 on Metal: the pan after a Detail move at 102 MP, and what
      making the sharpen's planes costs per adjustment there
- [ ] Three planes on Metal and D3D12: bit-identical and no slower on
      Vulkan, unrun elsewhere; and the shelf's 53 bytes a pixel is the
      Mac's measured 57 less the four dropped, not a measurement (§758)
- [ ] The remove's UNet at a frame's first fill in the editor after a
      restart: 27 s and 40 s on the M5 before §482, whose bench loads
      them in 1.5 to 2.6 s from a warm cache. The window says
      "preparing..." while it loads and the load starts when the Fill
      is taken in hand (§490). Time the editor's own first fill, cold,
      before taking this off
- [ ] The prefetch's mount check on a Mac (§707): `getfsstat` is
      untested there; open a folder on a share and one on a local
      disk and read the log's prefetch lines
- [ ] The Subject model back on Core ML: explicit zero pads get it
      through the parser, but the Neural Engine's compile ran past
      25 min and the GPU alone is four times slower than WebGPU
      (§477); waits on a compile that finishes in seconds
- [ ] The generative remove on Core ML: on WebGPU over Metal a UNet
      call is 2.5 s on an M5 and 8.7 s on an M1, so Best is 71 s and
      230 s warm, Fast 18 s and 70 s, and the first load 17 s and
      47 s (pixls, 2026-10-28). Waits on the UNet and VAE exported
      for the ML Program compiler at fp16; the Subject Conv's parse
      fix carries over, its Neural Engine compile time may too (§477)
- [ ] The GPU's memory on an 8 GB Mac: the local contrast's planes
      are made per run on unified memory already, and a Clarity move at
      102 MP peaks at 12.1 GB on a 24 GB M5 (§479). Waits on an 8 GB
      Mac at 45 MP
- [ ] A sidecar batch's writes a few at a time (four or eight) where
      the share rewards it, measured on a network share and on a Mac
      first (§498)
- [ ] The window's loan (§786), what is left: an export from the
      window lending as a removal does; the loan kept over a slider
      move or a stroke where it now goes back and out again; and the
      figures from a real 8 GB card. Waits on a tester with one
- [ ] A Clarity or Dehaze move at 102 MP took 2.2 s and 2.0 s on an
      M5, nearly all of it the capture sharpen run again after the
      move (§479, §480). The one-pass sharpen (§811), the sharpen of
      what is on screen first (§745), and quicker box filters have
      been in since: a tester measures 0.64 s a Clarity move at 102 MP
      on an M3 (issue 506). Waits on both measured again on our own
      Mac; drop this if they hold

### Platforms, packaging, and code health

- [ ] A Mac's tagged window (§816), not yet run: System on an sRGB
      display, and a window moved to a second display
- [ ] A second stall under the same patch: mutter 51 never applies a
      commit carrying `wp_commit_timer_v1.set_timestamp` until
      something else repaints, reproduced with a small C client, and
      seen for 51 s on NVIDIA with explicit sync. Waits on the report
      to mutter, and a run with `__NV_DISABLE_EXPLICIT_SYNC=1`
- [ ] No frame is drawn while minimized (issue 195): tried on X11
      only; waits on a Windows run, on an AMD card if one is at hand,
      with `wgpu_core=debug` showing no `configuring surface` lines.
      A Mac's display-link frames pass the guard by
- [ ] A file opened from the Finder opens in the editor: the delegate's
      `application:openURLs:` is written but has not run on a Mac;
      try a double-click, Open With and a Dock drop, at launch and
      while it runs (§148)
- [ ] The CPU-only ONNX Runtime (§358) run on a processor without
      AVX2, under QEMU user mode with a pre-AVX processor model or on
      a real machine from before 2013; built and reviewed on an AVX2
      machine only (issue #23)
- [ ] The render gate (§733) enforced on macOS and Windows. Waits on
      `render_gate_spread` run on each
- [ ] The Discord linked from the site once it has its first posts
- [ ] `onnxruntime-intel-mac.yml` clones microsoft/onnxruntime, gone
      from GitHub since 2026-11: the Intel Mac library attached to our
      release still serves, but it cannot be made again until the
      source has a home
- [ ] The window told from another app's by GNOME: one tester's
      shows Remmina's icon and is grouped with it (issue 294, Ubuntu
      20.04 on Wayland); how it was installed and started not yet
      known
- [ ] The Finder's reopen of a running greycard (a Dock click with
      the app open) brought to the running window; it comes as an
      Apple event winit does not deliver (§504)
- [ ] A GPU path for the models on Windows on ARM: pyke publishes an
      ARM64 Windows build of ONNX Runtime with DirectML, no WebGPU,
      and DirectML ships with Windows, so ort-dylib could make our
      library from that archive and the models would leave the CPU
      there. Waits on a tester running the aarch64-windows package
      at all (§372), then on reading what the DirectML provider
      needs beside the library
- [ ] Slint's plugin for coding assistants tried once it ships in a
      release (slint-ui/ai-plugins, announced 2026-11-30, its docs
      still unreleased): a skill for `.slint`, and a server inside
      the running window that reports the accessibility tree and
      takes input, which our snapshot and key runs cannot. Waits on
      the Slint version it needs; the server behind a cargo feature,
      off in a release, and only ever on a private session bus
- [ ] ort rc.13 ignores every `ep::WebGPU` option (the key prefix is
      applied twice); greycard sets them through a config entry
      instead (§159). Fixed in ort rc.14; rc.15 builds and passes
      on our ONNX Runtime 1.28 with `api-27` kept (trial on the
      branch `worktree-agent-af1fe58eca13b72c8`, 2026-11-18), needs
      one unsafe call to keep mapped weights off the heap, and has
      no exit hook, though §714's ending stays; move when we want
      the options or ONNX Runtime 1.31, alone, after a close after a
      denoise on Windows
- [ ] ARM64 Linux, shipped since 0.14.0 and no longer tentative: waits
      on a tester's word on a Raspberry Pi 5 (Vulkan on v3dv, its
      largest texture, the runtime's processor floor); a time limit on
      tentative legs once the expression is linted (issue 236)

### The interface

- [ ] A left-click that closes the picture's context menu makes the
      picture jump toward the click, on Windows at 1:1 (issue 179);
      the right press's release may never reach the viewport. The
      menus are drawn in the window since 0.15.0 (§907): waits on a
      look there
- [ ] On a Mac, the first click in the export sheet opened from the
      picture's menu goes to the picture and zooms it (issue 281); the
      panel's Export button is right. Perhaps the same lost release,
      and perhaps gone with the menus drawn in the window (§907);
      wants the Mac
- [ ] A right-click while a menu is open does not close it, on Windows
      (issue 179); waits on a look there under the menus drawn in the
      window (§907)
- [ ] Words left in English in a translated window, each waiting on
      new strings: the scope tabs (Wave, Parade, Vector); the models'
      descriptions under Settings, Models (greycard-ai's registry);
      the noise model's choices; a new mask's default name. And the
      filter's flag chips share the frame menu's verbs ("Pick",
      "Reject"): a "flag" context of their own
- [ ] The draft catalogs (de, es, it, ja, ko, pl, pt_BR, zh_CN,
      zh_HK, zh_TW) read by native speakers; each has its glossary and the
      choices most in doubt listed for the reader. Spanish first in
      doubt: "sección" for a section of the develop panel, where a
      reader expected "herramienta" (a tester, 2026-12-02); changed
      across the catalog or not at all
- [ ] The work-area fit (§500) tried on the Mac with a large and a
      side Dock and on Windows with a task bar at the top and two
      monitors of different scale; built from the sources, not run
- [ ] A missing camera profile said where the user looks: the
      status line, and a preset or a sync that would spread the
      missing name; the export's report says it, as it does a
      profile that is there but will not read (§373)
- [ ] A touchpad's pinch zooming the picture, and its sideways scroll
      panning it, on GNOME Wayland: one tester's pinch does nothing
      and the scroll pans up and down only (issue 296, Ubuntu 20.04);
      Ctrl with the scroll zooms. Unverified here
