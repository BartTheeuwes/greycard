//! The panorama: frames turned about the lens, walked one at a time to
//! camera RGB through the stage list (`Purpose::MergeInput`, the lens's
//! vignetting in camera space), placed on one canvas by the core's
//! `merge::pano`, cut by its `seam`, blended by its `blend`, and
//! written as a linear DNG beside the first source.
//!
//! Two passes over the frames. The first walks each: its luminance,
//! corrected for the lens's distortion, at half and a quarter of the
//! size; its corners; a reduced copy for the exposure and the seams;
//! and its samples, spilled to the hidden folder that holds the
//! output's name while the merge runs, since where a frame lands is
//! not known until every frame has been placed.
//! Each frame is matched with the ones walked before it that may share
//! a view (its neighbors in the order given, two away, and the last
//! with the first), each pair refined by the homography fit. The frames
//! are then placed, all at once, and the canvas, the gains, the seams,
//! and the crop are settled on the reduced copies. The second pass
//! reads each frame back, resamples it once onto the canvas (the lens's
//! distortion, the turn, and the projection in one map), and adds it
//! to the canvas's bands. Held at once: the bands, one frame, and the
//! reduced copies.
//!
//! The reference, whose view and scale the panorama is in, is the
//! frame in the middle of the turn once the frames are placed, unless
//! one is asked; the frame walked first (the middle of the list) gives
//! every frame its white and CA fit.
//!
//! The file's tag keeps how the frames were laid. Given that
//! ([`Options::geometry`]), as a merge made again is, the first pass
//! only walks and spills, and nothing is matched, fitted, leveled,
//! measured for its gains, or cropped: the frames are resampled,
//! seamed, and blended onto the canvas and crop the tag keeps.
//!
//! The command line's `greycard merge pano` and the window's Merge to
//! Panorama both run [`pano`].

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use greycard_ai::denoise::Tier;
use greycard_core::develop::lens::LensCorrection;
use greycard_core::develop::rcd::is_bayer;
use greycard_core::dng::{LinearDngOptions, Merged, write_merged_dng};
use greycard_core::merge::blend::{self, Bands};
use greycard_core::merge::features::{self, Corners, Keypoint};
use greycard_core::merge::pano::{
    self as geo, FrameLens, Kernel, Link, Model as Laid, Placement, Rect, Source,
};
use greycard_core::merge::seam::{Composite, Cut};
use greycard_core::merge::{self, Geometry, PairNoise, Recipe};
use greycard_core::output::OnExists;
use greycard_core::raw::{Orientation, RawFrame, SensorLayout};
use greycard_core::register::{self, Model};
use greycard_core::{CameraImage, decode::RawMetadata};
use greycard_edit::Edit;
use rayon::prelude::*;

use super::give::{self, Editor};
use super::room::Develop;
use super::{Files, Progress, Sources, Step, Walked, heads, walk_loaded};
use crate::stages::{CaFitRef, Facts, MergeCa, MergeInput};
use crate::walk::{DenoiserMemory, Models};
use greycard_ai::ram::Freed;

/// What goes after the first frame's name.
pub const SUFFIX: &str = "-pano";
/// Fewer pairs of corners than this that one homography holds, and two
/// frames are taken to share nothing.
pub const MIN_INLIERS: usize = 16;
/// The most pixels a panorama's canvas, as cropped, is allowed on a
/// machine that does not say its memory; one that does is held to that
/// ([`room`]).
pub const CANVAS_CAP: usize = 100_000_000;
/// The most pixels a panorama is written at whatever the memory: what
/// the file and our own reader hold. The DNG is a classic TIFF, whose
/// offsets end at 4 GiB, and its half floats are 6 bytes a pixel before
/// they are packed; the reader takes a linear DNG up to 536 MP
/// (`decode::rawler_backend`).
pub const CANVAS_MOST: usize = 500_000_000;
/// The most pixels the frames may lie over before the crop: a set
/// placed so far apart is a fit gone astray or a broken recipe, not a
/// panorama.
pub const SPREAD_MOST: usize = 1_600_000_000;
/// What the walk holds a pixel of one frame at its peak: the raw, its
/// develop to camera RGB, and the planes of the frames it is matched
/// with. Measured at 51 on a 24 MP Bayer frame and 40 on a 102 MP one
/// (the note on a panorama as large as memory allows); this is the
/// first and a tenth. A walk with the learned denoiser holds more
/// ([`Network`]).
pub const WALK_BYTES_A_PIXEL: u64 = 56;
/// [`WALK_BYTES_A_PIXEL`] under Mimizan, which searches its prior on the
/// whole frame: 251 counted by the allocator (`tests/pano_memory.rs`),
/// and a tenth.
pub const WALK_BYTES_A_PIXEL_MIMIZAN: u64 = 276;
/// [`WALK_BYTES_A_PIXEL`] with the learned denoiser: a second picture,
/// the plain demosaic beside the network's. Measured at 51 on a 60 MP
/// frame and 49 on a 103 MP one, where the same walks without held 38
/// and 37.
pub const WALK_BYTES_A_PIXEL_LEARNED: u64 = 68;
/// What a walk holds a pixel of the frame while the network runs: the
/// raw, its samples prepared, and the network's picture and weights.
const NETWORK_BYTES_A_PIXEL: u64 = 24;
/// What is left free beside what a merge is reckoned to want: for a
/// reckoning a little short, and for a develop that starts after it.
pub const KEEP_FREE: u64 = 1_000_000_000;
/// How much the canvas is reduced for the exposure, the seams, and the
/// crop.
const STEP: usize = 8;
/// The features' plane is a quarter of the frame, the fit's half.
const FEATURES: f64 = 4.0;
const FIT: f64 = 2.0;
/// How far the homography fit may move a pair from where its features
/// put it, in pixels, before it is taken to have gone astray.
const FIT_LEASH: f64 = 40.0;
/// The residual under which a pair's homography fit is taken, on the
/// fit's own scale ([`register::ALIGNED_RESIDUAL`]'s). A stack's frames
/// are one view, and a twentieth is its bound; a handheld turn's are
/// not quite, since the lens moves as the camera turns and the near
/// and the far shift apart (parallax), which one homography cannot
/// take up. The three frames' pairs came to 0.12 to 0.16; a fit that
/// went into the wrong valley comes in past 0.3 and, there, is past
/// the leash too.
const PANO_RESIDUAL: f32 = 0.25;

/// What the file's writing holds a pixel of the panorama beside the
/// strips in hand: its samples, 12, and what is packed, up to 6.
const WRITE_BYTES_A_PIXEL: u64 = 18;
/// The rows the DNG's writer packs in a strip.
pub(super) const STRIP_ROWS: u64 = 256;
/// What the writer holds a pixel of a strip while it packs it: the half
/// floats and the compressor's symbols, 28 resident and 62 set aside, as
/// its buffers double. What is set aside counts: Windows charges it.
const STRIP_BYTES_A_PIXEL: u64 = 64;
/// The part of [`STRIP_BYTES_A_PIXEL`] that is written to: what an
/// allocator that keeps the block keeps of it.
const STRIP_WRITTEN_A_PIXEL: u64 = 28;

/// What a panorama is asked.
#[derive(Clone)]
pub struct Options {
    /// The frame whose view the others are turned onto, by its place
    /// among the frames; none for the middle of the turn, found once
    /// the frames are placed (the middle of the list is walked first).
    pub reference: Option<usize>,
    /// Where the file goes; none for beside the first frame, named
    /// after it ([`default_output`]).
    pub out: Option<PathBuf>,
    pub on_exists: OnExists,
    /// The learned denoiser in each frame's demosaic's place.
    pub denoiser: Option<&'static greycard_ai::Model>,
    /// The lens database the profile comes from; none for the user's
    /// own, as the develop has it.
    pub lenses: Option<Arc<greycard_lens::Database>>,
    /// How each frame is resampled onto the canvas.
    pub kernel: Kernel,
    /// The frames laid as a recipe keeps them, in place of the fit:
    /// their turns, the lens, the gains, the canvas, and the crop. For
    /// a merge made again ([`super::again`]); `reference` then says
    /// which frame the recipe's reference is.
    pub geometry: Option<Box<merge::Laid>>,
    /// The machine's available memory in bytes, in place of asking the
    /// system: for a test of the limit.
    pub memory: Option<u64>,
    /// Where a freed block goes, in place of trying the allocator: for a
    /// test of the limit.
    pub freed: Option<Freed>,
    /// The window's editor, whose own memory goes before the merge is
    /// refused for want of it; none where nothing else is held.
    pub editor: Option<Editor>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            reference: None,
            out: None,
            on_exists: OnExists::default(),
            denoiser: None,
            lenses: None,
            kernel: Kernel::Lanczos3,
            geometry: None,
            memory: None,
            freed: None,
            editor: None,
        }
    }
}

/// What one pair of frames came to.
#[derive(Debug, Clone)]
pub struct PairReport {
    pub a: usize,
    pub b: usize,
    /// Each frame's corners.
    pub corners: (usize, usize),
    pub matches: usize,
    pub inliers: usize,
    /// The inliers' distance from the features' homography, pixels.
    pub feature_rms: f64,
    /// The homography fit's residual (its own units), and how far it
    /// moved the pair from the features', pixels; none when it did not
    /// hold.
    pub fit: Option<(f32, f64)>,
    /// The pair's points' distance once every frame is placed, pixels.
    pub placed_rms: f64,
    pub seconds: f64,
}

/// What a panorama did.
#[derive(Debug, Clone)]
pub struct Report {
    pub out: PathBuf,
    pub reference: usize,
    pub frames: Vec<String>,
    pub pairs: Vec<PairReport>,
    /// The focal length in pixels from EXIF and the sensor's size
    /// (none when not read: a merge made again reads no lens
    /// database), and as fitted; none for a planar panorama of unknown
    /// focal length.
    pub focal: Option<(Option<f64>, f64)>,
    /// The projection, in words.
    pub projection: String,
    /// The field the frames span, degrees across and down.
    pub span: Option<(f64, f64)>,
    /// Each overlapping pair's per-channel median ratio, the later over
    /// the earlier, and its pixels.
    pub ratios: Vec<(usize, usize, [f64; 3], usize)>,
    /// Each frame's gains onto the reference's scale.
    pub gains: Vec<[f64; 3]>,
    pub canvas: (usize, usize),
    pub crop: Rect,
    pub levels: usize,
    pub kernel: Kernel,
    pub seams: Vec<Cut>,
    /// Points on each frame's seam with the frames before it, in the
    /// written picture's pixels: its middle one by height and one five
    /// sixths of the way down; none for the first frame.
    pub seam_points: Vec<Vec<(usize, usize)>>,
    pub headroom_stops: f32,
    pub noise_profile: [f64; 2],
    pub denoised: bool,
    /// The bytes the canvas's bands held.
    pub bands_bytes: usize,
    /// The bytes the blend was reckoned to want at its peak
    /// ([`wants`]).
    pub wants_bytes: u64,
    /// The same with an allocator that keeps what it is given back
    /// ([`wants_kept`]): what was asked for in its place where a
    /// freed block was seen to be kept ([`greycard_ai::ram::freed_memory`]).
    pub wants_kept_bytes: u64,
    pub seconds: Vec<(&'static str, f64)>,
    pub warnings: Vec<String>,
    /// Why frames that asked for a learned tier went without it.
    pub learned_skipped: Option<super::LearnedSkipped>,
}

/// `<first frame>-pano.dng`, beside the first frame.
pub fn default_output(first: &Path) -> PathBuf {
    let stem = first
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "merge".into());
    let name = format!("{stem}{SUFFIX}.dng");
    match first.parent() {
        Some(dir) => dir.join(name),
        None => PathBuf::from(name),
    }
}

/// The frame a panorama is walked from first: the one asked, or the
/// middle of those given. Asked, it is the reference too; otherwise
/// the reference is the middle of the turn, which the merge finds once
/// the frames are placed ([`geo::Model::middle`]).
pub fn reference_of(count: usize, asked: Option<usize>) -> Result<usize> {
    if count < 2 {
        bail!("a panorama wants two frames or more; got {count}");
    }
    match asked {
        Some(r) if r < count => Ok(r),
        Some(r) => bail!(
            "there is no frame {r}: the frames count from 0 to {}",
            count - 1
        ),
        None => Ok((count - 1) / 2),
    }
}

/// Where frame `b` (its box on the canvas) is blended: the box with
/// `pad` pixels about it, inside `region`, its corner on a multiple of
/// `align` from the region's, so its levels fall on the bands'. None
/// for a frame the region has nothing of.
fn tile_of(b: Rect, region: Rect, align: usize) -> Option<Rect> {
    let pad = 2 * align;
    let wanted = Rect {
        x: b.x.saturating_sub(pad),
        y: b.y.saturating_sub(pad),
        width: b.width + 2 * pad,
        height: b.height + 2 * pad,
    };
    let inside = wanted.intersect(&region)?;
    let x = region.x + (inside.x - region.x) / align * align;
    let y = region.y + (inside.y - region.y) / align * align;
    Some(Rect {
        x,
        y,
        width: inside.x + inside.width - x,
        height: inside.y + inside.height - y,
    })
}

/// `rect`'s pixels, in 64 bits whatever the machine's.
fn area(rect: &Rect) -> u64 {
    (rect.width as u64).saturating_mul(rect.height as u64)
}

/// The bytes the second pass wants at its peak, over what the first has
/// left held: frames of `frame` pixels laid over `tiles` of a `region`
/// of the canvas, in the order they are blended. Counted from the
/// buffers, in bytes a pixel, and a tenth over for what is not:
///
/// - the canvas's bands, RGB and a weight in floats and a third for the
///   levels: 21 1/3 a pixel of the region, whatever the frames. The
///   collapse and the crop are made in their place, and hold less;
/// - beside them, one frame at a time, the largest of: its samples read
///   back (12 a pixel of the frame) and its warp (16 a pixel of its
///   tile); its noise measured where it lies over the one before (13 of
///   the tile and 29 of the overlap); and the fill or the pyramid (26 of
///   the tile), with what the next frame lies over kept (12 of that
///   overlap).
///
/// Or, where it is the larger, the file's writing: its samples and the
/// writer's copy of them for the digest, 24 a pixel, or its samples,
/// what is packed, and one strip in hand. The strips packed at once are
/// held to the same total ([`packed_within`]).
pub fn wants(region: Rect, frame: usize, tiles: &[Rect]) -> u64 {
    let per = |bytes: u64, pixels: u64| bytes.saturating_mul(pixels);
    let shared = |a: Option<&Rect>, b: Option<&Rect>| -> u64 {
        a.zip(b)
            .and_then(|(a, b)| a.intersect(b))
            .map_or(0, |r| area(&r))
    };
    let beside = tiles
        .iter()
        .enumerate()
        .map(|(k, tile)| {
            let own = area(tile);
            let before = shared(k.checked_sub(1).and_then(|j| tiles.get(j)), Some(tile));
            let after = shared(Some(tile), tiles.get(k + 1));
            let warp = per(12, frame as u64)
                .saturating_add(per(16, own))
                .saturating_add(per(12, before));
            let noise = per(13, own).saturating_add(per(29, before));
            let blend = per(26, own).saturating_add(per(12, after));
            warp.max(noise).max(blend)
        })
        .max()
        .unwrap_or(0);
    let bands = per(64, area(&region)) / 3;
    let all = bands
        .saturating_add(beside)
        .max(writing(region.width, region.height));
    all.saturating_add(all / 10)
}

/// [`wants`] where the allocator keeps the large blocks it is given back
/// and hands one out again only for another of about its size, as the
/// Mac's seems to: `blend`, that figure, and over it what the kept
/// blocks do not serve for:
///
/// - the writing's, `strips` strips at once ([`writing_kept`]);
/// - a frame's work of another size than those before it: 12 a pixel of
///   the frame (`frame` pixels) for each of `count` past the third. A
///   margin: a model of such an allocator (`tests/pano_memory.rs`) holds
///   less than the rest of the sum at up to twelve frames.
///
/// Not measured on a Mac.
pub fn wants_kept(blend: u64, region: Rect, frame: usize, count: usize, strips: usize) -> u64 {
    let sizes = (frame as u64)
        .saturating_mul(12)
        .saturating_mul(count.saturating_sub(3) as u64);
    blend
        .saturating_add(writing_kept(region, strips))
        .saturating_add(sizes)
}

/// [`wants`] where the allocator keeps those blocks until it is told to
/// give them back, as it is after each step of the blend and before the
/// writing: `blend`, or the panorama's samples (12 a pixel) and all the
/// writing keeps, where that is more.
pub fn wants_until_told(blend: u64, region: Rect, strips: usize) -> u64 {
    blend.max(
        area(&region)
            .saturating_mul(12)
            .saturating_add(writing_kept(region, strips)),
    )
}

/// What the writing of `region` takes beside its samples, with `strips`
/// strips in hand and nothing of it given back before the end: the
/// writer's copy of the samples for the digest (12 a pixel), what is
/// packed (up to 6), and the strips.
pub(super) fn writing_kept(region: Rect, strips: usize) -> u64 {
    area(&region).saturating_mul(18).saturating_add(
        (region.width as u64)
            .saturating_mul(STRIP_ROWS)
            .saturating_mul(STRIP_WRITTEN_A_PIXEL)
            .saturating_mul(strips as u64),
    )
}

/// What the process holds `at` a point of the merge, to the log.
fn say_held(at: &str) {
    if let Some(held) = greycard_ai::ram::held() {
        log::info!("merge: {} MiB held {at}", held >> 20);
    }
}

/// What the writing of a `width` by `height` file holds: its samples and
/// the writer's copy of them for the digest, or its samples, what is
/// packed, and one strip in hand.
pub(super) fn writing(width: usize, height: usize) -> u64 {
    let pixels = (width as u64).saturating_mul(height as u64);
    pixels.saturating_mul(24).max(
        pixels
            .saturating_mul(WRITE_BYTES_A_PIXEL)
            .saturating_add(strip_bytes(width)),
    )
}

/// What the writer holds of a strip of a file `width` across in hand.
fn strip_bytes(width: usize) -> u64 {
    (width as u64)
        .saturating_mul(STRIP_ROWS)
        .saturating_mul(STRIP_BYTES_A_PIXEL)
}

/// The strips of a `width` by `height` file packed at once within
/// `bytes` in all, at least one: beside [`WRITE_BYTES_A_PIXEL`] each
/// strip in hand holds [`strip_bytes`]. The writer packs one a thread,
/// and with a thread for each of a wide panorama's few strips that was
/// more than its blend held.
pub(super) fn strips_at_once(width: usize, height: usize, bytes: u64) -> usize {
    let pixels = (width as u64).saturating_mul(height as u64);
    let left = bytes.saturating_sub(pixels.saturating_mul(WRITE_BYTES_A_PIXEL));
    usize::try_from(left / strip_bytes(width).max(1))
        .unwrap_or(usize::MAX)
        .max(1)
}

/// `write`, which writes a `width` by `height` file, run with as many
/// strips packed at once as fit in the `bytes` the merge was let have
/// ([`strips_at_once`]): on threads of their own where that is under the
/// pool's.
pub(super) fn packed_within<T: Send>(
    (width, height): (usize, usize),
    bytes: u64,
    write: impl FnOnce() -> T + Send,
) -> Result<T> {
    let most = strips_at_once(width, height, bytes);
    if most >= rayon::current_num_threads() {
        return Ok(write());
    }
    log::info!("merge: {most} of the file's strips packed at once, to stay in the memory");
    Ok(rayon::ThreadPoolBuilder::new()
        .num_threads(most)
        .build()
        .context("the writer's threads")?
        .install(write))
}

/// Where the learned denoiser runs in a walk that has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// On the processor: its working memory is the process's.
    Cpu(Tier),
    /// On a device that shares the machine's memory, and the bytes its
    /// run asks there by the card's table
    /// ([`crate::ai::denoise_needs_of`]). Not measured there.
    Shared(Tier, u64),
    /// On a graphics card with memory of its own, taken to hold it all.
    Card,
}

impl Network {
    /// The bytes the network holds on the processor beside the
    /// frame, whatever the frame's size, since it runs in tiles: 0.9,
    /// 1.4, and 2.1 GB measured on Bayer frames, and a tenth. An X-Trans
    /// tier is taken for its Bayer one.
    fn working(tier: Tier) -> u64 {
        match tier {
            Tier::Fast => 1_000_000_000,
            Tier::Balanced => 1_600_000_000,
            Tier::Best => 2_300_000_000,
        }
    }
}

/// The bytes the first pass wants at its peak for `frames` frames of
/// `frame` pixels: [`WALK_BYTES_A_PIXEL`] of one, and each one's reduced
/// copy, held until every frame is placed. With the learned denoiser,
/// [`WALK_BYTES_A_PIXEL_LEARNED`] of one; on the processor, what is held
/// while the network runs, where that is more, since the two are not
/// held together. On shared memory they are, a session keeping its
/// buffers after a run, so there the one is asked over the other, and
/// never less than on the processor, where a device's failure can put
/// the run. Under Mimizan a frame is [`WALK_BYTES_A_PIXEL_MIMIZAN`]; the
/// learned denoiser still makes its plain picture, once the network has
/// run and beside the network's, 12 more.
pub fn walk_wants(frames: usize, frame: usize, develop: Develop, network: Option<Network>) -> u64 {
    let of = |bytes: u64| bytes.saturating_mul(frame as u64);
    let (plain, pair) = match develop {
        Develop::Mimizan => (
            WALK_BYTES_A_PIXEL_MIMIZAN,
            of(WALK_BYTES_A_PIXEL_MIMIZAN + 12),
        ),
        Develop::Demosaic | Develop::Linear => (WALK_BYTES_A_PIXEL, of(WALK_BYTES_A_PIXEL_LEARNED)),
    };
    let on_cpu = |tier| pair.max(of(NETWORK_BYTES_A_PIXEL).saturating_add(Network::working(tier)));
    let walk = match network {
        None => of(plain),
        Some(Network::Card) => pair,
        Some(Network::Cpu(tier)) => on_cpu(tier),
        Some(Network::Shared(tier, needs)) => pair.saturating_add(needs).max(on_cpu(tier)),
    };
    let copy = of(12) / (STEP * STEP) as u64;
    walk.saturating_add(copy.saturating_mul(frames as u64))
}

/// Where `model`, a tier, runs for frames like `raw`; none where it is
/// not to be had, or the frames have no mosaic it takes, and the plain
/// demosaic stands in.
pub(super) fn network_of(
    model: &'static greycard_ai::Model,
    raw: &RawFrame,
    models: &mut dyn Models,
) -> Option<Network> {
    // As the walk's plan has it: a frame already demosaiced loads no
    // network, nor does any once the card has lost it, and neither is
    // asked for one.
    if crate::ai::learned_off_card() {
        return None;
    }
    let xtrans = match &raw.layout {
        SensorLayout::Cfa(p) if p.is_xtrans() => true,
        SensorLayout::Cfa(p) if is_bayer(p) => false,
        _ => return None,
    };
    let model = greycard_ai::for_mosaic(model, xtrans);
    models.can_denoise(model).ok()?;
    let tier = Tier::of(model);
    Some(match models.denoiser_memory(model) {
        DenoiserMemory::Process => Network::Cpu(tier),
        DenoiserMemory::Shared(needs) => Network::Shared(tier, needs),
        DenoiserMemory::Card => Network::Card,
    })
}

/// What a refusal says of the memory: what would be enough, `wants` and
/// [`KEEP_FREE`], rounded up, and what is free, rounded down, so the two
/// never read the same. Tenths of a GB under ten, whole ones from there.
fn enough_and_free(wants: u64, free: u64) -> (String, String) {
    const TENTH: u64 = 100_000_000;
    let enough = wants.saturating_add(KEEP_FREE).div_ceil(TENTH);
    let free = free / TENTH;
    let said = |tenths: u64, whole: u64| {
        if tenths < 100 {
            format!("{}.{}", tenths / 10, tenths % 10)
        } else {
            whole.to_string()
        }
    };
    (said(enough, enough.div_ceil(10)), said(free, free / 10))
}

/// What this process can be given of `memory` bytes: no more than it
/// can address.
pub(super) fn addressable(memory: u64) -> u64 {
    memory.min(usize::MAX as u64)
}

/// Whether the first pass ([`walk_wants`]) fits in `memory` bytes, the
/// system's available memory, with [`KEEP_FREE`] to spare. Asked of the
/// first frame read, before it is walked. A machine that will not say
/// its memory is not asked.
pub fn walk_room(
    frames: usize,
    frame: usize,
    develop: Develop,
    network: Option<Network>,
    memory: Option<u64>,
) -> Result<()> {
    let Some(memory) = memory.map(addressable) else {
        return Ok(());
    };
    let wants = walk_wants(frames, frame, develop, network);
    log::info!(
        "merge: walking {frames} frames of {:.1} MP{}{} wants about {} MiB; {} MiB available, {} \
         to be left",
        frame as f64 / 1e6,
        match develop {
            Develop::Mimizan => " by Mimizan",
            Develop::Demosaic | Develop::Linear => "",
        },
        match network {
            None => String::new(),
            Some(Network::Cpu(tier)) => format!(", the {tier:?} denoiser on the CPU,"),
            Some(Network::Shared(tier, _)) => format!(", the {tier:?} denoiser on shared memory,"),
            Some(Network::Card) => ", the denoiser on a card,".into(),
        },
        wants >> 20,
        memory >> 20,
        KEEP_FREE >> 20
    );
    frames_fit(wants, memory)
}

/// Whether frames whose merge `wants` so many bytes fit in `memory`
/// bytes with [`KEEP_FREE`] to spare; refused in the words a panorama's
/// walk and a bracket share.
pub(super) fn frames_fit(wants: u64, memory: u64) -> Result<()> {
    if wants.saturating_add(KEEP_FREE) > memory {
        let (enough, free) = enough_and_free(wants, memory);
        bail!(
            "these frames need about {enough} GB of memory and {free} GB is free; close other \
             programs"
        );
    }
    Ok(())
}

/// Whether a panorama of `width` by `height` that `wants` so many bytes
/// more than are held now may be made with `memory` bytes available and
/// [`KEEP_FREE`] of them left: refused past [`CANVAS_MOST`], past the
/// memory, or, on a machine that will not say its memory, past
/// [`CANVAS_CAP`].
pub fn room((width, height): (usize, usize), wants: u64, memory: Option<u64>) -> Result<()> {
    let pixels = (width as u64).saturating_mul(height as u64);
    let mp = pixels as f64 / 1e6;
    let memory = memory.map(addressable);
    log::info!(
        "merge: a panorama of {width}x{height}, {mp:.0} MP, wants about {} MiB more; {}",
        wants >> 20,
        match memory {
            Some(m) => format!("{} MiB available, {} to be left", m >> 20, KEEP_FREE >> 20),
            None => "the system does not say what is available".into(),
        }
    );
    let most = match memory {
        Some(_) => CANVAS_MOST,
        None => CANVAS_CAP,
    };
    if pixels > most as u64 {
        bail!(
            "the panorama would be {} MP, and {} MP is the most; merge fewer frames",
            pixels.div_ceil(1_000_000),
            most / 1_000_000
        );
    }
    if let Some(memory) = memory
        && wants.saturating_add(KEEP_FREE) > memory
    {
        let (enough, free) = enough_and_free(wants, memory);
        bail!(
            "a panorama of {mp:.0} MP needs about {enough} GB of memory and {free} GB is free; \
             close other programs"
        );
    }
    Ok(())
}

/// The edit a panorama's file starts with: the reference frame's, less
/// what the merge did or what was of one frame's geometry. Less the
/// exposure, the learned denoiser, and the highlight fill, as a
/// bracket's; less the lens
/// section, which the merge ran (its profile, a distortion or an
/// aberration set by hand); less the crop, the turn, the retouch, and
/// the masks, which were placed on the reference frame and mean
/// nothing on the canvas. The global look is kept.
pub fn edit_for_pano(reference: &Edit) -> Edit {
    let mut edit = super::edit_for_merge(reference);
    edit.lens = Default::default();
    edit.geometry = Default::default();
    edit.retouch = Default::default();
    edit.adjustments = Vec::new();
    edit
}

/// Whether frames walked under edit `a` and under edit `b` come out
/// alike for a panorama: the same demosaic, hot pixel repair, camera
/// profile, lens section, and learned denoiser. What else an edit
/// holds, a merge's walk does not read.
pub fn walks_alike(a: &Edit, b: &Edit) -> bool {
    a.demosaic == b.demosaic
        && a.hot_pixels == b.hot_pixels
        && a.camera == b.camera
        && a.lens == b.lens
        && a.noise.tier() == b.noise.tier()
}

/// The frames `files` merged into a panorama under `edit`'s demosaic,
/// CA, and lens, and written as a linear DNG beside the first frame
/// unless `options` says where.
pub fn pano(
    files: &[PathBuf],
    edit: &Edit,
    options: &Options,
    models: &mut dyn Models,
    progress: &dyn Progress,
) -> Result<Report> {
    let first = files.first().map(|f| default_output(f)).unwrap_or_default();
    pano_of(&Files(files), &first, edit, options, models, progress)
}

/// A frame's samples, held on disk between the passes.
struct Spill {
    path: PathBuf,
}

impl Spill {
    /// `rgb` written to `path`, made new in the run's own folder, and
    /// removed when it is dropped.
    fn write(path: PathBuf, rgb: &[f32]) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("writing {}", path.display()))?;
        let spill = Spill { path };
        let mut f = std::io::BufWriter::new(file);
        f.write_all(bytemuck::cast_slice(rgb))?;
        f.flush()?;
        Ok(spill)
    }

    fn read(&self, len: usize) -> Result<Vec<f32>> {
        let mut out = vec![0.0f32; len];
        std::fs::File::open(&self.path)
            .and_then(|mut f| f.read_exact(bytemuck::cast_slice_mut(&mut out)))
            .with_context(|| format!("reading back {}", self.path.display()))?;
        Ok(out)
    }
}

impl Drop for Spill {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What the first pass keeps of a frame.
struct Kept {
    /// Its luminance, corrected for the lens, at half the size; held
    /// while a frame to come may pair with it.
    plane: Option<Vec<f32>>,
    corners: Vec<Keypoint>,
    /// Its reduced copy, clipped blocks at the clip, and its size.
    reduced: (Vec<f32>, usize, usize),
    spill: Spill,
}

/// [`pano`] over any [`Sources`], written to `options.out` or else
/// `default_out`.
pub fn pano_of(
    sources: &dyn Sources,
    default_out: &Path,
    edit: &Edit,
    options: &Options,
    models: &mut dyn Models,
    progress: &dyn Progress,
) -> Result<Report> {
    let out = match &options.out {
        Some(p) => p.clone(),
        None => default_out.to_path_buf(),
    };
    // The name held, and the frames spilled in its folder: a merge
    // killed midway leaves one folder, which the next merge to the
    // name clears.
    let reserved = super::hold(sources, &out, options.on_exists)?;
    let mut report = laid(
        sources,
        edit,
        options,
        &reserved,
        &reserved.part(),
        models,
        progress,
    )?;
    report.out = reserved.promote(&report.out)?;
    Ok(report)
}

/// [`pano`] written under the name `reserved` holds, as its file
/// `name` there ([`super::Reserved::join`]), and left there for the
/// caller to promote or not: for a caller that may merge the frames
/// again before it keeps one. The report's `out` is that file;
/// `options.out` and `options.on_exists` are the reservation's to
/// settle, and not read.
pub fn pano_under(
    files: &[PathBuf],
    reserved: &super::Reserved,
    name: &str,
    edit: &Edit,
    options: &Options,
    models: &mut dyn Models,
    progress: &dyn Progress,
) -> Result<Report> {
    laid(
        &Files(files),
        edit,
        options,
        reserved,
        &reserved.join(name),
        models,
        progress,
    )
}

/// The panorama of `sources` written to `to`, in the folder `reserved`
/// holds, which also takes its spilled frames.
fn laid(
    sources: &dyn Sources,
    edit: &Edit,
    options: &Options,
    reserved: &super::Reserved,
    to: &Path,
    models: &mut dyn Models,
    progress: &dyn Progress,
) -> Result<Report> {
    let started = Instant::now();
    let mut seconds: Vec<(&'static str, f64)> = Vec::new();
    let n = sources.len();
    let given = options.geometry.as_ref();
    // The frame walked first, whose white and CA fit every frame takes:
    // the one asked, or the middle of the list. The reference, whose
    // view and scale the panorama is in, is settled once the frames
    // are placed.
    let anchor = reference_of(n, given.map(|g| g.anchor).or(options.reference))?;
    if let Some(g) = given {
        let placed = g.placed.len();
        if placed != n || g.gains.len() != n {
            bail!("the recipe places {placed} frames and the merge has {n}");
        }
    }
    // What the machine can give, asked anew at each check: the first
    // pass has let its frames go by the second. As measured, or none: a
    // failed reading is not the whole of the machine's memory.
    // Short of what a check `wants` and the reserve, the editor's own is
    // let go first.
    let available = |wants: u64| {
        let needs = wants.saturating_add(KEEP_FREE);
        give::available(needs, options.memory, options.editor.as_ref())
    };
    say_held("before the frames are read");
    // One body: the frames' heads, before anything is read whole.
    heads(sources, Some(anchor))?;
    let names: Vec<String> = (0..n).map(|i| sources.name(i)).collect();
    let mut warnings: Vec<String> = Vec::new();
    // Laid already, the lens is the recipe's: the database is not read.
    let lenses = options.lenses.clone().or_else(|| {
        given.is_none().then_some(())?;
        greycard_lens::Store::user()
            .ok()
            .and_then(|s| s.load())
            .map(|(db, _)| Arc::new(db))
    });

    // The reference first: its white is every frame's, and its lens
    // and size are the panorama's.
    let mut kept: Vec<Option<Kept>> = (0..n).map(|_| None).collect();
    let mut order: Vec<usize> = vec![anchor];
    order.extend((0..n).filter(|&k| k != anchor));
    let mut white: Option<[f64; 3]> = None;
    let mut lens: Option<(FrameLens, Vec<LensCorrection>)> = None;
    let mut size = (0usize, 0usize);
    let mut raw_size = (0usize, 0usize);
    // The reference fits the CA once; every other frame takes its fit,
    // or fits its own where the reference made none.
    let fits = super::CaFits::Once.under(edit);
    let mut ca = match fits {
        super::CaFits::Off => MergeCa::Off,
        _ => MergeCa::Make,
    };
    let mut ref_walked: Option<Walked> = None;
    // Each frame's tags, its samples let go: the reference's go into
    // the file.
    let mut frame_tags: Vec<Option<(RawFrame, RawMetadata)>> = (0..n).map(|_| None).collect();
    let mut denoised = false;
    let mut skipped = Vec::new();
    let mut links: Vec<Link> = Vec::new();
    let mut pairs: Vec<PairReport> = Vec::new();
    let mut walk_s = 0.0;
    let mut features_s = 0.0;
    let mut fit_s = 0.0;
    let mut focal_mm: Option<f32> = None;
    // Frames walked, most recent last, whose planes are held.
    let mut recent: Vec<usize> = Vec::new();
    for (step, &k) in order.iter().enumerate() {
        progress.step(Step::Frame {
            index: step + 1,
            of: n,
        });
        let t = Instant::now();
        let (raw, metadata) = sources.load(k)?;
        if k != anchor && (raw.width, raw.height) != raw_size {
            bail!(
                "{} is {}x{} and the reference {}x{}: a panorama wants frames of one size",
                names[k],
                raw.width,
                raw.height,
                raw_size.0,
                raw_size.1
            );
        }
        if k != anchor && raw.shot.focal_length != focal_mm {
            bail!(
                "{} was shot at another focal length than the reference: a panorama wants \
                 frames of one focal length",
                names[k]
            );
        }
        if k == anchor {
            let network = options.denoiser.and_then(|m| network_of(m, &raw, models));
            let develop = Develop::of(&raw.layout, edit);
            let frame = raw.width.saturating_mul(raw.height);
            let memory = available(walk_wants(n, frame, develop, network));
            walk_room(n, frame, develop, network, memory)?;
            raw_size = (raw.width, raw.height);
            focal_mm = raw.shot.focal_length;
            // The reference's lens is the panorama's: the profile is
            // read from it before it is walked.
            let crop = raw.effective_crop();
            let corrections = match given {
                Some(g) => g.lens.clone(),
                None => lens_of(edit, &raw, (crop.width, crop.height), lenses.as_deref()),
            };
            if corrections.is_empty() {
                let said = match given {
                    Some(_) => "the frames were not corrected for their lens when they were \
                                merged, and are not now"
                        .to_string(),
                    None => uncorrected(edit, &raw, lenses.is_some()),
                };
                log::info!("merge: {said}");
                warnings.push(said);
            }
            lens = Some((
                FrameLens::of(&corrections, crop.width, crop.height),
                corrections,
            ));
        }
        // The vignetting runs in the walk, in camera space, before
        // anything reads the frame; the distortion is the warp's.
        let vignetting: Vec<LensCorrection> = lens
            .as_ref()
            .map(|(_, c)| c.iter().filter_map(vignetting_only).collect())
            .unwrap_or_default();
        let (f, frame, meta) = walk_loaded(
            &names[k],
            raw,
            metadata,
            edit,
            MergeInput {
                white,
                reconstruct: true,
                denoiser: options.denoiser,
                ca: ca.clone(),
                lens: vignetting,
            },
            models,
        )?;
        if let Some(why) = &f.stood_in {
            let said = format!("the learned denoiser stood down: {why}");
            if !warnings.contains(&said) {
                warnings.push(said);
            }
        }
        denoised |= f.denoised;
        skipped.push(f.learned_skipped);
        if k == anchor {
            ca = match &f.ca_fit {
                Some(fit) => MergeCa::Take(CaFitRef(fit.clone())),
                None if fits == super::CaFits::Off => MergeCa::Off,
                None => MergeCa::Own,
            };
            size = (f.width, f.height);
            white = Some(f.gains.map(f64::from));
            let (fl, _) = lens.as_ref().expect("the reference's lens");
            if (fl.width, fl.height) != size {
                bail!(
                    "{}: the walk's size is not its crop's: a panorama wants a plain raw",
                    names[k]
                );
            }
        } else if (f.width, f.height) != size {
            bail!(
                "{} is {}x{} and the reference {}x{}: a panorama wants frames of one size",
                names[k],
                f.width,
                f.height,
                size.0,
                size.1
            );
        }
        walk_s += t.elapsed().as_secs_f64();
        let (frame_lens, _) = lens.as_ref().expect("the reference's lens");

        let t = Instant::now();
        let (w, h) = size;
        // With the frames laid already, nothing is matched.
        let (plane, corners) = match given {
            Some(_) => (Vec::new(), Vec::new()),
            None => planes_of(&f.rgb, w, h, frame_lens),
        };
        let reduced = {
            let (mut rgb, clipped, rw, rh) = geo::reduce_by(&f.rgb, w, h, STEP);
            for (p, c) in rgb.chunks_mut(3).zip(&clipped) {
                if *c {
                    p.iter_mut().for_each(|v| *v = v.max(merge::CLIP));
                }
            }
            (rgb, rw, rh)
        };
        features_s += t.elapsed().as_secs_f64();

        // The pairs this frame makes with those held: its neighbors in
        // the order given, two away, and the last with the first. None
        // with the frames laid already.
        let mut partners: Vec<usize> = recent.clone();
        if k != anchor && !partners.contains(&anchor) {
            partners.push(anchor);
        }
        if k != 0 && !partners.contains(&0) && kept[0].is_some() {
            partners.push(0);
        }
        partners.retain(|&j| {
            given.is_none() && j != k && {
                let d = j.abs_diff(k);
                d <= 2 || (d == n - 1 && n > 2)
            }
        });
        partners.sort_unstable();
        for j in partners {
            let Some(other) = kept[j].as_ref() else {
                continue;
            };
            let Some(other_plane) = other.plane.as_ref() else {
                continue;
            };
            let (a, b) = (j.min(k), j.max(k));
            let tp = Instant::now();
            // Frame a's to frame b's.
            let (ca, cb, pa, pb) = if a == j {
                (&other.corners, &corners, other_plane, &plane)
            } else {
                (&corners, &other.corners, &plane, other_plane)
            };
            let paired = pair(ca, cb, pa, pb, size);
            let took = tp.elapsed().as_secs_f64();
            fit_s += took;
            match paired {
                Some((link, mut report)) => {
                    report.a = a;
                    report.b = b;
                    report.seconds = took;
                    links.push(Link { a, b, ..link });
                    pairs.push(report);
                }
                None if b - a == 1 => bail!(
                    "{} and {} share no matches: a panorama wants frames that overlap",
                    names[a],
                    names[b]
                ),
                None => {}
            }
        }

        let spill = Spill::write(reserved.join(&format!("{k}.frame")), &f.rgb)?;
        let f = Walked {
            rgb: Vec::new(),
            mask: Vec::new(),
            ..f
        };
        kept[k] = Some(Kept {
            plane: Some(plane),
            corners,
            reduced,
            spill,
        });
        // Planes held: the reference's, the first's, and the last two
        // walked.
        recent.push(k);
        if recent.len() > 2 {
            let gone = recent.remove(0);
            if gone != anchor
                && gone != 0
                && let Some(kp) = kept[gone].as_mut()
            {
                kp.plane = None;
            }
        }
        frame_tags[k] = Some((frame, meta));
        if k == anchor {
            ref_walked = Some(f);
        }
    }
    seconds.push(("walk the frames", walk_s));
    seconds.push(("features", features_s));
    seconds.push(("pairs: match and fit", fit_s));
    for kp in kept.iter_mut().flatten() {
        kp.plane = None;
    }
    if given.is_none()
        && let Some(k) = geo::unjoined(&links, n, anchor)
    {
        bail!(
            "{} shares no matches with the others: a panorama wants frames that overlap",
            names[k]
        );
    }
    let (frame_lens, corrections) = lens.expect("the reference's lens");
    // The file says its lens was corrected only when it was: a profile
    // or a correction set by hand ran on the frames.
    let lens_corrected = !corrections.is_empty();
    let (w, h) = size;
    let ref_walked = ref_walked.expect("the anchor walked");
    let (anchor_frame, _) = frame_tags[anchor].as_ref().expect("the anchor walked");

    // Every frame placed at once.
    progress.step(Step::Placing);
    let t = Instant::now();
    let exif_focal = focal_mm.and_then(|mm| {
        let crop = lenses
            .as_deref()
            .and_then(|db| db.camera(&anchor_frame.make, &anchor_frame.model))
            .map(|c| c.crop_factor)?;
        let diagonal = 43.2666 / f64::from(crop);
        let width_mm = diagonal * w as f64 / (w as f64).hypot(h as f64);
        Some(f64::from(mm) * w as f64 / width_mm)
    });
    let flat = match given {
        Some(g) => matches!(g.placed, merge::Placed::Planar { .. }),
        None => exif_focal.is_none(),
    };
    if flat {
        warnings.push(if given.is_some() {
            // A merge made again reads no lens database, and says what
            // its recipe says.
            "the panorama is laid on a plane, as its recipe says".to_string()
        } else if focal_mm.is_none() {
            format!(
                "{} gives no focal length: the panorama is laid on a plane",
                names[anchor]
            )
        } else {
            format!(
                "the size of the {} {}'s sensor is not known here: the panorama is laid on a \
                 plane",
                anchor_frame.make, anchor_frame.model
            )
        });
    }
    // The frames are placed by the model as the tag keeps it, so a
    // merge made from the tag places them as this one does.
    let (placed, residuals, focal, span, reference) = match (given, exif_focal) {
        (Some(g), _) => {
            let reference = reference_of(n, options.reference)?;
            let span = Placement {
                model: g.placed.model(),
                width: w,
                height: h,
            }
            .span_as_laid(&frame_lens);
            let focal = match &g.placed {
                merge::Placed::Turned { focal, .. } => Some((exif_focal, *focal)),
                merge::Placed::Planar { .. } => None,
            };
            (g.placed.clone(), Vec::new(), focal, span, reference)
        }
        (None, Some(f0)) => {
            let mut adjusted = geo::adjust_turned(&links, n, anchor, f0, true, (w, h));
            if let Laid::Turned { focal, .. } = &adjusted.model
                && !(0.6..=1.6).contains(&(focal / f0))
            {
                warnings.push(format!(
                    "the frames' fitted focal length ({focal:.0} px) was far from the EXIF's \
                     ({f0:.0} px); the EXIF's is used"
                ));
                adjusted = geo::adjust_turned(&links, n, anchor, f0, false, (w, h));
            }
            // The reference is the middle of the turn unless one was
            // asked, and the frames are turned onto it.
            let reference = options
                .reference
                .unwrap_or_else(|| adjusted.model.middle(w, h));
            let turned = adjusted.model.onto(reference);
            let placement = Placement {
                model: turned.clone(),
                width: w,
                height: h,
            };
            let span = placement.span(&frame_lens).expect("a turned model");
            let projection = geo::projection_for(span.0, span.1).map_err(anyhow::Error::msg)?;
            let Laid::Turned {
                focal, rotations, ..
            } = turned
            else {
                unreachable!("adjusted turned")
            };
            let placed = merge::Placed::of(&geo::centered(
                Laid::Turned {
                    focal,
                    rotations,
                    projection,
                },
                &frame_lens,
            ));
            // Leveled, the field is the panorama's own: a camera
            // tipped as it turned read taller than it is. Measured about
            // the cylinder's own axis, so the check below cannot choose
            // the other one.
            let span = Placement {
                model: placed.model(),
                width: w,
                height: h,
            }
            .span_as_laid(&frame_lens)
            .unwrap_or(span);
            if projection != geo::Projection::Planar {
                geo::projection_for(span.0, span.1).map_err(anyhow::Error::msg)?;
            }
            (
                placed,
                adjusted.residuals,
                Some((Some(f0), focal)),
                Some(span),
                reference,
            )
        }
        (None, None) => {
            let adjusted = geo::adjust_planar(&links, n, anchor, w, h);
            let reference = options
                .reference
                .unwrap_or_else(|| adjusted.model.middle(w, h));
            (
                merge::Placed::of(&adjusted.model.onto(reference)),
                adjusted.residuals,
                None,
                None,
                reference,
            )
        }
    };
    if reference != anchor {
        log::info!(
            "merge: {} is the middle of the turn and the panorama's reference; {} was walked \
             first",
            names[reference],
            names[anchor]
        );
    }
    let model = placed.model();
    for (p, r) in pairs.iter_mut().zip(&residuals) {
        p.placed_rms = *r;
    }
    let projection = match &model {
        Laid::Turned {
            projection: geo::Projection::Planar,
            ..
        } => "planar".to_string(),
        Laid::Turned {
            projection: geo::Projection::Cylinder(geo::Axis::Down),
            ..
        } => "a cylinder, its axis down the frames".to_string(),
        Laid::Turned {
            projection: geo::Projection::Cylinder(geo::Axis::Across),
            ..
        } => "a cylinder, its axis across the frames".to_string(),
        Laid::Planar { .. } => "planar, by homographies".to_string(),
    };
    let placement = Placement {
        model,
        width: w,
        height: h,
    };
    let (canvas, boxes) = match given {
        Some(g) => (
            g.canvas,
            geo::boxes_on(&placement, &frame_lens, n, &g.canvas)
                .context("the frames could not be laid on the recipe's canvas")?,
        ),
        None => geo::canvas(&placement, &frame_lens, n)
            .context("the frames could not be laid on one canvas")?,
    };
    if canvas
        .width
        .checked_mul(canvas.height)
        .is_none_or(|area| area > SPREAD_MOST)
    {
        bail!(
            "the frames would lie on a canvas of {}x{}: past what a panorama holds",
            canvas.width,
            canvas.height
        );
    }
    seconds.push(("place", t.elapsed().as_secs_f64()));

    // The reduced canvas: the exposure, the seams, the crop.
    let t = Instant::now();
    let (lw, lh) = (canvas.width.div_ceil(STEP), canvas.height.div_ceil(STEP));
    let mut tiles: Vec<geo::Warped> = (0..n)
        .map(|k| {
            let kp = kept[k].as_ref().expect("walked");
            let b = boxes[k];
            let rect = Rect {
                x: b.x / STEP,
                y: b.y / STEP,
                width: (b.x + b.width).div_ceil(STEP).min(lw) - b.x / STEP,
                height: (b.y + b.height).div_ceil(STEP).min(lh) - b.y / STEP,
            };
            geo::warp(
                &Source {
                    rgb: &kp.reduced.0,
                    width: kp.reduced.1,
                    height: kp.reduced.2,
                    scale: STEP as f64,
                },
                &placement,
                &frame_lens,
                &canvas,
                k,
                rect,
                geo::Resampling {
                    step: STEP as f64,
                    kernel: Kernel::Bilinear,
                    gain: [1.0; 3],
                    margin: 1.5 * STEP as f64,
                },
            )
        })
        .collect();
    for kp in kept.iter_mut().flatten() {
        kp.reduced = (Vec::new(), 0, 0);
    }
    let mut ratios = Vec::new();
    for a in 0..n {
        if given.is_some() {
            break;
        }
        for b in a + 1..n {
            let Some(both) = tiles[a].rect.intersect(&tiles[b].rect) else {
                continue;
            };
            let (pa, pb) = (part(&tiles[a], both), part(&tiles[b], both));
            if let Some((ratio, count)) = geo::overlap_ratio(&pa, &pb, 200) {
                ratios.push((a, b, ratio, count));
            }
        }
    }
    let gains = match given {
        Some(g) => g.gains.clone(),
        None => geo::gains(&ratios, n, reference),
    };
    for (tile, g) in tiles.iter_mut().zip(&gains) {
        for p in tile.rgb.chunks_mut(3) {
            for c in 0..3 {
                p[c] *= g[c] as f32;
            }
        }
    }
    let mut composite = Composite::new(lw, lh);
    let seams: Vec<Cut> = tiles
        .iter()
        .enumerate()
        .map(|(k, tile)| composite.add(k as u16, tile))
        .collect();
    drop(tiles);
    let (inner, crop) = match given {
        Some(g) => {
            let crop = g.crop;
            if crop.width == 0
                || crop.height == 0
                || crop
                    .x
                    .checked_add(crop.width)
                    .is_none_or(|r| r > canvas.width)
                || crop
                    .y
                    .checked_add(crop.height)
                    .is_none_or(|b| b > canvas.height)
            {
                bail!("the recipe's crop is not on its canvas");
            }
            // The reduced rectangle the crop was cut from, near enough
            // for the seams' points.
            let (x, y) = ((crop.x / STEP).max(1) - 1, (crop.y / STEP).max(1) - 1);
            let inner = Rect {
                x,
                y,
                width: ((crop.x + crop.width).div_ceil(STEP) + 1).min(lw) - x,
                height: ((crop.y + crop.height).div_ceil(STEP) + 1).min(lh) - y,
            };
            (inner, crop)
        }
        None => {
            let covered: Vec<bool> = composite.owner.iter().map(Option::is_some).collect();
            let inner = geo::largest_rectangle(&covered, lw, lh);
            if inner.width < 3 || inner.height < 3 {
                bail!(
                    "the frames cover no rectangle together: a panorama wants frames that overlap"
                );
            }
            // A reduced pixel in from each side, so the full canvas's
            // crop is covered throughout.
            let crop = Rect {
                x: (inner.x + 1) * STEP,
                y: (inner.y + 1) * STEP,
                width: ((inner.width - 2) * STEP).min(canvas.width - (inner.x + 1) * STEP),
                height: ((inner.height - 2) * STEP).min(canvas.height - (inner.y + 1) * STEP),
            };
            (inner, crop)
        }
    };
    // The bands' region and each frame's place on it, and whether the
    // machine holds the blend of them: asked before the bands are made.
    let levels = blend::levels_for(crop.width, crop.height);
    let a = 1 << (levels - 1);
    let region = Rect {
        x: crop.x / a * a,
        y: crop.y / a * a,
        width: crop.x + crop.width - crop.x / a * a,
        height: crop.y + crop.height - crop.y / a * a,
    };
    let places: Vec<(usize, Rect)> = boxes
        .iter()
        .enumerate()
        .filter_map(|(k, b)| Some((k, tile_of(*b, region, a)?)))
        .collect();
    let laid_out: Vec<Rect> = places.iter().map(|p| p.1).collect();
    let wants_bytes = wants(region, w * h, &laid_out);
    let strips = strips_at_once(crop.width, crop.height, wants_bytes)
        .min(rayon::current_num_threads())
        .min(crop.height.div_ceil(STRIP_ROWS as usize));
    let wants_kept_bytes = wants_kept(wants_bytes, region, w * h, laid_out.len(), strips);
    // The frames are let go: what the allocator has kept of them is
    // given back before the system is asked what it has. One that keeps
    // a freed block all the same will keep the blend's too.
    say_held("with the frames let go");
    greycard_ai::runtime::trim_heap();
    say_held("once the freed memory is given back");
    let freed = options.freed.unwrap_or_else(greycard_ai::ram::freed_memory);
    log::info!("merge: a freed block here is {freed:?}");
    let asked = match freed {
        Freed::GivenBack => wants_bytes,
        Freed::WhenTold => wants_until_told(wants_bytes, region, strips),
        Freed::Kept => wants_kept_bytes,
    };
    room((crop.width, crop.height), asked, available(asked))?;
    let seam_points = (0..n)
        .map(|k| seam_point(&composite, k as u16, inner, crop))
        .collect();
    seconds.push(("exposure, seams, and crop", t.elapsed().as_secs_f64()));

    // The second pass: each frame onto the bands.
    let t = Instant::now();
    let mut bands = Bands::new(region.width, region.height, levels);
    let bands_bytes = bands.bytes();
    let mut noise = PairNoise::default();
    // What the frame before left where this one lies over it.
    let mut shared: Option<(Rect, Vec<f32>)> = None;
    // Each step's buffers are of other sizes than the last one's: given
    // back between them, they are held once and not once a step.
    let give_back = greycard_ai::runtime::trim_heap;
    for (at, &(k, rect)) in places.iter().enumerate() {
        progress.step(Step::Blending {
            index: k + 1,
            of: n,
        });
        let rgb = kept[k].as_ref().expect("walked").spill.read(w * h * 3)?;
        let g = gains[k].map(|v| v as f32);
        // The samples alone: how far each is inside the frame is let go.
        let geo::Warped { rgb: mut tile, .. } = geo::warp(
            &Source {
                rgb: &rgb,
                width: w,
                height: h,
                scale: 1.0,
            },
            &placement,
            &frame_lens,
            &canvas,
            k,
            rect,
            geo::Resampling {
                step: 1.0,
                kernel: options.kernel,
                gain: g,
                margin: 0.0,
            },
        );
        drop(rgb);
        give_back();
        let known: Vec<bool> = tile
            .chunks(3)
            .map(|p| p.iter().all(|v| v.is_finite()))
            .collect();
        // The noise from this frame and the last where they overlap,
        // both resampled as the file is.
        if let Some((both, pa)) = shared.take() {
            let pb = part_of_rgb(&tile, rect, both);
            let (ma, mb) = (
                merge::clip_mask(&pa, both.width, both.height),
                merge::clip_mask(&pb, both.width, both.height),
            );
            noise.add(&pa, &ma, &pb, &mb, 1.0, 1.0);
        }
        give_back();
        shared = places
            .get(at + 1)
            .and_then(|(_, next)| next.intersect(&rect))
            .map(|both| (both, part_of_rgb(&tile, rect, both)));
        blend::fill(&mut tile, &known, rect.width, rect.height);
        give_back();
        let mask = upsampled_mask(&composite, k as u16, rect, &known);
        drop(known);
        bands.add(
            rect.x - region.x,
            rect.y - region.y,
            rect.width,
            rect.height,
            tile,
            mask,
        );
        give_back();
    }
    drop(shared);
    let image = {
        let mut data = bands.finish();
        cut_to(&mut data, region, crop);
        CameraImage::from_data(crop.width, crop.height, data)?
    };
    seconds.push(("resample and blend", t.elapsed().as_secs_f64()));
    drop(kept);
    // The writing's buffers are of other sizes than the blend's.
    say_held("with the panorama blended");
    greycard_ai::runtime::trim_heap();
    say_held("once the freed memory is given back");

    progress.step(Step::Writing);
    let t = Instant::now();
    let headroom = merge::headroom(&image, ref_walked.gains);
    let sensor = noise.fit().unwrap_or(ref_walked.noise);
    if noise.fit().is_none() {
        warnings.push(
            "too little the frames share held well to measure their noise; the reference's \
             own estimate is written"
                .into(),
        );
    }
    let profile = merge::noise_profile(&[(1.0, sensor)], headroom);
    let (heads, wholes) = super::hashes(sources);
    let tag = merge::Tag {
        kind: "pano".into(),
        frames: names.clone(),
        reference,
        denoised,
        headroom_stops: headroom.log2(),
        lens_corrected,
        heads,
        wholes,
        unread: None,
        recipe: Some(Recipe {
            ca: fits.name().into(),
            // The tier that ran: one asked that stood down did not.
            denoise: options
                .denoiser
                .filter(|_| denoised)
                .and_then(greycard_ai::tier_of)
                .map(Into::into),
            noise: None,
            deghost: None,
            kernel: None,
            geometry: Geometry::Pano(Box::new(merge::Laid {
                anchor,
                kernel: options.kernel,
                placed,
                lens: corrections.clone(),
                gains: gains.clone(),
                canvas,
                crop,
            })),
        }),
    };
    let preview = merge::preview(&image, &ref_walked.white_balance, merge::PREVIEW_SIDE)?;
    let software = concat!("greycard ", env!("CARGO_PKG_VERSION"));
    let (ref_frame, ref_meta) = frame_tags[reference].take().expect("every frame walked");
    let metadata = without_lens(&ref_meta);
    let dng = LinearDngOptions {
        metadata: Some(&metadata),
        preview: Some(&preview),
        software: Some(software),
        headroom: Some(headroom),
        ..Default::default()
    };
    let write = || -> Result<()> {
        let file = std::fs::File::create(to)?;
        let mut writer = std::io::BufWriter::new(file);
        write_merged_dng(
            &mut writer,
            &ref_frame,
            image,
            ref_walked.gains,
            &dng,
            &Merged {
                noise_profile: profile,
                tag: &tag,
            },
        )?;
        writer.flush()?;
        greycard_core::fs::sync_file(writer.get_ref(), to, true)?;
        drop(writer);
        Ok(())
    };
    let written = packed_within((crop.width, crop.height), wants_bytes, write)?;
    if let Err(e) = written {
        return Err(e.context(format!("writing {}", reserved.out().display())));
    }
    seconds.push(("write", t.elapsed().as_secs_f64()));
    say_held("with the file written");
    seconds.push(("total", started.elapsed().as_secs_f64()));
    Ok(Report {
        out: to.to_path_buf(),
        reference,
        frames: names,
        pairs,
        focal,
        projection,
        span,
        ratios,
        gains,
        canvas: (canvas.width, canvas.height),
        crop,
        levels,
        kernel: options.kernel,
        seams,
        seam_points,
        headroom_stops: headroom.log2(),
        noise_profile: profile,
        denoised,
        bands_bytes,
        wants_bytes,
        wants_kept_bytes,
        seconds,
        warnings,
        learned_skipped: super::LearnedSkipped::of_frames(skipped),
    })
}

/// The lens's corrections for frame `frame` (`size`, in the sensor's
/// geometry) under `edit`'s Lens section, as the develop picks them:
/// the database's profile for what the file names or the lens picked,
/// over what the file corrects itself.
fn lens_of(
    edit: &Edit,
    frame: &RawFrame,
    size: (usize, usize),
    db: Option<&greycard_lens::Database>,
) -> Vec<LensCorrection> {
    let facts = Facts::raw(frame, 0);
    let lens = edit
        .lens
        .over_file(facts.file_corrects())
        .over_measured_ca(edit.lens.measures_ca() && facts.measures_ca());
    let profile = crate::lens::profile_correction(
        size,
        Orientation::Normal,
        (&frame.make, &frame.model, &frame.shot, true),
        &lens,
        db,
    );
    lens.corrections(profile)
}

/// Why the frames were not corrected for their lens, for the run's
/// notes; `has_database`, whether there was a lens database to look
/// in.
fn uncorrected(edit: &Edit, frame: &RawFrame, has_database: bool) -> String {
    let lens = &edit.lens;
    let adobe = matches!(lens.chosen, greycard_edit::LensChoice::Lcp(_));
    if !lens.enabled {
        "the reference's Lens section is off: the frames were not corrected".into()
    } else if !lens.wants_profile() {
        "the reference's edit wants no lens profile: the frames were not corrected".into()
    } else if !has_database && !adobe {
        "no lens database: the frames were not corrected".into()
    } else {
        match &frame.shot.lens_model {
            Some(name) => format!("no lens profile for {name}: the frames were not corrected"),
            None => "no lens profile for a lens the frames do not name: the frames were not \
                     corrected"
                .into(),
        }
    }
}

/// A correction's vignetting alone; none for one without.
fn vignetting_only(c: &LensCorrection) -> Option<LensCorrection> {
    c.vignetting.map(|v| LensCorrection {
        distortion: None,
        chromatic_aberration: None,
        vignetting: Some(v),
        ..*c
    })
}

/// The camera luminance of `rgb` (`w` by `h`), corrected for `lens`'s
/// distortion, at `1 / scale` of the size: each sample the luminance
/// where its green light fell, bilinearly; not a number off the
/// sensor.
fn corrected_plane(rgb: &[f32], w: usize, h: usize, lens: &FrameLens, scale: f64) -> Vec<f32> {
    let (pw, ph) = ((w as f64 / scale) as usize, (h as f64 / scale) as usize);
    let mut out = vec![f32::NAN; pw * ph];
    out.par_chunks_mut(pw).enumerate().for_each(|(j, row)| {
        for (i, o) in row.iter_mut().enumerate() {
            let (x, y) = ((i as f64 + 0.5) * scale, (j as f64 + 0.5) * scale);
            let (sx, sy) = lens.source(1, x, y);
            let (fx, fy) = (sx - 0.5, sy - 0.5);
            if fx < 0.0 || fy < 0.0 || fx > (w - 1) as f64 || fy > (h - 1) as f64 {
                continue;
            }
            let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
            let l = |x: usize, y: usize| merge::luma(&rgb[(y * w + x) * 3..(y * w + x) * 3 + 3]);
            let top = l(x0, y0) * (1.0 - tx) + l(x1, y0) * tx;
            let bottom = l(x0, y1) * (1.0 - tx) + l(x1, y1) * tx;
            *o = top * (1.0 - ty) + bottom * ty;
        }
    });
    out
}

/// What a frame's pairs are found on: its luminance corrected for the
/// lens at half the size, and the corners of its log at a quarter.
fn planes_of(rgb: &[f32], w: usize, h: usize, lens: &FrameLens) -> (Vec<f32>, Vec<Keypoint>) {
    let plane = corrected_plane(rgb, w, h, lens, FIT);
    let (qw, qh) = (
        (w as f64 / FEATURES) as usize,
        (h as f64 / FEATURES) as usize,
    );
    let quarter = log_halved(&plane, (w as f64 / FIT) as usize, (h as f64 / FIT) as usize);
    let corners = features::keypoints(&quarter, qw, qh, &Corners::default());
    (plane, corners)
}

/// `plane` (`w` by `h`) halved by two-by-two means, and its log: not a
/// number where any of the four was not.
fn log_halved(plane: &[f32], w: usize, h: usize) -> Vec<f32> {
    let (hw, hh) = (w / 2, h / 2);
    (0..hw * hh)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % hw * 2, i / hw * 2);
            let s = plane[y * w + x]
                + plane[y * w + x + 1]
                + plane[(y + 1) * w + x]
                + plane[(y + 1) * w + x + 1];
            if s.is_finite() {
                (0.25 * s).max(1e-6).log2()
            } else {
                f32::NAN
            }
        })
        .collect()
}

/// Two frames' corners matched, their homography found by RANSAC and
/// refined by the homography fit on their half planes: the link, and
/// what it came to. None when too few corners agree.
fn pair(
    ka: &[Keypoint],
    kb: &[Keypoint],
    plane_a: &[f32],
    plane_b: &[f32],
    (w, h): (usize, usize),
) -> Option<(Link, PairReport)> {
    let m = features::matches(ka, kb);
    let at = |k: &Keypoint| (f64::from(k.x) * FEATURES, f64::from(k.y) * FEATURES);
    let src: Vec<(f64, f64)> = m.iter().map(|(i, _)| at(&ka[*i])).collect();
    let dst: Vec<(f64, f64)> = m.iter().map(|(_, j)| at(&kb[*j])).collect();
    let found = features::ransac(&src, &dst, 4000, 1.5 * FEATURES)?;
    let corners = [
        (0.0, 0.0),
        (w as f64, 0.0),
        (0.0, h as f64),
        (w as f64, h as f64),
    ];
    if found.inliers.len() < MIN_INLIERS
        || found.homography.determinant() <= 0.0
        || corners
            .iter()
            .any(|&(x, y)| found.homography.depth(x, y) <= 0.0)
    {
        return None;
    }
    let mut homography = found.homography;
    // The fit, on the half planes, in their pixel indices.
    let (pw, ph) = ((w as f64 / FIT) as usize, (h as f64 / FIT) as usize);
    let start = homography.at_scale(1.0 / FIT).shifted(-0.5);
    let options = register::Options {
        model: Model::Homography,
        max_levels: 4,
        min_overlap: 0.05,
        ..register::Options::default()
    };
    let fit = register::fit_homography_from(plane_a, plane_b, pw, ph, &options, &start)
        .map_err(|e| log::info!("merge: a pair's homography fit: {e}"))
        .ok()
        .and_then(|fit| {
            let refined = fit.transform.shifted(0.5).at_scale(FIT);
            let moved = geo::grid_points(&homography, w, h, 8)
                .iter()
                .map(|&(p, q)| {
                    let r = refined.apply(p.0, p.1);
                    (r.0 - q.0).hypot(r.1 - q.1)
                })
                .fold(0.0, f64::max);
            let taken = moved <= FIT_LEASH && fit.residual <= PANO_RESIDUAL;
            if !taken {
                log::info!(
                    "merge: a pair's homography fit went {moved:.1} px from its features \
                     (residual {:.4}); not taken",
                    fit.residual
                );
            }
            taken.then_some((refined, fit.residual, moved))
        });
    if let Some((refined, _, _)) = fit {
        homography = refined;
    }
    let points = geo::grid_points(&homography, w, h, 12);
    if points.len() < 4 {
        return None;
    }
    Some((
        Link {
            a: 0,
            b: 0,
            strength: found.inliers.len(),
            points,
            homography,
        },
        PairReport {
            a: 0,
            b: 0,
            corners: (ka.len(), kb.len()),
            matches: m.len(),
            inliers: found.inliers.len(),
            feature_rms: found.rms,
            fit: fit.map(|(_, r, moved)| (r, moved)),
            placed_rms: 0.0,
            seconds: 0.0,
        },
    ))
}

/// The points of frame `k`'s seam with the frames before it, inside
/// the reduced canvas's rectangle `inner`, its middle by height and
/// one five sixths of the way down, in the pixels of the picture
/// cropped to `crop`.
fn seam_point(composite: &Composite, k: u16, inner: Rect, crop: Rect) -> Vec<(usize, usize)> {
    let lw = composite.width;
    let mut points: Vec<(usize, usize)> = Vec::new();
    for y in inner.y + 1..inner.y + inner.height - 1 {
        for x in inner.x + 1..inner.x + inner.width - 1 {
            if composite.owner[y * lw + x] != Some(k) {
                continue;
            }
            let before = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                .iter()
                .any(|&(a, b)| composite.owner[b * lw + a].is_some_and(|o| o < k));
            if before {
                points.push((x, y));
            }
        }
    }
    points.sort_by_key(|p| p.1);
    [points.len() / 2, points.len() * 5 / 6]
        .iter()
        .filter_map(|&i| points.get(i))
        .map(|&(x, y)| (x * STEP + STEP / 2, y * STEP + STEP / 2))
        .filter(|&(fx, fy)| {
            fx >= crop.x && fy >= crop.y && fx < crop.x + crop.width && fy < crop.y + crop.height
        })
        .map(|(fx, fy)| (fx - crop.x, fy - crop.y))
        .collect()
}

/// The part of a tile's RGB over `rect`, inside it.
fn part(tile: &geo::Warped, rect: Rect) -> Vec<f32> {
    part_of_rgb(&tile.rgb, tile.rect, rect)
}

/// Interleaved `rgb` laid over `within` cut to `rect`, inside it, in
/// place: each row moved up to where it goes, so a panorama's canvas
/// is not held twice for the few pixels about its crop.
fn cut_to(rgb: &mut Vec<f32>, within: Rect, rect: Rect) {
    let row = rect.width * 3;
    for j in 0..rect.height {
        let at = ((rect.y - within.y + j) * within.width + rect.x - within.x) * 3;
        rgb.copy_within(at..at + row, j * row);
    }
    rgb.truncate(rect.height * row);
}

/// The part of interleaved `rgb` laid over `within` that `rect` covers.
fn part_of_rgb(rgb: &[f32], within: Rect, rect: Rect) -> Vec<f32> {
    let mut out = Vec::with_capacity(rect.area() * 3);
    for j in 0..rect.height {
        let at = ((rect.y - within.y + j) * within.width + rect.x - within.x) * 3;
        out.extend_from_slice(&rgb[at..at + rect.width * 3]);
    }
    out
}

/// Frame `k`'s weight over `rect` of the canvas: its share of the
/// reduced canvas's owners, read bilinearly between the reduced pixels'
/// centers, where the frame has samples.
fn upsampled_mask(composite: &Composite, k: u16, rect: Rect, known: &[bool]) -> Vec<f32> {
    let (lw, lh) = (composite.width, composite.height);
    let mine = |x: isize, y: isize| -> f32 {
        let x = x.clamp(0, lw as isize - 1) as usize;
        let y = y.clamp(0, lh as isize - 1) as usize;
        f32::from(u8::from(composite.owner[y * lw + x] == Some(k)))
    };
    let mut out = vec![0.0f32; rect.area()];
    out.par_chunks_mut(rect.width)
        .enumerate()
        .for_each(|(j, row)| {
            let v = (rect.y + j) as f64 + 0.5;
            let fy = v / STEP as f64 - 0.5;
            let y0 = fy.floor();
            let ty = (fy - y0) as f32;
            for (i, o) in row.iter_mut().enumerate() {
                if !known[j * rect.width + i] {
                    continue;
                }
                let u = (rect.x + i) as f64 + 0.5;
                let fx = u / STEP as f64 - 0.5;
                let x0 = fx.floor();
                let tx = (fx - x0) as f32;
                let (x0, y0) = (x0 as isize, y0 as isize);
                let top = mine(x0, y0) * (1.0 - tx) + mine(x0 + 1, y0) * tx;
                let bottom = mine(x0, y0 + 1) * (1.0 - tx) + mine(x0 + 1, y0 + 1) * tx;
                *o = top * (1.0 - ty) + bottom * ty;
            }
        });
    out
}

/// The reference's metadata with nothing of its lens: no lens named, no
/// focal length, no aperture, no focus distance. A panorama's lens was
/// corrected in the merge, or there was no profile to correct it by;
/// either way its canvas is a projection no one frame's profile fits,
/// and the develop's fallback finds a profile from the body and the
/// focal length alone.
fn without_lens(meta: &RawMetadata) -> RawMetadata {
    let mut m = meta.clone();
    m.lens = None;
    let e = &mut m.exif;
    e.lens_spec = None;
    e.lens_make = None;
    e.lens_model = None;
    e.lens_serial_number = None;
    e.focal_length = None;
    e.fnumber = None;
    e.aperture_value = None;
    e.max_aperture_value = None;
    e.subject_distance = None;
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::Step;
    use greycard_core::merge::Noise;
    use greycard_core::merge::testing::{mosaic_of, turned, turned_on_side, write_dng_shot};
    use greycard_core::register::Homography;

    const W: usize = 960;
    const H: usize = 640;
    /// 30 mm on a full-frame sensor 960 pixels wide.
    const FOCAL: f64 = 800.0;

    /// [`lenses`]'s, as a file of the database has it.
    const LENSES: &str = "<lensdatabase version=\"2\"><camera><maker>Synthetic</maker>\
         <model>Pano</model><mount>None</mount><cropfactor>1</cropfactor></camera>\
         <lens><maker>Synthetic</maker><model>Synthetic 30mm</model><mount>None</mount>\
         <cropfactor>1</cropfactor><calibration>\
         <distortion model=\"poly3\" focal=\"30\" k1=\"0.0001\"/>\
         </calibration></lens></lensdatabase>";

    /// A lens database that knows the synthetic body's sensor (full
    /// frame) and its fixed lens, a profile that corrects next to
    /// nothing (a hundredth of a pixel at the corners).
    fn lenses() -> Arc<greycard_lens::Database> {
        let mut db = greycard_lens::Database::default();
        db.read_xml(LENSES).unwrap();
        Arc::new(db)
    }

    /// The same body with no lens to correct by.
    fn body_only() -> Arc<greycard_lens::Database> {
        let mut db = greycard_lens::Database::default();
        db.read_xml(
            "<lensdatabase version=\"2\"><camera><maker>Synthetic</maker><model>Pano</model>\
             <mount>None</mount><cropfactor>1</cropfactor></camera></lensdatabase>",
        )
        .unwrap();
        Arc::new(db)
    }

    /// Frames of the scene all round the camera, turned by `yaws`, in a
    /// scratch folder for test `what`.
    fn frames(what: &str, yaws: &[f64]) -> (PathBuf, Vec<PathBuf>) {
        frames_of(what, yaws, turned)
    }

    /// [`frames`] of `scene`, each frame turned by its angle.
    fn frames_of(
        what: &str,
        angles: &[f64],
        scene: fn(usize, usize, usize, usize, usize, f64, f64) -> f32,
    ) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("greycard-pano-{what}-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files = angles
            .iter()
            .enumerate()
            .map(|(k, &angle)| {
                let path = dir.join(format!("IMG_{k}.dng"));
                let samples = mosaic_of(W, H, 1.0, Noise::ASSUMED, 40 + k as u64, |x, y, c| {
                    scene(x, y, c, W, H, FOCAL, angle)
                });
                write_dng_shot(&path, samples, (W, H), (1, 100), 100, "Pano", Some(30));
                path
            })
            .collect();
        (dir, files)
    }

    fn options() -> Options {
        Options {
            lenses: Some(lenses()),
            ..Options::default()
        }
    }

    /// A panorama whose frames asked for a learned tier on a card the
    /// denoiser lost says so (the card's reason, as a value); with no
    /// tier, or the tier run, it says nothing.
    #[test]
    fn a_panorama_says_its_frames_went_without_the_tier() {
        let (dir, files) = frames("off-card", &[-0.45, 0.0, 0.45]);
        let run = |denoiser, models: &mut dyn crate::walk::Models| {
            pano(
                &files,
                &Edit::default(),
                &Options {
                    denoiser,
                    on_exists: greycard_core::output::OnExists::Overwrite,
                    ..options()
                },
                models,
                &|_: Step| {},
            )
            .unwrap()
        };
        crate::ai::set_test_off_card(Some(true));
        let off = run(
            Some(&greycard_ai::DENOISE_BEST),
            &mut crate::testing::PlainDenoiser,
        );
        assert!(!off.denoised);
        assert_eq!(
            off.learned_skipped,
            Some(super::super::LearnedSkipped::OffCard)
        );
        crate::ai::set_test_off_card(Some(false));
        let ran = run(
            Some(&greycard_ai::DENOISE_BEST),
            &mut crate::testing::PlainDenoiser,
        );
        assert!(ran.denoised);
        assert_eq!(ran.learned_skipped, None);
        let none = run(None, &mut crate::walk::NoModels);
        assert_eq!(none.learned_skipped, None);
        crate::ai::set_test_off_card(None);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Three frames turned 26 degrees apart, a field of 114 degrees:
    /// laid on a cylinder, the focal length fitted to the turn's,
    /// every pair placed to a fraction of a pixel, the exposures one,
    /// and written beside the first frame as a float linear DNG of the
    /// body with nothing of its lens, saying it is a panorama with its
    /// lens corrected.
    #[test]
    fn a_turned_set_is_merged_into_a_panorama() {
        let (dir, files) = frames("turned", &[-0.45, 0.0, 0.45]);
        let steps = std::cell::RefCell::new(Vec::new());
        let report = pano(
            &files,
            &Edit::default(),
            &options(),
            &mut crate::walk::NoModels,
            &|s: Step| steps.borrow_mut().push(s),
        )
        .unwrap();
        assert_eq!(
            steps.into_inner(),
            [
                Step::Frame { index: 1, of: 3 },
                Step::Frame { index: 2, of: 3 },
                Step::Frame { index: 3, of: 3 },
                Step::Placing,
                Step::Blending { index: 1, of: 3 },
                Step::Blending { index: 2, of: 3 },
                Step::Blending { index: 3, of: 3 },
                Step::Writing,
            ]
        );
        assert_eq!(report.out, dir.join("IMG_0-pano.dng"));
        assert_eq!(report.reference, 1);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(
            report.projection.contains("cylinder"),
            "{}",
            report.projection
        );
        let (exif, fitted) = report.focal.unwrap();
        let exif = exif.unwrap();
        assert!((exif - FOCAL).abs() < 0.1, "{exif}");
        assert!((fitted - FOCAL).abs() < 0.01 * FOCAL, "{fitted}");
        let (across, _) = report.span.unwrap();
        assert!((across - 113.5).abs() < 2.0, "{across}");
        // The neighbors; the first and the last share too little.
        assert_eq!(report.pairs.len(), 2, "{:?}", report.pairs);
        for p in &report.pairs {
            assert!(p.placed_rms < 0.3, "{p:?}");
        }
        for g in &report.gains {
            assert!(g.iter().all(|v| (v - 1.0).abs() < 0.01), "{g:?}");
        }
        // The field's width on the cylinder, less the crop's bite at
        // its ends; as tall as the frames' bowed edges leave.
        let around = FOCAL * across.to_radians();
        assert!(
            report.crop.width as f64 > 0.9 * around && report.crop.height > H * 3 / 4,
            "{:?}",
            report.crop
        );

        let back = greycard_core::decode::decode_path(&report.out).unwrap();
        assert_eq!(
            (back.make.as_str(), back.model.as_str()),
            ("Synthetic", "Pano")
        );
        assert_eq!(back.shot.lens_model, None);
        assert_eq!(back.shot.focal_length, None);
        assert_eq!(back.shot.f_number, None);
        assert_eq!(
            (back.width, back.height),
            (report.crop.width, report.crop.height)
        );
        let tag = back.dng.merged.clone().expect("our tag");
        assert_eq!(tag.kind, "pano");
        assert!(tag.lens_corrected);
        // What the develop's list reads of it: the lens stands down.
        assert!(matches!(
            Facts::raw(&back, 0).input,
            crate::stages::InputKind::Raw {
                merged: true,
                lens_corrected: true,
                ..
            }
        ));
        assert_eq!(tag.frames, ["IMG_0.dng", "IMG_1.dng", "IMG_2.dng"]);
        assert!(back.dng.noise_profile.is_some());
        // The spilled frames are gone.
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Seven frames of a level sweep shot with the camera on its side,
    /// 29 degrees apart about the sensor's width, whose outer ones pass
    /// straight up in the sensor's terms, and five 26 apart, which do
    /// not: the field is the sweep's plus a frame's height, laid on the
    /// cylinder across the frames, the canvas a frame wide and the
    /// sweep long.
    #[test]
    fn a_portrait_sweep_is_merged_into_a_panorama() {
        for (n, step) in [(7, 0.5), (5, 0.45)] {
            portrait_sweep(n, step);
        }
    }

    fn portrait_sweep(n: i32, step: f64) {
        let pitches: Vec<f64> = (0..n).map(|k| (k - n / 2) as f64 * step).collect();
        let (dir, files) = frames_of(&format!("portrait-{n}"), &pitches, turned_on_side);
        let report = pano(
            &files,
            &Edit::default(),
            &options(),
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        assert_eq!(report.reference, n as usize / 2);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(
            report.projection.contains("across the frames"),
            "{}",
            report.projection
        );
        let (across, down) = report.span.unwrap();
        let height = 2.0 * (H as f64 / 2.0 / FOCAL).atan().to_degrees();
        let width = 2.0 * (W as f64 / 2.0 / FOCAL).atan().to_degrees();
        let around = ((n - 1) as f64 * step).to_degrees() + height;
        assert!((down - around).abs() < 2.0, "{across}, {down}");
        assert!((across - width).abs() < 2.0, "{across}, {down}");
        for p in &report.pairs {
            assert!(p.placed_rms < 0.3, "{p:?}");
        }
        let long = FOCAL * around.to_radians();
        assert!(
            report.crop.height as f64 > 0.9 * long && report.crop.width > W * 3 / 4,
            "{:?}",
            report.crop
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A merged file's samples and its tag.
    fn samples_and_tag(file: &Path) -> (Vec<f32>, merge::Tag) {
        let back = greycard_core::decode::decode_path(file).unwrap();
        let greycard_core::raw::Samples::F32(samples) = back.samples else {
            panic!("float samples");
        };
        (samples, back.dng.merged.expect("our tag"))
    }

    /// The panorama keeps how it was laid: made again from its recipe,
    /// with no lens database and nothing matched or fitted, it is the
    /// same picture to the sample, on the same canvas and crop.
    #[test]
    fn a_panorama_made_again_is_placed_to_the_bit() {
        let (dir, files) = frames("again", &[-0.45, 0.0, 0.45]);
        let report = pano(
            &files,
            &Edit::default(),
            &options(),
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        let (before, tag) = samples_and_tag(&report.out);
        let recipe = tag.recipe.clone().expect("a recipe");
        let Geometry::Pano(laid) = &recipe.geometry else {
            panic!("a panorama's geometry");
        };
        assert_eq!((laid.anchor, tag.reference), (1, 1));
        assert_eq!(laid.kernel, Kernel::Lanczos3);
        assert_eq!(laid.crop, report.crop);
        assert_eq!(laid.gains, report.gains);
        assert_eq!(laid.lens.len(), 1);
        assert!(matches!(laid.placed, merge::Placed::Turned { .. }));

        let out = dir.join("again.dng");
        let steps = std::cell::RefCell::new(Vec::new());
        let super::super::Again::Pano(again) = super::super::again(
            &report.out,
            &super::super::Overrides {
                out: Some(out.clone()),
                ..Default::default()
            },
            &Edit::default(),
            &mut crate::walk::NoModels,
            &|s: Step| steps.borrow_mut().push(s),
        )
        .unwrap() else {
            panic!("a panorama");
        };
        assert_eq!(steps.into_inner().len(), 8);
        assert_eq!(again.out, out);
        assert!(again.pairs.is_empty());
        assert!(again.warnings.is_empty(), "{:?}", again.warnings);
        assert_eq!((again.canvas, again.crop), (report.canvas, report.crop));
        let (after, tag_after) = samples_and_tag(&out);
        assert_eq!(tag_after, tag);
        assert_eq!(before.len(), after.len());
        assert!(
            before
                .iter()
                .zip(&after)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A panorama merged with the aberration by hand measures none, as
    /// its recipe says, and is made again as it was under an edit at
    /// Auto; one that measured it is made again so under one at Manual.
    #[test]
    fn a_panorama_made_again_keeps_its_recipes_ca() {
        let (dir, files) = frames("again-ca", &[-0.45, 0.0, 0.45]);
        let mut manual = Edit::default();
        manual.lens.ca_mode = Some(greycard_edit::LensMode::Manual);
        let auto = Edit::default();
        for (made, since, ca) in [(&manual, &auto, "off"), (&auto, &manual, "once")] {
            let report = pano(
                &files,
                made,
                &options(),
                &mut crate::walk::NoModels,
                &|_: Step| {},
            )
            .unwrap();
            let (before, tag) = samples_and_tag(&report.out);
            assert_eq!(tag.recipe.as_ref().unwrap().ca, ca);
            super::super::again(
                &report.out,
                &super::super::Overrides::default(),
                since,
                &mut crate::walk::NoModels,
                &|_: Step| {},
            )
            .unwrap();
            let (after, tag_after) = samples_and_tag(&report.out);
            assert_eq!(tag_after, tag);
            assert!(before == after, "{ca}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Frames shot right to left with uneven steps: the middle of the
    /// list is the second frame, the middle of the turn the third. The
    /// third is the reference, the frames turned onto it; the second,
    /// walked first, is the recipe's anchor. Asked for, the second is
    /// the reference.
    #[test]
    fn the_reference_is_the_middle_of_the_turn() {
        let (dir, files) = frames("middle", &[0.5, 0.3, 0.0, -0.3]);
        assert_eq!(reference_of(files.len(), None).unwrap(), 1);
        let report = pano(
            &files,
            &Edit::default(),
            &options(),
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        assert_eq!(report.reference, 2);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(report.gains[2].iter().all(|&g| g == 1.0));
        let (_, tag) = samples_and_tag(&report.out);
        assert_eq!(tag.reference, 2);
        let Some(Recipe {
            geometry: Geometry::Pano(laid),
            ..
        }) = &tag.recipe
        else {
            panic!("a panorama's recipe");
        };
        assert_eq!(laid.anchor, 1);
        let asked = pano(
            &files,
            &Edit::default(),
            &Options {
                reference: Some(1),
                out: Some(dir.join("asked.dng")),
                ..options()
            },
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        assert_eq!(asked.reference, 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The lens's vignetting runs in the walk, in camera space: a frame
    /// walked with it is brightened at its corners by the profile's
    /// gain there, and left at its middle.
    #[test]
    fn the_vignetting_runs_in_camera_space() {
        let (dir, files) = frames("vignetting", &[0.0]);
        let correction = LensCorrection {
            vignetting: Some(greycard_core::develop::lens::Vignetting {
                k: [-0.5, 0.0, 0.0],
            }),
            ..Default::default()
        };
        let walked = |lens: Vec<LensCorrection>| {
            let (raw, meta) = Files(&files).load(0).unwrap();
            let merge = MergeInput {
                white: None,
                reconstruct: true,
                denoiser: None,
                ca: MergeCa::Own,
                lens,
            };
            walk_loaded(
                "IMG_0.dng",
                raw,
                meta,
                &Edit::default(),
                merge,
                &mut crate::walk::NoModels,
            )
            .unwrap()
            .0
            .rgb
        };
        let (plain, lit) = (walked(Vec::new()), walked(vec![correction]));
        let at = |rgb: &[f32], x: usize, y: usize| rgb[(y * W + x) * 3 + 1];
        let corner = at(&lit, 4, 4) / at(&plain, 4, 4);
        let want = correction.gain_at(4.5, 4.5, W as f32, H as f32);
        assert!(
            (corner - want).abs() < 0.01 * want,
            "{corner} against {want}"
        );
        let middle = at(&lit, W / 2, H / 2) / at(&plain, W / 2, H / 2);
        assert!((middle - 1.0).abs() < 1e-3, "{middle}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two frames with nothing between them, one frame, and frames of
    /// two bodies are refused, each saying why.
    #[test]
    fn what_is_no_panorama_is_refused() {
        let (dir, files) = frames("refused", &[0.0, 2.0]);
        let run = |files: &[PathBuf]| {
            pano(
                files,
                &Edit::default(),
                &options(),
                &mut crate::walk::NoModels,
                &|_: Step| {},
            )
            .map(|_| ())
            .unwrap_err()
            .to_string()
        };
        assert_eq!(
            run(&files),
            "IMG_0.dng and IMG_1.dng share no matches: a panorama wants frames that overlap"
        );
        assert_eq!(
            run(&files[..1]),
            "a panorama wants two frames or more; got 1"
        );
        let other = dir.join("other.dng");
        write_dng_shot(
            &other,
            mosaic_of(W, H, 1.0, Noise::ASSUMED, 3, |x, y, c| {
                turned(x, y, c, W, H, FOCAL, 0.3)
            }),
            (W, H),
            (1, 100),
            100,
            "Another",
            Some(30),
        );
        assert_eq!(
            run(&[files[0].clone(), other]),
            "a merge wants frames of one body"
        );
        // A frame of another size is refused before it is walked, not
        // by the reference's CA fit.
        let small = dir.join("small.dng");
        write_dng_shot(
            &small,
            mosaic_of(W / 2, H, 1.0, Noise::ASSUMED, 3, |x, y, c| {
                turned(x, y, c, W / 2, H, FOCAL, 0.0)
            }),
            (W / 2, H),
            (1, 100),
            100,
            "Pano",
            Some(30),
        );
        assert_eq!(
            run(&[files[0].clone(), small]),
            format!(
                "small.dng is {}x{H} and the reference {W}x{H}: a panorama wants frames of one size",
                W / 2
            )
        );
        // As is one of another focal length, before its walk too.
        let longer = dir.join("longer.dng");
        write_dng_shot(
            &longer,
            mosaic_of(W, H, 1.0, Noise::ASSUMED, 4, |x, y, c| {
                turned(x, y, c, W, H, FOCAL, 0.3)
            }),
            (W, H),
            (1, 100),
            100,
            "Pano",
            Some(50),
        );
        assert_eq!(
            run(&[files[0].clone(), longer]),
            "longer.dng was shot at another focal length than the reference: a panorama \
             wants frames of one focal length"
        );
        assert!(!dir.join("IMG_0-pano.dng").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Frames with no profile to correct them by, or with the Lens
    /// section off, are merged uncorrected and say so: the tag does not
    /// say the lens was corrected, so the develop's profile does not
    /// stand down, and the lens is still left out of the file, the
    /// canvas being a projection no one frame's profile fits.
    #[test]
    fn frames_not_corrected_for_their_lens_say_so() {
        let (dir, files) = frames("uncorrected", &[-0.2, 0.2]);
        let mut off = Edit::default();
        off.lens.enabled = false;
        for (edit, lenses, said) in [
            (
                Edit::default(),
                body_only(),
                "no lens profile for Synthetic 35mm: the frames were not corrected",
            ),
            (
                off,
                lenses(),
                "the reference's Lens section is off: the frames were not corrected",
            ),
        ] {
            let report = pano(
                &files,
                &edit,
                &Options {
                    lenses: Some(lenses),
                    on_exists: OnExists::Overwrite,
                    ..Options::default()
                },
                &mut crate::walk::NoModels,
                &|_: Step| {},
            )
            .unwrap();
            assert_eq!(report.warnings, [said]);
            let back = greycard_core::decode::decode_path(&report.out).unwrap();
            let tag = back.dng.merged.clone().expect("our tag");
            assert!(!tag.lens_corrected);
            assert_eq!(back.shot.focal_length, None);
            assert!(matches!(
                Facts::raw(&back, 0).input,
                crate::stages::InputKind::Raw {
                    lens_corrected: false,
                    ..
                }
            ));
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two merges to one file at once: the second is refused while the
    /// first holds the name, the first's frames are its own, and
    /// nothing of either is left beside the file. A folder a merge
    /// killed midway left is cleared by the next.
    #[test]
    fn two_merges_to_one_file_do_not_share_it() {
        let (dir, files) = frames("race", &[-0.2, 0.2]);
        let out = dir.join("both.dng");
        let (placing, placed) = std::sync::mpsc::channel::<()>();
        let (second_done, done) = std::sync::mpsc::channel::<()>();
        let done = std::sync::Mutex::new(done);
        let options = Options {
            out: Some(out.clone()),
            on_exists: OnExists::Overwrite,
            ..options()
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                // The first waits, its frames spilled, while the second
                // runs.
                let progress = |s: Step| {
                    if s == Step::Placing {
                        placing.send(()).unwrap();
                        done.lock().unwrap().recv().unwrap();
                    }
                };
                pano(
                    &files,
                    &Edit::default(),
                    &options,
                    &mut crate::walk::NoModels,
                    &progress,
                )
            });
            placed.recv().unwrap();
            let reversed = [files[1].clone(), files[0].clone()];
            let second = pano(
                &reversed,
                &Edit::default(),
                &options,
                &mut crate::walk::NoModels,
                &|_: Step| {},
            );
            second_done.send(()).unwrap();
            (first.join().unwrap(), second)
        });
        let first = first.unwrap();
        assert_eq!(
            second.map(|_| ()).unwrap_err().to_string(),
            format!(
                "{} is being written by another merge; if none is running, remove {}",
                out.display(),
                dir.join(".both.dng.merging").display()
            )
        );
        let tag = greycard_core::decode::decode_path(&first.out)
            .unwrap()
            .dng
            .merged
            .expect("our tag");
        assert_eq!(tag.frames, ["IMG_0.dng", "IMG_1.dng"]);
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        // The name free again, a merge to it runs.
        pano(
            &files,
            &Edit::default(),
            &options,
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        // A merge killed midway left its folder, its frames spilled and
        // its lock free: the next merge clears it and runs.
        let left = dir.join(".both.dng.merging");
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("lock"), b"").unwrap();
        std::fs::write(left.join("0.frame"), vec![0u8; 4096]).unwrap();
        std::fs::write(left.join("merged.part"), b"").unwrap();
        pano(
            &files,
            &Edit::default(),
            &options,
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        let hidden: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(hidden.is_empty(), "{hidden:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The panorama's edit keeps the reference's look and none of what
    /// was placed on one frame or what the merge ran.
    #[test]
    fn a_panoramas_edit_keeps_the_look_alone() {
        let mut reference = Edit::default();
        reference.light.exposure = 0.7;
        reference.light.tone.contrast = 20.0;
        reference.lens.manual = -0.05;
        reference.lens.ca_red = 0.001;
        reference.lens.chosen = greycard_edit::LensChoice::Database("Synthetic 30mm".into());
        reference.geometry.angle = 2.0;
        reference.adjustments.push(Default::default());
        let edit = edit_for_pano(&reference);
        assert_eq!(edit.light.exposure, 0.0);
        assert_eq!(edit.light.tone.contrast, 20.0);
        assert_eq!(edit.lens, greycard_edit::Lens::default());
        assert_eq!(edit.geometry, Default::default());
        assert!(edit.adjustments.is_empty());
        assert!(edit.retouch.is_empty());
    }

    /// A body whose sensor the database does not know gives no focal
    /// length in pixels: the frames are laid on a plane by their
    /// homographies, and it is said.
    #[test]
    fn without_a_sensor_size_the_panorama_is_planar() {
        let (dir, files) = frames("planar", &[-0.2, 0.2]);
        let report = pano(
            &files,
            &Edit::default(),
            &Options {
                lenses: Some(Arc::new(greycard_lens::Database::default())),
                ..Options::default()
            },
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        assert_eq!(report.projection, "planar, by homographies");
        assert!(report.focal.is_none());
        assert_eq!(
            report.warnings,
            [
                "no lens profile for Synthetic 35mm: the frames were not corrected",
                "the size of the Synthetic Pano's sensor is not known here: the panorama is \
                 laid on a plane"
            ]
        );
        assert!(report.pairs[0].placed_rms < 0.5, "{:?}", report.pairs);
        // Made again, it says what its recipe says, having read no lens
        // database.
        let (before, _) = samples_and_tag(&report.out);
        let super::super::Again::Pano(again) = super::super::again(
            &report.out,
            &super::super::Overrides::default(),
            &Edit::default(),
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap() else {
            panic!("a panorama");
        };
        assert_eq!(
            again.warnings,
            [
                "the frames were not corrected for their lens when they were merged, and are \
                 not now",
                "the panorama is laid on a plane, as its recipe says"
            ]
        );
        let (after, _) = samples_and_tag(&report.out);
        assert!(
            before
                .iter()
                .zip(&after)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two frames walked alike for a panorama: the look apart, only the
    /// demosaic, the camera profile, the lens section, and the learned
    /// tier tell them apart.
    #[test]
    fn edits_walk_alike_but_for_what_the_walk_reads() {
        let a = Edit::default();
        let mut b = a.clone();
        b.light.exposure = 1.0;
        b.noise.strength = 0.3;
        assert!(walks_alike(&a, &b));
        let mut c = a.clone();
        c.noise.learned = greycard_edit::Learned::Balanced;
        assert!(!walks_alike(&a, &c));
        let mut d = a.clone();
        d.lens.enabled = !d.lens.enabled;
        assert!(!walks_alike(&a, &d));
    }

    /// The frames a measurement runs on: `GREYCARD_PANO_FRAMES`, paths
    /// separated by spaces, read only; none skips it.
    fn real_frames() -> Option<Vec<PathBuf>> {
        let v = std::env::var("GREYCARD_PANO_FRAMES").ok()?;
        Some(v.split_whitespace().map(PathBuf::from).collect())
    }

    /// Where a measurement writes: `GREYCARD_PANO_OUT`.
    fn out_dir() -> PathBuf {
        let d = PathBuf::from(std::env::var("GREYCARD_PANO_OUT").expect("GREYCARD_PANO_OUT"));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The written panorama's luminance and size.
    fn luminance_of(path: &Path) -> (Vec<f32>, usize, usize) {
        let back = greycard_core::decode::decode_path(path).unwrap();
        let greycard_core::raw::Samples::F32(s) = &back.samples else {
            panic!("float samples");
        };
        let (w, h) = (back.width, back.height);
        (s.chunks(3).map(merge::luma).collect(), w, h)
    }

    /// The mean magnitude of the Laplacian over the mean level, over
    /// columns `x0..x1`: how much fine detail a picture holds there.
    fn detail(l: &[f32], w: usize, h: usize, x0: usize, x1: usize) -> f64 {
        let (mut lap, mut level) = (0.0f64, 0.0f64);
        for y in 1..h - 1 {
            for x in x0.max(1)..x1.min(w - 1) {
                let i = y * w + x;
                let v = 4.0 * l[i] - l[i - 1] - l[i + 1] - l[i - w] - l[i + w];
                lap += f64::from(v.abs());
                level += f64::from(l[i]);
            }
        }
        lap / level.max(1e-12)
    }

    const GB: u64 = 1_000_000_000;

    /// `n` frames of `w` by `h` in a row, each `step` past the one
    /// before, and the region they cover.
    fn row(n: usize, (w, h): (usize, usize), step: usize) -> (Rect, Vec<Rect>) {
        let tiles: Vec<Rect> = (0..n)
            .map(|k| Rect {
                x: k * step,
                y: 0,
                width: w,
                height: h,
            })
            .collect();
        let region = Rect {
            x: 0,
            y: 0,
            width: (n - 1) * step + w,
            height: h,
        };
        (region, tiles)
    }

    /// What a blend wants is the bands of its canvas and one frame's
    /// work, a tenth over: worked out by hand for two frames, the same
    /// for six but for the canvas they add, and more where the frames
    /// nearly cover each other.
    #[test]
    fn a_blend_wants_its_canvas_and_one_frame() {
        let (region, tiles) = row(2, (3000, 2000), 2000);
        // 10 MP of bands at 64/3; one frame of 6 MP at 26 and the 2 MP
        // shared at 12, over the warp's 28 of 6 MP and 12 of 2.
        let warp = 12 * 6_000_000 + 16 * 6_000_000 + 12 * 2_000_000u64;
        let bands = 64 * 10_000_000 / 3;
        let want = bands + warp;
        assert_eq!(wants(region, 6_000_000, &tiles), want + want / 10);
        let (wider, more) = row(6, (3000, 2000), 2000);
        let grown = 64 * 26_000_000 / 3 + warp;
        assert_eq!(wants(wider, 6_000_000, &more), grown + grown / 10);
        let (near, over) = row(2, (3000, 2000), 100);
        // There the noise's 13 and 29 are over the warp's 28 and 12.
        let want = 64 * 6_200_000 / 3 + 13 * 6_000_000 + 29 * 5_800_000;
        assert_eq!(wants(near, 6_000_000, &over), want + want / 10);
        // No frame on it: the file's writing, over the bands alone.
        let write = 18 * 10_000_000 + 5000 * 256 * 64;
        assert_eq!(wants(region, 0, &[]), write + write / 10);
    }

    /// With an allocator that keeps what it is given back, the writing is
    /// asked for beside the blend, and each frame past the third; with
    /// one that gives it back when told, the writing alone is, where it
    /// is the more. The case is three 102 MP frames on 223 MP, which
    /// held 17.1 GB on a Mac where the plain reckoning had 9.8 over what
    /// the walk left, near 5 on such an allocator.
    #[test]
    fn a_kept_block_is_asked_for() {
        let region = Rect {
            x: 0,
            y: 0,
            width: 25648,
            height: 8696,
        };
        let frame = 11648 * 8736;
        let blend = 9_774_000_000;
        let writing = 18 * area(&region) + 10 * 25648 * 256 * 28;
        assert_eq!(wants_kept(blend, region, frame, 3, 10), blend + writing);
        assert_eq!(
            wants_kept(blend, region, frame, 5, 10),
            blend + writing + 2 * 12 * frame as u64
        );
        assert!(wants_kept(blend, region, frame, 3, 10) > 17_100_000_000 - 5_000_000_000);
        assert_eq!(wants_until_told(blend, region, 10), blend);
        assert_eq!(
            wants_until_told(GB, region, 10),
            12 * area(&region) + writing
        );
        assert_eq!(
            wants_kept(u64::MAX, region, usize::MAX, usize::MAX, usize::MAX),
            u64::MAX
        );
    }

    /// A panorama goes ahead where what it wants fits, to the byte, and
    /// is refused where it does not, saying both; one of 244 MP from
    /// 102 MP frames, which the fixed cap refused, fits 32 GB.
    #[test]
    fn a_panorama_is_held_to_the_memory() {
        let size = (11608, 21016);
        let frame = 11808 * 8754;
        let region = Rect {
            x: 0,
            y: 0,
            width: size.0,
            height: size.1,
        };
        let tiles: Vec<Rect> = [0, 6131, 12262]
            .iter()
            .map(|&y| Rect {
                x: 0,
                y,
                width: size.0,
                height: 8754,
            })
            .collect();
        let wants = wants(region, frame, &tiles);
        assert!((8 * GB..11 * GB).contains(&wants), "{wants}");
        assert!(room(size, wants, Some(wants + KEEP_FREE)).is_ok());
        assert!(room(size, wants, Some(wants + KEEP_FREE - 1)).is_err());
        assert_eq!(
            room(size, 9_400_000_000, Some(8_290_000_000))
                .unwrap_err()
                .to_string(),
            "a panorama of 244 MP needs about 11 GB of memory and 8.2 GB is free; close other \
             programs"
        );
        assert!(room(size, wants, Some(24 * GB)).is_ok());
    }

    /// The walk is asked for one frame whole and a reduced copy of each.
    #[test]
    fn a_walk_wants_one_frame_and_each_ones_copy() {
        let of = |n| walk_wants(n, 6_400_000, Develop::Demosaic, None);
        assert_eq!(of(1), 56 * 6_400_000 + 1_200_000);
        assert_eq!(of(20), 56 * 6_400_000 + 20 * 1_200_000);
    }

    /// Under Mimizan a walk is asked for what its search holds, on an
    /// X-Trans frame alone, and with the learned denoiser for the
    /// network's picture beside it; the frames' other demosaics, and a
    /// frame with none, ask as they did.
    #[test]
    fn a_walk_by_mimizan_wants_its_search() {
        use greycard_edit::Demosaic;
        let xtrans = SensorLayout::Cfa(greycard_core::raw::CfaPattern::xtrans());
        let bayer = SensorLayout::Cfa(greycard_core::raw::CfaPattern::rggb());
        for &demosaic in Demosaic::ALL {
            let edit = Edit {
                demosaic,
                ..Edit::default()
            };
            let of = |layout: &SensorLayout, network| {
                walk_wants(0, 40_000_000, Develop::of(layout, &edit), network)
            };
            let mimizan = matches!(demosaic, Demosaic::Mimizan | Demosaic::MimizanBilinear);
            let (plain, learned) = if mimizan { (276, 288) } else { (56, 68) };
            assert_eq!(of(&xtrans, None), plain * 40_000_000, "{demosaic:?}");
            let card = Some(Network::Card);
            assert_eq!(of(&xtrans, card), learned * 40_000_000, "{demosaic:?}");
            for layout in [&bayer, &SensorLayout::Linear, &SensorLayout::Monochrome] {
                assert_eq!(of(layout, None), 56 * 40_000_000, "{demosaic:?}");
            }
        }
    }

    /// With the learned denoiser the walk is asked for more: a second
    /// picture on any machine, and on the processor the network's own
    /// memory, which a small frame's is less than and a large one's
    /// more. Each is over what was measured, and by less than a half.
    #[test]
    fn a_denoised_walk_wants_more() {
        use Tier::{Balanced, Best, Fast};
        let of = |frame, network| walk_wants(0, frame, Develop::Demosaic, network);
        for frame in [6_000_000, 24_000_000, 103_000_000] {
            let card = of(frame, Some(Network::Card));
            assert_eq!(card, 68 * frame as u64);
            assert!(card > of(frame, None));
            for tier in [Fast, Balanced, Best] {
                let cpu = of(frame, Some(Network::Cpu(tier)));
                assert!(cpu >= card);
                // Shared memory is asked for what the run keeps there over
                // the pictures, and for no less than the processor.
                let shared = |needs| of(frame, Some(Network::Shared(tier, needs)));
                assert_eq!(shared(0), cpu);
                assert_eq!(shared(9 * GB), card + 9 * GB);
            }
        }
        // The process's peaks on the CPU, in bytes.
        for (frame, tier, held) in [
            (24_000_000, Fast, 1.39e9),
            (24_000_000, Balanced, 1.97e9),
            (24_000_000, Best, 2.56e9),
            (60_217_344, Fast, 3.08e9),
            (60_217_344, Balanced, 3.08e9),
            (60_217_344, Best, 3.39e9),
            (103_367_232, Fast, 5.09e9),
        ] {
            let asked = of(frame, Some(Network::Cpu(tier))) as f64;
            assert!(
                (held..1.5 * held).contains(&asked),
                "{frame} {tier:?}: {asked}"
            );
        }
    }

    /// What a refusal says is needed is never what it says is free,
    /// however near they are, and it is enough.
    #[test]
    fn a_refusal_never_says_one_figure_twice() {
        let said = |wants, free| {
            let (a, b) = enough_and_free(wants, free);
            (a.parse::<f64>().unwrap(), b.parse::<f64>().unwrap(), a, b)
        };
        for gb in [0, 3, 8, 9, 10, 40] {
            for off in [0, 1, 49_999_999, 99_999_999, 100_000_000, 940_000_000] {
                let wants = gb * GB + off;
                let (enough, free, ..) = said(wants, wants + KEEP_FREE - 1);
                assert!(enough > free, "{enough} {free}");
                assert!(enough * 1e9 >= (wants + KEEP_FREE) as f64 - 1.0);
            }
        }
        let words = |wants, free| {
            let (.., a, b) = said(wants, free);
            (a, b)
        };
        assert_eq!(
            words(4_810_000_000, 4_099_999_999),
            ("5.9".into(), "4.0".into())
        );
        assert_eq!(
            words(8_950_000_000, 9_949_999_999),
            ("10".into(), "9.9".into())
        );
        assert_eq!(
            words(9_000_000_001, 10_000_000_000),
            ("11".into(), "10".into())
        );
    }

    /// A merge's frames are asked for as the learned denoiser will run:
    /// refused at the byte under each figure and walked at it, and at
    /// the plain one where the denoiser is not to be had.
    #[test]
    fn a_panorama_asks_where_its_denoiser_runs() {
        struct On(DenoiserMemory);
        impl Models for On {
            fn can_denoise(
                &mut self,
                m: &'static greycard_ai::Model,
            ) -> Result<(), crate::walk::NoLearned> {
                crate::testing::PlainDenoiser.can_denoise(m)
            }
            fn denoise(
                &mut self,
                m: &'static greycard_ai::Model,
                f: &RawFrame,
                p: &greycard_core::develop::Prepared,
            ) -> Result<Vec<f32>, crate::walk::NoLearned> {
                crate::testing::PlainDenoiser.denoise(m, f, p)
            }
            fn denoiser_memory(&mut self, m: &'static greycard_ai::Model) -> DenoiserMemory {
                if greycard_ai::takes_xtrans(m) {
                    DenoiserMemory::Process
                } else {
                    self.0
                }
            }
            fn fill(
                &mut self,
                _: &greycard_edit::retouch::Patch,
                _: &greycard_core::develop::retouch::Region,
                _: &greycard_core::image::WorkingImage,
            ) -> Option<crate::ai::FillValues> {
                None
            }
            fn could_fill_more(
                &mut self,
                _: &greycard_edit::retouch::Retouch,
                _: &greycard_core::image::WorkingImage,
            ) -> bool {
                false
            }
            fn rasters(
                &mut self,
                _: crate::stages::Masks,
                _: &Arc<greycard_core::image::WorkingImage>,
                _: Option<crate::walk::Patched<'_>>,
                _: &crate::walk::Meta,
            ) -> crate::walk::Rasters {
                crate::walk::Rasters::new()
            }
        }
        let (dir, files) = frames("denoised-memory", &[-0.2, 0.2]);
        let walked = |memory: u64, models: &mut dyn Models| {
            let steps = std::cell::RefCell::new(Vec::new());
            let made = pano(
                &files,
                &Edit::default(),
                &Options {
                    denoiser: Some(&greycard_ai::DENOISE_BALANCED),
                    memory: Some(memory),
                    on_exists: OnExists::Overwrite,
                    ..options()
                },
                models,
                &|s: Step| steps.borrow_mut().push(s),
            );
            let far = steps.into_inner().len() > 1;
            assert!(far || made.is_err());
            far
        };
        let at = |network| walk_wants(2, W * H, Develop::Demosaic, network) + KEEP_FREE;
        let cpu = at(Some(Network::Cpu(Tier::Balanced)));
        let card = at(Some(Network::Card));
        let shared = at(Some(Network::Shared(Tier::Balanced, 3 * GB)));
        assert!(cpu > card + GB && shared > cpu + GB);
        for (least, on) in [
            (cpu, DenoiserMemory::Process),
            (shared, DenoiserMemory::Shared(3 * GB)),
            (card, DenoiserMemory::Card),
        ] {
            assert!(!walked(least - 1, &mut On(on)), "{on:?}");
            assert!(walked(least, &mut On(on)), "{on:?}");
        }
        let plain = at(None);
        let none = &mut crate::walk::NoModels;
        assert!(!walked(plain - 1, none) && walked(plain, none));
        // The tier each mosaic runs, and none for a frame without one.
        let fast = &greycard_ai::DENOISE_FAST;
        let mut raw = greycard_core::decode::decode_path(&files[0]).unwrap();
        greycard_core::testing::remove_dir_retry(&dir);
        let on = |raw: &RawFrame, models: &mut dyn Models| network_of(fast, raw, models);
        let cpu = Some(Network::Cpu(Tier::Fast));
        assert_eq!(on(&raw, &mut On(DenoiserMemory::Process)), cpu);
        let own = || On(DenoiserMemory::Card);
        assert_eq!(on(&raw, &mut own()), Some(Network::Card));
        // Shared memory's figure goes with the tier it is for.
        assert_eq!(
            network_of(
                &greycard_ai::DENOISE_BEST,
                &raw,
                &mut On(DenoiserMemory::Shared(7))
            ),
            Some(Network::Shared(Tier::Best, 7))
        );
        // Models that do not say are taken for the processor's.
        assert_eq!(on(&raw, &mut crate::testing::PlainDenoiser), cpu);
        // An X-Trans frame's own network is asked about, which these
        // models have on the processor.
        raw.layout = SensorLayout::Cfa(greycard_core::raw::CfaPattern::xtrans());
        assert_eq!(on(&raw, &mut own()), cpu);
        for layout in [SensorLayout::Linear, SensorLayout::Monochrome] {
            raw.layout = layout;
            assert_eq!(on(&raw, &mut own()), None);
        }
    }

    /// A recipe gone wrong is refused before anything is laid on it: a
    /// canvas past what the frames may lie over, however small its crop,
    /// and a crop off its canvas, even one whose far edge comes round
    /// past the top.
    #[test]
    fn a_broken_recipe_is_refused() {
        let (dir, files) = frames("broken", &[-0.45, 0.0, 0.45]);
        let run = |geometry| {
            pano(
                &files,
                &Edit::default(),
                &Options {
                    geometry,
                    on_exists: OnExists::Overwrite,
                    ..options()
                },
                &mut crate::walk::NoModels,
                &|_: Step| {},
            )
        };
        let (_, tag) = samples_and_tag(&run(None).unwrap().out);
        let Geometry::Pano(good) = tag.recipe.expect("a recipe").geometry else {
            panic!("a panorama's geometry");
        };
        let mut wide = good.clone();
        (wide.canvas.width, wide.canvas.height) = (40_001, 40_000);
        assert_eq!(
            run(Some(wide)).unwrap_err().to_string(),
            "the frames would lie on a canvas of 40001x40000: past what a panorama holds"
        );
        for (x, width) in [(good.canvas.width, 8), (16, usize::MAX - 8)] {
            let mut off = good.clone();
            (off.crop.x, off.crop.width) = (x, width);
            assert_eq!(
                run(Some(off)).unwrap_err().to_string(),
                "the recipe's crop is not on its canvas"
            );
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Where the system does not say its memory the limit is the fixed
    /// one, 100 MP, whatever the panorama is reckoned to want.
    #[test]
    fn without_a_memory_figure_the_cap_is_the_fixed_one() {
        assert!(room((10_000, 10_000), u64::MAX, None).is_ok());
        assert_eq!(
            room((10_000, 10_001), 0, None).unwrap_err().to_string(),
            "the panorama would be 101 MP, and 100 MP is the most; merge fewer frames"
        );
        assert!(walk_room(usize::MAX, usize::MAX, Develop::Mimizan, None, None).is_ok());
    }

    /// No memory lets through what the file cannot hold, and the sums
    /// stop at the top rather than come round to a small number.
    #[test]
    fn an_absurd_panorama_is_refused_without_overflow() {
        assert!(room((25_000, 20_000), 0, Some(u64::MAX)).is_ok());
        assert_eq!(
            room((25_000, 20_001), 0, Some(u64::MAX))
                .unwrap_err()
                .to_string(),
            "the panorama would be 501 MP, and 500 MP is the most; merge fewer frames"
        );
        let huge = Rect {
            x: 0,
            y: 0,
            width: usize::MAX,
            height: usize::MAX,
        };
        assert_eq!(wants(huge, usize::MAX, &[huge, huge]), u64::MAX);
        // 2^62 pixels: times 64 or 24 it is nothing at all in 64 bits.
        let round = Rect {
            width: 1 << 31,
            height: 1 << 31,
            ..huge
        };
        assert_eq!(wants(round, 0, &[]), u64::MAX);
        assert_eq!(
            walk_wants(usize::MAX, usize::MAX, Develop::Mimizan, None),
            u64::MAX
        );
        let cpu = Some(Network::Cpu(Tier::Best));
        assert_eq!(
            walk_wants(usize::MAX, usize::MAX, Develop::Mimizan, cpu),
            u64::MAX
        );
        let shared = Some(Network::Shared(Tier::Best, u64::MAX));
        assert_eq!(walk_wants(1, 1, Develop::Demosaic, shared), u64::MAX);
        assert!(room((1, 1), u64::MAX, Some(u64::MAX - 1)).is_err());
        assert!(room((usize::MAX, usize::MAX), 0, Some(u64::MAX)).is_err());
        assert!(walk_room(2, usize::MAX, Develop::Demosaic, None, Some(GB)).is_err());
    }

    /// The strips packed at once are what fits beside the samples, one
    /// where nothing does.
    #[test]
    fn the_strips_are_held_to_the_memory() {
        // 100 MP of 10,000 across: 1.8 GB beside, 163.84 MB a strip.
        let of = |bytes| strips_at_once(10_000, 10_000, bytes);
        assert_eq!(of(1_800_000_000 + 5 * 163_840_000), 5);
        assert_eq!(of(1_800_000_000 + 5 * 163_840_000 - 1), 4);
        assert_eq!(of(0), 1);
        assert_eq!(strips_at_once(usize::MAX, usize::MAX, u64::MAX), 1);
        assert_eq!(strips_at_once(0, 0, u64::MAX), usize::MAX);
    }

    /// A frame's tile is its box and the bands' reach about it, inside
    /// the region, its corner on the alignment from the region's.
    #[test]
    fn a_tile_stands_on_the_bands_alignment() {
        let region = Rect {
            x: 16,
            y: 32,
            width: 500,
            height: 300,
        };
        let b = Rect {
            x: 117,
            y: 40,
            width: 200,
            height: 100,
        };
        assert_eq!(
            tile_of(b, region, 16),
            Some(Rect {
                x: 80,
                y: 32,
                width: 117 + 200 + 32 - 80,
                height: 40 + 100 + 32 - 32,
            })
        );
        let off = Rect { x: 600, ..b };
        assert_eq!(tile_of(off, region, 16), None);
    }

    /// The canvas cut to its crop in place is the crop.
    #[test]
    fn a_canvas_is_cut_in_place() {
        let within = Rect {
            x: 10,
            y: 20,
            width: 7,
            height: 5,
        };
        let rect = Rect {
            x: 12,
            y: 21,
            width: 4,
            height: 3,
        };
        let mut rgb: Vec<f32> = (0..within.area() * 3).map(|i| i as f32).collect();
        let want = part_of_rgb(&rgb, within, rect);
        cut_to(&mut rgb, within, rect);
        assert_eq!(rgb, want);
    }

    /// The memory asked for on the way: a panorama the machine cannot
    /// hold is refused with the canvas known and before a frame is
    /// blended, one whose frames it cannot walk before the first is
    /// walked, and neither leaves a file or its folder; with just what
    /// it is reckoned to want and the reserve, it is made, to the same
    /// bytes.
    #[test]
    fn a_panorama_past_the_memory_is_refused_before_it_is_blended() {
        let yaws: Vec<f64> = (0..11).map(|k| (f64::from(k) - 5.0) * 0.45).collect();
        let (dir, files) = frames("memory", &yaws);
        let run_where = |memory: u64, freed: Freed| {
            let steps = std::cell::RefCell::new(Vec::new());
            let made = pano(
                &files,
                &Edit::default(),
                &Options {
                    memory: Some(memory),
                    freed: Some(freed),
                    on_exists: OnExists::Overwrite,
                    ..options()
                },
                &mut crate::walk::NoModels,
                &|s: Step| steps.borrow_mut().push(s),
            );
            (made, steps.into_inner())
        };
        let run = |memory: u64| run_where(memory, Freed::GivenBack);
        let left = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with("IMG_") || n.contains("pano"))
                .collect();
            names.sort();
            names
        };
        let walk = walk_wants(files.len(), W * H, Develop::Demosaic, None) + KEEP_FREE;
        let (made, steps) = run(walk - 1);
        assert_eq!(
            made.unwrap_err().to_string(),
            "these frames need about 1.1 GB of memory and 1.0 GB is free; close other programs"
        );
        assert_eq!(steps, [Step::Frame { index: 1, of: 11 }]);
        assert_eq!(left(), [""; 0]);

        let (made, steps) = run(walk);
        let said = made.unwrap_err().to_string();
        assert!(
            said.starts_with("a panorama of ") && said.contains(" MP needs about "),
            "{said}"
        );
        assert_eq!(steps.last(), Some(&Step::Placing));
        assert_eq!(left(), [""; 0]);

        let (made, _) = run(u64::MAX);
        let free = made.unwrap();
        let enough = free.wants_bytes + KEEP_FREE;
        assert!(enough > walk, "{enough} {walk}");
        let bytes = std::fs::read(&free.out).unwrap();
        let (made, _) = run(enough);
        let held = made.unwrap();
        assert_eq!(held.crop, free.crop);
        assert!(std::fs::read(&held.out).unwrap() == bytes);
        assert!(run(enough - 1).0.is_err());
        // Where what is freed is kept, it is not enough.
        assert!(run_where(enough, Freed::Kept).0.is_err());
        let kept = free.wants_kept_bytes + KEEP_FREE;
        assert!(run_where(kept, Freed::Kept).0.is_ok());

        // The editor's own let go before each check that is short: before
        // the walk, and again before the blend.
        for (gives, made) in [([0, walk, enough], true), ([0, walk, enough - 1], false)] {
            let gives = give::Gives::new(&gives);
            let ran = pano(
                &files,
                &Edit::default(),
                &Options {
                    editor: Some(Editor(gives.clone())),
                    freed: Some(Freed::GivenBack),
                    on_exists: OnExists::Overwrite,
                    ..options()
                },
                &mut crate::walk::NoModels,
                &|_: Step| {},
            );
            assert_eq!(ran.is_ok(), made);
            if let Ok(r) = ran {
                assert!(std::fs::read(&r.out).unwrap() == bytes);
            }
            assert_eq!(*gives.asked.lock().unwrap(), [walk, enough]);
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Frames for the measure of a merge's memory, written to
    /// `GREYCARD_PANO_OUT` with the lens database that knows their body:
    /// `GREYCARD_PANO_SET` is the frames, their width and height, and
    /// the turn from one to the next in degrees, comma separated, and
    /// after them the lens's focal length in whole millimeters where it
    /// is not 30: a longer one bends the frames less, so the crop keeps
    /// more of their height. The command line's `merge pano` is then run on them with
    /// `XDG_CACHE_HOME` the folder's `cache`, a process a merge, so
    /// each one's peak is its own.
    #[test]
    #[ignore = "writes GREYCARD_PANO_SET's frames for a measurement"]
    fn write_a_set_to_measure() {
        let set = std::env::var("GREYCARD_PANO_SET").expect("GREYCARD_PANO_SET");
        let v: Vec<f64> = set.split(',').map(|v| v.parse().unwrap()).collect();
        let (n, w, h, step) = (v[0] as usize, v[1] as usize, v[2] as usize, v[3]);
        let out = out_dir();
        let db = out.join("cache/greycard/lensfun/version_2");
        std::fs::create_dir_all(&db).unwrap();
        std::fs::write(db.join("synthetic.xml"), LENSES).unwrap();
        std::fs::write(db.join("timestamp.txt"), "0\n").unwrap();
        // On a sensor of a full frame's diagonal.
        let mm = v.get(4).map_or(30, |mm| *mm as u32);
        let width_mm = 43.2666 * w as f64 / (w as f64).hypot(h as f64);
        let focal = f64::from(mm) * w as f64 / width_mm;
        (0..n).into_par_iter().for_each(|k| {
            let yaw = (k as f64 - (n - 1) as f64 / 2.0) * step.to_radians();
            let samples = mosaic_of(w, h, 1.0, Noise::ASSUMED, 40 + k as u64, |x, y, c| {
                turned(x, y, c, w, h, focal, yaw)
            });
            let path = out.join(format!("IMG_{k}.dng"));
            write_dng_shot(&path, samples, (w, h), (1, 100), 100, "Pano", Some(mm));
        });
    }

    /// The kernels against each other on real frames: each written,
    /// and the fine detail of the result over the overlaps (four
    /// hundred columns about each seam) and over the whole, against
    /// Lanczos's; with the time each took.
    #[test]
    #[ignore = "reads real frames from GREYCARD_PANO_FRAMES"]
    fn measure_the_kernels() {
        let Some(files) = real_frames() else {
            return;
        };
        let dir = out_dir();
        let mut rows = Vec::new();
        for kernel in [Kernel::Lanczos3, Kernel::Cubic, Kernel::Bilinear] {
            let out = dir.join(format!("kernel-{kernel:?}.dng"));
            let report = pano(
                &files,
                &Edit::default(),
                &Options {
                    out: Some(out.clone()),
                    on_exists: OnExists::Overwrite,
                    kernel,
                    ..Options::default()
                },
                &mut crate::walk::NoModels,
                &|_: Step| {},
            )
            .unwrap();
            let blend = report
                .seconds
                .iter()
                .find(|(n, _)| *n == "resample and blend")
                .unwrap()
                .1;
            let (l, w, h) = luminance_of(&out);
            let seams: Vec<usize> = report
                .seam_points
                .iter()
                .filter_map(|p| p.first())
                .map(|p| p.0)
                .collect();
            let overlap: f64 = seams
                .iter()
                .map(|&x| detail(&l, w, h, x.saturating_sub(200), x + 200))
                .sum::<f64>()
                / seams.len().max(1) as f64;
            rows.push((kernel, overlap, detail(&l, w, h, 0, w), blend));
        }
        let (_, o0, a0, _) = rows[0];
        for (kernel, o, a, s) in &rows {
            println!(
                "MEASURE {kernel:?}: detail over the overlaps {o:.5} ({:.3} of Lanczos's), \
                 whole {a:.5} ({:.3}), resample and blend {s:.2} s",
                o / o0,
                a / a0
            );
        }
    }

    /// The per-frame learned denoiser's cost on real frames: the
    /// panorama with each tier against without, and the noise the file
    /// then says.
    #[test]
    #[ignore = "reads real frames from GREYCARD_PANO_FRAMES and runs the learned denoiser"]
    fn measure_the_denoiser() {
        let Some(files) = real_frames() else {
            return;
        };
        let dir = out_dir();
        for tier in [None, Some("fast"), Some("balanced")] {
            let denoiser = tier.map(|t| greycard_ai::denoiser(t).unwrap());
            let mut models = crate::merge::DenoiseModels::new();
            let report = pano(
                &files,
                &Edit::default(),
                &Options {
                    out: Some(dir.join(format!("denoise-{}.dng", tier.unwrap_or("off")))),
                    on_exists: OnExists::Overwrite,
                    denoiser,
                    ..Options::default()
                },
                &mut models,
                &|_: Step| {},
            )
            .unwrap();
            let at = |what: &str| report.seconds.iter().find(|(n, _)| *n == what).unwrap().1;
            println!(
                "MEASURE denoiser {}: walk {:.2} s, total {:.2} s, denoised {}, noise S {:.3e} O {:.3e}, \
                 pairs {:?}, warnings {:?}",
                tier.unwrap_or("off"),
                at("walk the frames"),
                at("total"),
                report.denoised,
                report.noise_profile[0],
                report.noise_profile[1],
                report
                    .pairs
                    .iter()
                    .map(|p| (p.inliers, p.placed_rms))
                    .collect::<Vec<_>>(),
                report.warnings
            );
        }
    }

    /// The prototype's two tiles, made again from one raw
    /// (`GREYCARD_PANO_SOURCE`): tile A a crop, tile B the source turned
    /// 1.5 degrees, keystoned, shifted, and at 0.85 of its exposure;
    /// then a vignette on both, or none. The pair found as a panorama
    /// finds its pairs, the vignette taken out first, as the lens is:
    /// the homography to the truth over the overlap, and the overlap's
    /// gain against the truth's.
    #[test]
    #[ignore = "reads a raw from GREYCARD_PANO_SOURCE"]
    fn the_prototypes_two_tiles() {
        let Ok(source) = std::env::var("GREYCARD_PANO_SOURCE") else {
            return;
        };
        let source = [PathBuf::from(source)];
        let merge = MergeInput {
            white: None,
            reconstruct: true,
            denoiser: None,
            ca: MergeCa::Own,
            lens: Vec::new(),
        };
        let (walked, _, _) = super::super::walk_frame(
            &Files(&source),
            0,
            &Edit::default(),
            merge,
            None,
            &mut crate::walk::NoModels,
        )
        .unwrap();
        let (sw, sh) = (walked.width, walked.height);
        let src = &walked.rgb;
        let (tw, th) = (
            (0.58 * sw as f64).round() as usize,
            (0.86 * sh as f64).round() as usize,
        );
        let oy = (0.07 * sh as f64).round();
        let (cx, cy) = ((tw - 1) as f64 / 2.0, (th - 1) as f64 / 2.0);
        let t = 1.5f64.to_radians();
        let h3 = |m: [f64; 9]| Homography { m };
        let hb = h3([
            1.0,
            0.0,
            (0.4 * sw as f64).round(),
            0.0,
            1.0,
            oy,
            0.0,
            0.0,
            1.0,
        ])
        .compose(&h3([1.0, 0.0, cx, 0.0, 1.0, cy, 0.0, 0.0, 1.0]))
        .compose(&h3([
            t.cos(),
            -t.sin(),
            0.0,
            t.sin(),
            t.cos(),
            0.0,
            0.0,
            0.0,
            1.0,
        ]))
        .compose(&h3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.2e-5, 0.0, 1.0]))
        .compose(&h3([1.0, 0.0, -cx, 0.0, 1.0, -cy, 0.0, 0.0, 1.0]));
        let gain_b = 0.85f32;
        let sample = |x: f64, y: f64, c: usize| {
            let x = x.clamp(0.0, (sw - 1) as f64);
            let y = y.clamp(0.0, (sh - 1) as f64);
            let (x0, y0) = (x.floor() as usize, y.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
            let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
            let p = |a: usize, b: usize| src[(b * sw + a) * 3 + c];
            (p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy)
                + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy
        };
        let tile_a: Vec<f32> = (0..tw * th)
            .flat_map(|i| {
                let (x, y) = (i % tw, i / tw);
                (0..3).map(move |c| src[((y + oy as usize) * sw + x) * 3 + c])
            })
            .collect();
        let tile_b: Vec<f32> = (0..tw * th)
            .flat_map(|i| {
                let (u, v) = hb.apply((i % tw) as f64, (i / tw) as f64);
                (0..3).map(move |c| sample(u, v, c) * gain_b)
            })
            .collect();
        // A's (x, y) is the source at (x, y + oy); B's (u, v) at hb (u, v):
        // A's indices to B's, then to pixel centers at halves.
        let truth = hb
            .inverse()
            .unwrap()
            .compose(&h3([1.0, 0.0, 0.0, 0.0, 1.0, oy, 0.0, 0.0, 1.0]))
            .shifted(0.5);
        for strength in [0.0f32, 0.45] {
            // The prototype's vignette, 1 - s r^2 to the half diagonal, is
            // a `pa` model of k1 = -s: what a lens profile corrects.
            let lens = LensCorrection {
                vignetting: Some(greycard_core::develop::lens::Vignetting {
                    k: [-strength, 0.0, 0.0],
                }),
                ..Default::default()
            };
            let darkened = |tile: &[f32]| -> Vec<f32> {
                let mut out = tile.to_vec();
                for (i, p) in out.chunks_mut(3).enumerate() {
                    let g = 1.0
                        / lens.gain_at(
                            (i % tw) as f32 + 0.5,
                            (i / tw) as f32 + 0.5,
                            tw as f32,
                            th as f32,
                        );
                    p.iter_mut().for_each(|v| *v *= g);
                }
                out
            };
            let (a, b) = (darkened(&tile_a), darkened(&tile_b));
            for corrected in [false, true] {
                if strength == 0.0 && corrected {
                    continue;
                }
                let fix = |t: &[f32]| -> Vec<f32> {
                    if !corrected {
                        return t.to_vec();
                    }
                    let image = greycard_core::image::WorkingImage {
                        width: tw,
                        height: th,
                        data: t.to_vec(),
                    };
                    greycard_core::develop::lens::correct(&image, &lens).0.data
                };
                let (a, b) = (fix(&a), fix(&b));
                let none = FrameLens::none(tw, th);
                let started = Instant::now();
                let (pa, ka) = planes_of(&a, tw, th, &none);
                let (pb, kb) = planes_of(&b, tw, th, &none);
                let (link, report) = pair(&ka, &kb, &pa, &pb, (tw, th)).expect("a pair");
                let took = started.elapsed().as_secs_f64();
                let worst = geo::grid_points(&truth, tw, th, 12)
                    .iter()
                    .map(|&(p, q)| {
                        let r = link.homography.apply(p.0, p.1);
                        (r.0 - q.0).hypot(r.1 - q.1)
                    })
                    .fold(0.0, f64::max);
                // B through the found homography onto A over the
                // overlap, and the gain between them.
                let mut on_a = vec![f32::NAN; tw * th * 3];
                let back = link.homography;
                for i in 0..tw * th {
                    let (x, y) = ((i % tw) as f64 + 0.5, (i / tw) as f64 + 0.5);
                    let (u, v) = back.apply(x, y);
                    if u < 1.0 || v < 1.0 || u > tw as f64 - 1.0 || v > th as f64 - 1.0 {
                        continue;
                    }
                    for c in 0..3 {
                        on_a[i * 3 + c] = geo::sample(&b, tw, th, c, u, v, Kernel::Cubic);
                    }
                }
                let a_held: Vec<f32> = a
                    .chunks(3)
                    .zip(on_a.chunks(3))
                    .flat_map(|(p, q)| {
                        if q[0].is_finite() {
                            [p[0], p[1], p[2]]
                        } else {
                            [f32::NAN; 3]
                        }
                    })
                    .collect();
                let (ratio, count) = geo::overlap_ratio(&on_a, &a_held, 1000).unwrap();
                println!(
                    "MEASURE tiles {tw}x{th}, vignette {strength}{}: {}/{} corners, {} matches, \
                     {} inliers; fit {:?}; worst {worst:.3} px from the truth over the overlap; \
                     gain {:.4} {:.4} {:.4} from {count} px (truth {:.4}); {took:.2} s",
                    if corrected { ", taken out first" } else { "" },
                    report.corners.0,
                    report.corners.1,
                    report.matches,
                    report.inliers,
                    report.fit,
                    ratio[0],
                    ratio[1],
                    ratio[2],
                    1.0 / gain_b
                );
                if strength == 0.0 || corrected {
                    assert!(worst < 0.5, "{worst}");
                    assert!(
                        ratio
                            .iter()
                            .all(|r| (r * f64::from(gain_b) - 1.0).abs() < 2e-3),
                        "{ratio:?}"
                    );
                }
            }
        }
    }
}
