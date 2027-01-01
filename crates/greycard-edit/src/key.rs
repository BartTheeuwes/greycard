//! The develop key: a name for the picture an edit makes, for the
//! pictures kept of it (the thumbnails and the larger picture made from
//! the edit, notes on thumbnails from the edit).
//!
//! It is a hash of what makes the picture and of nothing else: the
//! edit itself, less what never reaches a pixel (an adjustment's name,
//! its Quick Brush, the schema version it was written at); a recipe
//! number for the pipeline, raised when the same edit comes to make another picture;
//! the version of the learned stages each of its Sky, Landscape and
//! People masks is made by ([`mask_pipelines`]), so a mask made again
//! by a newer rule makes the frames that have one again and no other;
//! the contents of every file outside the sidecar that the develop
//! reads by name: the look's table (a `.cube` or a HaldCLUT, the camera
//! match's fitted tables among them, and its variant for the edit's
//! display curve) and a DCP camera profile; and, when the edit corrects
//! the lens by its profile, the caller's name for the lens database it
//! has (this crate does not know the database). The files are read by
//! the caller and handed in as [`Read`]s: greycard-edit-io's `key`
//! reads them from the user's directories. A refit of a look
//! changes the key of every frame that uses it and of no other, and a
//! database fetched or updated changes the key of every frame whose
//! lens it may correct.
//!
//! The frame's own quarter turns (the sidecar's `turn`) are not in it:
//! the pictures kept under a key are kept as the camera's tag turns the
//! frame, with the frame's turns taken back out, and a turn moves the
//! crop and the masks inside the edit (`Edit::turn`), which the key
//! does see. So a frame turned in the strip keeps the pictures of its
//! edit, and they are turned at draw time like the camera's.
//!
//! The sidecar's history, its ids, its meta (a rating, a flag, the
//! keywords) and its exports are not in it, so a rating does not change
//! the key, and an undo and a redo back to the same edit give the key
//! they gave before.

use crate::Edit;
use crate::mask::{LandscapeGroup, Shape};

/// The pipeline's own part of the key: raise it when the develop comes
/// to make a different picture from the same edit (a change to an op, a
/// default the edit does not store, the shrink that makes the kept
/// pictures), and every picture kept under the old number is never
/// asked for again. It names the learned masks' rasters too, whose
/// print leaves the finish out (`mask_base`), so a change to the finish
/// alone raises the edited pictures' recipes instead
/// (`edited_pictures::EDITED_RECIPE` in the engine).
///
/// 2: a tint blends toward its hue rather than turning it, 2026-10-10.
/// 3: highlights by the frame's own range and whites pivoting at the
/// span's foot, 2026-10-13.
/// 4: a baseline per body (`baseline::for_body`), which the edit does
/// not store, 2026-10-17.
/// 5: a DNG's own warps and bad-pixel lists, 2026-11-01.
/// 6: the mosaic's noise line drawn past its bins of texture, which
/// the automatic dual demosaic threshold and the hot-pixel repair
/// read by default, 2026-11-15.
/// 7: a channel whose noise line shows no slope, or under half the
/// others', is raised to half the sensor's, which the hot-pixel
/// repair, the dual threshold, and both denoisers read, 2026-11-30.
/// 8: a Panasonic's or an Olympus's lens read from its maker note,
/// which a Lens section at its default ("From the file") now matches
/// and corrects, 2026-12-03.
/// 9: a mosaic whose bins climb as texture does has its noise line
/// held under its quiet bins, which the hot-pixel repair, the dual
/// threshold, and both denoisers read, 2026-12-18.
pub const DEVELOP_RECIPE: u32 = 9;

/// The [`crate::PROCESS`] the key was last raised for. A state's
/// process is not in the key while one exists; a new one renders
/// differently, so raising it raises [`DEVELOP_RECIPE`] (or takes the
/// process into the key) and this with it. A process that changes the
/// finish alone raises the edited pictures' recipes instead
/// (`edited_pictures::EDITED_RECIPE` in the engine, whose test holds
/// it to this), since this recipe also names the masks' rasters, whose
/// print leaves the finish out. A process that changes how a DNG alone
/// is read raises [`greycard_core::decode::DNG_DECODE`] instead, named
/// in [`PROCESS_BY_DNG_DECODE`], so no other file's pictures or rasters
/// move; one that changes how a Sony ARW alone is read,
/// [`greycard_core::decode::SONY_DECODE`] and [`PROCESS_BY_SONY_DECODE`]
/// likewise, and a picture file alone,
/// [`greycard_core::picture::PICTURE_DECODE`]; one that changes how the
/// Negative section measures its points alone, [`NEGATIVE_MEASURE`] and
/// [`PROCESS_BY_NEGATIVE_MEASURE`] likewise, so no edit but one
/// measuring them moves; one that changes how the Negative section
/// converts, [`NEGATIVE_CONVERT`] and
/// [`PROCESS_BY_NEGATIVE_CONVERT`] likewise, so no edit but a converting
/// one moves. 2: the gamut op, by the engine's recipes (0x8005 and 0x8006).
/// 3: the capture sharpen at a merge's exposed scale, by the engine's
/// recipes (0x8007 and 0x8008): the sharpen is past the masks' tap, so
/// no raster moves. 4: a monochrome DNG's bad-pixel lists, by
/// `dng-decode-2`. 5: the capture sharpen's radius on an X-Trans
/// mosaic, by the engine's recipes (0x8009 and 0x800a), as at 3. 6: the
/// black and white's weights read over a stretch of hue from a wide
/// mean, by the engine's recipes (0x800b and 0x800c): the finish alone.
/// 7: the X-Trans CA's anchored estimate and edge mean, by the
/// engine's recipes (0x800d and 0x800e), as at 2.
/// 8: Texture's wider epsilon and soft knee, by the engine's recipes
/// (0x800f and 0x8010), as at 3: the Detail section is past the masks'
/// tap.
/// 9: the X-Trans CA's shift fitted as a lens and its guards widened
/// above green's noise, by the engine's recipes (0x8011 and 0x8012), as
/// at 7. 10: a DNG's `OpcodeList3` gain maps, by `dng-decode-3`.
/// 11: the profiled denoise's inverse corrected for the share of the
/// noise the demosaic kept, by the engine's recipes (0x8013 and
/// 0x8014), as at 7: the denoise is before the masks' tap.
/// 12: the X-Trans default demosaic blended with bilinear where the
/// picture is flat, by the engine's recipes (0x8015 and 0x8016), as at
/// 7. 13: a Sony M or S size raw's camera gains, by `sony-decode-1`.
/// 14: the Negative's points measured on a grid and inside a holder, by
/// `negative-measure-2`. 15: Dehaze at a merge's exposed scale, by the
/// engine's recipes (0x8017 and 0x8018), as at 3: Dehaze is past the
/// masks' tap. 16: the Negative's channels normalized between their
/// own points, and its specks taken out, by `negative-convert-1`.
/// 17: Clarity's and Structure's shadow fade and luminance floor at a
/// merge's exposed scale, by the engine's recipes (0x8019 and 0x801a),
/// as at 8: the Detail section is past the masks' tap. 18: the Bayer
/// CA fitted as a lens, the finish's guide at an edge, a mask's Refine
/// edge under a Light section off, a Heal along the slope around it, the
/// lens's and the straighten's resample held to the pixels round it,
/// and noise in clumps read at the clumps' strength, by
/// the engine's recipes (0x8027 and 0x8028; 0x801b to 0x8026 as each
/// came), as at 7: the CA, the lens, and the denoise are before the masks'
/// tap, and the finish is past it; and a picture file's grey profile, by
/// `picture-decode-1`, and its profiled denoise, by `picture-decode-2`;
/// and a Panasonic's as-shot blue taken from red, by the engine's
/// recipes as they stood; and a DNG's own hue map and look table, by
/// `dng-decode-4`; and a converted negative's tone range read on the
/// picture alone, by `negative-range-1`, none of them released.
pub const PROCESS_KEYED: u32 = 18;

/// The processes re-keyed by [`greycard_core::decode::DNG_DECODE`]
/// rather than a recipe, each with the version raised for it: the
/// engine's recipes stay where they were for these, as its test knows.
pub const PROCESS_BY_DNG_DECODE: &[(u32, &str)] = &[
    (4, "dng-decode-2"),
    (10, "dng-decode-3"),
    (18, "dng-decode-4"),
];

/// The processes re-keyed by [`greycard_core::decode::SONY_DECODE`],
/// as [`PROCESS_BY_DNG_DECODE`] by the DNG decode's.
pub const PROCESS_BY_SONY_DECODE: &[(u32, &str)] = &[(13, "sony-decode-1")];

/// The processes re-keyed by [`NEGATIVE_MEASURE`], as
/// [`PROCESS_BY_DNG_DECODE`] by the DNG decode's: only an edit whose
/// conversion measures its points takes it into its key.
pub const PROCESS_BY_NEGATIVE_MEASURE: &[(u32, &str)] = &[(14, "negative-measure-2")];

/// The processes re-keyed by [`NEGATIVE_CONVERT`], as
/// [`PROCESS_BY_DNG_DECODE`] by the DNG decode's: only an edit whose
/// section converts takes it into its key.
pub const PROCESS_BY_NEGATIVE_CONVERT: &[(u32, &str)] = &[(16, "negative-convert-1")];

/// The capture sharpen's guide, by version: taken into the key of an
/// edit whose sharpen reads one ([`Edit::sharpen_reads_guide`]), so
/// the pictures kept of such an edit are made again when it changes,
/// and those of every other edit are kept. 1: what is flat is read off
/// the picture before Texture, Clarity, and Structure, 2026-11-12; an
/// edit with all three at zero makes the picture it made, to the bit.
pub const SHARPEN_GUIDE: &str = "sharpen-guide-1";

/// The Midtones bell's shape, by version: taken into the key of an edit
/// that sets Midtones ([`Edit::sets_midtones`]), so the pictures kept
/// of such an edit are made again when it changes, and those of every
/// other edit are kept. 1: full half a stop under the highlights span's
/// foot, reaching 1.75 stops either way, 2026-11-12.
pub const MIDTONES_SHAPE: &str = "midtones-1";

/// The whites down, by version: taken into the key of an edit with
/// Whites under zero, the picture's or a mask's
/// ([`Edit::sets_whites_down`]), so the pictures kept of such an edit
/// are made again when it changes, and those of every other edit are
/// kept: Whites at zero and up makes the picture it made, to the bit.
/// Keyed on the edit alone, because a key does not read pixels. A
/// Whites-down edit changes its picture wherever the frame reaches the
/// band under white the roll makes its room in, lights or none, and a
/// frame with nothing in the band is the bit it was: a grey 0.12
/// showed at 254 comes out 0.13, 0.48, 1.8, 5, and 10.9 levels darker
/// at Whites -0.25, -0.5, -1, -2, and -3.5 (Channels), and the band
/// starts where 0.12 showed 253, 252, 250, 246, and 237. 3: the
/// white point and a roll over white after it (issue 132), 2026-11-16,
/// past the pictures trial builds kept under 1 and 2.
pub const WHITES_SHAPE: &str = "whites-3";

/// The linear gradient's ramp, by version: taken into the key of an
/// edit with a linear gradient in some mask
/// ([`Edit::has_linear_gradient`]), so the pictures kept of such an
/// edit are made again when it changes, and those of every other edit
/// are kept. 1: Hermite's step, issue 182, 2026-11-18.
pub const LINEAR_RAMP: &str = "linear-ramp-1";

/// An aspect over no crop, by version: taken into the key of an edit
/// whose aspect frames the picture with no crop stored
/// ([`crate::geometry::Geometry::frames_by_aspect`]), so the pictures
/// kept of such an edit are made again and those of every other edit
/// are kept. 1: framed by the aspect as the viewport frames it, where
/// before the pictures were the whole frame, 2026-11-13.
pub const ASPECT_FRAME: &str = "aspect-frame-1";

/// The learned highlight fill, by its implementation's version: taken
/// into the key of an edit whose fill names a version this build has
/// ([`Edit::highlight_fill`]), so the pictures kept of such an edit are
/// made again when the op changes under one name, and those of every
/// other edit are kept. The version's name is in the edit's own JSON
/// already; this is the code that runs it. An edit naming a version
/// this build lacks develops without the fill and does not take it, so
/// a newer build that has that version keys it apart from the picture
/// kept here. 1: the first, 2026-11-19.
pub const HIGHLIGHT_FILL: &str = "highlight-fill-1";

/// The aggressive hot pixel repair, by version: taken into the key of
/// an edit that asks for it ([`crate::HotPixels::Aggressive`]), so the
/// pictures kept of such an edit are made again when it changes, and
/// those of every other edit are kept. The normal repair is the
/// pipeline's own, under [`DEVELOP_RECIPE`]. 1: the gate falling to
/// four sigmas on a frame dense with defects, a defect's bleed not
/// sparing it, and a defect of several sites of one color taken,
/// 2026-12-13.
pub const HOT_PIXELS_AGGRESSIVE: &str = "hot-pixels-aggressive-1";

/// The crop in force at a size other than the source's, by version:
/// taken into the key of an edit whose crop could come out otherwise
/// there ([`crate::geometry::Geometry::crop_depends_on_size`]), so the
/// pictures kept of such an edit are made again and those of every
/// other edit are kept. 1: decided once at the full develop's size and
/// carried to the reduced picture as fractions
/// ([`crate::geometry::Geometry::decided_at`]), where before a crop
/// flush with a leaning edge could fail on the reduced picture's shape
/// and be refitted about the middle, 2026-12-09. A full-size export is
/// the same picture.
pub const CROP_DECIDED: &str = "crop-decided-1";

/// The output sharpen's radius, by version: taken into the key of an
/// edit whose output sharpen acts ([`Edit::output_sharpens`]), so the
/// pictures kept of such an edit are made again and those of every
/// other edit are kept. 1: the radius in the pixels of the picture
/// made, where before it was the full-size picture's and shrank with a
/// smaller one, 2026-11-21: a kept picture, a fraction of full size,
/// sharpens as an export of its size does. A full-size export is the
/// same picture.
pub const OUTPUT_SHARPEN: &str = "output-sharpen-1";

/// How a look table is read, by version: taken into the key of an edit
/// that names a look, so the pictures kept of such an edit are made
/// again when it changes, and those of every other edit are kept. 2: a
/// grey table's part outside its cube keeps its lightness and none of
/// its color (issue 232), 2026-11-28; a color table reads as it did, to
/// the bit.
pub const LOOK_READ: &str = "look-read-2";

/// How the Negative section measures its automatic black and white
/// points, by version: taken into the key of an edit whose conversion
/// measures them ([`crate::Negative::measures_points`]), so the
/// pictures kept of such an edit are made again and those of every
/// other edit are kept. 2: the points read off the picture averaged
/// into a grid of the frame's shares, not pixel by pixel, so noise
/// and the floor's stray zeros of a dim channel no longer set them;
/// and with no crop, a frame in a holder measured inside the picture
/// area found, the holder, light past the film, and a clear border
/// left out, 2026-12-19. Manual points convert as they did, to the bit.
pub const NEGATIVE_MEASURE: &str = "negative-measure-2";

/// How the Negative section converts, by version: taken into the key of
/// an edit whose section converts ([`crate::Negative::converts`]),
/// manual points or measured, so the pictures kept of such an edit are
/// made again and those of every other edit are kept. 1: each channel's
/// density normalized between its own black and white points under one
/// curve of green's contrast, rather than one gamma for all three, and
/// color film's measured red and blue points moved toward the neutral
/// axis from green's by its trust; and a lone sample far under
/// its neighbors in its channel replaced with their median before the
/// log, 2026-12-20.
pub const NEGATIVE_CONVERT: &str = "negative-convert-1";

/// Where a converted negative's tone range is read, by version: taken
/// into the key of an edit whose section converts and which sets a
/// slider placed by that range, Highlights, Midtones, or Whites
/// ([`Edit::places_tones_on_a_negative`]), so the pictures kept of such
/// an edit are made again and those of every other edit are kept. Not
/// [`NEGATIVE_CONVERT`]: the conversion is the bit it was, and that one
/// is in the learned masks' rasters too, which this, past their tap,
/// never moves. 1: read inside the crop, or with none inside the
/// picture area found in a holder, where it was the whole frame's,
/// 2027-01-01. A key does not read pixels, so a negative with neither
/// is made again too, to the bit it was.
pub const NEGATIVE_RANGE: &str = "negative-range-1";

/// The highlight fill's versions this build has, by the names an edit
/// writes: `greycard_ai::highlight::VERSIONS`' names, which this crate
/// cannot see; the engine's tests hold the two equal.
pub const HIGHLIGHT_FILLS: &[&str] = &["hl-1", "hl-2"];

/// The learned masks' stages, by version: raise one when its raster
/// comes to be another from the same shape. greycard-ui's mask cache
/// keys its rasters by these, and the develop key of an edit with such
/// a mask takes them in, so the pictures kept of it are made again.
///
/// The Sky's: the prior, the gate, SAM's outline and the color-line
/// matte. 2: the gate's core over the kept queries, 2026-10-17. 3: the
/// sure sky held up over a diluted map, and its pockets, 2026-10-17.
///
/// Not raised for the Sky's wide raster (`brush::raster_width`, twice
/// as wide on a frame past three of its pixels a texel), which every
/// frame under the rule does not take, to the bit. The frame's size is
/// not in the key, which is made from the sidecar alone (the index
/// makes it without a decode); the mask cache keeps a wide raster in a
/// slot of its own, so a frame past the rule makes its sky again, and
/// what the open frame, an export and every picture made from now on
/// read is the wide one. A picture kept already of such a frame stays
/// until the frame is opened, whose develop makes its own in its
/// place, or its edit changes. Read at that picture's 2048, the two
/// rasters differ by under a level on a 45 MP frame as shot; on a
/// 100 MP one upright by a seventh of a level on average and by up to
/// half the mask in a gap between twigs.
pub const SKY_PIPELINE: &str = "sky-3";
/// The landscape groups' gates and edges.
pub const LANDSCAPE_PIPELINE: &str = "landscape-2";
/// A People mask's routes and the people found.
pub const PART_PIPELINE: &str = "part-2";
/// A whole person's edge, Subject's once a Subject model is in.
pub const PERSON_EDGE: &str = "person-edge-1";
/// An Object mask's crops, its clicks' objects, and its edge
/// (greycard-ai's `object`). 2: a small object looked at in a crop of its
/// own, a click that takes away heeded outside every box, each click after
/// the first prompt changing the one place it is in, and the edge held to
/// the picture's color, or drawn from Subject's matte with fine edges,
/// 2026-12-28. Before 2 an Object had no version in the key. 3: a click
/// that adds, among clicks alone, begins a thing of its own where what it is
/// on is too large for a change, and what a click finds missing has the
/// finer edge too, 2026-12-31.
pub const OBJECT_PIPELINE: &str = "object-3";
/// A Subject's and a Background's fine edges (greycard-ai's
/// `subject::fine`): a second look at a small subject, and hair drawn from
/// the picture. The plain mask has no version, and keeps the key it had.
pub const SUBJECT_FINE: &str = "subject-fine-1";
/// The frame's depth map: greycard-ai's depth wrapper, its
/// normalization, its edge, and the neutral picture it is made on.
/// Raised for any change to those, so every map and every picture
/// drawn from one is made again.
pub const DEPTH_VERSION: &str = "depth-2";
/// The lens blur's op (core's `develop::lens_blur`) and how its depth is
/// brought to the picture's size (`develop::depth_edge`): raised for any
/// change to either that moves a pixel. An edit whose lens blur acts
/// takes it in with [`DEPTH_VERSION`] ([`LENS_BLUR_STAGES`]).
pub const LENS_BLUR: &str = "lens-blur-1";
/// The film simulation's model (`greycard-film`) and the pack it reads
/// (its files pinned by hash in that crate's store): raised for any
/// change to either that moves a pixel. Taken in only while the film
/// acts ([`crate::Film::acts`]), so no key written before it moves.
///
/// 2: per-stock DIR-coupler presets (`presets/couplers.toml`) and
/// Langmuir saturation, 2026-12-21.
///
/// 3: those for the color slides added beside the base pack alone;
/// every other stock back on `film-1`'s gammas, 2026-12-21.
///
/// 4: Shadows and Whites over the print act where the scene has its
/// shadows and its middle (`FilmPrint` in `finish.rs`), 2026-12-21.
pub const FILM: &str = "film-4";
/// The light a film takes from the masks and the vignette
/// ([`crate::FilmLight`]), and what a mask over its print reads: raised
/// for any change to either that moves a pixel. Taken in beside [`FILM`]
/// only by an edit with such light, or with a mask that reads the
/// picture, so no other film's key moves.
///
/// 1: a mask's Exposure, white balance, and Detail and a vignette in the
/// scene go on before the film, where they went on its print; and a
/// Luminance, Color, or refined mask reads the scene, where it read the
/// print.
pub const FILM_LIGHT: &str = "film-light-1";
/// What an acting lens blur's key takes in, in order.
pub const LENS_BLUR_STAGES: &[&str] = &[LENS_BLUR, DEPTH_VERSION];

/// The learned stages `shape`'s raster is made by: Foliage is cut by
/// the found sky, so takes the sky's too; every People mask takes the
/// whole person's edge, which only a whole person reads, so a change
/// to that edge remakes the pictures of the other routes once as well.
pub fn mask_pipelines(shape: &Shape) -> &'static [&'static str] {
    match shape {
        Shape::Sky { .. } => &[SKY_PIPELINE],
        Shape::Landscape {
            group: LandscapeGroup::Foliage,
        } => &[LANDSCAPE_PIPELINE, SKY_PIPELINE],
        Shape::Landscape { .. } => &[LANDSCAPE_PIPELINE],
        Shape::Part { .. } => &[PART_PIPELINE, PERSON_EDGE],
        Shape::Depth { .. } => &[DEPTH_VERSION],
        Shape::Object { .. } => &[OBJECT_PIPELINE],
        Shape::Subject { fine: true } | Shape::Background { fine: true } => &[SUBJECT_FINE],
        _ => &[],
    }
}

/// The key of an edit's picture on a frame whose camera framed less of
/// the picture than the raw keeps (`camera`, the index's and the
/// decode's [`greycard_core::raw::CameraFrame`]): `key`, the edit's own
/// ([`Edit::develop_key_with`]), with the frame taken in where it frames
/// the edit ([`crate::geometry::framed_by_camera`]: no crop stored,
/// `uncropped`, and not a ratio, `by_ratio`, over a centered frame,
/// which frames as with none). Every other key is `key` itself, so the
/// frames of every camera that frames nothing, every edit with a crop,
/// and a ratio over a centered frame keep their pictures.
pub fn framed_key(
    key: u64,
    uncropped: bool,
    by_ratio: bool,
    camera: Option<&greycard_core::raw::CameraFrame>,
) -> u64 {
    let Some(camera) = camera.filter(|c| {
        crate::geometry::framed_by_camera(
            uncropped,
            by_ratio,
            Some(crate::geometry::Crop::of(c.fractions())),
        )
    }) else {
        return key;
    };
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"greycard camera frame\0");
    hasher.update(&key.to_le_bytes());
    hasher.update(camera.to_text().as_bytes());
    let hash = hasher.finalize();
    u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("eight bytes"))
}

/// The key of an edit's picture on a frame that may decode with light
/// over its white (`headroom`, by
/// [`greycard_core::decode::may_have_headroom`] of its file): `key`,
/// the edit's own ([`Edit::develop_key_with`]), with
/// [`greycard_core::decode::HEADROOM`] taken in. The key is made
/// without a decode, so every such file's pictures are made again when
/// the table changes, and those of every other file keep `key`. Taken
/// before [`framed_key`].
pub fn headroom_key(key: u64, headroom: bool) -> u64 {
    if !headroom {
        return key;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"greycard headroom\0");
    hasher.update(&key.to_le_bytes());
    hasher.update(greycard_core::decode::HEADROOM.as_bytes());
    let hash = hasher.finalize();
    u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("eight bytes"))
}

/// The key of an edit's picture on a DNG (`dng`, by
/// [`greycard_core::decode::may_be_dng`] of its file): `key` with
/// [`greycard_core::decode::DNG_DECODE`] taken in, as [`headroom_key`]
/// takes the headroom in, so only DNGs' pictures are made again when
/// how a DNG is read changes. Taken before [`framed_key`].
pub fn dng_decode_key(key: u64, dng: bool) -> u64 {
    if !dng {
        return key;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"greycard dng decode\0");
    hasher.update(&key.to_le_bytes());
    hasher.update(greycard_core::decode::DNG_DECODE.as_bytes());
    let hash = hasher.finalize();
    u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("eight bytes"))
}

/// The key of an edit's picture on a Sony ARW (`arw`, by
/// [`greycard_core::decode::may_be_arw`] of its file): `key` with
/// [`greycard_core::decode::SONY_DECODE`] taken in, as
/// [`dng_decode_key`] takes the DNG decode in, so only ARWs' pictures
/// are made again when how an ARW is read changes. Taken before
/// [`framed_key`].
pub fn sony_decode_key(key: u64, arw: bool) -> u64 {
    if !arw {
        return key;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"greycard sony decode\0");
    hasher.update(&key.to_le_bytes());
    hasher.update(greycard_core::decode::SONY_DECODE.as_bytes());
    let hash = hasher.finalize();
    u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("eight bytes"))
}

/// The key of an edit's picture on a picture file (`picture`, by
/// [`greycard_core::picture::is_picture_path`] of its file): `key` with
/// [`greycard_core::picture::PICTURE_DECODE`] taken in, as
/// [`dng_decode_key`] takes the DNG decode in, so only picture files'
/// pictures are made again when how one is read changes. Taken before
/// [`framed_key`].
pub fn picture_decode_key(key: u64, picture: bool) -> u64 {
    if !picture {
        return key;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"greycard picture decode\0");
    hasher.update(&key.to_le_bytes());
    hasher.update(greycard_core::picture::PICTURE_DECODE.as_bytes());
    let hash = hasher.finalize();
    u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("eight bytes"))
}

/// [`headroom_key`], [`dng_decode_key`], [`sony_decode_key`], and
/// [`picture_decode_key`] of `key`, each where the file at `path` may
/// need it: the decode's part of a picture's key.
pub fn decode_key(key: u64, path: &std::path::Path) -> u64 {
    let key = headroom_key(key, greycard_core::decode::may_have_headroom(path));
    let key = dng_decode_key(key, greycard_core::decode::may_be_dng(path));
    let key = sony_decode_key(key, greycard_core::decode::may_be_arw(path));
    picture_decode_key(key, greycard_core::picture::is_picture_path(path))
}

/// A file the develop of an edit reads outside the sidecar, as the key
/// takes it: its file name, and BLAKE3 of its contents, `None` for a
/// file that is not there or will not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub name: String,
    pub contents: Option<[u8; 32]>,
}

impl Edit {
    /// The key of the picture this edit makes, with `read` the files
    /// its develop reads by name (greycard-edit-io's `key` reads them
    /// from the user's directories). `lenses` names the lens database
    /// the caller develops with (where it was found and when it was
    /// made), `None` for none; it is in the key only while the edit
    /// corrects the lens by its profile. See the module.
    pub fn develop_key_with(&self, read: &[Read], lenses: Option<&str>) -> u64 {
        self.develop_key_by(read, lenses, |shape| {
            mask_pipelines(shape)
                .iter()
                .map(|v| v.to_string())
                .collect()
        })
    }

    /// [`Edit::develop_key_with`] with the masks' stages as
    /// `pipelines` names them: for the tests, which raise one.
    fn develop_key_by(
        &self,
        read: &[Read],
        lenses: Option<&str>,
        pipelines: impl Fn(&Shape) -> Vec<String>,
    ) -> u64 {
        self.develop_key_read(read, lenses, pipelines, Some(LOOK_READ), LENS_BLUR_STAGES)
    }

    /// [`Edit::develop_key_with`] as 0.13.0 made it, before
    /// [`LOOK_READ`]: for the tests that hold a picture kept under it
    /// stale.
    #[cfg(any(test, feature = "testing"))]
    pub fn develop_key_before_look_read(&self, read: &[Read], lenses: Option<&str>) -> u64 {
        self.develop_key_read(
            read,
            lenses,
            |shape| {
                mask_pipelines(shape)
                    .iter()
                    .map(|v| v.to_string())
                    .collect()
            },
            None,
            LENS_BLUR_STAGES,
        )
    }

    /// [`Edit::develop_key_by`] with the look's reading as `look_read`
    /// and an acting lens blur's stages as `lens_blur` names them.
    fn develop_key_read(
        &self,
        read: &[Read],
        lenses: Option<&str>,
        pipelines: impl Fn(&Shape) -> Vec<String>,
        look_read: Option<&str>,
        lens_blur: &[&str],
    ) -> u64 {
        // What reaches no pixel is taken out: the version the edit was
        // written at, the process it was made under while only one
        // renders ([`PROCESS_KEYED`]; left out of the text below), and
        // whether it waits on its frame (a migration that changes
        // nothing changes no picture), an adjustment's name, the Quick
        // Brush that made its mask and what its next stroke is set to,
        // and the light a mask's switched-off white balance keeps for
        // when it goes on again.
        let mut edit = self.without_quick_brushes().into_owned();
        edit.version = 0;
        edit.frame_pending = false;
        for a in &mut edit.adjustments {
            a.name.clear();
            a.look.white_balance = a.look.white_balance.acting();
        }
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"greycard develop key\0");
        hasher.update(&DEVELOP_RECIPE.to_le_bytes());
        // Serde writes a struct's fields in their order and a list in
        // its, and nothing in an edit is a map, so equal edits write
        // equal bytes; the process left out, as the key had it before
        // there was one.
        let json = edit.json_but_process().into_bytes();
        hasher.update(&(json.len() as u64).to_le_bytes());
        hasher.update(&json);
        // The learned masks' stages, each once, in order: only an edit
        // with such a mask takes them in.
        let stages: std::collections::BTreeSet<String> = self
            .adjustments
            .iter()
            .flat_map(|a| &a.mask.components)
            .flat_map(|c| pipelines(&c.shape))
            .collect();
        for stage in stages {
            hasher.update(b"mask stages\0");
            hasher.update(&(stage.len() as u64).to_le_bytes());
            hasher.update(stage.as_bytes());
        }
        if self.sharpen_reads_guide() {
            hasher.update(b"sharpen guide\0");
            hasher.update(&(SHARPEN_GUIDE.len() as u64).to_le_bytes());
            hasher.update(SHARPEN_GUIDE.as_bytes());
        }
        if self.sets_midtones() {
            hasher.update(b"midtones shape\0");
            hasher.update(&(MIDTONES_SHAPE.len() as u64).to_le_bytes());
            hasher.update(MIDTONES_SHAPE.as_bytes());
        }
        if self.sets_whites_down() {
            hasher.update(b"whites shape\0");
            hasher.update(&(WHITES_SHAPE.len() as u64).to_le_bytes());
            hasher.update(WHITES_SHAPE.as_bytes());
        }
        if self.has_linear_gradient() {
            hasher.update(b"linear ramp\0");
            hasher.update(&(LINEAR_RAMP.len() as u64).to_le_bytes());
            hasher.update(LINEAR_RAMP.as_bytes());
        }
        if self.geometry.frames_by_aspect() {
            hasher.update(b"aspect frame\0");
            hasher.update(&(ASPECT_FRAME.len() as u64).to_le_bytes());
            hasher.update(ASPECT_FRAME.as_bytes());
        }
        if self.geometry.crop_depends_on_size() {
            hasher.update(b"crop decided\0");
            hasher.update(&(CROP_DECIDED.len() as u64).to_le_bytes());
            hasher.update(CROP_DECIDED.as_bytes());
        }
        if self.output_sharpens() {
            hasher.update(b"output sharpen\0");
            hasher.update(&(OUTPUT_SHARPEN.len() as u64).to_le_bytes());
            hasher.update(OUTPUT_SHARPEN.as_bytes());
        }
        if self.highlight_fill().is_some() {
            hasher.update(b"highlight fill\0");
            hasher.update(&(HIGHLIGHT_FILL.len() as u64).to_le_bytes());
            hasher.update(HIGHLIGHT_FILL.as_bytes());
        }
        if self.hot_pixels == crate::HotPixels::Aggressive {
            hasher.update(b"hot pixels aggressive\0");
            hasher.update(&(HOT_PIXELS_AGGRESSIVE.len() as u64).to_le_bytes());
            hasher.update(HOT_PIXELS_AGGRESSIVE.as_bytes());
        }
        if let Some(look_read) = look_read.filter(|_| self.look_lut.acting().is_some()) {
            hasher.update(b"look read\0");
            hasher.update(&(look_read.len() as u64).to_le_bytes());
            hasher.update(look_read.as_bytes());
        }
        // The lens blur's op and the depth it reads, while it acts: off,
        // it takes nothing in, so no key written before it moves.
        if self.lens_blur.options().is_some() {
            for stage in lens_blur {
                hasher.update(b"lens blur\0");
                hasher.update(&(stage.len() as u64).to_le_bytes());
                hasher.update(stage.as_bytes());
            }
        }
        if self.negative.converts() {
            hasher.update(b"negative convert\0");
            hasher.update(&(NEGATIVE_CONVERT.len() as u64).to_le_bytes());
            hasher.update(NEGATIVE_CONVERT.as_bytes());
        }
        if self.negative.measures_points() {
            hasher.update(b"negative measure\0");
            hasher.update(&(NEGATIVE_MEASURE.len() as u64).to_le_bytes());
            hasher.update(NEGATIVE_MEASURE.as_bytes());
        }
        if self.places_tones_on_a_negative() {
            hasher.update(b"negative range\0");
            hasher.update(&(NEGATIVE_RANGE.len() as u64).to_le_bytes());
            hasher.update(NEGATIVE_RANGE.as_bytes());
        }
        if self.film.acts() {
            hasher.update(b"film\0");
            hasher.update(&(FILM.len() as u64).to_le_bytes());
            hasher.update(FILM.as_bytes());
        }
        if self.film_reads_masks() {
            hasher.update(b"film light\0");
            hasher.update(&(FILM_LIGHT.len() as u64).to_le_bytes());
            hasher.update(FILM_LIGHT.as_bytes());
        }
        for Read { name, contents } in read {
            hasher.update(&(name.len() as u64).to_le_bytes());
            hasher.update(name.as_bytes());
            match contents {
                Some(hash) => {
                    hasher.update(&[1]);
                    hasher.update(hash);
                }
                None => {
                    hasher.update(&[0]);
                }
            }
        }
        // The database the profile corrections come from, while there are
        // any: one fetched, or updated, is another picture.
        if self.lens.enabled && self.lens.profile {
            let lenses = lenses.unwrap_or_default();
            hasher.update(b"lenses\0");
            hasher.update(&(lenses.len() as u64).to_le_bytes());
            hasher.update(lenses.as_bytes());
        }
        let hash = hasher.finalize();
        u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("eight bytes"))
    }
}

#[cfg(test)]
mod tests {
    /// A new process renders differently, so the pictures kept under
    /// the old one must be made again: raising [`crate::PROCESS`]
    /// without the key fails here. One re-keyed by the DNG or the Sony
    /// decode names the version raised for it, each later than the last
    /// and none past the one in force, and no process is both's.
    #[test]
    fn a_new_process_re_keys_the_pictures() {
        assert_eq!(
            crate::PROCESS,
            super::PROCESS_KEYED,
            "PROCESS was raised: raise DEVELOP_RECIPE (or take the process into \
             the key, or raise DNG_DECODE, SONY_DECODE, PICTURE_DECODE (with a \
             PROCESS_BY_ list of its own), NEGATIVE_MEASURE, or \
             NEGATIVE_CONVERT and name it in PROCESS_BY_DNG_DECODE, \
             PROCESS_BY_SONY_DECODE, PROCESS_BY_NEGATIVE_MEASURE, or \
             PROCESS_BY_NEGATIVE_CONVERT) and set PROCESS_KEYED to it"
        );
        // The DNG decode's 1 came before there were processes; the
        // Sony decode's 1 was raised for one.
        for (prefix, now, by, first) in [
            (
                "dng-decode-",
                greycard_core::decode::DNG_DECODE,
                super::PROCESS_BY_DNG_DECODE,
                1,
            ),
            (
                "sony-decode-",
                greycard_core::decode::SONY_DECODE,
                super::PROCESS_BY_SONY_DECODE,
                0,
            ),
            // The measure's 1 came before there were processes too.
            (
                "negative-measure-",
                super::NEGATIVE_MEASURE,
                super::PROCESS_BY_NEGATIVE_MEASURE,
                1,
            ),
            // The conversion's 1 was raised for one.
            (
                "negative-convert-",
                super::NEGATIVE_CONVERT,
                super::PROCESS_BY_NEGATIVE_CONVERT,
                0,
            ),
        ] {
            let version = |v: &str| -> u32 {
                v.strip_prefix(prefix)
                    .and_then(|n| n.parse().ok())
                    .unwrap_or_else(|| panic!("{prefix}N: {v}"))
            };
            let now = version(now);
            let mut last = (1, first);
            for &(process, decode) in by {
                let decode = version(decode);
                assert!(process > last.0 && process <= crate::PROCESS, "{process}");
                assert!(decode > last.1 && decode <= now, "{decode}");
                last = (process, decode);
            }
        }
        let all = [
            super::PROCESS_BY_DNG_DECODE,
            super::PROCESS_BY_SONY_DECODE,
            super::PROCESS_BY_NEGATIVE_MEASURE,
            super::PROCESS_BY_NEGATIVE_CONVERT,
        ];
        for (i, by) in all.iter().enumerate() {
            for (process, _) in *by {
                assert!(
                    !all[i + 1..]
                        .iter()
                        .any(|other| other.iter().any(|(p, _)| p == process)),
                    "{process}"
                );
            }
        }
    }

    use super::*;
    use crate::Sidecar;

    fn key(edit: &Edit, lenses: Option<&str>) -> u64 {
        edit.develop_key_with(&[], lenses)
    }

    /// The Negative section is in the key when it is on, and out of
    /// it when it is off: a normal positive's key is the one it had
    /// before the section existed, because the off section writes
    /// nothing.
    #[test]
    fn a_negative_on_changes_the_key_and_a_negative_off_keeps_it() {
        let plain = Edit::default();
        assert!(!plain.to_json().contains("\"negative\""));
        let plain_key = key(&plain, None);
        let mut on = plain.clone();
        on.negative = crate::Negative::on(crate::NegativeKind::ColorNegative);
        on.negative.base = [0.72, 0.41, 0.26];
        on.negative.base_source = crate::BaseSource::Sampled;
        assert_ne!(key(&on, None), plain_key);
        // Off again, with the base kept for when it goes back on: the
        // picture is the positive, but the kept base is in the key,
        // as any other kept value is.
        on.negative.enabled = false;
        assert_ne!(key(&on, None), plain_key);
        // The version is zeroed in the key: two edits differing only
        // in the version they were written at have the same key.
        let old = Edit::from_json(r#"{"version": 10, "light": {"exposure": 0.5}}"#).unwrap();
        let mut v10 = old.clone();
        v10.version = 10;
        assert_eq!(key(&old, None), key(&v10, None));
    }

    /// A mask's Refine edge is another picture: the key moves with it,
    /// and back with it.
    #[test]
    fn a_masks_refine_edge_changes_the_key() {
        let mut edit = Edit::default();
        edit.adjustments.push(crate::Adjustment {
            id: 1,
            mask: crate::Mask {
                components: vec![crate::mask::Component {
                    shape: Shape::Subject { fine: false },
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        });
        let plain = key(&edit, None);
        edit.adjustments[0].mask.refine = 0.3;
        let refined = key(&edit, None);
        assert_ne!(plain, refined);
        edit.adjustments[0].mask.refine = 0.6;
        assert_ne!(key(&edit, None), refined);
        edit.adjustments[0].mask.refine = 0.0;
        assert_eq!(key(&edit, None), plain);
    }

    /// The sharpen's guide is in the key of an edit whose sharpen reads
    /// one, and of no other: Detail's Dehaze alone, or Texture with no
    /// sharpen to guide, keeps the key it had.
    #[test]
    fn the_sharpen_guide_is_keyed_only_where_the_sharpen_reads_one() {
        let mut edit = Edit::default();
        edit.detail.dehaze = 0.3;
        assert!(!edit.sharpen_reads_guide());
        edit.detail.texture = 0.5;
        assert!(edit.sharpen_reads_guide());
        edit.detail.texture = 0.0;
        edit.detail.clarity = -0.2;
        assert!(edit.sharpen_reads_guide());
        edit.detail.enabled = false;
        assert!(!edit.sharpen_reads_guide(), "the section off");
        edit.detail.enabled = true;
        edit.sharpen.enabled = false;
        assert!(!edit.sharpen_reads_guide(), "nothing to guide");
    }

    /// The Midtones bell's shape is in the key of an edit that sets
    /// Midtones, the picture's own or a mask's, and of no other.
    #[test]
    fn the_midtones_shape_is_keyed_only_where_midtones_is_set() {
        let mut edit = Edit::default();
        edit.light.tone.shadows = 0.5;
        assert!(!edit.sets_midtones());
        edit.light.tone.midtones = -0.25;
        assert!(edit.sets_midtones());
        edit.light.tone.midtones = 0.0;
        edit.adjustments.push(crate::Adjustment::default());
        assert!(!edit.sets_midtones());
        edit.adjustments[0].look.light.tone.midtones = 1.0;
        assert!(edit.sets_midtones(), "a mask's");
    }

    /// The whites' shape is in the key of an edit with Whites under
    /// zero, the picture's own or a mask's, and of no other: Whites up,
    /// Highlights alone, and a mask's Whites at zero leave the key as it
    /// was. Held against the key made without the shape, so the shape
    /// itself is what keys a Whites-down edit, not its Whites.
    #[test]
    fn the_whites_shape_is_keyed_only_where_whites_is_down() {
        let mut edit = Edit::default();
        edit.light.tone.whites = 0.5;
        edit.light.tone.shadows = 0.5;
        let up = key(&edit, None);
        assert_eq!(up, key_before_the_aspect_frame(&edit), "Whites up");
        edit.light.tone.whites = -0.25;
        assert_ne!(
            key(&edit, None),
            key_before_the_aspect_frame(&edit),
            "Whites down carries the shape"
        );
        edit.light.tone.whites = 0.5;
        assert!(!edit.sets_whites_down());
        edit.light.tone.highlights = -1.0;
        assert!(!edit.sets_whites_down(), "Highlights is master's");
        edit.light.tone.highlights = 0.0;
        edit.light.tone.whites = -0.25;
        assert!(edit.sets_whites_down());
        assert_ne!(key(&edit, None), up);
        edit.light.tone.whites = 0.5;
        edit.adjustments.push(crate::Adjustment::default());
        assert!(!edit.sets_whites_down());
        edit.adjustments[0].look.light.tone.whites = -1.0;
        assert!(edit.sets_whites_down(), "a mask's whites");
        edit.adjustments.clear();
        assert_eq!(key(&edit, None), up);
    }

    /// The linear ramp is in the key of an edit with a linear gradient
    /// in some mask, and of no other: a radial alone keeps the key it
    /// had, so the pictures kept of it stay.
    #[test]
    fn the_linear_ramp_is_keyed_only_where_a_mask_holds_a_linear_gradient() {
        use crate::mask::{Component, Shape};
        let kept = |edit: &Edit| key(edit, None) == key_before_the_aspect_frame(edit);
        let mut edit = Edit::default();
        edit.light.exposure = 0.5;
        assert!(!edit.has_linear_gradient());
        let mut a = crate::Adjustment::default();
        a.look.light.exposure = 1.0;
        a.mask.components.push(Component {
            shape: Shape::Radial {
                center: [0.5, 0.5],
                radius: [0.2, 0.2],
                angle: 0.0,
                feather: 0.5,
            },
            ..Default::default()
        });
        edit.adjustments.push(a);
        assert!(!edit.has_linear_gradient());
        assert!(kept(&edit), "a radial alone");
        edit.adjustments[0].mask.components.push(Component {
            shape: Shape::Linear {
                from: [0.0, 0.0],
                to: [0.3, 0.2],
                curvature: 0.0,
            },
            ..Default::default()
        });
        assert!(edit.has_linear_gradient());
        assert!(!kept(&edit), "a linear gradient carries the ramp");
        edit.adjustments[0].mask.components.remove(0);
        assert!(!kept(&edit), "a linear gradient alone");
    }

    /// The highlight fill off keeps every key as it was; a version this
    /// build has is another picture and carries [`HIGHLIGHT_FILL`]; a
    /// version it lacks develops without the fill but is in the edit's
    /// JSON, so its key is its own, made without the tag.
    #[test]
    fn the_highlight_fill_is_keyed_only_where_this_build_has_its_version() {
        let mut edit = Edit::default();
        edit.light.exposure = 0.5;
        assert_eq!(edit.highlight_fill, None);
        let off = key(&edit, None);
        assert_eq!(off, key_before_the_aspect_frame(&edit), "off, as before");
        edit.highlight_fill = Some("hl-1".into());
        assert_eq!(edit.highlight_fill(), Some("hl-1"));
        let on = key(&edit, None);
        assert_ne!(on, off);
        assert_ne!(
            on,
            key_before_the_aspect_frame(&edit),
            "hl-1 carries the fill's version"
        );
        edit.highlight_fill = Some("hl-2".into());
        assert_eq!(edit.highlight_fill(), Some("hl-2"));
        let second = key(&edit, None);
        assert_ne!(second, on, "hl-2 is another picture than hl-1");
        assert_ne!(second, off);
        assert_ne!(second, key_before_the_aspect_frame(&edit));
        edit.highlight_fill = Some("hl-9".into());
        assert_eq!(edit.highlight_fill(), None, "a version this build lacks");
        let unknown = key(&edit, None);
        assert_ne!(unknown, off, "the name is in the edit's JSON");
        assert_ne!(unknown, on);
        assert_eq!(
            unknown,
            key_before_the_aspect_frame(&edit),
            "and the fill's version is not"
        );
        edit.highlight_fill = None;
        assert_eq!(key(&edit, None), off, "and off again");
    }

    /// An edit that names a look carries [`LOOK_READ`], so its kept
    /// pictures are made again; one with no look keys as before.
    #[test]
    fn the_look_read_is_keyed_only_where_a_look_is_named() {
        let mut edit = Edit::default();
        edit.light.exposure = 0.5;
        assert_eq!(key(&edit, None), key_before_the_aspect_frame(&edit));
        assert_eq!(
            key(&edit, None),
            edit.develop_key_before_look_read(&[], None)
        );
        edit.look_lut.lut = crate::look::LutChoice::Named("Monochrome".into());
        assert_ne!(key(&edit, None), key_before_the_aspect_frame(&edit));
        assert_eq!(
            edit.develop_key_before_look_read(&[], None),
            key_before_the_aspect_frame(&edit),
            "the key as it was"
        );
        // Switched off, no table is read.
        edit.look_lut.enabled = false;
        assert_eq!(key(&edit, None), key_before_the_aspect_frame(&edit));
        edit.look_lut = Default::default();
        assert_eq!(key(&edit, None), key_before_the_aspect_frame(&edit));
    }

    /// A converting section carries [`NEGATIVE_CONVERT`], manual points
    /// or measured, and one measuring its points [`NEGATIVE_MEASURE`]
    /// too, so their kept pictures are made again; a slide and the
    /// section off key as before.
    #[test]
    fn the_negative_measure_and_conversion_are_keyed_only_where_the_section_converts() {
        let kept = |edit: &Edit| key(edit, None) == key_before_the_aspect_frame(edit);
        let mut edit = Edit {
            negative: crate::Negative::on(crate::NegativeKind::ColorNegative),
            ..Edit::default()
        };
        assert!(edit.negative.measures_points());
        assert!(!kept(&edit), "auto points");
        edit.negative.auto_black_white = false;
        assert!(edit.negative.converts());
        assert!(!kept(&edit), "manual points");
        edit.negative = crate::Negative::on(crate::NegativeKind::Slide);
        assert!(kept(&edit), "a slide");
        edit.negative = crate::Negative::on(crate::NegativeKind::BlackWhiteNegative);
        assert!(!kept(&edit), "black and white, auto");
        edit.negative.enabled = false;
        assert!(kept(&edit), "the section off");
    }

    /// [`NEGATIVE_RANGE`] is in the key of a converting edit that sets
    /// Highlights, Midtones, or Whites, the picture's or a mask's, with
    /// auto points or manual, and of no other: the other sliders, a
    /// slide, and the section off leave it out.
    #[test]
    fn the_negative_range_is_keyed_only_where_a_slider_reads_it() {
        use crate::{Negative, NegativeKind, Tone};
        // The key made by hand, with the range's version or without it,
        // for an edit that carries the conversion's and no other.
        let by_hand = |edit: &Edit, range: bool| {
            let mut hasher = blake3::Hasher::new();
            hasher.update(b"greycard develop key\0");
            hasher.update(&DEVELOP_RECIPE.to_le_bytes());
            let mut stripped = edit.clone();
            stripped.version = 0;
            stripped.frame_pending = false;
            let json = stripped.json_but_process().into_bytes();
            let mut take = |tag: &[u8], v: &[u8]| {
                hasher.update(tag);
                hasher.update(&(v.len() as u64).to_le_bytes());
                hasher.update(v);
            };
            take(b"", &json);
            take(b"negative convert\0", NEGATIVE_CONVERT.as_bytes());
            if range {
                take(b"negative range\0", NEGATIVE_RANGE.as_bytes());
            }
            let hash = hasher.finalize();
            u64::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap())
        };
        let mut edit = Edit {
            negative: Negative::on(NegativeKind::ColorNegative),
            ..Edit::default()
        };
        edit.negative.auto_black_white = false;
        edit.lens.enabled = false;
        edit.light.tone.shadows = 0.5;
        edit.light.tone.blacks = 0.5;
        edit.light.tone.contrast = 1.2;
        edit.light.exposure = 0.5;
        assert!(!edit.places_tones_on_a_negative());
        assert_eq!(key(&edit, None), by_hand(&edit, false), "none of them");
        type Set = fn(&mut Tone);
        let set: [(&str, Set); 3] = [
            ("Highlights", |t| t.highlights = -0.5),
            ("Midtones up", |t| t.midtones = 0.5),
            ("Whites up", |t| t.whites = 0.5),
        ];
        for (name, set) in set {
            let mut on = edit.clone();
            set(&mut on.light.tone);
            assert!(on.places_tones_on_a_negative(), "{name}");
            // Midtones carries its own shape's version besides.
            if name != "Midtones up" {
                assert_eq!(key(&on, None), by_hand(&on, true), "{name}");
            }
            on.negative.auto_black_white = true;
            assert!(on.places_tones_on_a_negative(), "{name}, auto points");
            on.negative.enabled = false;
            assert!(!on.places_tones_on_a_negative(), "{name}, the section off");
            on.negative = Negative::on(NegativeKind::Slide);
            assert!(!on.places_tones_on_a_negative(), "{name}, a slide");
            let mut masked = edit.clone();
            masked.adjustments.push(crate::Adjustment::default());
            assert!(!masked.places_tones_on_a_negative());
            set(&mut masked.adjustments[0].look.light.tone);
            assert!(masked.places_tones_on_a_negative(), "{name}, a mask's");
        }
    }

    /// An output sharpen that acts carries [`OUTPUT_SHARPEN`]; one at no
    /// amount or switched off keys as before.
    #[test]
    fn the_output_sharpen_is_keyed_only_where_it_acts() {
        let mut edit = Edit::default();
        edit.output_sharpen.radius = 2.0;
        assert!(!edit.output_sharpens());
        assert_eq!(key(&edit, None), key_before_the_aspect_frame(&edit));
        edit.output_sharpen.amount = 0.5;
        assert!(edit.output_sharpens());
        assert_ne!(
            key(&edit, None),
            key_before_the_aspect_frame(&edit),
            "the radius's version"
        );
        edit.output_sharpen.enabled = false;
        assert!(!edit.output_sharpens());
        assert_eq!(key(&edit, None), key_before_the_aspect_frame(&edit));
    }

    /// A mask's positive share at its own Radius and Threshold acts, as
    /// one at the picture's does (the export sheet's Sharpen gives way
    /// to it); a take with its own does not, nor a share at zero.
    #[test]
    fn a_masks_own_settings_act_only_with_a_positive_share() {
        let mut edit = Edit::default();
        edit.adjustments.push(crate::Adjustment {
            id: 1,
            ..Default::default()
        });
        edit.adjustments[0]
            .mask
            .components
            .push(crate::mask::Component::default());
        let detail = &mut edit.adjustments[0].look.detail;
        detail.output_sharpen_radius = Some(3.0);
        detail.output_sharpen_threshold = Some(0.0);
        assert!(!edit.output_sharpens());
        edit.adjustments[0].look.detail.output_sharpen = -0.5;
        assert!(!edit.output_sharpens());
        edit.adjustments[0].look.detail.output_sharpen = 2.0;
        assert!(edit.output_sharpens());
    }

    /// The key as it was made before [`ASPECT_FRAME`], for an edit with
    /// no mask, no file read, no guide, and no Midtones: the recipe, the
    /// edit, and the lens database while it corrects. The default
    /// edit's key, equal to it, says it is made as the key is.
    fn key_before_the_aspect_frame(edit: &Edit) -> u64 {
        let mut stripped = edit.clone();
        stripped.version = 0;
        stripped.frame_pending = false;
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"greycard develop key\0");
        hasher.update(&DEVELOP_RECIPE.to_le_bytes());
        let json = stripped.json_but_process().into_bytes();
        hasher.update(&(json.len() as u64).to_le_bytes());
        hasher.update(&json);
        if edit.lens.enabled && edit.lens.profile {
            hasher.update(b"lenses\0");
            hasher.update(&0u64.to_le_bytes());
        }
        let bytes = hasher.finalize();
        u64::from_le_bytes(bytes.as_bytes()[..8].try_into().unwrap())
    }

    /// An aspect over no crop, whose kept pictures were the whole frame,
    /// is keyed anew so they are made again; the default edit, a crop
    /// stored, Original as the frame stands, and a tone alone keep the
    /// keys they had.
    #[test]
    fn the_aspect_frame_is_keyed_only_where_an_aspect_frames_with_no_crop() {
        let kept = |edit: &Edit| key(edit, None) == key_before_the_aspect_frame(edit);
        let mut edit = Edit::default();
        assert!(kept(&edit), "the default edit");
        edit.light.exposure = 0.5;
        assert!(kept(&edit), "a tone alone");
        edit.geometry.aspect = crate::geometry::Aspect::Original;
        assert!(kept(&edit), "Original, the whole plane");
        edit.geometry.aspect = crate::geometry::Aspect::Ratio { w: 3.0, h: 2.0 };
        assert!(!kept(&edit), "3:2 over no crop");
        edit.geometry.crop = Some(crate::geometry::Crop {
            x: 0.0,
            y: 0.1,
            w: 1.0,
            h: 0.8,
        });
        assert!(kept(&edit), "a crop stored");
        edit.geometry.crop = None;
        edit.geometry.aspect = crate::geometry::Aspect::Original;
        edit.geometry.portrait = true;
        assert!(!kept(&edit), "Original stood on end");
    }

    /// An edit whose crop came out otherwise at a size other than the
    /// source's, whose kept pictures may show a crop refitted on the
    /// reduced picture, is keyed anew so they are made again; a crop
    /// stored on a picture unturned or turned a quarter, and a tone
    /// alone, keep the keys they had.
    #[test]
    fn the_decided_crop_is_keyed_only_where_the_crop_depends_on_the_size() {
        let kept = |edit: &Edit| key(edit, None) == key_before_the_aspect_frame(edit);
        let mut edit = Edit::default();
        edit.light.exposure = 0.5;
        assert!(kept(&edit), "a tone alone");
        edit.geometry.crop = Some(crate::geometry::Crop {
            x: 0.0,
            y: 0.1,
            w: 1.0,
            h: 0.8,
        });
        assert!(kept(&edit), "a crop stored");
        edit.geometry.turns = 1;
        assert!(kept(&edit), "a crop stored, turned a quarter");
        let leaning = [
            crate::geometry::Geometry {
                angle: 2.0,
                ..edit.geometry.clone()
            },
            crate::geometry::Geometry {
                angle: 2.0,
                crop: None,
                ..edit.geometry.clone()
            },
            crate::geometry::Geometry {
                vertical: 8.0,
                ..edit.geometry.clone()
            },
            crate::geometry::Geometry {
                shear: 5.0,
                ..edit.geometry.clone()
            },
        ];
        for geometry in leaning {
            let said = format!("{geometry:?}");
            edit.geometry = geometry;
            assert!(!kept(&edit), "{said}");
        }
    }

    #[test]
    fn an_undo_and_a_redo_back_to_the_same_picture_give_the_same_key() {
        let mut sidecar = Sidecar::default();
        let before = key(&sidecar.current, None);
        let first = sidecar.current.clone();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure += 1.0;
            sidecar.record(e);
        }
        let brightened = key(&sidecar.current, None);
        assert_ne!(before, brightened, "a brightening is another picture");
        // Back: the edit as it was, from the history's copy.
        sidecar.record(first.clone());
        assert_eq!(key(&sidecar.current, None), before);
        // Forward, by setting the same value again rather than by a copy.
        let mut e = sidecar.current().clone();
        e.light.exposure += 1.0;
        sidecar.record(e);
        assert_eq!(key(&sidecar.current, None), brightened);
        // Through the sidecar's own file and back.
        let json = serde_json::to_string(&sidecar).unwrap();
        let read: Sidecar = crate::sidecar::plain(&json).unwrap();
        assert_eq!(key(&read.current, None), brightened);
    }

    #[test]
    fn a_rating_a_name_and_the_turn_change_no_key_and_the_crop_does() {
        let mut sidecar = Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 0.7;
            sidecar.record(e);
        }
        let k = key(&sidecar.current, None);
        sidecar.meta.rating = 4;
        sidecar.meta.keywords.push("kept".into());
        assert_eq!(
            key(&sidecar.current, None),
            k,
            "a rating is not the picture"
        );
        {
            let mut e = sidecar.current().clone();
            e.version = 1;
            sidecar.record(e);
        }
        assert_eq!(key(&sidecar.current, None), k, "nor is the schema version");
        {
            let mut e = sidecar.current().clone();
            e.frame_pending = true;
            sidecar.record(e);
        }
        assert_eq!(key(&sidecar.current, None), k, "nor the wait on the frame");
        {
            let mut e = sidecar.current().clone();
            e.frame_pending = false;
            sidecar.record(e);
        }
        sidecar.current.adjustments.push(crate::Adjustment {
            id: 3,
            name: "Sky".into(),
            ..Default::default()
        });
        let with = key(&sidecar.current, None);
        {
            let mut e = sidecar.current().clone();
            e.adjustments[0].name = "The sky".into();
            sidecar.record(e);
        }
        assert_eq!(
            key(&sidecar.current, None),
            with,
            "a mask's name is not the picture"
        );
        {
            let mut e = sidecar.current().clone();
            e.adjustments[0].enabled = false;
            sidecar.record(e);
        }
        assert_ne!(key(&sidecar.current, None), with);
        sidecar.current.adjustments.clear();
        assert_eq!(key(&sidecar.current, None), k);

        // The frame's turn is not the picture kept: that is the camera's
        // way up, and turned at draw time.
        sidecar.turn = 1;
        assert_eq!(key(&sidecar.current, None), k, "the frame's turn is not");
        sidecar.turn = 0;
        sidecar.current.geometry.crop = Some(crate::geometry::Crop {
            x: 0.1,
            y: 0.0,
            w: 0.9,
            h: 1.0,
        });
        assert_ne!(key(&sidecar.current, None), k, "the crop is");
    }

    /// The lens database is in the key while the edit corrects the lens
    /// by its profile, and only then.
    #[test]
    fn the_lens_database_is_in_the_key_while_the_profile_corrects() {
        let mut edit = Edit::default();
        assert!(edit.lens.enabled && edit.lens.profile);
        let none = key(&edit, None);
        let fetched = key(&edit, Some("/cache/lensfun/version_2 1760000000"));
        assert_ne!(none, fetched, "a database fetched is another picture");
        assert_ne!(
            fetched,
            key(&edit, Some("/cache/lensfun/version_2 1770000000"))
        );
        edit.lens.profile = false;
        assert_eq!(key(&edit, None), key(&edit, Some("anything")));
        edit.lens.profile = true;
        edit.lens.enabled = false;
        assert_eq!(key(&edit, None), key(&edit, Some("anything")));
    }

    /// A mask's white balance switched off is another picture; the
    /// light it keeps for the switch reaches no pixel and is not in the
    /// key, so two frames off at the global share one whatever they
    /// keep.
    #[test]
    fn a_masks_kept_white_is_not_in_the_key() {
        use crate::LocalWhite;
        let mut edit = Edit::default();
        edit.adjustments.push(crate::Adjustment {
            id: 1,
            ..Default::default()
        });
        let none = key(&edit, None);
        edit.adjustments[0].look.white_balance = LocalWhite::Absolute {
            temperature: 3200.0,
            tint: 0.002,
        };
        let on = key(&edit, None);
        assert_ne!(on, none, "a mask's own white is another picture");
        edit.adjustments[0].look.white_balance = LocalWhite::Kept {
            temperature: 3200.0,
            tint: 0.002,
        };
        assert_eq!(key(&edit, None), none, "switched off, the global's");
        edit.adjustments[0].look.white_balance = LocalWhite::Kept {
            temperature: 8000.0,
            tint: -0.01,
        };
        assert_eq!(key(&edit, None), none, "whatever it keeps");
        edit.adjustments[0].look.white_balance = LocalWhite::Absolute {
            temperature: 3200.0,
            tint: 0.002,
        };
        assert_eq!(key(&edit, None), on, "and back on, the same picture");
    }

    /// A learned mask's stages raised changes the key of an edit with
    /// such a mask and of no other: a Sky's and a Foliage's when the
    /// sky's stages move, a Water's not.
    #[test]
    fn a_learned_mask_s_stages_raised_change_the_keys_of_its_edits_alone() {
        use crate::mask::{Component, LandscapeGroup, Shape};
        let with = |shape: Shape| {
            let mut edit = Edit::default();
            let mut adjustment = crate::Adjustment::default();
            adjustment.mask.components.push(Component {
                shape,
                ..Component::default()
            });
            edit.adjustments.push(adjustment);
            edit
        };
        let raised = |shape: &Shape| -> Vec<String> {
            mask_pipelines(shape)
                .iter()
                .map(|&v| if v == SKY_PIPELINE { "sky-raised" } else { v }.to_string())
                .collect()
        };
        let both = |edit: &Edit| {
            (
                edit.develop_key_with(&[], None),
                edit.develop_key_by(&[], None, raised),
            )
        };
        let (a, b) = both(&with(Shape::Sky { picks: Vec::new() }));
        assert_ne!(a, b, "a Sky");
        let (a, b) = both(&with(Shape::Landscape {
            group: LandscapeGroup::Foliage,
        }));
        assert_ne!(a, b, "a Foliage, cut by the sky");
        let (a, b) = both(&with(Shape::Landscape {
            group: LandscapeGroup::Water,
        }));
        assert_eq!(a, b, "a Water");
        let (a, b) = both(&Edit::default());
        assert_eq!(a, b, "no mask");
        // And the stages are in the key at all: a Sky's key is not the
        // one it would have with no stages.
        assert_ne!(
            with(Shape::Sky { picks: Vec::new() }).develop_key_with(&[], None),
            with(Shape::Sky { picks: Vec::new() }).develop_key_by(&[], None, |_| Vec::new()),
        );
    }

    /// An Object's version is in the key of an edit with one, and fine
    /// edges are another picture; a plain Subject or Background keeps the
    /// key it had before there was a choice.
    #[test]
    fn an_object_and_fine_edges_are_keyed_by_their_versions() {
        use crate::Adjustment;
        use crate::mask::{Component, Shape};
        let object = |fine| Shape::Object {
            picks: Vec::new(),
            boxes: vec![[[0.1, 0.1], [0.4, 0.3]]],
            fine,
        };
        let (object_now, fine_now): (&[_], &[_]) = (&[OBJECT_PIPELINE], &[SUBJECT_FINE]);
        for (plain, fine, versions) in [
            (object(false), object(true), [object_now, object_now]),
            (
                Shape::Subject { fine: false },
                Shape::Subject { fine: true },
                [&[], fine_now],
            ),
            (
                Shape::Background { fine: false },
                Shape::Background { fine: true },
                [&[], fine_now],
            ),
        ] {
            assert_eq!([&plain, &fine].map(mask_pipelines), versions);
            let with = |shape: Shape| {
                let mut edit = Edit::default();
                let mut a = Adjustment::default();
                a.look.light.exposure = 1.0;
                a.mask.components.push(Component {
                    shape,
                    ..Component::default()
                });
                edit.adjustments.push(a);
                edit.develop_key_with(&[], None)
            };
            assert_ne!(with(plain), with(fine));
        }
    }

    /// The lens blur's op and the depth's version are in the key of an
    /// edit whose lens blur acts, and of no other: the default edit and
    /// one with the blur off or at no Amount keep the key they had with
    /// nothing of it taken in, and an acting one's moves with either
    /// version.
    #[test]
    fn the_lens_blur_s_versions_key_its_edits_alone() {
        let key = |edit: &Edit, versions: &[&str]| {
            edit.develop_key_read(
                &[],
                None,
                |shape| {
                    mask_pipelines(shape)
                        .iter()
                        .map(|v| v.to_string())
                        .collect()
                },
                Some(LOOK_READ),
                versions,
            )
        };
        let mut off = Edit::default();
        off.lens_blur.amount = 0.6;
        let mut none = Edit::default();
        none.lens_blur.enabled = true;
        none.lens_blur.amount = 0.0;
        for edit in [&Edit::default(), &off, &none] {
            assert_eq!(edit.develop_key_with(&[], None), key(edit, &[]));
        }
        let mut on = Edit::default();
        on.lens_blur.enabled = true;
        on.lens_blur.amount = 0.6;
        let now = on.develop_key_with(&[], None);
        assert_ne!(now, key(&on, &[]), "the versions are in it");
        assert_eq!(now, key(&on, &[LENS_BLUR, DEPTH_VERSION]));
        assert_ne!(now, key(&on, &["lens-blur-raised", DEPTH_VERSION]));
        assert_ne!(now, key(&on, &[LENS_BLUR, "depth-raised"]));
    }

    /// The film's version is in the key of an edit whose film acts and
    /// of no other; a default film writes nothing, so an edit read from
    /// a file written before it keys as it did.
    #[test]
    fn the_film_keys_its_edits_alone() {
        let before = Edit::from_json(r#"{"version": 10, "light": {"exposure": 0.5}}"#).unwrap();
        let mut now = before.clone();
        now.film = crate::Film::default();
        assert_eq!(
            before.develop_key_with(&[], None),
            now.develop_key_with(&[], None)
        );
        assert!(!now.to_json().contains("film"));
        let mut on = before.clone();
        on.film.enabled = true;
        on.film.negative = "kodak_portra_400".into();
        on.film.paper = "kodak_portra_endura".into();
        let mut off = on.clone();
        off.film.enabled = false;
        let keys = [&before, &on, &off].map(|e| e.develop_key_with(&[], None));
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
    }

    /// The camera's frame takes part in the key of an edit with no
    /// crop, which it frames, and in no other: an edit with a crop, and
    /// a frame the camera framed nothing of, keep their keys.
    #[test]
    fn the_cameras_frame_is_in_the_key_of_an_edit_it_frames() {
        use greycard_core::raw::{CameraFrame, Orientation, Rect};
        let frame = CameraFrame {
            area: Rect {
                x: 8,
                y: 8,
                width: 5184,
                height: 3888,
            },
            frame: Rect {
                x: 8,
                y: 224,
                width: 5184,
                height: 3456,
            },
            orientation: Orientation::Normal,
        };
        let square = CameraFrame {
            frame: Rect {
                x: 656,
                y: 8,
                width: 3888,
                height: 3888,
            },
            ..frame
        };
        let key = key(&Edit::default(), None);
        assert_eq!(framed_key(key, true, false, None), key);
        assert_eq!(
            framed_key(key, false, false, Some(&frame)),
            key,
            "a crop of its own"
        );
        let framed = framed_key(key, true, false, Some(&frame));
        assert_ne!(framed, key);
        assert_ne!(framed_key(key, true, false, Some(&square)), framed);
        assert_eq!(framed_key(key, true, false, Some(&frame)), framed);
        // A ratio over no crop frames as with no camera frame where the
        // frame is centered, and keeps its key; one off center does not.
        assert_eq!(framed_key(key, true, true, Some(&frame)), key);
        let off = CameraFrame {
            frame: Rect {
                y: 8,
                ..frame.frame
            },
            ..frame
        };
        assert_ne!(framed_key(key, true, true, Some(&off)), key);
    }

    /// The headroom's version is in the key of a file that may have
    /// headroom, and of no other: every other file keeps its pictures.
    #[test]
    fn the_headroom_is_keyed_only_where_a_file_may_have_it() {
        let key = key(&Edit::default(), None);
        assert_eq!(headroom_key(key, false), key);
        let cr3 = headroom_key(key, true);
        assert_ne!(cr3, key);
        assert_eq!(headroom_key(key, true), cr3, "the same for the same key");
        assert_ne!(headroom_key(key ^ 1, true), cr3);
        use greycard_core::decode::may_have_headroom;
        use std::path::Path;
        assert!(may_have_headroom(Path::new("a/IMG_0001.CR3")));
        assert!(may_have_headroom(Path::new("b.cr3")));
        for other in ["c.CR2", "d.dng", "e.NEF", "f.cr3.gcd", "cr3"] {
            assert!(!may_have_headroom(Path::new(other)), "{other}");
        }
    }

    /// The DNG decode's version is in the key of a DNG's pictures and
    /// of no other file's (a CR3's takes the headroom alone), so its
    /// raise leaves every other file's key as it was.
    #[test]
    fn the_dng_decode_is_keyed_only_for_a_dng() {
        use greycard_core::decode::may_be_dng;
        use std::path::Path;
        let key = key(&Edit::default(), None);
        assert_eq!(dng_decode_key(key, false), key);
        let dng = dng_decode_key(key, true);
        assert_ne!(dng, key);
        assert_ne!(dng, headroom_key(key, true));
        assert_eq!(dng_decode_key(key, true), dng, "the same for the same key");
        assert_ne!(dng_decode_key(key ^ 1, true), dng);
        assert!(may_be_dng(Path::new("a/L1000001.DNG")));
        assert!(may_be_dng(Path::new("b.dng")));
        for other in ["c.CR3", "d.RAF", "e.NEF", "f.dng.gcd", "dng"] {
            assert!(!may_be_dng(Path::new(other)), "{other}");
        }
        assert_eq!(decode_key(key, Path::new("x.DNG")), dng);
        assert_eq!(decode_key(key, Path::new("x.cr3")), headroom_key(key, true));
        assert_eq!(decode_key(key, Path::new("x.RAF")), key);
        assert_eq!(decode_key(key, Path::new("x.nef")), key);
        // A DNG's key is not the one `linearization-1` made, so its
        // pictures are made again; the others' above never took it.
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"greycard linearization\0");
        hasher.update(&key.to_le_bytes());
        hasher.update(b"linearization-1");
        let before = u64::from_le_bytes(hasher.finalize().as_bytes()[..8].try_into().unwrap());
        assert_ne!(dng, before);
    }

    /// The Sony decode's version is in the key of an ARW's pictures and
    /// of no other file's, so its raise leaves every other file's key
    /// as it was.
    #[test]
    fn the_sony_decode_is_keyed_only_for_an_arw() {
        use std::path::Path;
        let key = key(&Edit::default(), None);
        assert_eq!(sony_decode_key(key, false), key);
        let arw = sony_decode_key(key, true);
        assert_ne!(arw, key);
        assert_ne!(arw, dng_decode_key(key, true));
        assert_ne!(arw, headroom_key(key, true));
        assert_eq!(sony_decode_key(key, true), arw, "the same for the same key");
        assert_ne!(sony_decode_key(key ^ 1, true), arw);
        assert_eq!(decode_key(key, Path::new("a/DSC00001.ARW")), arw);
        assert_eq!(decode_key(key, Path::new("b.arw")), arw);
        assert_eq!(decode_key(key, Path::new("x.arw.gcd")), key);
    }

    /// The picture decode's version is in the key of a picture file's
    /// pictures and of no raw's.
    #[test]
    fn the_picture_decode_is_keyed_only_for_a_picture_file() {
        use std::path::Path;
        let key = key(&Edit::default(), None);
        assert_eq!(picture_decode_key(key, false), key);
        let picture = picture_decode_key(key, true);
        assert_ne!(picture, key);
        assert_ne!(picture, dng_decode_key(key, true));
        assert_ne!(picture, sony_decode_key(key, true));
        assert_ne!(picture_decode_key(key ^ 1, true), picture);
        for name in ["a/scan.tif", "b.PNG", "c.jpg", "d.jxl"] {
            assert_eq!(decode_key(key, Path::new(name)), picture, "{name}");
        }
        assert_eq!(decode_key(key, Path::new("x.png.gcd")), key);
    }

    /// Every raw but an ARW has the decode key it had before the Sony
    /// and the picture decodes were keyed: the headroom's and the DNG
    /// decode's alone, by the same hashes, so the pictures, fills, and
    /// mask bases kept of it are found again.
    #[test]
    fn the_sony_and_picture_decodes_leave_every_other_files_key() {
        use greycard_core::decode::{RAW_EXTENSIONS, may_be_dng, may_have_headroom};
        use std::path::Path;
        let before = |key: u64, path: &Path| {
            dng_decode_key(headroom_key(key, may_have_headroom(path)), may_be_dng(path))
        };
        let edit = key(&Edit::default(), None);
        for key in [edit, 0, u64::MAX, 0x0123_4567_89ab_cdef] {
            for ext in RAW_EXTENSIONS
                .iter()
                .copied()
                .chain(["jpg", "tif", "heic", "png"])
            {
                for name in [format!("a.{ext}"), format!("A.{}", ext.to_uppercase())] {
                    let path = Path::new(&name);
                    if ext == "arw" || greycard_core::picture::is_picture_path(path) {
                        assert_ne!(decode_key(key, path), before(key, path), "{name}");
                    } else {
                        assert_eq!(decode_key(key, path), before(key, path), "{name}");
                    }
                }
            }
        }
    }
}
