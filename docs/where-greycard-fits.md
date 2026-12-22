# What greycard stands for

A raw editor for professional work, with accurate, natural color and
rendering, that keeps your folders in charge and runs on Linux, macOS,
and Windows. This page says what it is built on, how it sits beside
the other editors, and what is built so far. Updated for 0.15.0,
December 2026.

## The tenets

### Image quality first

Fundamentals before features. The bar for every tool is simple: the best
there is. We are not finished until we're there. The pipeline works on
the light the camera caught and applies the display's curve last, so
a stop of exposure is a stop wherever you take it: color stays
natural as you push, highlights keep their color instead of going
grey, and skin stays skin. Every operation in the pipeline has a
reference and a test, run on every push.

### Your camera's color, measured

greycard can learn your camera's own rendering from the JPEG inside
your raws and lay it on as a look. Your starting point is your
camera's color, not another company's idea of it.

### Folders are the truth

Your folders hold your photographs; greycard's index is a cache it
can rebuild. Ratings, flags, labels, and edits live in a sidecar
beside each file, and in XMP for Lightroom and darktable. Move a file
outside greycard and nothing breaks. The library keeps working with a
drive unplugged or a shoot on a NAS.

### Local AI first, always

Masks by subject, sky, and people, the learned denoiser, and learned
fill all run on your machine. No account, no subscription.

### Linux is first-class

Built on Linux first, with a native interface, and packaged for macOS
and Windows from the same code. Not a port.

### Familiar, and powerful without clutter

The interface feels familiar and approachable, and a Lightroom
Classic catalog comes across. Underneath it is its own editor through
and through. A correct pipeline is hard, and making it feel as
immediate as the sliders people know is harder; that is the work. The
depth is there when you reach for it and out of the way when you
don't.

### The best of every editor

- **Lightroom:** the library and the culling pace, with your folders
  in charge and no catalog to own them.
- **Capture One:** the standard it holds color to, for free.
- **DxO PhotoLab:** denoising the raw sensor data with a learned
  model, in an editor with a library.
- **darktable:** the scene-referred pipeline and its profiled
  denoiser, behind controls a Lightroom hand already knows.
- **RawTherapee:** the demosaic, capture sharpening, and defringe,
  with a library and culling around them.

Ported code names where it came from and who wrote it, in each file.
That is why greycard is GPL-3.0-or-later.

### Made with care, by people who use it

We edit our own shoots in it, so what gets fixed first is what gets
in the way of a real client gallery. It is early, and says so: 0.x
releases are test builds, nothing planned is counted as done, and
**Report a problem** in the editor fills in your version, OS, and
GPU.

*Great software can be free, and free software can be great.*

## Side by side

Where a cell says planned, the design is in `notes.md` and the item
is in `roadmap.md`; nothing planned is counted as done.

| | Lightroom | Capture One | DxO | darktable | RawTherapee | greycard |
|---|---|---|---|---|---|---|
| Pipeline | display | display | wide gamut, display | scene | mixed | scene |
| Working space | ProPhoto | proprietary | DxO wide | Rec.2020 | ProPhoto | linear Rec.2020 |
| Color managed to the monitor | yes | yes | yes | yes | yes | yes, with soft proofing |
| Camera color | Adobe's | in-house, the best | DxO's | matrix | matrix, DCP | matrix, DCP, and a look fitted from the camera's own JPEG |
| Demosaic | Adobe's | proprietary | proprietary | RCD, AMaZE | AMaZE, RCD, dual | AMaZE, RCD, dual; Markesteijn and Mimizan for X-Trans |
| Denoise | AI, local | AI, local | DeepPRIME | profiled | profiled | profiled, and a raw-domain network that runs locally |
| Masks | AI people, sky, objects | layers | limited | parametric, drawn | local adjustments | gradient, radial, brush, by lightness and color; subject, object, sky, landscape, depth, and people's parts by model |
| Retouch | remove, generative | heal, clone | limited | retouch | spot removal | heal, clone, learned fill |
| Library | the catalog is the truth | sessions and catalogs | weak | database plus sidecars | file browser | folders as truth, index as cache; browsable offline, archive backup; edits on two computers joined through the archive; collections by content, surviving a move |
| Culling speed | fast, embedded previews | fast | slow | slow | slow | fast, from the embedded JPEG, or a local preview for an offline or network drive |
| Tethering | basic | the reference | none | gphoto2 | none | planned |
| Stacking | HDR, panorama | HDR, panorama | none | none | none | HDR, panorama, and focus, each to a linear DNG from the frame menu |
| License | subscription | subscription or perpetual | perpetual | GPL | GPL | GPL-3.0-or-later |
| Linux | no | no | no | yes | yes | yes, first |
| Windows and macOS | yes | yes | yes | yes | yes | yes |

## Who it is for, and not yet

Photographers who want correct color without learning darktable, and
would rather their editor read their folders than own them. Anyone
who wants the camera's own rendering as a starting point rather than
Adobe's. People who print, since the display path is color managed
with soft proofing. Developers who want a raw engine as a library
with no interface toolkit, tone-mapping choice, or edit schema in it.
Tested with Canon, Fujifilm GFX and X-Trans, Sony, Panasonic, Nikon,
and Olympus and OM System bodies.

Not yet for anyone whose camera rawler does not decode; support
goes upstream to rawler, not into a fork. A phone app, library sync
through a cloud, and a preset marketplace are not planned; two
computers share edits through a drive or NAS of your own.

## Where it stands

Built, as of 0.15.0:

- **Pipeline.** rawler decoding. Linear Rec.2020 from the camera matrix
  to the monitor profile, soft proofing, AgX as a second display curve.
  RCD, AMaZE, and dual demosaic, on the GPU where there is one,
  Markesteijn and Mimizan for X-Trans with the profiled denoise, hot
  pixel repair, and chromatic aberration correction on it too. Highlight
  reconstruction, chromatic aberration and defringe, DCP profiles, a
  profiled denoiser, on the GPU too, and a learned one, for Bayer and
  X-Trans, on Core ML on Apple silicon, deconvolution sharpening,
  lensfun corrections with a lens picker that takes Adobe LCP profiles,
  and a DNG's own corrections read. Every operation has a CPU reference
  and a test.
- **Editing.** Exposure, tone, curves, a color mixer, grading, black and
  white, a live white balance on a JPEG or TIFF too, texture, clarity,
  structure, dehaze, grain, bloom, halation, diffusion, a blur by depth,
  vignette, and an Auto for the tones. A film and paper simulation, and
  a camera scan of a negative turned positive. Crop, rotation, an auto
  level, guided and automatic perspective. Heal, clone, learned fill,
  and a generative remove that puts the frame's grain back. Scopes.
  Presets with favorites and groups, including Lightroom's, 3D LUT
  looks, and a look fitted from the camera's own JPEG. A named history,
  snapshots, and versions of a frame in one sidecar.
- **Masks.** Gradient, radial, brush, by lightness and by color, each
  with its own light, color, white balance, detail, and grain, and an edge
  refined to the picture's. Subject,
  background, sky, landscape (water, foliage, mountain, building),
  object, people's parts, and depth by model, on your machine.
- **Library.** Folders watched as roots, a tree, an index that fills the
  filter's columns, counts beside each value, and takes a filter
  language. Ratings, flags, and labels in the sidecar and in XMP, so
  they travel to Lightroom and darktable. A share that stops answering
  never holds the window. Archives backed up by hash, each save written
  to the archive's copy, and a shoot edited on two computers joined with
  both histories kept, collections and stacks too. Collections that
  follow a picture through a move. Import from a card with renaming and
  a verified backup, or a folder added where it is. A Lightroom Classic
  catalog brought across whole, and a Lightroom XMP's edit opened beside
  its raw. A focus score for every frame. Edit in another app and back.
  RawTherapee's profiles offered when a folder opens. Keywords, nested
  ones too, and a title typed in the window, frames geotagged from a GPX
  track, a capture time shifted for a second body, a sort order for the
  grid, and a camera's JPEG beside its raw kept as one frame.
- **Culling.** In Library's Loupe and Compare beside its grid, under
  one toolbar; strip, grid, and lightbox, each frame shown as edited.
  From the camera's JPEG, embedded or beside the raw, or a local
  preview when the drive is offline. Compare, versions side by side, stacks, a rejects folder
  with a way back, delete to the trash.
- **Export.** Embedded profiles and EXIF, Adobe RGB beside sRGB,
  Display P3, Rec.2020, ProPhoto RGB, a grey space, and an ICC profile
  you load, 8-bit and 16-bit TIFF, dithered 8-bit files, a caption and
  place in the file, presets, watermark, border, an Overwrite if
  changed that skips what is current, a queue that survives a restart,
  a headless `--export`.
- **Merge.** A bracket to HDR, on a tripod or by hand, frames shot
  turning to a panorama, and a focus stack, each to a linear DNG that edits as a
  raw, with the frames denoised first if asked.
- **Around it.** Packages for Linux, macOS on Apple silicon and Intel,
  and Windows, with a Windows on ARM build that is new and tentative. A
  Report a problem button that fills in the version, OS, and GPU. A
  release check that can be turned off. A menu bar, native on macOS and
  Windows. Every word of the window in a translator's catalog: English,
  French, and Dutch, and drafts in nine more languages.

Planned: tethering.

The reasoning behind every choice is in `docs/notes/`, one numbered
section a file with `docs/notes.md` as the index, and the plan is
`docs/roadmap.md`.
