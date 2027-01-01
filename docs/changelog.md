# Changelog

What's new in each version, newest first. Each item links to the
design note behind it.

## 0.16.0

### Interface

- The keys for each rating and each color label can be changed in Settings > Keys; the digits stay the defaults. Thanks to @cyberspeck (PR 1254, [§1175](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1175-rebindable-rating-and-label-keys.md))!
- The Masks tab lists each mask's shapes under it, with row menus, renaming in place, and **Show overlay**. Thanks to @alanqchen (PR 1105, [§1159](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1159-the-masks-list-holds-each-masks-shapes.md))!
- Settings, presets, collections, stacks, and the export queue are written whole and synced, so a crash or a full disk leaves the old file ([§1141](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1141-settings-files-written-whole.md)).
- A setting under Settings > Library has a rating key clear the rating when pressed again, as the label keys do; it starts off (issue 1188, [§1140](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1140-rating-key-clears.md)).
- A preset can be renamed from its menu, and saving under a name already in use asks before replacing it (issue 811, [§1138](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1138-rename-a-preset.md)).
- In the crop, a drag on the shaded part of the photo draws a new crop; turning is from the canvas around it, and each side is easier to grab ([§1137](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1137-a-new-crop-drawn-on-the-photo.md)).
- The Simplified and Traditional Chinese translations are complete, and Hong Kong Chinese joins them, all three as drafts. Thanks to @paulwongkwan (PR 1157)!
- The three Chinese translations are reviewed and no longer drafts, and the built-in presets' names show in Chinese. Thanks to @paulwongkwan (PR 1167)!
- The German translation now covers color harmony, the metadata fields, film formats, and merging brackets to HDR. Thanks to @c-s-1 (PR 1210)!
- The keys for Pick, Reject, and Unflag can be changed in Settings > Keys, and their Shift forms follow. Thanks to @cyberspeck (PR 1142, [§1117](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1117-rebindable-flag-keys.md))!
- **Alt** plus wheel or mouse side buttons steps frames in Develop too, and stays in Develop ([§1012](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1012-alts-frame-step-in-develop.md)).
- Double-clicking a thumbnail in Library's filmstrip opens the photo in the Loupe or Develop, as the grid's setting says. Thanks to @alanqchen (PR 878, [§1022](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1022-a-double-click-in-the-filmstrip.md))!
- A learned shape still being found shows a throbber in its row, and masks made for other frames after a paste show as a job. Thanks to @TobiasGrothmann (PR 750, [§1020](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1020-a-mask-that-is-not-made-yet.md))!
- A default preset, chosen in Settings, is what every unedited raw starts from, and edited frames never move with it ([§1046](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1046-the-default-preset.md)).
- The filmstrip can show flexible-width tiles, fixed-width tiles, or edge-to-edge frames, and hide names, ratings, or badges (discussion 303). Thanks to @alanqchen (PR 916, [§1049](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1049-the-filmstrip-in-tiles-or-fitted.md))!
- Photos still developing are labeled, the preview on screen says what it is, and Compare zooms to the focus point or a click. Thanks to @alanqchen (PR 864, [§1068](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1068-library-says-developing.md))!
- On a Mac, the top bar sits in the window's title bar, leaving more height for the picture. Thanks to @nordqvist (PR 969, [§1078](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1078-the-top-bar-in-the-title-bar.md))!
- A History row names the control it moved, such as "Vignette feather 75%" or "Film paper", not only its section. Thanks to @iblazhko (PR 1089, [§1087](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1087-a-history-row-names-its-control.md))!
- Studio and Studio Light, two new themes in Settings: cooler greys under a deeper blue. Thanks to @ohheyitsdave (PR 870)!
- **System** in Monitor now follows the monitor the window is on; pick a monitor again to hold it. Thanks to @julianajuliano (PR 1233, [§1161](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1161-system-follows-the-windows-monitor.md))!
- The list of groups in **Fit this camera's look** grows with the window, and its buttons stay in view. Thanks to @farewell-ladmin (PR 1247, [§1164](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1164-the-fit-sheets-list-of-groups-grows-with-the-window.md))!
- In Scopes, the toggle that reads the scopes for one mask is now named **Mask**; it was **Selection**.
- On Windows, the zip's uninstall removes only the files greycard installed and leaves the folder if anything else is in it.
- On Windows, when Smart App Control blocks greycard's own ONNX Runtime, AI settings offers Microsoft's signed one, which runs the models on the processor ([§1172](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1172-a-runtime-that-will-not-load.md)).

### Develop

- Midtones, Highlights, and Whites now work on a converted negative whose scan shows the film holder. Thanks to @LocalToasty (PR 1207, [§1176](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1176-a-converted-negatives-tone-range.md))!
- Profiled noise reduction now works on JPEG, PNG, TIFF, and JPEG XL pictures, measuring the noise from the picture itself. Thanks to @jeffreycjohnson (PR 1206, [§1155](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1155-the-profiled-denoise-on-a-picture.md))!
- A change you undid no longer comes back as a history step after a second undo and another move. Thanks to @cyberspeck (PR 1232)!
- The log of `greycard develop` names bilinear, not VNG4, as the soft half of an X-Trans blend. Thanks to @Ragua1 (PR 1196)!
- A phone's DNG opened with its own tone rendering now takes the file's own color map and look table too. Thanks to @10n6z (PR 1245, [§1163](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1163-a-dngs-own-hue-map-and-look-table.md))!
- Rebuilding clipped highlights takes a half to a sixth of the time on the CPU, with the same result. Thanks to @jeffreycjohnson (PR 1208)!
- Mimizan's demosaic of X-Trans raws takes 7 to 21% less time on the GPU, with the same picture. Thanks to @Ragua1 (PR 1185, [§1143](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1143-mimizans-search-four-sets-at-a-time.md))!
- The capture sharpen on the CPU, and the output sharpen of a resized export, take about a quarter less time. Thanks to @Ragua1 (PR 1164, [§1144](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1144-the-sharpens-blurs-for-known-taps.md))!
- A Fast or Best fill in hand steps aside when you move a slider or open another frame, and goes on after ([§1135](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1135-a-fill-gives-way-to-a-develop.md)).
- With Film on, Exposure answers sooner, held or released: the print is made on the card from the picture before it ([§1134](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1134-a-film-print-from-the-picture-before-it.md)).
- On a Canon raw, the white balance presets are now the camera's own, as its file records them ([§1132](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1132-camera-white-balance-presets.md)).
- Desqueeze a picture shot with an anamorphic lens, by 1.33, 1.5, 1.8, 2, or a number you type (issue 212, [§1130](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1130-an-anamorphic-desqueeze.md)).
- On a Mac or an integrated GPU, the denoiser and the AI masks now count the memory they share with the system, and make room or take smaller tiles when short (issue 181, [§1128](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1128-every-model-counts-shared-memory.md)).
- Film switched on for a large picture starts at a larger Format by its size, and history names the format chosen ([§1139](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1139-film-format-for-a-large-picture.md)).
- Film has a Format, from 35 mm to 8 × 10: on a larger format the grain and glow are finer against the frame, which keeps a large picture sharp ([§1122](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1122-film-format.md)).
- Film gains Kodak Vision 2383 and 2393 prints and Vision3 200T and 500T, with their tungsten and projector lights. Thanks to @ToSMaverick (PR 1118, [§1113](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1113-k75p-and-t-illuminants.md))!
- Camera match in This folder fits Fujifilm looks from X RAW Studio JPEGs saved beside the raws. Thanks to @fmontagut (PR 1102, [§1112](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1112-external-jpeg-camera-match.md))!
- A Best or Fast fill of a large hole borrows fine detail from round it, so it looks less soft on large raws ([§1109](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1109-a-best-fills-borrowed-detail.md)).
- On 12 cores, the move into the working space with a camera profile takes a tenth less time. Thanks to @Ragua1 (PR 1134, [§1102](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1102-one-pass-into-the-working-space.md))!
- On Windows with an Intel NPU, the learned denoiser runs on the NPU where that is quicker, once Intel's OpenVINO provider is downloaded from the offer. Thanks to @MarkoG21 (PR 791, [§1011](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1011-the-learned-denoiser-on-an-intel-npu.md))!
- The defringe on the GPU runs faster at wide radii and low thresholds, with the same result as before. Thanks to @jeffreycjohnson (PR 850, [§1010](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1010-the-defringe-apply-shares-its-window.md))!
- The hot pixel scan runs about a quarter faster on Bayer frames, with the same result. Thanks to @Ragua1 (PR 886)!
- The Film section's Halation and Grain are now sliders from 0 to 200%, where 100% is the strength they had before ([§1042](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1042-film-halation-and-grain-amounts.md)).
- The Mimizan demosaic for X-Trans takes about 12% less time on the CPU, with the same output. Thanks to @Ragua1 (PRs 939 and 940)!
- Lens corrections in a row are made in one trip to the graphics card, about twice as fast for two, with the same result.
- At high resolutions, Film stays on the graphics card when a learned model has filled it, where it took many seconds longer.
- A large Patch in grass, water, or stone now gets fine detail from the photo around it, where it came back blurred.
- A new switch under Past the edge, off by default, fills a crop's empty corners from the picture instead of leaving them black ([§1054](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1054-filling-the-corners-past-the-pictures-edge.md)).
- With Film on, the picture now follows Exposure, Effects, and Film sliders as you drag them at fit.
- A Radial mask's square handles resize it without turning it, and the round handles turn it. Thanks to @alanqchen (PR 958, [§1057](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1057-gradient-handles-that-resize-or-turn.md))!
- Camera Match no longer mixes Fujifilm frames shot at different white balance shifts, except on bodies whose raw already carries it. Thanks to @farewell-ladmin (PR 959, [§1063](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1063-fujifilm-white-balance-shift-is-of-the-look.md))!
- Hold Alt while dragging a tone slider or Dehaze to see what clips, per channel, or drag the RGB histogram to adjust tones. Thanks to @alanqchen (PR 960, [§1069](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1069-what-clips-shown-in-the-pictures-place.md))!
- A refined luminance mask no longer follows the Exposure slider while the Light section is switched off, in the window and in exports.
- Fill frame, a new mask shape, covers the whole picture in one press. Thanks to @jakepfaffenroth (PR 950, [§1074](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1074-a-fill-frame-shape.md))!
- Stepping to a frame that uses AI Denoise is quicker: the next frame's denoise runs ahead while the card is idle ([§1076](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1076-the-next-frame-is-denoised-ahead.md)).
- A raw with no blown highlights no longer has its whole frame copied while its highlights are rebuilt. Thanks to @BliksemNr1 (PR 1053)!
- Quick Brushes now cover Exposure, Highlights, Midtones, Shadows, Saturation, and Clarity, with a decrease and an increase for each. Thanks to @edbaak (PR 678)!
- Choose a Quick Brush to paint a named local adjustment, and return to its settings on each picture. Thanks to @edbaak (PR 677, [§1079](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1079-quick-brushes.md))!
- On Linux, Remove's Best and Fast fills run several times quicker on an AMD graphics card without Resizable BAR ([§1080](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1080-the-models-weights-off-system-memory.md)).
- Dragging Sharpen, Clarity, or Texture keeps the window moving on slower graphics cards ([§1081](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1081-short-pieces-while-a-detail-slider-is-held.md)).
- Switching Denoise off and on, or undoing and redoing it, is several times quicker, and a section's switch acts at once ([§1084](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1084-a-denoise-switch-from-the-kept-pair.md)).
- Camera match puts a Fujifilm recipe's DR200 and DR400 frames, DR Auto's too, in one group with its DR100 ones. Thanks to @fmontagut and @farewell-ladmin (PR 1057, [§1085](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1085-fujifilm-dr-recipe-groups.md))!
- COLOR GRADING has a Harmony menu that links the three wheels' hues by a rule, such as Complementary or Triad. Thanks to @haecksenwerk (PR 842, [§1086](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1086-color-harmony.md))!
- Drag a region on the parametric curve's graph to move it; a dot marks each curve with edits, and Red, Green, and Blue are tinted. Thanks to @alanqchen (PR 1058, [§1097](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1097-working-the-parametric-curve-on-its-graph.md))!
- Denoise now clears the color blotches some cameras leave at very high ISO, where the noise comes in clumps (issue 1199, [§1165](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1165-noise-in-clumps.md)).
- With Film on, a mask's Light sliders and Detail act before the film, so a darkened sky keeps its color. Thanks to @iblazhko (PR 1011, [§1170](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1170-light-goes-on-before-the-tonemapper.md))!
- Denoise's learned tiers run about a third quicker on Fujifilm X-Trans raws on a graphics card. Thanks to @jeffreycjohnson (PR 1205, [§1169](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1169-the-denoisers-graph-on-webgpu.md))!
- On Windows, the check for free graphics memory before a model runs now counts the models' own memory. Thanks to @jeffreycjohnson (PR 1204, [§1168](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1168-the-cards-free-memory-from-dxgi-on-windows.md))!
- In Film, **Split grain** gives the grain's brightness and its color a slider each; left off, grain looks as before ([§1166](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1166-film-grain-split.md)).
- greycard now comes with 78 presets in ten groups, from black and white to film, landscape, and portrait. Thanks to @c-s-1 ([§1173](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1173-a-library-of-presets.md))!
- A mask that needs an AI model not yet downloaded now does nothing, and says so, until the model is there; before, its other shapes still applied.

### Library

- The Library filter finds frames with or without a position, by the GPS data column under Metadata or `has:gps`. Thanks to @alanqchen (PR 1161, [§1157](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1157-a-frames-position-in-the-index.md))!
- Sorting by name reads a number in a name as a number and ignores capitals, so `5112-2` comes before `5112-10`. Thanks to @farewell-ladmin (PR 1242, [§1154](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1154-names-sort-with-their-numbers-as-numbers.md))!
- The grid can hide file names, move or hide ratings and flags, hide edit badges, and draw lines between thumbnails. Thanks to @alanqchen (PR 1160, [§1151](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1151-the-grids-display-options.md))!
- A float TIFF, a HEIF, or a newly scored wide-gamut JPEG matches its sRGB copy's focus score. Thanks to @Ragua1 (PR 1169, [§1150](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1150-picture-focus-color.md))!
- **Stack brackets** finds exposure brackets in the selection or the folder and makes each a stack, its middle exposure on top ([§1124](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1124-exposure-brackets-found-and-stacked.md)).
- Selected frames in the Grid and the filmstrip stand on a grey ground with a full ring, so a selection is easier to see. Thanks to @alanqchen (PR 1120, [§1110](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1110-the-selection-in-the-grid-and-the-filmstrip.md))!
- METADATA has a Fields menu: Default, EXIF, IPTC, or both, and IPTC takes the author, copyright, usage terms, and contact. Thanks to @Bokehlicious (PR 1117, [§1101](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1101-the-fields-menu-in-metadata.md))!
- Opening several photos from the desktop is faster when camera JPEGs and raws share a folder. Thanks to @tahabakhit (PR 872, [§1036](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1036-finding-the-raws-of-a-selection.md))!
- Importing a large Lightroom catalog from the window takes about a third of the time on a local disk ([§1040](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1040-a-catalogs-sidecars-sixteen-at-once.md)).
- The Info card shows exposure compensation, mode, metering, white balance, a fired flash, and a Fujifilm raw's settings. Thanks to @aviyn (PR 918, [§1048](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1048-how-the-camera-was-set.md))!
- METADATA shows the author and the copyright the camera wrote into a file. Thanks to @Bokehlicious (PR 921, [§1051](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1051-the-files-author-and-copyright-in-metadata.md))!
- Open JPEG XL files as pictures, with their color, orientation, and metadata, and filter for them with `kind:jxl` ([§1053](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1053-jpeg-xl-opened-and-exported.md)).
- Settings can forget missing frames: it says how many and since when, and keeps those on offline drives. Thanks to @Bokehlicious (PR 888, [§1067](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1067-forget-missing-frames-from-settings.md))!
- A right-click on a folder in FOLDERS offers New folder..., which makes a folder inside it. Thanks to @chaminaud (PR 931, [§1077](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1077-a-folder-made-from-the-tree.md))!
- A frame keeps its creator, copyright, usage terms, and contact from its XMP, and writes them into its exports. Thanks to @Bokehlicious (PR 1066, [§1096](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1096-creator-and-rights.md))!
- Import's **To** is one list: the library's roots, then **Choose...** for any other folder. Thanks to @iblazhko (PR 1212, [§1167](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1167-import-to-lists-the-roots.md))!

### Export

- A lossless JPEG XL export in sRGB, Display P3, or Rec.2020 is written several times faster and in under half the memory, for a slightly larger file. Thanks to @Ragua1 (PR 1115, [§1174](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1174-lossless-jpeg-xl-by-the-fast-encoder.md))!
- An export's finishing step does less work at each pixel, with the same picture. Thanks to @Ragua1 (PR 1131)!
- `{folder}/{name}` in an export's Name recreates each photo's path under its library root in the Output folder. Thanks to @iblazhko (PR 1186, [§1148](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1148-a-folder-naming-token-for-exports.md))!
- An export carries the creator's phone and address and the data mining statement from the frame's XMP. Thanks to @Ragua1 (PR 1200, [§1142](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1142-contact-and-data-mining.md))!
- A finished export's card has a button that shows the files in the file manager, and the Export menu can do it each time ([§1123](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1123-export-reveal.md)).
- The Export menu can enlarge an export 1.25, 1.5, or 2 times its full size, up to 200 megapixels. Thanks to @Ragua1 (PR 1123, [§1116](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1116-enlarging-in-the-export.md))!
- Exports of pictures with strong colors finish faster: six raws with Saturation up take 14% less time. Thanks to @Ragua1 (PR 1138, [§1105](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1105-the-gamut-edge-by-a-secant.md))!
- An export cut short by a quit, a crash, or a full disk no longer leaves a damaged file under its final name. Thanks to @Bokehlicious (PR 868, [§1021](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1021-an-export-lands-whole.md))!
- `{title}` in an export's Name writes the frame's title, or the original file name for a frame without one. Thanks to @julianajuliano (PR 922, [§1045](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1045-a-title-naming-token.md))!
- An export into the photo's own folder is named like the photo, without `.greycard`; the camera's JPEG and anything retouched since are never replaced ([§1052](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1052-an-export-beside-its-raw-named-as-the-raw.md)).
- The first export into a folder of `.greycard` files writes every photo again under its plain name, under Skip too.
- Export JPEG XL: about half the size of the JPEG up to Quality 95, and lossless at 100 (issue 421, [§1053](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1053-jpeg-xl-opened-and-exported.md)).

### Merge

- With several brackets selected the menu names how many it will merge, and Merge to one HDR below it merges the whole selection as one; a merge that joins stacks is one Undo step.
- Merge to HDR on several bracket stacks, or on frames that hold several brackets, now merges each bracket in turn as one job ([§1133](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1133-merge-every-bracket.md)).
- An HDR merge checks its memory before it starts, and every merge has the editor give back its own before refusing ([§1129](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1129-an-hdr-merge-asks-for-its-memory.md)).
- A panorama or focus stack of X-Trans frames developed by Mimizan asks for the memory it really holds, about four times what it asked before.
- A panorama may now be as large as free memory allows, up to 500 MP, where 100 MP was the most ([§1108](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1108-a-panorama-as-large-as-memory-allows.md)).
- A focus stack of 45 MP frames takes 3.5–9% less time, with the same merged result. Thanks to @Ragua1 (PR 879, [§1023](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1023-the-phase-refinements-score-on-the-fits-planes.md))!
- A focus stack of 45 MP frames takes about 4% less time again, with the same merged result. Thanks to @Ragua1 (PR 880, [§1037](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1037-the-stacks-expansion-onto-its-level.md))!

## 0.15.1

### Interface

- A menu item no longer shows or runs a key that Settings > Keys has given to another action. Thanks to @cyberspeck (PR 1192, [§1145](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1145-menu-shortcut-follows-window.md))!
- With the filmstrip hidden, a Fill started in Develop after the Grid no longer waits forever (issue 1211).
- On Windows, a start on the last folder no longer hands Explorer and Edit in a path in the long `\\?\` form.
- Choosing a look or a camera profile no longer pauses the window while its file is read; a large look table took a fifth of a second ([§1127](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1127-the-look-table-off-the-windows-thread.md)).
- Deleting or renaming a look and the camera match no longer pause the window to read the looks folder, and a look added during a match is never written over ([§1125](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1125-the-look-sheets-off-the-windows-thread.md)).
- Opening LOOK no longer pauses the window while the looks folder is read, and looks added outside greycard show without a restart ([§1120](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1120-the-looks-listing-held.md)).
- Film's reset arrow no longer stays lit after Film is turned on and off again with nothing else changed.
- Quitting from the menu on a Mac stops the work in hand first, so it should no longer risk a crash there.
- Quitting while a photo is being denoised or filled no longer waits up to five seconds; the work in hand stops within about a tile.
- With a decimal comma, a slider's value field opens on the whole value, where it dropped the decimals.
- The jobs ring in the top bar draws its progress in German and other languages with a decimal comma.
- Folding or unfolding a stack by its badge no longer scrolls the grid or the filmstrip away to the selected frame ([§592](https://github.com/jessolmstead/greycard/blob/master/docs/notes/592-the-strip-holds-still-under-a-delete.md)).
- The window no longer redraws at the screen's full rate for as long as a folder is being indexed or a card imported ([§1099](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1099-a-ring-that-steps.md)).
- Every translation now covers the whole window; text no native speaker has read yet is marked as a draft in its catalog for review.
- On Windows, moving the window between monitors at different scales no longer makes it grow until the editor ends ([§1030](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1030-a-window-moved-between-two-scales.md)).
- Under Last used, a crop turned to Portrait against the frame now opens that way on the next frames. Thanks to @christianheussy (PR 900, [§1033](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1033-last-used-keeps-portrait.md))!
- The Info card shows the camera's picture style or film simulation under the camera and lens. Thanks to @aviyn (PR 915, [§1034](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1034-the-cameras-style-on-the-info-card.md))!
- On Windows, greycard no longer closes by itself when the keyboard layout has no Latin letters (issue 930). Thanks to @Bokehlicious (PR 936, [§1047](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1047-a-menu-shortcut-the-layout-has-no-key-for.md))!
- The name of an icon under the pointer is no longer covered by the pointer. Thanks to @Bokehlicious (PR 963, [§1056](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1056-an-icons-tip-clear-of-the-pointer.md))!
- At a UI scale under 100%, an icon's name comes up clear of the pointer instead of partly under it. Thanks to @julianajuliano (PR 991, [§1071](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1071-an-icons-tip-at-any-ui-scale.md))!
- A failed job's reason is shown whole in the jobs list, on up to six lines, where it was cut off after one.
- The log file can now be read only by its own user.
- A fill refused for lack of memory, a fill cut short, and a damaged or oversized Lightroom catalog now each say so plainly.
- Long hover texts now wrap onto two or three lines instead of being cut off at the window's edge.
- In the Flatpak, the file chooser no longer shows a missing-folder error when the open folder came through the portal. Thanks to @ToSMaverick (PR 1099)!

### Develop

- Lens correction, straighten, and perspective no longer leave black or colored dots around bright stars and lamps on a dark sky. Thanks to @jeffreycjohnson (PR 1203, [§1156](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1156-the-resample-held-to-the-pixels-round-it.md))!
- A mask's Texture, Clarity, Structure, and Dehaze no longer vanish when a slider moves before the last change is done. Thanks to @cyberspeck (PR 1194, [§1147](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1147-a-masks-bands-after-a-develop-that-stopped.md))!
- A removed object no longer shows as a ghost under a mask with Texture, Clarity, Structure, or Dehaze. Thanks to @cyberspeck (PR 1193, [§1146](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1146-a-masks-bands-made-again-after-a-fill.md))!
- A Panasonic raw shot in the camera's black and white mode no longer opens with a green cast (issue 984).
- A Panasonic, Olympus, or OM System JPEG names its lens, so lens corrections can find it; they stay off unless the edit already had them on (issue 343).
- A float raw with a broken (NaN) photosite no longer develops with a bright blotch there; it is filled from its neighbors ([§1119](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1119-a-float-raws-broken-photosites.md)).
- A deleted Quick Brush mask comes back on Undo with the size, feather, and opacity it was last set to. Thanks to @Bokehlicious (PR 1114)!
- A grey picture with a grey profile, such as a Gray Gamma 2.2 export, opens with its own tones; its previews are made again. Thanks to @Ragua1 (PR 1144, [§1115](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1115-grey-profile-read.md))!
- On a Mac short of memory, a Best fill lets go of more before it runs, so a large raw should no longer push the machine into swap ([§1111](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1111-a-fill-short-of-shared-memory.md)).
- Showing the Original with \\ or in the split view now keeps its true colors when the edit uses a DCP camera profile (issue 843).
- With Film on, Auto white balance, the Neutral dropper, and Defringe's Pick hue read the picture from before the film. Thanks to @Bokehlicious (PR 1112, [§1106](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1106-white-balance-under-a-film.md))!
- Undo and Redo keep the mask you had chosen, where the panel could move to the one beside it. Thanks to @Bokehlicious (PR 1113)!
- Files left in the denoiser's cache when greycard closes or crashes mid-write are now removed after a day. Thanks to @voida6 (PR 1071)!
- A sidecar or preset holding a brush or repair point far off the picture no longer freezes the window or an export ([§1025](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1025-bounds-on-a-stroke-from-a-file.md)).
- Holding **Space** and dragging pans the picture in Crop, as it does with the other tools, and a held key no longer repeats a button.
- **Show mask** stays off once it is turned off: a slider crossing neutral, a reset, or a learned mask finishing no longer brings the red back ([§1026](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1026-show-mask-stays-off.md)).
- A generative fill checks the graphics card's free memory before loading each model, and steps down or stops with a message where it used to crash ([§1027](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1027-the-cards-memory-asked-before-each-load.md)).
- A Fast fill on a nearly full graphics card that reports its free memory runs on the processor where it used to crash ([§1029](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1029-lama-asks-the-card-too.md)).
- On the CPU, the profiled denoise's wavelets take over a quarter less time, and the non-local means 4 to 8.5% less. Thanks to @Ragua1 (PR 912, [§1035](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1035-the-denoise-loops-in-avx2.md))!
- Automatic chromatic aberration on Bayer raws no longer draws green and red fringes along distant ridges under a smooth sky ([§1039](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1039-a-lens-shaped-ca-fit-on-bayer.md)).
- The learned denoiser no longer crashes greycard when it loads onto a nearly full graphics card.
- The Fast and Balanced learned denoisers keep their full tile size on graphics cards with less free memory.
- A Depth mask in an export no longer crashes when the graphics card fills up between frames.
- `greycard develop --ai-denoise` no longer crashes on a nearly full graphics card: it uses smaller tiles, or the CPU.
- A Fill along a panorama's edge takes about a third of the memory it did, and large ones finish ([§1041](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1041-a-fill-on-a-very-large-picture.md)).
- Reset to original, an undo, or leaving the editor now stops a Fill being made, rather than waiting for it.
- A Fill too large for the computer's memory is left unmade, and its export fails, rather than ending greycard.
- A Fill that crashed greycard now waits for a press on its row, rather than starting at each open.
- On a Qualcomm Adreno GPU, Clarity and Structure no longer show a checkered pattern while you drag them at fit (issue 739).
- Highlights and Shadows no longer leave a light band in the sky along a dark ridge or skyline ([§1043](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1043-the-light-sliders-guide-at-an-edge.md)).
- Whole Panasonic raws whose header overstates the size of their data are no longer refused as half-copied.
- A Patch that reaches the photo's top left corner no longer leaves a grey smudge there.
- A Patch or Remove at the photo's edge matches its surroundings better, and snow in dark scenes stays white.
- A Patch or Remove in grass, water, or gravel no longer fills with colored specks of false grain.
- With Film on, dragging Exposure no longer redraws an unchanged picture at every move, so the slider stays smooth.
- The curve's dropper is put down when you use another section or fold Curves. Thanks to @Bokehlicious (PR 962, [§1055](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1055-the-curves-dropper-put-down-on-leaving-curves.md))!
- Choosing a Color Grading wheel by its name closes the number being typed, so it no longer goes to the wrong wheel. Thanks to @Bokehlicious (PR 976, [§1058](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1058-a-wheels-name-closes-the-number-typed.md))!
- A raw from a Fujifilm camera we do not support yet now says so, instead of being called half-copied.
- Stepping to another photo in the middle of a Heal, Clone, or Fill stroke no longer changes that photo's own repairs. Thanks to @Bokehlicious (PR 965, [§1061](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1061-a-stroke-ends-with-its-frame.md))!
- Compress history keeps each control its own step, also after moving the Vignette's center, Grain's Roughness, or a mask's Opacity. Thanks to @iblazhko (PR 993, [§1065](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1065-a-field-left-out-at-its-default-is-a-setting.md))!
- A learned mask shape still waiting keeps its result when a shape above it is deleted, and a new shape that finds nothing is removed with a notice. Thanks to @alanqchen (PR 961, [§1070](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1070-a-models-answer-finds-its-shape.md))!
- Making a new mask now cancels a waiting pick of a person for the mask before it.
- A failure making a mask on a retouched picture no longer spoils the next mask's saved copy.
- Two greycard windows saving the same depth map no longer write into one temporary file. Thanks to @BliksemNr1 (PR 1055)!
- The Subject and Background masks should now load on Windows and Linux ARM64 machines, where they failed; not yet tried on one ([§1083](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1083-subject-on-an-arm-cpu.md)).
- A picture, DNG, or RW2 too large for the machine's memory is now refused with a plain message instead of being opened.
- A camera profile named by the camera's EXIF model, such as Panasonic DC-G9M2, is no longer flagged as another camera's.
- Four lines corrects the perspective whichever order you draw them in, such as round a window's frame (issue 630, [§1088](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1088-four-lines-in-any-order.md)).
- A Heal over a sky or a plain wall now follows its gradient, with no visible step at the sides (issue 1091, [§1089](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1089-heal-over-a-gradient.md), [§1094](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1094-heal-slope-held.md)).
- **Auto** in Light now works with Film on: it reads the picture before the film and sets the sliders for the print. Thanks to @Bokehlicious (PR 1097, [§1093](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1093-auto-under-a-film.md))!
- A Sony raw shows the lens name the camera wrote, and uses it to find the lens profile and in exports. Thanks to @RyanBreaker (PR 1065)!

### Library

- Large layered Photoshop TIFFs on a network share no longer stall the library's scan or make the share look offline. Thanks to @kapsikkum (PR 1168, [§1153](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1153-a-tiff-is-probed-from-its-directories.md))!
- A TIFF or PNG export beside its raw no longer joins the raw's burst in Stack bursts. Thanks to @tahakuzgun (PR 1217)!
- On macOS, a delete of many frames asks Finder for up to 32 at a time, not one by one, which took minutes (issue 1221, [§1149](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1149-the-trash-in-batches.md)).
- With **With subfolders** left on, greycard now starts in the folder you had open, subfolders included, on the same photo (issue 1190).
- Stack, Unstack, and Stack bursts undo with Ctrl+Z in one step, and taking many stacks apart no longer holds the window ([§1126](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1126-undoing-a-stack-action.md)).
- Stacks removed while a carried folder was away are no longer brought back from it after more than 512 removals, and a stack whose new file the disk refused keeps its old ones.
- A camera or lens that files spell differently is listed once in the filters, the Info card, and METADATA (issue 225, [§1121](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1121-one-camera-one-name.md)).
- **New version**, **Rename version**, and **Swap with the original** are offered in the Grid after the Loupe, and at launch.
- A folder whose drive was not connected at launch comes back within seconds of the drive being connected, without a click (issue 877).
- On Windows, opening a folder whose collections name a network path outside the library no longer contacts that server ([§1028](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1028-a-path-in-an-opened-folder.md)).
- A rating whose XMP could not be written is written to it at the photo's next save, not left stale.
- Renaming a look no longer throws away the edit of a photo that could not be saved before.
- An edit made while a photo is moving is kept when you leave its folder and come back.
- A reject moves to the rejects folder together with all its sidecars, or stays where it is.
- A frame moved or deleted while the library is busy no longer stays listed in the folder it left.
- A damaged TIFF or DNG that names one list many times is refused at once, not after minutes.
- A JPEG or PNG with megabytes of padding at its start no longer holds up a folder's thumbnails.
- A pipe or device where a sidecar should be is refused at once, and no longer hangs the folder.
- A Lightroom catalog holding a text that inflates without end no longer fills the memory.
- A Lightroom catalog whose keywords or collection sets loop back on themselves no longer hangs the import.
- A frame no longer disappears from the library when its disk fails to answer for it once during a scan.
- `greycard library index --prune` now keeps the frames of a folder that isn't there, such as an unplugged drive's.
- A rating or an edit made while a delete runs is saved if the delete fails and the frame stays. Thanks to @Bokehlicious (PR 894, [§1032](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1032-edits-made-while-a-delete-fails.md))!
- A photo imported under the name of a deleted one no longer opens with that photo's edit and rating, when the library remembers it.
- An edit left behind when its photo moved is tried again at later looks until it follows ([§1038](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1038-a-save-keeps-what-another-program-wrote.md)).
- A rating, label, or keyword changed in another program is kept when greycard next saves the photo ([§1038](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1038-a-save-keeps-what-another-program-wrote.md)).
- A keyword or rotation changed in another program is kept when greycard saves, even after a save that could not write the XMP.
- A pass over a locked library gives up after 5 seconds, also on a busy machine. Thanks to @Bokehlicious (PR 925, [§1044](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1044-the-wait-for-a-locked-library-by-the-clock.md))!
- A photo opened in the Loupe before its folder is indexed now shows its capture time once the index has it. Thanks to @aviyn (PR 982)!
- Switching between Camera JPEG and Developed in the Loupe no longer moves the panel under the Info card by a line. Thanks to @aviyn (PR 977, [§1060](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1060-the-info-cards-size-line-is-kept.md))!
- A right-click on a picture in Compare opens the menu for that picture, not for the open one beside it. Thanks to @Bokehlicious (PR 966, [§1062](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1062-compares-menu-is-the-clicked-frames.md))!
- A list refreshed while you drag a frame no longer leaves the drag's badge up and Back and Forward stuck. Thanks to @Bokehlicious (PR 994, [§1066](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1066-a-frame-drag-ends-with-its-cell.md))!
- Opening greycard no longer rereads every unchanged raw with a Lightroom or darktable XMP beside it, and a folder of tens of thousands of photos indexes many times faster ([§1073](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1073-an-unchanged-folder-costs-a-listing.md)).
- Indexing a very large folder now continues where it stopped after you save an edit or open another folder ([§1073](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1073-an-unchanged-folder-costs-a-listing.md)).
- Renaming a file to a name another stack holds no longer puts one frame in two stacks.
- Taking a virtual copy out of the open collection now lands on the next copy, not its original.
- Stop now ends the reading of a Lightroom catalog, and a damaged catalog, XMP, or preset is refused sooner.
- Two greycard windows saving their filters at once no longer write into one temporary file. Thanks to @BliksemNr1 (PR 1077)!
- Making the thumbnail of a float TIFF no longer copies the whole picture first. Thanks to @BliksemNr1 (PR 1075)!
- Accented letters in an XMP written in UTF-16, Latin-1, or Windows-1252 are read as they are. Thanks to @Bokehlicious (PR 1069, [§1090](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1090-xmp-in-other-encodings.md))!
- The window no longer freezes after each index pass on a large library with many folders added to it ([§1091](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1091-root-counts-off-the-window.md)).
- A folder's row in the jobs list now fills its bar while the library checks it again ([§1092](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1092-index-pass-progress-and-place.md)).
- A library check cut short by a quit now begins at the folder it had reached, then covers the rest ([§1092](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1092-index-pass-progress-and-place.md)).
- Opening a library of hundreds of thousands of photos on a slow disk no longer freezes the window for a minute or more ([§1098](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1098-a-long-list-in-pieces.md)).

### Export

- An export started before a generative fill is ready now makes the fill instead of leaving it out. Thanks to @cyberspeck (PR 1195, [§1160](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1160-an-export-makes-the-fills-still-to-make.md))!
- An export's failed frames stay on the jobs list, each named with its reason, until dismissed ([§1118](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1118-export-failures-kept.md)).
- The Export menu's Output folder reads "Beside each original" until a folder is chosen, with Reset to go back, and Subfolder is made inside it. Thanks to @Bokehlicious (PR 1094, [§1107](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1107-a-subfolder-in-the-output-folder.md))!
- Exports from the queue and the command line no longer write over a file greycard did not make, and **Keep both** always adds a new file ([§1024](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1024-an-export-writes-over-only-what-it-made.md)).
- An export no longer writes through a link found at its name: the link counts as a file greycard did not make, and **Overwrite** replaces the link itself ([§1028](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1028-a-path-in-an-opened-folder.md)).
- A command-line export now reports a frame whose sidecar can't be read as failed, instead of exporting it undeveloped.
- `greycard develop --on-exists overwrite` no longer writes over the file it is developing. Thanks to @Bokehlicious (PR 907, [§1031](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1031-a-develop-is-never-written-over-its-source.md))!
- Exporting the open photo after another photo fails to open no longer writes the failed photo's EXIF.
- A command-line export fails a moved photo whose edit is still at the old place, instead of exporting it without the edit.
- Edit in now says when an app that takes a TIFF will not start. Thanks to @Bokehlicious (PR 992, [§1064](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1064-a-tiff-app-that-will-not-start-is-said.md))!
- A version with a long name no longer fails to export when its file's name is long too. Thanks to @Bokehlicious (PR 999, [§1072](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1072-a-long-version-name-still-exports.md))!
- `greycard develop` refuses to write over a hard link to the file it develops, on Linux and macOS. Thanks to @Bokehlicious (PR 1036, [§1075](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1075-a-develop-refuses-a-hard-link-to-its-source.md))!
- Exports and the DNGs greycard writes carry the camera's Make and Model as the camera wrote them, so other programs see one camera ([§1082](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1082-an-exports-make-and-model-as-the-camera-wrote-them.md)).
- The export's notice now goes away by itself when the file took a new name or replaced an earlier one.

## 0.15.0, 2026-12-22

The biggest and most anticipated release of greycard yet. The interface
is reworked: the modules sit on a strip at the left, with room for more
to come, and the Develop tools on one at the right. There is a top bar
with Jobs, Export, and Help, and a menu bar on every platform. Develop
gains a Film tab, with spektrafilm's excellent film simulation and the
inversion of camera scans of negatives, and an Effects tab with Bloom,
Halation, Diffusion, and a Lens blur by depth. There are sweeping
improvements to X-Trans developing, Perspective correction, denoise,
lens corrections, stability, and speed, plus nested keywords, geotagging
from GPX tracks, and a whole lot more fixes to boot.

Huge thanks to the growing team of amazing contributors who are making
this development possible! It is immensely exciting to see this become
much more than a solo project.

Questions and chat are welcome on
[Discord](https://discord.gg/ug3eJ5a9Jx) as well as on GitHub as always.

### Interface

- Library, Develop, and Settings move to a left strip, Develop tools to the right, and Help to the top bar. Thanks to @alanqchen (PR 529, [§858](https://github.com/jessolmstead/greycard/blob/master/docs/notes/858-strips-and-a-top-bar-around-the-workspace.md))!
- A menu bar holds commands: native on macOS and Windows, opened with **Alt** on Linux (issue 647). Thanks to @alanqchen (PR 729, [§993](https://github.com/jessolmstead/greycard/blob/master/docs/notes/993-the-menu-bar.md))!
- Dropdowns and right-click menus use greycard's style on Linux, macOS, and Windows. Thanks to @alanqchen (PR 586, [§907](https://github.com/jessolmstead/greycard/blob/master/docs/notes/907-menus-drawn-in-the-window.md))!
- Side-panel sections are flat bands, with add, import, and save actions in each header's **+** menu. Thanks to @alanqchen (PR 680, [§939](https://github.com/jessolmstead/greycard/blob/master/docs/notes/939-the-side-panels.md))!
- The left panel's header names the module and holds **Hide panel**; hidden panels reopen from an edge strip. Thanks to @alanqchen (PR 680)!
- **F5** hides the top bar, **F9** the side strips, and **Tab** leaves handles to restore them. Thanks to @alanqchen (PR 830, [§1002](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1002-picture-only-the-bars-hide-with-tab.md))!
- **Back** and **Forward** step through screens from the top bar, View menu, **Alt+←/Alt+→**, or mouse side buttons. Thanks to @alanqchen (PR 825, [§1001](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1001-back-and-forward-through-the-screens-shown.md))!
- The top bar's Jobs button lists running exports, imports, merges, backups, downloads, and index passes, with progress and Stop (issue 242). Thanks to @alanqchen (PR 563, [§883](https://github.com/jessolmstead/greycard/blob/master/docs/notes/883-the-jobs-list-in-the-top-bar.md))!
- Finished actions and rating, flag, or label keys briefly show their state at the window's bottom. Thanks to @alanqchen (PR 835, [§1000](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1000-a-finished-actions-words-are-a-toast.md))!
- **Info** (**I**) gives metadata its own card for the current frame, in Develop and beside the grid. Thanks to @alanqchen (PR 529, [§858](https://github.com/jessolmstead/greycard/blob/master/docs/notes/858-strips-and-a-top-bar-around-the-workspace.md))!
- Develop's Effects tab (Shift+E) holds Vignette, Grain, Bloom, Halation, Diffusion, and Lens blur, each with a switch
  ([§894](https://github.com/jessolmstead/greycard/blob/master/docs/notes/894-the-effects-tab.md)).
- Navigator holds Fit, Fill, and zoom level, with smooth zoom and its preview in the Loupe. Thanks to @alanqchen (PR 618, [§913](https://github.com/jessolmstead/greycard/blob/master/docs/notes/913-the-navigator-holds-the-zooms.md))!
- **Fill** chosen in the Navigator stays the default across frames; clicking the photo zooms to the Navigator's level (issue 777). Thanks to @alanqchen (PR 781)!
- **Y** shows Original beside the edit, side by side or split (**Shift+Y**), with shared zoom and pan. Thanks to @aviyn (PR 547, [§863](https://github.com/jessolmstead/greycard/blob/master/docs/notes/863-the-original-beside-the-edit.md))!
- The filmstrip gains a bar with its source, count, selection marks, and filter, and shows under Library's grid. Thanks to @alanqchen (PR 650, [§926](https://github.com/jessolmstead/greycard/blob/master/docs/notes/926-the-filmstrip-bar.md))!
- The filmstrip keeps a frame visible on each side of the selected one, or centers the selection with a Settings › Interface option.
- Grid and filmstrip thumbnails share one cell: name and file kind above, clickable stars and flags below. Thanks to @alanqchen (PR 717, [§988](https://github.com/jessolmstead/greycard/blob/master/docs/notes/988-the-thumbnail-cell.md))!
- Library's Loupe shows a photo card above VIEW; FOLDERS stays in Library, while Develop uses the filmstrip's source menu. Thanks to @alanqchen (PR 680)!
- **Alt** plus wheel or mouse side buttons steps frames in Loupe and Compare; **Shift** adds each to the selection ([§1007](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1007-alt-with-the-wheel-or-the-side-buttons-steps-the-frames.md)).
- Radial and Linear shapes gain feather and rotation handles, every shape shows a pin, and Delete removes the shape. Thanks to @alanqchen (PR 733)!
- **M** toggles the Masks tab instead of starting a Linear mask; **Shift+M** still starts a Radial one.
- Escape with no tool in hand and no mask handles showing steps out of the mask to Global. Thanks to @BartTheeuwes (PR 747, issue 686)!
- The masks list scrolls one row per wheel notch, and its bottom edge drags to show more rows.
- With the brush in hand, **Shift** and the scroll wheel change its feather, as **Shift+[** and **Shift+]** do.
- **Shift+L** steps canvas shades; **Ctrl+B** and **Ctrl+Shift+B** toggle white and black (issue 569). Thanks to @jcl4e (PR 738, [§965](https://github.com/jessolmstead/greycard/blob/master/docs/notes/965-the-canvas-from-the-keys.md))!
- **Keep the zoom between frames**, in Settings, preserves zoom and position in Develop and the Loupe (issue 540). Thanks to @aviyn (PR 575, [§902](https://github.com/jessolmstead/greycard/blob/master/docs/notes/902-the-zoom-kept-between-frames.md))!
- The grid, Loupe, and Develop each remember which sidebars are hidden. Thanks to @alanqchen (PR 529, [§858](https://github.com/jessolmstead/greycard/blob/master/docs/notes/858-strips-and-a-top-bar-around-the-workspace.md))!
- The Noise section picks Off, Profiled, or Learned at the top and shows only that denoiser's controls. Thanks to @jeffreycjohnson (PR 545, [§861](https://github.com/jessolmstead/greycard/blob/master/docs/notes/861-the-noise-sections-mode-row.md))!
- Light's Auto moves to the section header, and White balance's Auto and Neutral to the As shot row.
- **Turn left** and **Turn right** move from Crop to the frame's right-click menu. Thanks to @TobiasGrothmann (PR 554, [§865](https://github.com/jessolmstead/greycard/blob/master/docs/notes/865-the-frames-turn-in-the-frame-menu.md))!
- Menus over the window share one style for fields, choices, and buttons, with clearer wording. Thanks to @TobiasGrothmann (PR 465)!
- The vectorscope's **1×**/**2×** button zooms into weaker colors for skin tones and near-greys. Thanks to @fmontagut (PR 676)!
- The vectorscope gains crisp graticule and skin-tone lines, plus six labeled Rec.709 75% targets. Thanks to @fmontagut (PR 651)!
- Pictures align to the screen's pixel grid, so 1:1 shows actual pixels and pans move by whole pixels
  (issue 513, [§881](https://github.com/jessolmstead/greycard/blob/master/docs/notes/881-focus-peaking-on-the-pixel-grid-at-a-fixed-level.md)).
- Focus peaking stays quiet on frames with nothing sharp and holds still while panning
  (issue 513, [§881](https://github.com/jessolmstead/greycard/blob/master/docs/notes/881-focus-peaking-on-the-pixel-grid-at-a-fixed-level.md)).
- After a graphics card failure, a top-bar banner reports the CPU fallback and offers one GPU restart. Thanks to @jeffreycjohnson (PR 562, [§887](https://github.com/jessolmstead/greycard/blob/master/docs/notes/887-the-gpu-offered-again-after-a-loss.md))!
- The interface uses one vocabulary: frame, folder, keyword, menu, panel, selected, delete, offline, and full words.
- A native speaker revised the German translation, filling or correcting over 200 strings and shortening long lines.
- **Hide panel arrows until hovered** is gone from Settings, since no arrow floats over the picture anymore. Thanks to @alanqchen (PR 680)!
- Prefetch starts sooner after each step, reducing waits while walking through a shoot. Thanks to @aviyn (PR 576, [§903](https://github.com/jessolmstead/greycard/blob/master/docs/notes/903-the-next-frame-of-a-walk-begun-sooner.md))!
- On Windows, **System** in Monitor reads the display's color profile instead of sRGB (issue 53, [§968](https://github.com/jessolmstead/greycard/blob/master/docs/notes/968-the-monitors-profile-on-windows.md)).
- Submenus stay open during diagonal moves, wait before closing, and stay pinned when clicked. Thanks to @alanqchen (PR 649, [§930](https://github.com/jessolmstead/greycard/blob/master/docs/notes/930-submenu-aim-and-pinning.md))!
- Library filter sections remember their state separately over the grid, Loupe, and Compare.
- **One section open at a time** now folds all but the most recently opened section (issue 669).
- A file opened during an editor hang or startup opens in a new window instead of being swallowed.
- Resizing during the first develop no longer leaves missing interface letters until restart (issue 737).
- The window no longer stays blank at display scales such as 110%, 120%, and 175% (issue 848, [§1018](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1018-the-surface-at-the-windows-true-size.md)).
- Masks and Retouch dots no longer show another frame's state after Loupe visits or undo.
- Closing greycard on Windows no longer crashes in an Intel driver when no learned model was opened (issue 844).
- A settings file that fails to read for a moment is no longer replaced by the defaults at the next change.
- A frame on a drive that is offline no longer shows the last frame's camera, exposure, size, and time in Info.

### Develop

- Develop's Film tab (Shift+F) simulates negatives and photographic paper from spektrafilm data downloaded on request
  ([§917](https://github.com/jessolmstead/greycard/blob/master/docs/notes/917-the-film-tab-and-the-first-cuts-leftovers.md)).
- Film adds Velvia 100, Provia 100F, Ektachrome 100, and Kodachrome 64 slide stocks, scanned without paper
  ([§953](https://github.com/jessolmstead/greycard/blob/master/docs/notes/953-the-films-slides-and-black-and-white.md)).
- Film adds 14 more color slide stocks, each with its own DIR coupler preset and Langmuir saturation. Thanks to @fmontagut (PR 802, [§1003](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1003-film-coupler-presets-and-langmuir-saturation.md))!
- Film adds ten black-and-white stocks and papers, including Double-X 5222, HP5 Plus, Tri-X 400, and T-MAX 100. Thanks to @fmontagut (PR 786)!
- Film's stock and paper menus group color negative, slide, black-and-white, paper, and print film
  ([§958](https://github.com/jessolmstead/greycard/blob/master/docs/notes/958-the-black-and-white-stocks-fetched-beside-the-film-data.md)).
- Film's stock and paper menus show the chosen stock at once, also when going back to one picked earlier. Thanks to @fmontagut (PR 746)!
- Film's **Filter** menu simulates a yellow, orange, red, green, or blue lens filter
  ([§955](https://github.com/jessolmstead/greycard/blob/master/docs/notes/955-a-filter-on-the-lens-and-a-neutral-black-and-white-print.md)).
- The Film tab's Negative section turns color or black-and-white negative scans into positives using a sampled film base. Thanks to @nickwoo (PR 690, [§937](https://github.com/jessolmstead/greycard/blob/master/docs/notes/937-negative-conversion.md), [§982](https://github.com/jessolmstead/greycard/blob/master/docs/notes/982-the-negative-section-in-the-film-tab.md))!
- Bloom, Halation, and Diffusion add a lens glow, a film's red fringe, and a mist filter's veil
  ([§874](https://github.com/jessolmstead/greycard/blob/master/docs/notes/874-bloom-halation-and-diffusion.md)).
- LENS BLUR adds depth-based blur around a chosen focus, with Pick focus and Show focus, using the GPU when available
  ([§875](https://github.com/jessolmstead/greycard/blob/master/docs/notes/875-lens-blur-in-the-develop.md),
  [§877](https://github.com/jessolmstead/greycard/blob/master/docs/notes/877-lens-blur-on-the-gpu.md)).
- The vignette's center can be moved: press **Pick center** in the Vignette section and click the picture. Thanks to @jeffreycjohnson (PR 702, [§933](https://github.com/jessolmstead/greycard/blob/master/docs/notes/933-a-center-for-the-vignette.md))!
- X-Trans frames avoid colored streaks in flat skies and walls by default, with a Mimizan blend in **Demosaic**. Thanks to @jeffreycjohnson (PRs 764 and 787, [§979](https://github.com/jessolmstead/greycard/blob/master/docs/notes/979-the-x-trans-demosaic-blended-where-flat.md))!
- X-Trans gains **mimizan**, a fourth demosaic method: fewer false-color speckles than Markesteijn, slower, with GPU acceleration where available. Thanks to @jeffreycjohnson (PRs 670 and 701, [§927](https://github.com/jessolmstead/greycard/blob/master/docs/notes/927-mimizans-x-trans-demosaic.md), [§935](https://github.com/jessolmstead/greycard/blob/master/docs/notes/935-mimizan-on-the-gpu.md))!
- X-Trans CA correction models the fringe pattern as a lens, clearing most purple and green fringes toward the corners. Thanks to @jeffreycjohnson (PR 608, [§925](https://github.com/jessolmstead/greycard/blob/master/docs/notes/925-x-trans-ca-fitted-as-a-lens.md))!
- Demosaic's **Hot pixels** setting offers Off, Normal, or Aggressive, with cluster repair. Thanks to @jeffreycjohnson (PR 609, [§924](https://github.com/jessolmstead/greycard/blob/master/docs/notes/924-hot-pixel-repair-strength.md))!
- The **Demosaic** menu lays its methods out in rows of two, the same on Bayer and X-Trans raws.
- **Auto** in PERSPECTIVE sets the correction from the picture's own straight lines, upright and level (issue 630). Thanks to @jeffreycjohnson (PR 755, [§966](https://github.com/jessolmstead/greycard/blob/master/docs/notes/966-perspective-from-the-pictures-own-lines.md))!
- **Four lines** straightens uprights and levels together, setting angle, both tilts, and shear (issue 630). Thanks to @jeffreycjohnson (PR 722, [§944](https://github.com/jessolmstead/greycard/blob/master/docs/notes/944-a-guide-of-four-lines.md))!
- PERSPECTIVE has a **Strength** slider: below 100% the verticals keep some lean, which often looks more natural. Thanks to @jeffreycjohnson (PR 829, [§998](https://github.com/jessolmstead/greycard/blob/master/docs/notes/998-a-strength-for-the-perspective.md))!
- Each LENS fault gets Auto, Manual, or Off, and chromatic aberration correction can be disabled. Thanks to @jeffreycjohnson (PR 732,
  [§959](https://github.com/jessolmstead/greycard/blob/master/docs/notes/959-a-row-for-each-lens-fault.md))!
- In crop mode, dragging outside the frame turns the picture; Shift gives fine steps, and Draw or Alt starts a new crop (issue 607)
  ([§908](https://github.com/jessolmstead/greycard/blob/master/docs/notes/908-the-picture-turned-by-a-drag-outside-the-crop.md)).
- The Linear mask's **Curvature** bends its gradient into an arc with a slider or the wheel over its middle handle (issue 512). Thanks to @haecksenwerk (PR 743, [§974](https://github.com/jessolmstead/greycard/blob/master/docs/notes/974-a-curvature-on-the-linear-mask.md))!
- Depth's Near and Far share a two-handle **Range** row, while Negative's Black and White share a **Points** row. Thanks to @TobiasGrothmann (PR 751, [§975](https://github.com/jessolmstead/greycard/blob/master/docs/notes/975-a-range-slider.md))!
- Right-click the picture to pin and drag RGB readouts, or switch them all to L only (issues 277, 353). Thanks to @edbaak (PR 736, [§994](https://github.com/jessolmstead/greycard/blob/master/docs/notes/994-rgb-readouts.md))!
- **Compress history**, in both frame menus, keeps one final step per control in last-moved order (issue 436). Thanks to @iblazhko (PR 748, [§996](https://github.com/jessolmstead/greycard/blob/master/docs/notes/996-compress-history.md))!
- Moving two sliders records two history steps, so Undo takes back one at a time (issue 436). Thanks to @iblazhko (PR 745, [§967](https://github.com/jessolmstead/greycard/blob/master/docs/notes/967-one-setting-a-history-step.md))!
- A slider drag records one history step shortly after release, however long it pauses. Thanks to @jeffreycjohnson (PR 544, [§888](https://github.com/jessolmstead/greycard/blob/master/docs/notes/888-one-drag-one-step.md))!
- The Look header's switch turns off the look while keeping its choice and strength. Thanks to @jeffreycjohnson (PR 703, [§938](https://github.com/jessolmstead/greycard/blob/master/docs/notes/938-a-switch-on-the-look-section.md))!
- DNGs that state their brightness open at that value, as in Lightroom; existing edits keep theirs (issue 532, [§931](https://github.com/jessolmstead/greycard/blob/master/docs/notes/931-a-dngs-own-brightness.md)).
- Drone and converter DNGs apply their shading maps and offer their tone curves, so they no longer open flat and green (issue 422). Thanks to @Taaanos (PR 438, [§962](https://github.com/jessolmstead/greycard/blob/master/docs/notes/962-a-dngs-gain-map-after-the-demosaic-and-its-tone-curve-alone.md))!
- **Vignetting** set to **Off** skips the DNG shading map; the row offers **Auto** when available.
- Lightroom panoramas open cropped to their stitched area, without smeared edges or an automatic lens profile (issue 589)
  ([§898](https://github.com/jessolmstead/greycard/blob/master/docs/notes/898-a-merged-dngs-mask-and-crop.md)).
- Lightroom color presets restore color to black-and-white pictures; reimport older presets (issue 712, [§941](https://github.com/jessolmstead/greycard/blob/master/docs/notes/941-a-lightroom-presets-color-treatment-carried.md)).
- Canon CRW raws, such as EOS D60 files, now open, though they carry no date or ISO yet (issue 637).
- RGB mosaics that are neither Bayer nor X-Trans use bilinear demosaic on rectangular grids (issue 556). Thanks to @dtrtuser (PR 614, [§912](https://github.com/jessolmstead/greycard/blob/master/docs/notes/912-another-rgb-mosaic-through-bilinear.md))!
- Nikon Z6III firmware 2.01 raws open despite a trailing zero block mistaken for a partial file (issue 760).
- With `nikon-he`, Nikon High Efficiency raws decode using their own curve, about ten times faster
  ([§867](https://github.com/jessolmstead/greycard/blob/master/docs/notes/867-nikon-high-efficiency-by-the-streams-own-curve.md)).
- Profiled denoise stops lifting shadows, reads textured noise lower, and starts at a gentler Strength; existing edits keep theirs. Thanks to @jeffreycjohnson (PR 763, [§964](https://github.com/jessolmstead/greycard/blob/master/docs/notes/964-the-profiled-denoise-read-right.md))!
- Large fills over plain backdrops or skies blend smoothly without ghosts of removed content; kept fills rebuild once
  ([§943](https://github.com/jessolmstead/greycard/blob/master/docs/notes/943-a-deep-hole-over-a-smooth-surface.md)).
- Best fills wider than 4,096 pixels now use generative remove instead of producing blurred blocks
  ([§916](https://github.com/jessolmstead/greycard/blob/master/docs/notes/916-the-remove-for-a-window-of-any-size.md)).
- Past 100%, view grain matches the export and draws faster (issue 597)
  ([§899](https://github.com/jessolmstead/greycard/blob/master/docs/notes/899-the-grain-past-one-to-one.md)).
- The user guide has a reference for the `.gcp` preset format: every section, part, field, default, and range. Thanks to @edbaak (PR 452, [§885](https://github.com/jessolmstead/greycard/blob/master/docs/notes/885-the-preset-file-format.md))!
- The develop log times every stage, says where it ran, and sums the processor, GPU, and model time. Thanks to @jeffreycjohnson (PR 723, [§946](https://github.com/jessolmstead/greycard/blob/master/docs/notes/946-the-develop-line-times-every-stage.md))!
- Held Clarity, Texture, Dehaze, and other developed sliders update the picture while moving (issue 506). Thanks to @haecksenwerk (PR 632,
  [§918](https://github.com/jessolmstead/greycard/blob/master/docs/notes/918-the-develop-follows-a-held-slider.md))!
- A held Detail slider at fit draws a reduced picture, keeping drags responsive on big frames (issue 660). Thanks to @haecksenwerk (PR 683, [§934](https://github.com/jessolmstead/greycard/blob/master/docs/notes/934-a-held-detail-slider-draws-reduced.md))!
- Non-local-means denoise runs twice as fast on CPU and about a third faster on GPU. Thanks to @jeffreycjohnson (PR 828, [§999](https://github.com/jessolmstead/greycard/blob/master/docs/notes/999-the-non-local-means-faster-on-the-cpu-and-the-gpu.md))!
- The denoise runs about a fifth faster on the GPU, mostly in its non-local means. Thanks to @jeffreycjohnson (PR 852, [§1008](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1008-the-profiled-denoise-faster-on-the-gpu.md))!
- Hot pixel repair runs three to four times faster, with exactly the same result as before. Thanks to @jeffreycjohnson (PR 721)!
- A frame already denoised by the learned denoiser opens and exports without loading the model again. Thanks to @jeffreycjohnson (PR 724, [§940](https://github.com/jessolmstead/greycard/blob/master/docs/notes/940-the-denoiser-not-loaded-for-an-answer-on-disk.md))!
- Development reads cached learned-denoise results about a third faster. Thanks to @jeffreycjohnson (PR 731,
  [§948](https://github.com/jessolmstead/greycard/blob/master/docs/notes/948-the-denoise-cache-read-in-one-pass.md))!
- Turned frames and camera profiles develop faster, cutting up to 45% from working-space conversion. Thanks to @jeffreycjohnson (PR 730,
  [§949](https://github.com/jessolmstead/greycard/blob/master/docs/notes/949-a-faster-move-into-the-working-space.md))!
- Returning to recent frames or opening prefetched ones no longer decodes their raws again. Thanks to @Ragua1 (PR 740,
  [§956](https://github.com/jessolmstead/greycard/blob/master/docs/notes/956-the-decode-kept-on-the-shelf.md))!
- Learned-denoised frames use 63% less memory under pressure, keeping more frames ready. Thanks to @Ragua1 (PR 789,
  [§978](https://github.com/jessolmstead/greycard/blob/master/docs/notes/978-the-shelf-without-the-learned-pair.md), [§980](https://github.com/jessolmstead/greycard/blob/master/docs/notes/980-the-pair-kept-while-the-shelf-has-room.md))!
- CPU lens correction avoids copying the picture when correcting only vignetting. Thanks to @Ragua1 (PR 741,
  [§957](https://github.com/jessolmstead/greycard/blob/master/docs/notes/957-the-lens-correction-without-a-copy.md))!
- Saving an open frame's edit delays slider moves less by shrinking previews and thumbnails on the GPU. Thanks to @jeffreycjohnson (PR 754,
  [§960](https://github.com/jessolmstead/greycard/blob/master/docs/notes/960-the-edits-pictures-shrunk-on-the-card.md))!
- Frame steps no longer wait for greycard to release frames and learned pairs. Thanks to @Ragua1 (PR 814, [§990](https://github.com/jessolmstead/greycard/blob/master/docs/notes/990-the-shelfs-frees-off-the-worker.md))!
- Clarity, Structure, Dehaze, and film send GPU work in short pieces, reducing resets on weak integrated graphics
  ([§922](https://github.com/jessolmstead/greycard/blob/master/docs/notes/922-gpu-work-paced-by-one-rule.md)).
- Sony M- and S-size raws now use the camera's white balance, fixing red or pink warm colors.
- Damaged DNGs and NEFs with impossible thumbnail sizes are skipped instead of closing greycard.
- One failed GPU readback no longer leaves the window developing on the CPU until a restart (issue 694).
- X-Trans exports on Apple GPUs no longer show stray colored specks now and then (issue 666). Thanks to @aviyn (PR 697, [§929](https://github.com/jessolmstead/greycard/blob/master/docs/notes/929-mosaic-strips-end-on-whole-blocks.md))!
- On Windows, the editor starts with Direct3D's older shader compiler instead of quitting at launch (issue 600)
  ([§904](https://github.com/jessolmstead/greycard/blob/master/docs/notes/904-shaders-kept-to-what-fxc-compiles.md)).
- **Auto level** no longer stops responding for the session after one failed search (issue 596).
- GPU AMaZE demosaic now gives identical pixels every run on AMD graphics under Mesa
  ([§896](https://github.com/jessolmstead/greycard/blob/master/docs/notes/896-the-gpu-amaze-the-same-twice.md)).
- On unified-memory integrated graphics, generative remove uses at most half, avoiding system memory exhaustion.
- Generative remove no longer crashes when another model uses the GPU; they now take turns ([§961](https://github.com/jessolmstead/greycard/blob/master/docs/notes/961-one-turn-at-a-time-on-the-models-device.md))
  (issue 450, [§871](https://github.com/jessolmstead/greycard/blob/master/docs/notes/871-the-generative-remove-on-any-unified-memory.md)).
- Moving a mask's Opacity no longer switches Show mask off; the mask's other sliders still do (issue 471).
- Under camera-profile tone curves, pixels that should be black no longer draw white on some Radeons. Thanks to @Ragua1 (PR 655, issue 640)!
- Under camera-profile tone curves, Whites near +2 stop short of overflowing into white or black patches. Thanks to @Ragua1 (PR 644, issue 640)!
- View and export now agree on bright-frame Whites, and blacks with a hue stay black under curves and looks.
- Learned denoise uses smaller tiles on AMD and Intel integrated GPUs to avoid losing the graphics device (issues 625, 663).
- On a Mac, an edit with a look table, a camera profile's curve, and the gamut op together no longer draws some pixels black or far off (issue 620). Thanks to @ophilli (PR 657)!

### Library

- Keywords nest as paths like **Places/Scotland/Skye**, syncing through XMP with Lightroom, digiKam, darktable, and exports (issue 505, [§973](https://github.com/jessolmstead/greycard/blob/master/docs/notes/973-keyword-paths-in-xmp-and-exports.md)).
- **Geotag from GPX** places the selected frames from a GPS track, previewing every match first; positions can be copied, pasted, or cleared (issue 318). Thanks to @arnold-c (PR 619, [§969](https://github.com/jessolmstead/greycard/blob/master/docs/notes/969-geotagging-from-a-gpx-track.md))!
- Library filters use sections and columns, show counts for every value, and support Alt-click exclusion. Thanks to @alanqchen (PR 561, [§893](https://github.com/jessolmstead/greycard/blob/master/docs/notes/893-the-library-filter-in-sections-and-columns.md))!
- Number filters accept multiple values like `focal:35,85` or `iso:400,800,1600`, with `!=` excluding them. Thanks to @Bokehlicious (PR 567, [§882](https://github.com/jessolmstead/greycard/blob/master/docs/notes/882-several-values-in-a-number-term.md))!
- Grid, Loupe, Compare, and lightbox share one toolbar; **C** opens Compare with the current frame pinned.
  Thanks to @alanqchen (PR 638, [§921](https://github.com/jessolmstead/greycard/blob/master/docs/notes/921-one-toolbar-for-the-library-views.md))!
- In Compare, C or the pin keeps the current frame left while arrows change its neighbor (issue 507). Thanks to @aviyn (PR 582, [§892](https://github.com/jessolmstead/greycard/blob/master/docs/notes/892-one-frame-kept-in-compare.md))!
- Loupe also shows the camera JPEG's histogram and scopes, without switching between **Camera JPEG** and **Developed** (issue 595)
  ([§900](https://github.com/jessolmstead/greycard/blob/master/docs/notes/900-culls-scopes-of-the-camera-jpeg.md)).
- **Make local previews...** prepares network-share shoots for offline culling without scrolling through them (issue 639). Thanks to @NetworkSandro (PR 665, [§932](https://github.com/jessolmstead/greycard/blob/master/docs/notes/932-previews-of-a-folder-ahead.md))!
- Import can take raws only and select capture days, so one day's shoot can be copied alone (issue 645)
  ([§923](https://github.com/jessolmstead/greycard/blob/master/docs/notes/923-an-import-takes-the-kinds-and-days-chosen.md)).
- `{date-seq}` numbers frames within their capture date and continues across imports, keeping names unique. Thanks to @edbaak (PR 590,
  [§919](https://github.com/jessolmstead/greycard/blob/master/docs/notes/919-persistent-date-sequences-for-import-names.md))!
- A JPEG, TIFF, or DNG shows the title, caption, keywords, rating, and label another program saved inside it
  (issue 558, [§868](https://github.com/jessolmstead/greycard/blob/master/docs/notes/868-words-read-from-inside-a-picture.md)).
- Exports beside raws are distinguished from camera JPEGs, so pairing, delete, and move treat them as exports (issue 469, [§972](https://github.com/jessolmstead/greycard/blob/master/docs/notes/972-greycards-own-exports-told-from-a-cameras-jpeg.md)).
- Stack bursts groups Olympus and OM System focus brackets by shot number, regardless of timing (issue 585). Thanks to @lemerv (PR 592, [§910](https://github.com/jessolmstead/greycard/blob/master/docs/notes/910-focus-brackets-in-stack-bursts.md))!
- Adding an existing library folder rescans it immediately, without a separate rescan control
  ([§860](https://github.com/jessolmstead/greycard/blob/master/docs/notes/860-a-folder-walked-on-request-and-a-stuck-share-left-behind.md)).
- New library folders index immediately, ahead of launch checks for known large folders (issue 389)
  ([§950](https://github.com/jessolmstead/greycard/blob/master/docs/notes/950-roots-never-walked-go-first.md)).
- DNG thumbnails and previews read only the preview portion, about one twentieth, speeding network access
  ([§952](https://github.com/jessolmstead/greycard/blob/master/docs/notes/952-a-dngs-preview-read-by-its-pieces.md)).
- Frames with unreadable sidecars now develop with defaults instead of staying black, and keep their warning. Thanks to @nickwoo (PR 691)!
- Capture-time changes from other programs appear immediately in the info line, Time shift, and dated moves. Thanks to @alanqchen (PR 671)!
- Lightroom catalog imports over network shares are faster because each photo is read once. Thanks to @TobiasGrothmann (PR 578)!
- The Lightroom catalog sheet sets its figures on two rows when one row would cut a name like **With edits** short. Thanks to @TobiasGrothmann (PR 626)!
- Library filter changes with Metadata open no longer wait for Camera, Lens, and Style counts. Thanks to @jeffreycjohnson (PR 611, [§906](https://github.com/jessolmstead/greycard/blob/master/docs/notes/906-the-filter-columns-counted-off-the-windows-thread.md))!
- Folders copied into large Windows library roots appear in about a second, without walking the parent folder. Thanks to @dtrtuser (PRs 799 and 819, [§989](https://github.com/jessolmstead/greycard/blob/master/docs/notes/989-a-folders-own-modify-is-not-a-change.md))!
- Editing, rating, and undo no longer stutter on network shares because saves leave the window's thread
  (issue 470, [§872](https://github.com/jessolmstead/greycard/blob/master/docs/notes/872-a-frames-save-off-the-windows-thread.md)).
- Background thumbnails and previews now wait for memory, so huge scans no longer get the editor killed (issue 328)
  ([§947](https://github.com/jessolmstead/greycard/blob/master/docs/notes/947-a-memory-gate-on-background-decodes.md)).
- Sidecars holding only ratings, flags, labels, or keywords stay untouched while unreachable; the status line says why.
- Index passes that cannot read a sidecar now keep the photo's edits, exports, versions, and marks.
- Slow network shares now show indexed photos instead of an empty grid and an unreachable-folder message (issue 615).
- Saves, imports, and backups no longer create AppleDouble-like temporary files that Samba may refuse (issue 605).
- Photos whose sidecars were deleted locally open as new frames instead of requiring a restart (issue 603).
- Switching between a photo and its versions no longer drops the version's cached pictures while they settle. Thanks to @jcl4e (PR 514, [§862](https://github.com/jessolmstead/greycard/blob/master/docs/notes/862-a-frames-key-settled-under-one-lock.md))!
- Network shares that recover from a hung read are rescanned instead of waiting for restart
  ([§860](https://github.com/jessolmstead/greycard/blob/master/docs/notes/860-a-folder-walked-on-request-and-a-stuck-share-left-behind.md)).
- Startup no longer hangs on missing network shares; after three seconds, greycard opens without the file (issue 641).
- The library skips Apple Photos, Aperture, Lightroom, iMovie, and Final Cut packages, forgetting frames found there (issue 642,
  [§920](https://github.com/jessolmstead/greycard/blob/master/docs/notes/920-another-programs-package-is-not-walked.md)).
- On network shares, picked frames show their own preview or an empty view, never another frame's picture (issues 615, 648).
- Nikon HE builds index HE frames from their headers again, not the whole file (issue 716).
- Removing a frame from a collection, by the menu or **B**, advances to the next frame, not back to the first (issue 742).
- Jobs keeps showing Index Photos while slow network-share folders are still being read.
- Files with damaged directories no longer consume tens of GB; the library lists them as unreadable (issue 328,
  [§954](https://github.com/jessolmstead/greycard/blob/master/docs/notes/954-a-files-directories-judged-before-they-are-read.md)).
- Keywords containing `|` keep their parent across reloads, and exports retain their full path.
- Moves leave frames in place when a sidecar, XMP, or JPEG is a link or not a file.
- A sidecar copy that fails partway no longer leaves a cut-off file where the frame moved to.
- Moving a frame back from rejects no longer writes old ratings or keywords over what another program put in its XMP. Thanks to @GinIsTheAnswer (PR 796, [§992](https://github.com/jessolmstead/greycard/blob/master/docs/notes/992-a-move-checks-every-file-of-a-frame.md))!
- Move to folder refuses a folder in the library that is a link leading outside it. Thanks to @GinIsTheAnswer (PR 798, [§1005](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1005-a-moves-destination-judged-where-it-leads.md))!

### Camera match

- Camera match reads Ricoh GR Image Control, grouping GR III, IIIx, and IV frames by style (issue 377)
  ([§891](https://github.com/jessolmstead/greycard/blob/master/docs/notes/891-the-ricoh-grs-image-control.md)).
- Fujifilm DR100 recipes with at least 20 frames get their own group and look. Thanks to @fmontagut (PR 580, [§901](https://github.com/jessolmstead/greycard/blob/master/docs/notes/901-fujifilm-recipe-groups.md))!
- New recipe groups can be named before their first fit, so their looks save under that name. Thanks to @fmontagut (PR 682)!
- Camera match menus can close during fits; the fit continues and LOOK reports it. Thanks to @fmontagut (PR 708)!
- Fujifilm DR200, DR400, and D-Range Priority looks now include the editor's opening lift; refit existing looks. Thanks to @fmontagut (PR 581, [§890](https://github.com/jessolmstead/greycard/blob/master/docs/notes/890-camera-match-applies-a-frames-capture-lift.md))!
- Fujifilm frames using Color, Color Chrome Effect, or Color Chrome FX Blue no longer count toward camera match; refit looks. Thanks to @fmontagut (PR 570, [§879](https://github.com/jessolmstead/greycard/blob/master/docs/notes/879-fujifilm-color-settings-are-not-fixed.md))!
- Camera-match fits run about 15% faster by reducing each frame once and skipping capture sharpening. Thanks to @fmontagut (PR 710)!
- Film simulations that intentionally tint greys are accepted when multiple frames show them along the ramp (discussion 247)
  ([§936](https://github.com/jessolmstead/greycard/blob/master/docs/notes/936-the-grey-check-counts-what-the-frames-showed.md)).
- Renamed fitted looks show their new name in the Look list (discussion 247).
- Renamed camera-match looks keep their names when fitted again. Thanks to @fmontagut (PR 653)!
- The log now explains why a camera-match group produced no look, matching the results list (discussion 247).
- The Camera match's Fit button counts only the checked groups a run will fit, not those it skips. Thanks to @fmontagut (PR 570)!

### Export

- The top bar's **Export** opens quick JPEG exports, recent presets, and the Export menu anywhere; Develop's button is gone. Thanks to @alanqchen (PR 685, [§945](https://github.com/jessolmstead/greycard/blob/master/docs/notes/945-the-export-menu-in-the-top-bar.md))!
- Wide-gamut and grey exports always embed their profile; **Embed profile** now applies only to sRGB (issue 555)
  ([§951](https://github.com/jessolmstead/greycard/blob/master/docs/notes/951-the-profile-always-embedded-outside-srgb.md)).
- Exported JPEGs, TIFFs, and PNGs now specify 300 ppi instead of leaving viewers to assume 72 or 96 (issue 555).
- `greycard export --filter` exports frames matching ratings, flags, labels, names, keywords, or kinds in filter-bar syntax (issue 572). Thanks to @christianheussy (PR 573, [§884](https://github.com/jessolmstead/greycard/blob/master/docs/notes/884-export-filter-on-the-sidecars-meta.md))!
- `greycard export --all --version-name NAME` exports only frames with that version and exits 2 (issue 548). Thanks to @christianheussy (PR 571, [§880](https://github.com/jessolmstead/greycard/blob/master/docs/notes/880-all-with-a-version-name-leaves-out-the-rest.md))!
- `greycard develop --dng --ai-denoise` writes the learned result into the DNG, not just its preview (issue 433). Thanks to @jcl4e (PR 413)!
- `{num}` preserves the camera's file number in import and export names: `IMG_0042.CR3` becomes `2026-09-24-0042.CR3` (issue 382). Thanks to @nordqvist (PR 564, [§876](https://github.com/jessolmstead/greycard/blob/master/docs/notes/876-the-cameras-number-in-a-name.md))!
- `{total}` gives the frame count in import and export names, for names like `3 of 40` (discussion 59). Thanks to @edbaak (PR 584, [§914](https://github.com/jessolmstead/greycard/blob/master/docs/notes/914-a-total-naming-token.md))!
- GPS positions added to XMP sidecars by geotaggers such as GeoSetter now flow into exports (issue 574)
  ([§895](https://github.com/jessolmstead/greycard/blob/master/docs/notes/895-a-sidecars-position-in-the-export.md)).
- Panasonic raws with GPS only in their embedded JPEG, like the S1R II, show and export that position (issue 800).
- The export queue now writes title, caption, keywords, rating, and label from an unopened frame's `.xmp` sidecar (issue 382).
- An export from a PNG keeps the 35 mm equivalent focal length when the PNG's metadata carries one. Thanks to @julianajuliano (PR 773)!
- Export and Edit in are no longer greyed in the Loupe and Compare on the Camera JPEG, or in the grid afterwards.


### Merge

- Panoramas shot with the camera on its side now stitch instead of failing a 360-degree check (issue 681).
- Two frames one above the other are laid flat or on a cylinder about their own turn, slightly changing the panorama's shape.
- Dehaze on HDR merges uses the reference frame's levels, keeping edges sharp and halos tight. Thanks to @BartTheeuwes (PR 810, [§984](https://github.com/jessolmstead/greycard/blob/master/docs/notes/984-dehaze-on-a-merge-with-headroom.md))!
- Clarity and Structure act on an HDR merge's shadows as on its reference frame. Thanks to @BartTheeuwes (PR 846, [§1004](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1004-clarity-and-structure-on-a-merge.md))!
- Lining a merge's frames up is 8 to 15% quicker, with the same result. Thanks to @Ragua1 (PR 765, [§963](https://github.com/jessolmstead/greycard/blob/master/docs/notes/963-the-registration-warps-rows-out-of-the-closure.md))!
- Panorama vignetting now runs in place, halving that step's time and using one less picture at peak. Thanks to @Ragua1 (PR 823)!
- A merge refuses a link where its hidden work folder belongs, instead of emptying the link target. Thanks to @GinIsTheAnswer (PR 794, [§987](https://github.com/jessolmstead/greycard/blob/master/docs/notes/987-a-merges-work-folder-is-never-a-link.md))!

### Install

- Release files carry signed build attestations, verifiable with `gh attestation verify`. Thanks to @ophilli (PR 832, [§997](https://github.com/jessolmstead/greycard/blob/master/docs/notes/997-release-attestations.md))!
- Old `.part` files are removed only from greycard's model folders, never unrelated chosen folders. Thanks to @GinIsTheAnswer (PR 795, [§986](https://github.com/jessolmstead/greycard/blob/master/docs/notes/986-the-part-sweep-only-in-greycards-folders.md))!
- Choosing a models folder with a linked mark no longer overwrites the link target. Thanks to @GinIsTheAnswer (PR 797, [§985](https://github.com/jessolmstead/greycard/blob/master/docs/notes/985-a-models-mark-that-is-a-link.md))!

### Docs

- Why greycard's comparison credits Capture One with a local AI denoise and HDR and panorama merges. Thanks to @EuphieEuphoria (PR 860)!

### For developers

- A pull request's CI run tests only the packages its diff reaches, while master and releases still run every test. Thanks to @ophilli (PR 718, [§942](https://github.com/jessolmstead/greycard/blob/master/docs/notes/942-choosing-the-tests-from-the-diff.md))!
- CI caches the workspace's own crates with sccache, keeps its server up through a long compile, and saves Rust caches from master only. Thanks to @ophilli (PRs 550, 551, and 579, [§866](https://github.com/jessolmstead/greycard/blob/master/docs/notes/866-the-workspaces-crates-cached-by-sccache.md), [§889](https://github.com/jessolmstead/greycard/blob/master/docs/notes/889-sccaches-server-kept-through-a-long-compile.md))!
- The macOS code is linted from Linux, and clippy no longer checks the generated UI twice. Thanks to @ophilli (PRs 541 and 546, [§864](https://github.com/jessolmstead/greycard/blob/master/docs/notes/864-the-macos-code-linted-from-linux.md))!
- CI builds the generated UI unoptimized. Thanks to @ophilli (PR 831, [§995](https://github.com/jessolmstead/greycard/blob/master/docs/notes/995-the-generated-ui-unoptimized-in-ci.md))!
- A comment guard hides comments that paste a fetch-and-run PowerShell line, and runs on `ubuntu-slim`. Thanks to @ophilli (PRs 767 and 833, [§976](https://github.com/jessolmstead/greycard/blob/master/docs/notes/976-the-comment-guard.md))!
- The pinned Actions move off Node.js 20 (issue 780). Thanks to @ophilli (PR 782)!
- Three viewport tests reuse one renderer, and the Lightroom tests write each catalog in one transaction, so the tests run shorter. Thanks to @ophilli (PRs 656 and 659)!
- The translators' template gains Points and Range (issue 783). Thanks to @ophilli (PR 784)!
- The GPU X-Trans demosaic matches its CPU reference under FXC, and a test flags the loops FXC drops (issue 600). Thanks to @Ragua1 (PRs 808 and 822)!
- A test rig stops its worker before its scratch folder goes, and four more index tests hold the lens database's name still. Thanks to @Ragua1 (PRs 658 and 735)!
- A harness measures rendered grain against eight characteristics, each with a pass band (issue 772). Thanks to @iblazhko (PR 815, [§1006](https://github.com/jessolmstead/greycard/blob/master/docs/notes/1006-grain-rendering-quality.md))!
- A sync test waits for the quit write's pending row to clear, not only its record. Thanks to @iblazhko (PR 805)!
- A test covers a split-toned look whose highlights no frame showed. Thanks to @fmontagut (PR 820)!
- A test checks that a catalog's immutable URI opens its database on Windows, Unix, and UNC paths. Thanks to @jcl4e (PR 515)!
- The browser filter's state lives in one Slint global, `FilterState`. Thanks to @alanqchen (PR 557)!
- `CLAUDE.md` and `CONTRIBUTING.md` ask for the affected crates' tests, not the whole suite, and leave note numbers to the maintainer. Thanks to @jeffreycjohnson (PR 673)!

## 0.14.1, 2026-12-12

The first release with a signed Windows installer, with fixes for
0.14.0 and what was ready beside them. A graphics card out
of memory no longer fails the develop, and a Mac catches a learned
denoise that came back wrong. Texture, Clarity, Structure, Heal, and
frames with many Fills develop quicker. Frames move between folders
with their sidecars, GoPro `.GPR` raws open, a **Depth** mask selects
by distance, the Windows installer asks where to install, and the AI
models can be kept on another drive. Plus many fixes for network
shares, and a dozen changes from contributors.

### Develop

- On a Mac, a learned denoise whose answer comes back wrong in part of the picture is caught and run again, not shown as blocks of wrong pixels
  ([§857](https://github.com/jessolmstead/greycard/blob/master/docs/notes/857-an-fp16-denoiser-tile-checked-before-it-is-kept.md)).
- **Output sharpen** has a **Show mask**, as Sharpen does: red where it acts, clear where the Threshold leaves the picture alone.
  Thanks to @jeffreycjohnson (PR 542, [§856](https://github.com/jessolmstead/greycard/blob/master/docs/notes/856-the-output-sharpens-mask-in-the-viewport.md))!
- Focus peaking keeps its paint under a **Show mask**, Sharpen's or an adjustment's, wherever the mask's red is too faint to see: it was wiped across the picture.
- A graphics card out of memory no longer fails the develop with "the worker panicked" or closes greycard: that picture is
  developed on the processor, and shown smaller when the card has no room for it
  (issue 195, [§851](https://github.com/jessolmstead/greycard/blob/master/docs/notes/851-a-card-out-of-memory-steps-down.md)).
- **Texture**, **Clarity**, and **Structure** run about twice as quick on the graphics card.
  Thanks to @alanqchen (PR 392, [§850](https://github.com/jessolmstead/greycard/blob/master/docs/notes/850-gpu-local-contrast-specialized-box.md))!
- A thumbnail or preview of a turned, tilted, or sheared picture shows the crop the export shows; thumbnails of such
  edits are made again once.
- One bad pixel no longer spreads into a square under the **Color mixer**, and the profiled denoise
  no longer leaves a white speck where a deep black overflowed.
- A **Heal** develops about six times quicker, its blur on every core.
  Thanks to @jeffreycjohnson (PR 526, [§847](https://github.com/jessolmstead/greycard/blob/master/docs/notes/847-the-heal-blur-on-every-core.md))!
- A frame with many **Fill**s develops quicker, most under a crop: kept fills are served without a copy and looked up faster.
  Thanks to @jeffreycjohnson (PRs 527 and 528, [§848](https://github.com/jessolmstead/greycard/blob/master/docs/notes/848-kept-fills-at-half-precision.md), [§849](https://github.com/jessolmstead/greycard/blob/master/docs/notes/849-kept-fills-looked-up-quicker.md))!
- A crop dragged on a turned, tilted, or sheared picture follows the pointer and slides along the edge; it stuck or jumped before
  ([issue 439](https://github.com/jessolmstead/greycard/issues/439)).
- GoPro `.GPR` raws open, decoded to the same samples as GoPro's own tools.
  Thanks to @tomasdrimalcz (PR 429, [§846](https://github.com/jessolmstead/greycard/blob/master/docs/notes/846-gopro-gpr-through-a-vc-5-decoder.md))!
- A Fujifilm X-T100 no longer takes the X100T's lens corrections; several Nikon 1 and early Canon EOS bodies are matched right too.
  Thanks to @jeffreycjohnson (PR 503, [§845](https://github.com/jessolmstead/greycard/blob/master/docs/notes/845-a-body-is-matched-in-order.md))!
- **Past the edge** in Crop lets a crop reach past the picture after a turn or a perspective; the uncovered corners export black.
  Thanks to @TobiasGrothmann (PR 384, [§844](https://github.com/jessolmstead/greycard/blob/master/docs/notes/844-a-crop-past-the-pictures-edge.md))!
- Texture reaches fur, grass, and other strong fine detail: about twice the lift at +100, with grain lifted no more than before
  ([§841](https://github.com/jessolmstead/greycard/blob/master/docs/notes/841-textures-edge-guard-loosened.md)).
- A Samsung Galaxy Expert RAW DNG opens at its meant brightness, by its own gain table, where it
  opened three stops dark ([§839](https://github.com/jessolmstead/greycard/blob/master/docs/notes/839-a-gain-table-without-a-tone-curve.md), [issue 457](https://github.com/jessolmstead/greycard/issues/457)).
- `greycard info` prints a DNG's baseline exposure, gain table, tone curve, and opcode lists, and
  whether the file is offered its own render.
- Developing a picture is quicker: copies to and from the graphics card go a band at a time.
  Thanks to @jeffreycjohnson (PR 445, [§831](https://github.com/jessolmstead/greycard/blob/master/docs/notes/831-the-copies-to-and-from-the-gpu-in-bands.md))!
- Clarity, Structure, chromatic aberration correction, and capture sharpening no longer corrupt now
  and then on Windows under DX12. Thanks to @alanqchen (PR 444, [§828](https://github.com/jessolmstead/greycard/blob/master/docs/notes/828-gpu-dx12-uav-barrier-workaround.md))!
- A Black & White picture in the viewport matches its export on a Mac and on Windows under DX12, and
  greycard starts again where the window is drawn in software (issue 531).
  Thanks to @alanqchen (PR 443, [§829](https://github.com/jessolmstead/greycard/blob/master/docs/notes/829-viewport-wide-mean-f16-rounding.md))!
- Chromatic aberration correction at the edge of clipped highlights matches the reference on a Mac
  and under DX12. Thanks to @alanqchen (PR 442, [§830](https://github.com/jessolmstead/greycard/blob/master/docs/notes/830-gpu-ca-green-interpolation-pin.md))!
- `GREYCARD_SHADER_VARIANTS=off` draws the picture by one general shader, to tell whether a driver's
  freeze comes from 0.14.0's per-edit shaders ([issue 472](https://github.com/jessolmstead/greycard/issues/472)).
- A Heal's or Clone's source shows the repair's outline, so you can see what it covers before
  placing it ([issue 467](https://github.com/jessolmstead/greycard/issues/467)).
- Fujifilm X-Trans frames demosaic on the GPU, with the same result as before to the bit.
  Thanks to @jeffreycjohnson (PR 478, [§836](https://github.com/jessolmstead/greycard/blob/master/docs/notes/836-markesteijn-on-the-gpu.md))!
- AI denoise blends its result on every core, so a large frame finishes sooner.
  Thanks to @jeffreycjohnson (PR 485, [§835](https://github.com/jessolmstead/greycard/blob/master/docs/notes/835-the-learned-blend-on-every-core.md))!
- AI denoise under 100% takes its plain half from the graphics card's demosaic, so it finishes
  sooner on Bayer and X-Trans frames alike.
  Thanks to @jeffreycjohnson (PR 484, [§840](https://github.com/jessolmstead/greycard/blob/master/docs/notes/840-the-learned-pairs-plain-demosaic-on-the-gpu.md))!

### Camera match

- **Fit this camera's look** lays each camera JPEG over its frame on every core, about a fifth quicker a frame.
  Thanks to @jeffreycjohnson (PR 543, [§855](https://github.com/jessolmstead/greycard/blob/master/docs/notes/855-the-camera-matchs-search-on-every-core.md))!
- A Fujifilm frame shot with Dynamic Range on Auto, where the camera chose 100%, now counts toward a
  camera match. Thanks to @fmontagut (PR 437, [§832](https://github.com/jessolmstead/greycard/blob/master/docs/notes/832-fujifilm-dr-auto-at-100-is-fixed.md))!

### Export

- An export carries the 35 mm equivalent focal length, so a viewer shows it for a crop-sensor camera.
  Thanks to @Taaanos (PR 454, [§837](https://github.com/jessolmstead/greycard/blob/master/docs/notes/837-focal-length-in-35mm-format-in-exports.md))!
- Import and export names take `{hours}`, `{mins}`, `{secs}`, and `{ms}`, the capture time down to
  the millisecond, to tell a burst's frames apart.
  Thanks to @edbaak (PR 488, [§838](https://github.com/jessolmstead/greycard/blob/master/docs/notes/838-capture-time-naming-tokens.md))!
- An export carries the frame's keywords, as `dc:subject` and for Windows as `XPKeywords`, wherever it
  carries the title and caption ([issue 498](https://github.com/jessolmstead/greycard/issues/498)).
- The export's Subfolder refuses a name with `{` or `}` and says tokens go in Name; it made folders
  named `{yyyy}` ([issue 297](https://github.com/jessolmstead/greycard/issues/297)).
- An export names the lens from the file's own lens specification when the camera wrote no lens name.
  Thanks to @Taaanos (PR 504, [§852](https://github.com/jessolmstead/greycard/blob/master/docs/notes/852-lens-model-from-lens-specification.md))!

### Install

- The Windows installer and programs are signed, through SignPath Foundation's certificate for open source
  ([§732](https://github.com/jessolmstead/greycard/blob/master/docs/notes/732-the-windows-builds-signed-through-signpath.md)).
- The Windows installer asks where to install greycard, so it can go on another drive
  ([issue 451](https://github.com/jessolmstead/greycard/issues/451)).
- Choose where the AI models are kept in Settings, Models, and move the downloaded ones there
  (issue 451, [§833](https://github.com/jessolmstead/greycard/blob/master/docs/notes/833-choosing-where-the-models-are-kept.md)).

### Interface

- The status line's word for a finished action, such as a preset applied or a chooser canceled, goes down after four seconds,
  or at once at an undo, a redo, or a reset ([issue 509](https://github.com/jessolmstead/greycard/issues/509)).
- The options of a segmented row hold still when the choice changes: the chosen one's bolder label no longer shifts its neighbors.
  Thanks to @TobiasGrothmann (PR 521)!
- **Support greycard** in Settings, About opens the project's Ko-fi page.
- The keyword suggestions show in Develop: at the foot of the panel the list opened out of view
  ([discussion 59](https://github.com/jessolmstead/greycard/discussions/59)).
- **V** in Develop turns **Black & White** on and off. Thanks to @TobiasGrothmann (PR 533)!
- An arrow by the file name, or **Shift+I**, folds the frame details and scopes away.
  Thanks to @TobiasGrothmann (PR 519)!
- **Hide panel arrows until hovered** in Settings draws the panels' arrows only while the pointer is over them.
  Thanks to @haecksenwerk (PR 536, [§854](https://github.com/jessolmstead/greycard/blob/master/docs/notes/854-the-panels-arrows-quiet-by-choice.md))!

### Library

- A network share that was away when greycard started is rescanned once it is back, and the log says when a scan starts, goes on, or is skipped
  ([§859](https://github.com/jessolmstead/greycard/blob/master/docs/notes/859-a-share-away-at-the-start-walked-when-it-is-back.md)).
- Frames move between folders and roots with their sidecars: drag them onto a folder in the tree, or choose **Move to folder...** (issue 99).
  Thanks to @Binogulus (PR 511, [§853](https://github.com/jessolmstead/greycard/blob/master/docs/notes/853-moving-frames-between-folders.md))!
- Resting the pointer on a picture in the grid or the filmstrip shows its capture data in a tooltip.
  Thanks to @jeffreycjohnson (PR 502, [§842](https://github.com/jessolmstead/greycard/blob/master/docs/notes/842-a-pictures-capture-data-at-the-pointer.md))!
- The filter bar wraps in a narrow window, so every color label stays in view beside the search field
  ([§834](https://github.com/jessolmstead/greycard/blob/master/docs/notes/834-the-grid-headers-filter-bar-wraps.md)).
- A folder of HEIF files, a Fujifilm camera's `.HIF` among them, no longer hangs the window on a
  slow drive: 0.14.0 opened every one at each redraw.
- A Sony `.HIF` shows in the grid: its embedded preview is one libheif refuses, and the tile said
  Unreadable ([issue 479](https://github.com/jessolmstead/greycard/issues/479)).
- A file on a network share that gets no answer is left alone until it changes, not tried again on
  every pass, so one slow folder no longer slows each pass
  ([issue 329](https://github.com/jessolmstead/greycard/issues/329)).
- A rejected camera JPEG that cannot be moved keeps its sidecars beside it, not moved away without it.
  Thanks to @jcl4e (PR 410)!
- A tile no longer stays on the hourglass, or on the camera's picture, after a paste or a save: an
  older answer could land after the newer one.
- The Kind chips in the filter bar work again; they showed disabled once a folder of one kind had
  been open ([issue 449](https://github.com/jessolmstead/greycard/issues/449)).
- A frame's location is no longer stripped by an older greycard sharing its folder: 0.13 opens such
  a frame read-only. Update every machine that shares a folder
  ([§827](https://github.com/jessolmstead/greycard/blob/master/docs/notes/827-the-fields-outside-the-states-take-a-level.md)).
- A Lightroom catalog kept in a folder inside its pictures folder finds them, and a folder whose
  earliest pictures were moved is no longer refused ([issue 497](https://github.com/jessolmstead/greycard/issues/497)).
- A Sony A7 V or a7R VI raw names its own lens: every full-frame lens read as a Sigma 24-70mm
  ([issue 455](https://github.com/jessolmstead/greycard/issues/455), [dnglab pull request 1021](https://github.com/dnglab/dnglab/pull/1021)).
- An import to a network share starts sooner, and Stop ends its look over the destination at once
  ([issue 538](https://github.com/jessolmstead/greycard/issues/538)).
- On a Mac, a backup, an import, or a merge to a network share no longer fails at the end of each
  copy ([issue 510](https://github.com/jessolmstead/greycard/issues/510)).

### Merge

- A focus stack or panorama made in the Library merges its frames in the order they were taken, not top of the stack first.
- A focus stack is written as `<first frame>-stack.dng`, with no space in its name, as an HDR's and a
  panorama's are.
- `greycard stack --dump-weights DIR` writes each level's blend weights as images, to see which frame
  a focus stack took each area from.

### Masks

- A Subject, Background, or Sky whose model download is declined is taken back out, not left in the mask masking nothing.
  Thanks to @TobiasGrothmann (PR 517)!
- A shape's **Invert** tooltip goes away when the pointer leaves after a click.
  Thanks to @TobiasGrothmann (PR 520)!
- With more than 16 masks, the viewport and an export on the processor sharpen by the same 16 as the
  graphics card. Thanks to @jcl4e (PR 415)!
- A **Depth** mask selects by distance, from a depth map a model estimates on your machine; the
  model is a 1.3 GB download, offered when first used (issue 217,
  [§770](https://github.com/jessolmstead/greycard/blob/master/docs/notes/770-a-depth-model.md)).

### For developers

- CI runs its tests under cargo-nextest, builds them in a step of
  their own with timings, names the runner's processor, and builds the
  workspace's crates at opt-level 1. Thanks to @ophilli (PRs 482, 483,
  524, and 525,
  [§843](https://github.com/jessolmstead/greycard/blob/master/docs/notes/843-the-ci-tests-under-nextest.md))!
- Three sidecar tests and a card loan test no longer fail on a busy
  machine (issues 491 and 492). Thanks to @ophilli (PRs 493 and 496)!
- Three tests no longer fail on a Windows checkout or an RDNA 4 card.
  Thanks to @jeffreycjohnson (PR 501)!
- `controls.slint` is split into a file a control under `ui/kit/` and
  `ui/widgets/`. Thanks to @alanqchen (PR 481)!

## 0.14.0, 2026-12-06

The develop moves further onto the graphics card: the profiled denoise,
defringe, and X-Trans chromatic aberration run there, and the AMaZE
demosaic is a third faster again. On a Mac with a wide-gamut display
the window now matches the export. Exports gain Overwrite if changed,
ProPhoto RGB, your own ICC profile, and 8-bit TIFF, and the Metadata
panel takes captions and places. A Lightroom import carries the whole
Transform panel, with Stretch and Shear to hold it. HEIC and a camera's
`.HIF` open, by the system's decoder on a Mac and an installed libheif
elsewhere. Plus many fixes for slow disks and network shares, a dozen
of them from contributors.
- A new mask shows its red until its first slider moves, the red follows **Opacity**, and pointing at a
  shape's row shows that shape alone. Thanks to @TobiasGrothmann (PR 516)!

### Develop

- An iPhone ProRAW or other phone DNG opens with its own tone rendering, not three stops dark;
  existing edits are unchanged (issue 284,
  [§808](https://github.com/jessolmstead/greycard/blob/master/docs/notes/808-a-phones-dng-opens-with-its-own-render.md)).
- **PERSPECTIVE** has a **Stretch** and a **Shear**, to give a building its own proportions back
  after a strong correction. Thanks to @TobiasGrothmann (PR 336, discussion 149,
  [§803](https://github.com/jessolmstead/greycard/blob/master/docs/notes/803-a-stretch-and-a-shear-beside-the-tilts.md))!
- The Color Grading wheels' and the Tint ring's markers are drawn smooth and sharp at every size.
  Thanks to @fmontagut (PR 342,
  [§804](https://github.com/jessolmstead/greycard/blob/master/docs/notes/804-wheel-markers-drawn-as-vectors.md))!
- The crop's **Aspect** list has 7:5 and 16:10, and the **Portrait** switch shows the ratio
  it holds and says what a click makes it. Thanks to @christianheussy (PR 356, issue 280,
  [§794](https://github.com/jessolmstead/greycard/blob/master/docs/notes/794-crop-aspects-7-5-and-16-10.md))!
- A ratio typed in the crop's **Custom** box joins the **Aspect** list and stays there, the
  latest eight kept. Thanks to @christianheussy (PR 367, issue 280,
  [§807](https://github.com/jessolmstead/greycard/blob/master/docs/notes/807-the-crop-list-keeps-typed-ratios.md))!
- **Find a lens** lists its matches as you type, best first, and finds a lens by
  its maker or another name. Thanks to @fmontagut (PR 347,
  [§795](https://github.com/jessolmstead/greycard/blob/master/docs/notes/795-find-a-lens-shows-its-matches.md))!
- Capture sharpening starts at 10 iterations, not 20, so fine texture
  such as wool or foliage is less crunchy; photos already developed keep 20
  ([§784](https://github.com/jessolmstead/greycard/blob/master/docs/notes/784-the-sharpen-starts-at-ten.md)).
- Paste and Sync can copy a crop: check **Crop** on the sheet, and it is fitted to each frame's own shape and orientation
  (issue 282,
  [§782](https://github.com/jessolmstead/greycard/blob/master/docs/notes/782-a-crop-on-the-paste-and-sync-sheets.md)).
- Sharpening measures its radius on Fujifilm X-Trans frames as on other cameras, in place of a fixed one
  (discussion 264,
  [§780](https://github.com/jessolmstead/greycard/blob/master/docs/notes/780-the-sharpens-radius-on-x-trans.md)).
- A Fujifilm frame shot at DR200 or DR400 opens at the brightness the
  camera meant, one or two stops up; edits already made stay as they
  were (issue 272,
  [§775](https://github.com/jessolmstead/greycard/blob/master/docs/notes/775-a-fujifilm-frame-at-its-meant-brightness.md)).
- Grain's **Amount** runs to 200%, and a new **Roughness** makes its
  clusters more or less even (issue 169).
- With a brush in hand, a click then a Shift+click draws a straight
  stroke between them (issue 177).
- Sony ILX-LR1 raws open, on the a7R V's color matrix until the camera
  has measurements of its own (issue 230).
- Samsung SRW raws open, with the camera's preview for thumbnails and
  the camera match
  ([§777](https://github.com/jessolmstead/greycard/blob/master/docs/notes/777-rawler-at-upstreams-head.md)).
- Color shifts a little on about 50 bodies, the Sony A7 IV, Fujifilm
  X100VI and GFX100 II, and some 30 Pentax among them: the decoder's
  newer matrices, with one for tungsten light
  ([§777](https://github.com/jessolmstead/greycard/blob/master/docs/notes/777-rawler-at-upstreams-head.md)).

### Library

- HEIC and HEIF pictures open, an iPhone's among them: on a Mac by the system's decoder, on
  Linux and Windows by a libheif the system has installed
  ([§825](https://github.com/jessolmstead/greycard/blob/master/docs/notes/825-heic-and-heif-through-the-systems-decoder.md)).
- A camera's `.HIF` opens when it is a plain picture, as a Fujifilm's is; one in PQ or HLG, a
  Canon's or Sony's HDR, is not listed yet.
- A Lightroom import carries the whole Transform panel, an Upright or the
  sliders, and the crop lands where Lightroom had it. Thanks to
  @TobiasGrothmann (PRs 331 and 362, issue 309,
  [§789](https://github.com/jessolmstead/greycard/blob/master/docs/notes/789-carrying-lightrooms-transform.md),
  [§822](https://github.com/jessolmstead/greycard/blob/master/docs/notes/822-lightrooms-transform-read-off-whole.md))!
- The looks folder is read with its subfolders, shown as a tree in
  the LOOK section. Thanks to @jcl4e (PR 332, issues 224 and 262,
  [§790](https://github.com/jessolmstead/greycard/blob/master/docs/notes/790-looks-in-subfolders.md),
  [§791](https://github.com/jessolmstead/greycard/blob/master/docs/notes/791-a-look-in-a-folder-holds-a-level.md))!

### Camera match

- A Fujifilm frame shot with D-Range Priority opens at the camera's brightness, no longer up
  to two stops dark, and matches in a group of its own. Thanks to @fmontagut (PR 383,
  [§823](https://github.com/jessolmstead/greycard/blob/master/docs/notes/823-fujifilm-d-range-priority.md))!
- **Fit this camera's look…** takes Hasselblad X2D 100C raws: the
  body has one rendering, so its look is named for the body alone,
  "Hasselblad X2D 100C" (issue 222).
- **Fit this camera's look** keeps its looks in a `fitted` folder apart from your own LUTs;
  earlier ones stay where they are and are refit in place. Thanks to @jcl4e (PR 333, issue 262,
  [§793](https://github.com/jessolmstead/greycard/blob/master/docs/notes/793-the-fitted-looks-in-a-folder-of-their-own.md))!
- **Fit this camera's look** no longer fails on JPEGs with in-camera grain or a strong film simulation: such pairs were scored as mismatches
  (discussion 247,
  [§783](https://github.com/jessolmstead/greycard/blob/master/docs/notes/783-a-camera-match-pair-under-the-cameras-grain.md)).
- A Leica M11's five film styles are read, so **Fit this camera's
  look** fits one for each from an M11's own DNGs
  ([§774](https://github.com/jessolmstead/greycard/blob/master/docs/notes/774-a-leica-m11s-film-style.md)).
- **Fit this camera's look** draws up to 80 frames when too few line up with their JPEGs,
  where it gave up at 40 and wrote no look (discussion 247).
- A camera match groups a body's frames whatever the case of its name in the file. Thanks to
  @julianajuliano (PR 402)!

### Export

- The export's **Name** takes `{yyyy}`, `{mm}`, and `{dd}`, for a year and month tree of
  folders. Thanks to @edbaak (issue 297, PR 432,
  [§824](https://github.com/jessolmstead/greycard/blob/master/docs/notes/824-export-date-parts.md))!
- **If it exists** gains **Overwrite if changed**: an export passes over files already current
  and rewrites its own stale ones. Thanks to @Binogulus (issue 293, PR 338,
  [§817](https://github.com/jessolmstead/greycard/blob/master/docs/notes/817-overwrite-if-changed.md))!
- An export with **Metadata** at **All** or **No edit** carries the frame's star rating and color label,
  as `xmp:Rating` and `xmp:Label` (issue 373).
- An export of a Nikon raw keeps the capture time's zone when the camera
  recorded it only in its own World Time setting (issue 326).
- **ProPhoto RGB** joins the export color spaces, and **From a
  file...** exports to an RGB matrix ICC profile you load
  (discussion 193).
- **TIFF 8-bit** joins the export formats: the 16-bit TIFF's file with
  8-bit samples, dithered as a PNG is (issue 260).
- 8-bit exports are dithered, so a smooth gradient no longer bands
  (discussion 59).
- A frame keeps a caption and a location (sublocation, city, state or
  province, country) in the Metadata panel, written into its exports
  with its title (issue 106).
- A file's name can carry the time it was taken: `%H`, `%M`, and `%S`
  in `{date:...}`, for exports and imports. Thanks to @tfl (PR 249,
  issue 223)!
- A `/` in an export's **Name** makes a folder under the destination,
  so `{date:%Y}/{camera}/{name}` sorts an export into a tree. Thanks to @Binogulus (PR 337, issue 293,
  [§792](https://github.com/jessolmstead/greycard/blob/master/docs/notes/792-folders-in-an-exports-name.md))!
- After **Edit in** hands a raw to a tool such as DxO PureRAW, the DNG or TIFF the tool writes
  comes back beside the raw. Thanks to @jcl4e (PR 323)!
- **Edit in** can hand the raw itself to a raw-first tool such as DxO
  PureRAW: choose **Raw** for the app in Settings. Thanks to @jcl4e
  (PR 322, issue 208)!
- An **Edit in** app can go by a name of your own and start with
  arguments, `{file}` standing for the files. Thanks to @jcl4e (PR 322)!
- Settings written by this version lose raw apps and apps with a name
  or arguments if 0.13.1 opens and saves them. Thanks to @jcl4e (PR 322)!

### Merge

- A merge of Fujifilm X-Trans frames takes the learned denoiser, each
  tier's X-Trans network
  ([§756](https://github.com/jessolmstead/greycard/blob/master/docs/notes/756-the-learned-denoiser-in-a-merge-of-x-trans-frames.md)).

### Install

- On a Mac, `brew install --cask greycard` installs greycard from
  Homebrew. Thanks to @tophermckee, who added the cask!
- An ARM64 Linux tarball and AppImage, built on a hosted runner and
  not yet run on a real machine; the AI features run on the CPU
  (issue 236,
  [§768](https://github.com/jessolmstead/greycard/blob/master/docs/notes/768-an-arm64-linux-leg.md)).

### The window

- In Sharpen, Lens, Noise, and Light, the switches line up where the slider tracks start,
  their labels in the label column. Thanks to @TobiasGrothmann (PR 366,
  [§809](https://github.com/jessolmstead/greycard/blob/master/docs/notes/809-switches-on-the-label-column.md))!
- Settings is tidier: headed groups on every page, a page for Export, the canvas and color
  management under Interface, and a bar for how full the cache is. Thanks to @TobiasGrothmann (PR 366,
  [§810](https://github.com/jessolmstead/greycard/blob/master/docs/notes/810-the-settings-sheet-tidied.md))!
- The Dutch translation was reviewed by a native speaker and reads
  more naturally. Thanks to @edbaak (PR 308)!
- Ctrl+Q quits on Linux and Windows, for a window manager that draws no close button (issue 300).
- The frame menu gains Delete..., which opens the delete sheet as the Delete key does.
- The frame menu's **Remove from** lists every collection a frame is
  in, in any view; filter chips that match nothing show disabled, and
  a label cut short shows whole at the pointer (discussion 59).
- **Clear history**, in the frame's menu, keeps the Original, the
  current state, and the snapshots, and shrinks the sidecar
  (discussion 167,
  [§760](https://github.com/jessolmstead/greycard/blob/master/docs/notes/760-clear-history.md)).
- A running export shows on one card, with a bar and its count, in
  every view (issue 242).
- A grid or strip tile shows an hourglass while its picture trails the edit, a warning if making
  it failed, and which picture it shows (issues 239 and 240).
- A learned mask that could not be made shows a sign on its row, and
  a click there tries again.
- A fill that did not run keeps a sign at its row in the Retouch
  list, and a click there tries again or fetches its model.
- Closing Settings with a changed Scale says on the status line that
  it applies at the next start (issue 241).
- A switch flipped and flipped straight back leaves no steps in
  History.
- **Go to folder** in a frame's menu opens the frame's own folder from
  a collection, a search, or All roots, with the frame selected
  (discussion 259).
- A star rating from the camera shows on the frame and is kept in its first sidecar; an XMP's
  rating overrides it, and yours both (issue 276,
  [§776](https://github.com/jessolmstead/greycard/blob/master/docs/notes/776-the-cameras-stars.md)).

### Speed

- On the graphics card, capture sharpening, CA correction, dehaze, and the demosaic run
  faster, with the same output. Thanks to @alanqchen (PRs 390 to 395,
  [§811](https://github.com/jessolmstead/greycard/blob/master/docs/notes/811-the-capture-sharpens-iteration-in-one-pass.md)
  to §815)!
- The AMaZE demosaic on the graphics card is about a third faster again. Thanks to @alanqchen (PR 396,
  [§818](https://github.com/jessolmstead/greycard/blob/master/docs/notes/818-the-gpu-amaze-in-fewer-passes.md))!
- The profiled denoise runs on the graphics card: a 26 to 40 MP frame's takes under a second
  where it took 5 to 8. Thanks to @jeffreycjohnson (PR 397,
  [§820](https://github.com/jessolmstead/greycard/blob/master/docs/notes/820-the-profiled-denoise-on-the-gpu.md))!
- Chromatic aberration on a Fujifilm X-Trans raw is corrected on the graphics card; edited
  frames' cached pictures are remade once. Thanks to @jeffreycjohnson (PR 400,
  [§821](https://github.com/jessolmstead/greycard/blob/master/docs/notes/821-the-x-trans-ca-correction-on-the-gpu.md))!
- Defringe runs on the graphics card: a 45 MP frame's takes about 0.2 s, so an edit with it on
  develops faster. Thanks to @jeffreycjohnson (PR 399,
  [§819](https://github.com/jessolmstead/greycard/blob/master/docs/notes/819-the-defringe-on-the-gpu.md))!
- A slider's frame runs only the code its edit uses, so a plain edit draws faster, most at 1:1
  ([§806](https://github.com/jessolmstead/greycard/blob/master/docs/notes/806-a-shader-for-the-kind-of-edit.md), issue 372).
- While a slider or a brush moves, prefetches, saved thumbnails, and other frames' previews wait,
  so the drag has the graphics card to itself
  ([§801](https://github.com/jessolmstead/greycard/blob/master/docs/notes/801-background-work-stands-aside-for-a-drag.md), issue 372).
- A develop stops when a newer request has no use for it, and an
  export stops at its cancel, where both used to run to the end.
- An open frame takes less of the GPU's memory: about 400 MB less at
  102 megapixels, and 1.2 GB less with Clarity and Dehaze on
  ([§758](https://github.com/jessolmstead/greycard/blob/master/docs/notes/758-a-picture-on-the-device-as-three-planes.md)).
- An export batch is 6 to 15% quicker: each frame's file is written
  while the next frame develops
  ([§762](https://github.com/jessolmstead/greycard/blob/master/docs/notes/762-an-exports-file-written-beside-the-next-develop.md)).
- A Lightroom catalog import reads a small part of each raw, not the whole file, which took
  seconds a photo on a share or a USB disk.
- A first pass over a network share with Lightroom XMPs beside its raws
  is several times quicker: each file is read once, not seven times
  (issue 231,
  [§769](https://github.com/jessolmstead/greycard/blob/master/docs/notes/769-one-read-a-frame-on-a-share-s-first-pass.md)).
- An import no longer reads each whole raw to see it is already imported: milliseconds a frame,
  not most of a second (issue 317).

### Fixes

- On a Mac, a generative remove fits itself to the memory that is free and gives it back
  when the next frame needs it, so a large frame no longer swaps (issue 181,
  [§826](https://github.com/jessolmstead/greycard/blob/master/docs/notes/826-the-generative-remove-on-a-macs-unified-memory.md)).
- The LENS panel's **Download** pressed while another download or its question is up is no
  longer lost: the offer opens as soon as that one is done.
- On Windows, the learned denoise's cache keeps the answers used most recently, not those
  written last. Thanks to @jcl4e (PR 407)!
- On a Mac with a wide-gamut display, the picture in the window matches its export, and the
  interface keeps its colors (issue 376,
  [§816](https://github.com/jessolmstead/greycard/blob/master/docs/notes/816-a-macs-window-tagged-with-the-monitors-space.md)).
- The lens database's download no longer hangs on a server that stalls, and an update that
  fails keeps the database it had. Thanks to @jcl4e (PR 408)!
- A watermark's character that the first fallback font lacks is drawn in the next font that
  has it. Thanks to @jcl4e (PR 403)!
- The clipping and gamut warnings under focus peaking are read on the sharpened picture, the
  one shown. Thanks to @jcl4e (PR 406)!
- In culling, the camera and exposure lines stay the frame's own when a version sits before it
  in the grid. Thanks to @jcl4e (PR 411)!
- A preview read from a share that fails partway settles its frame, and a share that dropped
  is told from a slow one. Thanks to @jcl4e (PR 412)!
- Guards for cases no picture reaches yet: a very thin or very wide picture, many CA passes,
  an acm vignetting entry, a NaN in a fit or a mask. Thanks to @jcl4e (PRs 404, 405, 409, 414, 416)!
- Building from source, the tests no longer run out of open files where the limit is low.
  Thanks to @iblazhko (issue 426, PR 427)!
- **Delete rejects folder** on a rejects folder emptied outside greycard takes it and its
  count out of the folder tree (issue 430).
- A folder added to the library is indexed at once, subfolders and all, even on a slow disk
  or while an import is still copying into it (issue 398).
- Switching frames while AI masks are being made no longer puts them on the wrong frame,
  drops the new frame's masks, or blanks the ones still shown.
- With **Black & White** on, a lowered Red or Orange weight darkens skin evenly, not in
  blotches; edits with weights set render a little differently
  ([§802](https://github.com/jessolmstead/greycard/blob/master/docs/notes/802-a-black-and-white-weight-read-from-a-wide-mean.md), issue 369).
- A Lightroom catalog import carries the crop of a frame that was only cropped, and a
  catalog imported in place after Lightroom has quit is no longer said refused (issues 268 and
  368).
- Indexing a slow external drive or a share no longer piles up memory, drops the drive after
  three seconds, or leaves frames marked unreadable when the share drops for a moment (issue 251,
  [§800](https://github.com/jessolmstead/greycard/blob/master/docs/notes/800-a-buffer-the-length-of-its-file.md),
  [§772](https://github.com/jessolmstead/greycard/blob/master/docs/notes/772-a-pass-that-says-what-it-placed.md)).
- A long heal, clone, or fill stroke develops in a fraction of a second, not minutes, and a
  fill too large for the card is refused at once
  ([§799](https://github.com/jessolmstead/greycard/blob/master/docs/notes/799-a-strokes-region-in-the-strokes-own-time.md), issue 310).
- A Panasonic or Olympus raw that names its lens only in the maker note gets its correction and
  export lens, existing edits included
  ([§798](https://github.com/jessolmstead/greycard/blob/master/docs/notes/798-a-lens-named-only-in-the-maker-note.md), issue 343).
- A dropper left on in Curves, White balance, or the mixer no longer takes a brush, mask, or
  repair tool's click; taking up any tool puts it down (issue 363).
- **Defringe**'s Radius and a fixed capture sharpen radius reach as far on an OM System or
  Olympus High Res Shot as on a single frame (issue 355,
  [§796](https://github.com/jessolmstead/greycard/blob/master/docs/notes/796-a-radius-in-the-sensors-pixels.md)).
- A tile no longer keeps its old picture after another app's save, an edit, or a finished
  copy when the list regroups before the new one arrives.
- On Linux under Wayland, `WGPU_BACKEND=gl` in the environment no longer stops the window
  from starting: it is set aside for the run, and the log says so (issue 289).
- The perspective guide's first line stays on the picture while the second is drawn;
  on Windows it vanished until the next press (issue 307).
- A TIFF past about 89 megapixels at 16 bits opens: it was refused with a memory
  limit error (issue 320). A JPEG, PNG, or TIFF past 500 megapixels is refused.
- After **Edit in**, a frame the other app saved again no longer keeps
  showing the thumbnail of its earlier save.
- On a GPU too slow for the masks and the denoiser, starting greycard
  with `GREYCARD_MODELS_CPU=1` keeps those models on the CPU (issue 341).
- A library folder whose drive dropped, as after the computer sleeps,
  is looked at again and its scan carried on without a restart (issue 329,
  [§787](https://github.com/jessolmstead/greycard/blob/master/docs/notes/787-a-local-root-looked-at-again.md)).
- A library folder on a busy drive is no longer left marked "isn't reachable"
  while its scan goes on behind (issue 329,
  [§788](https://github.com/jessolmstead/greycard/blob/master/docs/notes/788-a-slow-root-is-not-an-unreachable-one.md)).
- A generative removal just short of memory on an 8 GB card borrows the window's pictures off
  the card, and says so when greycard holds the rest (issue 310,
  [§786](https://github.com/jessolmstead/greycard/blob/master/docs/notes/786-the-window-lends-its-pictures-to-a-removal.md)).
- **Lens corrections on new edits** now reaches the photos already
  listed that you have not edited, not only folders opened later
  (issue 327).
- A graphics driver that refuses greycard's window no longer leaves it unable to start: it starts again on DX12 or in software
  (issue 288,
  [§781](https://github.com/jessolmstead/greycard/blob/master/docs/notes/781-a-window-whose-device-is-refused.md)).
- The CPU-only ONNX Runtime, for processors without AVX2 and Windows on ARM, downloads again
  from Microsoft's NuGet package, the same files, since its GitHub releases went away.
- Report a bug opens the log's folder first and the form last, so the form is not left behind it (issue 301).
- Learned denoise no longer draws colored blobs on the bright stars of
  a night sky (issue 299,
  [§779](https://github.com/jessolmstead/greycard/blob/master/docs/notes/779-a-channel-too-dark-to-show-its-shot-noise.md)).
- A model's download picks up where it stopped and tries again by
  itself when the connection drops, so a slow line finishes (issue 295,
  [§778](https://github.com/jessolmstead/greycard/blob/master/docs/notes/778-a-download-that-finishes.md)).
- A linear mask's lines sit where the mask acts on a picture with a
  perspective correction, and Shift's 15° steps with them (issue 291).
- The Noise section says so for as long as the learned denoiser an
  edit asks for does not run; before, only the first develop's
  status line did.
- Small text no longer loses strokes or sits at uneven heights, as it
  did on Windows since 0.13.0 (issue 271,
  [§773](https://github.com/jessolmstead/greycard/blob/master/docs/notes/773-text-on-the-pixel-grid.md)).
- A save that stalls on a slow share no longer holds up every other
  save, and the quit, behind it. Thanks to @jcl4e (PR 248)!
- Opening a frame from a frozen export queue while cropping no longer
  crashes. Thanks to @jcl4e (PR 245)!
- A very narrow picture, a strip a few pixels wide, no longer crashes
  the making of its thumbnail. Thanks to @jcl4e (PR 234)!
- A Lightroom catalog whose folders are written with backslashes
  imports, and a path that climbs out of its root folder is refused.
  Thanks to @jcl4e (PR 253)!
- A machine with no memory free is read as having none, not as having
  all of it free, so the AI tools hold back. Thanks to @jcl4e (PR 252)!
- On Windows with an AMD graphics driver the window no longer shows
  the desktop through it (issue 267).
- A paste onto copies of one picture remakes each copy's thumbnail;
  all but one had kept the camera's picture until opened (issue 239).
- A share unmounted under a root no longer has its frames marked missing by a pass or a save;
  its empty mount point is told from an emptied share (issue 231,
  [§771](https://github.com/jessolmstead/greycard/blob/master/docs/notes/771-a-share-s-bare-mount-point.md)).
- A root on a NAS that stops answering mid-pass resumes where it stopped when the share
  answers; it had landed as done with folders unread, on Windows for good (issue 231,
  [§767](https://github.com/jessolmstead/greycard/blob/master/docs/notes/767-a-share-that-stops-answering-mid-pass.md)).
- A sidecar holding a very long history no longer takes seconds and
  hundreds of megabytes to read; history is held to its 50 steps at
  the read
  ([§757](https://github.com/jessolmstead/greycard/blob/master/docs/notes/757-history-capped-at-the-read-and-the-join-checked.md)).
- An orientation an XMP asks for is no longer lost when two windows
  or computers save the frame before it can be measured
  ([§764](https://github.com/jessolmstead/greycard/blob/master/docs/notes/764-the-checked-save-after-a-review.md)).
- A command-line export of a frame open in the window no longer sets
  the window's next save aside as a conflict
  ([§764](https://github.com/jessolmstead/greycard/blob/master/docs/notes/764-the-checked-save-after-a-review.md)).
- A float TIFF with a NaN or infinite sample no longer shows black in the window, spreading to
  nearby pixels, where the export showed color
  ([§759](https://github.com/jessolmstead/greycard/blob/master/docs/notes/759-a-pictures-samples-let-in-finite.md)).
- Edits joined from two computers come out the same whichever joins
  first, and an untouched picture's version is no longer joined onto
  its original
  ([§757](https://github.com/jessolmstead/greycard/blob/master/docs/notes/757-history-capped-at-the-read-and-the-join-checked.md)).
- A new learned mask, like a Subject or a Sky, is no longer skipped in
  the viewport when it takes a dropped mask's place in memory. Thanks
  to @jcl4e (PR 250)!

### For developers

- CI checks RustSec advisories and bans OpenSSL with cargo-deny.
  Thanks to @ophilli (PR 325,
  [§785](https://github.com/jessolmstead/greycard/blob/master/docs/notes/785-cargo-deny-in-ci.md))!
- Dependencies build optimized in a debug build. Thanks to @ophilli
  (PR 370,
  [§805](https://github.com/jessolmstead/greycard/blob/master/docs/notes/805-dependencies-optimized-in-a-debug-build.md))!
- A build from master calls itself 0.13.1, so the update check stops
  offering it (issue 358). Thanks to @ophilli (PR 360)!
- Git ignores macOS's `.DS_Store` files. Thanks to @TobiasGrothmann
  (PR 330)!

## 0.13.1, 2026-11-28

Fixes for 0.13.0: the picture past 100% is smooth again, a Monochrome
look leaves no color behind, ratings in another program's XMP are
read, and machines with no GPU hold far less memory. Hasselblad
X2D 100C raws open.

### Develop

- Past 100% the picture is smooth again, as in 0.12. **Show actual
  pixels at 200% and above**, in Settings, draws them as blocks at
  200%, 300%, and 400%
  (issue 180, [§765](https://github.com/jessolmstead/greycard/blob/master/docs/notes/765-past-one-to-one-smooth-again.md)).
- The camera's picture standing in while a raw develops is no longer
  enlarged past its own pixels, where it showed as blocks at 100%
  ([§765](https://github.com/jessolmstead/greycard/blob/master/docs/notes/765-past-one-to-one-smooth-again.md)).
- Hasselblad X2D 100C raws (`.3fr`) are listed and opened. A camera
  JPEG rated alone in 0.13.0 becomes its raw's companion, its rating
  kept on the JPEG and shown with **JPEGs apart** (issue 222).

### Fixes

- With English first among the system's languages and another after
  it, the window follows the system in English, not the other language
  (issue 226).
- With no usable GPU, the AI features hold far less memory: an export
  batch rests at 1.7 GB between frames where it held 13 GB
  ([§761](https://github.com/jessolmstead/greycard/blob/master/docs/notes/761-an-export-batch-timed-and-the-cpu-arena.md)).
- An AI mask whose run failed, for memory or for being asked too
  soon, is tried again when the picture is next developed; it had
  stayed empty under its sliders until the frame was opened again.
- Zooming in while a Clarity, Dehaze, or Detail move finishes no
  longer leaves the rest of the picture unsharpened for a moment.
- A Monochrome camera match, or any black-and-white look, no longer
  leaves a strongly saturated color in the picture; frames with a
  look have their thumbnails made again once (issue 232,
  [§766](https://github.com/jessolmstead/greycard/blob/master/docs/notes/766-a-grey-look-past-its-cube.md)).
- A raw's `IMG.xmp` is read and written again when another program's
  sidecar shares its name (`.on1`, `.pp3`, `.dop`); such frames take
  the XMP's rating on the next pass, over one given in 0.13.0
  (issue 229).
- A History row's preview no longer stays up, holding every slider
  still, after another frame is opened from the keyboard.

## 0.13.0, 2026-11-27

The learned denoiser on Fujifilm X-Trans, Pentax raws, Grain and Output
sharpen in a mask, better focus stacks, draft translations in ten more
languages, performance improvements, and many tester fixes. Sidecars
from this build are refused by 0.12.x.

### The window

- Lambda, a fourth theme: Charcoal's greys with an orange accent, from
  Monocard's styling. Thanks to @sbusso (PR 213,
  [§750](https://github.com/jessolmstead/greycard/blob/master/docs/notes/750-lambda-a-fourth-theme.md)).
- Redo keybinding can be changed in Settings > Keys: both default key
  combos work until you set one, then only yours does (discussion 204,
  [§749](https://github.com/jessolmstead/greycard/blob/master/docs/notes/749-a-key-moved-beats-a-key-by-default.md)).
- A key you set for an action now wins over another action's default
  key, where the order of the list used to decide.
- Defringe's Purple and Green read as group headings, set apart from the
  sliders under them (discussion 59).
- Japanese, Chinese, and Korean text is drawn in its own region's
  typeface where the system has one; Linux needs a CJK font installed
  ([§727](https://github.com/jessolmstead/greycard/blob/master/docs/notes/727-cjk-text-in-its-region-s-typeface.md)).
- Each white balance preset has an icon beside it in the menu: sun,
  cloud, shade, bulb, tube, and flash.
- ART's `.arp` profiles beside a raw are offered and imported as
  RawTherapee's `.pp3` are; with both, the `.arp` is read and the `.pp3`
  named.
- Draft translations in German, Spanish, Italian, Dutch, Polish,
  Brazilian Portuguese, Japanese, Korean, and Simplified and Traditional
  Chinese; corrections are welcome
  ([how to send one](https://github.com/jessolmstead/greycard/blob/master/docs/translating.md)).
- A screen reader can open a frame from the grid or the strip, hears a
  held-out filter chip as excluded, and hears each label once.
- A screen reader can press a switch, a section's switch, a mask's row
  and its shapes' invert, a folder's fold, and a profile or look row.
- A screen reader now hears a name for every choice row, field, list
  row, swatch, and section header in the panels and sheets.
- The alignment grid also shows while the Vertical and Horizontal
  perspective sliders move, as it does for Angle (issue 176).
- Panels scroll smoothly with the wheel and to a focused control, on
  Slint 1.19, no longer a fork
  ([§715](https://github.com/jessolmstead/greycard/blob/master/docs/notes/715-slint-1-19-and-both-forks-gone.md)).
- Past 100% each picture pixel shows as a crisp block, the pixel an
  export would write, no longer smoothed into its neighbors (issue 180).
- Tab walks every check and choice in the sync, match, export, and
  settings sheets, with a visible ring, and the arrow keys change a
  choice.

### Develop

- Pentax `.PEF` raws open in the editor, the library, and the import,
  each paired with its camera JPEG (issue 197).
- An HDR merge or panorama is sharpened in its shadows as its frames
  are; such files look a little crisper, and their thumbnails are remade
  once
  ([§741](https://github.com/jessolmstead/greycard/blob/master/docs/notes/741-the-sharpen-on-a-merge-at-its-reference-frames-levels.md)).
- A Clarity, Dehaze, or Detail move on a big frame shows sooner: what
  the window shows is sharpened first, the rest after
  ([§745](https://github.com/jessolmstead/greycard/blob/master/docs/notes/745-the-sharpen-of-what-is-seen-first.md)).
- After Esc hides a Linear or Radial shape's handles, a drag over the
  shape pans; its row brings them back (discussion 178,
  [§748](https://github.com/jessolmstead/greycard/blob/master/docs/notes/748-a-shape-esc-put-down-is-out-of-hand.md)).
- Export has a grey space, Gray Gamma 2.2: one channel under a grey
  profile, with toning and grain's color dropped. Thanks to @sbusso (PR
  216,
  [§751](https://github.com/jessolmstead/greycard/blob/master/docs/notes/751-greyscale-export.md)).
- A mask has Grain: its Amount adds to or takes from the picture's under
  the mask, in one grain pattern
  ([§752](https://github.com/jessolmstead/greycard/blob/master/docs/notes/752-grain-in-a-mask.md)).
- A focus stack develops each frame as the editor does, chromatic
  aberration corrected: finer texture, no color fringes, about 1.8 times
  the time
  ([§739](https://github.com/jessolmstead/greycard/blob/master/docs/notes/739-the-focus-stack-on-the-full-develop.md)).
- A focus stack of eight frames or more keeps faint, fine texture that
  it used to average away
  ([§740](https://github.com/jessolmstead/greycard/blob/master/docs/notes/740-the-stacks-coarse-word-on-faint-texture.md)).
- A focus stack keeps its reconstructed highlights, and saturated reds
  and blues, as an HDR merge does
  ([§743](https://github.com/jessolmstead/greycard/blob/master/docs/notes/743-the-focus-stacks-highlights-under-headroom.md)).
- A monochrome DNG's listed bad pixels are repaired; every DNG's edited
  pictures, masks, and fills are made again once. Thanks to @sbusso
  (PR 214,
  [§744](https://github.com/jessolmstead/greycard/blob/master/docs/notes/744-a-monochrome-dngs-bad-pixels.md)).
- A focus stack of many frames is aligned better toward its corners; a
  frame takes about a third of a second longer
  ([§746](https://github.com/jessolmstead/greycard/blob/master/docs/notes/746-the-stacks-placing-blind-to-blur.md)).
- A focus stack no longer rings a blown highlight with contours and a
  dark halo
  ([§747](https://github.com/jessolmstead/greycard/blob/master/docs/notes/747-a-blown-speculars-spill-held-down.md)).
- A focus stack can be made again with its frames denoised, from the
  Noise section or `greycard merge again --denoise`, and its file
  carries a noise profile.
- Every edit's saturated and bright colors now reach the export's limits
  at their hue, where they were clipped per channel
  ([§735](https://github.com/jessolmstead/greycard/blob/master/docs/notes/735-the-gamut-op-at-the-output.md)).
- Existing edits look different where colors are saturated or very
  bright, and every edited frame's kept pictures are made again, once.
- AgX pictures render as before, look tables and Output sharpen
  included, unless a profile's tone curve replaces AgX.
- The learned denoiser works on Fujifilm X-Trans raws, in the same three
  tiers; each tier's X-Trans network is a separate download
  ([§731](https://github.com/jessolmstead/greycard/blob/master/docs/notes/731-the-learned-denoiser-on-x-trans.md)).
- A mask's Output sharpen reaches +200 and has its own Radius and
  Threshold, for soft subjects
  ([§736](https://github.com/jessolmstead/greycard/blob/master/docs/notes/736-a-masks-output-sharpen-with-its-own-radius-and-threshold.md)).
- A mask's Detail has an Output sharpen, −100 to +200: it takes the
  picture's sharpening away under the mask or adds its own (issue 135,
  [§730](https://github.com/jessolmstead/greycard/blob/master/docs/notes/730-output-sharpen-in-a-mask-and-its-radius.md)).
- Output sharpen's Radius is in pixels of the picture made, so an export
  made smaller is sharpened as the full frame is.
- An export made smaller skips the export menu's Sharpen for a frame whose
  edit has an Output sharpen, and the sheet says so.
- A large generative fill the card cannot hold at 1024 runs at 512 as
  the last resort, where it was refused
  ([§726](https://github.com/jessolmstead/greycard/blob/master/docs/notes/726-a-large-fill-at-512-as-the-last-resort.md),
  issue 142).
- Lens profiles (`.lcp`) are read from the profile folder's subfolders,
  so Adobe's maker folders can be copied or linked in whole
  ([§725](https://github.com/jessolmstead/greycard/blob/master/docs/notes/725-lens-profiles-from-subfolders.md)).
- The crop has a choice of guides (golden ratio, golden spiral,
  diagonals, triangles); O steps through them and Shift+O, now taken,
  turns one.
- Light's sliders sit in two groups, a hairline between Shadows and
  Whites.
- The line under Lens names its profile's source, lensfun or an Adobe
  profile, and a switch greyed for lack of data says why on hover (issue
  189).
- The Vignette has a Style: Overlay darkens the picture as shown, so a
  bright corner darkens too; Natural is the falloff as before
  (discussion 170,
  [§721](https://github.com/jessolmstead/greycard/blob/master/docs/notes/721-a-vignette-on-the-picture-as-shown.md)).
- A linear gradient eases out of both ends, so its boundary no longer
  shows as a line on a smooth sky; existing ones render slightly softer
  (issue 182,
  [§718](https://github.com/jessolmstead/greycard/blob/master/docs/notes/718-a-linear-gradient-eases-out-of-both-ends.md)).
- Canon Rebel T8i (850D) raws at ISO 200 keep the light above Canon's
  white level too, about an eighth of a stop
  ([§716](https://github.com/jessolmstead/greycard/blob/master/docs/notes/716-light-between-canons-white-and-its-clip.md)).
- Canon R6 II and R5 II raws keep the light between Canon's white level
  and the sensor's clip, up to 0.17 stops more highlight
  ([§716](https://github.com/jessolmstead/greycard/blob/master/docs/notes/716-light-between-canons-white-and-its-clip.md)).

### Sidecars

- Sidecars are written smaller, leaving out every setting at its
  default: about a quarter the size with a long history
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).
- A sidecar from a newer greycard opens read-only and says so; nothing
  in this version writes over it
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).
- Sidecars are schema 10: 0.12 and older can't read one that 0.13 has
  saved with an edit or exported, and write nothing over it
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).
- 0.12 still reads and re-saves a sidecar holding only a rating, flag,
  label, or turn, and refuses one holding more that it would lose
  ([§742](https://github.com/jessolmstead/greycard/blob/master/docs/notes/742-a-stateless-sidecar-0-12-refuses.md)).
- The library index is newer too: 0.12 can't use one that 0.13 has
  opened, and leaves it alone (issue 199).
- A frame only rated, flagged, or turned no longer counts as edited, and
  its sidecar holds no edit
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).
- A frame whose masks were placed under another turn opens read-only
  while its raw can't be reached to measure it
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).

### Install

- A build from source says how many commits it is past the release, as
  `0.12.0+135 (8bab17c)` (issue 199).

### Fixes

- greycard draws nothing while minimized, which on Windows had filled
  memory until the GPU device was lost (issue 195).
- A restart after a lost GPU device waits for the old run to end before
  it takes the card.
- A DNG written by CHDK develops through its color matrices again, so a
  PowerShot's frame is no longer faded (issue 201).
- A keyword or caption holding a carriage return now reads back
  unchanged from the XMP greycard writes.
- Pentax bodies lensfun files under Ricoh, such as the K-1 and K-3 III,
  now find their lens profiles (issue 197,
  [§737](https://github.com/jessolmstead/greycard/blob/master/docs/notes/737-pentax-lenses-found-and-the-lens-in-an-export.md)).
- A Pentax DNG's lens is read from its maker note, so its correction
  applies automatically (issue 197,
  [§737](https://github.com/jessolmstead/greycard/blob/master/docs/notes/737-pentax-lenses-found-and-the-lens-in-an-export.md)).
- An export names the lens found or picked as LensModel when the source
  file names none (issue 197,
  [§737](https://github.com/jessolmstead/greycard/blob/master/docs/notes/737-pentax-lenses-found-and-the-lens-in-an-export.md)).
- A Landscape mask no longer crashes the editor on a Mac: its menu opens
  a turn after the answer, not inside it (issue 186).
- An archive join of a frame turned on one computer no longer lands its
  crop and masks a quarter turn off
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).
- Swap with original on one computer no longer mixes up the two copies'
  versions at the next archive join
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).
- An orientation taken from an XMP beside the raw turns the masks and
  retouch with the crop, as soon as the frame can be measured
  ([§734](https://github.com/jessolmstead/greycard/blob/master/docs/notes/734-schema-10-as-built.md)).
- A frame with fills and an AI mask opens with the mask on its first
  picture, where it showed without it for a moment and then with.
- The grid's filter bar shows its Kind, Style, Day, and Keyword chips
  again: the ISO and Focal ranges had pushed that row out of sight
  (discussion 59).
- A frame's edited thumbnail and preview are kept when a mask's picture
  or a Fill's round runs just ahead of its develop.
- A Fill over a large, strongly colored object removes it; kept fills
  are made again once
  ([§729](https://github.com/jessolmstead/greycard/blob/master/docs/notes/729-a-large-object-removed-and-the-crop-in-a-fill.md)).
- A Fill no longer brings back an object that runs on past the crop's
  edge.
- An export made smaller keeps highlights past white, and a mask's
  Sharpen, Texture, Clarity, and Structure act in it as at full size
  ([§728](https://github.com/jessolmstead/greycard/blob/master/docs/notes/728-our-own-resize-for-smaller-exports.md)).
- Output Sharpen no longer cuts a dark halo beside a blown highlight in
  an export made smaller.
- The left pane holds still while a root's frame count climbs or a pass
  finds folders, and the culling filter's chips keep their scroll.
- Dragging the Level tool's ruler no longer lays a grid over the
  picture; the grid still shows while the Angle slider moves.
- The import sheet's preset picker says "None" in the window's language,
  and a preset named None is that preset.
- The export sheet's labels are whole in every language: the label
  column is as wide as its longest label.
- No preset and no look read "None" in the window's language in the
  export sheet's and the Look section's pickers.
- The filter bar's flag chips say their names in the window's language.
- An export whose edit names a camera profile that is missing or
  unreadable says so in its report, and the headless export exits 2.
- `mm<=35` typed in the filter bar filters by focal length, where it was
  searched for as a word.
- A mask's Shadows or Highlights stacked on the picture's past the
  slider's limit no longer folds the tones; the sum is held at the
  limit.
- The curve's backdrop no longer shows another mask's histogram, or the
  Original's, behind the edit's curve.
- Edit in another program honors the export sheet's Metadata choice; its
  TIFF carried everything even under None.
- Report a problem fills in the CPU, as it fills in the system and the
  graphics card.
- A model run refused for memory says so when the card is too small for
  it, where it blamed another program (issue 142).
- A DNG whose color matrix names no illuminant, as a film scanner's may,
  develops where it was refused (issue 191).
- A folder of raws moved by hand carries its sidecars faster: the old
  folder is listed once, not once a frame.
- A lens the database lacks no longer takes the profile of another
  line's lens of its name, a Summilux-TL's for a Summilux-M
  ([§723](https://github.com/jessolmstead/greycard/blob/master/docs/notes/723-a-lens-match-that-knows-its-line.md)).
- A Sigma or Tamron lens is told from its later version by its model
  code, where a 24-70 DG DN took the Mark II's profile.
- Both perspective sliders near their ends no longer make a frame
  millions of pixels wide, in the crop view or from a stored crop.
- Turn left and Turn right keep the point you are zoomed in on, where
  the view jumped to the frame's middle.
- A save no longer writes over another window's or machine's edit: the
  other copy is kept beside the frame
  ([§722](https://github.com/jessolmstead/greycard/blob/master/docs/notes/722-a-save-that-looks-before-it-writes.md)).
- In the export queue's grid, a frame whose export failed no longer
  wears the exported mark while its set runs.
- An export of a crop dragged far out on a steep keystone, past 200
  megapixels, fails with its reason instead of running out of memory.
- A TIFF or JPEG in Rec.2020, Adobe RGB, or Display P3 shows its true
  colors in the grid, the filmstrip, and the culling loupe (issue 209).
- With one section open at a time, a new mask no longer leaves MASK and
  LIGHT open together (issue 211).
- Add to collection no longer crashes with hundreds of collections: the
  menu names the ten used last, and **All collections...** opens a list
  to search (issue 203). Thanks to @mysticfalconvt (PR 206,
  [§738](https://github.com/jessolmstead/greycard/blob/master/docs/notes/738-bound-the-add-to-collection-menu.md))!
- No other menu fed by a list can grow past the window and crash: Edit
  in, the archives, a preset's Move to group, and recent folders.
- A lens no longer takes the profile of another line from its maker,
  such as an EF's for an EF-S; the picture opens uncorrected until a
  lens is picked (issue 197).
- Edit in and the archive menus, when too long for the window, end with
  All apps... or All archives..., a list to search.
- A library index from a newer greycard is left untouched, and the
  notice gives the reason first and stays through a folder opened (issue
  199).
- Back up and Bring back work over a slow link to a network archive,
  where they stopped after one frame with a timeout
  ([§754](https://github.com/jessolmstead/greycard/blob/master/docs/notes/754-archive-copies-over-a-slow-link.md)).
- On a Mac or an integrated GPU, big frames use less memory: kept
  neighbors are sized to what is free, and a prefetch waits for room
  ([§755](https://github.com/jessolmstead/greycard/blob/master/docs/notes/755-the-shelf-sized-to-the-machine-and-the-frame.md),
  [§753](https://github.com/jessolmstead/greycard/blob/master/docs/notes/753-the-settle-out-of-the-windows-way.md)).
- A DNG with a linearization table, such as some DxO PureRAW files, no
  longer develops six stops dark and magenta.
- A camera DNG that lists a tiny thumbnail first, a Leica M11's, shows
  its full preview in the grid, the loupe, and the camera match.
- Zoomed in, the view stays on the same spot while Angle, the level,
  perspective, the aspect, a turn, or a flip changes; a turn keeps it in
  Cull too.
- On a short window the Masks tab's list gives up rows sooner, so a
  mask's sliders keep at least 214 px of room (issue 157).
- A graphics card that the learned denoiser crashes rests its tiers,
  with Try again to bring them back, and greycard no longer quits
  (discussion 168,
  [§712](https://github.com/jessolmstead/greycard/blob/master/docs/notes/712-a-learned-denoiser-that-loses-the-card-rests-there.md)).
- A save that fails, on a full or read-only disk, is said: a lasting
  note counts the unsaved edits, and a click, leaving the folder, or
  quitting tries again.
- A lens switch is greyed when the profile has no data of its kind, as
  Vignetting is for many database lenses, and keeps its setting (issue
  182).
- A frame chosen in Cull's grid or on the lightbox's sheet is where the
  next run starts, as one the loupe showed already was.
- The filmstrip's and the panels' edge arrows hold still while a crop
  handle is dragged past them, no longer flashing from side to side.
- An XMP beside a raw larger than 64 MB is passed over on open and by
  the index, no longer read whole into memory.
- A camera picture smaller than its raw, as in our merged panoramas, no
  longer stands in small while the frame develops.
- On Windows, greycard no longer crashes a moment after its window
  closes once an AI model has run (discussion 168,
  [§714](https://github.com/jessolmstead/greycard/blob/master/docs/notes/714-windows-ends-without-teardown-once-a-model-is-loaded.md)).
- On Windows, a graphics backend that keeps failing at start is given up
  after three starts in a row, and the other is tried
  ([§713](https://github.com/jessolmstead/greycard/blob/master/docs/notes/713-the-gpu-marker-gives-up-and-is-written-whole.md)).

### For developers

- The German glossary for translators keeps English words German
  photographers use, like Preset. Thanks to @AndreBauerMT (PR 210)!

## 0.12.0, 2026-11-17

A much-requested Windows installer, French as the first translation, Whites that
better recover blown highlights, UI polish and improvements, Midtones control, output
sharpening, white balance presets, and many tester fixes.
Sidecars from this build are refused by 0.11.x.

### Develop

- Improvements to highlight recovery with the Whites slider (issue 132,
  [§711](https://github.com/jessolmstead/greycard/blob/master/docs/notes/711-whites-down-reaches-over-white.md)).
- Each section's header has a reset arrow that puts that section back
  to its defaults with one click
  (discussion 59,
  [§710](https://github.com/jessolmstead/greycard/blob/master/docs/notes/710-a-reset-on-each-sections-header.md)).
- Lightroom's older `.lrtemplate` presets import as its `.xmp` ones do
  ([§705](https://github.com/jessolmstead/greycard/blob/master/docs/notes/705-lightrooms-lrtemplate-presets.md)).
- "Fit this camera's look" reads Olympus and OM System raws, taking an
  ORF's Picture Mode as its style. Thanks to @variance who shot the
  five modes (issue 139,
  [§656](https://github.com/jessolmstead/greycard/blob/master/docs/notes/656-olympus-and-om-system-styles.md)).
- The profiled denoise's Strength goes down to 0.1, for a lighter
  touch than the old minimum of 0.5
- By popular demand: Midtones, a slider in Light and a mask's Light, lifts or sinks the
  middle tones and leaves the blacks and brightest tones in place
  ([§644](https://github.com/jessolmstead/greycard/blob/master/docs/notes/644-midtones.md),
  [§661](https://github.com/jessolmstead/greycard/blob/master/docs/notes/661-midtones-lower-and-narrower.md)).
- A DCP camera profile now applies its look table, so Adobe's profiles
  differ and greens no longer come out olive (issue 129,
  [§639](https://github.com/jessolmstead/greycard/blob/master/docs/notes/639-a-dcps-look-table.md)).
- White balance presets for raw files, on the arrow beside Auto:
  Daylight, Cloudy, Shade, Tungsten, Fluorescent, and Flash (issue 128,
  [§636](https://github.com/jessolmstead/greycard/blob/master/docs/notes/636-white-balance-presets.md)).
- Switching As shot off gives back the white balance it replaced
  (discussion 59,
  [§634](https://github.com/jessolmstead/greycard/blob/master/docs/notes/634-as-shot-off-gives-back-the-white-it-replaced.md)).
- Ctrl+Z takes back a rating, flag, or label in Develop and the
  library, and Ctrl+Shift+Z makes it again (issue 115,
  [§627](https://github.com/jessolmstead/greycard/blob/master/docs/notes/627-undo-takes-back-a-mark-out-of-cull.md),
  [§631](https://github.com/jessolmstead/greycard/blob/master/docs/notes/631-develops-undo-stays-on-the-open-frame.md)).
- A middle click on a frame in the filmstrip or the grid syncs its
  edit onto the other selected frames (issue 56,
  [§626](https://github.com/jessolmstead/greycard/blob/master/docs/notes/626-a-middle-click-on-a-frame-syncs-from-it.md)).
- A mask has an Opacity slider, under Refine edge, that pulls its
  whole look back (issue 141,
  [§659](https://github.com/jessolmstead/greycard/blob/master/docs/notes/659-a-masks-opacity.md)).
- The camera profile folder is read with its subfolders, and Show all
  cameras offers other cameras' profiles (issue 135,
  [§662](https://github.com/jessolmstead/greycard/blob/master/docs/notes/662-profile-subfolders-and-show-all-cameras.md)).
- OUTPUT SHARPEN, a section after Sharpen, sharpens the finished
  picture with Amount, Radius, and Threshold (issue 135,
  [§663](https://github.com/jessolmstead/greycard/blob/master/docs/notes/663-output-sharpen.md)).
- Fill strokes wait for Enter or the new Generate button, and several
  make one fill. A 0.12.0 sidecar does not open in 0.11.0 (discussion
  59,
  [§678](https://github.com/jessolmstead/greycard/blob/master/docs/notes/678-fill-waits-for-generate.md)).
- The histogram behind a tone curve shows what that curve takes in, and
  holds still while a point is dragged. Thanks to @eusouocristian!
  (PR 150,
  [§679](https://github.com/jessolmstead/greycard/blob/master/docs/notes/679-the-curve-editors-histogram-is-what-the-curve-takes-in.md)).
- Profile tone curve, a switch under the CAMERA PROFILE list, renders
  with the profile's own tone curve (issue 135,
  [§680](https://github.com/jessolmstead/greycard/blob/master/docs/notes/680-a-profiles-own-tone-curve-behind-a-switch.md)).
- An Olympus or OM System raw opens at the aspect chosen in the camera,
  with the whole sensor still there to crop (issue 145,
  [§681](https://github.com/jessolmstead/greycard/blob/master/docs/notes/681-a-frame-opens-at-the-cameras-aspect.md)).
- On the grading wheels and the Tint ring, Shift and Ctrl keep the hue
  or the strength whenever held during the drag
  ([§682](https://github.com/jessolmstead/greycard/blob/master/docs/notes/682-wheel-holds-that-follow-the-keys-and-their-guide.md)).

### Library

- **Space** and **Z** zoom to where the camera focused, on Canon,
  Nikon, Sony, Fujifilm, Panasonic, and Olympus and OM System raws
  ([§688](https://github.com/jessolmstead/greycard/blob/master/docs/notes/688-the-cameras-focus-point.md),
  [§692](https://github.com/jessolmstead/greycard/blob/master/docs/notes/692-the-focus-point-from-five-more-makers.md)).
- ISO and focal length filter by a range with two handles, in the
  Cull panel and the grid's header, in place of a chip for every value
  ([§695](https://github.com/jessolmstead/greycard/blob/master/docs/notes/695-iso-and-focal-length-as-ranges.md)).
- Improved readability of selected frames in the filmstrip
  ([§687](https://github.com/jessolmstead/greycard/blob/master/docs/notes/687-a-set-that-shows-in-the-strip.md)).
- In Cull, the mouse's back and forward buttons step to the previous
  and next frame
  ([§685](https://github.com/jessolmstead/greycard/blob/master/docs/notes/685-back-and-forward-step-culls-frames.md)).
- An Olympus or OM System High Res Shot's `.ORI` is a raw like any
  other, with its own `NAME.ORI.xmp` (issue 139,
  [§671](https://github.com/jessolmstead/greycard/blob/master/docs/notes/671-olympus-ori-files-and-gradation-auto.md)).
- The Cull panel's Stars, Flag, and Label filters take one row each.
  Thanks to @Joulss (PR 137,
  [§655](https://github.com/jessolmstead/greycard/blob/master/docs/notes/655-the-cull-panels-filters-a-row-each.md)).
- Alt+← and Alt+→ go back and forward through the folders visited in
  the grid, rebindable under Settings, Keys (discussion 59,
  [§624](https://github.com/jessolmstead/greycard/blob/master/docs/notes/624-alt-arrows-go-back-and-forward.md)).

### The window

- Margins and gaps are evened across the panels, and paired choices such
  as Parametric and Point are equal in width.
  Thanks to @Joulss (PR 163, [§703](https://github.com/jessolmstead/greycard/blob/master/docs/notes/703-spacing-evened-across-the-panels.md))!
- Drag a section's title to reorder a pane, and **Reset section order**
  in Settings, Interface puts it back. Thanks to @Joulss (PR 156,
  [§689](https://github.com/jessolmstead/greycard/blob/master/docs/notes/689-sections-keep-the-order-they-are-dragged-into.md)).
- The left pane's sections sit in boxes like the right panel's, and
  the Export queue is a header you can drag like the rest (discussion 59,
  [§699](https://github.com/jessolmstead/greycard/blob/master/docs/notes/699-the-left-panes-sections-boxed-as-the-rights.md)).
- The Navigator stays in sight however far the left pane's lists
  scroll. Thanks to @Joulss (PR 138,
  [§669](https://github.com/jessolmstead/greycard/blob/master/docs/notes/669-the-left-pane-navigator-pinned-lists-unframed.md)).
- Quit in full screen and greycard starts in full screen
  ([§649](https://github.com/jessolmstead/greycard/blob/master/docs/notes/649-the-window-opens-full-screen-as-it-was-closed.md)).
- A switch sits right beside its label, and only the label and the
  switch flip it
  ([§642](https://github.com/jessolmstead/greycard/blob/master/docs/notes/642-a-switch-beside-its-label.md)).
- greycard speaks French, chosen under Settings, Interface, Language or
  followed from the system (issue 75,
  [§641](https://github.com/jessolmstead/greycard/blob/master/docs/notes/641-french-translation.md)).
  Thanks to @Joulss for completing it (PR 173). More languages translations
  are welcome!
  ([how to add one](https://github.com/jessolmstead/greycard/blob/master/docs/translating.md)).
- Cleaned up the status messages on the bottom left of the viewport
  (discussion 117,
  [§629](https://github.com/jessolmstead/greycard/blob/master/docs/notes/629-the-develop-summary-leaves-the-window.md)).
- The window opens as it was closed: its size, whether it was
  maximized, and, except on Wayland, its place (issue 114,
  [§623](https://github.com/jessolmstead/greycard/blob/master/docs/notes/623-the-window-opens-as-it-was-closed.md)).
- Language offers English, so a translated system can switch back to
  the source wording.
  Thanks to @Joulss (PR 126, [§637](https://github.com/jessolmstead/greycard/blob/master/docs/notes/637-english-in-the-language-picker.md))!
- The right panel's sections sit in raised boxes, and Crop, Rotate, and
  Perspective group their tools. Thanks to @Joulss (PR 136,
  [§670](https://github.com/jessolmstead/greycard/blob/master/docs/notes/670-the-right-panels-sections-and-tools.md)).
- Widening the right panel gives long slider labels room first, and
  the panel starts slightly wider, at 334 px
  ([§672](https://github.com/jessolmstead/greycard/blob/master/docs/notes/672-the-panels-label-column-grows-with-the-panel.md),
  [§675](https://github.com/jessolmstead/greycard/blob/master/docs/notes/675-the-develop-panel-starts-at-334-px.md)).
- The lightbox has a bar with a close button, the frame count, and a
  tile size slider, and the grid a slider too
  ([§676](https://github.com/jessolmstead/greycard/blob/master/docs/notes/676-the-lightboxs-bar-the-tile-size-slider-and-the-canvas-surround.md)).
- A screen reader names the panel's toggles, buttons, and section
  switches, and their state
  ([§673](https://github.com/jessolmstead/greycard/blob/master/docs/notes/673-white-balance-rests-on-a-monochrome-frame.md)).

### Export

- Every export can carry an author and a copyright, set under Settings,
  Editing, or `greycard export --author --copyright` (issue 106,
  [§652](https://github.com/jessolmstead/greycard/blob/master/docs/notes/652-an-author-and-a-copyright-in-every-export.md),
  [§658](https://github.com/jessolmstead/greycard/blob/master/docs/notes/658-author-and-copyright-in-the-window.md)).
- WebP joins JPEG, PNG, and TIFF as a lossless export format, smaller
  than a PNG (issue 121,
  [§632](https://github.com/jessolmstead/greycard/blob/master/docs/notes/632-lossless-webp-export.md)).

### Windows

- Windows has an installer that needs no administrator,
  `greycard-<version>-x86_64-windows-setup.exe` (and `-aarch64-`),
  beside the zip
  ([§619](https://github.com/jessolmstead/greycard/blob/master/docs/notes/619-a-windows-installer.md),
  [§684](https://github.com/jessolmstead/greycard/blob/master/docs/notes/684-a-setup-that-starts-no-shell.md)).

### Packages

- Every package carries THIRD-PARTY-NOTICES beside LICENSE, for the
  libraries, artwork, ported code, and crates greycard is built from
  ([§660](https://github.com/jessolmstead/greycard/blob/master/docs/notes/660-third-party-notices-in-every-package.md)).
- A build from source shows its commit after the version, in the log,
  `--version`, Settings, and a problem report
  (issue 199, [§700](https://github.com/jessolmstead/greycard/blob/master/docs/notes/700-the-builds-commit-in-its-version.md)).
- Each release carries a SHA256SUMS file: check downloads with
  `sha256sum -c SHA256SUMS --ignore-missing`, or `shasum -a 256 -c` on
  a Mac
  ([§657](https://github.com/jessolmstead/greycard/blob/master/docs/notes/657-read-only-workflow-tokens-and-sha256sums.md)).

### Fixes

- A focus stack's memory no longer grows with its frames: a hundred
  24-megapixel frames merge in about 2.4 GB (issue 134)
  ([§709](https://github.com/jessolmstead/greycard/blob/master/docs/notes/709-a-focus-stack-read-in-passes.md)).
- Opening a frame no longer walks the whole camera-profile folder, which
  held the window for most of a second with thousands of profiles
  ([§708](https://github.com/jessolmstead/greycard/blob/master/docs/notes/708-the-profile-listing-held-between-opens.md)).
- Stepping through frames that already have edits is quicker: the next ones
  are developed ahead, as unedited ones were
  ([§707](https://github.com/jessolmstead/greycard/blob/master/docs/notes/707-edited-neighbors-read-first-for-the-prefetch.md)).
- A double-click on a mask's Temperature or Tint puts that slider back to
  the picture's value, and no longer switches the mask's white balance off.
- Going back to a frame under a camera profile is quick again: its base
  was made anew at every return
  ([§706](https://github.com/jessolmstead/greycard/blob/master/docs/notes/706-the-shelf-under-a-camera-profile.md)).
- In the compare view the wheel zooms about what is under the pointer, in
  the frame it is over.
- The frame open in Cull is remembered for the next run, as the one open in
  Develop is.
- An old-process Lightroom preset no longer imports its default Contrast as
  +25, and names the older sliders it cannot carry
  ([§705](https://github.com/jessolmstead/greycard/blob/master/docs/notes/705-lightrooms-lrtemplate-presets.md)).
- A Lightroom sidecar that carries nothing greycard uses no longer leaves an
  empty `.gcd` beside the raw at every open
  ([§705](https://github.com/jessolmstead/greycard/blob/master/docs/notes/705-lightrooms-lrtemplate-presets.md)).
- On Windows, a start killed by a graphics driver while the window is set
  up sends the next start through Direct3D 12, where an Intel driver had
  been missed
  ([§704](https://github.com/jessolmstead/greycard/blob/master/docs/notes/704-the-gpu-marker-held-to-the-renderers-setup.md)).
- A followed archive copy renamed outside greycard keeps its follow, so
  its edits still come back
  ([§701](https://github.com/jessolmstead/greycard/blob/master/docs/notes/701-the-hand-kept-lists-the-compiler-keeps.md)).
- DNGs from monochrome sensors (Leica Monochrom bodies, the Ricoh GR IV
  Monochrome) open and develop to a neutral grey
  (issue 146, [§668](https://github.com/jessolmstead/greycard/blob/master/docs/notes/668-monochrome-sensors-open.md),
  [§673](https://github.com/jessolmstead/greycard/blob/master/docs/notes/673-white-balance-rests-on-a-monochrome-frame.md)).
- A sidecar with brush masks is about a quarter the size
  ([§667](https://github.com/jessolmstead/greycard/blob/master/docs/notes/667-a-sidecars-numbers-on-one-line.md)).
- A crop opened at a ratio with the Crop button and closed with Done
  exports as it shows (issue 145,
  [§666](https://github.com/jessolmstead/greycard/blob/master/docs/notes/666-a-ratio-over-no-crop-is-a-crop.md)).
- A camera look fitted on a monochrome style is grey for every color
  once fitted again (issue 144,
  [§665](https://github.com/jessolmstead/greycard/blob/master/docs/notes/665-a-monochrome-style-fits-as-a-grey.md)).
- Tab stays inside an open sheet, and Escape closes the import and
  Lightroom sheets from their text fields
  ([§664](https://github.com/jessolmstead/greycard/blob/master/docs/notes/664-a-sheet-holds-the-focus.md)).
- Opening a mask's Light, or Metadata while culling, no longer leaves
  a second section open on Develop
  ([§654](https://github.com/jessolmstead/greycard/blob/master/docs/notes/654-one-section-open-over-a-fold-two-tabs-share.md)).
- After a pick from a mask's People or Landscape menu the keys work at
  once
  ([§648](https://github.com/jessolmstead/greycard/blob/master/docs/notes/648-the-masks-menus-hand-the-keys-back.md)).
- Each model is fetched from a fixed commit, so a release always asks
  for the same file
  ([§647](https://github.com/jessolmstead/greycard/blob/master/docs/notes/647-model-urls-pinned-to-commits.md)).
- The learned denoiser runs on a 4 GB card
  ([§646](https://github.com/jessolmstead/greycard/blob/master/docs/notes/646-the-denoiser-and-the-removal-on-a-small-card.md)).
- A card too small for the Fast and Best removals greys them and says
  so, and a new Fill there is Patch
  ([§646](https://github.com/jessolmstead/greycard/blob/master/docs/notes/646-the-denoiser-and-the-removal-on-a-small-card.md)).
- A frame moved while open is no longer listed again at its old place
  ([§645](https://github.com/jessolmstead/greycard/blob/master/docs/notes/645-a-moved-frames-old-path-leaves-the-list.md)).
- In culling, setting a control back to its default on a frame not last
  opened now takes
  ([§644](https://github.com/jessolmstead/greycard/blob/master/docs/notes/644-midtones.md)).
- Texture and Clarity no longer switch off the sharpening's noise
  protection, which had sharpened a high-ISO frame's grain
  ([§643](https://github.com/jessolmstead/greycard/blob/master/docs/notes/643-the-sharpen-reads-flat-before-texture.md)).
- A frame whose `.gcd` greycard cannot read is left alone, no longer
  opened blank and saved over
  ([§640](https://github.com/jessolmstead/greycard/blob/master/docs/notes/640-a-sidecar-that-will-not-read-is-held.md)).
- The thumbnail marks sit centered in their badges, with more room
  between them at small sizes.
  Thanks to @Joulss (PR 112, [§638](https://github.com/jessolmstead/greycard/blob/master/docs/notes/638-thumbnail-marks-centered-in-their-badges.md))!
- A save made in the other editor after Edit in shows in greycard a
  second or two later (issue 119,
  [§635](https://github.com/jessolmstead/greycard/blob/master/docs/notes/635-edit-in-a-save-over-the-file-shows.md)).
- A slider moved just after a frame is opened no longer leaves the
  frame before it on screen
  ([§635](https://github.com/jessolmstead/greycard/blob/master/docs/notes/635-edit-in-a-save-over-the-file-shows.md)).
- Tab brings back the panes and the filmstrip it put away, and leaves
  away one you had hidden yourself (discussion 59,
  [§633](https://github.com/jessolmstead/greycard/blob/master/docs/notes/633-tab-brings-back-what-it-hid.md)).
- A middle click on the Sync button sets and never shifts, and leaves
  the paste sheet's remembered choice alone
  ([§630](https://github.com/jessolmstead/greycard/blob/master/docs/notes/630-the-sync-buttons-middle-click-sets.md)).
- A frame with a brushed mask no longer keeps the window drawing and the
  GPU busy at rest (issue 122,
  [§628](https://github.com/jessolmstead/greycard/blob/master/docs/notes/628-an-idle-brush-mask-keeps-the-window-drawing.md)).
- A root's row under ROOTS obeys With subfolders, as its row in the
  tree does (discussion 59,
  [§625](https://github.com/jessolmstead/greycard/blob/master/docs/notes/625-a-roots-row-obeys-with-subfolders.md)).
- The mouse's back and forward buttons return to a folder, root, or
  collection on the frame you left, not the first (discussion 59,
  [§620](https://github.com/jessolmstead/greycard/blob/master/docs/notes/620-back-and-forward-come-back-on-the-frame-left.md)).
- Ctrl+Z, Escape, and the other shortcuts work right after a click on
  a panel button, switch, or toggle (discussion 59,
  [§621](https://github.com/jessolmstead/greycard/blob/master/docs/notes/621-a-clicked-button-passes-the-keys-on.md)).
- The library's SQLite is 3.54.1, past CVE-2026-119375
  ([§622](https://github.com/jessolmstead/greycard/blob/master/docs/notes/622-sqlite-3-54-1-for-rustsec-2026-0459.md)).
- The shadows' clipping paint covers only what is black, no longer
  colors outside the output space
  ([§618](https://github.com/jessolmstead/greycard/blob/master/docs/notes/618-the-shadows-paint-is-for-black.md)).
- Acting right after stepping to a frame no longer leaves the panel on
  the last frame's camera, lens, profiles, and As shot white
  ([§674](https://github.com/jessolmstead/greycard/blob/master/docs/notes/674-an-open-dropped-by-a-develop-asked-while-it-decodes.md)).
- `greycard rawtherapee --write` puts a new sidecar where the
  editor's setting says, no longer always beside the raw.
- A frame full of fine texture (mesh, fabric, foliage) no longer reads
  as noisy, which had the profiled denoise smooth it far too much
  ([§694](https://github.com/jessolmstead/greycard/blob/master/docs/notes/694-a-mosaics-noise-line-past-texture.md)).
- The folder tree scrolls to the folder that opens, as from Recently
  opened, when its row was out of view (discussion 59,
  [§698](https://github.com/jessolmstead/greycard/blob/master/docs/notes/698-the-tree-scrolls-to-the-folder-open.md)).
- Zooming in while a frame is still developing no longer snaps back
  to fit when the develop finishes
  ([§697](https://github.com/jessolmstead/greycard/blob/master/docs/notes/697-a-zoom-over-the-stand-in-survives-the-develop.md)).
- The right panel no longer stays scrolled past its last section,
  hiding the sections above, after a section gets shorter (issue 157,
  [§693](https://github.com/jessolmstead/greycard/blob/master/docs/notes/693-the-panel-keeps-to-its-sections.md)).
- A picture past the graphics card's largest texture (16,384 pixels on
  every Mac) opens reduced and exports whole, no longer crashing every
  launch (issue 152,
  [§683](https://github.com/jessolmstead/greycard/blob/master/docs/notes/683-a-picture-past-the-cards-textures.md)).

## 0.11.0, 2026-11-09

Handheld HDR and focus stacks, the demosaic on the GPU, the window
ready for translation, and a round of tester fixes. Sidecars from this
build are refused by 0.10.x.

### Develop

- Demosaic moved to the GPU when available, so a frame's first picture
  loads sooner and the frames ahead are ready sooner
  ([§591](https://github.com/jessolmstead/greycard/blob/master/docs/notes/591-a-quick-demosaic-on-the-gpu-and-the-default-behind-it.md)).
- Switching to a frame not yet seen is quicker with a GPU: the
  demosaic's working result stays on the card
  ([§606](https://github.com/jessolmstead/greycard/blob/master/docs/notes/606-the-gpu-duals-detail-stays-on-the-device.md)).
- A JPEG, PNG, or TIFF has a live WHITE BALANCE, with As shot, Auto,
  the dropper, and a mask's offset as on a raw
  ([§602](https://github.com/jessolmstead/greycard/blob/master/docs/notes/602-white-balance-on-a-picture.md)).
- A JPEG, PNG, or TIFF opens with its lens corrections off, so an
  export opened again is not corrected twice (discussion 90)
  ([§608](https://github.com/jessolmstead/greycard/blob/master/docs/notes/608-a-pictures-lens-corrections-start-off.md)).
- Backslash shows the frame's Original under the same crop and zoom,
  and back (issue 100)
  ([§613](https://github.com/jessolmstead/greycard/blob/master/docs/notes/613-six-tester-items-after-0-10-0.md)).
- Ctrl and the wheel zoom with a tool in hand; + and − zoom the Loupe
  a step (issue 94)
  ([§613](https://github.com/jessolmstead/greycard/blob/master/docs/notes/613-six-tester-items-after-0-10-0.md)).
- Settings > Editing > Lens corrections on new edits: off, a raw with
  no sidecar starts uncorrected (issue 101)
  ([§613](https://github.com/jessolmstead/greycard/blob/master/docs/notes/613-six-tester-items-after-0-10-0.md)).
- A Ctrl-click on the picture with a color wheel at zero sets its
  amount from the color too (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).
- With a brush or a repair tool in hand, `[` and `]` size it; with
  nothing in hand they still turn the frame (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).
- Shift or Ctrl and a bracket step the feather or the opacity by 5%,
  half the old step (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).
- A lens on an adapter is in the Lens picker: type part of its name
  and it appears with the mounts it was calibrated on
  ([§615](https://github.com/jessolmstead/greycard/blob/master/docs/notes/615-a-lens-off-the-bodys-mount-in-the-picker.md)).

### Models

- Settings > Models lists every model with its license and size, and
  Fetch all brings those this machine runs. The first picture opened
  offers the same once
  ([§598](https://github.com/jessolmstead/greycard/blob/master/docs/notes/598-fetch-every-model-at-once.md)).

### Library

- The mouse's back and forward buttons over the grid go to the folders
  visited, as a browser's do
  ([§594](https://github.com/jessolmstead/greycard/blob/master/docs/notes/594-back-and-forward-as-the-folders-visited.md)).
- Walking through a shoot, three frames ahead and one behind are made
  ready, so quick steps load faster
  ([§601](https://github.com/jessolmstead/greycard/blob/master/docs/notes/601-the-prefetch-deeper-in-the-walks-direction.md)).

### Masks

- A brush's Subtract takes away from the whole mask under it, Luminance,
  Subject, or Sky included; Erase clears what the brush itself did
  ([§595](https://github.com/jessolmstead/greycard/blob/master/docs/notes/595-one-brush-row.md)).
- Copy masks on a mask row's menu copies the frame's masks alone, for
  Paste settings on other frames
  ([§597](https://github.com/jessolmstead/greycard/blob/master/docs/notes/597-copy-masks-on-a-mask-rows-menu.md)).
- On a card the editor has filled, a learned mask is no longer
  refused: the editor frees its own memory first, and failing that
  runs the mask on the CPU (issue 91)
  ([§610](https://github.com/jessolmstead/greycard/blob/master/docs/notes/610-a-learned-mask-on-a-card-the-editor-has-filled.md)).
- Shift pressed or released mid-drag holds or frees a Linear or
  Radial from the next move (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).

### The window

- Settings > Interface has a Language row. greycard ships English
  alone for now; docs/translating.md says how to add a language
  ([§616](https://github.com/jessolmstead/greycard/blob/master/docs/notes/616-the-window-in-other-languages.md)).
- Settings > Keys can move the Loupe's frame step and the turn, and
  Backspace or Delete while a key listens unbinds an action
  (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).
- The middle button: a drag pans under any tool, a click zooms to 200%
  and back, held in a gradient's or brush's drag it keeps the line
  straight, and on Sync it syncs on your last choice
  ([§599](https://github.com/jessolmstead/greycard/blob/master/docs/notes/599-the-middle-button.md)).
- A name cut short in the strip, the grid, the panel head, or the
  folder tree shows whole at the pointer (issue 88)
  ([§609](https://github.com/jessolmstead/greycard/blob/master/docs/notes/609-a-name-cut-short-whole-at-the-pointer.md)).
- The left pane's lists share its height: fold one and the rest grow,
  drag the gap between two, double-click to even them (issue 79)
  ([§603](https://github.com/jessolmstead/greycard/blob/master/docs/notes/603-the-left-panes-sections-share-its-height.md)).
- A hairline tops each section, so they read apart at a glance
  (issue 80)
  ([§604](https://github.com/jessolmstead/greycard/blob/master/docs/notes/604-the-develop-sections-told-apart.md)).
- Drag the left pane's or the Develop panel's inner edge to set its
  width, and the strip's top edge for its thumbnails' size;
  double-click resets
  ([§605](https://github.com/jessolmstead/greycard/blob/master/docs/notes/605-the-panes-and-the-strip-take-a-size.md)).

### Export

- Exports from the editor and `greycard export` develop on the GPU
  when there is one, so the two give the same file; `--cpu` keeps the
  CPU render. Files differ slightly from 0.10's
  ([§600](https://github.com/jessolmstead/greycard/blob/master/docs/notes/600-the-command-lines-export-on-the-gpu.md)).
- The Detail section, dehaze, and sharpen run on the GPU in an export
  too, so the open frame's export reuses the viewport's work
  ([§607](https://github.com/jessolmstead/greycard/blob/master/docs/notes/607-the-exports-detail-dehaze-and-sharpen-on-the-gpu.md)).

### Merge

- A bracket shot by hand merges: each frame is fitted onto the
  reference by shift, turn, and scale
  ([§612](https://github.com/jessolmstead/greycard/blob/master/docs/notes/612-the-handheld-bracket-and-stack.md)).
- What moved in the scene between frames is taken from the reference
  alone instead of doubled; `--deghost on|off|auto` on the command line
  ([§612](https://github.com/jessolmstead/greycard/blob/master/docs/notes/612-the-handheld-bracket-and-stack.md)).
- Moved frames are resampled with Lanczos-3 instead of bilinear, so
  they keep their detail
  ([§612](https://github.com/jessolmstead/greycard/blob/master/docs/notes/612-the-handheld-bracket-and-stack.md)).

### Fixes

- A fill marked Remove on a card the editor itself had filled is no
  longer refused: the editor lets go of its own working memory and asks
  again (issue 104,
  [§617](https://github.com/jessolmstead/greycard/blob/master/docs/notes/617-a-removal-on-a-card-the-editor-has-filled.md)).
- Canon EOS R8 Mark II raws open
  ([§586](https://github.com/jessolmstead/greycard/blob/master/docs/notes/586-the-canon-eos-r8-mark-ii.md)).
- On Linux, GNOME's dock pins the window to its desktop entry and
  shows its icon (issue 86)
  ([§587](https://github.com/jessolmstead/greycard/blob/master/docs/notes/587-the-windows-app-id.md)).
- The Navigator keeps one height, so the sections under it no longer
  jump (issue 81)
  ([§588](https://github.com/jessolmstead/greycard/blob/master/docs/notes/588-the-navigator-keeps-one-height.md)).
- The Paste settings and preset sheets work from the keyboard: Enter,
  Tab, and Space do what you expect (issue 78)
  ([§589](https://github.com/jessolmstead/greycard/blob/master/docs/notes/589-the-paste-sheet-from-the-keys.md)).
- The display curve goes with Copy, Paste, Sync, and presets as its
  own section, between raws (issue 82)
  ([§590](https://github.com/jessolmstead/greycard/blob/master/docs/notes/590-the-display-curve-goes-with-a-copy.md)).
- Deleting, rejecting, stacking, or unstacking no longer scrolls the
  strip or the grid to the far edge (issues 83 and 84)
  ([§592](https://github.com/jessolmstead/greycard/blob/master/docs/notes/592-the-strip-holds-still-under-a-delete.md)).
- A rating and label from FastRawViewer or Photo Mechanic in a bare
  `IMG.xmp` beside a raw and its JPEG show on the raw; greycard never
  writes that file (issue 31)
  ([§593](https://github.com/jessolmstead/greycard/blob/master/docs/notes/593-a-culling-tools-xmp-beside-a-raw-and-its-jpeg.md)).
- A generative fill is no longer remade when the picture under it
  moves only by rounding (issue 92); every fill is made once more at
  this version on a GPU machine
  ([§611](https://github.com/jessolmstead/greycard/blob/master/docs/notes/611-a-fill-that-survives-rounding-and-a-card-kept-while-it-has-room.md)).
- On a card with room, the models stay loaded between fills and masks
  (issue 92)
  ([§611](https://github.com/jessolmstead/greycard/blob/master/docs/notes/611-a-fill-that-survives-rounding-and-a-card-kept-while-it-has-room.md)).
- An edited frame with a fill shows its edit in the strip and the grid
  without being opened first (issue 92)
  ([§611](https://github.com/jessolmstead/greycard/blob/master/docs/notes/611-a-fill-that-survives-rounding-and-a-card-kept-while-it-has-room.md)).
- A learned mask already made no longer flashes when you switch to its
  frame (issue 96)
  ([§613](https://github.com/jessolmstead/greycard/blob/master/docs/notes/613-six-tester-items-after-0-10-0.md)).
- Esc puts Heal, Clone, and Fill down, as it does the brush (issue 97)
  ([§613](https://github.com/jessolmstead/greycard/blob/master/docs/notes/613-six-tester-items-after-0-10-0.md)).
- The Keywords field keeps its height however many keywords a frame
  carries (issue 98)
  ([§613](https://github.com/jessolmstead/greycard/blob/master/docs/notes/613-six-tester-items-after-0-10-0.md)).
- The brush's and the repair tool's rings stay visible with Shift or
  Space held, hiding only while a drag pans (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).
- Shift on a color wheel stops at zero through the center instead of
  climbing on the far side (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).
- The brush's Flow slider is named Opacity, which is what it does: one
  stroke lays down at most that much, and a new stroke builds on it
  (discussion 59)
  ([§614](https://github.com/jessolmstead/greycard/blob/master/docs/notes/614-eight-notes-from-a-few-minutes-with-0-10-0.md)).

## 0.10.0, 2026-11-06

HDR, panorama, and focus stack merges, a lens picker with Adobe
profiles, Lightroom XMP edits opened, a focus score, preset
favorites, Edit in to other apps, and a bunch of tester fixes.
Sidecars from this build are refused by 0.9.x.

### The window

- A frame whose sidecar holds a crop of nulls opens again, with no
  crop: an Angle step or a level between a switch and the develop's
  landing fitted the crop into a frame of unknown size and wrote NaN,
  which the refit no longer does
  ([§585](https://github.com/jessolmstead/greycard/blob/master/docs/notes/585-a-crop-fitted-into-an-unknown-frame.md)).
- A grid lays over the picture while the Angle slider moves, by drag,
  wheel, or key, or a level line is drawn, so a horizon or an edge can be brought level by eye
  ([§583](https://github.com/jessolmstead/greycard/blob/master/docs/notes/583-a-grid-while-the-angle-is-set.md)).
- The picture at Fit, and at any zoom under 1:1, no longer shimmers on
  foliage and fine texture: each screen pixel averages its share of
  the picture, as an export does. Isolated clipped specks no longer
  show at Fit, either
  ([§576](https://github.com/jessolmstead/greycard/blob/master/docs/notes/576-the-view-below-1-to-1-averages-its-footprint.md)).
- **Shift+J** in the Loupe paints the sharpest parts of the picture
  green, so 1:1 finds a missed focus that Fit hides (discussion 62)
  ([§542](https://github.com/jessolmstead/greycard/blob/master/docs/notes/542-focus-peaking.md)).
- The filmstrip's cells take their pictures' shapes, so about twice as
  many frames fit on screen
  ([§518](https://github.com/jessolmstead/greycard/blob/master/docs/notes/518-the-strips-cells-sized-to-their-pictures.md)).
- A rating, flag, or label key in the develop view shows the badge
  over the picture for two seconds
  ([§519](https://github.com/jessolmstead/greycard/blob/master/docs/notes/519-the-badge-over-the-picture-in-develop.md)).
- The canvas behind the picture can be White
  ([§534](https://github.com/jessolmstead/greycard/blob/master/docs/notes/534-a-white-canvas.md)).
- FOLDERS keeps its fold in each view (discussion 59)
  ([§538](https://github.com/jessolmstead/greycard/blob/master/docs/notes/538-the-folders-fold-kept-per-view.md)).
- Settings' Start in offers the Library as well as the Loupe
  ([§487](https://github.com/jessolmstead/greycard/blob/master/docs/notes/487-start-in-the-library-names-as-typed-and-brush-keys.md)).
- Edit in... on the frame menu hands the frame to an app on Settings
  as a 16-bit TIFF, and the app's save comes back stacked with the raw.
  Settings takes several apps, and the menu then offers each by name
  ([§499](https://github.com/jessolmstead/greycard/blob/master/docs/notes/499-edit-in-another-editor.md))
  ([§577](https://github.com/jessolmstead/greycard/blob/master/docs/notes/577-edit-in-several-apps.md)).
- A drag with Space or Shift held pans the picture with the heal
  brush, the fill, or a mask's shape in hand
  ([§475](https://github.com/jessolmstead/greycard/blob/master/docs/notes/475-four-small-asks-from-the-testers.md)).
- Under One section open at a time, a section opened out of sight
  scrolls into view
  ([§475](https://github.com/jessolmstead/greycard/blob/master/docs/notes/475-four-small-asks-from-the-testers.md)).
- A double-click inside the crop is Done (issue 74)
  ([§579](https://github.com/jessolmstead/greycard/blob/master/docs/notes/579-a-double-click-inside-the-crop-is-done.md)).
- A crop as wide or as tall as the view can be dragged by its edge
  handles (discussion 59)
  ([§545](https://github.com/jessolmstead/greycard/blob/master/docs/notes/545-four-small-asks-from-discussion-59.md)).
- Escape puts Level, a perspective guide, or Draw down right after its
  button is clicked
  ([§550](https://github.com/jessolmstead/greycard/blob/master/docs/notes/550-the-keys-after-level-a-guide-or-draw.md)).
- An edited frame opened on a screen wider than 2K no longer comes up
  small and snaps out to fill the view when its develop lands (issue
  76)
  ([§580](https://github.com/jessolmstead/greycard/blob/master/docs/notes/580-the-edits-stand-in-fits-as-the-develop-will.md)).
- A straightened frame opened with a Linear mask shown, or with Heal
  or Clone in hand, no longer crashes at startup
  ([§572](https://github.com/jessolmstead/greycard/blob/master/docs/notes/572-no-outline-before-the-frame-has-a-size.md)).
- The window opens inside the Dock's or the task bar's work area
  ([§500](https://github.com/jessolmstead/greycard/blob/master/docs/notes/500-the-window-fit-to-the-work-area.md)).
- A slider under a touchpad set to natural scrolling moves with the
  fingers
  ([§483](https://github.com/jessolmstead/greycard/blob/master/docs/notes/483-natural-scrolling-on-windows-and-gnome.md)).
- The Keys sheet and the camera match sheet reach their last rows by
  the wheel
  ([§465](https://github.com/jessolmstead/greycard/blob/master/docs/notes/465-the-wrapped-line-the-layout-does-not-see.md)).
- The status line says "preparing..." while a model loads
  ([§490](https://github.com/jessolmstead/greycard/blob/master/docs/notes/490-a-word-while-a-model-loads.md)).
- The last three runs' logs are kept as greycard-ui-1.log to -3.log,
  and the folder paths on Settings' About open in the file manager
  ([§484](https://github.com/jessolmstead/greycard/blob/master/docs/notes/484-three-asks-the-log-held-out-chips-and-the-folders.md)).
- A settings file that will not parse is kept as `settings.json.bad`
  rather than written over
  ([§520](https://github.com/jessolmstead/greycard/blob/master/docs/notes/520-a-settings-file-that-will-not-parse-is-kept-aside.md)).
- On Linux, Help and Report a problem open in the desktop's default
  browser (issue 60)
  ([§533](https://github.com/jessolmstead/greycard/blob/master/docs/notes/533-help-asks-the-desktop-for-its-browser.md)).

### Presets

- Muted Slide and Warm Negative turn Black and white off, so a color
  look applied after Red-Filter Mono brings the color back; a shipped
  preset never edited is brought up to this build's
  ([§584](https://github.com/jessolmstead/greycard/blob/master/docs/notes/584-a-color-look-carries-black-and-white-off.md)).
- A star on a preset's row makes it a favorite, listed under Favorites
  at the top of PRESETS (issue 72)
  ([§575](https://github.com/jessolmstead/greycard/blob/master/docs/notes/575-preset-favorites-and-groups.md)).
- Presets sort into groups that fold away: right-click a preset to
  move it, a group's heading to rename it. A Lightroom import keeps
  its group, and `greycard presets --import` takes a folder as one
  (issue 72)
  ([§575](https://github.com/jessolmstead/greycard/blob/master/docs/notes/575-preset-favorites-and-groups.md)).
- **Reset to Original**, in HISTORY's head and in the frame menu for a
  selection, is one step that Ctrl+Z takes back (discussion 59)
  ([§544](https://github.com/jessolmstead/greycard/blob/master/docs/notes/544-reset-to-original.md)).

### Develop

- The learned denoiser's Blend is two sliders, Luma and Chroma: the
  color noise goes at Chroma's full default while Luma keeps the grain
  you like. An older edit keeps its blend for both
  ([§567](https://github.com/jessolmstead/greycard/blob/master/docs/notes/567-the-learned-blends-color-apart-from-its-grain.md)).
- Detail gains Structure under Clarity, globally and in a mask: a
  local contrast about three times wider than Clarity and soft
  ([§507](https://github.com/jessolmstead/greycard/blob/master/docs/notes/507-structure-a-wider-softer-local-contrast.md)).
- The Sharpen's Threshold runs to 200% (pixls)
  ([§554](https://github.com/jessolmstead/greycard/blob/master/docs/notes/554-the-sharpens-threshold-to-200.md)).
- The grading wheels: Shift-drag keeps the hue, Ctrl-drag the
  strength, and Ctrl-click on the picture gives the wheel that color's
  hue, Ctrl+Shift its opposite (discussion 59)
  ([§546](https://github.com/jessolmstead/greycard/blob/master/docs/notes/546-the-wheels-held-drags-and-the-pick-from-the-picture.md)).
- The curve and mixer droppers read a picked pixel as the picture is
  drawn, so a point lands where Highlights or Whites put it
  ([§528](https://github.com/jessolmstead/greycard/blob/master/docs/notes/528-highlights-reaches-what-a-merge-keeps.md)).
- A library-wide camera match no longer writes a table that would tint
  greys its frames never showed, and says so
  ([§517](https://github.com/jessolmstead/greycard/blob/master/docs/notes/517-the-camera-match-holds-unseen-greys.md)).
- The profiled denoise is a quarter quicker, about a second off a
  45 MP develop
  ([§551](https://github.com/jessolmstead/greycard/blob/master/docs/notes/551-the-non-local-means-each-pair-of-offsets-once.md)).

### Masks

- A mask gains Refine edge: its edge is fitted to the picture's, so a
  brush's or an AI mask's edge follows the subject's
  ([§503](https://github.com/jessolmstead/greycard/blob/master/docs/notes/503-refine-edge-on-a-mask.md)).
- A mask's DETAIL has Sharpen: -100 takes the global Sharpen off under
  the mask, a positive amount sharpens inside it alone (pixls,
  discussion 59)
  ([§548](https://github.com/jessolmstead/greycard/blob/master/docs/notes/548-sharpen-in-a-masks-detail.md)).
- A Luminance or Color mask no longer moves when Texture, Clarity,
  Structure, or Dehaze change, and nor does Refine edge
  ([§560](https://github.com/jessolmstead/greycard/blob/master/docs/notes/560-the-range-masks-read-the-picture-from-before-detail.md)).
- Shift as a Linear mask's drag starts holds its angle to 15-degree
  steps, a Radial's to a circle
  ([§557](https://github.com/jessolmstead/greycard/blob/master/docs/notes/557-constrained-mask-drags.md)).
- The pointer on a mask's row paints it red over the picture, on a
  repair's row draws its outline (discussion 59)
  ([§552](https://github.com/jessolmstead/greycard/blob/master/docs/notes/552-a-mask-or-a-retouch-lit-while-its-row-is-hovered.md)).
- Hovering a mask's on/off switch no longer lights its red overlay
  ([§568](https://github.com/jessolmstead/greycard/blob/master/docs/notes/568-a-masks-switch-without-its-overlay.md)).
- A right-click on a mask offers Duplicate, Copy, and Paste mask, the
  last onto the selection too; the Color shape's pick takes a Sample
  size of 5 to 41 pixels
  ([§492](https://github.com/jessolmstead/greycard/blob/master/docs/notes/492-one-mask-copied-and-the-picks-sample.md)).
- A mask's only shape has its **×** too, and **Esc** with no tool in
  hand hides a shape's handles (discussion 59)
  ([§545](https://github.com/jessolmstead/greycard/blob/master/docs/notes/545-four-small-asks-from-discussion-59.md)).
- A new mask's name field takes the keys at once
  ([§475](https://github.com/jessolmstead/greycard/blob/master/docs/notes/475-four-small-asks-from-the-testers.md)).
- A mask's name heads its sections as typed; with the brush in hand
  Shift+[ and Shift+] step its feather, Ctrl+[ and Ctrl+] its flow,
  and O shows and hides the mask
  ([§487](https://github.com/jessolmstead/greycard/blob/master/docs/notes/487-start-in-the-library-names-as-typed-and-brush-keys.md)).
- A first Subtract or Erase stroke with a new brush cuts the brush out
  of a mask that already has shapes
  ([§531](https://github.com/jessolmstead/greycard/blob/master/docs/notes/531-a-first-subtract-or-erase-stroke-cuts-a-new-brush-out.md)).
- A Sky, Subject, or other learned mask is made again after a white
  balance, lens, or noise change
  ([§522](https://github.com/jessolmstead/greycard/blob/master/docs/notes/522-the-learned-masks-kept-by-their-base.md)).

### Fills

- A fill, the learned denoiser, or a learned mask is no longer begun
  when the graphics card has not the memory left for it, which could
  crash the editor while another program used the card: the fill is
  left as it was, the engine's own denoise stands in, the mask is left
  out, and the status says what was free and what was needed. An
  export waits a few seconds, asks again, then fails that file. Once a
  run of fills is done the card's memory is given back
  ([§578](https://github.com/jessolmstead/greycard/blob/master/docs/notes/578-a-model-run-the-card-cannot-hold.md)).
- A frame with many fills shows its picture as soon as it develops;
  the fills land one by one after it, each still to come outlined,
  and the status line's bar counts the fill's steps. The model is
  loaded once for a queue of small fills on a card of 12 GB or more
  ([§569](https://github.com/jessolmstead/greycard/blob/master/docs/notes/569-a-develops-fills-made-after-its-picture.md)).
- A Fill made before a white balance, denoise, or lens change is made
  again for the new picture, and the status line counts the fills
  being made
  ([§566](https://github.com/jessolmstead/greycard/blob/master/docs/notes/566-a-fill-kept-for-the-picture-it-was-made-from.md)).
- A big fill over lettering or other strong texture no longer comes
  back far grainier than the picture; fills kept on disk are made
  again once
  ([§574](https://github.com/jessolmstead/greycard/blob/master/docs/notes/574-the-grains-line-drawn-past-the-texture.md)).
- On a GPU whose shaders cannot run 16-bit floats (an NVIDIA card
  before the GTX 16 and RTX 20 series) a Fast or Best fill says so in
  plain words; Patch still works there
  ([§570](https://github.com/jessolmstead/greycard/blob/master/docs/notes/570-the-remove-refused-plainly-without-16-bit-floats.md)).

### Lens and DNG

- LENS offers a Lens picker: the database's lenses for the body, and
  Adobe lens profiles (.lcp) placed beside the camera profiles
  ([§497](https://github.com/jessolmstead/greycard/blob/master/docs/notes/497-a-lens-picked-by-hand-and-adobe-lens-profiles.md)).
- A Maker row and a Find a lens field narrow the picker
  ([§516](https://github.com/jessolmstead/greycard/blob/master/docs/notes/516-the-lens-picker-by-maker-and-a-filter.md)).
- A DNG that carries its own distortion correction or bad-pixel list
  is read with them, as Adobe's reader applies them; crops and masks
  already placed move with the picture
  ([§513](https://github.com/jessolmstead/greycard/blob/master/docs/notes/513-a-dngs-own-lens-correction-and-bad-pixels.md)).
- A phone's DNG opens without its dark corners, and at the white
  balance the camera recorded
  ([§474](https://github.com/jessolmstead/greycard/blob/master/docs/notes/474-a-phone-dng-read-as-the-phone-meant-it.md))
  ([§524](https://github.com/jessolmstead/greycard/blob/master/docs/notes/524-rawler-at-the-forks-float-deflate-pin.md)).
- A panorama or HDR merged in Lightroom Classic no longer opens
  magenta and blown out
  ([§565](https://github.com/jessolmstead/greycard/blob/master/docs/notes/565-a-dngs-sample-maps-applied.md)).
- The LENS section's Chromatic aberration switch no longer adds
  fringing on a raw: the aberration measured on the mosaic has the
  last word, and the profile's stands down to it (issue 77)
  ([§581](https://github.com/jessolmstead/greycard/blob/master/docs/notes/581-the-measured-aberration-stands-the-profiles-down.md)).
- A Canon frame on a third-party lens that shares its lens id with
  others now names the lens
  ([§564](https://github.com/jessolmstead/greycard/blob/master/docs/notes/564-lenses-sharing-an-id-told-apart.md)).
- Panasonic raws in the older split-block format (a Lumix GX9, among
  others) no longer show short blue dashes
  ([§562](https://github.com/jessolmstead/greycard/blob/master/docs/notes/562-a-panasonic-v4-window-read-within-its-block.md)).

### Library

- An edit mirrored onto an archive copy whose shoot has no `.greycard`
  folder yet lands: the folder is made on the write, where before the
  write failed and the status bar counted the edit as waiting for the
  archive for good
  ([§582](https://github.com/jessolmstead/greycard/blob/master/docs/notes/582-the-copys-hidden-folder-made-on-the-write.md)).
- Every frame has a focus score: **Focus** in the Sort menu puts the
  sharpest first, `focus>0.6` in the filter finds them, and Stack
  bursts tops each burst with its sharpest
  ([§559](https://github.com/jessolmstead/greycard/blob/master/docs/notes/559-a-focus-score-for-every-frame.md)).
- Stack bursts, in the frame menu, puts frames seconds apart that
  look alike into one stack
  ([§473](https://github.com/jessolmstead/greycard/blob/master/docs/notes/473-bursts-into-stacks.md)).
- Raws with Lightroom's XMP sidecars open with the Lightroom edit as
  one step, and its rating, label, keywords, and title where you have
  set none (issue 61)
  ([§535](https://github.com/jessolmstead/greycard/blob/master/docs/notes/535-a-lightroom-xmp-beside-a-raw-taken-on-its-first-open.md)).
- A file or folder opened while greycard runs opens in the running
  window
  ([§504](https://github.com/jessolmstead/greycard/blob/master/docs/notes/504-one-instance.md)).
- Thumbnails and previews are made for the frames near the screen,
  not for the whole root at its first open
  ([§495](https://github.com/jessolmstead/greycard/blob/master/docs/notes/495-previews-near-the-screen-and-around-the-cull.md))
  ([§512](https://github.com/jessolmstead/greycard/blob/master/docs/notes/512-camera-thumbnails-near-the-screen.md)).
- A first index pass reads a raw's metadata alone, so a network root
  indexes in a quarter of the time; a root added while the machine is
  busy joins the pass
  ([§491](https://github.com/jessolmstead/greycard/blob/master/docs/notes/491-a-first-index-pass-reads-the-metadata-alone.md))
  ([§472](https://github.com/jessolmstead/greycard/blob/master/docs/notes/472-the-library-over-a-network.md)).
- Collections, smart collections, and stacks travel with their frames
  through a backup or an archive
  ([§493](https://github.com/jessolmstead/greycard/blob/master/docs/notes/493-collections-and-stacks-carried-beside-their-frames.md)).
- A folder renamed under a root keeps its stacks; Shift+[ and Shift+]
  move the frame in its stack
  ([§486](https://github.com/jessolmstead/greycard/blob/master/docs/notes/486-a-renamed-folders-stacks-and-the-stack-in-the-grid.md)).
- Ctrl+click (Cmd on a Mac) on a filter chip holds it out, so
  everything but the rejects is one click
  ([§484](https://github.com/jessolmstead/greycard/blob/master/docs/notes/484-three-asks-the-log-held-out-chips-and-the-folders.md)).
- A collection or stack whose frame left a folder now gone is no
  longer written there every minute
  ([§571](https://github.com/jessolmstead/greycard/blob/master/docs/notes/571-a-carried-set-and-a-folder-that-is-gone.md)).
- A collection's late write to a slow share is taken out of a folder
  its frames leave, and a frame moved back under another name keeps
  its edit and its stack
  ([§511](https://github.com/jessolmstead/greycard/blob/master/docs/notes/511-carried-leftovers-and-a-file-away-while-its-folder-is-renamed.md)).
- A sync onto unindexed frames, or a paste or preset over hundreds of
  frames, no longer holds the window
  ([§556](https://github.com/jessolmstead/greycard/blob/master/docs/notes/556-a-syncs-first-read-of-unindexed-frames-off-the-window.md))
  ([§498](https://github.com/jessolmstead/greycard/blob/master/docs/notes/498-many-sidecars-saved-off-the-windows-thread.md)).
- On Windows a sidecar save waits up to 1.8 s for a scanner or a sync
  client holding the old file
  ([§558](https://github.com/jessolmstead/greycard/blob/master/docs/notes/558-a-rename-into-place-waits-out-a-hold.md)).
- A camera profile saved under two file names lists once
  ([§470](https://github.com/jessolmstead/greycard/blob/master/docs/notes/470-one-profile-under-two-file-names.md)).

### Export

- `greycard export IMG_0001.CR3 out.jpg` writes frames under their
  saved edits from the command line; the editor's `--export` still
  works for this release
  ([§514](https://github.com/jessolmstead/greycard/blob/master/docs/notes/514-the-engine-part-four-greycard-export.md)).
- The export sheet's Name field takes a pattern of {name}, {seq},
  {date}, and {camera}
  ([§494](https://github.com/jessolmstead/greycard/blob/master/docs/notes/494-exports-named-by-a-pattern.md)).
- Ctrl+E exports the selection with the last settings into the last
  folder, no sheet
  ([§475](https://github.com/jessolmstead/greycard/blob/master/docs/notes/475-four-small-asks-from-the-testers.md)).
- A color window's edge and the mixer's hue in an export made smaller
  match the viewport's
  ([§555](https://github.com/jessolmstead/greycard/blob/master/docs/notes/555-the-color-mean-at-a-fixed-scale.md)).
- An export no longer differs by one level at its tile edges between
  machines
  ([§510](https://github.com/jessolmstead/greycard/blob/master/docs/notes/510-the-same-export-at-any-thread-count.md)).

### Merge

- **Merge to HDR** on the frame menu merges a tripod bracket into one
  float DNG beside its first frame, looking as the middle frame did;
  `greycard merge hdr` from the command line
  ([§525](https://github.com/jessolmstead/greycard/blob/master/docs/notes/525-the-tripod-hdr-merge.md)).
- **Merge to Focus stack** merges frames shot at several focus
  distances into one DNG, sharp everywhere; `greycard stack` no
  longer writes over a frame
  ([§573](https://github.com/jessolmstead/greycard/blob/master/docs/notes/573-merge-to-focus-stack.md)).
- **Merge to Panorama** stitches frames shot turning the camera into
  one float DNG, the seams led around what moved; `greycard merge
  pano` from the command line
  ([§530](https://github.com/jessolmstead/greycard/blob/master/docs/notes/530-the-panorama.md)).
- **Denoise the frames and merge again** in the Noise section makes a
  merged file again with each frame denoised, its edit kept; so does
  `greycard merge again <file> --denoise <tier>`
  ([§541](https://github.com/jessolmstead/greycard/blob/master/docs/notes/541-making-a-merge-again-from-the-noise-section.md))
  ([§537](https://github.com/jessolmstead/greycard/blob/master/docs/notes/537-the-recipe-kept-and-the-merge-made-again.md)).

### Mac

- An Intel Mac package, `x86_64-macos.dmg`, new and tentative: nobody
  has run it on an Intel Mac yet, and the generative remove is not
  available
  ([§547](https://github.com/jessolmstead/greycard/blob/master/docs/notes/547-an-intel-mac-package.md)).
- The learned denoise runs 1.4 to 2.5 times as fast on Apple silicon
  through Core ML
  ([§508](https://github.com/jessolmstead/greycard/blob/master/docs/notes/508-the-fp16-denoisers-on-core-ml.md)).
- Texture and Clarity run about ten times quicker
  ([§480](https://github.com/jessolmstead/greycard/blob/master/docs/notes/480-workgroup-memory-left-unzeroed.md)).
- A fill's models load in about 2 s on an M5 rather than 10 to 14
  ([§482](https://github.com/jessolmstead/greycard/blob/master/docs/notes/482-a-models-weights-mapped-once.md)).
- The first Sky mask no longer waits about 27 seconds for Core ML
  ([§466](https://github.com/jessolmstead/greycard/blob/master/docs/notes/466-sky-on-core-ml-without-its-weights-as-text.md)).

### Windows

- On a processor that needs the CPU-only ONNX Runtime, that runtime
  no longer logs the models you run to Windows' diagnostic data
  ([§563](https://github.com/jessolmstead/greycard/blob/master/docs/notes/563-onnx-runtimes-telemetry-off.md)).

## 0.9.1, 2026-10-29

Fixes for 0.9.0: fills matched to the surrounding picture, the
Library idle and scrolling over a large root, a dozen smaller ones,
and the Mac disk image's install window.

### Install

- The Mac `.dmg` opens as an install window with an arrow to
  Applications
  ([§442](https://github.com/jessolmstead/greycard/blob/master/docs/notes/442-the-disk-images-window.md)).

### Fills

- A fill's level is matched to the picture across the hole's edge,
  so it no longer comes back lighter
  ([§443](https://github.com/jessolmstead/greycard/blob/master/docs/notes/443-the-fills-level-across-its-edge.md)),
  ([§447](https://github.com/jessolmstead/greycard/blob/master/docs/notes/447-the-fills-level-read-by-sector.md)).
- A fill's middle no longer drifts from the sky round it
  ([§448](https://github.com/jessolmstead/greycard/blob/master/docs/notes/448-the-fills-middle-against-the-surface-round-it.md)).
- A Fast fill's green and magenta blotches are smoothed out; fills
  from before this version are made again once
  ([§446](https://github.com/jessolmstead/greycard/blob/master/docs/notes/446-the-fills-chroma-mottle.md)).
- A fill's grain is read right beside strong texture
  ([§398](https://github.com/jessolmstead/greycard/blob/master/docs/notes/398-the-frames-grain-under-a-fill.md)).
- Shadows, Highlights, Whites, and Blacks no longer lift a ghost of a
  removed object
  ([§450](https://github.com/jessolmstead/greycard/blob/master/docs/notes/450-the-tones-guide-made-after-the-retouch.md)).
- A Subject, Sky, or other learned mask under a Fill is made again on
  the filled picture
  ([§445](https://github.com/jessolmstead/greycard/blob/master/docs/notes/445-a-learned-mask-made-again-under-a-fill.md)).
- The status line keeps "the fill model is at work..." when a tool is
  put down
  ([§444](https://github.com/jessolmstead/greycard/blob/master/docs/notes/444-a-tools-hint-remembered.md)).

### Library

- The Library no longer develops every edited frame under a root
  while idle; pictures are made near the screen, and the status line
  counts them
  ([§452](https://github.com/jessolmstead/greycard/blob/master/docs/notes/452-the-edits-pictures-made-near-the-screen.md)).
- Scrolling over a large root no longer jitters in place
  ([§460](https://github.com/jessolmstead/greycard/blob/master/docs/notes/460-a-scroll-the-shapes-leave-alone.md)).
- The Library and Loupe buttons leave the export queue for what was
  open before it
  ([§456](https://github.com/jessolmstead/greycard/blob/master/docs/notes/456-the-way-back-from-the-export-queue.md)).
- Flipping With subfolders in the Loupe keeps the frame on screen
  ([§458](https://github.com/jessolmstead/greycard/blob/master/docs/notes/458-the-switch-keeps-the-frame-on-screen.md)).
- A Start in folder of folders opens as it does from the folder tree
  ([§459](https://github.com/jessolmstead/greycard/blob/master/docs/notes/459-a-start-folder-of-folders.md)).
- Back up's default folder for the next shoot is beside the last one,
  not inside it
  ([§462](https://github.com/jessolmstead/greycard/blob/master/docs/notes/462-the-next-shoot-beside-the-last-not-inside-it.md)).
- The Import sheet keeps its last line and scrolls in a short window
  ([§461](https://github.com/jessolmstead/greycard/blob/master/docs/notes/461-a-sheet-sized-from-its-wrapped-notes.md)).

### Loupe and export

- A drag on the canvas round the picture no longer pans it
  ([§455](https://github.com/jessolmstead/greycard/blob/master/docs/notes/455-a-pan-from-a-press-on-the-picture.md)).
- Compare at 1:1 shows every frame from its full camera JPEG
  ([§457](https://github.com/jessolmstead/greycard/blob/master/docs/notes/457-every-compared-frame-whole-at-one-to-one.md)).
- Exports carry an ICC version 2 profile, which Windows' photo viewer
  reads
  ([§451](https://github.com/jessolmstead/greycard/blob/master/docs/notes/451-version-2-profiles-in-exports.md)).
- On the Export sheet, Enter exports and Esc cancels.
- A compact whose raw names its lens as a focal range gets the body's
  lens profile
  ([§453](https://github.com/jessolmstead/greycard/blob/master/docs/notes/453-a-named-lens-the-database-lacks-falls-to-the-body.md)).

### Mac

- Settings and the last edit survive Cmd+Q
  ([§449](https://github.com/jessolmstead/greycard/blob/master/docs/notes/449-the-panels-choices-written-as-they-change.md)).
- The first Subject or Background mask no longer waits minutes for
  Core ML
  ([§441](https://github.com/jessolmstead/greycard/blob/master/docs/notes/441-subject-kept-off-core-ml.md)).

## 0.9.0, 2026-10-27

Better generative fills, one-click Auto and Auto level, faster AI on
Apple silicon, a signed Mac app, full screen, themes, and shortcuts
you can change.

### The window

- F11 toggles full screen (on a Mac, the green button)
  ([§436](https://github.com/jessolmstead/greycard/blob/master/docs/notes/436-full-screen-on-f11.md)).
- Three themes: Charcoal, Grey, and Light
  ([§404](https://github.com/jessolmstead/greycard/blob/master/docs/notes/404-three-themes.md)).
- Every hotkey can be changed, under Settings > Keys
  ([§390](https://github.com/jessolmstead/greycard/blob/master/docs/notes/390-rebindable-keys.md)).
- The interface scale takes any value from 50% to 300%
  ([§418](https://github.com/jessolmstead/greycard/blob/master/docs/notes/418-the-ui-scale-as-any-percentage.md)).
- Settings is split into five categories, with an About page
  ([§401](https://github.com/jessolmstead/greycard/blob/master/docs/notes/401-settings-in-five-categories.md)).
- A zoom menu on the Fit button: Fit, 50%, 100%, 200%, and 400%
  ([§402](https://github.com/jessolmstead/greycard/blob/master/docs/notes/402-a-zoom-menu-on-fit.md)).
- Easier-to-see scroll bars, with a choice of width
  ([§411](https://github.com/jessolmstead/greycard/blob/master/docs/notes/411-scroll-bars-of-our-own.md)).
- Settings > Editing shows your color profiles and export format in
  one place
  ([§407](https://github.com/jessolmstead/greycard/blob/master/docs/notes/407-the-sticky-choices-listed.md)).
- The vectorscope fits in the panel
  ([§426](https://github.com/jessolmstead/greycard/blob/master/docs/notes/426-the-vectorscope-folds-the-shot-away.md)).
- Ctrl makes fine slider steps, F puts a mat around the picture, and
  a setting opens one section at a time
  ([§397](https://github.com/jessolmstead/greycard/blob/master/docs/notes/397-fine-steps-a-mat-and-one-section-open.md)).
- Keyboard focus fixes in text fields, sliders, and the crop
  ([§391](https://github.com/jessolmstead/greycard/blob/master/docs/notes/391-keys-follow-ups.md)).

### Library

- The export queue has its own view in the library: see what's
  queued, remove frames, and run it
  ([§416](https://github.com/jessolmstead/greycard/blob/master/docs/notes/416-the-export-queue-in-the-grid.md),
  [§430](https://github.com/jessolmstead/greycard/blob/master/docs/notes/430-the-export-queues-view-polished.md)).
- The export sheet lists queued exports, and you can remove one
  ([§409](https://github.com/jessolmstead/greycard/blob/master/docs/notes/409-the-export-queue-listed.md)).
- The grid fits rows to the pictures, so there's less empty space
  ([§417](https://github.com/jessolmstead/greycard/blob/master/docs/notes/417-the-grids-rows-shaped-to-the-pictures.md)).
- Set the grid's thumbnail size as a number
  ([§410](https://github.com/jessolmstead/greycard/blob/master/docs/notes/410-the-grids-cell-by-number.md)).
- Choose a folder to open at start, and hide the filter bar
  ([§403](https://github.com/jessolmstead/greycard/blob/master/docs/notes/403-a-start-folder-and-the-bar-hidden.md)).
- Lightroom catalog import is much faster, shows progress, and
  survives a network drive dropping
  ([§389](https://github.com/jessolmstead/greycard/blob/master/docs/notes/389-the-catalog-import-over-a-share.md)).

### Editing

- **Auto** in the Light section sets a starting exposure and tones in
  one click
  ([§420](https://github.com/jessolmstead/greycard/blob/master/docs/notes/420-an-auto-starting-point-for-the-light.md)).
- Sliders no longer jump when you start dragging, and Shift-drag
  makes fine adjustments
  ([§424](https://github.com/jessolmstead/greycard/blob/master/docs/notes/424-the-sliders-drag-no-jump-and-shift-for-a-fine-drag.md)).
- On a Mac, trackpad scrolling moves sliders and resizes the brush
  in the right direction
  ([§427](https://github.com/jessolmstead/greycard/blob/master/docs/notes/427-shift-and-the-wheel-on-a-mac.md),
  [§432](https://github.com/jessolmstead/greycard/blob/master/docs/notes/432-the-slider-and-natural-scrolling-on-a-mac.md),
  [§437](https://github.com/jessolmstead/greycard/blob/master/docs/notes/437-the-brushs-wheel-under-natural-scrolling.md)).

### Crop

- **Auto level** straightens the picture in one click
  ([§419](https://github.com/jessolmstead/greycard/blob/master/docs/notes/419-a-one-click-straighten.md)).

### Masks

- A mask's white balance can follow the global one
  ([§400](https://github.com/jessolmstead/greycard/blob/master/docs/notes/400-a-masks-white-as-an-offset.md)).

### Retouch

- Fill offers three choices: Patch, Fast, and Best
  ([§429](https://github.com/jessolmstead/greycard/blob/master/docs/notes/429-patch-fast-or-best-for-a-fill.md)).
- A new removal model for Fill handles larger areas and blends in
  better (an optional 5.5 GB download, GPU only)
  ([§406](https://github.com/jessolmstead/greycard/blob/master/docs/notes/406-remove-behind-fill.md),
  [§414](https://github.com/jessolmstead/greycard/blob/master/docs/notes/414-the-remove-past-1024-and-level-matched.md)).
- Fills match the photo's grain, so they no longer look smooth
  ([§398](https://github.com/jessolmstead/greycard/blob/master/docs/notes/398-the-frames-grain-under-a-fill.md)).
- Fills show instantly when you reopen a photo
  ([§425](https://github.com/jessolmstead/greycard/blob/master/docs/notes/425-fills-kept-on-disk.md)).
- Repeated removals are faster on Macs with more memory
  ([§421](https://github.com/jessolmstead/greycard/blob/master/docs/notes/421-the-removes-memory-read-from-the-machine.md)).

### On a Mac

- The app is signed and notarized by Apple, so it opens without a
  security warning, and it now comes as a `.dmg`
  ([§440](https://github.com/jessolmstead/greycard/blob/master/docs/notes/440-the-mac-build-signed-and-notarized.md)).
- AI denoise and the Sky and Subject masks are faster on Apple
  silicon
  ([§422](https://github.com/jessolmstead/greycard/blob/master/docs/notes/422-the-core-ml-provider-in.md)).
- Colors on a Display P3 screen match the export
  ([§428](https://github.com/jessolmstead/greycard/blob/master/docs/notes/428-the-displays-profile-from-colorsync.md)).

### Fixes

- Uncompressed RAFs from the X-T5, X-H2, and other X-Trans 5 HR
  cameras open again
  ([§435](https://github.com/jessolmstead/greycard/blob/master/docs/notes/435-a-raf-is-judged-whole-by-its-header.md),
  [§439](https://github.com/jessolmstead/greycard/blob/master/docs/notes/439-a-raf-is-judged-by-its-last-cropped-row.md)).
- AI denoise no longer crashes on graphics cards with 4 GB
  ([§431](https://github.com/jessolmstead/greycard/blob/master/docs/notes/431-the-denoisers-tile-from-the-cards-memory.md)).
- Heavy sharpening no longer crashes the GPU driver
  ([§412](https://github.com/jessolmstead/greycard/blob/master/docs/notes/412-gpu-passes-under-the-watchdog.md)).
- A network drive dropping no longer crashes the library
  ([§394](https://github.com/jessolmstead/greycard/blob/master/docs/notes/394-the-index-pass-maps-nothing.md)).
- Laptops with two GPUs use the faster one
  ([§392](https://github.com/jessolmstead/greycard/blob/master/docs/notes/392-the-discrete-gpu-by-default.md)).
- On Windows, greycard recovers from a GPU driver crash at startup
  ([§395](https://github.com/jessolmstead/greycard/blob/master/docs/notes/395-a-start-marker-for-a-driver-that-dies.md)).
- Unedited ORF files show in the lightbox
  ([§393](https://github.com/jessolmstead/greycard/blob/master/docs/notes/393-the-lightbox-shows-every-raw.md)).
- Camera profiles are found for bodies sold under another name, such
  as the EOS 850D and Rebel T8i
  ([§423](https://github.com/jessolmstead/greycard/blob/master/docs/notes/423-camera-profiles-by-the-bodys-other-names.md)).
- Fixed-lens cameras and phones get lens corrections
  ([§413](https://github.com/jessolmstead/greycard/blob/master/docs/notes/413-a-compacts-lens-from-the-body.md)).
- The histogram and scopes are correct when a monitor profile is in
  use
  ([§388](https://github.com/jessolmstead/greycard/blob/master/docs/notes/388-the-scopes-read-the-export-not-the-monitors-table.md)).
- Clicking to close a menu no longer zooms the picture
  ([§396](https://github.com/jessolmstead/greycard/blob/master/docs/notes/396-the-click-that-closes-a-menu.md)).

## 0.8.1, 2026-10-21

Fixed the 0.8.0 Linux package's AI library, which would not load on
a current glibc (Arch, CachyOS, Fedora), so the masks, the denoiser,
and the fill did nothing. Switching frames is faster, the fill works
at full resolution, and the sliders and tools have keys. Also an
interface scale setting, and the model downloads no longer trust the
emSign intermediates the browsers dropped.

### Install

- A Windows on ARM package, `aarch64-windows.zip`. Nobody has run it
  on a real machine yet; its AI features run on the CPU
  ([§372](https://github.com/jessolmstead/greycard/blob/master/docs/notes/372-a-windows-on-arm-package.md))

### The window

- After clicking a slider: arrows or + and - nudge it, Shift
  for more, comma and period move to the next slider, Tab between
  typed values, Escape lets go
  ([§383](https://github.com/jessolmstead/greycard/blob/master/docs/notes/383-keys-for-the-sliders.md))
- Hotkeys: R crops, W picks the white balance, M and Shift+M start a Linear or
  Radial mask. In the lightbox, J shows the badges
  ([§385](https://github.com/jessolmstead/greycard/blob/master/docs/notes/385-keys-for-the-tools-and-the-lightboxs-badges.md))
- A first open is 0.7 s quicker on eight cores or fewer: the lens
  correction runs on the GPU
  ([§386](https://github.com/jessolmstead/greycard/blob/master/docs/notes/386-the-lens-correction-on-the-gpu.md))
- Going back to a frame costs a fraction of a second: recent bases
  stay in memory, under a budget set by the machine's RAM
  ([§378](https://github.com/jessolmstead/greycard/blob/master/docs/notes/378-a-shelf-of-recent-bases.md))
- The next and previous frames are developed while you look, so a
  shoot steps in about half a second a frame. The prefetch follows
  the filter and sort, and gives way to anything you ask for
  ([§379](https://github.com/jessolmstead/greycard/blob/master/docs/notes/379-the-neighbors-prefetched-onto-the-shelf.md))
- **Scale** in Settings draws the interface at 125% to 200%, from the
  next start
  ([§377](https://github.com/jessolmstead/greycard/blob/master/docs/notes/377-a-ui-scale-setting-applied-at-the-next-start.md))
- Without a GPU the editor opens and develops on the CPU, slowly,
  instead of failing at start
  ([§374](https://github.com/jessolmstead/greycard/blob/master/docs/notes/374-a-no-gpu-mode.md))

### Retouch

- The fill works at the frame's own pixels, in a window up to 1024 a
  side, instead of a 512 square stretched back. A new export of the
  same LaMa, fetched on first use
  ([§382](https://github.com/jessolmstead/greycard/blob/master/docs/notes/382-lama-at-the-frames-resolution.md))

### Export

- `greycard-ui FOLDER --export OUT/ --all` exports every frame under
  its own edit; `--exposure`, `--develop-temperature`, and `--agx`
  apply to all
  ([§376](https://github.com/jessolmstead/greycard/blob/master/docs/notes/376-export-a-whole-folder-with-all.md))

### Fixes

- The packaged ONNX Runtime loads on Linux with glibc 2.41 or later;
  it was linked asking for an executable stack, which glibc refuses
  ([§387](https://github.com/jessolmstead/greycard/blob/master/docs/notes/387-no-executable-stack-in-onnx-runtime.md))
- `greycard develop --tint -4` parses; only `--tint=-4` did
- The `._` files macOS leaves beside raws, and every dot-named file,
  are no longer listed as unreadable pictures
  ([§381](https://github.com/jessolmstead/greycard/blob/master/docs/notes/381-hidden-files-are-no-frames.md))
- A Lightroom import with a "NaN" setting no longer writes a sidecar
  the editor refuses. Sidecars, collections, and the roots list are
  synced before the rename, so a crash leaves the old file, not an
  empty one
  ([§373](https://github.com/jessolmstead/greycard/blob/master/docs/notes/373-a-number-that-is-not-finite-and-a-sync-before-the-rename.md))
- An imported Lightroom preset no longer takes its profile's Look
  block as settings. Fuzzing the parsers also fixed four ways a
  sidecar, preset, or XMP could be misread
  ([§375](https://github.com/jessolmstead/greycard/blob/master/docs/notes/375-fuzzing-at-the-boundaries.md))

## 0.8.0, 2026-10-18

A Lightroom Classic catalog comes across whole: its folders as roots,
its edits as sidecars, its ratings, labels, flags, and collections as
ours, and a capture time corrected there kept. The window is two
views, Library and Loupe, with Cull and Develop as the Loupe's modes.
Stacks, keywords and a title typed in the window, a capture time
shift, a sort for the grid, RawTherapee profiles read beside the
raws, Landscape masks, a person picked once given to every picture,
Fujifilm X-Trans finished, a Linux AppImage, and a round of fixes
from the testers. Sidecars written by this build are refused by 0.7.x.

### Culling and the window

- Clarified Library vs Loupe view with a persistent toggle in the top left.
  Cull mode is now in the right panel and allows viewing embedded previews
  or developed frames.
  ([§359](https://github.com/jessolmstead/greycard/blob/master/docs/notes/359-two-views-and-two-modes.md))
- The grid header's Loupe button is gone; the switch at the top of
  the left pane is the one way between the views, with Enter and a
  double-click on a frame as before
  ([§371](https://github.com/jessolmstead/greycard/blob/master/docs/notes/371-one-way-between-the-views.md))
- Ctrl+A selects every frame shown, in the strip, the grid and the
  lightbox
  ([§367](https://github.com/jessolmstead/greycard/blob/master/docs/notes/367-ctrl-a-selects-every-frame-shown.md))

### Library

- Stacks: select frames of one folder and press Ctrl+G to put them
  behind one frame, with the count on a badge. S opens a stack,
  Shift+S makes a frame the top, Ctrl+Shift+G takes frames out, and
  Compare stack shows the members side by side
  ([§334](https://github.com/jessolmstead/greycard/blob/master/docs/notes/334-stacks.md))
- A camera's JPEG beside its raw is one frame, marked +JPEG: one
  rating, one move, one delete. A setting lists them apart again
  ([§332](https://github.com/jessolmstead/greycard/blob/master/docs/notes/332-raw-jpeg-pairs.md))
- A Lightroom Classic catalog imports from the window: Import a
  Lightroom catalog... under the grid's Import, a sheet that asks where
  each folder lives now, shows what the import would do, then writes.
  Ratings, flags, labels, keywords, captions, develop settings, crops,
  virtual copies, collections, smart collections on a camera or lens,
  and stacks come across; the same from the command line
  ([§329](https://github.com/jessolmstead/greycard/blob/master/docs/notes/329-importing-a-lightroom-catalog-part-1-the-command.md),
  [§337](https://github.com/jessolmstead/greycard/blob/master/docs/notes/337-importing-a-lightroom-catalog-part-2-the-sheet-the-crop-the-camera-rules-and-the-stacks.md))
- RawTherapee `.pp3` profiles beside the raws come in: rank, label
  and trash mark, and the edits that have a place here as one history
  step. A folder holding profiles is offered the import once when it
  opens, with the command's report on a sheet; frames developed or
  culled here are left alone unless you say so, and a camera JPEG
  never takes its raw's profile. The same from the command line
  ([§328](https://github.com/jessolmstead/greycard/blob/master/docs/notes/328-importing-rawtherapee-profiles.md),
  [§340](https://github.com/jessolmstead/greycard/blob/master/docs/notes/340-importing-rawtherapee-profiles-part-2-the-offer-the-sheet-and-the-aberration-by-hand.md))
- A Kind row in the filter bar (Raw, JPEG, PNG, TIFF) when a folder
  mixes them; `kind:raw` works in the field too
  ([§326](https://github.com/jessolmstead/greycard/blob/master/docs/notes/326-a-files-kind-as-a-facet-and-a-term.md))
- Import: Add in place adds any folder, with its subfolders, to the
  library where it is and opens it, beside the card copy, which is
  unchanged; the Folders pattern's new `{folder}` keeps a copied job's
  subfolders, and a copy that could not read a folder says so and
  exits 2
  ([§347](https://github.com/jessolmstead/greycard/blob/master/docs/notes/347-three-things-a-tester-did-on-every-frame.md))
- A sort for the grid: the arrow button at the right of the filter
  bar picks capture time, name, rating or date edited, oldest or
  newest first, and the header says which. Remembered per view. A
  single folder opens by name, as the camera numbered it; several
  roots by capture time, so two bodies' frames interleave; a
  collection keeps its hand order until you pick one. The strip,
  culling, the lightbox and `greycard library list --sort` follow the
  same order
  ([§339](https://github.com/jessolmstead/greycard/blob/master/docs/notes/339-a-sort-order-for-the-grid.md))
- A METADATA section on the Develop tab, under CULLING when culling,
  and beside the grid: a Title and a Keywords field, typed words
  completed from the library's own, written to the sidecar and the
  XMP over the whole selection as a rating is
  ([§350](https://github.com/jessolmstead/greycard/blob/master/docs/notes/350-keywords-and-a-title-typed-in-the-window.md))
- One Import... button in the left pane, with a menu: From a card or
  folder..., or A Lightroom catalog...
  ([§353](https://github.com/jessolmstead/greycard/blob/master/docs/notes/353-one-import-button.md))
- Shift capture time... in the frame menu: a selection moved by a
  typed difference, or one frame set to a time and the rest moved
  with it, for a second body whose clock was off. The sort by
  capture time and the Day chips follow; the export's EXIF and the
  XMP carry the corrected time; Clear shift goes back to the camera's
  ([§354](https://github.com/jessolmstead/greycard/blob/master/docs/notes/354-the-capture-time-shifted.md)).
  A capture time corrected in Lightroom comes across the catalog
  import as that shift
  ([§355](https://github.com/jessolmstead/greycard/blob/master/docs/notes/355-a-capture-time-corrected-in-lightroom.md))

### Editing

- The tone curve's black and white points slide along their edges:
  the black point dragged right sets the input black, the white point
  dragged left the input white, and the tones past them take that
  end's value. A click past a slid end adds no point, and an end's In
  can be typed. Issue 28
  ([§362](https://github.com/jessolmstead/greycard/blob/master/docs/notes/362-the-curves-ends-slide-along-their-edges.md))
- Point at the picture and the scopes show that spot: its R, G, B and
  luma levels at the top of the scope, lines through them on the
  histogram, a dot per channel at its column on Wave and Parade, and a
  ring on Vector, to see a cheek against the skin line
  ([§349](https://github.com/jessolmstead/greycard/blob/master/docs/notes/349-the-color-under-the-pointer-on-the-scopes.md))
- A Sync button at the top of the develop panel whenever several
  frames are selected, and the frame menu's paste and sync named for
  the frames they go onto. The sync sheet can shift Temperature, Tint
  and Exposure instead of setting them: each frame moves from its own
  value by the open frame's difference from its as-shot light, as
  Lightroom's Quick Develop does
  ([§346](https://github.com/jessolmstead/greycard/blob/master/docs/notes/346-batch-edits-the-keys-and-the-library-found-without-a-key.md))
- A keys sheet (? or Help > Keys) made from the keys the editor
  binds, searchable, and a Help button with the user guide. Library
  and Develop buttons at the top of the left pane switch between the
  grid and one frame, as G does
  ([§346](https://github.com/jessolmstead/greycard/blob/master/docs/notes/346-batch-edits-the-keys-and-the-library-found-without-a-key.md))
- The crop opens at the frame's own shape on a frame not yet cropped;
  Settings has the choice of Original, Last used (kept from one session
  to the next) or Free. Temperature and Tint are live under As shot and
  show the camera's white: moving either turns As shot off by itself, a
  double-click puts that slider back to the camera's value, and As shot
  puts both back
  ([§347](https://github.com/jessolmstead/greycard/blob/master/docs/notes/347-three-things-a-tester-did-on-every-frame.md))
- Presets: Import... takes several `.xmp` or `.gcp` files at once and
  says what a Lightroom preset could not bring (masks, mostly)
  ([§330](https://github.com/jessolmstead/greycard/blob/master/docs/notes/330-importing-presets-from-the-window.md))
- Rest the pointer on a look in the list to see it on the picture;
  move off and the kept look returns. A click keeps it
  ([§327](https://github.com/jessolmstead/greycard/blob/master/docs/notes/327-a-look-previewed-under-the-pointer.md))
- A "Proof: sRGB" pill on the picture while the soft proof is on; a
  click on it, or S, turns the proof off. The gamut warning is off
  until you switch it on in SOFT PROOF
  ([§352](https://github.com/jessolmstead/greycard/blob/master/docs/notes/352-the-soft-proof-named-on-the-picture.md))

### Export

- Adobe RGB as an export space beside sRGB, Display P3 and Rec.2020,
  with its own gamma in the file and the profile; the soft proof offers
  it too
  ([§336](https://github.com/jessolmstead/greycard/blob/master/docs/notes/336-adobe-rgb-as-an-export-space-and-a-curve-per-space.md))

### Masks

- Landscape: a button beside Sky runs the sky model once and offers
  what it found, largest first: Water, Foliage, Mountain, Building and
  Sky. Each is a mask edged from the picture; Foliage keeps off a
  found sky. A true sky above a sea of cloud that the Sky gate refused
  now passes
  ([§335](https://github.com/jessolmstead/greycard/blob/master/docs/notes/335-the-landscape-masks-as-built.md))
- Sky over a sea of cloud or flat overcast no longer shows square
  holes and stepped plateaus: a sure sky's noisy pixels and the
  unlabeled pockets inside it are held up, never a thing of another
  hue. Sky masks are made again once, and a frame edited with a Sky,
  Landscape or People mask gets its thumbnail remade once
  ([§345](https://github.com/jessolmstead/greycard/blob/master/docs/notes/345-the-sky-matte-over-a-diluted-map-the-sure-sky-held-and-its-pockets.md))
- People: after a paste or sync of a People mask onto several
  pictures, clicking the person on one of them offers "Use this person
  on all N pictures". Each other picture is looked at on its own and
  gets a history step of its own; where the person is not found it
  keeps asking, and the status line says how many
  ([§357](https://github.com/jessolmstead/greycard/blob/master/docs/notes/357-use-this-person-on-all-the-pictures.md))
- On a processor without AVX2, where greycard's own ONNX Runtime
  cannot load, the first AI feature offers to download Microsoft's
  CPU-only build of it, 9 MB on Linux and 79 MB on Windows, under its
  MIT license. Once it is in, the models run on the CPU, slower, and
  the status lines say so. `greycard models --fetch onnxruntime` does
  the same from the command line
  ([§358](https://github.com/jessolmstead/greycard/blob/master/docs/notes/358-microsofts-onnx-runtime-where-ours-cannot-run.md))
- Sky on a frame wider than 6144 pixels, the 100 MP bodies and the
  45 MP ones as shot, gets a raster twice as wide, so twigs, wires and
  leaf rims against the sky lose the light rim they had at 1:1.
  Smaller frames are unchanged
  ([§360](https://github.com/jessolmstead/greycard/blob/master/docs/notes/360-a-wider-sky-raster-for-the-large-frames.md))

### Cameras

- Fujifilm X-Trans raws get the hot pixel repair, Denoise and the
  chromatic aberration correction, which reads the mosaic exactly and
  runs a fifth faster than its first build. The learned denoiser is
  still not on X-Trans
  ([§331](https://github.com/jessolmstead/greycard/blob/master/docs/notes/331-x-trans-step-2-noise-hot-pixels-and-chromatic-aberration.md),
  [§343](https://github.com/jessolmstead/greycard/blob/master/docs/notes/343-x-trans-ca-the-read-the-vote-and-the-green-that-limits-both.md))
- "Fit this camera's look" on a folder on a network share surveys the
  cameras in seconds rather than minutes, reading only the ends of
  each CR3 and RAF, and says how far it has got. macOS `._` files
  beside raws are skipped
  ([§324](https://github.com/jessolmstead/greycard/blob/master/docs/notes/324-the-camera-matchs-survey-over-a-network-share.md))
- Each camera body gets a default exposure of its own, measured
  against its camera's JPEG over the library: the Fujifilm GFX 100S II
  opened about a third of a stop brighter than the Canons and now
  opens at 0.52 stops instead of 0.8; every other body is unchanged to
  the bit. Older edits keep their brightness. Sidecars written by this
  build are refused by 0.7.x, and the thumbnails of edited frames are
  remade once
  ([§348](https://github.com/jessolmstead/greycard/blob/master/docs/notes/348-the-baseline-per-body.md))
- A Lightroom import lands closer to Lightroom's own render: the
  Fujifilm GFX 100S II came in about a stop bright, measured from a
  catalog's exports and now corrected per body on import, and the
  Shadows slider's mapping is fitted from the same exports. A
  measurement for us, `greycard-ui --measure-lightroom`, compares the
  imported edits against the exports, and `--fit-lightroom` proposes
  the mapper's scales from them
  ([§333](https://github.com/jessolmstead/greycard/blob/master/docs/notes/333-measuring-the-lightroom-mapper-against-its-exports.md),
  [§342](https://github.com/jessolmstead/greycard/blob/master/docs/notes/342-fitting-the-lightroom-mapper-to-its-exports-the-bodys-stop-and-what-the-sliders-would-not-give.md))

### Install

- A Linux AppImage beside the tarball: make it executable and run it.
  It needs the kernel's FUSE, or `--appimage-extract-and-run`;
  `--cli` as the first argument runs the command line. The glibc
  floor is the tarball's. The Linux tarball no longer needs liblcms2
  on the system, since lcms2 is now built in, as on macOS and Windows
  ([§369](https://github.com/jessolmstead/greycard/blob/master/docs/notes/369-a-linux-appimage-beside-the-tarball.md))

### Fixes

- Moving between frames no longer flashes the last picture far too
  contrasty, or dark and flat, until the develop lands. The picture
  still on screen was drawn through the new frame's kind of rendering
  and under the new frame's edit, and a frame come back to never put
  its own camera picture up; each now keeps its own. The droppers wait
  for the frame's own develop instead of reading the old picture
  ([§364](https://github.com/jessolmstead/greycard/blob/master/docs/notes/364-the-picture-on-screen-keeps-its-own-kind-and-look.md))
- The window no longer dies when its surface is reconfigured while
  the develop is on the GPU. A resize or a tiling compositor's own
  reconfigure during a white balance or demosaic change, which remake
  the base, hit a race in wgpu's surface configure and took the window
  down with "Failed to wait for GPU to come idle"; the error is now
  caught, the surface configured again at once, and the scopes' read
  back made again if the race dropped it. Issue 27
  ([§363](https://github.com/jessolmstead/greycard/blob/master/docs/notes/363-the-surface-reconfigured-under-the-worker.md))
- A Lightroom preset's Tint came in backwards and too small, a
  magenta cast where green was meant
  ([§325](https://github.com/jessolmstead/greycard/blob/master/docs/notes/325-lightrooms-tint-came-in-backwards.md))
- greycard starts on processors without AVX2 or BMI2 (an Ivy Bridge
  i5, issue #23). The ONNX Runtime it ships is now loaded the first
  time a model runs, not at exec, and on a processor that cannot run
  it the AI features are off with a line saying why, everything else
  as before. The binaries shrink by 26 MB each; a build from source
  makes the runtime with `scripts/ort-dylib.sh`
  ([§338](https://github.com/jessolmstead/greycard/blob/master/docs/notes/338-onnx-runtime-at-first-use-and-the-processors-it-cannot-run-on.md))
- Open folder and every other file chooser work on a Linux session
  with no desktop portal, such as i3 started bare: greycard uses
  zenity or kdialog instead, and with neither it says what is missing
  and what to install
  ([§346](https://github.com/jessolmstead/greycard/blob/master/docs/notes/346-a-file-chooser-without-a-portal.md))
- On Linux the menu entry starts greycard when `~/.local/bin` is not
  on the session's PATH, as under a window manager started from
  `startx`: install.sh writes the editor's full path into it
  ([§347](https://github.com/jessolmstead/greycard/blob/master/docs/notes/347-the-desktop-entry-runs-the-editor-by-its-path.md))

## 0.7.0, 2026-10-15

Versions: a second edit of the same raw, beside the first in the strip,
with its own history and export. Collections and smart collections, a
lightbox, a mask with its own Detail, Fujifilm X-Trans raws, a border
at export, and a round of fixes from the first testers. Sidecars
written by this build are refused by 0.6.x.

### Versions

- New version (Ctrl+' or the frame menu) puts a copy of a frame's edit
  beside it in the strip and the grid, with its own thumbnail and
  history; rating, flag and label stay the file's. Rename, Swap with
  the original and Delete version in the menu
  ([§317](https://github.com/jessolmstead/greycard/blob/master/docs/notes/317-virtual-copies-part-2-the-index-and-the-window.md))
- Compare versions shows the original and its versions side by side
  in culling; Delete on a tile removes that version
  ([§320](https://github.com/jessolmstead/greycard/blob/master/docs/notes/320-virtual-copies-part-3-compare.md))
- A version can be put in a collection on its own
  ([§319](https://github.com/jessolmstead/greycard/blob/master/docs/notes/319-virtual-copies-part-5-collections.md))
- A version exports as `<name>-<version>.<ext>`; headless `--export`
  takes `--version-name`
  ([§313](https://github.com/jessolmstead/greycard/blob/master/docs/notes/313-virtual-copies-part-4-the-version-s-name-in-the-export.md))
- Sidecars are at schema 5 and are refused by 0.6.x
  ([§312](https://github.com/jessolmstead/greycard/blob/master/docs/notes/312-virtual-copies-part-1-the-edit-crate.md))

### Culling and the grid

- A lightbox: L over the grid, a collection or the picks shows the
  frames as edited on a dark surround, two to six across
  ([§307](https://github.com/jessolmstead/greycard/blob/master/docs/notes/307-the-lightbox.md))

### Library

- Collections: gather frames from anywhere in the library with B or the
  frame menu, drag to reorder; a frame stays in through a move. The
  filter bar's Save... keeps a filter as a smart collection
  ([§304](https://github.com/jessolmstead/greycard/blob/master/docs/notes/304-collections-and-smart-collections-built.md))
- Forget missing: drop a collection's references whose files are gone
  for good
  ([§310](https://github.com/jessolmstead/greycard/blob/master/docs/notes/310-forget-missing-built.md))
- The first pass over each folder after the update reads every raw once
  more, to learn its sensor's pattern
  ([§322](https://github.com/jessolmstead/greycard/blob/master/docs/notes/322-x-trans-step-1-markesteijns-demosaic.md))

### Cameras

- Fujifilm X-Trans raws open and develop, with Markesteijn's demosaic.
  Denoising, hot pixel repair and chromatic aberration correction are
  not on X-Trans yet
  ([§322](https://github.com/jessolmstead/greycard/blob/master/docs/notes/322-x-trans-step-1-markesteijns-demosaic.md))

### Masks

- A mask has its own Detail: Texture, Clarity and Dehaze beside its
  Light and Color
  ([§302](https://github.com/jessolmstead/greycard/blob/master/docs/notes/302-detail-in-a-mask-built.md))
- The Adjustments list stays pinned above the Masks tab's sections
  ([§300](https://github.com/jessolmstead/greycard/blob/master/docs/notes/300-the-adjustments-list-stays-pinned.md))

### Editing

- Highlights reaches into the upper midtones the way Lightroom's does,
  and Whites pivots from the frame's median. A stored highlights or
  whites opens a little differently
  ([§315](https://github.com/jessolmstead/greycard/blob/master/docs/notes/315-highlights-and-whites-by-the-frames-own-range.md))
- Tooltips on the icon-only buttons
  ([§311](https://github.com/jessolmstead/greycard/blob/master/docs/notes/311-a-word-at-the-pointer.md))
- A snapshot's row has restore and rename icons; double-click renames
  ([§305](https://github.com/jessolmstead/greycard/blob/master/docs/notes/305-a-snapshots-row-says-what-a-click-does.md))

### Export

- A border at export: width, and white, grey, black or the picture's
  own mean (#19)
  ([§314](https://github.com/jessolmstead/greycard/blob/master/docs/notes/314-a-border-at-export.md))
- The export sheet names the folder it will write to, with a Choose
  button; Export writes there with no dialog (#22)
  ([§301](https://github.com/jessolmstead/greycard/blob/master/docs/notes/301-the-export-sheet-names-its-folder.md))

### Fixes

- The window opens no taller than its screen, so the export sheet's
  buttons stay in reach on a laptop
  ([§306](https://github.com/jessolmstead/greycard/blob/master/docs/notes/306-the-window-opens-no-taller-than-its-screen.md))
- A rating, flag or label key that hides the frame behind the filter
  says so on the status line
  ([§305](https://github.com/jessolmstead/greycard/blob/master/docs/notes/305-a-snapshots-row-says-what-a-click-does.md))
- The brush and the retouch patch no longer resize a dozen times per
  touchpad scroll
  ([§303](https://github.com/jessolmstead/greycard/blob/master/docs/notes/303-the-brush-and-the-patch-size-by-the-wheels-accumulated-delta.md))
- A two-finger touchpad scroll pans the picture; a wheel click zooms a
  step; Ctrl and a scroll zooms smoothly; a trackpad pinch zooms (#17)
  ([§299](https://github.com/jessolmstead/greycard/blob/master/docs/notes/299-a-two-finger-scroll-over-the-picture-pans.md))
- A scroll over an open sheet no longer zooms the picture behind it
  (#21)
  ([§298](https://github.com/jessolmstead/greycard/blob/master/docs/notes/298-a-sheet-keeps-the-wheel.md))
- A drag anywhere on a radial or linear mask moves it (#16)
  ([§297](https://github.com/jessolmstead/greycard/blob/master/docs/notes/297-a-drag-on-a-masks-body-moves-the-mask.md))
- The color mixer's dropper puts itself down after one pick (#20)
  ([§296](https://github.com/jessolmstead/greycard/blob/master/docs/notes/296-the-mixers-dropper-is-one-pick.md))

## 0.6.0, 2026-10-10

The strip and the grid show each frame as edited, made in the background
for frames edited without being opened. The copy settings and preset
sheets offer more granularity, and Check/Uncheck all. A tint cools or warms
without turning hues through green and magenta, and a mask keeps its
own white balance. A wide round of bug fixes.

### Culling and the grid

- An edited frame shows its edit in the strip, the grid, the cull loupe
  and compare; a frame reset to the default shows the
  camera's picture again
  ([§278](https://github.com/jessolmstead/greycard/blob/master/docs/notes/278-thumbnails-from-the-edit-part-one.md))
- A frame edited without being opened (a sync, a preset, or a paste over
  the selection, a save joined from another machine, a folder opened
  with its edits on disk) gets its edit's picture in the strip and the
  grid from a reduced develop in the background, held off while you
  work on an open frame; a frame on an offline root shows its own
  edit's picture by the key the index keeps
  ([§285](https://github.com/jessolmstead/greycard/blob/master/docs/notes/285-thumbnails-from-the-edit-part-two.md))
- A pencil on a grid tile or strip cell marks an edited frame
  and a second mark one that has been exported
  ([§276](https://github.com/jessolmstead/greycard/blob/master/docs/notes/276-marks-for-edited-and-exported-frames.md))
- Cull mode shows the shot's metadata
  ([§274](https://github.com/jessolmstead/greycard/blob/master/docs/notes/274-the-shot-lines-in-cull-mode-and-the-export-choosers-memory.md))

### Color and editing

- The Look section sits at the top of the Develop tab, above White
  balance, since it's typically set first
- Fixed issues with the Tint tool
  ([§286](https://github.com/jessolmstead/greycard/blob/master/docs/notes/286-a-tint-is-a-blend-not-a-turn.md))
- The Tint section has an on/off switch, globally and in a mask, as
  every other section has; off keeps the hue and amount
  ([§294](https://github.com/jessolmstead/greycard/blob/master/docs/notes/294-the-tint-has-a-switch.md))

### Masks

- Improvements to Whole Person masking accuracy
  ([§279](https://github.com/jessolmstead/greycard/blob/master/docs/notes/279-whole-persons-edge-from-subjects-matte.md))
- A mask's overlay turns off by itself when a slider in the mask's look
  moves, so the edit is seen; feather, range, invert and the brush keep
  it showing
  ([§277](https://github.com/jessolmstead/greycard/blob/master/docs/notes/277-the-overlay-steps-aside-for-a-look-edit.md))
- A mask's white balance keeps its temperature and tint while its switch
  is off, so the switch compares the mask's light with the global's; a
  double-click resets them to global
  ([§283](https://github.com/jessolmstead/greycard/blob/master/docs/notes/283-a-masks-white-balance-keeps-its-light-while-off.md))

### Crop

- A Draw button in the Crop section: press it and the next drag anywhere
  on the picture draws a fresh crop held to the aspect, so a crop at the
  full frame can be redrawn without shrinking it first; Alt and a drag
  inside the crop does the same where the desktop leaves Alt free
  ([§295](https://github.com/jessolmstead/greycard/blob/master/docs/notes/295-a-draw-button-for-the-crop-and-alt-to-draw-inside-it.md))

### Presets and copying

- The copy settings sheet and the preset sheet list each section as a
  heading with its sliders under it (Detail: Texture, Clarity, Dehaze;
  Light: the six; the mixer's bands; each curve), so one slider is
  copied alone, with Check all and Uncheck all; "Adjustments" is now
  Masks, the frame's masks are listed by name each with its own check,
  and the pasted masks replace the target's or join them. Presets with
  parts or joining masks are new keys in the file; older builds read
  such a preset as its whole sections only
  ([§288](https://github.com/jessolmstead/greycard/blob/master/docs/notes/288-parts-single-masks-and-check-all-on-the-copy-settings-sheet.md))
- The copy settings and preset sheets work from the keyboard: Tab to a
  check, Space or Return to turn it, Escape to leave
  ([§288](https://github.com/jessolmstead/greycard/blob/master/docs/notes/288-parts-single-masks-and-check-all-on-the-copy-settings-sheet.md))

### Export

- The export chooser opens where the last export went, in the same
  session and after a restart; a preset with its own subfolder still
  wins
  ([§274](https://github.com/jessolmstead/greycard/blob/master/docs/notes/274-the-shot-lines-in-cull-mode-and-the-export-choosers-memory.md))

### Under the hood

- `cargo audit` runs in CI and weekly, every third-party Action is
  pinned by commit hash, and a test pins the import's names from a
  file's own data inside the destination
  ([§272](https://github.com/jessolmstead/greycard/blob/master/docs/notes/272-security-chores-the-audit-the-imports-names-and-the-pins.md))

### Fixes

- Color grading: clicking a wheel or its name makes it the active one,
  marked by a ring and its name in the accent color, and the Hue and
  Strength sliders follow it; they used to stay on the last wheel
  dragged. History rows name the wheel that moved
  ([§293](https://github.com/jessolmstead/greycard/blob/master/docs/notes/293-the-gradings-sliders-follow-the-chosen-wheel.md))
- Fixed a bug when pasting a mask onto another frame
  ([§292](https://github.com/jessolmstead/greycard/blob/master/docs/notes/292-a-learned-masks-raster-belongs-to-the-frame-it-was-made-on.md))
- The Crop tab's Portrait switch means one thing, the crop is tall, on
  every photo and under Original too; a ratio picked on a photo shot on
  end starts tall, and toggling the switch keeps the crop's area, so
  toggling twice gives back the crop you had instead of a smaller one
  ([§291](https://github.com/jessolmstead/greycard/blob/master/docs/notes/291-the-portrait-switch-follows-the-frame-and-a-toggle-keeps-the-crop.md))
- A snapshot can be restored after it is taken: typing its name ends
  with a click anywhere else, so the row goes back to being a button;
  it used to stay in naming mode until Enter, taking every later click
  as a rename
  ([§290](https://github.com/jessolmstead/greycard/blob/master/docs/notes/290-a-new-snapshots-name-ends-with-a-click-away.md))
- Clicking back in the History panel keeps the rows above the click,
  and a click on a greyed row goes forward to it every time; a jump that
  needed no new develop used to leave the newer state's masks and look
  behind, and the next save cut the rows above
  ([§289](https://github.com/jessolmstead/greycard/blob/master/docs/notes/289-a-history-click-keeps-the-rows-above-it.md))
- A mouse wheel's click on a slider is one step every click; it used to
  alternate one step and two, so Exposure moved by 0.05 then 0.10
  ([§284](https://github.com/jessolmstead/greycard/blob/master/docs/notes/284-a-wheel-click-on-a-slider-is-one-step.md))
- A mask's curve editor shows its histogram as soon as the mask is
  chosen, and the global editor keeps its own on the way back to the
  Develop tab; both stood empty until a slider or a point was touched
  ([§282](https://github.com/jessolmstead/greycard/blob/master/docs/notes/282-a-masks-curve-editor-has-its-histogram-when-shown.md))
- Quitting while culling no longer writes the panel's edit onto the
  frame under the loupe (a frame culled from launch got the default
  edit as a new state; a frame culled to after developing another got
  that frame's edit), and an export asked for just before culling
  starts takes each frame's own edit
  ([§280](https://github.com/jessolmstead/greycard/blob/master/docs/notes/280-a-quit-from-culling-records-nothing-from-the-panel.md))
- A frame followed onto its archive copy while its own disk is away
  keeps its last edit at quit: the copy is written before the editor
  ends, waiting at most five seconds, and a write that cannot finish
  is noted for the next window
  ([§275](https://github.com/jessolmstead/greycard/blob/master/docs/notes/275-a-followed-frames-save-at-the-quit.md))
- Picking the person for a People part while zoomed in no longer sends
  the view back to Fit; it read as the mask resetting the view when it
  landed ([§271](https://github.com/jessolmstead/greycard/blob/master/docs/notes/271-a-person-picked-on-a-zoomed-view-keeps-the-view.md))

## 0.5.0, 2026-10-09

Improvements for portrait editing: People masks are introduced, including parts.
Texture, Clarity, and Dehaze run fast on the GPU. Camera match is extended
to Nikon, Sony, and Panasonic.

### Culling and the grid

- A scroll bar under the filmstrip showing where you
  are in the folder and dragging there; Home and End go to the first
  and last frame in the filmstrip and the grid, and Shift+Home and
  Shift+End select the run to that end ([§255](https://github.com/jessolmstead/greycard/blob/master/docs/notes/255-the-strips-scroll-bar-and-home-and-end.md))

### Color and editing

- **Rename…** in the Look section renames a look's files and the name
  in every edit, preset and snapshot that uses it
  ([§257](https://github.com/jessolmstead/greycard/blob/master/docs/notes/257-renaming-a-look.md))

### Masks

- **People**: a mask of a whole person or a part of one, picked from a
  menu: face, facial skin, eyebrows, eyes, iris, lips, teeth, skin,
  hair, hands, and clothing. On a picture of
  several people you click the one you mean, or All people; pasted
  onto another picture, the mask finds the same person by their
  clothes, hair and skin, and asks when it isn't sure or they aren't
  there. The model, about 1 GB, downloads on first use ([§263](https://github.com/jessolmstead/greycard/blob/master/docs/notes/263-the-people-masks-editor-side-as-built.md))

### Camera match

- Adds a progress bar when running camera match
  ([§258](https://github.com/jessolmstead/greycard/blob/master/docs/notes/258-a-bar-on-the-camera-match-run.md))
- A fitted look no longer turns a picture's color noise into blotches
  of lightness, the "deep-fried" look on bark, fabric and skin; a look
  fitted before gives a warning in the Look section, with a Refit button
  ([§260](https://github.com/jessolmstead/greycard/blob/master/docs/notes/260-the-camera-match-keeps-lightness-off-chroma.md))
- **Fit this camera's look…** now reads Nikon, Sony and Panasonic
  raws too, grouping them by Picture Control, Creative Style or Photo
  Style; a frame shot in a scene, auto or effect mode, or with a
  setting greycard can't read, is left out of every group
  ([§265](https://github.com/jessolmstead/greycard/blob/master/docs/notes/265-nikon-sony-and-panasonic-styles-for-the-camera-match.md))

### Export

- With a subfolder typed, the export button says where the files go
  ("Export to edited", "Export 3 frames to edited") instead of
  "Choose file...", a line under the field confirms it, and a name
  the export would refuse disables the button and says why ([§262](https://github.com/jessolmstead/greycard/blob/master/docs/notes/262-export-names-and-the-subfolder-button.md))
- A name already taken gets -1, -2 before the extension, in exports
  and imports, instead of " (2)"; a name that already ends in a
  number, like DSC-0042, becomes DSC-0042-1 and is never counted on,
  and a re-exported set takes the next free names ([§262](https://github.com/jessolmstead/greycard/blob/master/docs/notes/262-export-names-and-the-subfolder-button.md))

### Speed

- Texture, Clarity, and Dehaze all now run on the GPU, making them much
  more responsive; the export is unchanged.
  ([§269](https://github.com/jessolmstead/greycard/blob/master/docs/notes/269-the-dehaze-on-the-gpu.md))
- Clarity takes half the time it did on a picture with a long edge of
  2540 pixels or more, in the editor and the export alike, its filter
  found on a grid of four-pixel blocks; below that it is unchanged
  ([§254](https://github.com/jessolmstead/greycard/blob/master/docs/notes/254-clarity-on-a-quarter-grid-as-built.md))

### Fixes

- Quitting while a picture was still developing on the GPU could crash
  the editor on the way out; so could the desktop session ending
  mid-develop, which also skipped saving settings and the open
  frame's edit. Both now save everything and exit cleanly, and the
  last edit before quitting reaches the frame's archive copy at the
  next start ([§261](https://github.com/jessolmstead/greycard/blob/master/docs/notes/261-leaving-while-the-worker-is-in-a-job.md))
- Fixed a bug in the chromatic aberration correction where a raw
  whose width fell 105 to 111 pixels past a multiple of 112
  crashed its export
  ([§264](https://github.com/jessolmstead/greycard/blob/master/docs/notes/264-the-gpu-ops-checked-at-random-settings.md))
- The viewport and the export agree next to blown highlights, where
  the chromatic aberration correction could differ between the GPU
  and the CPU by up to 37 levels on a few pixels; an export moves
  from 0.4.0's on single pixels only ([§264](https://github.com/jessolmstead/greycard/blob/master/docs/notes/264-the-gpu-ops-checked-at-random-settings.md))
- At high ISO the capture sharpen turned single pixels in the blacks
  into full-brightness magenta, blue and white dots, hundreds to
  thousands a frame at ISO 4000 and up; they are gone, and the
  sharpening elsewhere is as it was ([§268](https://github.com/jessolmstead/greycard/blob/master/docs/notes/268-the-capture-sharpen-on-a-pedestal.md))
- After a camera match run, **Fit** no longer stays on and
  highlighted over the groups it just fitted, where pressing it fitted
  the same frames again; it comes back when a group, the scope or
  Replace existing looks changes ([§267](https://github.com/jessolmstead/greycard/blob/master/docs/notes/267-fit-off-after-a-run-to-its-end.md))
- A Nikon High Efficiency raw (HE or HE*) says so when it can't be
  opened, instead of calling the file possibly corrupt
  ([§266](https://github.com/jessolmstead/greycard/blob/master/docs/notes/266-nikon-high-efficiency-raws-behind-a-build-feature.md))

### For developers

- The GPU sharpen, chromatic aberration correction and Texture and
  Clarity are each checked against the CPU at random settings, as the
  shader is, with `GREYCARD_OP_PARITY_SEED`, `_CASES` and `_ONLY` to
  replay a case, and an ignored test checks the correction on real
  frames ([§264](https://github.com/jessolmstead/greycard/blob/master/docs/notes/264-the-gpu-ops-checked-at-random-settings.md))
- A build from source with `--features nikon-he` opens Nikon's High
  Efficiency raws, through dnglab/dnglab#835's decoder with its curve
  refitted below 1000 DN; the release workflow ensures that the
  published builds leave it out, since
  JPEG XS is licensed per copy of a decoder, and the release workflow
  ([§266](https://github.com/jessolmstead/greycard/blob/master/docs/notes/266-nikon-high-efficiency-raws-behind-a-build-feature.md))

## 0.4.0, 2026-10-05

Sweeping improvements, especially to the library.
A root's folders show as a tree, the grid keeps
the library on its left, and a shoot on a NAS is culled from local
previews without reading a raw over the wire. A root can be an
archive: a shoot is backed up to it and brought back, and one frame
kept in both places stays one frame, its edits joined rather than
written over. AgX comes in as a second display curve, a mask has a
white balance of its own, and exports gain a queue, a subfolder and a
headless command line. The
[user guide](https://github.com/jessolmstead/greycard/blob/master/docs/user-guide.md)
now has a chapter for each part of the editor, besides installing on
each system, the hotkeys, and how to report a problem.

### Library

- A root's folders as a tree in the left pane, each with its count,
  shown for an offline root too; a click opens that folder alone, or
  everything under it with "With subfolders" enabled ([§209](https://github.com/jessolmstead/greycard/blob/master/docs/notes/209-a-roots-folders-as-a-tree.md))
- Added a left pane for file browsing in the grid view
  ([§211](https://github.com/jessolmstead/greycard/blob/master/docs/notes/211-the-grid-with-the-library-on-the-left.md))
- Subfolders show as tiles at the top of the grid with their counts
  ([§212](https://github.com/jessolmstead/greycard/blob/master/docs/notes/212-a-folders-folders-as-tiles-in-the-grid.md), [§246](https://github.com/jessolmstead/greycard/blob/master/docs/notes/246-the-rejects-folders-a-view-shows.md))
- The open folder is named in the pane and the grid's header, and a
  click on its name offers the last ten folders opened ([§206](https://github.com/jessolmstead/greycard/blob/master/docs/notes/206-the-open-folder-named-and-recently-opened.md))
- A folder the index knows opens without reading its
  sidecars first; an offline library root stays in view, dimmed, its pictures
  from the cache and the filter working ([§207](https://github.com/jessolmstead/greycard/blob/master/docs/notes/207-the-index-as-the-sidecars-cache.md))
- A local preview of each frame, kept in the cache, so the culling
  loupe and compare view work under an offline root and don't wait on
  a network one ([§210](https://github.com/jessolmstead/greycard/blob/master/docs/notes/210-local-previews-by-content-hash.md))
- The Settings sheet sets the network roots' poll in minutes and the
  local previews' own cache cap, 8 GB by default ([§215](https://github.com/jessolmstead/greycard/blob/master/docs/notes/215-the-rest-of-the-network-off-the-windows-thread.md))
- The loading bar says what it is reading, and names the root it is
  waiting on when the count stands still (2026-10-04)

### Archives and backup

- A root can be marked as an archive. Back up copies a folder's or a
  selection's frames not yet on it, found by content hash, with their
  sidecars; each copy is verified before it's marked done, and nothing on the
  archive is ever written over or deleted. Bring back is the reverse
  ([§216](https://github.com/jessolmstead/greycard/blob/master/docs/notes/216-archive-roots-revised-at-the-desk.md), [§217](https://github.com/jessolmstead/greycard/blob/master/docs/notes/217-archive-roots-part-one-the-mark-back-up-and-bring-back.md), [§219](https://github.com/jessolmstead/greycard/blob/master/docs/notes/219-the-backup-pairing-is-the-folders-not-the-roots.md))
- Remove rejects from an archive: the open folder's rejects are found
  on the archive and moved to a rejects folder there, or deleted;
  a move asked for while the archive is offline waits until it answers
  ([§218](https://github.com/jessolmstead/greycard/blob/master/docs/notes/218-archive-roots-part-two-remove-rejects-and-its-queue.md))
- One frame in two places: All roots lists a frame from its archive
  copy when the local one is gone; every save goes to the archive's
  copy too; a copy edited elsewhere is joined edit by edit; and the
  status line says how many edits are waiting for an offline archive
  ([§224](https://github.com/jessolmstead/greycard/blob/master/docs/notes/224-one-frame-in-two-places-listed-from-the-copy-that-is-there.md), [§243](https://github.com/jessolmstead/greycard/blob/master/docs/notes/243-one-frame-in-two-places-part-1-the-files-side.md), [§244](https://github.com/jessolmstead/greycard/blob/master/docs/notes/244-one-frame-in-two-places-part-2-the-editors-side.md))
- A library opened by this build is schema 6, which an older build
  refuses and leaves untouched ([§217](https://github.com/jessolmstead/greycard/blob/master/docs/notes/217-archive-roots-part-one-the-mark-back-up-and-bring-back.md), [§244](https://github.com/jessolmstead/greycard/blob/master/docs/notes/244-one-frame-in-two-places-part-2-the-editors-side.md))

### Culling and the grid

- Move back, the inverse of Move rejects, on the frame menu and in
  CULLING ([§225](https://github.com/jessolmstead/greycard/blob/master/docs/notes/225-move-back-the-inverse-of-move-rejects.md))
- A Rejects menu in the grid's header with the count: Move rejects,
  Move back, Delete rejects folder and Remove rejects from each archive
  ([§228](https://github.com/jessolmstead/greycard/blob/master/docs/notes/228-the-rejects-actions-on-the-grids-header.md))
- Delete rejects folder works over all the roots, a root or a folder
  with its subfolders, taking every rejects folder the view lists; an
  archive's rejects are left to the archive's own view ([§246](https://github.com/jessolmstead/greycard/blob/master/docs/notes/246-the-rejects-folders-a-view-shows.md))
- A color label tints the whole grid tile and the strip's cell ([§205](https://github.com/jessolmstead/greycard/blob/master/docs/notes/205-a-color-label-tints-the-grids-plate.md))
- The grid has a scroll bar ([§214](https://github.com/jessolmstead/greycard/blob/master/docs/notes/214-a-scroll-bar-on-the-grid.md))
- A mouse's back and forward buttons step through the grid, as the
  left and right arrows do ([§249](https://github.com/jessolmstead/greycard/blob/master/docs/notes/249-the-mouse-side-buttons-and-a-deleted-rejects-folder.md))

### Color and editing

- AgX as a display curve, Blender's wide-gamut formation with the
  "AgX - Punchy" look, behind a per-picture switch at the foot of
  LIGHT; per channel stays the default ([§230](https://github.com/jessolmstead/greycard/blob/master/docs/notes/230-agx-over-aces-the-call-from-two-sets.md), [§231](https://github.com/jessolmstead/greycard/blob/master/docs/notes/231-agx-ported-as-a-display-transform.md))
- A mask has a white balance of its own on the Masks tab: Temperature,
  Tint and Neutral, in absolute units, so it holds when the global white moves
  ([§241](https://github.com/jessolmstead/greycard/blob/master/docs/notes/241-a-white-balance-in-a-mask.md))
- A Background shape: the complement of the Subject matte ([§204](https://github.com/jessolmstead/greycard/blob/master/docs/notes/204-a-background-shape.md))
- The Masks tab is laid out to be read at a glance: one card for the
  mask, one row a shape with its own invert ([§203](https://github.com/jessolmstead/greycard/blob/master/docs/notes/203-the-masks-tab-laid-out-to-be-read-at-a-glance.md))
- A crop can be drawn by dragging outside the current rectangle ([§200](https://github.com/jessolmstead/greycard/blob/master/docs/notes/200-draw-a-crop-by-dragging-outside-todays-rectangle.md))
- Hot pixel repair is on by default, and only repairs a pixel lit in
  one color, so stars, glints and catchlights are kept ([§229](https://github.com/jessolmstead/greycard/blob/master/docs/notes/229-hot-pixels-on-by-default-the-other-colors-decide.md))
- Auto white balance reads the light off the picture's edges, so a
  frame full of sky or sea no longer comes out amber ([§245](https://github.com/jessolmstead/greycard/blob/master/docs/notes/245-auto-white-balance-from-edges.md))

### Camera match

- A fitted look keeps a table per display curve, records the curve and
  the body it was fitted for, and the Look section offers "Refit under
  AgX..." where a look has none; the look list is grouped by body
  ([§235](https://github.com/jessolmstead/greycard/blob/master/docs/notes/235-a-fitted-look-has-a-table-per-display-curve.md))
- The match sheet has a box on each body and style to choose what Fit
  runs over, and "Remove this look..." moves a look's tables to the
  trash ([§237](https://github.com/jessolmstead/greycard/blob/master/docs/notes/237-the-match-sheets-groups-chosen-and-a-look-removed.md))
- The match converges its exposure match, a smaller error under both
  curves ([§238](https://github.com/jessolmstead/greycard/blob/master/docs/notes/238-the-camera-match-under-agx-measured-on-the-same-frames.md), [§240](https://github.com/jessolmstead/greycard/blob/master/docs/notes/240-the-camera-match-converges-its-exposure-match.md))

### Export

- An export queue: Add to queue keeps a set with its edits, preset and
  destination, kept across a restart, and Export the queue runs it
  later ([§213](https://github.com/jessolmstead/greycard/blob/master/docs/notes/213-an-export-queue.md))
- A Subfolder field writes each frame into a folder beside its raw;
  under Overwrite, the files about to be replaced are named first, with
  Keep both the default ([§242](https://github.com/jessolmstead/greycard/blob/master/docs/notes/242-an-export-into-a-subfolder.md))
- An export is a line in History, so a click goes back to the look
  that was sent out ([§198](https://github.com/jessolmstead/greycard/blob/master/docs/notes/198-an-export-as-a-line-in-history.md))
- `--export` is headless: no window, no GPU, about twice as fast a
  frame, and exit codes that say whether every frame came out as its
  edit asked ([§236](https://github.com/jessolmstead/greycard/blob/master/docs/notes/236-a-headless-export.md))

### Speed

- The window no longer redraws sixty times a second at rest, and
  femtovg's pipelines are no longer rebuilt every frame, about 30 ms
  back on every frame with layers ([§208](https://github.com/jessolmstead/greycard/blob/master/docs/notes/208-a-pick-from-a-sub-menu-froze-the-window.md))
- The grid and strip make cells only for the rows on screen: a
  20,000-frame folder shows in half a second instead of two and
  scrolls about seven times faster ([§202](https://github.com/jessolmstead/greycard/blob/master/docs/notes/202-the-strip-and-the-grid-with-cells-for-the-screen-alone.md))
- The rest of the network reads are off the window's thread, and a
  share that goes quiet is set aside while the other roots carry on
  ([§215](https://github.com/jessolmstead/greycard/blob/master/docs/notes/215-the-rest-of-the-network-off-the-windows-thread.md))

### Fixes

- A rating or label picked from the frame menu's sub-menus with the
  pointer no longer leaves the window unresponsive ([§208](https://github.com/jessolmstead/greycard/blob/master/docs/notes/208-a-pick-from-a-sub-menu-froze-the-window.md))
- A frame exported from the screen is the same picture as the same
  frame exported in a set ([§199](https://github.com/jessolmstead/greycard/blob/master/docs/notes/199-the-export-s-picture-and-the-gpu-s-ca-twice-over.md))
- The viewport and the export agree over a much wider range of edits:
  divergences under stacked gains, at exact-zero channels, in masks
  and guide planes, and in near-black under a strong color shift are
  fixed on both sides ([§221](https://github.com/jessolmstead/greycard/blob/master/docs/notes/221-the-shader-checked-against-the-cpu-at-random-edits.md), [§239](https://github.com/jessolmstead/greycard/blob/master/docs/notes/239-the-random-parity-test-past-its-seeds.md))
- A raw moved or renamed by hand keeps its edits and its flag ([§223](https://github.com/jessolmstead/greycard/blob/master/docs/notes/223-a-move-seen-by-the-index-carries-the-sidecar-along.md))
- Move rejects no longer refuses a frame whose sidecar from an earlier
  cull was left in the rejects folder ([§220](https://github.com/jessolmstead/greycard/blob/master/docs/notes/220-the-folder-is-the-truth-and-the-sidecar-it-leaves-behind.md))
- The Move rejects sheet takes the keys when it opens, so Return and
  Escape work ([§234](https://github.com/jessolmstead/greycard/blob/master/docs/notes/234-the-rejects-sheet-takes-the-keys.md))
- `--export` honors `--xmp-sidecars`, no longer writes over another
  tool's change to the `.xmp`, and no longer crashes on exit after
  loading a model ([§236](https://github.com/jessolmstead/greycard/blob/master/docs/notes/236-a-headless-export.md))

### For developers

- The GPU tests run in CI on lavapipe and fail rather than skip
  without an adapter, and a random parity test checks the shader
  against the CPU over hundreds of edits a run ([§221](https://github.com/jessolmstead/greycard/blob/master/docs/notes/221-the-shader-checked-against-the-cpu-at-random-edits.md), [§239](https://github.com/jessolmstead/greycard/blob/master/docs/notes/239-the-random-parity-test-past-its-seeds.md))
- `--match-compare DIR`, `tools/compare-transforms.py` and
  `tools/transform-sheets.py` for comparing display curves on the
  same frames ([§227](https://github.com/jessolmstead/greycard/blob/master/docs/notes/227-aces-2-and-agx-on-our-frames.md), [§230](https://github.com/jessolmstead/greycard/blob/master/docs/notes/230-agx-over-aces-the-call-from-two-sets.md), [§238](https://github.com/jessolmstead/greycard/blob/master/docs/notes/238-the-camera-match-under-agx-measured-on-the-same-frames.md))
- Snapshot flags `--press` and `--keys` drive input into the window
  before a capture ([§208](https://github.com/jessolmstead/greycard/blob/master/docs/notes/208-a-pick-from-a-sub-menu-froze-the-window.md))

## 0.3.0, 2026-09-27

Quality of life improvements. A library root on a network share neither freezes
the window nor goes stale. Frames can be deleted from the disk with
confirmation. The scopes can be read for the chosen
mask alone, a slider's value can be typed, and White Balance has an
Auto. A folder of thousands of cached thumbnails opens at once. And
the fixes from the first day with 0.2.0 on a NAS root are here too.
Read the
[guide for testers](https://github.com/jessolmstead/greycard/blob/master/docs/user-guide.md)
for installing on each system, the hotkeys, and how to report a problem.

- The scopes can be restricted to the chosen mask: a Selection toggle
  beside them, off at launch, so a skin mask shows the skin's cloud on
  the vectorscope and a face its level on the waveform; the clipping
  lamps follow it too while it is on (§189)
- Delete from disk supported in all modes, with the Delete key.
  The delete runs off the window's thread (§190, §196)
- A folder of thousands whose thumbnails are all in the cache shows
  its window at once and stays responsive while they come: the pool
  delivers in batches, the rows on screen first, and rows far off keep
  their picture until scrolled near; the 20,000-frame case filled in
  1.6 s with the window drawing throughout, against 3 s of a blank
  window (§191)
- A view of the library roots that takes a while to read shows a bar with a
  count of the sidecars read, in the grid and the loupe alike, after
  the first 200 ms; a read that stops moving is given up on rather
  than left hanging (§192)
- A slider's value can be typed: click the number, Enter sets it
  clamped to the range, Escape leaves it; the point curve's selected
  point stays selected and takes a typed In and Out in 0–255 (§193)
- The camera match sheet no longer grows past the window after a run
  over many groups: its body scrolls and the buttons stay in reach
- An Auto button beside Neutral in WHITE BALANCE: grey-world over the
  frame in camera space, clipped and black pixels dropped and one pass
  re-weighting toward what is already near grey, through the same
  path as the Neutral picker, so the answer is the same whatever
  white the frame was showing and a second press changes nothing;
  frames with nothing neutral in them still fool it (§194)
- A root's chip in the library row goes off when a folder is opened
  over its view; before, the old chip stayed lit
- A library root on a network share (NFS, SMB, sshfs and the like) is
  no longer watched on Linux and macOS, where setting the watch up
  froze the editor while every folder was registered and saw only this
  machine's changes; it is passed over every 10 minutes instead
  (`network_poll_minutes` in settings.json, 0 for never), and the
  watcher on the other roots is set up off the window's thread, so
  adding, removing or starting with a root never holds the window
  (§188)
- When Move rejects takes away the frame on screen, culling now shows
  the nearest frame that is left, as the loupe already did; before, it
  kept showing the moved frame with nothing selected
- Opening the Settings sheet no longer freezes the window over a
  large root: the count of sidecars that are out of place, and the move that
  settles them, run off the window's thread, the sheet saying
  "Counting..." and "Moving..." meanwhile
- The Crop, Masks, and Retouch tabs no longer open blank after the
  Develop tab was scrolled down: each tab starts at its top
- The terminal no longer shows winit's Wayland event loop warning
  about a re-registered source, which is harmless
- The test build's dead-code lints on macOS and Windows, which turned
  the tag's CI red, are gated

## 0.2.0, 2026-09-27

The second release. The library arrived: folders added as roots and
indexed, browsed across roots with filter chips, imported from a card,
and read without freezing the window when a root is on a network
drive. Culling got its keys answered on the picture. A button fits
the camera's own look from its JPEGs. Masks gained a learned Sky.
And the editor now says when a newer release is out. Read the
[guide for testers](https://github.com/jessolmstead/greycard/blob/master/docs/user-guide.md)
for installing on each system, the keys, and how to report a problem.

- A library root on a network drive no longer freezes the editor while
  it is walked: the list, the new frames' sidecars and their rows are
  read off the window's thread, and a burst of passes is one read. A
  root that stops answering shows as offline within 3 s and no longer
  stops the list of the other roots; the indexer itself still waits on
  it, so nothing new is indexed until it answers (§187, 2026-09-27).
- The user guide says where a camera profile comes from (Adobe's
  folders, RawTherapee's set, a chart shot) and that the embedded matrix
  is what most people need (2026-09-27).
- Check for a newer release at launch, at most once a day, and offer it
  in the left pane; a switch and Check now in Settings, which now
  scrolls on a short window (§186, 2026-09-27).
- The Windows package and the Mac bundle have now been installed and run
  by testers, which closes the 0.1.0 line that named them as the parts
  not verified by running them (2026-09-27).
- A library root can have a name of its own ("Archive" for a folder
  called Photos), set from its chip's right-click menu and shown in
  place of the folder's name; the folder is not renamed or moved. Escape
  closes the name sheet and the preset sheet from their fields (§185,
  2026-09-27).
- The Develop, Crop, Masks and Retouch tab bar stays at the top of the
  panel while the sections under it scroll (§184, 2026-09-27).
- A half-copied ARW (and a CR3, once rawler stops panicking on one) is
  refused with the half-copied message instead of opening as a picture
  blank below the copied part (§182, 2026-09-27).
- Culling shows the frame's stars, flag and label on the picture, on the
  loupe and on each compare tile, and a word for each key pressed ("3
  stars", "Rejected") and for each undo and redo that fades on its own
  and is not wiped by the arrow; both with Tab on. A held culling key is
  one press (§183, 2026-09-27).
- Move on after a rating, flag or label: a switch in the CULLING
  section, off by default, kept in the settings (§183, 2026-09-27).
- Fit this camera's look: a button in the Look section surveys the
  library or the open folder by body and picture style, develops
  about forty frames a group, lays the camera's own JPEG over each
  and fits the maker's rendering as a look, written to the look
  directory under the body's and the style's name; a group under
  twenty frames borrows the style from another body or is skipped,
  and an existing table is never replaced without the switch; the
  picker says where a look was fitted when the open frame is another
  body, and picture style is a filter facet. The maker's style and
  adaptive settings join the library index by a migration in place
  (§180, §181, `docs/camera-match.md`, 2026-09-26).
- A right-click menu on a frame in the strip, the grid or the
  viewport: copy the settings of that frame, paste them onto the
  selection through the sync sheet's section list, rating, flag and
  label, reveal in the file manager, export; every item the code of
  its key. Ctrl+C and Ctrl+V do the copy and paste from the keys, and
  each pasted frame's history reads "Paste from FILE" (§171,
  2026-09-25).
- Thumbnails are made on a pool of threads of their own instead of one
  at a time behind the develop: a cold folder of 35 fills the grid in
  0.6 s instead of 3.6, and 300 in 4 s instead of 17, the first
  picture no later; a file no picture can be made of marks its cell
  "Unreadable", and a `--grid --snapshot` no longer waits forever on
  it; a folder listing takes only regular files (§172, 2026-09-25).
- Import from a card: Ctrl+Shift+I or Import... in the grid's header,
  a card found under the mount points, a destination with folder and
  name patterns (`{date}`, `{seq}`, `{camera}`, `{name}` and the rest,
  names safe on every file system), a preset laid on each frame as one
  history step, and a backup copy; every file copied to a temporary,
  hashed as read, synced, read back and renamed only when the hashes
  agree, and never a write on the card; a frame already imported is
  known by its size and its first and last 64 KiB, Verify compares
  every byte; `--import SRC --to DEST` runs one headless (§173,
  2026-09-25).
- Roots: folders added to the library, kept in `roots.json` beside
  the index; a pass over every root at launch and a watcher on them
  while the editor runs, so a file copied into a root is in the grid
  half a second later and a moved frame is found rather than flagged
  missing; an all-roots view of every file under every root with the
  filter bar over it, a root's chip narrowing to it, an unplugged
  root shown offline and left alone; the filter remembered between
  sessions; rejects moved to a rejects folder in each shoot's own
  folder; `--roots DIR,DIR` and `--all-roots` (§174, 2026-09-25).
- A Sky mask on the Masks tab: a learned prior (EoMT-S, MIT weights,
  96 MB, fetched on first use) finds the sky, a gate refuses a frame
  with none rather than paint one, SAM 2 draws the outline, and a
  color-line matte at the frame's full resolution takes the edge
  through hair and bare branches; clicks add or remove sky. Under a
  second from click to mask on the GPU at 24 MP. On the 41-frame test
  set, no false sky on the five frames without one and 31 of 36 skies
  found; sky through a window, and sky behind dense blossom, are
  refused or missed (§175, 2026-09-25).
- Undo on a clone or heal spot takes it away in one step: the source
  the develop chooses completes the step that placed it instead of
  recording a second one, and sidecars 0.1.1 wrote heal themselves
  (#7, §177, 2026-09-25).
- The Tone curve switch is gone: the base curve always applies to a
  raw, and the Light section switched off leaves the picture as it
  opens; masks' tone sliders act whatever the picture's Light says
  (#9, §177, 2026-09-25).
- Removing a preset asks first, and Settings restores any default
  preset that is missing without touching the user's own (#4, §177,
  2026-09-25).
- A linear gradient's end line turns and stretches it about its
  center; Alt moves just that end, as before (#6, §177, 2026-09-25).
- A frame turned from the Crop tab turns on screen at once instead of
  a second or two later, and without a lens profile or defringe the
  develop at the new turn takes a third of the time (#5, §177,
  2026-09-25).
- The Masks tab sets the chosen shape's controls in a card under the
  shape list, marks the chosen row, labels Add / Subtract / Intersect
  as the next shape's, and heads the look sections with the
  adjustment's name, "ADJUSTMENT 1 · LIGHT" (#10, §177, 2026-09-25).
- The left pane scrolls instead of growing the window: a long list of
  snapshots no longer takes the window out of fullscreen on Windows,
  and a list's bins sit clear of its scrollbar (#2, §177, 2026-09-26).
- The left pane, the develop panel and the strip put away one at a
  time: F7, F8 and F6, or the small arrow on each one's edge of the
  viewport; Tab still puts all three away and brings them back, and
  what was put away stays put away on the next launch (#3, §178,
  2026-09-26).
- A raw that rawler panics on, such as a CR3 still being copied, fails
  to open with a reason instead of taking the frame, or on some paths
  the editor, down with it; one whose end is zeros is called
  half-copied (§179, 2026-09-26).
- Ctrl+Z while culling takes back the session's ratings, flags and
  labels, newest first, going to each frame it changes, and
  Ctrl+Shift+Z makes them again; it no longer undoes a develop edit
  or leaves culling (§179, 2026-09-26).

## 0.1.2, 2026-09-25

- Fix JPEG, PNG and TIFF files opening brighter and more contrasty
  than the file: they took the 0.8-stop baseline and the display
  curve meant for a raw. A picture with nothing done to it now looks
  as it does anywhere else (#1, §152, 2026-09-23).
- Keep sidecars in a hidden `.greycard` folder inside the shoot's
  folder instead of beside each raw, with `sidecars_in_folder` in the
  settings or `--sidecar-folder` for a run. Both places are read
  whatever the setting says, and a frame's sidecar moves to the
  chosen place the next time it is saved. Hidden by attribute on
  Windows; XMPs stay beside the raw (§153, 2026-09-23).
- A plain `cargo test` no longer prints ERROR lines from the UI
  crate's tests: the log module's test had installed a terminal sink
  for the whole test binary (2026-09-23).
- `app.slint` split into one file a panel section under `ui/panel/`,
  the window keeping every property and callback so the Rust side is
  untouched; 4,949 lines down to 1,687, verified by whole-window
  captures against the previous build and a differential event fuzz,
  no behavior change (§154, 2026-09-23).
- Tab hides everything but the photo and brings it back; `--hide-panels`
  opens that way for a capture (§155, 2026-09-23).
- The lens profiles are offered once, unasked, the first time a picture
  opens with no lens database, with the reason; Not now is remembered
  and the LENS section keeps its button (§155, 2026-09-23).
- The PRESETS section moves to the left pane, under the navigator, out
  of the develop panel's scroll; the presets and history lists give up
  room when the pane is short of it (§155, 2026-09-23).
- A Settings sheet (Ctrl+, or the Settings... button) for where sidecars
  are written and whether XMPs are, with a "move the open frames'
  sidecars" action that reports what it renamed and what stale copies it
  removed; `--sheet settings` and `--sheet lenses` for captures (§155,
  2026-09-23).
- The release binaries are stripped: greycard-ui 112 MB to 84 MB on
  Linux, no behavior change (§155, 2026-09-23).
- Several frames at once in the strip and the grid: Ctrl+click adds
  one, Shift+click a run, Shift+arrows extend, Escape collapses; the
  rating, flag, label, reject and turn keys act on the whole set
  (§156, 2026-09-23).
- Sync settings: Ctrl+Shift+S or the Sync button lays the chosen
  sections of the frame on screen over every other selected frame
  through the preset path, one history step each; the camera profile
  only onto the body it was made for, Noise bringing the learned
  denoiser along, masks off by default; the preset and sync sheets in
  two columns so they fit a 768 px screen (§156, 2026-09-23).
- Export presets: the export sheet's choices kept by name, picked at
  the top of the sheet, saved and deleted there, and `--export-preset
  NAME` for a headless export; a metadata choice of All, No edit or
  None (§157, 2026-09-23).
- A watermark on the export: text in the system's sans-serif or a PNG,
  at one of nine positions with a margin, a size as a share of the long
  edge and an opacity, so it lands the same at every export size;
  never in the viewport; an empty or undrawable mark fails the export
  rather than letting an unmarked picture out (§157, 2026-09-23).
- Two range masks on the Masks tab: a Luminance window on the picture's
  lightness (Oklab L, 100 the sensor's white, the ends open) and a
  Color window on its hue and chroma in Oklab, each with fades, a
  dropper that centers the hue on a click and a Skin preset; sampled
  from the developed picture before the look, so a mask does not move
  under its own edit; on the CPU and in the viewport shader alike
  (§158, 2026-09-23).
- A sidecar carrying a mask shape from a later build now loads with
  that shape left out and a warning, instead of being refused whole;
  builds before 0.1.2 still refuse a sidecar with a range mask (§158,
  2026-09-23).
- The Subject and Background masks run on the GPU where WebGPU is
  available: a rewrite of the BiRefNet lite export, published by
  greycard under its MIT license, that takes 0.16 s a mask against 2.9 s
  on the CPU; fetched on first use, the original offered when it
  cannot be had (§159, 2026-09-23).
- `greycard models --fetch all` carries on past a model that fails and
  reports the failures at the end (§159, 2026-09-23).
- The library index, `greycard-library`: a SQLite index of every raw
  and picture's path, size, content hash, EXIF and sidecar meta,
  incremental, finding a moved file by hash and leaving an unmounted
  drive alone; `greycard library index DIR` and `greycard library list
  'camera:R6' 'iso>=3200' 'rating>=3'` with a filter language that
  refuses what it cannot answer. Not yet wired into the editor (§160,
  2026-09-24).
- The probe reads the lens, focal length and date, and a JPEG or PNG's
  EXIF from its head without decoding it (§160, 2026-09-24).
- A save counter in the sidecar: when a frame has a sidecar both beside
  it and under `.greycard/`, the one saved more times wins, and the
  files' times decide only when a copy carries no count, so a copy tool
  or a restore cannot make the next save drop an edit (§161,
  2026-09-24).
- A preset click lays the preset over every selected frame, one
  history step each, the way a sync does; a camera profile in a preset
  reaches only frames of the body it was made for, the open frame
  included, and the status says which it left off (§162, 2026-09-24).
- A preset applied in culling now writes the frame's sidecar; before,
  the step lived only in memory until the next save (§162, 2026-09-24).
- A thumbnail cache on disk, keyed by the file's content hash and its
  time, so a folder reopened, moved or renamed shows its thumbnails at
  once (the 35 sample files: 4 s to 0.01 s); 300 MB by default, with a
  cap field and a Clear button in the Settings sheet's new THUMBNAILS
  row; a thumbnail made while the file was still being copied is never
  kept (§163, 2026-09-24).
- The profiled denoiser's wavelet chain runs on planes a block at a
  time: the 45 MP develop with the hybrid denoise at six threads goes
  from about 26 s to 12.7 s, the 24 MP from 11.3 to 5.7, output within
  a 16-bit step of before (§164, 2026-09-24).
- Faster develop ops, output bit-identical: the lens correction 17
  percent and its vignetting four times at four threads, the CFA gains
  twice and the levels a quarter at one thread, the Gaussian blur, the
  dehaze, and the RCD demosaic 11 percent from an inlining decision
  pinned (§165, 2026-09-24).
- Name a history step by what made it: "Preset: Faded film", "Preset
  ×3: Faded film" over a set, "Sync from 5M0A3021.CR3", "Snapshot:
  Before the crop", where the rows read as the list of sections that
  moved. The words are kept with the step in the sidecar, an older
  build reads the file as before, and a `--preset` step is now written
  on quit (§166, 2026-09-24).
- Export the frames selected, not only the one on screen: each under
  its own edit, one at a time on the worker behind the develop, with
  progress on the status line, a Stop, and a finished line that counts
  what was skipped or failed. A set never writes over one of its own
  sources. `--export DIR --also ROWS` does it from the command line
  (§167, 2026-09-24).
- The library index in the editor: the open folder is indexed on a
  thread of its own and kept up to date as sidecars are saved, and
  the grid's filter grows chips for camera, lens, ISO, focal length,
  day and keyword with their counts, a text field that takes the
  filter language (`camera:R6 iso>=3200 rating>=3`), and `--filter`
  on the command line. The database is `greycard/library.sqlite`
  under the platform's data directory, or `--library PATH` (§168,
  2026-09-24).
- Fix a click with the color range, white balance or defringe
  dropper zooming the view as well, and a drag with one panning it
  (§169, 2026-09-24).
- Drop the color mask's Skin button: a new color window starts at the
  skin already, and the button only put the sliders back there (§169,
  2026-09-24).
- Offer the GPU Subject model where the store holds the original and
  it is on record as falling back to the CPU on this card, with the
  reason on the sheet; an offer accepted mid-session is used at once,
  and one declined leaves the original working (§169, 2026-09-24).

## 0.1.1, 2026-09-22

- Fix the macOS package failing at launch with "Library not loaded:
  liblcms2.2.dylib" on any Mac without Homebrew's little-cms2. lcms2 is
  now built into the app, and packaging refuses a Mac build that links
  a library outside the system and the bundle (notes §151).

## 0.1.0, 2026-09-22

The first test build of greycard, a raw editor for Linux, macOS and
Windows. It is a pre-release: some things are missing and some are
wrong, and the reason it is out is to hear about both. Read the
[guide for testers](https://github.com/jessolmstead/greycard/blob/master/docs/user-guide.md)
before you start; it covers installing on each system, the keys, and
how to report a problem.

**What you can do with it**

- Open a folder of raws and move through it in a filmstrip, a grid or
  a single frame, with the camera's own JPEG shown at once and the
  develop replacing it a moment later.
- Cull from the camera's JPEG without developing anything: ratings,
  picks and rejects, color labels, a filter over all of them, compare
  two or four frames, and move the rejects into a folder of their own.
- Develop: exposure and tone, a parametric and a point curve, a color
  mixer, grading, black and white, texture, clarity and dehaze, grain
  and vignette; white balance and camera profiles; lens corrections
  from lensfun; demosaicing, highlight reconstruction, chromatic
  aberration correction, deconvolution sharpening and two denoisers.
- Mask with gradients, radial shapes and a brush, or let a learned
  model find the subject or an object; heal, clone and fill.
- Crop, straighten and correct perspective.
- Use presets, including Lightroom's, and 3D LUT looks.
- Export JPEG or TIFF in sRGB, Display P3 or Rec.2020, with the
  profile and the EXIF embedded.
- Keep every edit in a `.gcd` file beside its raw, and share ratings,
  labels and keywords with Lightroom and darktable through XMP.

**Known rough edges**

- The default look and the Highlights, Whites and Shadows sliders are
  close to Lightroom's but not there yet; that is the next release.
  Tell us when a frame looks too dark, too flat or wrong in a way you
  can name.
- Fujifilm X-Trans bodies and Nikon's High Efficiency raws do not open.
- On Windows and macOS the display is taken as sRGB unless you choose
  your monitor's ICC profile by hand.
- On a Mac, a double-click in the Finder launches greycard without
  opening the file. The app is not signed, so each system warns once
  before it first opens; the guide says what to click.
- The best denoisers take tens of seconds on a large frame.

Report a problem from the button at the foot of the left panel: it
fills in the version, your system and your GPU, and shows you the log
to attach.

## Development history before 0.1.0

- The file's name, the shot and the scopes stay at the top of the
  panel while the sections scroll under them, so the histogram is in
  sight of any slider (§147, 2026-09-22)
- A short guide for testers, `docs/user-guide.md`: installing on each
  system, the basics, culling, the keys, and how to report a problem
  (2026-09-22)
- Whites aims at white: +1 makes the tones a stop under the raw's clip
  white and -1 puts white a stop further out, where since the brighter
  default it was aiming at a pale grey (§149, 2026-09-22)
- Highlights pulls about as hard as Lightroom's: -2 is Lightroom's
  -100, strongest in the bright mid-tones and easing off towards
  white, where it used to pull the very top twice as hard. Lightroom
  presets bring their Highlights across at the same scale (§146,
  2026-09-22)
- What the sensor clipped is white: the display curve reaches white at
  the raw's clip instead of 0.9 of the way there, so a blown sky is
  white as the camera and Lightroom show it, and the mid-tones do not
  move (§145, 2026-09-22)
- Blacks lifts the shadows instead of laying a grey veil over the
  picture: up to 1.2 stops in the deep shadows, fading out through the
  mid-tones, where Lightroom's +100 lands. Lowering it is unchanged.
  Lightroom presets bring their Blacks across at the same scale, and
  Warm Negative's faded black now comes from its curve (§144,
  2026-09-22)
- The default develop is 0.8 stops brighter, where the camera's JPEG
  and Lightroom put a picture; the exposure slider at zero is that
  baseline and moves from it as before, so edits already written come
  up 0.8 stops brighter too (§141, 2026-09-22)
- A lens profile measured on a smaller sensor than the camera's no
  longer darkens the corners it was never measured over: the
  vignetting is held at its value at the calibration's corner, and
  the LENS panel and `greycard lenses` say when that is happening.
  A full-frame lens on a GFX gets +0.21 EV more at the corner tip
  (§142, 2026-09-22)
- Report a problem… at the foot of the left panel opens the bug form
  in the browser with the version, the OS and its version, and the GPU
  filled in, and shows the log selected in the file manager beside it,
  its path written without the account name; the form's fields are
  now OS and the log rather than a Linux distro and terminal output
  (§138, 2026-09-22)
- The grid has its own Open folder button, first in its header, where
  before only Ctrl+O reached one there; and its background is a dark
  grey sheet rather than the near-black behind the loupe (§139,
  2026-09-22)
- CI builds and tests on Windows beside Linux and macOS, so a change
  that breaks the Windows build shows on a push rather than at a tag
  (§140, 2026-09-22)
- On Linux the file manager offers greycard for `.orf`, which the
  browser has read all along (§140, 2026-09-22)
- On the Mac the `.gcd` is a document type of greycard's own with its
  own icon, and the raw types offer greycard without taking a
  default; a double-click launches greycard but does not yet open the
  file (§140, 2026-09-22)
- The editor no longer opens a console window beside itself on
  Windows. It is built for the GUI subsystem now, where a Rust binary
  is a console one by default and Windows hands every console binary a
  window whether it wants one or not. The log is unaffected; what goes
  is a terminal waiting for the editor it launched, so
  `greycard-ui --version` comes back after the prompt does. `greycard`,
  the command line, is unchanged (§137, 2026-09-22)
- There is a Windows package, `greycard-<version>-x86_64-windows.zip`,
  beside the Linux and macOS tarballs: both binaries, Dawn and the two
  DXC libraries it loads by name, the five Visual C++ runtime libraries
  so a machine that has never carried a redistributable still starts,
  and the icon and version in the executables themselves. `install.cmd`
  puts it under `%LOCALAPPDATA%\Programs\greycard` with a Start menu
  entry and the command line on the Path; `register.cmd` gives `.gcd`
  its own document type and icon and offers greycard in Open with for
  every raw extension the browser reads, taking no default away;
  `uninstall.cmd` takes all of it back out. A `.zip` rather than a
  tarball, since Windows 10's Explorer opens one and does not open the
  other, and reproducible the same way the tarballs are (§137,
  2026-09-22)
- The Windows build runs. `cargo fmt`, `cargo clippy --all-targets`
  and all 697 tests are clean on x86_64-pc-windows-msvc; the editor
  comes up on a discrete NVIDIA card through Vulkan and develops a
  45 MP Canon frame in 1.66 s with the CA correction and the sharpen
  both on the GPU; the log lands in `%LOCALAPPDATA%\greycard\logs`.
  The only thing above info in a first run is the storage-buffer limit
  BiRefNet already hits everywhere else (§137, 2026-09-22)
- Choosing a frame no longer flashes a dark viewport before its
  camera preview, and a frame with no camera JPEG, a picture file, or
  a develop that fails keeps the last picture on screen instead of a
  dark window; the wait before the preview grows with the raw's size,
  which is why 90 MB Fujifilm and Sony files showed it and Canon
  files did not (§135, 2026-09-21)
- Switching frames shows the new frame's camera JPEG at once, the way
  culling draws it, oriented as the develop will be, with a "camera
  preview" word and no edit overlays, and the developed picture
  replaces it when it lands; on a 45 MP raw the first picture comes
  in about 110 ms where nothing changed for 1.6 s. The worker is
  joined on the way out, so a close during an export finishes the
  file (§134, 2026-09-21)
- The three-way Show is a filter on the whole meta: rating chips
  read as at-least or exactly, flag and label chips any-of within
  the row, words matched against the file name and the keywords,
  each chip counting the frames that carry it among what the other
  rows leave, in the grid header and the CULLING section; Ctrl+F or
  `/` reaches the field, Esc clears it; a change that hides the shown
  frame hands the selection to the nearest frame still shown (§133,
  2026-09-21)
- The Original crop aspect keeps a frame's own way up: an upright
  frame cropped to Original is upright, where before it went straight
  to landscape unless Portrait was ticked. A sidecar written before
  this reads under schema 4 and is brought across once the frame's
  shape is known, so what it rendered is what it still renders (§132,
  2026-09-21)
- A mask's lines and handles stay on the picture: the viewport is
  clipped, so a gradient's outline no longer draws over the navigator,
  snapshots, history or filmstrip, and a handle off the picture no
  longer takes their clicks (§132, 2026-09-21)
- Under a filter, a rating, flag or label badge lands on the thumbnail
  it was set on rather than the one at that row number (§132,
  2026-09-21)
- Eighteen decisions moved out of the panel wiring into pure modules
  with their tests, three of them new (`files`, `wheel`, `zoom`); no
  pure module imports from the wiring any more (§132, 2026-09-21)
- `main.rs` split into one module a panel section under `panel/`,
  each with its state-to-UI bridge, its callbacks and its tests, and
  the headless window helpers shared so any panel can drive its own
  callbacks; 11,008 lines down to 627, reviewed as a moved-line diff,
  no behavior change (§130, 2026-09-21)
- A frame the camera got the wrong way up turns a quarter with `[`
  and `]`, in culling, the loupe and the grid, with buttons in the
  CULLING section and under the Crop tab's rotations. The turn sits
  beside the edit in the sidecar on top of the camera's tag, so undo,
  presets and snapshots never touch it; the crop, every mask, every
  repair patch and every history state and snapshot turn with the
  picture, measured by the frame's own size; the camera's preview is
  redrawn through a matrix so a culling turn costs about a
  millisecond; `tiff:Orientation` is written to and read from the
  XMP sidecar composed with the camera's tag (§131, 2026-09-21)
- A repair just drawn no longer stays selected, so the retouch Size,
  Feather and Opacity sliders and the wheel set the next stroke
  instead of resizing the last one; click a repair to select and
  change it, Esc or the empty picture to let it go (§129, 2026-09-21)
- The profiled denoiser's non-local means run about 1.6x quicker on a
  synthetic frame and 2.3x on a photograph, with the output held to
  the reference within a few last bits: the per-pixel weight is
  arithmetic instead of a library call, the box sums walk rows, and
  the tiles write into the frame. A 45 MP develop with the hybrid
  denoise at six threads goes from 28.3 s to 22.6 s. §90's reading
  that the means scaled badly was wrong: they scale with cores; the
  base develop and the wavelets are the memory-bound ones (§128,
  2026-09-20)
- A `look` section: a 3D LUT from a `.cube` or HaldCLUT PNG in
  `~/.local/share/greycard/looks`, applied after the tone curve in
  the table's own encoding with tetrahedral interpolation and a
  strength, the same in the viewport and the export; a LOOK panel
  section lists the tables found; three film presets shipped under
  honest names (Muted Slide, Warm Negative, Red-Filter Mono), built
  from the sliders and tested on what they render (§127, 2026-09-20)
- The chromatic aberration correction runs on the GPU in the editor:
  the green interpolation, the per-tile votes, the resample and the
  color-shift guard as compute, the median, gate and polynomial fit
  on the CPU from a small readback, checked tile by tile against the
  reference; the op takes about 100 ms at 45 MP where it took 300, and
  every base develop is quicker by that. An export after a GPU
  develop remakes its base on the CPU reference, so the exported file
  is the reference's picture (§126, 2026-09-20)
- Focus stacking in core and on the command line: `greycard stack`
  registers the frames neighbor to neighbor, weights each by its
  local sharpness and blends them through a Laplacian pyramid, then
  writes a linear DNG beside the sources with the reference frame's
  color tags and EXIF, or a TIFF; a frame that will not register is
  dropped and reported, never stacked wrong; about 0.6 s a frame at
  24 MP (§125, 2026-09-20)
- XMP sidecars for the meta: a frame's rating, label, keywords, title
  and caption are read from an `IMG.xmp` or `IMG.CR3.xmp` another
  tool wrote, taken once and again only when that file changes, never
  by comparing clocks; with `xmp_sidecars` on in settings (off by
  default) or `--xmp-sidecars`, they are written back into it with
  everything else in the file kept byte for byte; a reject is the
  Bridge and darktable rating of -1; opening a folder writes nothing
  into it (§124, 2026-09-20)
- Culling from the camera's JPEG: C enters a loupe on the embedded
  preview through the monitor profile only, no develop; the arrows
  move with a dozen frames decoded ahead either side, a switch in
  under 15 ms; the rating keys work there; Space or a click shows 1:1
  for focus; V compares two or four frames side by side; a filter
  shows picks or hides rejects in and out of the mode; Enter or any
  develop control develops the frame and the picture swaps to ours
  when it lands; Move rejects… puts the rejected frames and their
  sidecars in a `rejects` folder beside the shoot, never a delete
  (§123, 2026-09-20)
- Camera profiles: a DCP file's matrix pair, forward matrices and
  hue/saturation/value map are read and applied after the camera
  matrix, so a body's own profile from Adobe or a maker renders its
  colors instead of the file's matrices alone; the choice lives in the
  edit as `camera.profile`, embedded by default, and a CAMERA PROFILE
  section lists the profiles in `~/.local/share/greycard/profiles`
  that fit the camera; `greycard develop --camera-profile` on the
  command line. The look table and tone curve inside a DCP are kept
  for a later look line (§122, 2026-09-20)
- The defringe acts on a hue, not on every color: a purple window and
  a green window, each a center, a width and an amount, gate the pass
  on the direction a pixel's chroma departs from its neighborhood's,
  so a red berry on a grey wall is left alone; defaults measured on
  fringed frames (purple 310, green 130, 120 wide); a dropper in the
  LENS panel centers the nearer window on a clicked fringe, with the
  pass switched off while it is in hand so the fringe shows;
  `--defringe-all-hues` on the command line is the old pass (§121,
  2026-09-20)
- On Linux a `.gcd` sidecar is a greycard edit file to the desktop:
  the tarball carries a shared-mime-info type and an icon for it, the
  installer registers them, and opening a sidecar from the file
  manager opens its raw with the edit (§120, 2026-09-20)
- Registration in core: a pyramidal Lucas-Kanade fit of a translation,
  a similarity or an affine between two frames, exposure-invariant,
  sub-pixel to a thousandth on synthetic warps and 0.02 px on a real
  45 MP frame, 150 ms at 24 MP; a residual that tells a failed fit
  from a good one; `greycard register A B` prints what it found. The
  piece the focus stack and the handheld HDR merge wait on (§119,
  2026-09-20)
- The sharpen runs on the GPU in the editor: a new `greycard-gpu`
  crate holds the capture sharpening as WGSL compute in the CPU
  reference's own tiles and order, checked against it to a millionth;
  a slider move reaches the frame in 55 ms at 24 MP and 100 ms at
  45 MP where it took 330 and 580 ms. The export still develops on
  the CPU reference. A GPU error falls back to the CPU for the rest
  of the session; `--cpu-ops` turns the GPU ops off (§118, 2026-09-20)
- A frame carries a rating, a pick or reject flag, a color label,
  keywords, a title and a caption in a `meta` section of its sidecar,
  beside the edit and never inside it, so undo, presets and snapshots
  leave them alone. In the browser and the loupe, 1 to 5 rate and 0
  clears, P picks, X rejects, U unflags, 6 to 9 set red, yellow,
  green and blue and the same key again clears; a badge on the
  thumbnail shows what a frame carries. A sidecar whose meta this
  build cannot read costs that field and never the edit (§117,
  2026-09-20)
- The first Subject mask in a session takes about four seconds where
  it took eight to ten: the CPU provider skips its warm-up run, and a
  provider that failed to load or run a model is remembered in
  `providers.json` beside the model cache, keyed by the model file,
  the adapter and the build, so the WebGPU attempt that fails on
  BiRefNet is paid once and not every launch. Delete the file to
  probe afresh; the log names it (§116, 2026-09-20)
- A press on a slider's handle no longer nudges the value: the handle
  is grabbed where it is and moves only once the pointer has travelled
  past a 4 px dead zone, then tracks the pointer at the grabbed
  offset; a press on the track still jumps, and a press on the label
  or the value text only takes focus, where it used to slam the value
  to an end of the range (§114, 2026-09-20)
- Building from source written out for someone who has neither Rust
  nor a compiler: `docs/building.md` walks the libraries, rustup, the
  clone, the build and the run, with Debian, Fedora and Arch package
  lines and `xcode-select --install` for the Mac, and says the things
  that are not guessable — the Dawn symlink into ONNX Runtime's
  download cache, git being needed to build and not only to clone,
  and the two variables the `#[ignore]`d tests want before they mean
  anything (§113, 2026-09-20)
- Logging done properly: every crate speaks through the `log` or
  `tracing` facade and each binary installs one subscriber. The
  editor's keeps `greycard-ui.log` at info and shows the terminal
  warnings, `-v` and `-vv` say more, `RUST_LOG` decides exactly; the
  file says the version and machine, the GPU and driver, the settings
  path, the display profile and where it came from, the model store
  and the lens database, then per picture what the decoder found
  (camera, size, mosaic, black and white levels), the lens matched,
  and one line per develop with the denoiser's provider and each
  stage's seconds. Silent fallbacks warn: a file with no white
  balance or color matrix, a provider that would not load, a cache
  or settings write that failed, a sidecar that would not parse. A
  panic in any thread lands in the file with its backtrace, and a
  panic in a worker job becomes the failed outcome the editor was
  waiting on instead of a spinner. The command line's `-v` shows
  what a develop found, which used to print unasked; its output is
  unchanged. Windows gets the same file. The stderr tee is gone
  (§112, 2026-09-20)
- The editor keeps a log, `greycard-ui.log` under
  `~/Library/Logs/greycard` on a Mac or `~/.local/state/greycard` on
  Linux, the previous run kept as `.1`, so a tester with no terminal
  open still has something to attach; and a tester's guide for the
  Mac, `docs/testing-on-a-mac.md`, that walks the security dialog
  (§111, 2026-09-20)
- A macOS release: the tarball rolled on a Mac holds `greycard.app`,
  both binaries and Dawn in the bundle with an icon and an ad-hoc
  signature, and `sh install.sh` puts it in `~/Applications`, clears
  the download's quarantine mark that Gatekeeper would otherwise stop
  on, and links the command line into `~/.local/bin`; `package.sh`
  rolls the same reproducible tarball with GNU tar or bsdtar, and the
  release workflow builds on ubuntu-24.04 and macos-15 and publishes
  both, with CI on both too (§110, 2026-09-20)
- Native file dialogs where there is no portal: one request that the
  desktop portal answers on Linux and `rfd` answers everywhere else,
  built and awaited on the event loop's thread since AppKit wants its
  panels there, with the filters' globs taken apart into the
  extensions a native dialog matches on. zbus is a Linux dependency
  now and colord with it, so a Mac build carries no D-Bus stack and no
  failed bus at startup (§109, 2026-09-20)
- The §90 develop table taken on an M-series Mac: a 24 MP base develop
  in 1.9 s where the estimate said 4 to 6, the learned denoiser's
  three tiers in 5.7, 8.7 and 16.8 s where the fast tier's estimate
  said 25, and the profiled denoiser the one op that would rather have
  the wide machine (§109, 2026-09-20)
- The tree builds and runs on macOS: zbus names the `async-io`
  feature it had been getting on Linux alone, from Slint's tray crate
  through Cargo's feature unification, and the CLI's and the bench's
  rpath is `@executable_path` there like the UI's since §106. The
  window comes up on Metal and develops a 102 MP GFX 100S II RAF;
  colord finds no session bus and the output falls back to sRGB
  (§108, 2026-09-20)
- The Contrast slider's neutral at the center of its track, as the
  other Light sliders' zeros are: a logarithmic track on the slider
  control, the value and the edit unchanged (§105, 2026-09-19)
- Dehaze slider in the Detail section: the dark channel prior after
  darktable's haze removal, the transmission fitted on a quarter-size
  grid and closed with each pixel's own luminance, bounded by the
  pixel's own dark channel with the slider's end at a strength of 0.8
  so no channel goes to zero, negative putting haze back, 0.04 s at
  24 MP; Lightroom's Dehaze comes across; `--dehaze` and
  `--dehaze-map` on the CLI (§104, 2026-09-19)
- Texture and Clarity sliders in the Detail section, clearly separate
  from sharpening: one local-contrast op from a guided filter on log
  luminance, Texture the fine band at a few pixels and Clarity the band
  between that and a radius of the long edge over forty, mid-tone
  weighted, faded at the clip, a gain on all three channels so hue
  holds, 0.13 s at 24 MP; a DETAIL section above a SHARPEN section;
  Lightroom's Texture and Clarity come across; `--texture` and
  `--clarity` on the CLI (§103, 2026-09-19)
- The Fill retouch tool works but you can't see where you have drawn:
  the chosen patch's shape is outlined on the picture with its feather
  line inside, contoured from the stroke's coverage so a scribble is
  one ring; the status says when the fill model is at work, missing or
  failed, a missing model is offered, and a fetched one fills at once;
  a `--patch` flag for snapshots (§102, 2026-09-19)
- Separate parametric curve from the usual flexible curve: a
  Parametric mode in CURVES with Highlights, Lights, Darks and
  Shadows and three draggable splits, baked ahead of the point curves
  so the viewport, the export and the masks read one table;
  Lightroom's seven parametric keys come across; a `--panel-scroll`
  flag for snapshots of a section below the fold (§101, 2026-09-19)
- Can't read the defringe slider labels, they get cut off: Radius and
  Threshold under the Defringe toggle, as the sharpen names its own
  (§100, 2026-09-19)
- Add resolution to metadata display: a third line under the shot,
  "5464 × 8192 · 45 MP", the developed picture's size as it is shown,
  so a JPEG reads the same way as a raw (§100, 2026-09-19)
- Slint 1.18 and wgpu 30: the viewport's render module on the new
  major, one real API break applied, the export and the 1:1
  screenshot identical to 1.17's; the filmstrip's `viewport-*` names
  to `content-*` (§91, 2026-09-19)
- Need to be able to scroll through the filmstrip: wheel, drag, the
  selection kept in view, the visible frames' thumbnails made first
  (§89, 2026-09-19)

- Zoomable grid view of all photos, accessible with keybind G: a
  contact sheet over the window, cells from 96 to 512 px on
  Ctrl+wheel or +/-, arrows in two dimensions, Return, Escape, G or a
  double click back to the loupe, thumbnails rendered for the visible
  rows at up to 360 px (§96, 2026-09-19)
- The Tint tool needs a more precise way of choosing the hue: a hue
  ring in the section sharing the grading wheels' picture and press
  arithmetic, angle for hue and radius for amount, the Hue slider in
  tenths of a degree (§95, 2026-09-19)
- The highlights slider does not reach far enough towards the
  mid-tones: its ramp starts a stop under mid grey instead of at it,
  so a region a stop over grey takes six tenths of the slider where
  it took a third; highlights, shadows and whites run ±2 EV instead
  of ±1.5 and ±1, the shadows ramp half a stop wider to keep the
  curve monotonic (§98, 2026-09-19)
- Ability to dial in the strength of the B&W color filters: a
  `strength` on the section, 0 to 3, today's look at one, on the CPU
  and in the shader alike; the shaders parsed and validated in the
  test suite (§87; §94, 2026-09-19)
- Enabling the B&W tool should disable the color mixer: the picture's
  mixer stands down while the conversion is on, its settings kept,
  the section drawn superseded (§94, 2026-09-19)
- Clear display with shot metadata: camera, lens, focal length,
  aperture, shutter and ISO under the file name, the same words from
  the CLI's `info`; ISO and shutter join `Shot` in core (§93,
  2026-09-19)
- `--sharpen` on a JPEG, PNG or TIFF does nothing in the CLI, since
  `run_develop_picture` takes no develop settings; the editor
  sharpens a picture when the section is on. `--exposure` on a
  picture's preview and `--ai-denoise` on a picture were silently
  dropped the same way (§88; fixed §92, 2026-09-19)
- Open Folder says "the desktop offered no file chooser" when
  clicked: an empty filter sent to the portal (§88, 2026-09-19)
- The CLI sharpens inside `develop`'s `finish`, before the lens
  correction; the worker sharpens after it. With a profile that
  moves pixels and the sharpen on, the CLI and the editor do not
  make the same file (§74; moved behind the lens, §88, 2026-09-19)
- The editor opens a blank window for a path that is not there:
  `list_files` checks the extension, not the file (§88, 2026-09-19)
- `--snapshot`, `--screenshot` and `--export` hang forever when the
  first file will not develop: they wait on an image, and a failed
  open only sets the status text. Print the message, exit non-zero;
  a file that cannot be written fails the run too (§88, 2026-09-19)
- A failed folder chooser reaches the user only on stderr; the
  window should say so in its status (§88, 2026-09-19)
- An X-Trans frame is refused with a `{:?}` of the CFA pattern;
  say the mosaic is not supported yet, in words, and at the door
  rather than after preparing the frame (§88, 2026-09-19)
- `greycard models [--fetch TIER|all]` beside `lenses`, so a headless
  machine can get the denoiser weights and the mask models with
  their licenses shown (§88, 2026-09-19)
- The editor has no `--version`, and its help calls it a spike (§88,
  2026-09-19)
- The README's install section, source build, run-time needs and
  how to report a bug; an issue form (§88, 2026-09-19)
- CD: a `v*` tag builds the tarball with the Dawn library, the
  desktop entry, the icon and an installer, and attaches it to a
  GitHub pre-release (§88, 2026-09-19). Untested until the first tag

- In general the Light sliders (highlights, shadows, whites, not blacks)
  are a bit too limited I think. Like the whites really only affect the
  very, very top of the histogram. Highlights don't seem to do nearly
  enough to recover a photo with a lot of DR. Actully, the shadows
  adjustment might be about right? Whites do basically nothing.
  (Highlights and shadows by region through a guided plane, whites a
  white point pivoted at mid grey, the monotonic guard back: §85,
  2026-09-19)
  - A valid alternative could be implementing Dynamic Range Compression

- Need to be able to add a color (HSV?) to the mask area: a Tint,
  hue and amount, on any look and so on a mask (§83, 2026-09-19)

- Need to be able to toggle off individual masks: a switch on every
  shape in a mask's list (§81, 2026-09-19)

- Strong black-and-white support, not just desaturate: a BLACK &
  WHITE section, eight band weights and the classic filters, on
  both paths (§77, 2026-09-18)

- The dual demosaic's VNG4 cannot be skipped, its blend weight is
  nowhere zero on a real frame, but its gradients, its green planes
  and the mask's blur are cheaper, bit for bit: the dual demosaic
  895 to 625 ms at 45 MP (§76, 2026-09-18)

- Perspective: a guided tool, two strokes along lines that should
  be vertical giving the tilt and the turn, or two horizontals for
  the horizontal keystone; the Crop tab in CROP, ROTATE and
  PERSPECTIVE sections (§49, §75, 2026-09-18)
- Perspective adjustments need to have their own subsection, it's
  not immediately clear what they are without dragging them
  (2026-09-18)

- Defringe: axial chromatic aberration and purple fringing, a
  different tool from the lateral correction; RawTherapee's, in
  Oklab, after the lens correction (§13, §61, §74, 2026-09-18)

- The sharpen's tiles widened to 128 with the early stop kept at
  the old 32-pixel grain: 72% border overhead to 16%, a 45 MP
  sharpen 590 to 435 ms and a sharpen slider 0.65 to 0.50 s (§73,
  2026-09-18)

- The denoiser's weights published to the registry's Hugging Face
  address, so the tiers work off a fresh install (§70, 2026-09-18)

- The grain's tonal weighting revisited: it sits in the shadows
  and is absent in a sky, where film grain shows most (§61; §69,
  2026-09-18)

- Warning/dialog when an export will overwrite a file. Add option
  to increment name, overwrite, skip (§68, 2026-09-18)

- The learned denoiser's default blend lower at base ISO, or from
  the measured noise: "best" at full takes fabric weave and
  surface texture off an ISO 100 frame (§61; from the ISO, §67,
  2026-09-18)

- There should be an option to change the canvas color from black to
  different greys (§66, 2026-09-18)

- Main app interface to choose folder to open (§65, 2026-09-18)
- editor should jump to last open photo on launch (§65, 2026-09-18)

- Space bar and Z keys don't zoom, only clicking does. Space should
  zoom 1x, Z for 3x (§64, 2026-09-18)
- Clicking off the canvas shouldn't zoom, it should no-op (§64,
  2026-09-18)
- We should show the zoom amount in the interface (§64, 2026-09-18)
- Key combo for exporting, maybe ctrl+shift+e (§64, 2026-09-18)
- Possible to have an actual dropper for a cursor when using a picker?
  (drawn at the pointer, §64, 2026-09-18)

- The mixer weighted by chroma, its hue and weight read from a
  local mean of a and b: near-grey noise reads as random hue and
  a band's luminance lift prints it as speckle (§61, §63,
  2026-09-18)

- Desperately need global saturation and vibrance sliders (§60,
  2026-09-18)

- The monitor's profile from the panel: colord's for a chosen
  monitor, sRGB, Adobe RGB, Display P3, or a file (§59, 2026-09-18)

- General speedup in the editor: the sharpen's tile blur, the CA
  correction's color-shift guard, the noise estimate and the
  float-to-half conversion; a 45 MP develop from 3.4 s to 2.0 s
  (§56, 2026-09-18)

- White balance (temp and tint sliders) should have color gradients
  showing which way is which (2026-09-18)

- Need more range on the Vignette amount, more than 2EV (five stops,
  2026-09-18)

- The crop frame stuck against an edge; the Object tool drew no
  boxes or picks; a long adjustment name pushed the panel's
  content out; "Show mask" was forced on while a tool was in
  hand; no gamut warning proofing sRGB from an sRGB output; the
  view snapped to the center after a develop with a crop; a hover
  over a history row with another crop bounced the panel (§62,
  2026-09-18)

- An object mask with two or more boxes, or boxes and clicks, got no
  mask: the decoder answers one mask a box in a single call. Each
  box is now its own call, with the clicks inside it, and the masks
  are joined (§58, 2026-09-18)

- Choosing another file from the strip put the new file's look over
  the old picture until the develop landed; the viewport now holds
  the old picture under its own look until the new one arrives
  (§57, 2026-09-18)

- Droppers: Neutral in WHITE BALANCE reads a temperature and tint
  off a click; Pick in CURVES puts a point at the tone under the
  pointer and drags it; Pick in COLOR MIXER chooses the band
  under the pointer and drags its saturation and hue (§55,
  2026-09-17)

- The navigator's rectangle missing after a zoom by key or click:
  a conditional element under the clip's rounded corners, which
  the renderer's cached layer never saw appear (§54, 2026-09-17)

- Edit history in the left panel: every step named for what it
  changed, a click to make it current, a hover to see it; and
  snapshots, whole states kept by name in the sidecar, restored as
  a step (§53, 2026-09-17)
- Presets: named parts of an edit as `.gcp` files under the config
  dir, a PRESETS section to apply, save and import them, a
  Lightroom `.xmp` import with the sections it can map, and
  `greycard presets` to list, import and apply in batch (§52,
  2026-09-17)

- What an export says about itself: an XMP packet with the source's
  name, what the sheet asked for and the whole edit, and
  `OriginalRawFileName` in the EXIF (§51, 2026-09-17)

- JPEG, PNG and TIFF open in the editor and the CLI, through their
  embedded matrix/TRC profile or as sRGB, with their EXIF and lens
  profile; the raw-only sections say so (§50, 2026-09-17)

- Perspective: vertical and horizontal keystone as the camera's
  tilt, a homography in the geometry stage on both paths (§49,
  2026-09-17)

- The panel's sections fold on their headers, remembered between
  runs; each with an effect has a switch on its header that undoes
  it in the picture and keeps its settings; the edit schema is
  version 2 for the NOISE section's own switch (§48, 2026-09-15)

- The sharpen's mask in the viewport: Show mask in DETAIL paints
  the blend red where the sharpen acts; `--sharpen-mask` for a
  screenshot (§47, 2026-09-15)

- Custom export resolution: a typed long edge on the sheet with
  the size it gives, kept in the settings; `--long-edge` beside
  `--export` (§46, 2026-09-15)

- Manual chromatic aberration: red and blue radius scales in the
  LENS section and on the CLI, folded into the profile's model so
  the picture is resampled once (§45, 2026-09-15)

- Navigator, in a new left panel: the frame with the view's
  rectangle, click or drag to move; `--snapshot` writes the whole
  window (§44, 2026-09-15)

- Output sharpening for downsized exports: the capture sharpening's
  deconvolution after the resize, Off, Low, Standard and High on the
  sheet (§43, 2026-09-15)

- Soft proofing: a profile (the export's spaces, or a file) with an
  intent and a gamut warning, S to toggle; the viewport and the
  display table in the export sheet's space (§42, 2026-09-15)

- Clipping: marks at the histogram's corners lit by the channels
  that clip, each a toggle for its warning over the picture, J for
  both; kept in the settings (§41, 2026-09-15)

- EXIF in exports: the source's tags carried into JPEG, PNG and
  TIFF, the size, orientation, software and time the export's own;
  the 16-bit TIFF written whole, LZW under the predictor (§40,
  2026-09-14)

- Lens corrections: distortion, chromatic aberration and vignetting
  from the lensfun database, fetched on first use, matched from the
  file's tags, interpolated to the shot; a manual distortion and
  the scale beside them; `greycard lenses` and `--lens` in the CLI
  (§39, 2026-09-14)

- CI: fmt, clippy and the tests on every push (§40, 2026-09-14);
  green on its first run, 2026-09-15
- The learned denoiser's answers kept as linear DNGs under the
  cache dir, keyed by what the network saw, 8 GB budget (§37,
  2026-09-14)
- The Denoiser's default tile down to 1024 and a plausibility check
  on every tile's answer, since the WebGPU provider returns garbage,
  not an error, when VRAM runs out on the integrated GPU (§37)

- Scopes: waveform, RGB parade and a vectorscope with the skin-tone
  line, off the histogram's compute pass (§38, 2026-09-08)
- Settings file: the export sheet's choices and the scope, kept
  between runs (§38, 2026-09-08)
- The mixer's hue slider shows which color each way goes to (§38,
  2026-09-08)
- Pre-push hook in `hooks/`: fmt, clippy and the tests (§38,
  2026-09-08)

- The eraser: Fill patches made up by LaMa, beside heal and clone
  (§36, 2026-09-07)

- Retouch: heal and clone spots and strokes, sources chosen by the
  engine, pins to move them (§36, 2026-09-07)

- Learned rasters cached as PNGs under the cache dir, keyed by file,
  model and shape (§34, 2026-09-07)

- Orientation from the EXIF tag: portrait frames develop upright
  (rawler leaves it Normal) (§35, 2026-09-07)
- Filmstrip from the camera's preview JPEG, turned as the develop
  is; 40 to 110 ms a file (§35, 2026-09-07)

- Filmstrip pictures follow their files' turns and mirrors; a subject
  found shows its mask at once (2026-09-07)

- `greycard-ai`: `ort` runtime with providers tried in order, model
  registry with hashes and licenses, store fetching on first use
  (§34, 2026-09-07)
- AI masks: Subject (BiRefNet) and Object by click, right-click or
  box (SAM 2.1), guided-filter refined into the brush raster on both
  paths, model sheet before a download (§34, 2026-09-07)

- Grain: scattered crystals from a hash, cubic or tabular, in frame
  units, on the encoded output, the same on both paths (§33,
  2026-09-07)
- Vignette: amount in stops, midpoint, feather, roundness, over the
  frame as shown (§32, 2026-09-07)
- Quarter turns and mirrors, in the geometry, exact on both paths
  (§31, 2026-09-07)
- Masking: brushes that add, subtract or erase, with feather and
  flow, sized by the
  wheel, joined with the gradients; strokes in the sidecar, one
  raster on both paths (§30, 2026-09-07)
- Masking: handles to move, reshape and turn a placed gradient (§29,
  2026-09-07)
- Zoom keys: space to 1:1 and back to fit, Z to 3:1; a click without
  a drag zooms to 1:1 there, another fits (2026-09-07)
- Mask infrastructure: local adjustments carrying a whole look
  (curves and mixer included), linear and radial gradients placed
  by drag, added, subtracted or intersected, named, blended in
  parameter space on both paths (§27, 2026-09-07)
- Color grading: shadows, mid-tones and highlights wheels with
  balance, into the curves' color table (§26, 2026-09-07)
- Color curves against lightness, R/G and B/Y, in Oklab, beside
  the point curves (§25, 2026-09-07)
- Straighten and crop: angle, level tool, aspect presets with 65:24
  and custom, portrait toggle (§24, 2026-09-06)
- Color mixer: hue, saturation and luminance by band, in Oklab
  (§23, 2026-09-06)
- Point curves: a master curve and one per channel, drawn on the
  histogram; the sliders of §19 are the parametric curve (§22, 2026-09-06)
- Capture sharpening, RawTherapee's, with the worker's first cached
  stage (§21, 2026-09-06)
- Export sheet: format, quality, size, color space, profile, the
  desktop's file chooser (§20)
- Tone sliders: highlights, shadows, whites, blacks (§19)
- Edit schema and sidecars (§16), display color management (§17),
  export with the CPU reference (§18)
- Design tokens and the control set, first pass (§14)
- Toolkit: Slint; the egui spike is not needed (§14)
- Create a repo remote
- AI denoise: our own raw-domain UNet trained on the §13 noise model
  (the profiled denoiser stays the path with no model). Data, network,
  training, `Denoiser`, CLI and bench (§37); three tiers beat the
  hybrid in every cell of the bench, base ISO included: v19 (1.2 M,
  2.4 s per 24 MP develop), v15 (2.3 M, 3.3 s), v20 (5.3 M, 4.2 s),
  and hold on Sony, Panasonic and Nikon frames they never trained on.
  In the editor since 2026-09-14: the NOISE panel's tier and blend,
  the registry entries, the CLI's tier names; the answers cached as
  linear DNGs since the same day; the weights published at the
  registry's Hugging Face address (§70, 2026-09-18)
