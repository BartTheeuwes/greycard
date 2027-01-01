//! The reduced develop: the pictures of an edit made for a frame the
//! window never developed (a sync, a preset or a paste over the
//! selection, a save joined from another machine's copy, a folder
//! opened cold with its edits on disk).
//!
//! The thumbnails' pool runs it behind the camera's thumbnails and the
//! local previews, one or two at a time, never while the window
//! develops: a 45 MP decode is several hundred megabytes, and the
//! window's develop must not wait on it. The frame is decoded, the
//! mosaic prepared in full and binned 2x2 into a linear picture at half
//! the size in place of the demosaic
//! (`greycard_core::develop::reduced`) while the frame, as the edit's
//! crop and straighten leave it, keeps twice 2048 on its long edge; under
//! that the mosaic is demosaiced as in a full develop ([`crate::stages::Facts::bin_under`]), so
//! the 2048 picture is never brought up from fewer pixels. An X-Trans
//! mosaic is binned 3x3 to a third, under the same rule at three times
//! 2048. Then the
//! pipeline as it is on that picture: the learned highlight fill where
//! the edit names one, look-scaled to the bin and on the full mosaic's
//! cells, each binned pixel one Bayer cell (notes §719 §3), and not a
//! skip, so such a picture stands for the edit's; the lens, the defringe, the retouch, the local
//! contrast, the dehaze, the guide plane; then the finish exactly as the
//! open frame's pictures are finished (`edited_pictures::make`: the geometry, a
//! resize to 2048, `export::render_framed` with no output sharpening,
//! sRGB), and the made sizes, kept under the edit's key like the open
//! frame's.
//!
//! Left out, since they are measured on the mosaic's own pixels and mean
//! nothing at half size: the capture sharpen, the learned denoiser and
//! the profiled one. So these pictures are kept under a recipe of their
//! own (`edited_pictures::REDUCED_RECIPE`), and the open frame's develop makes
//! its own in their place when the frame is opened. The grain stays: it
//! is laid on by the finish at 2048, placed by the output's pixels, on
//! both develops alike. Every op measured in pixels is
//! measured on the half-size picture: Texture's, Clarity's, and
//! Structure's radii and the dehaze's window are fractions of the long
//! edge already, the
//! guide plane is made at its fixed 1024 texels, the masks and the
//! vignette are placed by the frame in `render_framed`, the retouch's
//! patches are in units of the picture's width, and the defringe's
//! radius, the one in pixels, is halved. The CA correction runs on the
//! mosaic in full before the bin, where its radius means what it did.
//!
//! A picture made without something its edit asks for is not kept, as
//! the open frame's is not: a Fill patch whose fill is not on disk (its
//! model runs on the open frame alone; one kept at the full size is
//! read and taken down by the bin), a look not in the look directory,
//! and a learned mask whose raster is not in the mask cache. The look and the masks are
//! asked after before anything is decoded. A mask whose model is not in
//! the store waits for a fetch of one; one whose model is there is asked
//! of the worker, at the lowest priority it has (`Job::MasksFor`), and
//! the frame is queued again when every raster is made. A frame tried
//! and found wanting is not tried again under the same key until then,
//! so nothing is decoded over and over for a picture that cannot be
//! kept; until then the frame shows the camera's JPEG.
//!
//! The rasters the worker makes for this go into the mask cache under
//! the reduced base's print (`mask_base`), where this develop reads
//! them: made from the reduced develop's picture, they are a proxy's,
//! and the open frame and an export, whose base is the full develop's,
//! make their own rather than read them.
//!
//! The develop is a walk of the stage list under `Purpose::Reduced`
//! (`stages`), where its bin and its skips are stated, not a second
//! pipeline; the models' picture is the same walk under
//! `Purpose::ModelsSee`, the retouch left out.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use greycard_core::image::WorkingImage;
use greycard_edit::Edit;

use crate::ai::{Ai, FillReader};
use crate::edited_pictures::{Edited, Picture, Shows, TileWants};
use crate::stages::{Purpose, Stage, Step, stages};
use crate::version_key::Key;
use crate::walk::{Buf, Input, Kept, Models, NoHold, NoModels, plan, walk};

/// How many reduced develops the pool runs at once: one while a frame
/// is open in the editor, whose develop is what the user is waiting on
/// (two in hand cost it about a third again, one about a twentieth);
/// two while culling or browsing on a machine with four or more
/// thumbnail threads, else one. Each holds a decoded frame (a 45 MP
/// mosaic is 180 MB as floats, and its prepared copy as much again)
/// and runs on the [`Reducer::threads`] the develops share.
pub fn at_once(threads: usize, editing: bool) -> usize {
    if editing || threads < 4 { 1 } else { 2 }
}

/// How long the editor is left alone (no develop asked for or under
/// way, so no slider in motion either) before a reduced develop begins
/// while a frame is open in it.
pub const IDLE: std::time::Duration = std::time::Duration::from_millis(1500);

/// The longest quiet a reduced develop waits for while a frame is open
/// in the editor, after giving way again and again ([`Reducer::quiet`]).
pub const IDLE_MOST: std::time::Duration = std::time::Duration::from_millis(1500 * 8);

/// How many reduced develops may be in hand now, and when to look again
/// if that is none only for want of quiet: while a frame is open in the
/// editor, none until the window has been idle for `quiet`
/// ([`Reducer::quiet`]; `idle` the time since its last develop was
/// asked for or done, or a control on it last moved), then one;
/// otherwise as [`at_once`] says, or `fixed` when that is set.
pub fn begin(
    threads: usize,
    editing: bool,
    idle: std::time::Duration,
    quiet: std::time::Duration,
    fixed: Option<usize>,
) -> (usize, Option<std::time::Duration>) {
    if editing && idle < quiet {
        return (0, Some(quiet - idle));
    }
    (fixed.unwrap_or_else(|| at_once(threads, editing)), None)
}

/// The longest a frame waits for another frame of its content to have
/// their pictures made: a develop of the largest frames is seconds, and
/// a making that never ends must not hold a thread for good.
const IN_HAND_AT_MOST: std::time::Duration = std::time::Duration::from_secs(60);

/// Why a frame's pictures were not made by the reduced develop.
#[derive(Debug)]
pub enum Why {
    /// The frame is the open one: the worker keeps its pictures.
    Open,
    /// The frame shows no edit, or its pictures are kept already.
    NotWanted,
    /// The frame has no cache to keep pictures in.
    NoCache,
    /// The develop failed: the decoder's or the engine's words. As
    /// permanent as the file is: tried again when the file changes or
    /// the list is read again.
    Failed(String),
    /// The file or its sidecar could not be read (a share briefly out of
    /// reach, a file being written): tried again after
    /// [`RETRY_FAILED`].
    Unread(String),
    /// The picture would be without something the edit asks for, and
    /// so is not kept (the open frame's rule, `edited`): a look not in
    /// the look directory, a mask raster that does not read back.
    Without(Vec<String>),
    /// The picture would be without a fill that is made on the open
    /// frame alone (its model runs there) and is not on disk yet: not a
    /// failure, the frame's own develop keeps its pictures when it is
    /// opened.
    OnOpen(Vec<String>),
    /// Learned masks the edit draws are not in the mask cache: the
    /// worker is to make them (`AskMasks`, the first time under a key),
    /// and the frame is queued again after.
    Masks(Vec<String>),
    AskMasks(Vec<String>),
    /// Learned masks the edit draws whose models are not in the store:
    /// tried again when a model is fetched.
    NoModel(Vec<String>),
    /// The frame's develop key changed while its reduced develop ran;
    /// the thumbnail pool notifies the UI (`Outcome::EditedKept`) so
    /// Compare tiles re-request a develop under the updated key.
    Stale,
    /// The develop gave way to the window at work on the open frame
    /// (`StandAside`), before its decode or part way, and let go of all
    /// it held: the frame's cell asks again, and the pool begins it
    /// anew once the editor is quiet.
    GaveWay,
}

impl Why {
    /// Whether the frame's pictures could not be made under its key, so
    /// its tile says so: a failed read or develop, something the edit
    /// asks for not there. Not a fill made on the open frame alone, nor a
    /// model not fetched yet (`Why::aside`), nor a frame waiting on the
    /// worker's masks or one whose edit moved meanwhile.
    pub fn unmade(&self) -> bool {
        matches!(self, Why::Failed(_) | Why::Unread(_) | Why::Without(_))
    }

    /// Whether the pictures are left, not failed: a fill made on the
    /// open frame alone, a model not fetched yet. The tile shows the
    /// camera's with no mark.
    pub fn aside(&self) -> bool {
        matches!(self, Why::OnOpen(_) | Why::NoModel(_))
    }
}

/// How long a failed read (`Why::Unread`: a share briefly out of reach,
/// a file being written) stands before the next ask of the frame tries
/// again.
pub const RETRY_FAILED: std::time::Duration = std::time::Duration::from_secs(60);

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Open => write!(f, "the open frame"),
            Why::NotWanted => write!(f, "nothing wanted"),
            Why::NoCache => write!(f, "no cache to keep it in"),
            Why::Failed(e) => write!(f, "{e}"),
            Why::Unread(e) => write!(f, "not read: {e}"),
            Why::Without(w) => write!(f, "not kept: {}", w.join("; ")),
            Why::OnOpen(w) => write!(f, "made when the frame is opened: {}", w.join("; ")),
            Why::Masks(m) | Why::AskMasks(m) => {
                write!(f, "learned masks to make first: {}", m.join(", "))
            }
            Why::NoModel(m) => write!(f, "not kept until a model is fetched: {}", m.join("; ")),
            Why::Stale => write!(f, "the edit changed meanwhile"),
            Why::GaveWay => write!(f, "gave way to the window at work; asked again"),
        }
    }
}

/// A frame developed reduced and ready for the finish.
pub struct Developed {
    /// The picture after everything up to the finish, at half the
    /// frame's size (or in full for a frame too small to bin).
    pub image: WorkingImage,
    /// The full develop's size, oriented: what the learned masks'
    /// rasters are checked by.
    pub full: (u32, u32),
    pub bin: usize,
    pub clip_level: f32,
    pub guide: Arc<greycard_render::finish::Guide>,
    pub kind: greycard_render::finish::Source,
    pub white: Option<greycard_edit::WhiteShift>,
    /// The masks' bands, of `image`.
    pub detail: Option<Arc<greycard_render::detail::DetailPlanes>>,
    /// The camera's frame on the picture (`Facts::camera`).
    pub camera: Option<greycard_edit::geometry::Crop>,
    /// The frame's own render's curve (`walk::Meta::own_curve`).
    pub own_curve: Option<Arc<greycard_core::tone_curve::ToneCurve>>,
    /// How long each step took, seconds: the decode, the develop to
    /// the binned picture, the rest to the finish.
    pub decode: f64,
    pub develop: f64,
    pub rest: f64,
}

/// The learned masks' rasters by adjustment id and component.
pub type Rasters = greycard_render::finish::Learned;

/// The frame at `path` opened for a walk: a raw decoded whole, or a
/// picture file with its image taken out of its record.
pub(crate) fn open(path: &Path) -> anyhow::Result<Input> {
    if greycard_core::picture::is_picture_path(path) {
        let mut picture = greycard_core::picture::decode_picture_path(path)?;
        let image = std::mem::replace(&mut picture.image, WorkingImage::new(0, 0));
        return Ok(Input::Picture {
            image: Arc::new(image),
            meta: Arc::new(picture),
        });
    }
    // Read whole, never mapped: the thumbnails' pool develops every
    // edited frame of a folder, a share's among them, and a mapped file
    // whose volume goes away is a SIGBUS.
    let frame = greycard_core::decode::decode_path_in_turn(path)?;
    // The decode's camera frame is the last word for the keys
    // (`edited_pictures::note_decoded`).
    crate::edited_pictures::note_decoded(path, frame.shot.camera_frame);
    Ok(Input::Raw(Arc::new(frame)))
}

/// The frame at `path` developed reduced under `edit` at `turn`, up to
/// the finish; the learned masks are the caller's ([`rasters`]).
pub fn develop(
    path: &Path,
    edit: &Edit,
    turn: u8,
    lenses: Option<&greycard_lens::Database>,
) -> Result<Developed, Why> {
    develop_as(path, edit, turn, lenses, &Purpose::Reduced)
}

/// [`develop`], with the fills kept on disk read through `fills` and
/// the frame's depth `depth` given to a stage that reads it
/// ([`depth_ready`]), and a film's light read through `masks`.
pub fn develop_reading(
    path: &Path,
    edit: &Edit,
    turn: u8,
    lenses: Option<&greycard_lens::Database>,
    (fills, depth, masks): Given<'_>,
    hold: &dyn crate::walk::Hold,
) -> Result<Developed, Why> {
    walk_reduced(
        path,
        edit,
        turn,
        lenses,
        &Purpose::Reduced,
        (fills, depth, masks),
        hold,
    )
}

/// A reduced develop's hold while a frame is open in the editor, so a
/// slider moved there has the machine to itself. Between the stages of
/// its walk it gives way ([`Why::GaveWay`]): the walk holds the decoded
/// frame and its prepared copy (a GB at 61 to 100 MP), which the memory
/// account does not see, and holding them paused for as long as the
/// user edits is not worth the seconds saved. At the finish it stands
/// aside instead ([`StandAside::now`], [`Edited::stand_aside`]), paused
/// and not stopped: by then it holds only the reduced picture, and the
/// pool runs no other develop while the editor is not quiet in any
/// case (`begin`). How long it stood aside, for the line.
pub(crate) struct StandAside<'a> {
    edited: &'a Edited,
    stood_ms: std::sync::atomic::AtomicU64,
}

impl<'a> StandAside<'a> {
    pub(crate) fn new(edited: &'a Edited) -> Self {
        Self {
            edited,
            stood_ms: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Stand aside now, as before a stage.
    pub(crate) fn now(&self) {
        let stood = self.edited.stand_aside();
        self.stood_ms
            .fetch_add(stood.as_millis() as u64, Ordering::SeqCst);
    }

    /// How long it stood aside in all, in seconds.
    pub(crate) fn stood(&self) -> f64 {
        self.stood_ms.load(Ordering::SeqCst) as f64 / 1e3
    }
}

impl crate::walk::Hold for StandAside<'_> {
    fn give_way(&self, _next: &Stage) -> bool {
        self.edited.window_at_work()
    }
}

/// The reduced develop's models: none runs; a fill kept on disk is
/// read where there is a reader.
struct ReadFills<'a>(Option<&'a FillReader>, Option<&'a ReadRasters<'a>>);

/// Reads the learned masks' rasters for a picture whose full develop is
/// this size, from the mask cache alone: what a film's light is read
/// through before it prints.
pub type ReadRasters<'a> = dyn Fn((u32, u32)) -> Rasters + Sync + 'a;

/// What a reduced develop reads that something else made, each none
/// where it goes without: the fills kept on disk, the frame's depth, and
/// the masks a film's light is read through.
pub type Given<'a> = (
    Option<&'a FillReader>,
    Option<&'a crate::stages::DepthRef>,
    Option<&'a ReadRasters<'a>>,
);

impl Models for ReadFills<'_> {
    fn can_denoise(
        &mut self,
        model: &'static greycard_ai::Model,
    ) -> Result<(), crate::walk::NoLearned> {
        NoModels.can_denoise(model)
    }

    fn denoise(
        &mut self,
        model: &'static greycard_ai::Model,
        frame: &greycard_core::raw::RawFrame,
        prepared: &greycard_core::develop::Prepared,
    ) -> Result<Vec<f32>, crate::walk::NoLearned> {
        NoModels.denoise(model, frame, prepared)
    }

    fn fill(
        &mut self,
        patch: &greycard_edit::retouch::Patch,
        region: &greycard_core::develop::retouch::Region,
        picture: &WorkingImage,
    ) -> Option<crate::ai::FillValues> {
        NoModels.fill(patch, region, picture)
    }

    fn fill_read(
        &mut self,
        patch: &greycard_edit::retouch::Patch,
        region: &greycard_core::develop::retouch::Region,
        picture: &WorkingImage,
        factor: usize,
        full: (usize, usize),
        shown: Option<&crate::shown::Shown>,
    ) -> Option<crate::ai::FillValues> {
        self.0?
            .fill_read_only(patch, region, picture, factor, full, shown)
            .map(Into::into)
    }

    fn could_fill_more(
        &mut self,
        retouch: &greycard_edit::retouch::Retouch,
        picture: &WorkingImage,
    ) -> bool {
        NoModels.could_fill_more(retouch, picture)
    }

    fn rasters(
        &mut self,
        how: crate::stages::Masks,
        base: &Arc<WorkingImage>,
        patched: Option<crate::walk::Patched<'_>>,
        meta: &crate::walk::Meta,
    ) -> crate::walk::Rasters {
        NoModels.rasters(how, base, patched, meta)
    }

    fn film_rasters(
        &mut self,
        _: crate::stages::Masks,
        _: &greycard_edit::FilmLight,
        _: &Arc<WorkingImage>,
        _: Option<crate::walk::Patched<'_>>,
        meta: &crate::walk::Meta,
    ) -> crate::walk::Rasters {
        self.1.map_or_else(Rasters::new, |read| read(meta.full))
    }
}

/// The frame at `path` walked under `purpose`, the reduced develop or
/// what the models see, on the CPU and from nothing kept: the list's
/// bin and skips are the reduced develop's, and a fill not kept leaves
/// the picture without the edit.
pub fn develop_as(
    path: &Path,
    edit: &Edit,
    turn: u8,
    lenses: Option<&greycard_lens::Database>,
    purpose: &Purpose,
) -> Result<Developed, Why> {
    walk_reduced(
        path,
        edit,
        turn,
        lenses,
        purpose,
        (None, None, None),
        &NoHold,
    )
}

/// [`develop_as`], the fills read through `fills`, `depth` given to a
/// stage that reads it (none draws without it), and a film's light read
/// through `masks`.
fn walk_reduced(
    path: &Path,
    edit: &Edit,
    turn: u8,
    lenses: Option<&greycard_lens::Database>,
    purpose: &Purpose,
    (fills, depth, masks): Given<'_>,
    hold: &dyn crate::walk::Hold,
) -> Result<Developed, Why> {
    debug_assert!(
        purpose.is_reduced(),
        "the reduced develop walks Reduced or ModelsSee, whose fills are read or left out"
    );
    let started = Instant::now();
    let input = open(path).map_err(|e| {
        // A read that failed may go another time; a decode that failed
        // fails again on the same bytes.
        let read = e
            .chain()
            .any(|c| c.downcast_ref::<std::io::Error>().is_some());
        if read {
            Why::Unread(format!("{e:#}"))
        } else {
            Why::Failed(format!("{e:#}"))
        }
    })?;
    let decode = started.elapsed().as_secs_f64();
    let facts = input.facts(turn);
    let mut steps = stages(edit, purpose, &facts, lenses);
    steps.given_depth(depth);
    // Nothing is kept for a walk after this one: a kept point holds its
    // picture, and the next stage would copy it rather than change it.
    steps.steps.retain(|s| !matches!(s, Step::Keep(_)));
    let plan = plan(&steps, purpose, false);
    let walked = walk(
        &steps,
        &plan,
        &input,
        &mut Kept::new(),
        &mut ReadFills(fills, masks),
        &mut None,
        hold,
    )
    .map_err(|e| match e {
        crate::walk::Stopped::GaveWay(_) => Why::GaveWay,
        e => Why::Failed(e.to_string()),
    })?;
    if !walked.without.is_empty() {
        // The fills, the one thing a walk is without: made on the open
        // frame alone.
        return Err(Why::OnOpen(walked.without));
    }
    // The develop to the binned picture, and the rest after it, for
    // the log line.
    let to_base = steps
        .ops()
        .take_while(|s| {
            matches!(
                s,
                Stage::Prepare(_)
                    | Stage::Ca(_)
                    | Stage::Bin(_)
                    | Stage::Demosaic(..)
                    | Stage::Denoise(_)
                    | Stage::HighlightFill(_)
                    | Stage::Warp(_)
                    | Stage::IntoWorking { .. }
                    | Stage::White { .. }
                    | Stage::Orient(_)
                    | Stage::Reduce(_)
            )
        })
        .count();
    let develop = walked.seconds.iter().take(to_base).map(|t| t.seconds).sum();
    let rest = walked.seconds.iter().skip(to_base).map(|t| t.seconds).sum();
    let white = walked.meta.white_shift();
    // Let go of every other hold on the picture, so it is not copied.
    drop(input);
    let mut walked = walked;
    walked.taps.masks = None;
    let Buf::Working(image) = walked.buf else {
        unreachable!("a walk on the CPU ends at a picture in memory")
    };
    Ok(Developed {
        image: Arc::try_unwrap(image).unwrap_or_else(|a| (*a).clone()),
        full: walked.meta.full,
        bin: walked.meta.bin,
        clip_level: walked.meta.clip_level,
        guide: walked
            .taps
            .guide_for_finish()
            .unwrap_or_else(|| Arc::new(greycard_render::finish::Guide::NONE)),
        kind: walked.meta.source,
        white,
        detail: walked.taps.planes,
        camera: facts.camera(),
        own_curve: walked.meta.own_curve.clone(),
        decode,
        develop,
        rest,
    })
}

/// Whether the look the edit names is in the look directory: asked
/// before anything is decoded, since a picture without it is not kept.
pub fn look_ready(edit: &Edit) -> Result<(), Why> {
    if let greycard_edit::look::LutChoice::Named(name) = &edit.look_lut.lut
        && look_missing(edit, &greycard_edit_io::Stores::user())
    {
        return Err(Why::Without(vec![format!("the look {name}")]));
    }
    Ok(())
}

/// Whether the look the edit names is wanted and cannot be had from
/// `stores`: no table for the picture's display curve, or not in the
/// directory at all. Under a camera profile's own tone curve
/// (`ProfileTone::of`) a look that is there is never missing: a table
/// for the curve is laid on or set aside by the render, and a look with
/// none has only tables made for other curves of ours, which the
/// profile's curve sets aside too (`look::over_profile_curve`). Only a
/// look not in the directory is missing then.
pub(crate) fn look_missing(edit: &Edit, stores: &greycard_edit_io::Stores) -> bool {
    if edit.look_lut.is_off()
        || edit
            .look_lut
            .look_under(stores, edit.display_curve)
            .is_some()
    {
        return false;
    }
    let there = || {
        stores
            .looks
            .as_deref()
            .is_some_and(|dir| greycard_edit_io::looks::is_there_in(dir, &edit.look_lut))
    };
    !(greycard_render::profile_tone::ProfileTone::of(edit, stores).is_some() && there())
}

/// Whether every learned mask `edit` draws on the frame at `path` can be
/// had, asked before anything is decoded: `Why::NoModel` names the ones
/// whose model is not in the store, `Why::Masks` the ones the worker is
/// to make first.
pub fn masks_ready(ai: &mut Ai, path: &Path, edit: &Edit, turn: u8) -> Result<(), Why> {
    if !draws_learned(edit) {
        return Ok(());
    }
    let mut to_make = Vec::new();
    let mut no_model = Vec::new();
    // The frame's size as its file says it stands, read only for a Sky,
    // the one shape whose raster's width follows it: a frame the rule
    // gives the wide raster is not ready on its old narrow one.
    let mut frame = None;
    let print = crate::mask_base::print(Some(path), edit, turn, crate::mask_base::Size::Reduced);
    for a in &edit.adjustments {
        if !a.enabled || a.mask.is_empty() {
            continue;
        }
        for (_, c) in a.mask.live() {
            if !c.shape.is_learned() || !crate::ai::prompted(&c.shape) {
                continue;
            }
            let size = match &c.shape {
                greycard_edit::mask::Shape::Sky { .. } => *frame.get_or_insert_with(|| {
                    greycard_core::decode::stance_path_unmapped(path)
                        .ok()
                        .and_then(|s| s.shown_size(turn))
                        .map(|(w, h)| (w as usize, h as usize))
                }),
                _ => None,
            };
            match ai.raster_ready(path, &c.shape, turn, size, print) {
                crate::ai::Ready::Cached => {}
                crate::ai::Ready::ToMake => {
                    to_make.push(format!("{}'s {}", a.name, c.shape.name()))
                }
                crate::ai::Ready::NoModel(model) => no_model.push(format!(
                    "{}'s {}: the {model} model is not downloaded",
                    a.name,
                    c.shape.name()
                )),
            }
        }
    }
    if draws_depth(edit) {
        match ai.depth_ready(path, edit, turn, None) {
            crate::ai::Ready::Cached => {}
            crate::ai::Ready::ToMake => to_make.push("the depth map".into()),
            crate::ai::Ready::NoModel(model) => no_model.push(format!(
                "the depth map: the {model} model is not downloaded"
            )),
        }
    }
    if !no_model.is_empty() {
        return Err(Why::NoModel(no_model));
    }
    if !to_make.is_empty() {
        return Err(Why::Masks(to_make));
    }
    Ok(())
}

/// The frame's depth for a stage of `edit`'s reduced develop that reads
/// it, from the cache alone, asked before anything is decoded
/// ([`ReducedDepth`]). Not in the cache, the develop draws without what
/// reads it (the owner's decision 4: a thumbnail shows the blur only
/// once the map is cached), and its pictures are kept under a stamp
/// that says so (`edited_pictures::undepthed`), taken out when the map
/// is made, so the frame is made again with it. No model runs here.
pub fn depth_ready(ai: &mut Ai, path: &Path, edit: &Edit, turn: u8) -> ReducedDepth {
    if !crate::stages::wants_depth(edit, &Purpose::Reduced) {
        return ReducedDepth::Off;
    }
    if let Some(depth) = ai.develop_depth_cached(path, edit, turn) {
        return ReducedDepth::Given(depth);
    }
    let why = ai
        .develop_depth_missing(path, edit, turn)
        .unwrap_or_else(|| "not made yet".into());
    let wait = crate::edited_pictures::DepthWait::on(ai.develop_depth_file(path, edit, turn));
    ReducedDepth::Without(why, wait)
}

/// The frame's depth for a reduced develop ([`depth_ready`]).
#[derive(Debug)]
pub enum ReducedDepth {
    /// No stage of the edit reads it.
    Off,
    /// From the cache.
    Given(crate::stages::DepthRef),
    /// Not cached, and why: the develop draws without it, and its
    /// pictures wait on the map.
    Without(String, crate::edited_pictures::DepthWait),
}

impl ReducedDepth {
    /// The map to give the walk, if there is one.
    pub fn map(&self) -> Option<&crate::stages::DepthRef> {
        match self {
            ReducedDepth::Given(d) => Some(d),
            _ => None,
        }
    }

    /// Whether the develop goes without what reads the depth.
    pub fn without(&self) -> bool {
        matches!(self, ReducedDepth::Without(..))
    }

    /// What the pictures made without the depth wait on, if they are.
    pub fn wait(&self) -> Option<&crate::edited_pictures::DepthWait> {
        match self {
            ReducedDepth::Without(_, wait) => Some(wait),
            _ => None,
        }
    }
}

/// The learned masks `edit` draws, from the mask cache alone, for the
/// frame at `path` whose full develop is `full`. `Err` names the
/// shapes whose rasters are not cached at that aspect.
pub fn rasters(
    ai: &mut Ai,
    path: &Path,
    edit: &Edit,
    turn: u8,
    full: (u32, u32),
) -> Result<Rasters, Why> {
    let mut rasters = Rasters::new();
    if !draws_learned(edit) {
        return Ok(rasters);
    }
    let mut missing = Vec::new();
    let print = crate::mask_base::print(Some(path), edit, turn, crate::mask_base::Size::Reduced);
    for a in &edit.adjustments {
        if !a.enabled || a.mask.is_empty() {
            continue;
        }
        for (i, c) in a.mask.live() {
            if !c.shape.is_learned() || !crate::ai::prompted(&c.shape) {
                continue;
            }
            match ai.cached_raster(path, &c.shape, turn, full, print) {
                Some(raster) => {
                    rasters.insert((a.id, i), raster);
                }
                None => missing.push(format!("{}'s {}", a.name, c.shape.name())),
            }
        }
    }
    if draws_depth(edit) {
        let frame = (full.0 as usize, full.1 as usize);
        match ai.depth_cached(path, frame, edit, turn, None) {
            Some(map) => rasters.depth = Some(map),
            None => missing.push("the depth map".into()),
        }
    }
    if !missing.is_empty() {
        return Err(Why::Masks(missing));
    }
    Ok(rasters)
}

/// Whether the edit draws a learned mask at all, or a depth map: what
/// decides whether a frame's pictures can wait on the worker's masks.
pub fn draws_learned(edit: &Edit) -> bool {
    draws_depth(edit)
        || edit.adjustments.iter().any(|a| {
            a.enabled
                && a.mask
                    .live()
                    .any(|(_, c)| c.shape.is_learned() && crate::ai::prompted(&c.shape))
        })
}

/// Whether the edit draws a Depth shape, which reads the frame's depth
/// map: an adjustment switched on with one switched on.
pub fn draws_depth(edit: &Edit) -> bool {
    edit.adjustments
        .iter()
        .any(|a| a.enabled && a.mask.reads_depth())
}

/// What the pool's reduced develops share: the lens database, the
/// reader of the mask cache, the threads the develops run on, what was
/// tried and found wanting, and the roots on a network mount.
pub struct Reducer {
    /// The lens database as the worker has it; `None` while the worker
    /// has not said, then loaded here once.
    lenses: Mutex<Option<Option<Arc<greycard_lens::Database>>>>,
    /// Reads the mask cache; loads no model.
    ai: Mutex<Ai>,
    /// The develops' threads, made on the first develop and not before:
    /// every worker has a reducer, and a test suite makes a worker a
    /// test, so a pool built at once is two to eight threads a test
    /// that nothing joins, and macOS runs out of threads a thousand
    /// tests in.
    pool: OnceLock<rayon::ThreadPool>,
    /// The frames whose learned masks the worker was asked for and has
    /// not made yet, with the key they were asked under, so the ask is
    /// made once. A frame is a file and a version of it, whose line's
    /// edit is what is made.
    asked: Mutex<std::collections::HashMap<Key, u64>>,
    /// The frames, by frame and key, whose masks the worker said it made
    /// every one of: still missing after that (a raster that will not
    /// read back), the frame is not asked for again.
    masks_made: Mutex<std::collections::HashSet<(Key, u64)>>,
    /// Frames, by frame and key, whose making ended without a picture
    /// kept (a fill, a look not there, masks still to make or whose
    /// model is not there, a failed develop): not tried again under
    /// that key, or every scroll past the cell would develop the frame
    /// again for nothing. A new key is a new try; the worker making
    /// every mask, or a model fetched, lets the frame go.
    tried: Mutex<std::collections::HashSet<(Key, u64)>>,
    /// The frames waiting on a model: their masks' models are not in
    /// the store, or the worker could not make every raster. Tried again
    /// when a model is fetched.
    waiting: Mutex<std::collections::HashSet<Key>>,
    /// Frames, by frame and key, whose pictures could not be made: the
    /// tile's warning, through [`Reducer::wanted`], and when each is
    /// tried again ([`Left`]). Let go with `tried`'s entry, by the
    /// worker's masks or a fetch.
    unmade: Mutex<std::collections::HashMap<(Key, u64), Left>>,
    /// Frames, by frame and key, whose pictures are left rather than
    /// failed (`Why::aside`): the tile shows the camera's, unmarked.
    aside: Mutex<std::collections::HashSet<(Key, u64)>>,
    /// Last develop key found for each unedited tile. These frames are not
    /// in `Edited`'s map (`Edited::key_held`), and computing the key reads
    /// the file.
    tile_keys: Mutex<std::collections::HashMap<Key, u64>>,
    /// Frames whose file or sidecar could not be read on the last check.
    unreadable: Mutex<std::collections::HashSet<Key>>,
    /// Last result of [`Reducer::standing`] for each frame, returned when
    /// `Edited`'s map lock is busy.
    said: Mutex<std::collections::HashMap<Key, Standing>>,
    /// Test hook: the next develop call panics.
    #[cfg(test)]
    panics: AtomicBool,
    /// The quiet a develop waits for while a frame is open in the editor
    /// ([`begin`]): [`IDLE`], doubled each time one gives way to the
    /// window at work up to [`IDLE_MOST`], and [`IDLE`] again once one
    /// is made. Someone at work on the open frame, pausing a little
    /// longer than the last quiet between moves, would otherwise meet a
    /// develop begun at each pause and thrown away at the next move.
    quiet: Mutex<std::time::Duration>,
    /// The roots on a network mount: a frame under one is developed
    /// alone, since its read is the slow part and two at once only
    /// share the link.
    network: Mutex<Vec<PathBuf>>,
    /// How many develops were begun, for the tests and the log.
    develops: AtomicUsize,
    /// Whether its models held a WebGPU session when its lock was last
    /// let go ([`AiGuard`]), read without the lock.
    webgpu: AtomicBool,
}

/// What a frame whose pictures could not be made waits on before it is
/// tried again under the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// A read that failed, at this time: tried again past
    /// [`RETRY_FAILED`], or when the list is read again.
    Unread(Instant),
    /// A decode or develop that failed on the file as it was (its
    /// length and time): tried again when the file changes, or when the
    /// list is read again.
    Failed(Option<(u64, u64)>),
    /// A look not there, a raster that does not read back, a model run
    /// that failed: stands until the key moves, or a fetch.
    Missing,
}

/// Current status of a frame's reduced develop ([`Reducer::standing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Cached, in progress, or waiting to be requested.
    Coming,
    /// Failed (`Why::unmade`). Compare tiles show the warning badge.
    Failed,
    /// Left aside (`Why::aside`) or unreadable. Compare tiles show the
    /// camera picture without a warning badge.
    Aside,
}

/// The reducer's models on its own threads, behind their lock: the
/// worker reads whether they keep ONNX Runtime's WebGPU context alive,
/// and lets them go, without waiting on a develop of theirs.
///
/// Its lock is taken for every thumbnail's mask reads on several
/// threads, so a held lock is no sign of a session: whether it holds one
/// is the flag each release of the lock leaves ([`AiGuard`]), read
/// without the lock. A session opened under the lock counts from its
/// release; letting go still takes the lock, without waiting, so
/// nothing is pulled from under a run.
impl crate::ai::Elsewhere for Reducer {
    fn holds_webgpu(&self) -> bool {
        match self.ai.try_lock() {
            Ok(ai) => {
                let holds = ai.holds_webgpu();
                self.webgpu.store(holds, Ordering::SeqCst);
                holds
            }
            Err(_) => self.webgpu.load(Ordering::SeqCst),
        }
    }

    fn webgpu_in_use(&self) -> bool {
        self.ai.webgpu_in_use() && self.webgpu.load(Ordering::SeqCst)
    }

    fn let_go_webgpu(&self) -> bool {
        let gone = self.ai.let_go_webgpu();
        if gone {
            self.webgpu.store(false, Ordering::SeqCst);
        }
        gone
    }
}

/// The reducer's models, held: on release, whether they hold a WebGPU
/// session is left in the reducer's flag ([`Reducer`]'s `Elsewhere`).
struct AiGuard<'a> {
    ai: std::sync::MutexGuard<'a, Ai>,
    webgpu: &'a AtomicBool,
}

impl std::ops::Deref for AiGuard<'_> {
    type Target = Ai;
    fn deref(&self) -> &Ai {
        &self.ai
    }
}

impl std::ops::DerefMut for AiGuard<'_> {
    fn deref_mut(&mut self) -> &mut Ai {
        &mut self.ai
    }
}

impl Drop for AiGuard<'_> {
    fn drop(&mut self) {
        self.webgpu.store(self.ai.holds_webgpu(), Ordering::SeqCst);
    }
}

impl Reducer {
    /// How many threads the reduced develops run on: a quarter of the
    /// machine's, two at least and eight at most, one pool the develops
    /// in hand share, so the window's develop, which has the thumbnails'
    /// pool held while it runs, finds the rest free.
    pub fn threads() -> usize {
        std::env::var("GREYCARD_REDUCED_THREADS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or_else(|| {
                (std::thread::available_parallelism().map_or(2, |n| n.get()) / 4).clamp(2, 8)
            })
    }

    // Not `Default`: its models read the store, which a default should
    // not go to disk for.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_ai(Ai::new())
    }

    /// A reducer reading the mask cache and the store through `ai`.
    pub fn with_ai(ai: Ai) -> Self {
        Self {
            lenses: Mutex::new(None),
            ai: Mutex::new(ai),
            pool: OnceLock::new(),
            asked: Mutex::default(),
            masks_made: Mutex::default(),
            tried: Mutex::default(),
            waiting: Mutex::default(),
            unmade: Mutex::default(),
            aside: Mutex::default(),
            tile_keys: Mutex::default(),
            unreadable: Mutex::default(),
            said: Mutex::default(),
            #[cfg(test)]
            panics: AtomicBool::new(false),
            quiet: Mutex::new(IDLE),
            network: Mutex::default(),
            develops: AtomicUsize::new(0),
            webgpu: AtomicBool::new(false),
        }
    }

    /// The quiet a develop waits for while a frame is open in the
    /// editor ([`begin`]).
    pub fn quiet(&self) -> std::time::Duration {
        *self.quiet.lock().expect("reduced quiet")
    }

    /// The develops' pool, built on the first call.
    fn pool(&self) -> &rayon::ThreadPool {
        self.pool.get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(Self::threads())
                .thread_name(|n| format!("greycard reduced develop {n}"))
                .build()
                .expect("the reduced develops' threads")
        })
    }

    /// Whether `frame` wants the reduced develop of its pictures, under
    /// a key not tried and found wanting already, and what its thumbnail
    /// is of (`Edited::picture`; `Unmade` for a key whose making failed,
    /// the camera's for one left aside), for the tile's marks: the
    /// pool's ask after each thumbnail.
    pub fn wanted(&self, edited: &Edited, frame: &Key) -> crate::thumbpool::Wanted {
        self.wanted_at(edited, frame, Instant::now())
    }

    /// [`Reducer::wanted`] at `now`, against which a failed read's
    /// back-off is held.
    fn wanted_at(&self, edited: &Edited, frame: &Key, now: Instant) -> crate::thumbpool::Wanted {
        let (picture, key) = edited.picture(frame);
        // A tile of Compare on Developed with no edit wants the pictures
        // of its default made, its thumbnail the camera's all the same.
        let tile = picture == Picture::Camera;
        let behind = match key.filter(|_| picture == Picture::Behind) {
            Some(key) => Some(key),
            None if tile => {
                let wants = edited.tile_wants(frame);
                self.found(frame, wants);
                match wants {
                    TileWants::Made(key) => Some(key),
                    TileWants::Nothing | TileWants::Unreadable => None,
                }
            }
            // Another develop may have cached the pictures since. If held with
            // no key, keep the last cached picture and do not start a develop.
            None => {
                self.kept(frame);
                self.found(
                    frame,
                    if edited.keyless(frame) {
                        TileWants::Unreadable
                    } else {
                        TileWants::Nothing
                    },
                );
                None
            }
        };
        if picture == Picture::Behind {
            self.found(frame, TileWants::Nothing);
        }
        let Some(key) = behind else {
            return crate::thumbpool::Wanted {
                develop: false,
                picture,
            };
        };
        let at = (frame.clone(), key);
        let failed = self.unmade.lock().expect("unmade keys").get(&at).copied();
        let again = match failed {
            Some(Left::Unread(when)) => now.saturating_duration_since(when) >= RETRY_FAILED,
            Some(Left::Failed(stat)) => crate::worker::file_stat(&frame.path) != stat,
            _ => false,
        };
        match failed {
            Some(_) if again => {
                self.unmade.lock().expect("unmade keys").remove(&at);
                self.tried.lock().expect("tried keys").remove(&at);
            }
            Some(_) => {
                return crate::thumbpool::Wanted {
                    develop: false,
                    picture: if tile { picture } else { Picture::Unmade },
                };
            }
            None => {}
        }
        if self.aside.lock().expect("aside keys").contains(&at) {
            return crate::thumbpool::Wanted {
                develop: false,
                picture: Picture::Camera,
            };
        }
        crate::thumbpool::Wanted {
            develop: !edited.is_open(frame)
                && !self.tried.lock().expect("tried keys").contains(&at),
            picture,
        }
    }

    /// Status of `frame`'s reduced develop for its current key, used for
    /// Compare tile indicators. Failures under an older key are ignored.
    /// Called during draw, so this does no file I/O and returns the last
    /// known status instead of blocking if `edited` is locked.
    pub fn standing(&self, edited: &Edited, frame: &Key) -> Standing {
        let Ok(held) = edited.try_key_held(frame) else {
            let said = self.said.lock().expect("standings said");
            return said.get(frame).copied().unwrap_or(Standing::Coming);
        };
        let key = match held {
            Some(key) => key,
            None => self
                .tile_keys
                .lock()
                .expect("tile keys")
                .get(frame)
                .copied(),
        };
        let at = key.map(|key| (frame.clone(), key));
        let failed = |at| self.unmade.lock().expect("unmade keys").contains_key(at);
        let aside = |at| self.aside.lock().expect("aside keys").contains(at);
        let standing = if at.as_ref().is_some_and(failed) {
            Standing::Failed
        } else if at.as_ref().is_some_and(aside)
            || self.unreadable.lock().expect("unreadable").contains(frame)
        {
            Standing::Aside
        } else {
            Standing::Coming
        };
        self.said
            .lock()
            .expect("standings said")
            .insert(frame.clone(), standing);
        standing
    }

    /// Whether `frame`'s current edit is recorded as failed. Waits for
    /// `edited`'s lock, so not for a draw.
    pub fn failed_now(&self, edited: &Edited, frame: &Key) -> bool {
        edited.key_held(frame).flatten().is_some_and(|key| {
            let unmade = self.unmade.lock().expect("unmade keys");
            unmade.contains_key(&(frame.clone(), key))
        })
    }

    /// Record the last [`TileWants`] result for [`Reducer::standing`].
    fn found(&self, frame: &Key, wants: TileWants) {
        let mut keys = self.tile_keys.lock().expect("tile keys");
        match wants {
            TileWants::Made(key) => keys.insert(frame.clone(), key),
            _ => keys.remove(frame),
        };
        drop(keys);
        let mut unreadable = self.unreadable.lock().expect("unreadable");
        if wants == TileWants::Unreadable {
            unreadable.insert(frame.clone());
        } else {
            unreadable.remove(frame);
        }
    }

    /// Clear prior failures and aside markers for `frame` once its
    /// pictures are cached, so it can be retried if evicted later.
    fn kept(&self, frame: &Key) {
        let mut over = std::collections::HashSet::new();
        self.unmade
            .lock()
            .expect("unmade keys")
            .retain(|at, _| at.0 != *frame || !over.insert(at.clone()));
        self.aside
            .lock()
            .expect("aside keys")
            .retain(|at| at.0 != *frame || !over.insert(at.clone()));
        if !over.is_empty() {
            self.tried
                .lock()
                .expect("tried keys")
                .retain(|at| !over.contains(at));
        }
    }

    /// The list was read again: every failed read or develop is let go,
    /// to be tried on its frame's next ask. What is missing (a look, a
    /// raster) or left aside stands.
    pub fn retry_failed(&self) {
        let mut unmade = self.unmade.lock().expect("unmade keys");
        let mut tried = self.tried.lock().expect("tried keys");
        unmade.retain(|at, left| {
            let transient = *left != Left::Missing;
            if transient {
                tried.remove(at);
            }
            !transient
        });
    }

    /// The lens database the develops correct with: the worker's, or
    /// one loaded here the first time it is asked for.
    pub fn lenses(&self) -> Option<Arc<greycard_lens::Database>> {
        let mut held = self.lenses.lock().expect("reduced lenses");
        held.get_or_insert_with(|| {
            greycard_lens::Store::user()
                .ok()
                .and_then(|s| s.load())
                .map(|(db, _)| Arc::new(db))
        })
        .clone()
    }

    /// The worker's lens database, loaded or fetched: shared here so it
    /// is not loaded twice.
    pub fn set_lenses(&self, lenses: Option<Arc<greycard_lens::Database>>) {
        *self.lenses.lock().expect("reduced lenses") = Some(lenses);
    }

    /// The roots on a network mount, as the window has them now.
    pub fn set_network(&self, roots: Vec<PathBuf>) {
        *self.network.lock().expect("network roots") = roots;
    }

    /// Whether `frame` is developed alone: its file is under a root on
    /// a network mount.
    pub fn alone(&self, frame: &Key) -> bool {
        self.network
            .lock()
            .expect("network roots")
            .iter()
            .any(|root| frame.path.starts_with(root))
    }

    /// How many reduced develops were begun.
    #[cfg(any(test, feature = "testing"))]
    pub fn develops(&self) -> usize {
        self.develops.load(Ordering::SeqCst)
    }

    /// The reader of the mask cache and the store, on the folder the
    /// user chose for the models as it stands.
    fn ai(&self) -> AiGuard<'_> {
        let mut ai = self.ai.lock().expect("reduced ai");
        ai.follow_user_store();
        AiGuard {
            ai,
            webgpu: &self.webgpu,
        }
    }

    /// `frame`'s masks under `key` are to be asked of the worker; whether
    /// this is the first ask since they were last made.
    fn ask_masks(&self, frame: &Key, key: u64) -> bool {
        let mut asked = self.asked.lock().expect("asked masks");
        if asked.contains_key(frame) {
            return false;
        }
        asked.insert(frame.clone(), key);
        true
    }

    /// The worker made `frame`'s masks: every one (`all`), when the next
    /// try of the frame is a making, or not every one, when the frame
    /// stays tried under its key and waits for a model to be fetched.
    pub fn masks_done(&self, frame: &Key, all: bool) {
        let key = self.asked.lock().expect("asked masks").remove(frame);
        if all {
            if let Some(key) = key {
                self.masks_made
                    .lock()
                    .expect("masks made")
                    .insert((frame.clone(), key));
            }
            self.tried
                .lock()
                .expect("tried keys")
                .retain(|(p, _)| p != frame);
            self.unmade
                .lock()
                .expect("unmade keys")
                .retain(|(p, _), _| p != frame);
            self.aside
                .lock()
                .expect("aside keys")
                .retain(|(p, _)| p != frame);
            self.waiting.lock().expect("waiting").remove(frame);
        } else {
            // A model that ran and failed: a failure, until a fetch.
            if let Some(key) = key {
                self.unmade
                    .lock()
                    .expect("unmade keys")
                    .insert((frame.clone(), key), Left::Missing);
            }
            self.waiting.lock().expect("waiting").insert(frame.clone());
            // Clear tried entries for newer keys that only waited on these
            // masks so the current edit can run.
            if let Some(key) = key {
                let unmade = self.unmade.lock().expect("unmade keys");
                let aside = self.aside.lock().expect("aside keys");
                self.tried.lock().expect("tried keys").retain(|at| {
                    at.0 != *frame || at.1 == key || unmade.contains_key(at) || aside.contains(at)
                });
            }
        }
    }

    /// A model was fetched: every frame waiting on one is let go, to be
    /// tried again when it is next asked for. Answers them, for their
    /// cells to ask.
    pub fn models_arrived(&self) -> Vec<Key> {
        let waiting: Vec<Key> = self.waiting.lock().expect("waiting").drain().collect();
        if !waiting.is_empty() {
            self.tried
                .lock()
                .expect("tried keys")
                .retain(|(p, _)| !waiting.contains(p));
            self.masks_made
                .lock()
                .expect("masks made")
                .retain(|(p, _)| !waiting.contains(p));
            self.unmade
                .lock()
                .expect("unmade keys")
                .retain(|(p, _), _| !waiting.contains(p));
            self.aside
                .lock()
                .expect("aside keys")
                .retain(|(p, _)| !waiting.contains(p));
        }
        waiting
    }

    /// The pictures of `frame`, made by the reduced develop on the
    /// pool's threads and kept under its key: `Ok(true)` when they were,
    /// or when what the frame shows changed for another reason (its
    /// sidecar's key was not the one it was held under, and those
    /// pictures are kept, or its edit was reset), so its cell asks
    /// again. The frame's edit is read from its sidecar as the window
    /// reads it, the line of the frame's version; the open frame, a
    /// frame with no edit (but a tile of Compare on Developed, made at
    /// the edit the one-frame view opens it with) and one whose pictures
    /// are kept already are left alone.
    pub fn make(&self, edited: &Edited, frame: &Key) -> Result<bool, Why> {
        let mut key = None;
        // Record a panic as a failure so the tile shows the warning badge
        // and is not retried on every request.
        let mut made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.make_under(edited, frame, &mut key)
        }))
        .unwrap_or_else(|payload| {
            let said = greycard_gpu::panic_message(payload.as_ref());
            tracing::warn!(
                "the edit's pictures of {}: the making panicked: {said}",
                frame.said()
            );
            Err(Why::Failed(format!("the making panicked: {said}")))
        });
        // Without a key we cannot record the failure per key, which would
        // cause the tile to retry and fail in a loop.
        if key.is_none() && matches!(made, Err(Why::Failed(_))) {
            self.found(frame, TileWants::Unreadable);
            return Err(Why::NotWanted);
        }
        // The quiet the next waits for: longer after a give-way, as it
        // was once one is made.
        {
            let mut quiet = self.quiet.lock().expect("reduced quiet");
            match &made {
                Err(Why::GaveWay) => *quiet = (*quiet * 2).min(IDLE_MOST),
                Ok(_) => {
                    *quiet = IDLE;
                    self.kept(frame);
                }
                Err(_) => {}
            }
        }
        // Masks to make: asked of the worker once a key; still missing
        // once it has made every one, they never will be.
        if let (Err(Why::Masks(which)), Some(key)) = (&made, key) {
            let which = which.clone();
            made = if self
                .masks_made
                .lock()
                .expect("masks made")
                .contains(&(frame.clone(), key))
            {
                self.waiting.lock().expect("waiting").insert(frame.clone());
                Err(Why::Without(vec![format!(
                    "the masks made for it do not read back: {}",
                    which.join(", ")
                )]))
            } else if self.ask_masks(frame, key) {
                Err(Why::AskMasks(which))
            } else {
                Err(Why::Masks(which))
            };
        }
        if let (
            Err(
                Why::Failed(_)
                | Why::Unread(_)
                | Why::Without(_)
                | Why::OnOpen(_)
                | Why::Masks(_)
                | Why::AskMasks(_)
                | Why::NoModel(_),
            ),
            Some(key),
        ) = (&made, key)
        {
            self.tried
                .lock()
                .expect("tried keys")
                .insert((frame.clone(), key));
        }
        if let (Err(why), Some(key)) = (&made, key) {
            self.left(frame, key, why);
        } else if let Err(Why::NoModel(_)) = &made {
            self.waiting.lock().expect("waiting").insert(frame.clone());
        }
        made
    }

    /// Why the pictures of `frame` under `key` were not made, here or by
    /// the worker's keep of the open frame: the tile's warning, or the
    /// camera's left unmarked, until it is tried again.
    pub fn left(&self, frame: &Key, key: u64, why: &Why) {
        if why.unmade() {
            // A read may go another time, a decode once the file
            // changes; what is missing stays missing under this key.
            let left = match why {
                Why::Unread(_) => Left::Unread(Instant::now()),
                Why::Failed(_) => Left::Failed(crate::worker::file_stat(&frame.path)),
                _ => Left::Missing,
            };
            self.unmade
                .lock()
                .expect("unmade keys")
                .insert((frame.clone(), key), left);
        } else if why.aside() {
            self.aside
                .lock()
                .expect("aside keys")
                .insert((frame.clone(), key));
        }
        if let Why::NoModel(_) = why {
            self.waiting.lock().expect("waiting").insert(frame.clone());
        }
    }

    /// [`Reducer::make`], with `tried` set to the key the making was
    /// under once it is known: the one a failure is recorded under.
    fn make_under(
        &self,
        edited: &Edited,
        frame: &Key,
        tried: &mut Option<u64>,
    ) -> Result<bool, Why> {
        if edited.is_open(frame) {
            return Err(Why::Open);
        }
        if !edited.cache_on() {
            return Err(Why::NoCache);
        }
        let Shows::Edit(held) = edited.shows_tile(frame) else {
            return Err(Why::NotWanted);
        };
        *tried = Some(held);
        #[cfg(test)]
        if self.panics.swap(false, Ordering::SeqCst) {
            panic!("asked to by a test");
        }
        let path = frame.path.as_path();
        let name = frame.said();
        let hash = greycard_library::hash_file(path).map_err(|e| Why::Unread(e.to_string()))?;
        // A tile of Compare on Developed the window holds as no edit: its
        // sidecar read as the one-frame view opens it, and made at that
        // view's edit. A held tile is any held frame.
        let tile = edited.tile_fresh(frame).filter(|_| !edited.holds(frame));
        let (mut sidecar, trouble) =
            crate::edited_pictures::read_line(frame, &tile.clone().unwrap_or_default());
        // A tile's default starts from no sidecar at all, as its open
        // would; an edited frame's sidecar missing is a read that failed.
        match trouble {
            Some(greycard_edit_io::on_disk::Trouble::Missing) if tile.is_some() => {}
            Some(t) => return Err(Why::Unread(format!("its sidecar: {t:?}"))),
            None => {}
        }
        // The frame's own line: a version gone from the sidecar since
        // the frame was listed (deleted, or taken out by a join) has no
        // edit to make pictures of.
        let start = sidecar.noted_start(frame.version()).cloned();
        let Some(mut line) = sidecar.line_mut(frame.version()) else {
            edited.reset(frame, Some(&hash));
            return Err(Why::Failed("no such version in its sidecar".into()));
        };
        let line = std::mem::take(&mut *line);
        let start = start.as_ref();
        // A state whose masks wait where they were placed under another
        // turn is not the picture (§724): nothing is made of it.
        if line.ready().is_none() {
            edited.reset(frame, Some(&hash));
            return Err(Why::Failed("its masks wait on the frame's shape".into()));
        }
        // The sidecar read now has the last word on the key: the one the
        // frame was held under may be its row's, made by the index under
        // a look, a lens database or a recipe since moved, or a save may
        // have come between. The frame is settled on the sidecar's, and
        // that is what is made.
        let iso = edited.iso_of(frame);
        let key = edited.key_of(path, line.current());
        let edited_line = crate::edited_pictures::is_edited(path, line.current(), start, iso);
        if key != held && !edited_line && tile.is_some() {
            // A tile with no edit, its default's key moved since it was
            // asked (a lens database read meanwhile): made under the new.
            *tried = Some(key);
        } else if key != held {
            if !edited_line {
                tracing::info!("the edit's pictures of {name}: its edit was reset; the camera's");
                edited.reset(frame, Some(&hash));
                return Ok(true);
            }
            tracing::info!(
                "the edit's pictures of {name}: held under {held:016x}, its sidecar makes \
                 {key:016x}; made under the sidecar's"
            );
            edited.settle_key(frame, &hash, key, iso);
            *tried = Some(key);
        }
        // Kept since the frame was queued (by another frame of the same
        // content, or the open frame's develop): its cell, which showed
        // the camera's when it was queued, asks again for them.
        if edited.all_kept(&hash, key) {
            return Ok(true);
        }
        let edit = line.current();
        let turn = sidecar.turn;
        // What would keep the picture from being kept, asked before the
        // decode: the look, and the learned masks' rasters or models.
        look_ready(edit)?;
        masks_ready(&mut self.ai(), path, edit, turn)?;
        let depth = depth_ready(&mut self.ai(), path, edit, turn);
        if let ReducedDepth::Without(why, wait) = &depth {
            // Kept without it on an earlier run, and its map still not
            // made: they stand, and nothing is decoded.
            if edited.note_undepthed(&hash, key, wait) {
                return Ok(true);
            }
            tracing::info!(
                "the edit's pictures of {name}: without the depth map ({why}); kept as such"
            );
        }
        let Some(marked) = edited.mark(&hash, key, crate::edited_pictures::REDUCED_RECIPE) else {
            // Being made by another of these threads (another link to
            // the same content, a copy): its pictures are this frame's
            // too, and that making tells only its own frame's cell. We
            // wait for it, and this cell asks again whatever came of it:
            // kept, it finds them; not (that making failed, or the wait
            // ran out), this frame is not tried, so it is queued again
            // and takes the picture in hand itself, made or failed once.
            edited.wait_in_hand(
                &hash,
                key,
                crate::edited_pictures::REDUCED_RECIPE,
                IN_HAND_AT_MOST,
            );
            return Ok(true);
        };
        let lenses = self.lenses();
        let fills = self.ai().fill_reader(path);
        let started = Instant::now();
        self.develops.fetch_add(1, Ordering::SeqCst);
        let aside = StandAside::new(edited);
        if edited.window_at_work() {
            return Err(Why::GaveWay);
        }
        // The decode and the develop at full size: on the pool, at the
        // memory gate, its place given up as the develop gives way, when
        // the window goes to work (or the pool stops). Held until the
        // binned picture is had; the finish works on that, a quarter of
        // the frame.
        let room = crate::decode_gate::enter(
            || crate::decode_gate::raw_cost_of(path),
            &format!("the edit's pictures of {name}"),
            &|| edited.window_at_work(),
        )
        .map_err(|_| Why::GaveWay)?;
        // The masks a film's light is read through, and why not where one
        // is not kept: the print is without it then, and not the edit's.
        let missed = Mutex::new(None);
        let read = |full: (u32, u32)| {
            rasters(&mut self.ai(), path, edit, turn, full).unwrap_or_else(|why| {
                *missed.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
                Rasters::new()
            })
        };
        let developed = self.pool().install(|| {
            develop_reading(
                path,
                edit,
                turn,
                lenses.as_deref(),
                (fills.as_ref(), depth.map(), Some(&read)),
                &aside,
            )
        })?;
        drop(room);
        if let Some(why) = missed.into_inner().unwrap_or_else(|e| e.into_inner()) {
            return Err(why);
        }
        // The corners past the picture's edge are made on the open frame
        // alone, as its fills are.
        let (w, h) = (developed.full.0 as usize, developed.full.1 as usize);
        if let Ok(Some(_)) =
            greycard_render::edges::Reach::of(&edit.geometry, w, h, developed.camera)
        {
            return Err(Why::OnOpen(vec!["the corners".into()]));
        }
        let rasters = rasters(&mut self.ai(), path, edit, turn, developed.full)?;
        // The edit may have moved while the develop ran. A frame opened
        // meanwhile keeps this picture all the same, its key read from
        // its sidecar: the open frame's develop makes its own in its
        // place when it lands.
        if edited.shows_tile(frame) != Shows::Edit(key) {
            return Err(Why::Stale);
        }
        let finish = crate::edited_pictures::Finish {
            edit: edit.clone(),
            turn,
            source: (developed.image.width as u32, developed.image.height as u32),
            full: developed.full,
            rasters,
            clip_level: developed.clip_level,
            guide: Some(developed.guide.clone()),
            kind: developed.kind,
            white: developed.white.clone(),
            detail: developed.detail.clone(),
            camera: developed.camera,
            edges: None,
            own_curve: developed.own_curve.clone(),
        };
        aside.now();
        let made = self
            .pool()
            .install(|| crate::edited_pictures::make(&developed.image, &finish))
            .map_err(|e| Why::Failed(e.to_string()))?;
        let making = started.elapsed().as_secs_f64()
            - developed.decode
            - developed.develop
            - developed.rest
            - aside.stood();
        let stood = match aside.stood() {
            s if s > 0.0 => format!(", stood aside for the window {:.0} ms", s * 1e3),
            _ => String::new(),
        };
        let kept = edited
            .store_reduced_as(&hash, key, &made, &marked, depth.wait())
            .map_err(|e| Why::Failed(e.to_string()))?;
        drop(marked);
        match kept {
            Some(kept) => tracing::info!(
                "the edit's pictures of {name}, reduced: {}x{} by {} in {:.0} ms (decoded in \
                 {:.0} ms, developed to {}x{} in {:.0} ms, lens and detail in {:.0} ms, finished \
                 in {:.0} ms{stood}); {} KB kept",
                developed.full.0,
                developed.full.1,
                developed.bin,
                started.elapsed().as_secs_f64() * 1e3,
                developed.decode * 1e3,
                developed.image.width,
                developed.image.height,
                developed.develop * 1e3,
                developed.rest * 1e3,
                making * 1e3,
                kept / 1024,
            ),
            None => tracing::info!(
                "the edit's pictures of {name}, reduced: the open frame's develop kept its own \
                 meanwhile, or the file was written over; these are let go"
            ),
        }
        // Kept or let go, the cell asks again: it finds them, or, the
        // file written over, is queued again and made of the new bytes.
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    /// Thumbnails being reduced hold the reducer's lock for their mask
    /// reads: a frame left short of memory meanwhile still lets the
    /// remove's sessions go (Remove, not Blocked), since the reducer's
    /// models hold no WebGPU session. Where they hold one, its flag says
    /// so through the lock, and the remove's are kept.
    #[test]
    fn thumbnails_being_reduced_do_not_keep_the_remove_held() {
        use crate::ai::{Ai, Elsewhere, Moment, give_back_unified};
        use crate::memory::Beside;
        const GIB: u64 = 1 << 30;
        let short = Some(Beside {
            room: 4 * GIB,
            during: GIB,
            need: 2 * GIB,
            shelf: 0,
        });
        let open = || {
            let mut ai = Ai::for_test(
                greycard_ai::Store::at("no-store"),
                vec![greycard_ai::Provider::WebGpu],
            );
            ai.unet_by_test = Some((1024, 5 * GIB));
            ai.set_removes_ran_by_test(true);
            ai
        };
        for holds in [false, true] {
            let mut models = Ai::for_test(greycard_ai::Store::at("no-store"), Vec::new());
            models.freed_by_test = if holds { GIB } else { 0 };
            let reducer = Arc::new(Reducer::with_ai(models));
            // A mask read, its lock let go: the flag left.
            drop(reducer.ai());
            let mut ai = open();
            ai.set_elsewhere(vec![reducer.clone() as Arc<dyn Elsewhere>]);
            // A thumbnail's mask reads under way.
            let reading = reducer.ai();
            assert_eq!(reducer.holds_webgpu(), holds);
            let gave = give_back_unified(&mut [&mut ai], short, Moment::Left(None));
            drop(reading);
            assert_eq!(gave, !holds, "holds {holds}");
            assert_eq!(ai.unet_by_test.is_none(), !holds, "holds {holds}");
        }
    }

    /// A look whose tables are all made for another display curve of
    /// ours is set aside under a camera profile's own tone curve, not
    /// missing: the export does not report it and the reduced develop
    /// keeps its pictures. Without the switch it is missing, and a look
    /// not in the directory is missing either way.
    #[test]
    fn a_look_set_aside_under_the_profiles_curve_is_not_missing() {
        use greycard_edit::camera::ProfileChoice;
        use greycard_edit::look::{LookLut, LutChoice};
        let dir = std::env::temp_dir().join(format!(
            "greycard-look-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (profiles, looks) = (dir.join("profiles"), dir.join("looks"));
        std::fs::create_dir_all(&profiles).unwrap();
        std::fs::create_dir_all(&looks).unwrap();
        std::fs::write(
            profiles.join("Curved.dcp"),
            greycard_core::testing::dcp::synthetic(),
        )
        .unwrap();
        // Fitted under AgX only: no table for per channel.
        std::fs::write(
            looks.join("Fitted.agx.cube"),
            "# display_curve: agx\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
        )
        .unwrap();
        let stores = greycard_edit_io::Stores {
            profiles: Some(profiles),
            looks: Some(looks),
        };
        let mut edit = Edit::default();
        edit.camera.choose(ProfileChoice::Named("Curved".into()));
        edit.look_lut = LookLut {
            enabled: true,
            lut: LutChoice::Named("Fitted".into()),
            strength: 1.0,
        };
        assert!(look_missing(&edit, &stores), "no table for per channel");
        edit.camera.tone_curve = true;
        assert!(!look_missing(&edit, &stores), "set aside");
        edit.look_lut.lut = LutChoice::Named("Gone".into());
        assert!(look_missing(&edit, &stores), "not in the directory");
        edit.look_lut.enabled = false;
        assert!(!look_missing(&edit, &stores), "switched off");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A reducer makes no threads until its first develop: a suite of
    /// a thousand tests makes a worker, and so a reducer, in each.
    #[test]
    fn a_reducer_has_no_pool_until_it_develops() {
        let r = Reducer::new();
        assert!(r.pool.get().is_none());
        let _ = r.pool();
        assert!(r.pool.get().is_some());
    }
    use super::*;

    /// The kept pictures of an edited frame are finished at its body's
    /// baseline, as the open frame and its export are.
    #[test]
    fn the_reduced_develop_carries_the_body_s_baseline() {
        let dir = scratch("baseline");
        let at = |name: &str, (make, model): (&str, &str)| {
            let path = dir.join(name);
            crate::testing::linear_dng(&path, 96, 64, make, model);
            develop(&path, &Edit::default(), 0, None)
                .expect("it develops")
                .kind
        };
        let b = greycard_edit::baseline::for_body(Some("Fujifilm GFX 100S II"));
        assert_eq!(
            at("gfx.dng", crate::testing::GFX),
            greycard_render::finish::Source::Scene(greycard_render::finish::Baseline::of_stops(b))
        );
        assert_eq!(
            at("r5.dng", ("Canon", "Canon EOS R5 Mark II")),
            greycard_render::finish::Source::SCENE
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A Fill patch refuses the reduced develop, whose fills its model
    /// does not make, and the picture is not kept; what the models see
    /// leaves the retouch out, so the same edit develops for them.
    #[test]
    fn a_fill_refuses_the_reduced_develop_but_not_the_models_picture() {
        let dir = scratch("fill-refused");
        let path = dir.join("frame.dng");
        crate::testing::linear_dng(&path, 96, 64, "Canon", "Canon EOS R5");
        let mut edit = Edit::default();
        edit.retouch.patches.push(greycard_edit::retouch::Patch {
            id: 1,
            method: greycard_edit::retouch::Method::Fill,
            points: vec![[0.5, 0.3]],
            radius: 0.05,
            ..Default::default()
        });
        let reduced = develop_as(&path, &edit, 0, None, &crate::stages::Purpose::Reduced);
        assert!(
            matches!(reduced, Err(Why::OnOpen(ref w)) if w.len() == 1),
            "{:?}",
            reduced.err()
        );
        assert!(develop_as(&path, &edit, 0, None, &crate::stages::Purpose::ModelsSee).is_ok());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame whose crop's corners are to be filled is left to its open,
    /// and one whose are written black is made.
    #[test]
    fn the_corners_refuse_the_reduced_develop() {
        let dir = scratch("corners-refused");
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(greycard_ai::Store::at(dir.join("m"))));
        for fill in [true, false] {
            let mut edit = Edit::for_picture();
            edit.geometry.angle = 8.0;
            edit.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.0, 0.0, 1.0, 1.0]));
            edit.geometry.past_edge = true;
            edit.geometry.fill_edge = fill;
            let name = format!("corners-{fill}.png");
            let (frame, edited) = frame(&dir, &name, &edit, None);
            let made = reducer.make(&edited, &frame);
            if fill {
                assert!(matches!(made, Err(Why::OnOpen(ref w)) if w == &["the corners"]));
            } else {
                assert!(matches!(made, Ok(true)), "{made:?}");
            }
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A fill the full develop kept on disk is read by the reduced
    /// develop, and its picture is the edit's; before it was kept, the
    /// develop is without it.
    #[test]
    fn the_reduced_develop_reads_a_fill_kept() {
        struct Making<'a>(&'a mut Ai);
        impl Models for Making<'_> {
            fn can_denoise(
                &mut self,
                m: &'static greycard_ai::Model,
            ) -> Result<(), crate::walk::NoLearned> {
                NoModels.can_denoise(m)
            }
            fn denoise(
                &mut self,
                m: &'static greycard_ai::Model,
                f: &greycard_core::raw::RawFrame,
                p: &greycard_core::develop::Prepared,
            ) -> Result<Vec<f32>, crate::walk::NoLearned> {
                NoModels.denoise(m, f, p)
            }
            fn fill(
                &mut self,
                patch: &greycard_edit::retouch::Patch,
                region: &greycard_core::develop::retouch::Region,
                picture: &WorkingImage,
            ) -> Option<crate::ai::FillValues> {
                self.0
                    .fill(patch, region, picture)
                    .ok()
                    .map(|(d, _)| d.into())
            }
            fn could_fill_more(
                &mut self,
                _: &greycard_edit::retouch::Retouch,
                _: &WorkingImage,
            ) -> bool {
                false
            }
            fn rasters(
                &mut self,
                how: crate::stages::Masks,
                base: &Arc<WorkingImage>,
                patched: Option<crate::walk::Patched<'_>>,
                meta: &crate::walk::Meta,
            ) -> crate::walk::Rasters {
                NoModels.rasters(how, base, patched, meta)
            }
        }
        let dir = scratch("fill-read");
        let path = dir.join("frame.dng");
        crate::testing::linear_dng(&path, 96, 64, "Canon", "Canon EOS R5");
        let mut edit = Edit::default();
        edit.retouch.patches.push(greycard_edit::retouch::Patch {
            id: 1,
            method: greycard_edit::retouch::Method::Fill,
            points: vec![[0.5, 0.3]],
            radius: 0.05,
            ..Default::default()
        });
        let mut ai = Ai::for_test_on_disk(greycard_ai::Store::at(dir.join("models")));
        ai.fill_by_test = Some(0.6);
        ai.forget(Some(path.clone()));
        let reader = ai.fill_reader(&path).expect("a reader on disk");
        assert!(matches!(
            develop_reading(&path, &edit, 0, None, (Some(&reader), None, None), &NoHold),
            Err(Why::OnOpen(_))
        ));
        // The full develop makes the fill and keeps it.
        let input = open(&path).unwrap();
        let purpose = Purpose::Export(Box::default());
        let steps = stages(&edit, &purpose, &input.facts(0), None);
        let plan = plan(&steps, &purpose, false);
        let full = walk(
            &steps,
            &plan,
            &input,
            &mut Kept::new(),
            &mut Making(&mut ai),
            &mut None,
            &NoHold,
        )
        .expect("the full develop");
        assert!(full.without.is_empty());
        let read = develop_reading(&path, &edit, 0, None, (Some(&reader), None, None), &NoHold)
            .expect("the fill read");
        // The hole is the fill's, the patch's point (in units of the
        // width) at its center.
        let w = read.image.width;
        let at = ((w * 3 / 10) * w + w / 2) * 3;
        assert!(
            (read.image.data[at] - 0.6).abs() < 0.05,
            "{}",
            read.image.data[at]
        );
        // With no reader, as before.
        assert!(develop(&path, &edit, 0, None).is_err());
        crate::testing::remove_dir_retry(&dir);
    }

    /// While editing, nothing begins until the window has been quiet
    /// for the idle time, and the pool is told when to look again;
    /// culling and browsing are not held.
    #[test]
    fn while_editing_nothing_begins_until_the_window_is_idle() {
        let ms = std::time::Duration::from_millis;
        assert_eq!(
            begin(8, true, ms(200), IDLE, None),
            (0, Some(IDLE - ms(200)))
        );
        assert_eq!(begin(8, true, IDLE, IDLE, None), (1, None));
        assert_eq!(begin(8, false, ms(0), IDLE, None), (2, None));
        assert_eq!(begin(2, false, ms(0), IDLE, None), (1, None));
    }

    #[test]
    fn two_at_once_on_a_machine_with_four_threads_and_one_while_editing() {
        assert_eq!(at_once(2, false), 1);
        assert_eq!(at_once(3, false), 1);
        assert_eq!(at_once(4, false), 2);
        assert_eq!(at_once(8, false), 2);
        assert_eq!(at_once(8, true), 1, "a frame open in the editor");
        assert_eq!(at_once(2, true), 1);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-reduced-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A reduced develop of another frame while one is open in the
    /// editor gives way to the window at work (a slider's preview on the
    /// card and the machine it shares): before its decode, and between
    /// the stages of its walk, letting go of what it holds, and nothing
    /// is marked tried, so the same frame is made once the window has
    /// rested for [`IDLE`].
    #[test]
    fn a_reduced_develop_gives_way_while_the_window_is_at_work() {
        let dir = scratch("aside");
        let mut warm = Edit::for_picture();
        warm.light.exposure = 1.0;
        let (frame, edited) = frame(&dir, "aside.png", &warm, None);
        edited.set_open(Some(Key::file(dir.join("open.png"))));
        edited.touch();
        let reducer = Reducer::new();
        assert!(
            matches!(reducer.make(&edited, &frame), Err(Why::GaveWay)),
            "before its decode"
        );
        // Each give-way doubles the quiet the next waits for.
        assert_eq!(reducer.quiet(), IDLE * 2);
        assert!(matches!(reducer.make(&edited, &frame), Err(Why::GaveWay)));
        assert_eq!(reducer.quiet(), IDLE * 4);
        // Part way: the walk of a raw asks before each stage.
        let raw = dir.join("aside.dng");
        crate::testing::linear_dng(&raw, 600, 400, "Test", "Cam");
        let aside = StandAside::new(&edited);
        let read = develop_reading(&raw, &warm, 0, None, (None, None, None), &aside);
        assert!(matches!(read, Err(Why::GaveWay)), "{:?}", read.map(|_| ()));
        let hash = greycard_library::hash_file(&frame.path).unwrap();
        let key = edited.key_of(&frame.path, &warm);
        assert!(!edited.all_kept(&hash, key));
        // Rested: made.
        std::thread::sleep(IDLE);
        assert!(!edited.window_at_work());
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert!(edited.all_kept(&hash, key));
        assert_eq!(reducer.quiet(), IDLE, "made: the quiet as it was");
        crate::testing::remove_dir_retry(&dir);
    }

    /// While a frame is open, none begins until the editor has been
    /// quiet for the quiet asked, a count fixed for a measurement
    /// included: a develop begun sooner would give way at once, and its
    /// cell ask again at once, for as long as the editor is at work.
    #[test]
    fn none_begins_before_the_quiet_asked_a_fixed_count_included() {
        let short = std::time::Duration::from_millis(100);
        for fixed in [None, Some(3)] {
            assert_eq!(
                begin(4, true, short, IDLE, fixed),
                (0, Some(IDLE - short)),
                "{fixed:?}"
            );
            assert_eq!(
                begin(4, true, IDLE, IDLE * 2, fixed),
                (0, Some(IDLE)),
                "{fixed:?}, a longer quiet after a give-way"
            );
        }
        assert_eq!(begin(4, true, IDLE, IDLE, Some(3)), (3, None));
        assert_eq!(begin(4, false, short, IDLE * 2, Some(3)), (3, None));
        assert_eq!(begin(4, true, IDLE, IDLE, None).1, None);
    }

    /// At its finish, holding only the reduced picture, a reduced develop
    /// stands aside for the window rather than give way: it waits until
    /// the editor has been quiet for [`IDLE`], and not at all with no
    /// frame open.
    #[test]
    fn standing_aside_waits_for_the_window_to_rest() {
        let dir = scratch("stand");
        let (_, edited) = frame(&dir, "stand.png", &Edit::for_picture(), None);
        edited.touch();
        let aside = StandAside::new(&edited);
        aside.now();
        assert_eq!(aside.stood(), 0.0, "no frame open");
        edited.set_open(Some(Key::file(dir.join("open.png"))));
        let touched = Instant::now();
        edited.touch();
        aside.now();
        assert!(touched.elapsed() >= IDLE);
        assert!(aside.stood() > 0.0);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A version of a frame is a frame of its own to the reduced develop:
    /// held by its own frame, its line's edit read from the sidecar and
    /// its pictures made and kept under that edit's key, while the
    /// file's own frame, at the default, shows the camera's.
    #[test]
    fn a_version_s_line_is_developed_by_its_own_frame() {
        let dir = scratch("version");
        let (file, edited) = frame(&dir, "pair.png", &Edit::for_picture(), None);
        let mut sidecar = greycard_edit::Sidecar::load_as_file(&file.path)
            .unwrap()
            .unwrap();
        let mut warm = Edit::for_picture();
        warm.light.exposure = 1.0;
        let id = sidecar.new_version(None, Some("Warm")).unwrap();
        sidecar.line_mut(Some(&id)).unwrap().record(warm.clone());
        sidecar.save(&file.path).unwrap();
        let version = Key::of(&file.path, Some(&id));
        edited.note_all([
            (file.clone(), false, None, None),
            (version.clone(), true, None, None),
        ]);
        let reducer = Reducer::new();
        assert!(
            !reducer.wanted(&edited, &file).develop,
            "the file's own has no edit"
        );
        assert!(reducer.wanted(&edited, &version).develop);
        assert!(matches!(reducer.make(&edited, &version), Ok(true)));
        let hash = greycard_library::hash_file(&file.path).unwrap();
        let key = edited.key_of(&version.path, &warm);
        assert!(
            edited.all_kept(&hash, key),
            "the version's pictures, under its key"
        );
        assert_eq!(edited.shows(&version), Shows::Edit(key));
        assert_eq!(edited.shows(&file), Shows::Camera, "the file's own, apart");
        assert!(
            edited.lookup(&hash, 128, Shows::Edit(key)).is_some(),
            "found by the version's key"
        );
        assert!(!reducer.wanted(&edited, &version).develop, "kept");
        // The version gone from the sidecar: nothing to make, and the
        // frame is let go.
        sidecar.delete_version(&id);
        sidecar.save(&file.path).unwrap();
        edited.note(&version, true, None, None);
        assert!(matches!(
            reducer.make(&edited, &version),
            Err(Why::NotWanted) | Err(Why::Failed(_))
        ));
        assert_eq!(edited.shows(&version), Shows::Camera);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame with no edit, shown as a tile of Compare on Developed, is
    /// made at the edit the one-frame view opens it with and kept under
    /// that edit's key, the key the one-frame view's own pictures are
    /// kept under; its thumbnail stays the camera's, nothing is written
    /// beside it, and once it is a tile no longer nothing is wanted. An
    /// edited tile shows its own edit as before.
    #[test]
    fn a_tile_with_no_edit_is_made_at_the_edit_it_opens_with() {
        let dir = scratch("tile");
        let (edited_frame, edited) = frame(&dir, "edited.png", &Edit::for_picture(), None);
        let path = dir.join("plain.png");
        std::fs::copy(&edited_frame.path, &path).unwrap();
        let plain = Key::file(&path);
        edited.note_all([(plain.clone(), false, None, None)]);
        let reducer = Reducer::new();
        assert!(!reducer.wanted(&edited, &plain).develop, "not a tile");
        let fresh = greycard_edit_io::on_disk::Fresh::default();
        edited.set_tiles([(plain.clone(), fresh.clone())]);
        // What the window's open reads for it.
        let opens = greycard_library::held::from_nothing(
            &path,
            &fresh,
            greycard_edit_io::on_disk::Lift::Read,
        )
        .sidecar
        .line
        .current()
        .clone();
        let key = edited.key_of(&path, &opens);
        assert_eq!(edited.shows(&plain), Shows::Camera);
        assert_eq!(edited.shows_tile(&plain), Shows::Edit(key));
        let wanted = reducer.wanted(&edited, &plain);
        assert!(wanted.develop);
        assert_eq!(wanted.picture, Picture::Camera, "its thumbnail's");
        assert!(matches!(reducer.make(&edited, &plain), Ok(true)));
        let hash = greycard_library::hash_file(&path).unwrap();
        assert!(edited.all_kept(&hash, key), "made under the open's key");
        assert!(
            edited
                .lookup(&hash, crate::edited_pictures::BIG, Shows::Edit(key))
                .is_some(),
            "found by the tile"
        );
        assert!(!reducer.wanted(&edited, &plain).develop, "kept");
        assert_eq!(edited.picture(&plain), (Picture::Camera, None));
        assert!(!edited.holds(&plain), "not held as edited");
        let beside: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("plain"))
            .collect();
        assert_eq!(beside, ["plain.png"], "nothing written beside it");
        // An edited tile: its own edit's key, as before.
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        greycard_edit::Sidecar {
            line: greycard_edit::Line::of(bright.clone(), 0).unwrap(),
            ..Default::default()
        }
        .save(&edited_frame.path)
        .unwrap();
        edited.note(&edited_frame, true, None, None);
        edited.set_tiles([
            (plain.clone(), fresh.clone()),
            (edited_frame.clone(), fresh),
        ]);
        let own = edited.key_of(&edited_frame.path, &bright);
        assert_eq!(edited.shows_tile(&edited_frame), Shows::Edit(own));
        assert_eq!(edited.shows(&edited_frame), Shows::Edit(own));
        // No longer a tile.
        edited.set_tiles([]);
        assert_eq!(edited.shows_tile(&plain), Shows::Camera);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A held tile whose sidecar was reset to the default, or deleted,
    /// before the window read it again: as any held frame, reset to the
    /// camera's, or failed as unread; never made at its default here.
    #[test]
    fn a_held_tile_reset_or_deleted_on_disk_is_as_any_held_frame() {
        let dir = scratch("held-tile");
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let (frame, edited) = frame(&dir, "held.png", &bright, None);
        let fresh = greycard_edit_io::on_disk::Fresh::default();
        edited.set_tiles([(frame.clone(), fresh)]);
        let key = edited.key_of(&frame.path, &bright);
        assert_eq!(edited.shows_tile(&frame), Shows::Edit(key));
        // Reset on disk under the window.
        greycard_edit::Sidecar {
            line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
            ..Default::default()
        }
        .save(&frame.path)
        .unwrap();
        edited.settle_key(&frame, "stale", key, None);
        let reducer = Reducer::new();
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert!(!edited.holds(&frame), "reset to the camera's");
        // Deleted on disk under the window.
        edited.note(&frame, true, None, Some(key));
        edited.settle_key(&frame, "stale", key, None);
        for p in std::fs::read_dir(&dir).unwrap() {
            let p = p.unwrap().path();
            if p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("held.png.")
            {
                std::fs::remove_file(p).unwrap();
            }
        }
        assert!(matches!(reducer.make(&edited, &frame), Err(Why::Unread(_))));
        assert!(edited.holds(&frame), "still held");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A raw tile with no edit is keyed at the edit its open starts with
    /// by the window's settings: the lens section as `Fresh` says.
    #[test]
    fn a_raw_tile_with_no_edit_takes_the_window_s_fresh() {
        let dir = scratch("raw-tile");
        let path = dir.join("raw.dng");
        crate::testing::linear_dng(&path, 64, 48, "Test", "Cam");
        let cache: crate::worker::ThumbCache =
            Arc::new(Mutex::new(Some(greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            ))));
        let edited = Edited::new(cache);
        let raw = Key::file(&path);
        let opens = |fresh: &_| {
            greycard_library::held::from_nothing(
                &path,
                fresh,
                greycard_edit_io::on_disk::Lift::Read,
            )
            .sidecar
            .line
            .current()
            .clone()
        };
        for lens in [true, false] {
            let fresh = greycard_edit_io::on_disk::Fresh::lens(lens);
            edited.set_tiles([(raw.clone(), fresh.clone())]);
            let key = edited.key_of(&path, &opens(&fresh));
            assert_eq!(edited.shows_tile(&raw), Shows::Edit(key), "lens {lens}");
        }
        let on = greycard_edit_io::on_disk::Fresh::lens(true);
        let off = greycard_edit_io::on_disk::Fresh::lens(false);
        assert_ne!(
            edited.key_of(&path, &opens(&on)),
            edited.key_of(&path, &opens(&off)),
            "the two starts key apart"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// Two copies of one picture. One whose making finds the other's
    /// picture in hand waits for it, and has its cell ask again whatever
    /// came of it: here that making failed and kept nothing, and the copy
    /// is not left on the camera's but takes the picture itself next.
    /// Two whose look is missing both settle tried, neither waiting.
    #[test]
    fn a_copy_waits_for_the_other_s_making_and_asks_again_whatever_came_of_it() {
        let dir = scratch("copies");
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let (a, edited) = frame(&dir, "a.png", &bright, None);
        let b_path = dir.join("b.png");
        std::fs::copy(&a.path, &b_path).unwrap();
        let save = |path: &Path, edit: &Edit| {
            greycard_edit::Sidecar {
                line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
                ..Default::default()
            }
            .save(path)
            .unwrap();
        };
        save(&b_path, &bright);
        let b = Key::file(&b_path);
        edited.note_all([(a.clone(), true, None, None), (b.clone(), true, None, None)]);
        let reducer = Reducer::new();
        let hash = greycard_library::hash_file(&a.path).unwrap();
        let key = edited.key_of(&a.path, &bright);
        assert_eq!(key, edited.key_of(&b.path, &bright), "one picture");
        // Another making holds the picture, and ends with nothing kept.
        let held = edited
            .mark(&hash, key, crate::edited_pictures::REDUCED_RECIPE)
            .unwrap();
        let waited = std::thread::scope(|s| {
            let copy = s.spawn(|| reducer.make(&edited, &b));
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert!(!copy.is_finished(), "waits for the making in hand");
            drop(held);
            copy.join().unwrap()
        });
        assert!(matches!(waited, Ok(true)), "asks again: {waited:?}");
        assert!(
            reducer.wanted(&edited, &b).develop,
            "not tried: queued again"
        );
        assert!(matches!(reducer.make(&edited, &b), Ok(true)), "made");
        assert!(edited.all_kept(&hash, key));
        assert!(!reducer.wanted(&edited, &a).develop, "the other copy's too");
        // A look not in the directory, on both: each fails once.
        let mut lost = bright.clone();
        lost.look_lut = greycard_edit::LookLut {
            enabled: true,
            lut: greycard_edit::look::LutChoice::Named("Not here at all".into()),
            strength: 1.0,
        };
        for f in [&a, &b] {
            save(&f.path, &lost);
            edited.note(f, true, None, None);
        }
        let started = Instant::now();
        let (x, y) = std::thread::scope(|s| {
            let x = s.spawn(|| reducer.make(&edited, &a));
            let y = s.spawn(|| reducer.make(&edited, &b));
            (x.join().unwrap(), y.join().unwrap())
        });
        assert!(
            matches!(x, Err(Why::Without(_))) && matches!(y, Err(Why::Without(_))),
            "{x:?} {y:?}"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert!(
            !reducer.wanted(&edited, &a).develop && !reducer.wanted(&edited, &b).develop,
            "both settled"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file written over past its hashed head at the same length (the
    /// same hash, the same key) while a making of the old bytes is in
    /// hand: that making keeps nothing when it lands, the frame's own
    /// making waiting on it adopts nothing and asks again, and the
    /// picture then kept is of the new bytes.
    #[test]
    fn a_making_of_bytes_written_over_keeps_nothing_and_its_waiter_makes_anew() {
        use crate::edited_pictures::{BIG, Made, REDUCED_RECIPE};
        let dir = scratch("written-over");
        // An uncompressed TIFF, its bottom half past the hashed head.
        let write = |path: &Path, bottom: u8| {
            image::RgbImage::from_fn(600, 400, |_, y| {
                image::Rgb([if y < 200 { 80 } else { bottom }; 3])
            })
            .save_with_format(path, image::ImageFormat::Tiff)
            .unwrap();
        };
        let mut bright = Edit::for_picture();
        bright.light.exposure = 0.5;
        let (a, edited) = frame(&dir, "a.tif", &bright, None);
        write(&a.path, 25);
        let hash = greycard_library::hash_file(&a.path).unwrap();
        let key = edited.key_of(&a.path, &bright);
        let reducer = Reducer::new();
        let mean = |t: &greycard_library::thumbs::Thumb| {
            t.rgb.iter().map(|&v| f64::from(v)).sum::<f64>() / t.rgb.len() as f64
        };
        let kept = |size: u32| edited.lookup(&hash, size, Shows::Edit(key));
        // The old bytes' pictures, made and read back: what a making in
        // hand of them would land.
        assert!(matches!(reducer.make(&edited, &a), Ok(true)));
        let old = Made {
            big: kept(BIG).unwrap(),
            thumbs: crate::made::MADE
                .iter()
                .map(|&s| (s, kept(s).unwrap()))
                .collect(),
        };
        let dark = mean(&old.big);
        // A making of the old bytes in hand, and the file written over.
        let marked = edited.mark(&hash, key, REDUCED_RECIPE).expect("free");
        write(&a.path, 200);
        assert_eq!(greycard_library::hash_file(&a.path).unwrap(), hash);
        assert!(edited.content_rewritten(&hash) > 0);
        assert!(!edited.all_kept(&hash, key));
        let waited = std::thread::scope(|s| {
            let own = s.spawn(|| reducer.make(&edited, &a));
            while edited.waiting_in_hand() == 0 {
                assert!(!own.is_finished(), "waits on the making in hand");
                std::thread::yield_now();
            }
            // The making lands: nothing of the old bytes is kept.
            assert!(
                edited
                    .store_reduced(&hash, key, &old, &marked)
                    .unwrap()
                    .is_none()
            );
            drop(marked);
            own.join().unwrap()
        });
        assert!(matches!(waited, Ok(true)), "asks again: {waited:?}");
        assert!(!edited.all_kept(&hash, key), "adopted nothing");
        assert!(reducer.wanted(&edited, &a).develop, "queued again");
        assert!(matches!(reducer.make(&edited, &a), Ok(true)));
        assert!(edited.all_kept(&hash, key));
        let new = mean(&kept(BIG).unwrap());
        assert!(
            new > dark + 30.0,
            "of the new bytes: {dark:.1} then {new:.1}"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A decode that failed wears the warning and is not tried again on
    /// a timer, the same bytes failing the same way, but is when the file
    /// changes or the list is read again. A look not in the directory is
    /// tried again under none of these.
    #[test]
    fn a_failed_decode_is_tried_again_when_the_file_changes_or_a_new_list() {
        let dir = scratch("failed-decode");
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let (frame, edited) = frame(&dir, "f.png", &bright, None);
        // Its content unreadable as a picture: the decode fails.
        std::fs::write(&frame.path, b"not a picture at all").unwrap();
        let reducer = Reducer::new();
        let state = |now: Instant| {
            let w = reducer.wanted_at(&edited, &frame, now);
            (w.develop, w.picture)
        };
        let later = Instant::now() + 10 * RETRY_FAILED;
        assert_eq!(state(Instant::now()), (true, Picture::Behind));
        assert!(matches!(reducer.make(&edited, &frame), Err(Why::Failed(_))));
        assert_eq!(state(Instant::now()), (false, Picture::Unmade), "failed");
        assert_eq!(state(later), (false, Picture::Unmade), "no timer");
        // Written again: another file, tried again.
        std::fs::write(&frame.path, b"not a picture at all, still").unwrap();
        assert_eq!(state(Instant::now()), (true, Picture::Behind), "changed");
        assert!(matches!(reducer.make(&edited, &frame), Err(Why::Failed(_))));
        assert_eq!(state(later), (false, Picture::Unmade));
        reducer.retry_failed();
        assert_eq!(state(Instant::now()), (true, Picture::Behind), "a new list");
        // A look not there: missing, not failed for now.
        let mut lost = bright.clone();
        lost.look_lut = greycard_edit::LookLut {
            enabled: true,
            lut: greycard_edit::look::LutChoice::Named("Not here at all".into()),
            strength: 1.0,
        };
        greycard_edit::Sidecar {
            line: greycard_edit::Line::of(lost, 0).unwrap(),
            ..Default::default()
        }
        .save(&frame.path)
        .unwrap();
        edited.note(&frame, true, None, None);
        assert!(matches!(
            reducer.make(&edited, &frame),
            Err(Why::Without(_))
        ));
        reducer.retry_failed();
        std::fs::write(&frame.path, b"changed again").unwrap();
        assert_eq!(state(later), (false, Picture::Unmade), "stands");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Write `edit` to `frame`'s sidecar and record its key in `edited`.
    fn save_as(edited: &Edited, frame: &Key, edit: &Edit) -> u64 {
        greycard_edit::Sidecar {
            line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
            ..Default::default()
        }
        .save(&frame.path)
        .unwrap();
        let key = edited.key_of(&frame.path, edit);
        edited.note(frame, true, None, Some(key));
        key
    }

    /// A failure applies only to the key that failed. Changing the edit
    /// clears the failure, and aside states are not failures.
    #[test]
    fn a_frame_stands_by_the_key_it_shows_now() {
        let dir = scratch("standing");
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let mut lost = bright.clone();
        lost.look_lut = greycard_edit::LookLut {
            enabled: true,
            lut: greycard_edit::look::LutChoice::Named("Not here at all".into()),
            strength: 1.0,
        };
        let (frame, edited) = frame(&dir, "f.png", &lost, None);
        let reducer = Reducer::new();
        assert_eq!(reducer.standing(&edited, &frame), Standing::Coming);
        assert!(reducer.wanted(&edited, &frame).develop);
        assert!(matches!(
            reducer.make(&edited, &frame),
            Err(Why::Without(_))
        ));
        assert_eq!(reducer.standing(&edited, &frame), Standing::Failed);
        let key = save_as(&edited, &frame, &bright);
        assert_eq!(
            reducer.standing(&edited, &frame),
            Standing::Coming,
            "changed since: developing"
        );
        reducer.left(&frame, key, &Why::OnOpen(vec!["Fill 1".into()]));
        assert_eq!(reducer.standing(&edited, &frame), Standing::Aside);
        reducer.aside.lock().unwrap().clear();
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert_eq!(reducer.standing(&edited, &frame), Standing::Coming, "made");
        save_as(&edited, &frame, &lost);
        assert!(reducer.wanted(&edited, &frame).develop, "tried again");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Caching pictures from another develop clears a failure or aside
    /// state under the same key.
    #[test]
    fn pictures_kept_from_develop_end_a_failure() {
        for why in [
            Why::Without(vec!["a look".into()]),
            Why::OnOpen(vec!["Fill 1".into()]),
        ] {
            let dir = scratch("standing-kept");
            let mut bright = Edit::for_picture();
            bright.light.exposure = 1.0;
            let (frame, edited) = frame(&dir, "f.png", &bright, None);
            let key = save_as(&edited, &frame, &bright);
            let reducer = Reducer::new();
            reducer.left(&frame, key, &why);
            assert_ne!(reducer.standing(&edited, &frame), Standing::Coming);
            // Cached by a separate develop.
            assert!(matches!(Reducer::new().make(&edited, &frame), Ok(true)));
            assert_eq!(reducer.wanted(&edited, &frame).picture, Picture::Edit);
            assert_eq!(reducer.standing(&edited, &frame), Standing::Coming);
            crate::testing::remove_dir_retry(&dir);
        }
    }

    /// An unedited tile tracks its default key, and a panicking develop
    /// fails once until `retry_failed` runs.
    #[test]
    fn a_making_that_panics_fails_its_tile_once() {
        let dir = scratch("standing-panic");
        let (other, edited) = frame(&dir, "edited.png", &Edit::for_picture(), None);
        let path = dir.join("plain.png");
        std::fs::copy(&other.path, &path).unwrap();
        let plain = Key::file(&path);
        edited.set_tiles([(plain.clone(), greycard_edit_io::on_disk::Fresh::default())]);
        let reducer = Reducer::new();
        assert!(reducer.wanted(&edited, &plain).develop);
        reducer.panics.store(true, Ordering::SeqCst);
        assert!(matches!(reducer.make(&edited, &plain), Err(Why::Failed(_))));
        assert_eq!(reducer.standing(&edited, &plain), Standing::Failed);
        assert!(!reducer.wanted(&edited, &plain).develop, "not again");
        reducer.retry_failed();
        assert_eq!(reducer.standing(&edited, &plain), Standing::Coming);
        assert!(matches!(reducer.make(&edited, &plain), Ok(true)));
        crate::testing::remove_dir_retry(&dir);
    }

    /// When mask generation fails for an older edit, the newer edit is
    /// retried while the older one stays failed.
    #[test]
    fn an_edit_changed_while_its_masks_are_made_asks_for_its_own() {
        let dir = scratch("standing-masks");
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let (frame, edited) = frame(&dir, "f.png", &bright, None);
        let was = save_as(&edited, &frame, &bright);
        let reducer = Reducer::new();
        assert!(reducer.ask_masks(&frame, was));
        reducer.tried.lock().unwrap().insert((frame.clone(), was));
        bright.light.exposure = 2.0;
        let now = save_as(&edited, &frame, &bright);
        assert!(!reducer.ask_masks(&frame, now), "one ask at a time");
        reducer.tried.lock().unwrap().insert((frame.clone(), now));
        assert!(!reducer.wanted(&edited, &frame).develop, "waiting");
        reducer.masks_done(&frame, false);
        assert_eq!(reducer.standing(&edited, &frame), Standing::Coming);
        assert!(!reducer.failed_now(&edited, &frame), "the older edit's");
        assert!(reducer.wanted(&edited, &frame).develop, "its own turn");
        bright.light.exposure = 1.0;
        save_as(&edited, &frame, &bright);
        assert_eq!(reducer.standing(&edited, &frame), Standing::Failed);
        assert!(reducer.failed_now(&edited, &frame));
        assert!(!reducer.wanted(&edited, &frame).develop, "not again");
        crate::testing::remove_dir_retry(&dir);
    }

    /// `standing` returns the last known status instead of blocking while
    /// `edited` is locked.
    #[test]
    fn standing_does_not_wait_on_the_map() {
        let dir = scratch("standing-busy");
        let (frame, edited) = frame(&dir, "f.png", &Edit::for_picture(), None);
        let key = save_as(&edited, &frame, &Edit::for_picture());
        let reducer = Reducer::new();
        reducer.left(&frame, key, &Why::Without(vec!["a look".into()]));
        assert_eq!(reducer.standing(&edited, &frame), Standing::Failed);
        edited.while_held(|| {
            assert_eq!(reducer.standing(&edited, &frame), Standing::Failed);
        });
        crate::testing::remove_dir_retry(&dir);
    }

    /// Unreadable sidecars and missing files report `Standing::Aside` and
    /// recover once readable.
    #[test]
    fn a_tile_that_does_not_read_is_not_on_its_way() {
        let dir = scratch("standing-unread");
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let (held, edited) = frame(&dir, "held.png", &bright, None);
        save_as(&edited, &held, &bright);
        let path = dir.join("plain.png");
        std::fs::copy(&held.path, &path).unwrap();
        let plain = Key::file(&path);
        edited.set_tiles([(plain.clone(), greycard_edit_io::on_disk::Fresh::default())]);
        let sidecar = greycard_edit::Sidecar::path_for(&path);
        std::fs::write(&sidecar, b"not a sidecar").unwrap();
        let away = dir.join("away.png");
        std::fs::rename(&held.path, &away).unwrap();
        let reducer = Reducer::new();
        for f in [&plain, &held] {
            assert!(!reducer.wanted(&edited, f).develop);
            assert_eq!(reducer.standing(&edited, f), Standing::Aside, "{f:?}");
        }
        std::fs::remove_file(&sidecar).unwrap();
        std::fs::rename(&away, &held.path).unwrap();
        for f in [&plain, &held] {
            assert!(reducer.wanted(&edited, f).develop);
            assert_eq!(reducer.standing(&edited, f), Standing::Coming, "{f:?}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// An edited frame with an unreadable sidecar and no row key does not
    /// start a develop.
    #[test]
    fn a_frame_with_no_key_to_read_is_not_on_its_way() {
        let dir = scratch("standing-keyless");
        let (frame, edited) = frame(&dir, "f.png", &Edit::for_picture(), None);
        let sidecar = greycard_edit::Sidecar::path_for(&frame.path);
        std::fs::remove_file(&sidecar).unwrap();
        std::fs::create_dir(&sidecar).unwrap();
        let reducer = Reducer::new();
        assert!(!reducer.wanted(&edited, &frame).develop);
        assert_eq!(reducer.standing(&edited, &frame), Standing::Aside);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A read that failed (here the sidecar, which cannot be read) wears
    /// the warning and is tried again on the next ask once
    /// `RETRY_FAILED` has passed: a share briefly out of reach heals.
    #[test]
    fn a_failed_read_is_tried_again_after_a_while() {
        let dir = scratch("failed-read");
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let (frame, edited) = frame(&dir, "f.png", &bright, None);
        let reducer = Reducer::new();
        let state = |now: Instant| {
            let w = reducer.wanted_at(&edited, &frame, now);
            (w.develop, w.picture)
        };
        // Its key read, then its sidecar out of reach.
        assert_eq!(state(Instant::now()), (true, Picture::Behind));
        let sidecar = greycard_edit::Sidecar::path_for(&frame.path);
        std::fs::remove_file(&sidecar).unwrap();
        std::fs::create_dir(&sidecar).unwrap();
        assert!(
            matches!(reducer.make(&edited, &frame), Err(Why::Unread(_))),
            "a read, not a decode"
        );
        assert_eq!(state(Instant::now()), (false, Picture::Unmade), "failed");
        assert_eq!(
            state(Instant::now() + RETRY_FAILED),
            (true, Picture::Behind),
            "tried again after a while"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// The pool's develop of an edited raw, and the Sky's read of the
    /// frame's size beside it, read each raw in its turn: the pool works
    /// through every edited frame of a folder while the window is idle.
    /// The test DNGs carry
    /// no color matrix, so the develop fails after the decode has read
    /// the file; with no Sky model in the store, the Sky's frame stops
    /// once its size is read.
    #[test]
    fn an_edited_raw_is_read_in_its_turn() {
        let dir = scratch("unmapped");
        let raws = dir.join("raws");
        std::fs::create_dir_all(&raws).unwrap();
        let mut plain = Edit::default();
        plain.light.exposure = 1.0;
        let mut sky = plain.clone();
        sky.adjustments = with_sky().adjustments;
        let cache: crate::worker::ThumbCache =
            Arc::new(Mutex::new(Some(greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            ))));
        let edited = Arc::new(Edited::new(cache));
        let mut frames = Vec::new();
        for (name, edit) in [("plain.dng", &plain), ("sky.DNG", &sky)] {
            let path = raws.join(name);
            greycard_library::fixture::write_mosaic_dng(&path, "RGGB");
            greycard_edit::Sidecar {
                line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
                ..Default::default()
            }
            .save(&path)
            .unwrap();
            frames.push(Key::file(&path));
        }
        edited.note_all(frames.iter().map(|f| (f.clone(), true, None, None)));
        greycard_core::decode::watch_direct_reads_under(&raws);
        // A store of its own, empty, so a Sky model fetched on this
        // machine does not turn the Sky's frame into one asking for
        // masks.
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(greycard_ai::Store::at(
            dir.join("models"),
        )));
        for frame in &frames {
            let made = reducer.make(&edited, frame);
            assert!(
                matches!(made, Err(Why::Failed(_)) | Err(Why::NoModel(_))),
                "{made:?}"
            );
        }
        // Each read its file: the decode, and the Sky's size.
        assert_eq!(
            greycard_core::decode::direct_reads_under(&raws),
            0,
            "raws read out of turn"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A lens blur whose depth answer is on disk but will not read
    /// (damaged, half written): the frame is decoded once and kept
    /// without the blur, and the next ask finds it kept rather than
    /// decoding it again, the damaged file not taken for a map made. A
    /// map written over it ends them.
    #[test]
    fn a_damaged_depth_answer_decodes_the_frame_once() {
        let dir = scratch("damaged-answer");
        let mut blurred = Edit::for_picture();
        blurred.lens_blur.enabled = true;
        blurred.lens_blur.amount = 1.0;
        let (frame, edited) = frame(&dir, "blur.png", &blurred, None);
        let store = || greycard_ai::Store::at(dir.join("models"));
        let answer = Ai::for_test_on_disk(store())
            .develop_depth_file(&frame.path, &blurred, 0)
            .expect("kept on disk");
        std::fs::create_dir_all(answer.parent().unwrap()).unwrap();
        std::fs::write(&answer, b"not a map").unwrap();
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(store()));
        let hash = greycard_library::hash_file(&frame.path).unwrap();
        let key = edited.key_of(&frame.path, &blurred);
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert_eq!(reducer.develops(), 1);
        assert!(edited.all_kept(&hash, key), "kept, not let go");
        for _ in 0..3 {
            assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        }
        assert_eq!(reducer.develops(), 1, "decoded once");
        // Written over (another length): a map made, the pictures stale.
        std::fs::write(&answer, b"another map's bytes").unwrap();
        assert!(!edited.all_kept(&hash, key));
        crate::testing::remove_dir_retry(&dir);
    }

    /// A 600 by 400 PNG at `dir/name` with `edit` in its sidecar, and an
    /// `Edited` over a cache of its own holding it as edited, under the
    /// key `row` its row gave.
    fn frame(dir: &Path, name: &str, edit: &Edit, row: Option<u64>) -> (Key, Arc<Edited>) {
        let path = dir.join(name);
        image::RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb([(30 + x / 12) as u8, (40 + y / 10) as u8, 50])
        })
        .save(&path)
        .unwrap();
        greycard_edit::Sidecar {
            line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
            ..Default::default()
        }
        .save(&path)
        .unwrap();
        let cache: crate::worker::ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(
                crate::edited_pictures::BIG,
                greycard_library::thumbs::DEFAULT_PREVIEW_CAP,
            ),
        )));
        let edited = Arc::new(Edited::new(cache));
        let frame = Key::file(&path);
        edited.note_all([(frame.clone(), true, None, row)]);
        (frame, edited)
    }

    /// A brightening with a Sky mask over it.
    fn with_sky() -> Edit {
        let mut edit = Edit::for_picture();
        edit.light.exposure = 1.0;
        let mut a = greycard_edit::Adjustment {
            id: 3,
            name: "sky".into(),
            ..Default::default()
        };
        a.mask.components.push(greycard_edit::mask::Component {
            shape: greycard_edit::mask::Shape::Sky { picks: Vec::new() },
            ..Default::default()
        });
        a.look.light.exposure = -0.5;
        edit.adjustments.push(a);
        edit
    }

    /// A frame with a Depth shape and no depth model in the store (the
    /// thumbnails fetch none) is tried once, before anything is decoded, and
    /// not wanted again: the camera's picture stands, no wait.
    #[test]
    fn a_depth_shape_without_its_model_is_tried_once_and_the_camera_s_stands() {
        let dir = scratch("no-depth-model");
        let mut edit = Edit::for_picture();
        let mut a = greycard_edit::Adjustment {
            id: 1,
            ..Default::default()
        };
        a.mask.components.push(greycard_edit::mask::Component {
            shape: greycard_edit::mask::Shape::DEPTH,
            ..Default::default()
        });
        a.look.light.exposure = -0.5;
        edit.adjustments.push(a);
        let (frame, edited) = frame(&dir, "depth.png", &edit, None);
        let store = greycard_ai::Store::at(dir.join("models"));
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(store));
        let hash = greycard_library::hash_file(&frame.path).unwrap();
        assert!(reducer.wanted(&edited, &frame).develop);
        match reducer.make(&edited, &frame) {
            Err(Why::NoModel(which)) => assert!(which[0].contains("depth"), "{which:?}"),
            other => panic!("not kept for want of the model: {other:?}"),
        }
        assert_eq!(reducer.develops(), 0, "nothing decoded for it");
        assert!(
            !reducer.wanted(&edited, &frame).develop,
            "tried, and not again"
        );
        assert_eq!(
            reducer.wanted(&edited, &frame).picture,
            Picture::Camera,
            "a model not there is no failure: unmarked"
        );
        assert!(edited.lookup(&hash, 128, edited.shows(&frame)).is_none());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame whose edit draws a Sky with no Sky model in the store is
    /// tried once and found wanting before anything is decoded, and not
    /// wanted again under that key, so nothing loops; the camera's JPEG
    /// stands. When a model is fetched it is let go, and with the
    /// raster in the cache (as the worker makes it) its pictures are
    /// made. A model in the store whose rasters the worker could not
    /// all make leaves the frame tried the same way.
    #[test]
    fn a_mask_whose_model_is_absent_is_tried_once_and_made_when_it_arrives() {
        let dir = scratch("no-model");
        let edit = with_sky();
        let (frame, edited) = frame(&dir, "sky.png", &edit, None);
        let store = greycard_ai::Store::at(dir.join("models"));
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(store.clone()));
        let hash = greycard_library::hash_file(&frame.path).unwrap();
        let key = edited.key_of(&frame.path, &edit);
        assert!(reducer.wanted(&edited, &frame).develop);
        match reducer.make(&edited, &frame) {
            Err(Why::NoModel(which)) => assert!(which[0].contains("Sky"), "{which:?}"),
            other => panic!("not kept for want of the model: {other:?}"),
        }
        assert_eq!(reducer.develops(), 0, "nothing decoded for it");
        assert!(
            !reducer.wanted(&edited, &frame).develop,
            "tried, and not again"
        );
        assert_eq!(
            reducer.wanted(&edited, &frame).picture,
            Picture::Camera,
            "a model not fetched is no failure: unmarked"
        );
        assert!(
            edited.lookup(&hash, 128, edited.shows(&frame)).is_none(),
            "the camera's stands"
        );
        // The model is fetched: the frame is let go and asked for again.
        assert_eq!(reducer.models_arrived(), std::slice::from_ref(&frame));
        assert!(reducer.models_arrived().is_empty(), "once");
        assert!(reducer.wanted(&edited, &frame).develop);
        // With the model in the store and no raster yet, the worker is
        // asked, once a key, and the frame is not wanted meanwhile.
        for file in greycard_ai::SKY.files {
            let at = store.path(&greycard_ai::SKY, file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::File::create(&at)
                .unwrap()
                .set_len(file.bytes)
                .unwrap();
        }
        assert!(matches!(
            reducer.make(&edited, &frame),
            Err(Why::AskMasks(_))
        ));
        assert!(!reducer.wanted(&edited, &frame).develop);
        assert_eq!(reducer.develops(), 0);
        // The worker could not make it (a model that fails): still tried.
        reducer.masks_done(&frame, false);
        assert!(
            !reducer.wanted(&edited, &frame).develop,
            "waits for a fetch"
        );
        assert_eq!(reducer.models_arrived(), std::slice::from_ref(&frame));
        // The raster in its slot, as the worker makes it, at the frame's
        // aspect: the pictures are made, and kept under the key.
        let slot = reducer
            .ai()
            .cached_path_of(
                &frame.path,
                &edit.adjustments[0].mask.components[0].shape,
                0,
                crate::mask_base::print(
                    Some(&frame.path),
                    &edit,
                    0,
                    crate::mask_base::Size::Reduced,
                ),
            )
            .expect("a slot in the mask cache");
        std::fs::create_dir_all(slot.parent().unwrap()).unwrap();
        let height = (greycard_edit::brush::RASTER_WIDTH as f32 * 400.0 / 600.0).round() as u32;
        image::GrayImage::from_pixel(
            greycard_edit::brush::RASTER_WIDTH as u32,
            height,
            image::Luma([255]),
        )
        .save_with_format(&slot, image::ImageFormat::Png)
        .unwrap();
        reducer.masks_done(&frame, true);
        assert!(reducer.wanted(&edited, &frame).develop);
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert_eq!(reducer.develops(), 1);
        assert!(edited.all_kept(&hash, key));
        assert!(!edited.all_kept_by(&hash, key, crate::edited_pictures::EDITED_RECIPE));
        assert!(!reducer.wanted(&edited, &frame).develop, "kept");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A row's key made under what has moved since (a look refitted, the
    /// lens database's cache wiped) is a guess: online the sidecar's key
    /// is read and wins, offline the row's stands. A frame held under a
    /// key its sidecar no longer makes is settled on the sidecar's and
    /// made, not given up as changed meanwhile.
    #[test]
    fn a_row_key_gone_stale_gives_way_to_the_sidecar_s() {
        let dir = scratch("stale-row");
        // A raw's default on a picture corrects the lens by its profile,
        // so its key names the lens database.
        let mut edit = Edit::default();
        edit.light.exposure = 1.0;
        let wiped = greycard_edit_io::key::develop_key(&edit, Some("a lens database since wiped"));
        let (frame, edited) = frame(&dir, "stale.png", &edit, Some(wiped));
        let key = edited.key_of(&frame.path, &edit);
        assert_ne!(key, wiped);
        assert_eq!(edited.shows_offline(&frame), Shows::Edit(wiped), "offline");
        assert_eq!(edited.shows(&frame), Shows::Edit(key), "online, read");
        assert_eq!(edited.shows_offline(&frame), Shows::Edit(key));
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(greycard_ai::Store::at(
            dir.join("models"),
        )));
        let hash = greycard_library::hash_file(&frame.path).unwrap();
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert!(edited.all_kept(&hash, key));
        // The sidecar moves under a frame held under its old key (a
        // refit: what it makes is another picture): made under the
        // sidecar's, and shown.
        let mut refit = edit.clone();
        refit.light.exposure = 1.5;
        greycard_edit::Sidecar {
            line: greycard_edit::Line::of(refit.clone(), 0).unwrap(),
            ..Default::default()
        }
        .save(&frame.path)
        .unwrap();
        let now = edited.key_of(&frame.path, &refit);
        edited.settle_key(&frame, &hash, 77, None);
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert_eq!(edited.shows(&frame), Shows::Edit(now));
        assert!(edited.all_kept(&hash, now));
        assert_eq!(reducer.develops(), 2);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A look refitted while the editor runs (the camera match's fit, a
    /// table replaced): a frame not open that names it keeps its old
    /// picture until the window says the directory moved
    /// (`Edited::files_moved`, from the fit's and the look sheets'
    /// hooks), and is then read again and made anew under its new key.
    /// With nothing moved, nothing is read again.
    #[test]
    fn a_look_refitted_mid_session_remakes_a_frame_not_open() {
        let dir = scratch("refit");
        let (looks, profiles) = (dir.join("looks"), dir.join("profiles"));
        std::fs::create_dir_all(&looks).unwrap();
        std::fs::create_dir_all(&profiles).unwrap();
        let table = looks.join("Fitted.cube");
        std::fs::write(&table, "LUT_3D_SIZE 2\n").unwrap();
        // The look named at no strength: in the key by its contents, and
        // nothing for the develop to load.
        let mut edit = Edit::for_picture();
        edit.light.exposure = 1.0;
        edit.look_lut.lut = greycard_edit::look::LutChoice::Named("Fitted".into());
        edit.look_lut.strength = 0.0;
        let (frame, edited) = frame(&dir, "refit.png", &edit, None);
        edited.set_dirs(looks.clone(), profiles.clone());
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(greycard_ai::Store::at(
            dir.join("models"),
        )));
        let hash = greycard_library::hash_file(&frame.path).unwrap();
        let fitted = edited.key_of(&frame.path, &edit);
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert!(edited.all_kept(&hash, fitted));
        assert!(!edited.files_moved(), "nothing moved");
        assert!(!reducer.wanted(&edited, &frame).develop);
        // The refit: other contents, another length.
        std::fs::write(&table, "LUT_3D_SIZE 2\n0 0 0.5\n").unwrap();
        let refit = edited.key_of(&frame.path, &edit);
        assert_ne!(refit, fitted, "a refit is another picture");
        assert_eq!(edited.key_known(&frame.path, &edit), Some(refit));
        assert!(
            !reducer.wanted(&edited, &frame).develop,
            "held under the key found, until told"
        );
        assert!(edited.files_moved(), "the directory moved");
        assert_eq!(edited.key_known(&frame.path, &edit), None, "not since");
        assert!(!edited.files_moved(), "once");
        assert!(reducer.wanted(&edited, &frame).develop, "read again");
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        assert_eq!(edited.shows(&frame), Shows::Edit(refit));
        assert!(edited.all_kept(&hash, refit));
        // The old key's pictures are an orphan now, left to the
        // eviction: read again, the frame no longer names the key it
        // showed, so nothing takes them out at once.
        assert!(edited.all_kept(&hash, fitted));
        crate::testing::remove_dir_retry(&dir);
    }

    /// A table replaced outside the app, and the frame that names it
    /// saved (a rating) before a walk has said so: the save's key is of
    /// the table as last read, and is only a hint. The frame's pictures
    /// are made anew from the table there, not kept as they were.
    #[test]
    fn a_save_with_a_look_replaced_since_keeps_no_old_picture() {
        let dir = scratch("replaced");
        let (looks, profiles) = (dir.join("looks"), dir.join("profiles"));
        std::fs::create_dir_all(&looks).unwrap();
        std::fs::create_dir_all(&profiles).unwrap();
        let table = looks.join("Mine.cube");
        std::fs::write(&table, "LUT_3D_SIZE 2\n").unwrap();
        let mut edit = Edit::for_picture();
        edit.look_lut.lut = greycard_edit::look::LutChoice::Named("Mine".into());
        edit.look_lut.strength = 0.0;
        edit.light.exposure = 1.0;
        let (frame, edited) = frame(&dir, "replaced.png", &edit, None);
        edited.set_dirs(looks, profiles);
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(greycard_ai::Store::at(
            dir.join("models"),
        )));
        let hash = greycard_library::hash_file(&frame.path).unwrap();
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        let was = edited.key_known(&frame.path, &edit).expect("read");
        assert_eq!(edited.shows(&frame), Shows::Edit(was));

        std::fs::write(&table, "LUT_3D_SIZE 2\n0 0 0.5\n").unwrap();
        let hint = edited.key_known(&frame.path, &edit);
        assert_eq!(hint, Some(was), "as last read");
        assert!(edited.note(&frame, true, None, hint));
        assert!(reducer.wanted(&edited, &frame).develop, "read from disk");
        assert!(matches!(reducer.make(&edited, &frame), Ok(true)));
        let now = edited.key_of(&frame.path, &edit);
        assert_ne!(now, was);
        assert_eq!(edited.shows(&frame), Shows::Edit(now));
        assert!(edited.all_kept(&hash, now));
        assert_eq!(edited.key_known(&frame.path, &edit), Some(now));
        // And a walk after it has the kept reads let go.
        assert!(edited.files_moved());
        assert_eq!(edited.key_known(&frame.path, &edit), None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Issue 232: the pictures kept of a frame with a look, under the key
    /// 0.13.0 gave it, are stale under the key the look's new reading
    /// ([`greycard_edit::key::LOOK_READ`]) gives, so the frame is made
    /// again; a frame with no look keeps the key it had.
    #[test]
    fn a_frame_with_a_look_is_made_again_under_the_new_reading() {
        let dir = scratch("look-read");
        let (looks, profiles) = (dir.join("looks"), dir.join("profiles"));
        std::fs::create_dir_all(&looks).unwrap();
        std::fs::create_dir_all(&profiles).unwrap();
        std::fs::write(
            looks.join("Mono.cube"),
            "LUT_3D_SIZE 2\n0 0 0\n0.3 0.3 0.3\n0.6 0.6 0.6\n0.9 0.9 0.9\n\
             0.1 0.1 0.1\n0.4 0.4 0.4\n0.7 0.7 0.7\n1 1 1\n",
        )
        .unwrap();
        let mut edit = Edit::for_picture();
        edit.look_lut.lut = greycard_edit::look::LutChoice::Named("Mono".into());
        let (frame, edited) = frame(&dir, "look.png", &edit, None);
        edited.set_dirs(looks.clone(), profiles.clone());
        let path = dir.join("look.png");
        let before = |edit: &Edit| {
            let read = greycard_edit_io::key::read_in(edit, Some(&looks), Some(&profiles));
            Edited::framed(
                edit.develop_key_before_look_read(&read, edited.lenses().as_deref()),
                edit,
                &path,
                crate::edited_pictures::camera_of(&path),
            )
        };
        // 0.13.0's pictures, kept under its key.
        let old = before(&edit);
        let hash = greycard_library::hash_file(&path).unwrap();
        let big = greycard_library::thumbs::Thumb {
            width: 600,
            height: 400,
            rgb: vec![12; 600 * 400 * 3],
        };
        let made = crate::edited_pictures::Made {
            thumbs: crate::made::MADE
                .iter()
                .map(|&size| (size, crate::edited_pictures::shrunk(&big, size)))
                .collect(),
            big,
        };
        let marked = edited
            .mark(&hash, old, crate::edited_pictures::REDUCED_RECIPE)
            .unwrap();
        assert!(
            edited
                .store_reduced(&hash, old, &made, &marked)
                .unwrap()
                .is_some()
        );
        drop(marked);
        edited.settle_key(&frame, &hash, old, None);
        assert!(edited.all_kept(&hash, old));
        let now = edited.key_of(&path, &edit);
        assert_ne!(now, old, "another key");
        assert!(!edited.all_kept(&hash, now), "stale under it");
        let reducer = Reducer::with_ai(Ai::for_test_on_disk(greycard_ai::Store::at(
            dir.join("models"),
        )));
        // The index's keys were made under another reading
        // (`keys_made_under` names it), so they are settled again and
        // the row gives the frame its new key: made again.
        edited.note_all([(frame.clone(), true, None, Some(now))]);
        assert!(reducer.wanted(&edited, &frame).develop, "made again");
        // No look: the key it had.
        let mut plain = edit.clone();
        plain.look_lut.lut = greycard_edit::look::LutChoice::None;
        assert_eq!(edited.key_of(&path, &plain), before(&plain));
        crate::testing::remove_dir_retry(&dir);
    }
}
