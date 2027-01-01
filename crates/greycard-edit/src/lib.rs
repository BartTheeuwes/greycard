//! The edit: everything a development needs beyond the file, as a typed
//! struct in physical units (stops, kelvin, Duv), with a schema version
//! and a sidecar that keeps its history and the frame's meta.
//!
//! The engine takes no edit schema (`greycard-core` must not depend on
//! one); this crate depends on the engine and turns an [`Edit`] into the
//! engine's settings. What the viewport does with an edit (exposure, the
//! tone curve) is the consumer's, read from the same struct.
//!
//! Rules: every field has a default, so a sidecar written by an older
//! build loads and a newer build's unknown fields are ignored; a field
//! that changes meaning changes the [`VERSION`] and gets a migration in
//! [`migrate`]; a sidecar from a newer version than this build knows is
//! refused rather than half read.

pub mod auto;
pub mod baseline;
pub mod brush;
pub mod bw;
pub mod camera;
pub mod color;
pub mod curve;
pub mod effects;
pub mod film;
pub mod film_light;
pub mod geometry;
pub mod grading;
pub mod grain;
pub mod harmony;
pub mod history;
pub mod kept;
pub mod key;
pub mod lens;
pub mod lens_blur;
pub mod levels;
pub mod look;
pub mod mask;
pub mod meta;
pub mod mixer;
pub mod negative;
pub mod output_sharpen;
pub mod preset;
pub mod retouch;
pub mod setting;
pub mod sync;
pub mod tint;
pub mod tool_result;
pub mod versions;
pub mod vignette;
pub mod white;
// The mark of the XMP beside a frame that a sidecar keeps; the XMP's
// own reading and writing are greycard-edit-io's.
pub mod xmp;

mod edit;
mod frames;
mod layout;
mod line;
mod loader;
mod migration;
mod noreplace;
mod sections;
mod sidecar;
mod sparse;
mod start;
#[cfg(test)]
mod testing;

pub use bw::BlackWhite;
pub use camera::Camera;
pub use color::Color;
pub use curve::{CurveLut, Curves, Parametric};
pub use effects::Effects;
pub use film::{Film, FilmFormat, GrainLaid, LensFilter};
pub use film_light::FilmLight;
pub use geometry::Geometry;
pub use grading::Grading;
pub use grain::{Grain, LocalGrain};
pub use harmony::Harmony;
pub use history::{describe, describe_step};
pub use lens::{Lens, LensChoice, LensMode};
pub use lens_blur::LensBlur;
pub use look::LookLut;
pub use mask::Mask;
pub use meta::Meta;
pub use mixer::Mixer;
pub use negative::{BaseSource, Negative, NegativeKind};
pub use output_sharpen::OutputSharpen;
pub use preset::{Preset, Section};
pub use tint::Tint;
pub use versions::{LineMut, Version};
pub use vignette::Vignette;
pub use white::{LocalWhite, WhiteShift};

pub use edit::{Adjustment, DetailWants, Edit, Look, MAX_MASKS, overlay_changes};
pub use frames::{
    apply_preset_into, apply_preset_to_line, meta_each_into, meta_into, sync_into, sync_learned,
    turn_into,
};
pub use line::{
    Exported, HISTORY, HandedOver, HeadAt, Line, Measured, Order, Row, Snapshot, Step, TOMBSTONES,
    Written, file_name_of,
};
pub use loader::{ForFrame, Loader, NoStores};
pub use migration::migrate;
pub use noreplace::rename_noreplace;
pub use sections::{
    Demosaic, Detail, DisplayCurve, HotPixels, LEARNED_CHROMA, Learned, Light, Noise, STRUCTURE,
    Sharpen, Tone, WhiteBalance,
};
#[cfg(any(test, feature = "testing"))]
pub use sidecar::fail_next_write;
pub use sidecar::{
    Asides, Bytes, Checked, CopyIs, FileStat, Floors, Listing, NotSaved, OnDisk, Placement,
    SIDECAR_FOLDER, STAGED, Saved, Settled, Sidecar, Staged, aside_at, asides_among, asides_of,
    looked_not_there, replace_synced, rewrite_synced, staged_for,
};
#[cfg(feature = "testing")]
pub use sidecar::{changed_reads, synced_writes};
pub use start::{Start, Starting};

/// The schema version this build writes.
pub const VERSION: u32 = 10;

/// The rendering this build makes of a state: what a state the user
/// makes is stamped with ([`Edit::process`]). Before 1.0 it only
/// records; nothing renders by it, and no old rendering is kept. A
/// state read keeps its own, a later build's too, and renders as this
/// build renders.
///
/// Not in the pictures' key while one process exists: raising it must
/// re-key them (`key::DEVELOP_RECIPE`, or for a change to the finish
/// alone the engine's `edited_pictures::EDITED_RECIPE`, or for one to
/// how a DNG alone is read `greycard_core::decode::DNG_DECODE`, or a
/// Sony ARW alone `greycard_core::decode::SONY_DECODE`, or a picture
/// file alone `greycard_core::picture::PICTURE_DECODE`, or how the
/// Negative section measures its points `key::NEGATIVE_MEASURE`, or
/// how it converts `key::NEGATIVE_CONVERT`, or where its tone range is
/// read `key::NEGATIVE_RANGE`, and
/// `key::PROCESS_KEYED` with it, which a test holds to this).
///
/// 2: the gamut op at the output in the clamp's place (the floor before
/// the per channel curve, the look table read at its cube, the rail, the
/// bound, and the roll at held Oklab hue), 2026-11-22. AgX's rail with
/// no camera profile's curve renders as at 1.
///
/// 3: the capture sharpen reads a merge's levels at its reference
/// frame's exposure, not 2^headroom under it, so its shadows are
/// sharpened as the frame's are, 2026-11-24. A file with no headroom
/// renders as at 2.
///
/// 4: a monochrome DNG's `FixBadPixelsConstant` and `FixBadPixelsList`
/// repaired, as a mosaic's are, 2026-11-24. Any other file renders as
/// at 3.
///
/// 5: the capture sharpen measures its radius on an X-Trans mosaic, as
/// on a Bayer one, where it took 0.75, 2026-11-30. A Bayer or
/// monochrome file renders as at 4.
///
/// 6: the black and white reads its weights over a stretch of hue that
/// widens as a color's saturation falls, from a wide, edge-kept mean of
/// the picture's L, a, and b, so a weight on skin darkens it evenly
/// (issue 369), 2026-12-03. An edit with the black and white off
/// renders as at 5.
///
/// 7: the X-Trans chromatic aberration correction anchors its estimates
/// and edge means on the first sample, so a flat field reads back
/// exactly, 2026-12-05. A Bayer or monochrome file renders as at 6.
///
/// 8: Texture's guided filter takes an epsilon of 0.25 stops squared
/// where it took 0.05, and its band goes through a soft knee of half a
/// stop, so fur, grass, and needles at 1:1 are lifted as fine detail
/// and not held back as edges, 2026-12-08. An edit with Texture at
/// zero, global and in every mask, renders as at 7.
///
/// 9: the X-Trans chromatic aberration correction fits its shift as a
/// lens's, and its guards also take a correction that grows the color
/// difference by less than green changes there above its noise,
/// 2026-12-15. A Bayer or monochrome file, or an X-Trans one with the
/// correction off, renders as at 8.
///
/// 10: a DNG's `OpcodeList3` gain maps applied after the demosaic, a
/// clipped sample held at its clip, and the lens profile's vignetting
/// standing down for a file that corrects its own shading (a gain map
/// in either list), 2026-12-17; and Vignetting Off leaving the file's
/// gain maps out too, 2026-12-19. Any other file renders as at 9.
///
/// 11: the profiled denoise's unbiased inverse corrects for the share
/// of the noise each channel kept through the demosaic, measured for
/// the frame's pattern and method, where it corrected for all of it and
/// lifted every level, the shadows most (a sigma of 0.05 at mid grey
/// lifted mid grey 1% and a level of 0.01 a tenth); and a mosaic whose
/// bins climb as texture does has its noise line held under its quiet
/// bins, which the hot-pixel repair and the dual demosaic's automatic
/// threshold read too, 2026-12-18. So a textured frame can move with
/// the profiled denoise off. A frame whose line is not held renders as
/// at 10 with the profiled denoise off or on a monochrome sensor.
///
/// 12: an X-Trans frame whose demosaic is left at its default develops
/// with Markesteijn's three passes where there is detail and bilinear
/// where there is only noise (`markesteijn-3-bilinear`), so flat noise
/// loses the colored strokes along the rows and columns that
/// Markesteijn alone draws in it, 2026-12-18. A Bayer or monochrome
/// file, or an X-Trans one with a demosaic chosen, renders as at 11.
///
/// 13: a Sony raw saved at the M or S size develops at the camera's
/// white balance, its gains read from the SR2 directory and taken as
/// the analog balance, where rawler's gains of one put the white far
/// below the locus, 2026-12-19. Any other file, and a full-size ARW,
/// renders as at 12.
///
/// 14: the Negative section's automatic black and white points are read
/// off the picture box-averaged into a grid of the frame's shares, not
/// pixel by pixel, so noise and the floor's stray samples of a dim
/// channel no longer set them; and with no crop, a frame in a holder is
/// measured inside the picture area found, the holder, light past the
/// film, and a clear border left out, 2026-12-19. An edit with the
/// section off, a slide, or manual points renders as at 13.
///
/// 15: Dehaze scales its guided filter's epsilon by a merge's headroom
/// squared and its airlight floor by headroom, so a merge with headroom
/// is dehazed as its reference frame is, 2026-12-20. A file with no
/// headroom, or an edit with Dehaze at zero, renders as at 14.
///
/// 16: the Negative section normalizes each channel's density between
/// its own black and white points under one curve of green's contrast,
/// where one gamma served all three, so a film whose channels differ in
/// contrast converts grey; color film's measured red and blue points
/// are moved from each channel's percentiles toward green's through the
/// frame's neutral axis, as far as it is trusted, so colored content
/// does not set them; and a lone sample far under its neighbors in
/// its channel (a dim blue's noise taken to zero) is replaced with their
/// median before the log, 2026-12-20. Every converting edit renders
/// differently, manual points too; an edit with the section off or a
/// slide renders as at 15.
///
/// 17: local contrast shifts Clarity's and Structure's shadow fade and
/// its luminance floor down by a merge's headroom (keeping the
/// highlight fade in file stops below the merge's clip), so a merge's
/// shadows match its reference frame and recovered HDR highlights keep
/// local contrast, 2026-12-21. A file with no headroom, or an edit with
/// local contrast at zero globally and in every mask, renders as at 16.
///
/// 18: a Bayer raw's measured chromatic aberration is a lens's shift
/// fitted to the tiles' votes, as X-Trans's is since 9, where a free
/// polynomial followed a smooth sky's votes and drew fringes; and votes
/// that fit no lens correct nothing; and Highlights, Midtones, and
/// Shadows read a pixel beside an edge as its own side of it, where a
/// sky glowed along a dark ridge, 2026-12-24; and a mask's Refine edge
/// leaves out the Exposure of a Light section switched off, 2026-12-26;
/// and a Heal carries the light around it across along its slope, where
/// a sky's gradient came out as a step at each side, as far as its rim
/// bears the slope out, and a stroke's from across its width, 2026-12-27;
/// and a picture file with a grey profile is read by that profile's
/// curve, where it was read by sRGB's, 2026-12-28; and the resample of
/// the lens correction, and of a straighten or a perspective, is held to
/// the range of the pixels each position is between, where a star or a
/// lamp on a dark sky was ringed by black and colored dots, 2026-12-28;
/// and a Panasonic raw that records as-shot blue exactly equal to green,
/// as its black and white mode does, takes its as-shot white from red
/// alone, where it was green, 2026-12-29; and the profiled denoise runs
/// on a picture file, where it ran on raws alone, 2026-12-29; and a
/// DNG's own hue map and look table go on with its own render,
/// 2026-12-31; and a noisy Bayer raw whose noise comes in clumps, in any
/// color, has it read at the clumps' strength by both denoisers,
/// 2026-12-31; and a mask with a shape no model has made is held to the
/// least it could be with the shape made, where the shape was read as
/// nothing, which left a Subtract or an inversion of it masking more,
/// 2026-12-31; and a converted negative's Highlights, Midtones, and
/// Whites are placed by the range of the picture alone, inside the crop
/// or the holder, where a holder's light took them off it, 2027-01-01.
/// A picture whose aberration is not measured on a Bayer mosaic, and
/// whose edit leaves Highlights, Midtones, Shadows, and Whites at zero,
/// globally and in every mask, and has no refined mask under a Light
/// section off with an Exposure set, and no Heal, and whose file has no
/// grey profile, no such white, and no such tables under its own
/// render, and is no picture file under the profiled denoise, and no
/// denoised raw with such clumps, and whose lens correction moves no
/// pixel, and with no straighten or perspective, and whose masks are
/// all made, renders as at 17.
pub const PROCESS: u32 = 18;

/// The process a state the user makes now takes: [`PROCESS`], or in a
/// test the one it sets for its thread.
pub(crate) fn process_now() -> u32 {
    #[cfg(test)]
    if let Some(p) = testing::PROCESS.get() {
        return p;
    }
    PROCESS
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("sidecar is schema version {0}, this build reads up to {VERSION}")]
    Newer(u32),
    #[error("sidecar: {0}")]
    Json(#[from] serde_json::Error),
    #[error("sidecar: {0}")]
    Io(#[from] std::io::Error),
    #[error("preset: {0}")]
    Preset(String),
    #[error("xmp: {0}")]
    Xmp(String),
    #[error("pp3: {0}")]
    Pp3(String),
    /// A sidecar with states it could not read is never written: the
    /// write would hide their loss (§724).
    #[error("sidecar: {0} of its states could not be read, so it is not written")]
    Unread(usize),
    /// A sidecar a newer build made, whose write floor is past this
    /// build's schema, is read and never written (§724). The plain line
    /// a command says for a frame it holds: "read-only: made with a
    /// newer greycard", the window's words lower-cased.
    #[error("read-only: made with a newer greycard (it asks for schema {0} to write it)")]
    ReadOnly(u32),
}

pub type Result<T> = std::result::Result<T, Error>;
