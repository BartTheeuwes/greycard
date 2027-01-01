//! The walk: one function that runs a list of steps, from the last
//! point a walk before it kept, with each stage on the CPU or the
//! device as a plan places it.
//!
//! What a walk keeps is data: at each [`Keep`] it passes it stores the
//! picture, what the develop measured of it, the taps so far, the
//! steps up to there, and where each ran. The next walk starts from
//! the last kept point whose steps are its own and whose places its
//! plan allows, so an export with no device, whose plan is all CPU,
//! never starts from a picture the device touched.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use greycard_core::develop::ca::{self, CaFit, CaStats};
use greycard_core::develop::dehaze::{self, DehazeStats};
use greycard_core::develop::local_contrast::{LocalContrastStats, local_contrast};
use greycard_core::develop::negative::{self, NegativeStats};
use greycard_core::develop::retouch::Region;
use greycard_core::develop::sharpen::{
    SharpenOptions, SharpenStats, sharpen_delta, sharpen_with_delta, sharpen_with_mask,
};
use greycard_core::develop::warp::apply_post_ops;
use greycard_core::develop::xtrans::Passes;
use greycard_core::develop::{
    self as core_develop, DemosaicMethod, DevelopSettings, Prepared, demosaic_prepared_until,
    prepare_with,
};
use greycard_core::develop::{denoise, noise};
use greycard_core::image::WorkingImage;
use greycard_core::picture::Picture;
use greycard_core::raw::{Orientation, RawFrame, SensorLayout};
use greycard_core::{CameraProfile, TempTint, WhiteBalance};
use greycard_edit::retouch::{Patch, Retouch};
use greycard_edit::{DetailWants, WhiteShift};
use greycard_gpu::wgpu;
use greycard_render::detail::DetailPlanes;
use greycard_render::finish::{BeforeFilm, Guide, PrintedOn, Source, guide_plane};

use crate::highlight_fill::{Filled, KeptFill, StandIn};
use crate::stages::{Delta, Facts, Fills, Keep, Masks, Purpose, Stage, Step, Steps, Tap, quarters};

/// The open file: a raw to develop, or a picture already in the
/// working space, its image shared rather than copied.
#[derive(Clone)]
pub enum Input {
    Raw(Arc<RawFrame>),
    Picture {
        image: Arc<WorkingImage>,
        meta: Arc<Picture>,
    },
}

impl Input {
    /// What the list is derived from, at the frame's `turn`.
    pub fn facts(&self, turn: u8) -> Facts {
        match self {
            Input::Raw(frame) => Facts::raw(frame, turn),
            Input::Picture { image, meta } => Facts::picture(
                (image.width, image.height),
                meta.own_white(),
                meta.bits,
                &meta.make,
                &meta.model,
                &meta.shot,
                turn,
            ),
        }
    }
}

/// Where a step runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Cpu,
    Gpu,
}

/// Whether a base walked at `places` ran any of its in-memory device stages (the CA, the demosaic,
/// the profiled denoise, the lens, and the defringe: [`Stage::in_memory_on_device`] less the lens
/// blur and the film, which stand past the base) on the device, which a base keeps
/// (`FrameKept::on_gpu`) for the samples' log and the tests to say.
pub fn base_on_device(steps: &Steps, places: &[Place]) -> bool {
    steps.steps.iter().zip(places).any(|(s, p)| {
        *p == Place::Gpu
            && matches!(s, Step::Op(stage)
                if stage.in_memory_on_device()
                    && !matches!(stage, Stage::LensBlur(_) | Stage::Film(_)))
    })
}

/// Where each step of `steps` runs for `purpose`, with a device `lent` or not. Every walk with a
/// device runs there the stages that work a picture in memory and hand it back (the CA, the
/// demosaic, the profiled denoise, the lens, the defringe, the lens blur, and the film:
/// [`Stage::in_memory_on_device`]): the viewport, the prefetch, and the export, so a base one makes
/// is the base the others would, and the editor's export and the command line's are one picture on
/// one machine. The viewport and the export also run there the Detail section, the dehaze, the
/// effects, and the sharpen ([`Stage::device`]): the viewport's run ends at its half-float texture
/// and its shader, the export's in full floats read back for the CPU's finish. The reduced
/// pictures, the models' pictures, and a merge's frames are all the CPU's.
pub fn plan(steps: &Steps, purpose: &Purpose, lent: bool) -> Vec<Place> {
    let shader = lent
        && matches!(
            purpose,
            Purpose::Viewport | Purpose::Held(_) | Purpose::Prefetch
        );
    let runs = shader || (lent && matches!(purpose, Purpose::Export(_)));
    places(steps, shader, runs, runs)
}

/// The places of `steps` with the shader on the device where `shader`
/// says, the stages on pictures in memory where `in_memory` does, and
/// the rest with a device version where `runs` does. The
/// learned denoiser runs on its own providers, never as a device step;
/// its place is the one the demosaic standing in for it would take, so
/// a walk that drops it ([`replan`]) keeps the plan.
fn places(steps: &Steps, shader: bool, in_memory: bool, runs: bool) -> Vec<Place> {
    let stand_in = steps.ops().find_map(|s| match s {
        Stage::Prepare(p) => Some(
            Stage::Demosaic(p.settings.demosaic, p.settings.dual_contrast).in_memory_on_device(),
        ),
        _ => None,
    });
    steps
        .steps
        .iter()
        .map(|step| match step {
            Step::Op(Stage::Finish(crate::stages::Finish::Shader)) if shader => Place::Gpu,
            Step::Op(stage) if in_memory && stage.in_memory_on_device() => Place::Gpu,
            Step::Op(Stage::Learned(_)) if in_memory && stand_in == Some(true) => Place::Gpu,
            Step::Op(stage) if runs && stage.device() => Place::Gpu,
            _ => Place::Cpu,
        })
        .collect()
}

/// What the picture is between two steps.
pub enum Buf {
    /// One sample a site, balanced, in camera space.
    Mosaic(Prepared),
    /// Camera RGB, with what the move into the working space reads of
    /// the prepare.
    Camera {
        prepared: Prepared,
        rgb: Vec<f32>,
    },
    /// The learned denoiser's camera RGB and the plain demosaic's.
    CameraPair {
        prepared: Prepared,
        network: Vec<f32>,
        plain: Vec<f32>,
    },
    /// The pair in the working space.
    Pair {
        model: Arc<WorkingImage>,
        plain: Arc<WorkingImage>,
    },
    Working(Arc<WorkingImage>),
    /// A picture on the device.
    Device(Arc<greycard_gpu::Image>),
    /// The viewport's texture, which a run ending at the shader wrote.
    Texture(wgpu::Texture),
}

/// What the develop measured of the picture, carried beside it.
#[derive(Debug, Clone)]
pub struct Meta {
    /// A raw's white; none for a picture already rendered.
    pub white: Option<WhiteBalance>,
    /// The working-space value a channel clips at.
    pub clip_level: f32,
    /// The point spread the mosaic suggests, for an automatic sharpen.
    pub radius: Option<f32>,
    /// A raw's scene or a picture already rendered, for the finish.
    pub source: Source,
    /// The camera profile a raw's white was resolved through.
    pub profile: Option<Arc<CameraProfile>>,
    /// The full develop's size as it stands, before any bin.
    pub full: (u32, u32),
    /// The bin the picture was made at.
    pub bin: usize,
    /// Why the demosaic the edit chose did not run, when one of the
    /// frame's own stood in.
    pub gave_way: Option<String>,
    /// Why the learned denoiser did not run, when the engine's own
    /// path stood in for it: carried with the picture, so a walk that
    /// starts past the stand-in still says so.
    pub stood_in: Option<NoLearned>,
    /// The white stage's own white and the light it shows the
    /// picture at, the same at As shot: a picture's, or a converting
    /// Negative's positive. None where no white stage ran.
    pub picture: Option<(TempTint, TempTint)>,
    /// A monochrome sensor's raw: no white moves it, a mask's neither.
    pub monochrome: bool,
    /// What the guide's tap adds to the frame's range, in its stops:
    /// the range before the learned highlight fill less the range
    /// after it, so Highlights and Whites read the frame as it was
    /// (notes §719 §1a). None where no fill changed what it reads.
    pub range_shift: Option<[f32; 2]>,
    /// Where a converted negative's frame is the picture, which is
    /// where the guide's tap reads the frame's range. None where all of
    /// it is, and for a photograph, whose range is the whole frame's
    /// whatever the crop (notes §250).
    pub picture_cells: Option<Arc<negative::PictureCells>>,
    /// A picture whose file had 8 bits a sample: its values are on the
    /// 8-bit grid already, and an 8-bit export of it is rounded, never
    /// dithered (`export::Settings::dither`).
    pub eight_bit: bool,
    /// The tone curve of the frame's own render, for a raw that offers
    /// one (`RawFrame::own_render`), else the file's own
    /// `ProfileToneCurve` (`RawFrame::own_tone_curve`): what the finish
    /// renders with when the edit asks for either (`ProfileTone::of`).
    pub own_curve: Option<Arc<greycard_core::tone_curve::ToneCurve>>,
    /// A removal made below its size for the card's memory is in the
    /// picture ([`Models::stepped_down`]): carried with it, so an export
    /// that starts past the retouch still knows.
    pub stepped_down: bool,
    /// The depth the stages that read it were given, carried with the
    /// picture, so a walk that starts past them still knows what it was
    /// made with: none where no stage read it.
    pub depth: Option<DepthRead>,
}

/// What a stage that reads the frame's depth was given.
#[derive(Debug, Clone, PartialEq)]
pub enum DepthRead {
    /// The map ([`crate::stages::DepthRef`]).
    Given(crate::stages::DepthRef),
    /// None: the stage drew without it.
    Without,
}

impl DepthRead {
    /// What a stage given `depth` read.
    pub fn of(depth: Option<&crate::stages::DepthRef>) -> Self {
        match depth {
            Some(d) => Self::Given(d.clone()),
            None => Self::Without,
        }
    }
}

impl Meta {
    /// Nothing measured yet.
    pub fn empty() -> Self {
        Self {
            white: None,
            clip_level: f32::INFINITY,
            radius: None,
            source: Source::default(),
            profile: None,
            full: (0, 0),
            bin: 1,
            gave_way: None,
            stood_in: None,
            picture: None,
            monochrome: false,
            range_shift: None,
            picture_cells: None,
            eight_bit: false,
            own_curve: None,
            stepped_down: false,
            depth: None,
        }
    }

    /// The masks' white balances are made from this develop's white
    /// and the profile it was resolved through.
    /// A picture's are made from the light its own white balance
    /// shows it at.
    pub fn white_shift(&self) -> Option<WhiteShift> {
        if let Some((_, light)) = self.picture {
            return Some(WhiteShift::picture(light));
        }
        let (profile, wb) = (self.profile.as_ref()?, self.white.as_ref()?);
        if self.monochrome {
            return Some(WhiteShift::neutral(wb.temp_tint));
        }
        let cols = wb.matrix_f32();
        let rows = std::array::from_fn(|r| std::array::from_fn(|c| cols[c][r]));
        Some(WhiteShift::from_parts(
            (**profile).clone(),
            wb.coefficients_f32(),
            rows,
            wb.temp_tint,
        ))
    }
}

/// The products read off the picture so far.
#[derive(Clone, Default)]
pub struct Taps {
    pub guide: Option<Arc<Guide>>,
    pub planes: Option<Arc<DetailPlanes>>,
    /// The sharpen's delta for the masks' Sharpen, made by the sharpen
    /// and put with the planes at the walk's end.
    pub sharpen: Option<SharpenTap>,
    /// The picture the learned masks are made on, and how.
    pub masks: Option<(Masks, Arc<WorkingImage>)>,
    /// The picture the refined masks are made against.
    pub picture: Option<Arc<greycard_render::refine::MaskPicture>>,
    /// The picture the range masks read, from before the Detail
    /// section, put with the planes at the walk's end.
    pub sample: Option<Arc<WorkingImage>>,
    /// The picture the sharpen reads what is flat from
    /// ([`Tap::SharpenGuide`]), until the sharpen has read it.
    pub sharpen_guide: Option<SharpenGuide>,
}

/// The sharpen's guide where it stands: the picture tapped, or one
/// the device dehazed.
#[derive(Clone)]
pub enum SharpenGuide {
    Working(Arc<WorkingImage>),
    Device(Arc<greycard_gpu::Image>),
}

impl SharpenGuide {
    /// The guide in memory, for a sharpen on the CPU. One the device
    /// made is only ever read by the device: a point kept past it
    /// serves no walk that sharpens on the CPU ([`allowed`]), and a
    /// run that fails goes again from before the tap. Should one reach
    /// the CPU all the same, the sharpen reads its own input, as it
    /// did before the guide.
    fn working(guide: &Option<SharpenGuide>) -> Option<&WorkingImage> {
        match guide {
            Some(SharpenGuide::Working(g)) => Some(g),
            Some(SharpenGuide::Device(_)) => {
                debug_assert!(false, "the device's sharpen guide on the CPU");
                log::warn!("the sharpen's guide is on the device; the sharpen reads its input");
                None
            }
            None => None,
        }
    }
}

impl Taps {
    /// The guide plane, with the refined masks' picture beside it when
    /// one was made: what every finish of this walk reads.
    pub fn guide_for_finish(&self) -> Option<Arc<Guide>> {
        match (&self.guide, &self.picture) {
            (Some(g), Some(p)) => Some(Arc::new(g.with_picture(Some(p.clone())))),
            (g, _) => g.clone(),
        }
    }
}

/// The sharpen's delta as the sharpen made it: the picture's size, the
/// options it was made by, whether the picture was sharpened by it,
/// and the plane in stops.
#[derive(Clone)]
pub struct SharpenTap {
    pub width: usize,
    pub height: usize,
    pub options: SharpenOptions,
    pub sharpened: bool,
    pub delta: Arc<[half::f16]>,
}

impl SharpenTap {
    fn of(image: &WorkingImage, options: &SharpenOptions, sharpened: bool, delta: &[f32]) -> Self {
        Self {
            width: image.width,
            height: image.height,
            options: *options,
            sharpened,
            delta: greycard_render::detail::sharpen_delta(delta),
        }
    }
}

/// `planes` with the sharpen's delta `sharpen` beside them, or the
/// delta alone when no band was asked for; as they were without one.
fn with_sharpen(
    planes: Option<Arc<DetailPlanes>>,
    sharpen: Option<&SharpenTap>,
    clip_level: f32,
) -> Option<Arc<DetailPlanes>> {
    let Some(s) = sharpen else {
        return planes;
    };
    let mark = |mut p: DetailPlanes| {
        p.meta.sharpened = s.sharpened;
        p.meta.pedestal = s.options.pedestal();
        Arc::new(p)
    };
    match planes {
        Some(p) if (p.width, p.height) == (s.width, s.height) => {
            Some(mark(p.with_sharpen(s.delta.clone())))
        }
        Some(p) => {
            log::warn!(
                "the sharpen's delta is {}x{}, the masks' bands {}x{}; the delta is left off",
                s.width,
                s.height,
                p.width,
                p.height
            );
            Some(p)
        }
        None => Some(mark(DetailPlanes::sharpen_only(
            s.width,
            s.height,
            clip_level,
            s.delta.clone(),
        ))),
    }
}

/// The rasters of the learned masks, by adjustment id and component.
pub type Rasters = greycard_render::finish::Learned;

/// Why the learned denoiser did not run.
#[derive(Debug, Clone)]
pub enum NoLearned {
    /// Its model is not in the store.
    Missing(&'static greycard_ai::Model),
    /// It could not run.
    Failed(String),
    /// The card had not the memory free for it
    /// ([`crate::ai::CardShort`]): a develop stands in, an export or a
    /// merge fails.
    Short(String),
}

impl NoLearned {
    /// Whether it is the card the learned denoiser lost: its load was
    /// refused for the off-card record (`crate::stages::OFF_CARD`).
    /// Nothing ran in its place, so it is said as no denoise, never as a
    /// failure the engine's denoise stood in for.
    pub fn off_card(&self) -> bool {
        matches!(self, Self::Failed(why) if why == crate::stages::OFF_CARD)
    }
}

/// The picture with its retouch applied, beside the base the learned
/// masks are made on.
#[derive(Clone, Copy)]
pub struct Patched<'a> {
    pub image: &'a Arc<WorkingImage>,
    /// The retouch as it was applied, its sources chosen.
    pub retouch: &'a Retouch,
    /// The Fill patches left as they were, by id: the picture there is
    /// the base's.
    pub unmade: &'a [u64],
    /// What the crop showed where it reached a Fill's window
    /// ([`crate::shown::Shown`]).
    pub shown: Option<&'a crate::shown::Shown>,
}

/// The tiling a learned denoiser runs at and what on, as its disk cache
/// keys its answers; none where neither is known.
pub type DenoisedBy = Option<(greycard_ai::denoise::Tiling, greycard_ai::denoise::Runs)>;

/// Whose memory the learned denoiser works in
/// ([`Models::denoiser_memory`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenoiserMemory {
    /// The process's: it runs on the processor.
    Process,
    /// A device's that is on the machine's memory, or is not known not
    /// to be, and the bytes its run asks of it.
    Shared(u64),
    /// A graphics card's own.
    Card,
}

/// The models a walk runs, lent by whoever holds them.
pub trait Models {
    /// Whether the learned denoiser `model` is to be had, and why not
    /// when it is not: asked before the walk starts, so a list that
    /// cannot run it is the engine's own from its first step, and
    /// resumes from what a walk of the same stand-in kept.
    fn can_denoise(&mut self, model: &'static greycard_ai::Model) -> Result<(), NoLearned>;

    /// The learned denoiser's camera RGB of `prepared`.
    fn denoise(
        &mut self,
        model: &'static greycard_ai::Model,
        frame: &RawFrame,
        prepared: &Prepared,
    ) -> Result<Vec<f32>, NoLearned>;

    /// [`Models::denoise`], asking `stop` as it goes whether the answer
    /// is still wanted, where the model can stop part way: the walk
    /// takes a failure once `stop` says so for its give-way, never for a
    /// failure of the model's.
    fn denoise_until(
        &mut self,
        model: &'static greycard_ai::Model,
        frame: &RawFrame,
        prepared: &Prepared,
        _stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>, NoLearned> {
        self.denoise(model, frame, prepared)
    }

    /// What the learned denoiser `model` would run by now: a pair kept
    /// while the denoiser was off serves again only where that is what
    /// it was made by. None where nothing says, as for a test's.
    fn denoises_by(&mut self, _model: &'static greycard_ai::Model) -> DenoisedBy {
        None
    }

    /// Whose memory the learned denoiser `model` works in: for a merge,
    /// which asks the machine for its own first. The process's where
    /// nothing says.
    fn denoiser_memory(&mut self, _model: &'static greycard_ai::Model) -> DenoiserMemory {
        DenoiserMemory::Process
    }

    /// The steps of the last [`Models::denoise_until`] and their
    /// seconds, failed or not, for the log; taken, so none is said twice.
    fn denoise_steps(&mut self) -> StepTimes {
        Vec::new()
    }

    /// A fill's pixels for `patch` over `region` of `picture`; none
    /// leaves the patch as it was.
    fn fill(
        &mut self,
        patch: &Patch,
        region: &Region,
        picture: &WorkingImage,
    ) -> Option<crate::ai::FillValues>;

    /// Whether a fill asked for in this walk was given up in its making,
    /// its patch gone from the edit since: the walk gives way there, as
    /// its picture is no longer asked for.
    fn fill_given_up(&self) -> bool {
        false
    }

    /// What stands in for a fill [`Models::fill`] left to be made later
    /// because the crop changed what its window sees: the fill made for
    /// the same patch, window, and picture under the crop before, so a
    /// remake never shows what the patch took out. The patch is still
    /// unmade, and made at its turn.
    fn stand_in(
        &mut self,
        _: &Patch,
        _: &Region,
        _: &WorkingImage,
    ) -> Option<crate::ai::FillValues> {
        None
    }

    /// What the crop shows of the picture where it may reach a Fill's
    /// window, for the fills asked for from now, and for what is asked
    /// of them ([`Models::could_fill_more`], [`Models::fills_ahead`]):
    /// told by the walk before its retouch's fills, or before it asks
    /// of a kept one's.
    fn shown(&mut self, _shown: Option<&crate::shown::Shown>) {}

    /// A fill kept for `patch` at the full develop's size, `full`, read
    /// and taken down by `factor` to `region` of `picture`, that
    /// develop's picture reduced, with what the crop hid of its window
    /// under `shown`: none where none is kept for this picture. No
    /// model runs.
    fn fill_read(
        &mut self,
        _patch: &Patch,
        _region: &Region,
        _picture: &WorkingImage,
        _factor: usize,
        _full: (usize, usize),
        _shown: Option<&crate::shown::Shown>,
    ) -> Option<crate::ai::FillValues> {
        None
    }

    /// Whether a fill left unmade in `retouch` could be made now.
    fn could_fill_more(&mut self, retouch: &Retouch, picture: &WorkingImage) -> bool;

    /// Whether a fill made or served since this was last asked is a
    /// removal made below its size for the card's memory, taken.
    fn stepped_down(&mut self) -> bool {
        false
    }

    /// The size the film prints its frame at on the CPU, for a stage
    /// that names none: a window's drag that planned the print on the
    /// device asks the CPU, should the device decline or fail it, for
    /// the quick print it would have made without one
    /// ([`crate::film::quick`]), not the whole frame's. None (the
    /// frame's own size) for every other walk. Asked as the CPU's
    /// print begins, so the asker knows it was made.
    fn film_on_cpu(&mut self) -> Option<(usize, usize)> {
        None
    }

    /// The device is about to print the film of a picture of `pixels`,
    /// holding `need` bytes at its peak: a chance to let go of model
    /// sessions the print would not fit beside. On unified memory the
    /// device has no free figure for the print to ask
    /// ([`crate::ai::op_room`]).
    fn film_ahead(&mut self, _pixels: u64, _need: u64) {}

    /// An op on the device is short of the card for its `need` bytes,
    /// `free` there ([`crate::ai::op_room`]): let go of the idle model sessions kept
    /// there. Whether any went, for the op to ask the card again rather
    /// than run on the CPU.
    fn let_go_for_op(&mut self, _need: u64, _free: u64) -> bool {
        false
    }

    /// The retouch is about to ask for its fills, over `picture`: a
    /// chance to count what is ahead before the first is asked.
    fn fills_ahead(&mut self, _retouch: &Retouch, _picture: &WorkingImage) {}

    /// The learned masks' rasters, made on `base` (and on `patched`
    /// where a patch meets a shape) as `how` says.
    fn rasters(
        &mut self,
        how: Masks,
        base: &Arc<WorkingImage>,
        patched: Option<Patched<'_>>,
        meta: &Meta,
    ) -> Rasters;

    /// The rasters `light`'s masks are read from before the film prints:
    /// [`Models::rasters`], but for a walk that makes none, a window's,
    /// what is there already without a model run.
    fn film_rasters(
        &mut self,
        how: Masks,
        _light: &greycard_edit::FilmLight,
        base: &Arc<WorkingImage>,
        patched: Option<Patched<'_>>,
        meta: &Meta,
    ) -> Rasters {
        self.rasters(how, base, patched, meta)
    }
}

/// No models at all: the command line's, and a test's.
pub struct NoModels;

impl Models for NoModels {
    fn can_denoise(&mut self, model: &'static greycard_ai::Model) -> Result<(), NoLearned> {
        Err(NoLearned::Missing(model))
    }

    fn denoise(
        &mut self,
        model: &'static greycard_ai::Model,
        _: &RawFrame,
        _: &Prepared,
    ) -> Result<Vec<f32>, NoLearned> {
        Err(NoLearned::Missing(model))
    }

    fn fill(&mut self, _: &Patch, _: &Region, _: &WorkingImage) -> Option<crate::ai::FillValues> {
        None
    }

    fn could_fill_more(&mut self, _: &Retouch, _: &WorkingImage) -> bool {
        false
    }

    fn rasters(
        &mut self,
        _: Masks,
        _: &Arc<WorkingImage>,
        _: Option<Patched<'_>>,
        _: &Meta,
    ) -> Rasters {
        Rasters::new()
    }
}

/// The background work a develop holds, and the give-way the prefetch
/// asks between its steps.
pub trait Hold {
    /// Hold the background work while a walk runs, or let it go.
    fn hold(&self, _on: bool) {}

    /// Asked before each stage: whether to stop the walk there.
    fn give_way(&self, _next: &Stage) -> bool {
        false
    }

    /// Asked before step `at` of `steps`, an op to run at `plan[at]`:
    /// whether to stop the walk there. A hold that weighs what the walk
    /// would keep ahead of it against what a newer request needs reads
    /// the list; any other answers as [`Hold::give_way`] does.
    fn give_way_at(&self, steps: &Steps, plan: &[Place], at: usize) -> bool {
        let _ = plan;
        match &steps.steps[at] {
            Step::Op(stage) => self.give_way(stage),
            _ => false,
        }
    }

    /// Asked inside a stage that can stop part way and leave its
    /// picture as it was (the highlight fill, between its parts, the
    /// learned denoiser between its tiles, the Mimizan demosaic between
    /// its bank's priors, the viewport's sharpen between its
    /// submissions): whether to stop the walk there.
    fn give_way_inside(&self, _stage: &Stage) -> bool {
        false
    }

    /// Whether the editor is stopping, for a walk that gives way to
    /// nothing else ([`Leaving`]).
    fn leaving(&self) -> bool {
        false
    }

    /// Whether a device error short of a lost device leaves the
    /// session its context, this walk going on on the CPU: a walk
    /// nobody waits on (a prefetch) or a file's (an export) is not
    /// worth the session's device over a failure that may be its own,
    /// such as running out of memory on a large frame. A failed read
    /// back leaves it to every walk ([`keeps_device`]).
    fn keeps_device(&self) -> bool {
        false
    }

    /// How long one of the submissions of the ops a slider moves may run
    /// (the denoise, the defringe, the local contrast, the dehaze, and
    /// the sharpen): the default's, or for a walk nobody waits on (the settle)
    /// or one made while a slider is held a short one, so the window's
    /// frames queued behind it are drawn on time.
    fn budget(&self) -> greycard_gpu::Budget {
        greycard_gpu::Budget::DEFAULT
    }
}

/// Whether the walk's picture is an X-Trans mosaic.
fn on_xtrans(st: &Carried) -> bool {
    matches!(&st.buf, Buf::Mosaic(p) if p.pattern.as_ref().is_some_and(|p| p.is_xtrans()))
}

/// Whether `e`, met by a walk under `hold` on `ctx`, leaves the session
/// its context. A read back that failed short of a lost device leaves
/// it to any walk (issue 694: one map's callback another thread
/// dropped had put the window's develop on the CPU until a restart),
/// the rest of the frame on the CPU, unless [`READ_BACK_TRIES`] have
/// failed running: a device whose read backs keep failing costs every
/// frame its run there and again here.
fn keeps_device(
    hold: &dyn Hold,
    e: &greycard_gpu::Error,
    ctx: Option<&greycard_gpu::Context>,
) -> bool {
    match e {
        greycard_gpu::Error::Lost(_) => false,
        _ if hold.keeps_device() => true,
        greycard_gpu::Error::ReadBack(_) => {
            ctx.is_some_and(|ctx| !ctx.is_lost() && ctx.read_back_failed() < READ_BACK_TRIES)
        }
        _ => false,
    }
}

/// The read backs failed running, with none landed between, at which
/// a walk the session waits on lets the context go.
const READ_BACK_TRIES: u32 = 3;

/// Nothing to hold and never a give-way: the viewport's walk, and the
/// tests'.
pub struct NoHold;

impl Hold for NoHold {}

/// A walk that gives way once the editor is stopping, as the hold it is
/// of says ([`Hold::leaving`]), and to nothing else that hold would.
pub struct Leaving<'a>(pub &'a dyn Hold);

impl Hold for Leaving<'_> {
    fn give_way(&self, _next: &Stage) -> bool {
        self.0.leaving()
    }

    fn give_way_inside(&self, _stage: &Stage) -> bool {
        self.0.leaving()
    }
}

/// An export's walk: nothing to hold, a give-way only once `stop` is
/// set (its set canceled), between stages and inside those that can
/// stop part way; and a device error on its frame, short of a lost
/// device, runs that frame on the CPU and leaves the session its
/// context, so one large file never puts the viewport on the CPU.
pub struct ExportHold {
    pub stop: greycard_core::stop::Stop,
}

impl Hold for ExportHold {
    fn give_way(&self, _next: &Stage) -> bool {
        self.stop.is_stopped()
    }

    fn give_way_inside(&self, _stage: &Stage) -> bool {
        self.stop.is_stopped()
    }

    fn keeps_device(&self) -> bool {
        true
    }
}

/// What a kept point holds of the picture.
#[derive(Clone)]
enum KeptBuf {
    Pair {
        model: Arc<WorkingImage>,
        plain: Arc<WorkingImage>,
    },
    Working(Arc<WorkingImage>),
    Device(Arc<greycard_gpu::Image>),
    /// The camera picture before the highlight fill ([`Keep::Camera`]),
    /// a learned pair's network half beside it, and what the move into
    /// the working space reads of the prepare: its mosaic let go.
    Camera {
        prepared: Arc<Prepared>,
        rgb: Arc<Vec<f32>>,
        network: Option<Arc<Vec<f32>>>,
    },
}

impl KeptBuf {
    /// A camera picture kept: copied, since the walk goes on to fill
    /// its own in place; the prepare's mosaic and the CA's reference,
    /// which nothing after the demosaic reads, left out, and never
    /// copied (set aside while the rest is, and put back).
    fn camera(prepared: &mut Prepared, rgb: &[f32], network: Option<&[f32]>) -> Self {
        let samples = std::mem::take(&mut prepared.samples);
        let reference = prepared.ca_reference.take();
        let copy = prepared.clone();
        prepared.samples = samples;
        prepared.ca_reference = reference;
        KeptBuf::Camera {
            prepared: Arc::new(copy),
            rgb: Arc::new(rgb.to_vec()),
            network: network.map(|n| Arc::new(n.to_vec())),
        }
    }

    fn buf(&self) -> Buf {
        match self {
            KeptBuf::Camera {
                prepared,
                rgb,
                network: None,
            } => Buf::Camera {
                prepared: (**prepared).clone(),
                rgb: (**rgb).clone(),
            },
            KeptBuf::Camera {
                prepared,
                rgb,
                network: Some(network),
            } => Buf::CameraPair {
                prepared: (**prepared).clone(),
                network: (**network).clone(),
                plain: (**rgb).clone(),
            },
            KeptBuf::Pair { model, plain } => Buf::Pair {
                model: model.clone(),
                plain: plain.clone(),
            },
            KeptBuf::Working(image) => Buf::Working(image.clone()),
            KeptBuf::Device(image) => Buf::Device(image.clone()),
        }
    }
}

/// A retouch as a walk applied it, and the Fill patches it left as
/// they were, by id: a walk that starts past it never asks for its
/// fills, and the masks must still know where the picture is the
/// base's.
#[derive(Clone)]
struct Applied {
    retouch: Retouch,
    unmade: Vec<u64>,
    /// What the crop showed where it reached a Fill's window.
    shown: Option<crate::shown::Shown>,
}

/// What the stages up to a kept point measured, and the sources the
/// retouch chose: a walk that starts from the point reports them as
/// its own, since its picture is theirs.
#[derive(Clone, Default)]
struct Ran {
    ca: Option<CaStats>,
    filled: Option<Filled>,
    detail: Option<LocalContrastStats>,
    dehaze: Option<DehazeStats>,
    negative: Option<NegativeStats>,
    sources: Vec<Patch>,
}

impl Ran {
    fn of(walked: &Walked) -> Self {
        Self {
            ca: walked.ca,
            filled: walked.filled.clone(),
            detail: walked.detail,
            dehaze: walked.dehaze,
            negative: walked.negative,
            sources: walked.sources.clone(),
        }
    }
}

/// One point a walk kept.
#[derive(Clone)]
struct Point {
    keep: Keep,
    steps: Vec<Step>,
    places: Vec<Place>,
    buf: KeptBuf,
    meta: Meta,
    taps: Taps,
    /// The retouch this point's picture carries; none before the
    /// retouch.
    retouch: Option<Applied>,
    ran: Ran,
    /// A learned pair's: what its network ran by
    /// ([`Models::denoises_by`]).
    by: DenoisedBy,
    /// A learned pair kept through a walk with the learned denoiser off
    /// ([`Kept::rests_at`]).
    rested: bool,
}

/// The learned denoiser's pair [`Kept::drop_pair`] let go: its pictures
/// are freed when this is dropped, on whichever thread that is.
#[must_use = "dropping it frees the pair's pictures here"]
pub struct DroppedPair(Vec<Point>);

#[cfg(test)]
impl DroppedPair {
    /// A pair of no pictures.
    pub(crate) fn empty_by_test() -> Self {
        Self(Vec::new())
    }
}

/// What walks keep for the walks after them. A clone shares every
/// picture it holds, and is a walk's own to resume from and keep in
/// without touching the original's.
#[derive(Clone, Default)]
pub struct Kept {
    /// The input every picture here was made from; none before a walk.
    from: Option<MadeFrom>,
    points: Vec<Point>,
    /// The masks' bands, with the steps to the picture they were made
    /// from and what was asked of them.
    planes: Option<KeptPlanes>,
    /// The sharpen's delta the last walk that made one made.
    sharpen: Option<SharpenTap>,
    /// A picture's upload, with the picture it was made from: the very
    /// one, not one of the same steps, since a picture made again with
    /// a step in another place (the CA on the CPU for an export) is not
    /// the same to the bit.
    uploaded: Option<(Arc<WorkingImage>, Arc<greycard_gpu::Image>)>,
    /// The dehaze's reduced copy on the device's picture, with the
    /// steps to the picture it was read off.
    haze: Option<(Vec<Step>, Arc<dehaze::Reduced>)>,
    /// What the lens blur's prepare made on the device, with the very
    /// picture it was made from: a viewport's Amount drag blurs again
    /// from it.
    blurred: Option<crate::lens_blur::Prepared>,
    /// A held slider's picture before the film, on the device, with the
    /// very picture it was made from and what the finish reads of it.
    film_scene: Option<(Arc<WorkingImage>, Arc<greycard_gpu::Image>, BeforeFilm)>,
    /// What a held slider's film prints by on the device.
    film_made: Option<Arc<crate::film::Made>>,
    /// The refined masks' picture, with the steps to the picture it
    /// was tapped from.
    mask_picture: Option<(Vec<Step>, Arc<greycard_render::refine::MaskPicture>)>,
    /// The highlight fill's fields the last walk that made them made,
    /// with the steps and places they were made by: applied again by a
    /// walk of the same, and the window's stand-in under another white.
    fill: Option<Arc<KeptFill>>,
}

/// An input as a [`Kept`] knows it: its own allocation, held weakly so
/// no other input can take its address while the `Kept` lives. Two
/// frames of a burst under one synced edit have equal steps, and are
/// never taken for one another.
#[derive(Clone)]
enum MadeFrom {
    Raw(std::sync::Weak<RawFrame>),
    Picture(std::sync::Weak<WorkingImage>),
}

impl MadeFrom {
    fn of(input: &Input) -> Self {
        match input {
            Input::Raw(frame) => MadeFrom::Raw(Arc::downgrade(frame)),
            Input::Picture { image, .. } => MadeFrom::Picture(Arc::downgrade(image)),
        }
    }

    /// Whether two are one input's.
    fn same(&self, other: &MadeFrom) -> bool {
        match (self, other) {
            (MadeFrom::Raw(a), MadeFrom::Raw(b)) => std::sync::Weak::ptr_eq(a, b),
            (MadeFrom::Picture(a), MadeFrom::Picture(b)) => std::sync::Weak::ptr_eq(a, b),
            _ => false,
        }
    }

    fn is(&self, input: &Input) -> bool {
        match (self, input) {
            (MadeFrom::Raw(w), Input::Raw(frame)) => std::ptr::eq(w.as_ptr(), Arc::as_ptr(frame)),
            (MadeFrom::Picture(w), Input::Picture { image, .. }) => {
                std::ptr::eq(w.as_ptr(), Arc::as_ptr(image))
            }
            _ => false,
        }
    }
}

#[derive(Clone)]
struct KeptPlanes {
    steps: Vec<Step>,
    wants: DetailWants,
    haze_after: Option<greycard_core::develop::local_contrast::LocalContrastOptions>,
    level_scale: f32,
    planes: Arc<DetailPlanes>,
}

impl KeptPlanes {
    /// Whether these are the bands of the picture `to` makes, with
    /// every band `wants` asks for and a haze read after `haze_after`
    /// at `level_scale`.
    fn serves(
        &self,
        to: &[Step],
        wants: &DetailWants,
        haze_after: Option<greycard_core::develop::local_contrast::LocalContrastOptions>,
        level_scale: f32,
    ) -> bool {
        same_picture(&self.steps, to)
            && self.level_scale == level_scale
            && self.wants.covers(wants)
            && (!wants.haze || self.haze_after == haze_after)
    }
}

/// Whether a point that ran at `kept` may serve a plan of `plan`: a
/// step the device ran serves only a plan that puts it there.
fn allowed(kept: &[Place], plan: &[Place]) -> bool {
    kept.iter()
        .zip(plan)
        .all(|(k, p)| *k == Place::Cpu || *k == *p)
}

/// [`allowed`], for a point whose steps `map` puts at those indices of
/// the walk's ([`align`]).
fn allowed_at(kept: &[Place], map: &[Option<usize>], plan: &[Place]) -> bool {
    kept.iter()
        .zip(map)
        .all(|(k, j)| *k == Place::Cpu || j.is_none_or(|j| plan.get(j) == Some(k)))
}

/// A step as the picture sees it: none for a keep, which changes
/// nothing, and the learned masks' tap whatever its purpose makes of
/// it, since the picture it reads is the same. The lists of two
/// purposes are one list so far as these agree.
fn keyed(step: &Step) -> Option<Step> {
    match step {
        Step::Keep(_) => None,
        Step::Tap(Tap::Masks(_)) => Some(Step::Tap(Tap::Masks(Masks::OnAsk))),
        step => Some(step.clone()),
    }
}

/// Whether two lists of steps make the same picture ([`keyed`]).
fn same_picture(a: &[Step], b: &[Step]) -> bool {
    a.iter().filter_map(keyed).eq(b.iter().filter_map(keyed))
}

/// Where a walk of `steps` goes on from a point kept after `kept`, when
/// those make the same picture as the start of `steps` ([`keyed`]):
/// the index in `steps` past the last of them, and the index in
/// `steps` of each of `kept` (none for a keep).
fn align(kept: &[Step], steps: &[Step]) -> Option<(usize, Vec<Option<usize>>)> {
    let mut j = 0;
    let mut map = Vec::with_capacity(kept.len());
    for step in kept {
        let Some(want) = keyed(step) else {
            map.push(None);
            continue;
        };
        while matches!(steps.get(j), Some(Step::Keep(_))) {
            j += 1;
        }
        if keyed(steps.get(j)?) != Some(want) {
            return None;
        }
        map.push(Some(j));
        j += 1;
    }
    Some((j, map))
}

/// Whether a point a walk would keep after `kept` (run at `places`),
/// at `keep`, would be one a walk of `steps` under `plan` starts from:
/// as [`Kept::resume`] finds a point, its steps the start of the walk's
/// picture and its places allowed, or as [`Kept::turned`] turns a base
/// or a pair made at another turn. What a point holds (a picture on
/// the device, a retouch's unmade fills, the masks' bands) is not
/// weighed: an answer of yes where the point would not serve only lets
/// a walk go on as it would have.
pub(crate) fn would_resume(
    kept: &[Step],
    places: &[Place],
    keep: Keep,
    steps: &Steps,
    plan: &[Place],
) -> bool {
    if align(kept, &steps.steps).is_some_and(|(_, map)| allowed_at(places, &map, plan)) {
        return true;
    }
    let (have, want) = (turnless(kept), turnless(&steps.steps));
    matches!(keep, Keep::Base | Keep::Pair)
        && allowed(places, plan)
        && have.len() <= want.len()
        && have == want[..have.len()]
        && commutes_after_turn(kept)
        && steps.at(keep).is_some()
        && turn_of(kept)
            .zip(turn_of(&steps.steps))
            .and_then(|(from, to)| relative(from, to))
            .is_some()
}

impl Kept {
    /// Nothing kept.
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind what is kept to `input`: kept for another input, all of it
    /// is let go first, so a walk never resumes from another frame's
    /// pictures however equal the steps.
    fn bind(&mut self, input: &Input) {
        if self.from.as_ref().is_some_and(|f| f.is(input)) {
            return;
        }
        if !self.points.is_empty() {
            log::debug!("the kept points were another input's; let go");
        }
        *self = Self {
            from: Some(MadeFrom::of(input)),
            ..Self::default()
        };
    }

    /// Take what is kept as made from `input`, as it is: for a caller
    /// that knows `input` is the very frame these were made from,
    /// decoded again (the shelf, by the file's path, its stat, and what
    /// its decode said).
    pub fn adopt(&mut self, input: &Input) {
        self.from = Some(MadeFrom::of(input));
    }

    /// Whether no point is kept: no picture to start a walk from.
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Whether anything is kept at `keep`.
    pub fn holds(&self, keep: Keep) -> bool {
        self.points.iter().any(|p| p.keep == keep)
    }

    /// Whether a point kept for `steps` serves `plan` at `keep`.
    pub fn serves(&self, steps: &Steps, plan: &[Place], keep: Keep) -> bool {
        let Some(at) = steps.at(keep) else {
            return false;
        };
        self.points.iter().any(|p| {
            p.keep == keep
                && same_picture(&p.steps, &steps.steps[..=at])
                && align(&p.steps, &steps.steps)
                    .is_some_and(|(_, map)| allowed_at(&p.places, &map, plan))
        })
    }

    /// The point a walk of `steps` under `plan` starts from: the last
    /// one whose steps make the picture the start of its own make
    /// ([`align`]), whatever purpose kept it, and whose places the plan
    /// allows, its patched picture only while no fill left unmade in it
    /// could be made now. The points past it are let go, as they were
    /// another list's.
    fn resume(&mut self, steps: &Steps, plan: &[Place], models: &mut dyn Models) -> Option<usize> {
        let found = self
            .points
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let (at, map) = align(&p.steps, &steps.steps)?;
                let serves = self.point_serves(p, steps, plan, at, &map)
                    && (!p.rested
                        || learned_of(&p.steps)
                            .is_some_and(|model| models.denoises_by(model) == p.by))
                    && match (&p.retouch, &p.buf) {
                        (Some(a), KeptBuf::Working(image)) if !a.unmade.is_empty() => {
                            models.shown(a.shown.as_ref());
                            !models.could_fill_more(&a.retouch, image)
                        }
                        _ => true,
                    };
                serves.then_some((i, (at, p.steps.len())))
            })
            .max_by_key(|(_, key)| *key)?;
        let (best, (at, _)) = found;
        let keep: Vec<bool> = self
            .points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                i == best
                    || align(&p.steps, &steps.steps).is_some_and(|(a, _)| a <= at)
                    || Self::rests_at(p, steps).is_some()
            })
            .collect();
        let index = keep[..best].iter().filter(|k| **k).count();
        let mut flags = keep.into_iter();
        self.points.retain(|_| flags.next().unwrap_or(false));
        self.mark_rested(steps);
        self.drop_orphaned_upload();
        Some(index)
    }

    /// Where a walk of `steps`, which runs no learned denoiser, meets
    /// point `p`, a learned pair of the very list `steps` is with the
    /// denoiser on: the index in `steps` past the move into the working
    /// space, and the index there of each of `p`'s steps ([`align`]).
    /// None for any other point and any other list. Nor where a
    /// highlight fill reads the clipped cells: it is made on the
    /// network's picture, and its rounds hold as few pictures as they
    /// can.
    fn rests_at(p: &Point, steps: &Steps) -> Option<(usize, Vec<Option<usize>>)> {
        if p.keep != Keep::Pair || learned_of(&steps.steps).is_some() {
            return None;
        }
        let made = undenoised(&p.steps);
        if made
            .iter()
            .any(|s| matches!(s, Step::Op(Stage::Prepare(p)) if p.settings.clip_codes))
        {
            return None;
        }
        align(&made, &undenoised(&steps.steps))
    }

    /// The learned pair marked as resting through a walk of `steps`, or
    /// as in use by one.
    fn mark_rested(&mut self, steps: &Steps) {
        let off = learned_of(&steps.steps).is_none();
        for p in self.points.iter_mut().filter(|p| p.keep == Keep::Pair) {
            p.rested = off;
        }
    }

    /// The start of a walk of `steps` under `plan` with the learned
    /// denoiser off from the plain half of the pair resting here, which
    /// is that walk's own picture after its move into the working space,
    /// to the bit: the same demosaic of the same mosaic, moved by the
    /// same code. Only where every step ran where `plan` puts it, so
    /// neither a device's demosaic stands in for the CPU's nor the
    /// CPU's for a device's; and, with a CA correction, only where the
    /// walk measures the noise too, which X-Trans's reads.
    fn start_from_plain(
        &self,
        steps: &Steps,
        plan: &[Place],
    ) -> Option<(usize, Carried, Vec<Place>)> {
        let (p, (at, map)) = self
            .points
            .iter()
            .find_map(|p| Some((p, Self::rests_at(p, steps)?)))?;
        let KeptBuf::Pair { plain, .. } = &p.buf else {
            return None;
        };
        let mut places = vec![Place::Cpu; at];
        for (place, j) in p.places.iter().zip(&map) {
            if let Some(j) = *j {
                if plan.get(j) != Some(place) {
                    return None;
                }
                places[j] = *place;
            }
        }
        let settings = settings_of(steps);
        let ran = steps.ops().find_map(|s| match s {
            Stage::Demosaic(ran, _) => Some(*ran),
            _ => None,
        })?;
        let measures = core_develop::wants_noise(&DevelopSettings {
            demosaic: ran,
            ..settings.clone()
        });
        if !measures && steps.ops().any(|s| matches!(s, Stage::Ca(_))) {
            return None;
        }
        Some((
            at,
            Carried {
                buf: Buf::Working(plain.clone()),
                meta: Meta {
                    // The network is the pair's demosaic, so the pair
                    // says nothing of the one the edit chose.
                    gave_way: demosaic_gave_way(ran, settings.demosaic),
                    ..p.meta.clone()
                },
                taps: p.taps.clone(),
                retouch: None,
                unlit: None,
                ran: p.ran.clone(),
                settings,
            },
            places,
        ))
    }

    /// Whether point `p`, whose steps make the start of `steps`' picture
    /// up to `at` ([`align`], `map`), serves a walk under `plan`: its
    /// places allowed, and a picture on the device only for a walk that
    /// goes on there. Nor one past the masks' bands without them: they are
    /// made beside the walk, and one that stopped before they landed kept
    /// none. A retouch's unmade fills are [`Kept::resume`]'s.
    fn point_serves(
        &self,
        p: &Point,
        steps: &Steps,
        plan: &[Place],
        at: usize,
        map: &[Option<usize>],
    ) -> bool {
        // The walk's next stage, past its own keeps there.
        let next = (at..steps.steps.len())
            .find(|&k| !matches!(steps.steps[k], Step::Keep(_)))
            .unwrap_or(steps.steps.len());
        allowed_at(&p.places, map, plan)
            // A picture on the device serves only a walk that goes on
            // there: the viewport's texture is made by a run, not from
            // a picture left on the device.
            && (!matches!(p.buf, KeptBuf::Device(_))
                || (plan.get(next) == Some(&Place::Gpu)
                    && !matches!(steps.steps.get(next), Some(Step::Op(Stage::Finish(_))))))
            && (p.taps.planes.is_some()
                || !matches!(self.tapped_planes(&steps.steps[..at]), Some(None)))
    }

    /// The masks' bands kept here that the tap in `steps` would make: none
    /// inside where they are not kept, and none at all without a tap.
    fn tapped_planes(&self, steps: &[Step]) -> Option<Option<Arc<DetailPlanes>>> {
        steps.iter().enumerate().find_map(|(t, s)| match s {
            Step::Tap(Tap::Planes {
                wants,
                haze_after,
                level_scale,
                ..
            }) => Some(
                self.planes
                    .as_ref()
                    .filter(|k| k.serves(&steps[..t], wants, *haze_after, *level_scale))
                    .map(|k| k.planes.clone()),
            ),
            _ => None,
        })
    }

    /// Whether point `p` is a base or a pair that [`Kept::turned`] turns
    /// for a walk of `steps` under `plan`.
    fn turns_to(p: &Point, steps: &Steps, plan: &[Place]) -> bool {
        let want = turnless(&steps.steps);
        let Some(to) = turn_of(&steps.steps[..]) else {
            return false;
        };
        matches!(p.keep, Keep::Base | Keep::Pair)
            && !matches!(p.buf, KeptBuf::Device(_))
            && allowed(&p.places, plan)
            && turnless(&p.steps) == want[..turnless(&p.steps).len().min(want.len())]
            && commutes_after_turn(&p.steps)
            && steps.at(p.keep).is_some()
            && turn_of(&p.steps)
                .and_then(|from| relative(from, to))
                .is_some()
    }

    /// The kept base and the learned pair made at another turn, each
    /// turned to this one where nothing after the turn minds which way
    /// up it is: the index of the later of them, now turned. A base
    /// blended at an end of the strength shares the pair's picture, and
    /// still does turned. The masks' tap reads the base, so it reads the
    /// turned one.
    fn turned(&mut self, steps: &Steps, plan: &[Place]) -> Option<usize> {
        let to = turn_of(&steps.steps[..])?;
        let fits = |p: &Point| Self::turns_to(p, steps, plan);
        if !self.points.iter().any(fits) {
            return None;
        }
        let mut points: Vec<Point> = std::mem::take(&mut self.points)
            .into_iter()
            .filter(fits)
            .collect();
        points.sort_by_key(|p| p.steps.len());
        // Each picture turned once, and shared on where it was shared.
        let mut done: Vec<(*const WorkingImage, Arc<WorkingImage>)> = Vec::new();
        for p in &mut points {
            let from = turn_of(&p.steps).expect("fits");
            let q = relative(from, to).expect("fits");
            let o = quarters(q).expect("a turn that moves");
            let mut turn = |image: &Arc<WorkingImage>| {
                let at = Arc::as_ptr(image);
                if let Some((_, t)) = done.iter().find(|(p, _)| *p == at) {
                    return t.clone();
                }
                let t = Arc::new(core_develop::orient((**image).clone(), o));
                done.push((at, t.clone()));
                t
            };
            p.buf = match &p.buf {
                KeptBuf::Pair { model, plain } => KeptBuf::Pair {
                    model: turn(model),
                    plain: turn(plain),
                },
                KeptBuf::Working(image) => KeptBuf::Working(turn(image)),
                KeptBuf::Device(_) | KeptBuf::Camera { .. } => unreachable!("fits"),
            };
            if let (KeptBuf::Working(image), Some((_, tapped))) = (&p.buf, p.taps.masks.as_mut()) {
                *tapped = image.clone();
            }
            if q % 2 == 1 {
                p.meta.full = (p.meta.full.1, p.meta.full.0);
            }
            let n = steps.at(p.keep).expect("fits");
            p.steps = steps.steps[..=n].to_vec();
            p.places = plan[..=n].to_vec();
        }
        self.planes = None;
        self.sharpen = None;
        self.uploaded = None;
        self.haze = None;
        self.blurred = None;
        self.film_scene = None;
        self.points = points;
        Some(self.points.len() - 1)
    }

    fn put(&mut self, point: Point) {
        self.points.retain(|p| p.keep != point.keep);
        self.points.push(point);
        self.drop_orphaned_upload();
    }

    /// The upload, and the dehaze's copy read off its run, let go once
    /// no point holds the picture it was made from: that picture was
    /// made again (one with no device, its CA on the CPU), and the upload
    /// would hold the old one for nothing until the next run.
    fn drop_orphaned_upload(&mut self) {
        let held = |from: &Arc<WorkingImage>| {
            self.points
                .iter()
                .any(|p| matches!(&p.buf, KeptBuf::Working(image) if Arc::ptr_eq(image, from)))
        };
        if self.uploaded.as_ref().is_some_and(|(from, _)| !held(from)) {
            self.uploaded = None;
            self.haze = None;
        }
        if self.blurred.as_ref().is_some_and(|b| !b.held_by(&held)) {
            self.blurred = None;
        }
        if (self.film_scene.as_ref()).is_some_and(|(from, ..)| !held(from)) {
            self.film_scene = None;
        }
    }

    /// Take the picture kept in memory at `keep` out of what is kept.
    pub fn take_working(&mut self, keep: Keep) -> Option<Arc<WorkingImage>> {
        let i = self
            .points
            .iter()
            .position(|p| p.keep == keep && matches!(p.buf, KeptBuf::Working(_)))?;
        let KeptBuf::Working(image) = self.points.remove(i).buf else {
            unreachable!("found in memory")
        };
        self.drop_orphaned_upload();
        Some(image)
    }

    /// Let go of every point past a retouch that left a fill unmade,
    /// on the device or not: the walk after starts before the retouch
    /// and asks for those fills again.
    pub fn drop_unmade(&mut self) {
        self.points
            .retain(|p| p.retouch.as_ref().is_none_or(|a| a.unmade.is_empty()));
        self.drop_orphaned_upload();
    }

    /// Let go of everything kept on the device: its context is gone.
    pub fn forget_device(&mut self) {
        self.points.retain(|p| !matches!(p.buf, KeptBuf::Device(_)));
        self.uploaded = None;
        self.haze = None;
        self.blurred = None;
        self.film_scene = None;
        self.film_made = None;
    }

    /// Let go of the picture before the sharpen where the device holds
    /// it: the last develop's, under the Detail section as it was. A
    /// Detail slider that moves has no more use for it.
    pub fn forget_pre_sharpen(&mut self) {
        self.points
            .retain(|p| p.keep != Keep::PreSharpen || !matches!(p.buf, KeptBuf::Device(_)));
    }

    /// The picture on screen rests ([`greycard_gpu::Context::at_rest`]):
    /// the lens blur's planes, kept through a drag, go where `ctx` keeps
    /// none at rest (off a discrete card).
    pub fn at_rest(&mut self, ctx: &greycard_gpu::Context) {
        if !ctx.keeps_lens_blur_planes() {
            self.blurred = None;
        }
    }

    /// What a frame left behind keeps: the base, the patched picture,
    /// and the learned denoiser's pair, in memory. Everything on the
    /// device goes, which it would hold for a frame not on screen, and
    /// the masks' bands, which are made again beside the develop and
    /// cost as much as the base. The pair is two pictures the size of
    /// the base, kept only while the shelf has room for it
    /// ([`Kept::drop_pair`]), and never for a frame whose denoiser is
    /// off.
    pub fn shelve(&mut self) {
        self.forget_device();
        self.points
            .retain(|p| matches!(p.keep, Keep::Pair | Keep::Base | Keep::Patched) && !p.rested);
        self.planes = None;
        self.sharpen = None;
        self.mask_picture = None;
        // The highlight fill's fields go with the last picture made by
        // a fill: kept for a frame whose fill is off, they would hold up
        // to 72 MB at 24 MP for nothing.
        if !self.points.iter().any(|p| {
            p.steps
                .iter()
                .any(|s| matches!(s, Step::Op(Stage::HighlightFill(_))))
        }) {
            self.fill = None;
        }
    }

    /// Let go of the learned denoiser's pair: a move of the strength
    /// after makes it again, from the denoiser's answer. The pair's
    /// pictures are freed where the [`DroppedPair`] handed back is
    /// dropped.
    pub fn drop_pair(&mut self) -> DroppedPair {
        let (pair, rest) = std::mem::take(&mut self.points)
            .into_iter()
            .partition(|p| p.keep == Keep::Pair);
        self.points = rest;
        self.drop_orphaned_upload();
        DroppedPair(pair)
    }

    /// The pair [`Kept::drop_pair`] handed back, kept again: between the
    /// two, nothing was walked.
    pub fn keep_pair(&mut self, pair: DroppedPair) {
        for point in pair.0 {
            self.put(point);
        }
    }

    /// The bytes of the learned pair kept while the denoiser is off
    /// ([`Kept::drop_rested_pair`]): none where it is on, or no pair is
    /// kept.
    pub fn rested_pair_bytes(&self) -> u64 {
        if self.points.iter().any(|p| p.rested) {
            self.pair_bytes()
        } else {
            0
        }
    }

    /// Let go of the learned pair where the denoiser is off, as
    /// [`Kept::drop_pair`] does: turning it on makes the pair again.
    /// None where it is on, or no pair is kept.
    pub fn drop_rested_pair(&mut self) -> Option<DroppedPair> {
        self.points
            .iter()
            .any(|p| p.rested)
            .then(|| self.drop_pair())
    }

    /// The bytes [`Kept::drop_pair`] would let go: the pair's pictures
    /// less any the points kept after it share (a base blended at an
    /// end of the strength is one of the pair).
    pub fn pair_bytes(&self) -> u64 {
        if !self.holds(Keep::Pair) {
            return 0;
        }
        let mut bare = self.clone();
        // A clone's pair shares the pictures, so nothing is freed here.
        drop(bare.drop_pair());
        self.bytes() - bare.bytes()
    }

    /// Let go of the camera picture kept before the highlight fill: the
    /// fill it was kept for is made, or not to be.
    pub fn forget_camera(&mut self) {
        self.points.retain(|p| p.keep != Keep::Camera);
    }

    /// Take `other`'s camera picture kept before the highlight fill, of
    /// the same input: a stand-in's walk made it, and its steps are the
    /// fill's list's up to there.
    pub fn take_camera(&mut self, other: &mut Kept) {
        let Some(i) = other.points.iter().position(|p| p.keep == Keep::Camera) else {
            return;
        };
        if self
            .from
            .as_ref()
            .zip(other.from.as_ref())
            .is_none_or(|(a, b)| !a.same(b))
        {
            return;
        }
        self.put(other.points.remove(i));
    }

    /// Nothing kept at all.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The picture kept at `keep`, when it is one in memory.
    pub fn picture(&self, keep: Keep) -> Option<&Arc<WorkingImage>> {
        self.points
            .iter()
            .find(|p| p.keep == keep)
            .and_then(|p| match &p.buf {
                KeptBuf::Working(image) => Some(image),
                _ => None,
            })
    }

    /// The patched picture, only where a retouch made it.
    fn retouched(&self) -> Option<Patched<'_>> {
        let point = self.points.iter().find(|p| p.keep == Keep::Patched)?;
        debug_assert!(
            !matches!(point.buf, KeptBuf::Device(_)),
            "the patched picture is kept in memory, before any device run"
        );
        match (&point.buf, &point.retouch) {
            (KeptBuf::Working(image), Some(applied)) => Some(Patched {
                image,
                retouch: &applied.retouch,
                unmade: &applied.unmade,
                shown: applied.shown.as_ref(),
            }),
            _ => None,
        }
    }

    /// What the develop measured of the picture kept at `keep`.
    pub fn meta(&self, keep: Keep) -> Option<&Meta> {
        self.points.iter().find(|p| p.keep == keep).map(|p| &p.meta)
    }

    /// The patched picture, when a retouch made it, with the retouch as
    /// it was applied and the Fill patches it left as they were.
    pub fn patched(&self) -> Option<Patched<'_>> {
        let p = self.points.iter().find(|p| p.keep == Keep::Patched)?;
        match (&p.buf, &p.retouch) {
            (KeptBuf::Working(image), Some(applied)) => Some(Patched {
                image,
                retouch: &applied.retouch,
                unmade: &applied.unmade,
                shown: applied.shown.as_ref(),
            }),
            _ => None,
        }
    }

    /// The masks' bands kept, when they hold every band `wants` asks
    /// for, with the haze read after `haze_after` when it asks for one,
    /// and the sharpen's delta made by `sharpen` when it asks for that.
    pub fn planes_for(
        &self,
        wants: &DetailWants,
        haze_after: Option<greycard_core::develop::local_contrast::LocalContrastOptions>,
        sharpen: &SharpenOptions,
    ) -> Option<Arc<DetailPlanes>> {
        let delta = match &self.sharpen {
            Some(s) if wants.sharpen && s.options == *sharpen => Some(s),
            _ if wants.sharpen => return None,
            _ => None,
        };
        let bands = DetailWants {
            sharpen: false,
            sample: false,
            ..*wants
        };
        let planes = if bands.bands() {
            Some(
                self.planes
                    .as_ref()
                    .filter(|k| {
                        k.level_scale == sharpen.level_scale
                            && k.wants.covers(&bands)
                            && (!wants.haze || k.haze_after == haze_after)
                    })
                    .map(|k| k.planes.clone())?,
            )
        } else {
            None
        };
        let clip = self
            .points
            .last()
            .map_or(f32::INFINITY, |p| p.meta.clip_level);
        with_sharpen(planes, delta, clip)
    }

    /// Whether the base kept here and the one `other` keeps are the
    /// same picture: made by the same steps.
    pub fn same_base(&self, other: &Kept) -> bool {
        let steps = |k: &Kept| {
            k.points
                .iter()
                .find(|p| p.keep == Keep::Base)
                .map(|p| p.steps.clone())
        };
        match (steps(self), steps(other)) {
            (Some(a), Some(b)) => same_picture(&a, &b),
            _ => false,
        }
    }

    /// Whether the base kept here and the one `other` keeps are the
    /// same but for the learned denoiser: made by the same steps once
    /// the learned denoiser is taken out of each, as the engine's own
    /// path stands in for it ([`Steps::without_learned`]).
    pub fn same_base_but_learned(&self, other: &Kept) -> bool {
        let steps = |k: &Kept| {
            k.points.iter().find(|p| p.keep == Keep::Base).map(|p| {
                Steps {
                    steps: p.steps.clone(),
                    skipped: Vec::new(),
                }
                .without_learned()
                .steps
            })
        };
        match (steps(self), steps(other)) {
            (Some(a), Some(b)) => same_picture(&a, &b),
            _ => false,
        }
    }

    /// Let go of the refined masks' picture: the edit refines no mask.
    pub fn forget_mask_picture(&mut self) {
        self.mask_picture = None;
    }

    /// The refined masks' picture a walk on the CPU tapped.
    pub fn mask_picture(&self) -> Option<&Arc<greycard_render::refine::MaskPicture>> {
        self.mask_picture.as_ref().map(|(_, picture)| picture)
    }

    /// The bytes of the pictures kept in memory, each counted once
    /// however many points share it, the sharpen's guide a point holds
    /// in memory among them, and the refined masks' picture.
    pub fn bytes(&self) -> u64 {
        let mut seen: Vec<*const WorkingImage> = Vec::new();
        let mut total = 0u64;
        let mut camera = 0u64;
        let mut count = |image: &Arc<WorkingImage>| {
            let at = Arc::as_ptr(image);
            if !seen.contains(&at) {
                seen.push(at);
                total += (image.data.len() * std::mem::size_of::<f32>()) as u64;
            }
        };
        for p in &self.points {
            match &p.buf {
                KeptBuf::Pair { model, plain } => {
                    count(model);
                    count(plain);
                }
                KeptBuf::Working(image) => count(image),
                KeptBuf::Device(_) => {}
                KeptBuf::Camera {
                    prepared,
                    rgb,
                    network,
                } => {
                    let floats = rgb.len() + network.as_ref().map_or(0, |n| n.len());
                    let codes = prepared.clip_codes.as_ref().map_or(0, |c| c.codes.len());
                    camera += (floats * std::mem::size_of::<f32>() + codes) as u64;
                }
            }
            // Dehazed, the guide is a picture of its own.
            if let Some(SharpenGuide::Working(guide)) = &p.taps.sharpen_guide {
                count(guide);
            }
        }
        total
            + camera
            + self.mask_picture().map_or(0, |p| p.bytes())
            + self.fill.as_ref().map_or(0, |f| f.bytes() as u64)
    }

    /// The highlight fill's fields kept, with what made them.
    pub fn fill(&self) -> Option<&Arc<KeptFill>> {
        self.fill.as_ref()
    }

    /// Whether a walk of `steps` under `plan` would start past step
    /// `at`: from a point kept here that serves it ([`Kept::resume`],
    /// a retouch's unmade fills aside), or from the base or the pair
    /// turned ([`Kept::turned`]).
    pub fn starts_past(&self, steps: &Steps, plan: &[Place], at: usize) -> bool {
        self.points.iter().any(|p| {
            align(&p.steps, &steps.steps).is_some_and(|(past, map)| {
                past > at && self.point_serves(p, steps, plan, past, &map)
            }) || (p.steps.len() > at && Self::turns_to(p, steps, plan))
        })
    }

    /// Whether the point at `keep` is a picture on the device.
    pub fn on_device(&self, keep: Keep) -> bool {
        self.points
            .iter()
            .any(|p| p.keep == keep && matches!(p.buf, KeptBuf::Device(_)))
    }

    /// The steps for which `stage` holds marked as run on the device,
    /// as a run there would have left them: for the tests of what a
    /// device's points serve.
    #[cfg(test)]
    pub(crate) fn as_if_on_device(&mut self, stage: impl Fn(&Stage) -> bool) {
        for p in &mut self.points {
            for (s, place) in p.steps.iter().zip(p.places.iter_mut()) {
                if matches!(s, Step::Op(op) if stage(op)) {
                    *place = Place::Gpu;
                }
            }
        }
    }

    /// Whether any point kept here, or the fields kept, was made by a
    /// step for which `stage` holds: for the tests of what is kept.
    #[cfg(test)]
    pub(crate) fn made_by(&self, stage: impl Fn(&Stage) -> bool) -> bool {
        let any = |steps: &[Step]| steps.iter().any(|s| matches!(s, Step::Op(op) if stage(op)));
        self.points.iter().any(|p| any(&p.steps))
            || self.fill.as_ref().is_some_and(|f| any(&f.steps))
            || self.planes.as_ref().is_some_and(|k| any(&k.steps))
            || self.mask_picture.as_ref().is_some_and(|(s, _)| any(s))
    }

    /// The patched picture's upload, for the tests of what is kept.
    #[cfg(test)]
    pub(crate) fn upload(&self) -> Option<&Arc<greycard_gpu::Image>> {
        self.uploaded.as_ref().map(|(_, image)| image)
    }

    /// A held slider's scene before the film on the device, for the tests
    /// of what is kept.
    #[cfg(test)]
    pub(crate) fn film_scene(&self) -> Option<&Arc<greycard_gpu::Image>> {
        self.film_scene.as_ref().map(|(_, scene, _)| scene)
    }

    /// The dehaze's reduced copy, for the tests of what is kept.
    #[cfg(test)]
    pub(crate) fn haze_copy(&self) -> Option<&Arc<dehaze::Reduced>> {
        self.haze.as_ref().map(|(_, reduced)| reduced)
    }

    /// Whether the patched picture's upload is kept on the device.
    pub fn has_upload(&self) -> bool {
        self.uploaded.is_some()
    }

    /// Whether the dehaze's reduced copy is kept.
    pub fn has_haze(&self) -> bool {
        self.haze.is_some()
    }

    /// Whether the step `stage` of the point kept at `keep` ran on the
    /// device.
    pub fn ran_on_device(&self, keep: Keep, stage: impl Fn(&Stage) -> bool) -> bool {
        self.points.iter().any(|p| {
            p.keep == keep
                && p.steps.iter().zip(&p.places).any(|(s, place)| {
                    matches!(s, Step::Op(op) if stage(op)) && *place == Place::Gpu
                })
        })
    }
}

/// The learned denoiser `steps` run, if they do.
fn learned_of(steps: &[Step]) -> Option<&'static greycard_ai::Model> {
    steps.iter().find_map(|s| match s {
        Step::Op(Stage::Learned(model)) => Some(*model),
        _ => None,
    })
}

/// `steps` with the learned denoiser taken out as the engine's own path
/// stands in for it ([`Steps::without_learned`]), the prepare's demosaic
/// the one that runs: an X-Trans list names it there only under the
/// denoiser.
fn undenoised(steps: &[Step]) -> Vec<Step> {
    let mut out = Steps {
        steps: steps.to_vec(),
        skipped: Vec::new(),
    }
    .without_learned()
    .steps;
    let ran = out.iter().find_map(|s| match s {
        Step::Op(Stage::Demosaic(ran, _)) => Some(*ran),
        _ => None,
    });
    for s in &mut out {
        if let (Step::Op(Stage::Prepare(p)), Some(ran)) = (s, ran) {
            p.settings.demosaic = ran;
        }
    }
    out
}

/// The settings `steps`' prepare was given; the default without one.
fn settings_of(steps: &Steps) -> DevelopSettings {
    steps
        .ops()
        .find_map(|s| match s {
            Stage::Prepare(p) => Some(p.settings.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// What a mosaic's develop says where the demosaic that `ran` is not the
/// one `asked` for, the engine's default aside, which is what an edit
/// stores when nobody chose.
fn demosaic_gave_way(ran: DemosaicMethod, asked: DemosaicMethod) -> Option<String> {
    (ran != asked && asked != DemosaicMethod::default()).then(|| {
        format!(
            "the demosaic: {} is not one for this raw's mosaic; {} instead",
            asked.name(),
            ran.name()
        )
    })
}

/// The steps with every turn left out: what two lists that differ only
/// in the frame's turn share.
fn turnless(steps: &[Step]) -> Vec<Step> {
    steps
        .iter()
        .filter(|s| !matches!(s, Step::Op(Stage::Orient(_))))
        .map(|s| match s {
            Step::Op(Stage::IntoWorking {
                profile,
                profile_look,
                look_baseline,
                gain_table,
                ..
            }) => Step::Op(Stage::IntoWorking {
                profile: profile.clone(),
                profile_look: *profile_look,
                look_baseline: *look_baseline,
                gain_table: *gain_table,
                orientation: Orientation::Normal,
            }),
            s => s.clone(),
        })
        .collect()
}

/// Whether everything after the turn in `steps` gives the same picture
/// turned, to the bit, and no tap made data on the unturned picture.
fn commutes_after_turn(steps: &[Step]) -> bool {
    steps.iter().all(|s| match s {
        Step::Op(stage) => stage.commutes_with_turn(),
        Step::Tap(Tap::Masks(m)) => *m == Masks::OnAsk,
        Step::Tap(_) => false,
        Step::Keep(_) => true,
    })
}

/// The orientation a list shows its frame in: a raw's move into the
/// working space, or a picture's turn (none for none).
fn turn_of(steps: &[Step]) -> Option<Option<Orientation>> {
    for s in steps {
        match s {
            Step::Op(Stage::IntoWorking { orientation, .. }) => return Some(Some(*orientation)),
            Step::Op(Stage::Orient(o)) => return Some(Some(*o)),
            _ => {}
        }
    }
    // A picture at no turn has no step for it.
    Some(None)
}

/// The quarter turns that take a picture shown at `from` to `to`.
fn relative(from: Option<Orientation>, to: Option<Orientation>) -> Option<u8> {
    let from = from.unwrap_or(Orientation::Normal);
    let to = to.unwrap_or(Orientation::Normal);
    (1..4u8).find(|q| from.turned(i32::from(*q)) == to)
}

/// How a walk did not end at its last step.
#[derive(Debug)]
pub enum Stopped {
    /// It gave way before this stage.
    GaveWay(&'static str),
    /// A stage failed.
    Failed(String),
}

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stopped::GaveWay(stage) => write!(f, "gave way before the {stage}"),
            Stopped::Failed(why) => f.write_str(why),
        }
    }
}

/// What a walk made.
pub struct Walked {
    /// The picture where the walk stopped: before the finish, or the
    /// viewport's texture a run on the device wrote.
    pub buf: Buf,
    pub meta: Meta,
    pub taps: Taps,
    /// The learned masks' rasters, made at the end from the tap.
    pub rasters: Rasters,
    /// The sharpen's blend, of the CPU's sharpen, for the viewport to
    /// paint where it acted.
    pub sharpen_mask: Option<Vec<f32>>,
    pub ca: Option<CaStats>,
    /// The CA's fit, when the list asked for it to be handed back.
    pub ca_fit: Option<Arc<CaFit>>,
    /// What the learned highlight fill did, where it changed anything.
    pub filled: Option<Filled>,
    pub detail: Option<LocalContrastStats>,
    pub dehaze: Option<DehazeStats>,
    /// The negative conversion's statistics, where the list ran it:
    /// the base and the black and white it used.
    pub negative: Option<NegativeStats>,
    pub sharpen: Option<SharpenStats>,
    /// The patches with the sources the retouch chose for them.
    pub sources: Vec<Patch>,
    /// The Fill patches the picture left as they were, by id, whether
    /// this walk's retouch or the kept point's it started from made it;
    /// none where no retouch made the picture.
    pub unmade: Option<Vec<u64>>,
    /// What was left of the edit: a fill refused, by name.
    pub without: Vec<String>,
    /// The kept point the walk started from; none for the decode.
    pub from: Option<Keep>,
    /// The step the walk started at: the ones before it are the kept
    /// point's, and their stats are what it measured then.
    pub begin: usize,
    /// Where each step ran, the kept ones as they ran then.
    pub places: Vec<Place>,
    /// The seconds each stage took and where, in the order they ran,
    /// for the log: those of an attempt the walk made again too.
    pub seconds: Vec<StageTime>,
}

/// Where a stage's seconds went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    Cpu,
    /// The device, its work waited for and its answer, or what it
    /// measured, read back: with it the work queued before, still running.
    Gpu,
    /// The device, until its work was queued: the work itself may end
    /// later, in the wait of whatever reads the device next or, for the
    /// viewport's last op, in the window's frame.
    Queued,
    /// The device, which declined, failed, or ran short part way; the
    /// stage ran again after.
    GivenUp,
    /// A model, on the provider its own report names, or its answer
    /// read from the cache.
    Model,
}

/// A stage's steps in the order they ran, each with its seconds.
pub type StepTimes = Vec<(Cow<'static, str>, f64)>;

/// The seconds a stage took of its develop, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct StageTime {
    pub name: &'static str,
    pub on: On,
    pub seconds: f64,
    /// Its steps' own seconds, in the order they ran, where it has them:
    /// the prepare's, and the learned denoiser's.
    pub steps: StepTimes,
}

impl StageTime {
    /// The least that shows in a line of hundredths.
    pub const WORTH_SAYING: f64 = 0.005;

    /// `name`'s time from `started` to now.
    pub fn since(name: &'static str, on: On, started: Instant) -> Self {
        Self {
            name,
            on,
            seconds: started.elapsed().as_secs_f64(),
            steps: Vec::new(),
        }
    }

    /// The time in the log's words, the stage called `name`, its steps
    /// after it: those long enough to show, and what is left of the
    /// stage as "other".
    pub fn said_as(&self, name: &str) -> String {
        let s = self.seconds;
        let mut said = match self.on {
            On::Cpu => format!("{name} on the CPU {s:.2} s"),
            On::Gpu => format!("{name} on the GPU {s:.2} s"),
            On::Queued => format!("{name} queued on the GPU in {s:.2} s"),
            On::GivenUp => format!("{name} given up on the GPU after {s:.2} s"),
            On::Model => format!("{name} {s:.2} s"),
        };
        let mut steps: Vec<_> = self.steps.clone();
        steps.retain(|(_, s)| *s >= Self::WORTH_SAYING);
        if !steps.is_empty() {
            let other = s - steps.iter().map(|(_, s)| s).sum::<f64>();
            if other >= Self::WORTH_SAYING {
                steps.push(("other".into(), other));
            }
            let steps: Vec<_> = steps.iter().map(|(n, s)| format!("{n} {s:.2} s")).collect();
            said.push_str(&format!(" ({})", steps.join(", ")));
        }
        said
    }
}

impl std::fmt::Display for StageTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said_as(self.name))
    }
}

/// The state a walk carries between its steps.
struct Carried {
    buf: Buf,
    meta: Meta,
    taps: Taps,
    retouch: Option<Applied>,
    /// The scene from before the film's light ([`film_light_op`]), which
    /// Auto reads: none where the film took no such light.
    unlit: Option<BeforeFilm>,
    /// What the stages before the walk's start measured.
    ran: Ran,
    /// The prepare's settings, which the demosaic, the denoise, and
    /// the move into the working space read.
    settings: DevelopSettings,
}

/// An attempt's walk, and the planes still being made beside it.
struct Out {
    walked: Walked,
    planes: Option<PlanesJob>,
    /// The learned masks' rasters, where the film's light had them made
    /// ([`film_light_op`]): not made a second time at the end.
    rasters: Option<Rasters>,
}

/// Run `steps` under `plan` on `input`, from what `kept` holds,
/// keeping at each keep; the models are `models`'s, the device `gpu`'s,
/// asked of `hold` between steps whether to give way. A device op the
/// picture is too much for (`Unsupported`) runs its run again on the
/// CPU, the context kept; any other device error lets the context go
/// and runs the rest on the CPU. A learned denoiser that is not to be
/// had stands in the engine's own path.
pub fn walk(
    steps: &Steps,
    plan: &[Place],
    input: &Input,
    kept: &mut Kept,
    models: &mut dyn Models,
    gpu: &mut Option<greycard_gpu::Context>,
    hold: &dyn Hold,
) -> Result<Walked, Stopped> {
    hold.hold(true);
    let out = walk_held(steps, plan, input, kept, models, gpu, hold);
    hold.hold(false);
    out
}

fn walk_held(
    steps: &Steps,
    plan: &[Place],
    input: &Input,
    kept: &mut Kept,
    models: &mut dyn Models,
    gpu: &mut Option<greycard_gpu::Context>,
    hold: &dyn Hold,
) -> Result<Walked, Stopped> {
    kept.bind(input);
    let mut steps = steps.clone();
    let mut plan = plan.to_vec();
    if gpu.is_none() {
        plan.iter_mut().for_each(|p| *p = Place::Cpu);
    }
    let mut stood_in = None;
    let learned = steps.ops().find_map(|s| match s {
        Stage::Learned(model) => Some(*model),
        _ => None,
    });
    if let Some(model) = learned
        && let Err(why) = models.can_denoise(model)
    {
        log::info!("the learned denoiser: {why:?}; the engine's own path stands in");
        plan = replan(&steps, &plan);
        steps = steps.without_learned();
        stood_in = Some(why);
    }
    // Whether the card has already been tried again for want of room.
    let mut retried = false;
    let mut seconds = Vec::new();
    loop {
        let tried = attempt(
            &steps,
            &mut plan,
            input,
            kept,
            models,
            gpu,
            hold,
            &stood_in,
            retried,
            &mut seconds,
        );
        match tried {
            Ok(mut out) => {
                let mut walked = out.walked;
                if let Some(job) = out.planes.take() {
                    let started = Instant::now();
                    walked.taps.planes = job.land(kept);
                    // Made beside the walk: what is left to wait for.
                    seconds.push(StageTime::since("detail planes", On::Cpu, started));
                }
                // A walk to the finish, past the sharpen, leaves the
                // delta it made or carried, or none: a delta kept from an
                // earlier picture is not this one's.
                if steps.ops().any(|s| matches!(s, Stage::Finish(_))) {
                    kept.sharpen = walked.taps.sharpen.clone();
                }
                // A print has the masks' Detail in it (`film_light_op`),
                // so what finishes it is handed none.
                walked.taps.planes = if walked.meta.source.is_film() {
                    None
                } else {
                    with_sharpen(
                        walked.taps.planes.take(),
                        walked.taps.sharpen.as_ref(),
                        walked.meta.clip_level,
                    )
                };
                walked.taps.planes = DetailPlanes::with_sample(
                    walked.taps.planes.take(),
                    walked.taps.sample.take(),
                    walked.meta.clip_level,
                );
                if let Some(rasters) = out.rasters.take() {
                    walked.rasters = rasters;
                } else if let Some((how, base)) = walked.taps.masks.clone() {
                    let patched = kept.retouched();
                    let started = Instant::now();
                    walked.rasters = models.rasters(how, &base, patched, &walked.meta);
                    seconds.push(StageTime::since("learned masks", On::Model, started));
                }
                walked.seconds = seconds;
                return Ok(walked);
            }
            Err(Retry::Learned(why)) => {
                log::info!("the learned denoiser: {why:?}; the engine's own path stands in");
                plan = replan(&steps, &plan);
                steps = steps.without_learned();
                stood_in = Some(why);
            }
            // The attempt's pictures on the card are gone with it; what
            // the walk and the ops keep there goes too, before the
            // second try.
            Err(Retry::Again(short)) => {
                retried = true;
                // The lens blur's planes held when the card ran short:
                // none kept at that size for a while, or a drag would
                // make them and run short again on every frame.
                if let (Some(b), Some(ctx)) = (&kept.blurred, gpu.as_ref()) {
                    let (w, h) = b.size();
                    let wait = ctx.lens_blur_planes_dropped(w, h);
                    log::info!(
                        "the lens blur's planes let go to fit; none kept for a {w}x{h} picture \
                         for {} s",
                        wait.as_secs()
                    );
                }
                kept.forget_device();
                let freed = gpu.as_ref().map_or(0, |ctx| ctx.free());
                log::info!(
                    "{short}; the walk's pictures on the card let go, and the ops' kept working \
                     sets ({} MB), the card tried once more",
                    freed / 1_000_000
                );
            }
            Err(Retry::Cpu { from, keep_context }) => {
                if !keep_context && let Some(ctx) = gpu.take() {
                    ctx.release();
                    kept.forget_device();
                }
                let rest = if keep_context { from.1 } else { plan.len() };
                plan[from.0..rest].iter_mut().for_each(|p| *p = Place::Cpu);
            }
            Err(Retry::Stop(stopped)) => return Err(stopped),
        }
    }
}

/// The round that makes the highlight fill the window's first round
/// left (notes §719 §3): a walk of `steps` from what `kept` holds,
/// asking `hold` before each stage up to the end of the fill, and inside
/// it, whether to give way. Given way, or failed before the fill was
/// made, `kept` is as it was and `aside` is handed back. What `kept`
/// holds besides the points the walk starts from, and `aside` (the
/// caller's own references to the picture without the fill), are held
/// by the round only until the fill is made, and let go there, before
/// the move into the working space makes the filled picture, so the two
/// pictures are never held at once. Failed after that, `kept` keeps
/// only the fields, so the next walk makes its base anew. Through, the
/// camera picture kept before the fill goes too.
#[allow(clippy::too_many_arguments)]
pub fn walk_fill_round<T>(
    steps: &Steps,
    plan: &[Place],
    input: &Input,
    kept: &mut Kept,
    models: &mut dyn Models,
    gpu: &mut Option<greycard_gpu::Context>,
    hold: &dyn Hold,
    aside: T,
) -> (Result<Walked, Stopped>, Option<T>) {
    // The points and the fields alone: the bands, the sharpen's delta,
    // the upload, and the masks' picture are the picture without the
    // fill's, which this list's walk would never read.
    let mut trial = Kept {
        from: kept.from.clone(),
        points: kept.points.clone(),
        fill: kept.fill.clone(),
        ..Kept::default()
    };
    let until = UntilFilled {
        inner: hold,
        old: std::cell::RefCell::new(Some((std::mem::take(kept), aside))),
        past: std::cell::Cell::new(false),
    };
    let walked = walk(steps, plan, input, &mut trial, models, gpu, &until);
    match (walked, until.old.into_inner()) {
        (Err(e), Some((old, aside))) => {
            *kept = old;
            (Err(e), Some(aside))
        }
        (Err(e), None) => {
            *kept = Kept {
                from: trial.from,
                fill: trial.fill,
                ..Kept::default()
            };
            (Err(e), None)
        }
        (walked, _) => {
            trial.forget_camera();
            *kept = trial;
            (walked, None)
        }
    }
}

/// A fill round's hold: `inner`'s give-way before each stage up to and
/// including the highlight fill and inside it, and none after, where the
/// work it would throw away is the fill's; and the frame's points as
/// they were, `old`, held until then and let go there, with what the
/// caller set aside beside them.
struct UntilFilled<'a, T> {
    inner: &'a dyn Hold,
    old: std::cell::RefCell<Option<(Kept, T)>>,
    past: std::cell::Cell<bool>,
}

impl<T> Hold for UntilFilled<'_, T> {
    fn hold(&self, on: bool) {
        self.inner.hold(on);
    }

    fn give_way(&self, next: &Stage) -> bool {
        if self.past.get() {
            return false;
        }
        let before = matches!(
            next,
            Stage::Prepare(_)
                | Stage::Ca(_)
                | Stage::CaFit(_)
                | Stage::CaApply(_)
                | Stage::Demosaic(..)
                | Stage::Bin(_)
                | Stage::Learned(_)
                | Stage::Denoise(_)
                | Stage::HighlightFill(_)
        );
        if !before {
            self.past.set(true);
            self.old.borrow_mut().take();
            #[cfg(test)]
            ON_PAST_BY_TEST.with(|f| {
                if let Some(f) = f.borrow().as_ref() {
                    f();
                }
            });
            return false;
        }
        self.inner.give_way(next)
    }

    fn give_way_inside(&self, stage: &Stage) -> bool {
        !self.past.get() && self.inner.give_way_inside(stage)
    }

    fn keeps_device(&self) -> bool {
        self.inner.keeps_device()
    }

    fn budget(&self) -> greycard_gpu::Budget {
        self.inner.budget()
    }
}

/// `plan`, the places of `steps`, carried over to
/// [`Steps::without_learned`]'s list: the steps it drops dropped, the
/// demosaic standing in for the learned denoiser at the place the plan
/// gave the denoiser ([`places`]).
pub(crate) fn replan(steps: &Steps, plan: &[Place]) -> Vec<Place> {
    steps
        .steps
        .iter()
        .zip(plan)
        .filter(|(s, _)| !matches!(s, Step::Keep(Keep::Pair) | Step::Op(Stage::Blend { .. })))
        .map(|(_, p)| *p)
        .collect()
}

/// Why an attempt at a walk is to be made again, or not.
enum Retry {
    /// The learned denoiser is not to be had.
    Learned(NoLearned),
    /// A run on the device declined or failed: the steps `from` (a
    /// range) go to the CPU, and the context stays when the decline
    /// was the picture's.
    Cpu {
        from: (usize, usize),
        keep_context: bool,
    },
    /// The card had no room for a run's work, the first time in this
    /// walk: what the walk keeps on it is let go and the walk made again
    /// as planned. What ran short, for the log.
    Again(String),
    Stop(Stopped),
}

/// The size of the picture `buf` holds.
fn buf_size(buf: &Buf) -> (usize, usize) {
    match buf {
        Buf::Mosaic(p) | Buf::Camera { prepared: p, .. } | Buf::CameraPair { prepared: p, .. } => {
            (p.width, p.height)
        }
        Buf::Pair { model, .. } => (model.width, model.height),
        Buf::Working(image) => (image.width, image.height),
        Buf::Device(image) => (image.width() as usize, image.height() as usize),
        Buf::Texture(t) => (t.width() as usize, t.height() as usize),
    }
}

/// The card had no room for the `name`'s work on a `w` by `h` picture.
/// The first time in a walk, the walk is made again once what it keeps
/// on the card is let go: [`Retry::Again`]. The second, the context is
/// told, so a picture as large goes to the CPU for a while without
/// asking the card, and the caller runs this work there: `None`. The
/// lens blur's prepare, the film's print, and the Mimizan demosaic need
/// several times most ops' room, so each has a shortage of its own
/// (`own`): that op alone goes to the CPU for the while, and the other
/// ops keep the card.
fn short_of_memory(
    name: &str,
    e: &greycard_gpu::Error,
    (w, h): (usize, usize),
    ctx: &greycard_gpu::Context,
    retried: bool,
    own: Own,
) -> Option<Retry> {
    if !retried {
        return Some(Retry::Again(format!(
            "the GPU's {name}: no room on the card for a {w}x{h} picture ({e})"
        )));
    }
    let (wait, what) = match own {
        Own::LensBlur => (ctx.lens_blur_short_of_memory(w, h), "its lens blur"),
        Own::Film => (ctx.film_short_of_memory(w, h), "its film print"),
        Own::Mimizan => (ctx.mimizan_short_of_memory(w, h), "its Mimizan demosaic"),
        Own::Card => (ctx.short_of_memory(w, h), "a picture as large"),
    };
    log::warn!(
        "the GPU's {name}: no room on the card for a {w}x{h} picture, after letting go of what \
         it kept ({e}); this on the CPU, and {what} there for {} s",
        wait.as_secs()
    );
    None
}

/// Whose shortage a card out of room for an op notes
/// ([`short_of_memory`]).
#[derive(Clone, Copy)]
enum Own {
    /// The card's, which every op at the size goes by.
    Card,
    LensBlur,
    Film,
    Mimizan,
}

fn failed(e: impl std::fmt::Display) -> Retry {
    Retry::Stop(Stopped::Failed(e.to_string()))
}

/// The start of a walk: a kept point, a kept base turned, or the
/// decode.
fn start(
    steps: &Steps,
    plan: &[Place],
    input: &Input,
    kept: &mut Kept,
    models: &mut dyn Models,
) -> Result<(usize, Carried, Option<Keep>, Vec<Place>), Retry> {
    let point = kept
        .resume(steps, plan, models)
        .or_else(|| kept.turned(steps, plan));
    if let Some(i) = point {
        let p = &kept.points[i];
        let (at, map) = align(&p.steps, &steps.steps).expect("a point resumed is the walk's");
        let mut places = vec![Place::Cpu; at];
        for (place, j) in p.places.iter().zip(&map) {
            if let Some(j) = j {
                places[*j] = *place;
            }
        }
        // The masks are made as this walk's purpose makes them.
        let mut taps = p.taps.clone();
        let how = steps.steps[..at].iter().find_map(|s| match s {
            Step::Tap(Tap::Masks(how)) => Some(*how),
            _ => None,
        });
        if let (Some(how), Some((made, _))) = (how, taps.masks.as_mut()) {
            *made = how;
        }
        // The masks' bands are made beside the run on the device and land
        // after its keeps are put: a point kept there holds none, and the
        // walk resumed from it does not pass their tap again.
        if taps.planes.is_none() {
            taps.planes = kept.tapped_planes(&steps.steps[..at]).flatten();
        }
        let settings = settings_of(steps);
        return Ok((
            at,
            Carried {
                buf: p.buf.buf(),
                meta: p.meta.clone(),
                taps,
                retouch: p.retouch.clone(),
                unlit: None,
                ran: p.ran.clone(),
                settings,
            },
            Some(p.keep),
            places,
        ));
    }
    // A fresh start: the lens blur's planes, and the picture they hold,
    // are no later point's, and would sit on the card through the walk
    // to the base. A learned pair whose denoiser this list has off, and
    // nothing before it changed, rests here for the switch back on, but
    // only where its plain half is this walk's start: a walk from the
    // decode needs the room itself, and most of all where the device's
    // demosaic gave way for want of it.
    kept.blurred = None;
    let plain = kept.start_from_plain(steps, plan);
    kept.points
        .retain(|p| plain.is_some() && Kept::rests_at(p, steps).is_some());
    kept.mark_rested(steps);
    if let Some((at, carried, places)) = plain {
        log::debug!("the learned denoiser off: from the pair's plain demosaic");
        return Ok((at, carried, Some(Keep::Pair), places));
    }
    let (buf, meta) = match input {
        Input::Raw(frame) => (
            // Made by the prepare, which reads the frame itself.
            Buf::Working(Arc::new(WorkingImage::new(0, 0))),
            Meta {
                white: None,
                clip_level: f32::INFINITY,
                radius: None,
                source: Source::of_frame(frame),
                profile: None,
                full: (0, 0),
                bin: 1,
                gave_way: None,
                stood_in: None,
                picture: None,
                monochrome: frame.layout == SensorLayout::Monochrome,
                range_shift: None,
                picture_cells: None,
                eight_bit: false,
                own_curve: frame.own_curve().or_else(|| frame.own_tone_curve()),
                stepped_down: false,
                depth: None,
            },
        ),
        Input::Picture { image, meta } => (
            Buf::Working(image.clone()),
            Meta {
                white: None,
                clip_level: meta.clip_level(),
                radius: None,
                source: Source::Display,
                profile: None,
                full: (image.width as u32, image.height as u32),
                bin: 1,
                gave_way: None,
                stood_in: None,
                picture: Some((meta.own_white(), meta.own_white())),
                monochrome: false,
                range_shift: None,
                picture_cells: None,
                eight_bit: meta.bits == 8,
                own_curve: None,
                stepped_down: false,
                depth: None,
            },
        ),
    };
    Ok((
        0,
        Carried {
            buf,
            meta,
            taps: Taps::default(),
            retouch: None,
            unlit: None,
            ran: Ran::default(),
            settings: DevelopSettings::default(),
        },
        None,
        Vec::new(),
    ))
}

// The walk's seven, as `walk` takes them, the tier that stood in, and
// the walk's seconds, which outlive an attempt that is tried again.
#[allow(clippy::too_many_arguments)]
fn attempt(
    steps: &Steps,
    plan: &mut [Place],
    input: &Input,
    kept: &mut Kept,
    models: &mut dyn Models,
    gpu: &mut Option<greycard_gpu::Context>,
    hold: &dyn Hold,
    stood_in: &Option<NoLearned>,
    retried: bool,
    seconds: &mut Vec<StageTime>,
) -> Result<Out, Retry> {
    let (begin, mut st, from, mut places) = start(steps, plan, input, kept, models)?;
    // Said afresh on every walk: the stand-in's list is the one an
    // edit without the learned denoiser makes, so a point kept by the
    // one serves the other, and must not say a stand-in it never had.
    st.meta.stood_in = stood_in.clone();
    let ran = std::mem::take(&mut st.ran);
    let mut walked = Walked {
        buf: Buf::Working(Arc::new(WorkingImage::new(0, 0))),
        meta: st.meta.clone(),
        taps: Taps::default(),
        rasters: Rasters::new(),
        sharpen_mask: None,
        ca: ran.ca,
        ca_fit: None,
        filled: ran.filled,
        detail: ran.detail,
        dehaze: ran.dehaze,
        negative: ran.negative,
        sharpen: None,
        sources: ran.sources,
        unmade: None,
        without: Vec::new(),
        from,
        begin,
        places: Vec::new(),
        seconds: Vec::new(),
    };
    let mut planes = None;
    let mut rasters = None;
    let mut i = begin;
    while i < steps.steps.len() {
        let step = &steps.steps[i];
        if let Step::Op(stage) = step
            && !matches!(stage, Stage::Finish(_))
            && hold.give_way_at(steps, plan, i)
        {
            return Err(Retry::Stop(Stopped::GaveWay(stage.name())));
        }
        #[cfg(test)]
        if let Some(name) = match step {
            Step::Op(s) => Some(s.name().to_string()),
            Step::Keep(k) => Some(format!("keep {k:?}")),
            Step::Tap(_) => None,
        } && FAIL_AT_BY_TEST.with(|f| f.borrow().as_deref() == Some(name.as_str()))
        {
            return Err(failed(format!("failed at the {name}, as a test has it")));
        }
        // What the step before put in the picture, before a keep holds it.
        st.meta.stepped_down |= models.stepped_down();
        match step {
            Step::Keep(keep) => {
                places.push(Place::Cpu);
                let buf = match &mut st.buf {
                    Buf::Pair { model, plain } => KeptBuf::Pair {
                        model: model.clone(),
                        plain: plain.clone(),
                    },
                    Buf::Working(image) => KeptBuf::Working(image.clone()),
                    Buf::Device(image) => KeptBuf::Device(image.clone()),
                    Buf::Camera { prepared, rgb } => KeptBuf::camera(prepared, rgb, None),
                    Buf::CameraPair {
                        prepared,
                        network,
                        plain,
                    } => KeptBuf::camera(prepared, plain, Some(network)),
                    _ => unreachable!("a keep follows a picture"),
                };
                kept.put(Point {
                    keep: *keep,
                    steps: steps.steps[..=i].to_vec(),
                    places: places.clone(),
                    buf,
                    meta: st.meta.clone(),
                    taps: st.taps.clone(),
                    retouch: st.retouch.clone(),
                    ran: Ran::of(&walked),
                    by: match (keep, learned_of(&steps.steps)) {
                        (Keep::Pair, Some(model)) => models.denoises_by(model),
                        _ => None,
                    },
                    rested: false,
                });
                i += 1;
            }
            Step::Tap(tap) => {
                places.push(Place::Cpu);
                let Buf::Working(image) = &st.buf else {
                    unreachable!("a tap reads a picture in memory")
                };
                match tap {
                    Tap::Guide => {
                        let started = Instant::now();
                        let mut guide = guide_plane(image);
                        if let Some(cells) = &st.meta.picture_cells {
                            guide.range = guide
                                .range_within(image.width, image.height, |u, v| cells.holds(u, v));
                        }
                        // The range from before the highlight fill.
                        if let Some(d) = st.meta.range_shift {
                            guide.range = [guide.range[0] + d[0], guide.range[1] + d[1]];
                        }
                        st.taps.guide = Some(Arc::new(guide));
                        seconds.push(StageTime::since("guide", On::Cpu, started));
                    }
                    Tap::Masks(how) => st.taps.masks = Some((*how, image.clone())),
                    Tap::Sample => st.taps.sample = Some(image.clone()),
                    Tap::SharpenGuide => {
                        st.taps.sharpen_guide = Some(SharpenGuide::Working(image.clone()));
                    }
                    Tap::MaskPicture => {
                        let to = &steps.steps[..i];
                        match &kept.mask_picture {
                            Some((s, picture)) if same_picture(s, to) => {
                                st.taps.picture = Some(picture.clone());
                            }
                            _ => {
                                let started = Instant::now();
                                let picture =
                                    Arc::new(greycard_render::refine::mask_picture(image));
                                kept.mask_picture = Some((to.to_vec(), picture.clone()));
                                st.taps.picture = Some(picture);
                                seconds.push(StageTime::since("mask picture", On::Cpu, started));
                            }
                        }
                    }
                    Tap::Planes {
                        wants,
                        haze_after,
                        level_scale,
                        beside,
                    } => {
                        let to = steps.steps[..i].to_vec();
                        let kept_planes = kept.planes.as_ref().filter(|k| {
                            same_picture(&k.steps, &to) && k.level_scale == *level_scale
                        });
                        match kept_planes {
                            Some(k) if k.serves(&to, wants, *haze_after, *level_scale) => {
                                st.taps.planes = Some(k.planes.clone());
                            }
                            k => {
                                let reuse = k.map(|k| k.planes.clone());
                                kept.planes = None;
                                if *beside {
                                    planes = PlanesJob::start(
                                        image.clone(),
                                        to,
                                        *haze_after,
                                        st.meta.clip_level,
                                        *level_scale,
                                        *wants,
                                        reuse,
                                    );
                                } else {
                                    let started = Instant::now();
                                    st.taps.planes = DetailPlanes::make_at_scale(
                                        image,
                                        *haze_after,
                                        st.meta.clip_level,
                                        *level_scale,
                                        *wants,
                                    )
                                    .map(Arc::new);
                                    seconds.push(StageTime::since(
                                        "detail planes",
                                        On::Cpu,
                                        started,
                                    ));
                                }
                            }
                        }
                    }
                }
                i += 1;
            }
            Step::Op(Stage::Finish(_)) => {
                // The finish is the caller's: the shader's, or the
                // render crate's on what the walk yields.
                places.push(plan[i]);
                i += 1;
            }
            // The highlight fill reads and keeps its fields, and may
            // stop part way: the walk's own, on the CPU.
            Step::Op(stage @ (Stage::HighlightFill(_) | Stage::HighlightStandIn(_))) => {
                places.push(Place::Cpu);
                let started = Instant::now();
                fill_op(
                    stage,
                    &steps.steps[..=i],
                    &places,
                    kept,
                    &mut st,
                    &mut walked,
                    hold,
                )?;
                seconds.push(StageTime::since(stage.name(), On::Cpu, started));
                i += 1;
            }
            // The film's light reads the masks' rasters and what was
            // tapped before: the walk's own, on the CPU.
            Step::Op(Stage::FilmLight(stage)) => {
                places.push(Place::Cpu);
                let started = Instant::now();
                // The masks' bands made beside the walk are read here.
                if let Some(job) = planes.take() {
                    st.taps.planes = job.land(kept);
                    seconds.push(StageTime::since("detail planes", On::Cpu, started));
                }
                let started = Instant::now();
                rasters = film_light_op(stage, steps, kept, &mut st, models);
                let name = Stage::FilmLight(stage.clone()).name();
                seconds.push(StageTime::since(name, On::Cpu, started));
                i += 1;
            }
            Step::Op(stage) if plan[i] == Place::Gpu && !matches!(stage, Stage::Learned(_)) => {
                let end = run_end(steps, plan, i);
                let ctx = gpu.as_ref().expect("a plan on the device has a context");
                let inline = matches!(
                    step,
                    Step::Op(
                        Stage::Ca(_)
                            | Stage::Demosaic(..)
                            | Stage::Denoise(_)
                            | Stage::Lens(_)
                            | Stage::Defringe(_)
                            | Stage::LensBlur(_)
                            | Stage::Film(_)
                    )
                );
                let size = buf_size(&st.buf);
                if let Stage::Film(film) = stage
                    && let Buf::Working(picture) = &st.buf
                {
                    let (w, h) = (picture.width, picture.height);
                    let (pw, ph) = crate::film::device_size(film, (w, h));
                    models.film_ahead(
                        (w * h) as u64,
                        greycard_gpu::Context::film_print_bytes(pw, ph),
                    );
                }
                let (timed, placed, started) = (seconds.len(), places.len(), Instant::now());
                let run = device_run(
                    steps,
                    i..end,
                    ctx,
                    &mut st,
                    kept,
                    models,
                    &mut places,
                    (&mut walked, &mut *seconds),
                    hold,
                    retried,
                );
                // The ops a failed run got through keep their times, and
                // the rest is the step's that failed, named however short:
                // a failure can come before any wait (a read back refused
                // at its map), and a warm shader cache leaves the step
                // little else. A run declined at once, or asked to give
                // way, took none worth a word.
                if let Err(e) = &run {
                    let done: f64 = seconds[timed..].iter().map(|t| t.seconds).sum();
                    let name = match i + places.len() - placed {
                        at if at < end => steps_name(steps, at),
                        _ => "download",
                    };
                    let mut lost = StageTime::since(name, On::GivenUp, started);
                    lost.seconds = (lost.seconds - done).max(0.0);
                    let declined = matches!(
                        e,
                        greycard_gpu::Error::Unsupported(_) | greycard_gpu::Error::GaveWay
                    );
                    if !declined || lost.seconds >= StageTime::WORTH_SAYING {
                        seconds.push(lost);
                    }
                }
                match run {
                    Ok(()) => i = end,
                    // Asked to give way inside the run (the sharpen
                    // between its submissions, Mimizan between its
                    // priors): the picture as it was,
                    // and the points the run kept before it.
                    Err(greycard_gpu::Error::GaveWay) => {
                        return Err(Retry::Stop(Stopped::GaveWay(steps_name(steps, i))));
                    }
                    // The CA, the demosaic, the denoise, the lens, the
                    // defringe, the lens blur, and the film read a picture
                    // still in hand: their run again on the CPU is the
                    // stage itself.
                    Err(e) if inline => {
                        let Step::Op(stage) = step else {
                            unreachable!()
                        };
                        // The demosaic's working set is made for its
                        // run and is the largest of any op's, and the
                        // denoise's, the defringe's, the lens blur's, the
                        // film's, and the X-Trans CA's are made for their
                        // runs too.
                        let own = matches!(
                            stage,
                            Stage::Demosaic(..)
                                | Stage::Denoise(_)
                                | Stage::Defringe(_)
                                | Stage::LensBlur(_)
                                | Stage::Film(_)
                        ) || (matches!(stage, Stage::Ca(_)) && on_xtrans(&st));
                        // Short of room: tried once more, else this
                        // stage on the CPU and the context kept.
                        if matches!(e, greycard_gpu::Error::OutOfMemory { .. }) {
                            let own = match stage {
                                Stage::LensBlur(_) => Own::LensBlur,
                                Stage::Film(_) => Own::Film,
                                Stage::Demosaic(
                                    DemosaicMethod::Mimizan | DemosaicMethod::MimizanBilinear,
                                    _,
                                ) => Own::Mimizan,
                                _ => Own::Card,
                            };
                            if let Some(retry) =
                                short_of_memory(stage.name(), &e, size, ctx, retried, own)
                            {
                                return Err(retry);
                            }
                            ctx.release();
                        } else {
                            device_failed(stage.name(), e, own, hold, gpu, kept, &mut plan[i..]);
                        }
                        places.push(Place::Cpu);
                        let started = Instant::now();
                        let parts = (None, &mut Vec::new());
                        cpu_op(stage, input, &mut st, models, &mut walked, hold, parts)?;
                        seconds.push(StageTime::since(stage.name(), On::Cpu, started));
                        i += 1;
                    }
                    // Short of room: tried once more, else the run on
                    // the CPU and the context kept.
                    Err(e @ greycard_gpu::Error::OutOfMemory { .. }) => {
                        let name = steps_name(steps, i);
                        if let Some(retry) =
                            short_of_memory(name, &e, size, ctx, retried, Own::Card)
                        {
                            return Err(retry);
                        }
                        ctx.release();
                        return Err(Retry::Cpu {
                            from: (i, end),
                            keep_context: true,
                        });
                    }
                    Err(greycard_gpu::Error::Unsupported(why)) => {
                        on_the_cpu(steps_name(steps, i), &why);
                        ctx.release();
                        return Err(Retry::Cpu {
                            from: (i, end),
                            keep_context: true,
                        });
                    }
                    Err(e) if keeps_device(hold, &e, Some(ctx)) => {
                        log::warn!(
                            "the GPU's {}: {e}; this frame on the CPU",
                            steps_name(steps, i)
                        );
                        ctx.release();
                        return Err(Retry::Cpu {
                            from: (i, plan.len()),
                            keep_context: true,
                        });
                    }
                    Err(e) => {
                        log::warn!(
                            "the GPU's {}: {e}; the CPU's from now on",
                            steps_name(steps, i)
                        );
                        return Err(Retry::Cpu {
                            from: (i, end),
                            keep_context: false,
                        });
                    }
                }
            }
            Step::Op(stage) => {
                places.push(Place::Cpu);
                let started = Instant::now();
                // The learned denoiser runs on its own providers; its
                // pair's plain demosaic goes where the plan put the
                // demosaic it stands in for.
                let mut lent = gpu
                    .as_ref()
                    .filter(|_| matches!(stage, Stage::Learned(_)) && plan[i] == Place::Gpu)
                    .map(Lent::new);
                let mut apart = Vec::new();
                let ran = cpu_op(
                    stage,
                    input,
                    &mut st,
                    models,
                    &mut walked,
                    hold,
                    (lent.as_mut(), &mut apart),
                );
                // A model that failed took its time too, before the
                // engine's own denoise stands in.
                if matches!(ran, Err(Retry::Learned(_))) {
                    let name = "failed learned denoiser";
                    seconds.push(StageTime {
                        steps: models.denoise_steps(),
                        ..StageTime::since(name, On::Model, started)
                    });
                }
                ran?;
                // Kept by their steps, which are the same whether or not
                // a fill was made: of the picture before this one.
                if matches!(stage, Stage::Retouch(..)) {
                    kept.planes = None;
                    kept.mask_picture = None;
                }
                // A step with a part run on the device is the device's,
                // so a point it keeps serves only a plan that puts it
                // there.
                if lent.as_ref().is_some_and(|l| l.ran) {
                    *places.last_mut().expect("pushed above") = Place::Gpu;
                }
                // The pair's demosaic is the demosaic's, working set
                // and all; the rest of the frame goes where its error
                // says.
                if let Some(e) = lent.and_then(|l| l.failed) {
                    device_failed(stage.name(), e, true, hold, gpu, kept, &mut plan[i + 1..]);
                }
                let on = match stage {
                    Stage::Learned(_) => On::Model,
                    _ => On::Cpu,
                };
                let mut time = StageTime::since(stage.name(), on, started);
                if let (Stage::Prepare(_), Buf::Mosaic(prepared)) = (stage, &mut st.buf) {
                    let laps = std::mem::take(&mut prepared.seconds);
                    time.steps = laps.into_iter().map(|(n, s)| (n.into(), s)).collect();
                }
                if matches!(stage, Stage::Learned(_)) {
                    time.steps = models.denoise_steps();
                }
                // The pair's demosaic is no model's: its time is its own.
                time.seconds -= apart.iter().map(|t| t.seconds).sum::<f64>();
                seconds.push(time);
                seconds.append(&mut apart);
                i += 1;
            }
        }
    }
    walked.unmade = st.retouch.as_ref().map(|a| a.unmade.clone());
    walked.buf = st.buf;
    st.meta.stepped_down |= models.stepped_down();
    walked.meta = st.meta;
    walked.taps = st.taps;
    walked.places = places;
    Ok(Out {
        walked,
        planes,
        rasters,
    })
}

fn steps_name(steps: &Steps, i: usize) -> &'static str {
    match &steps.steps[i] {
        Step::Op(stage) => stage.name(),
        _ => "step",
    }
}

/// The end of the run on the device that begins at `i`: the steps
/// after it the plan puts there, and the keeps between them.
fn run_end(steps: &Steps, plan: &[Place], i: usize) -> usize {
    let mut end = i + 1;
    // The CA, the demosaic, the denoise, the lens, the defringe, the
    // lens blur, and the film run on pictures in memory, one at a time.
    if matches!(
        steps.steps[i],
        Step::Op(
            Stage::Ca(_)
                | Stage::Demosaic(..)
                | Stage::Denoise(_)
                | Stage::Lens(_)
                | Stage::Defringe(_)
                | Stage::LensBlur(_)
                | Stage::Film(_)
        )
    ) {
        return end;
    }
    while end < steps.steps.len() {
        match &steps.steps[end] {
            // The keep before the film is the CPU's, on the picture read
            // back, so a move of the film walks again from it.
            Step::Keep(_)
                if matches!(
                    steps.steps.get(end + 1),
                    Some(Step::Op(Stage::FilmLight(_) | Stage::Film(_)))
                ) =>
            {
                break;
            }
            Step::Keep(_) => end += 1,
            Step::Op(
                Stage::Ca(_)
                | Stage::Demosaic(..)
                | Stage::Denoise(_)
                | Stage::Lens(_)
                | Stage::Defringe(_)
                | Stage::LensBlur(_)
                | Stage::Film(_)
                | Stage::Finish(_),
            ) => {
                break;
            }
            Step::Op(_) if plan[end] == Place::Gpu => end += 1,
            _ => break,
        }
    }
    end
}

/// The film's light `stage` on the picture in hand: its masks' Detail,
/// Exposure, and white balance and its vignette, each mask's weight read as the
/// finish reads it (`export::render`), its range shapes and its Refine
/// edge from the picture before the Detail section. The scene Auto reads
/// is taken before any of it ([`scene_printed`]). The learned masks'
/// rasters, where an export had them made for it.
fn film_light_op(
    stage: &crate::stages::FilmLightStage,
    steps: &Steps,
    kept: &Kept,
    st: &mut Carried,
    models: &mut dyn Models,
) -> Option<Rasters> {
    let light = &stage.light;
    let Buf::Working(image) = &st.buf else {
        unreachable!("the film reads a picture in memory")
    };
    let image = image.clone();
    st.unlit = Some(BeforeFilm::of(&image, st.meta.source, PrintedOn::default()));
    // The learned shapes' rasters and the depth map, had as the walk's
    // purpose has its masks: a kept point's tap may be another purpose's.
    let learned = light
        .masks
        .iter()
        .flat_map(|a| a.mask.live())
        .any(|(_, c)| c.shape.is_learned() || c.shape.is_depth());
    let how = steps.steps.iter().find_map(|s| match s {
        Step::Tap(Tap::Masks(how)) => Some(*how),
        _ => None,
    });
    let (rasters, made) = match (how, &st.taps.masks) {
        (Some(how), Some((_, base))) if learned => {
            let had = models.film_rasters(how, light, base, kept.retouched(), &st.meta);
            (had, how == Masks::Make)
        }
        _ => (Rasters::new(), false),
    };
    let (fw, fh) = (st.meta.full.0 as f32, st.meta.full.1 as f32);
    let aspect = fh / fw;
    // The scene from before the Detail section, for the masks that read
    // the picture: tapped, or the patched picture the window keeps.
    let reads = light
        .masks
        .iter()
        .any(|a| a.mask.reads_picture() || a.mask.refine > 0.0);
    let sampled = reads
        .then(|| {
            let tapped = st.taps.sample.clone();
            tapped.or_else(|| kept.picture(Keep::Patched).cloned())
        })
        .flatten()
        .filter(|s| (s.width, s.height) == (image.width, image.height));
    let picture = light.masks.iter().any(|a| a.mask.refine > 0.0).then(|| {
        st.taps.picture.clone().unwrap_or_else(|| {
            Arc::new(greycard_render::refine::mask_picture(
                sampled.as_deref().unwrap_or(&image),
            ))
        })
    });
    let white = st.meta.white_shift();
    let locals: Vec<greycard_render::finish::Local> = light
        .masks
        .iter()
        .map(|a| {
            let painted = greycard_render::finish::rasterize(&a.mask, aspect, |i| {
                rasters.get(&(a.id, i)).cloned()
            });
            let mut local = greycard_render::finish::Local::of(a, aspect, painted, white.as_ref())
                .with_depth(rasters.depth.as_ref());
            // As the finish holds it. In the window one still on its way
            // is held too, and the film prints again as it lands.
            local.hold_back(|_, _| false);
            if let Some(p) = &picture {
                local.refine(p, aspect, light.exposure, stage.scene_stops);
            }
            local
        })
        .collect();
    // The vignette over the frame as written, from the picture's place.
    let vignette = light.vignette.as_ref().map(|(v, geometry)| {
        let geometry = geometry.decided_at(fw, fh, stage.camera);
        let frame = geometry.frame(fw, fh, None);
        (*v, geometry, frame)
    });
    let stops = |u: f32, v: f32| {
        vignette.as_ref().map_or(0.0, |(vignette, geometry, f)| {
            let (x, y) = geometry.to_plane((u * fw, v * fh), fw, fh);
            let (x, y) = ((x - f.origin.0) / f.size.0, (y - f.origin.1) / f.size.1);
            vignette.amount * vignette.at(x, y, f.size.0 / f.size.1)
        })
    };
    // A held slider's picture stands on the whole one's pixels, as the
    // viewport draws it; any other is the picture at its own size.
    let size = match stage.reduced_by {
        1 => (image.width as f32, image.height as f32),
        k => (fw / k as f32, fh / k as f32),
    };
    let planes = with_sharpen(
        st.taps.planes.clone(),
        st.taps.sharpen.as_ref(),
        st.meta.clip_level,
    );
    let lit = greycard_render::film_light::expose(
        &image,
        &locals,
        light.exposure,
        sampled.as_deref(),
        size.0 / fw,
        size,
        planes.as_deref(),
        stops,
    );
    st.buf = Buf::Working(Arc::new(lit));
    made.then_some(rasters)
}

/// The scene `stage` prints, as Auto reads it: `unlit`, from before the
/// masks' light and the vignette, or `image`, the film's own input, where
/// it took neither. So Auto finds what it finds with Film off.
fn scene_printed(
    unlit: Option<&BeforeFilm>,
    image: &WorkingImage,
    source: Source,
    stage: &crate::film::FilmStage,
) -> BeforeFilm {
    match unlit {
        // Lent, not taken: a film the device failed prints again on the
        // CPU.
        Some(unlit) => unlit.clone().printed_on(stage.stock()),
        None => BeforeFilm::of(image, source, stage.stock()),
    }
}

/// The highlight fill's step `stage`, the last of `through`, the walk's
/// steps so far, run at `places`: the fields `kept` holds for the same
/// steps in the same places applied again, the same bits as making
/// them; or made, asking `hold` between the fill's parts whether to
/// stop, and kept; or, for the stand-in's step, its fields applied
/// through this picture's white balance. Stopped part way, the walk
/// gives way with the picture as it was and nothing kept.
fn fill_op(
    stage: &Stage,
    through: &[Step],
    places: &[Place],
    kept: &mut Kept,
    st: &mut Carried,
    walked: &mut Walked,
    hold: &dyn Hold,
) -> Result<(), Retry> {
    #[cfg(test)]
    if FAIL_FILL_BY_TEST.with(std::cell::Cell::get) {
        return Err(failed("the highlight fill failed, as a test has it"));
    }
    let bin = st.meta.bin;
    let (prepared, plain, network) = match &mut st.buf {
        Buf::Camera { prepared, rgb } => (prepared, rgb.as_mut_slice(), None),
        Buf::CameraPair {
            prepared,
            network,
            plain,
        } => (prepared, plain.as_mut_slice(), Some(network.as_mut_slice())),
        _ => unreachable!("the highlight fill is camera RGB's"),
    };
    let size = (prepared.width, prepared.height);
    let filled = match stage {
        Stage::HighlightFill(name) => match kept.fill.clone().filter(|k| k.is_for(through, places))
        {
            Some(k) => crate::highlight_fill::reapply(&k, prepared, plain, network, bin),
            None => {
                let made = crate::highlight_fill::run(name, prepared, plain, network, bin, &|| {
                    hold.give_way_inside(stage)
                })
                .map_err(|_| Retry::Stop(Stopped::GaveWay(stage.name())))?;
                made.map(|(filled, fill)| {
                    kept.fill = Some(Arc::new(KeptFill {
                        steps: through.to_vec(),
                        places: places.to_vec(),
                        version: filled.version,
                        bin,
                        size,
                        fill,
                    }));
                    filled
                })
            }
        },
        Stage::HighlightStandIn(StandIn(k)) => {
            crate::highlight_fill::stand_in(k, prepared, plain, network, bin)
        }
        _ => unreachable!("only the highlight fill's steps"),
    };
    if let Some(f) = &filled {
        log::debug!(
            "the highlight fill {} ({:?}): {} pixels at a look scale of {}, the range moved {:?}",
            f.version,
            f.how,
            f.changed,
            f.look_scale,
            f.range_shift
        );
    }
    st.meta.range_shift = filled.as_ref().and_then(|f| f.range_shift);
    walked.filled = filled;
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// The highlight fill fails on this thread, as a test has it.
    pub(crate) static FAIL_FILL_BY_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Called on this thread as a fill round lets go of what it held
    /// for a give-way: the fill made, before the filled base is.
    #[allow(clippy::type_complexity)]
    pub(crate) static ON_PAST_BY_TEST: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
    /// A walk on this thread fails at the step of this name (a stage's
    /// name, or "keep" and the keep), as a test has it.
    pub(crate) static FAIL_AT_BY_TEST: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// `method`'s device version on `prepared`'s mosaic, the dual's
/// threshold as the reference's demosaic takes it (the measured
/// noise's, through the gains); [`greycard_gpu::Error::Unsupported`]
/// for a method with none, or a frame with no mosaic. Mimizan asks
/// `give_way` between its parts, as on the CPU, and a yes is
/// [`greycard_gpu::Error::GaveWay`].
fn demosaic_on_device(
    ctx: &greycard_gpu::Context,
    method: DemosaicMethod,
    prepared: &Prepared,
    settings: &DevelopSettings,
    give_way: &dyn Fn() -> bool,
) -> greycard_gpu::Result<Vec<f32>> {
    let Some(pattern) = prepared.pattern.as_ref() else {
        return Err(greycard_gpu::Error::Unsupported(
            "a file with no mosaic".into(),
        ));
    };
    let (samples, w, h) = (&prepared.samples, prepared.width, prepared.height);
    let contrast =
        || core_develop::dual_contrast(settings, prepared.noise.as_ref(), prepared.gains);
    match method {
        DemosaicMethod::Rcd => ctx.demosaic_rcd(samples, w, h, pattern),
        DemosaicMethod::Vng4 => ctx.demosaic_vng4(samples, w, h, pattern),
        DemosaicMethod::Amaze => ctx.demosaic_amaze(samples, w, h, pattern),
        DemosaicMethod::RcdVng4 => ctx.demosaic_rcd_dual(samples, w, h, pattern, contrast()),
        DemosaicMethod::AmazeVng4 => ctx.demosaic_amaze_dual(samples, w, h, pattern, contrast()),
        DemosaicMethod::Markesteijn1 => {
            ctx.demosaic_markesteijn(samples, w, h, pattern, Passes::One)
        }
        DemosaicMethod::Markesteijn3 => {
            ctx.demosaic_markesteijn(samples, w, h, pattern, Passes::Three)
        }
        // The device's Markesteijn and its blend into it, Markesteijn's
        // result kept on the device between them; the blend the
        // reference's where the device declines it.
        DemosaicMethod::Markesteijn3Bilinear => {
            ctx.demosaic_markesteijn_bilinear(samples, w, h, pattern, contrast())
        }
        DemosaicMethod::Mimizan => {
            ctx.demosaic_mimizan_until(samples, w, h, pattern, Some(prepared.gains), give_way)
        }
        // The device's Mimizan, read back, and the device's blend into
        // it; a give-way is the device's error, before it.
        DemosaicMethod::MimizanBilinear => {
            let mut rgb =
                ctx.demosaic_mimizan_until(samples, w, h, pattern, Some(prepared.gains), give_way)?;
            blend_mimizan_on_device(ctx, &mut rgb, samples, w, h, pattern, contrast())?;
            Ok(rgb)
        }
        m => Err(greycard_gpu::Error::Unsupported(format!(
            "{} has no device version",
            m.name()
        ))),
    }
}

/// The X-Trans blend into the device's Mimizan, with Mimizan's floor:
/// on the device, or the reference's wherever the device declines or
/// fails it short of a lost device, since a failed blend leaves `rgb`
/// as it came. So a blend that fails never costs Mimizan's run, nor
/// counts against Mimizan's room on the card; a lost device is the
/// walk's.
fn blend_mimizan_on_device(
    ctx: &greycard_gpu::Context,
    rgb: &mut Vec<f32>,
    samples: &[f32],
    w: usize,
    h: usize,
    pattern: &greycard_core::raw::CfaPattern,
    contrast: core_develop::dual::DualContrast,
) -> greycard_gpu::Result<()> {
    match ctx.blend_mimizan_bilinear(rgb, samples, w, h, pattern, contrast) {
        Ok(()) => return Ok(()),
        Err(e @ greycard_gpu::Error::Lost(_)) => return Err(e),
        Err(greycard_gpu::Error::Unsupported(why)) => on_the_cpu("X-Trans blend", &why),
        Err(e) => log::warn!("the X-Trans blend on the CPU after the device's failed: {e}"),
    }
    core_develop::dual::blend_mimizan_bilinear(rgb, samples, w, h, pattern, contrast)
        .map(drop)
        .map_err(|e| greycard_gpu::Error::Unsupported(e.to_string()))
}

/// The device lent to a CPU stage for a part of its work, and what
/// came of it, for the walk to record and judge.
struct Lent<'a> {
    ctx: &'a greycard_gpu::Context,
    /// Whether the part ran there.
    ran: bool,
    /// The device's error, other than a decline, before the CPU took
    /// the part over.
    failed: Option<greycard_gpu::Error>,
}

impl<'a> Lent<'a> {
    fn new(ctx: &'a greycard_gpu::Context) -> Self {
        Self {
            ctx,
            ran: false,
            failed: None,
        }
    }
}

/// Say the `name` declined the device for `why` and runs on the CPU: at
/// debug where the card's shortage declined it, which was said once as
/// the card ran short, so a drag does not say it every frame.
fn on_the_cpu(name: &str, why: &str) {
    if greycard_gpu::declined_for_room(why) {
        log::debug!("the {name} on the CPU: {why}");
    } else {
        log::info!("the {name} on the CPU: {why}");
    }
}

/// What a device's failure in the stage `name` leaves the walk. A
/// decline is the stage's and costs nothing. A card too small for a
/// working set made for the run (`own`) says so with an error of its
/// own, which is the picture's and not the device's: only the stage
/// goes to the CPU. Otherwise a device the session keeps leaves `rest`
/// of this frame to the CPU, and one it loses leaves the rest of the
/// session there.
fn device_failed(
    name: &str,
    e: greycard_gpu::Error,
    own: bool,
    hold: &dyn Hold,
    gpu: &mut Option<greycard_gpu::Context>,
    kept: &mut Kept,
    rest: &mut [Place],
) {
    match e {
        greycard_gpu::Error::Unsupported(why) => {
            on_the_cpu(name, &why);
        }
        // A card short of room keeps its context whatever the stage.
        e @ greycard_gpu::Error::OutOfMemory { .. } => {
            log::warn!("the GPU's {name}: {e}; the CPU's for this frame");
            if let Some(ctx) = gpu.as_ref() {
                ctx.release();
            }
        }
        e @ greycard_gpu::Error::Gpu { .. } if own => {
            log::warn!("the GPU's {name}: {e}; the CPU's for this frame");
            if let Some(ctx) = gpu.as_ref() {
                ctx.release();
            }
        }
        e if keeps_device(hold, &e, gpu.as_ref()) => {
            log::warn!("the GPU's {name}: {e}; this frame on the CPU");
            if let Some(ctx) = gpu.as_ref() {
                ctx.release();
            }
            rest.iter_mut().for_each(|p| *p = Place::Cpu);
        }
        e => {
            log::warn!("the GPU's {name}: {e}; the CPU's from now on");
            if let Some(ctx) = gpu.take() {
                ctx.release();
            }
            kept.forget_device();
            rest.iter_mut().for_each(|p| *p = Place::Cpu);
        }
    }
}

/// The plain half of a learned pair: the frame's own demosaic, on the
/// device when one is lent and the demosaic has a device version (the
/// one the walk without the network would have run there), else the
/// reference's on the CPU. A profiled denoise in `settings` keeps it
/// on the CPU, where the reference runs the two together. A device
/// that declines or fails leaves this demosaic to the CPU, and its
/// error to the walk, in `lent`. `stop` is asked part way through a
/// demosaic that can stop there: None when it said yes. Its time, and
/// a try the device gave up, go in `times`.
fn plain_for_pair(
    (lent, times): (Option<&mut Lent>, &mut Vec<StageTime>),
    prepared: &Prepared,
    settings: &DevelopSettings,
    stop: &dyn Fn() -> bool,
) -> greycard_core::error::Result<Option<Vec<f32>>> {
    const NAME: &str = "plain demosaic";
    let mut started = Instant::now();
    if let Some(lent) = lent.filter(|_| settings.denoise.is_none()) {
        match demosaic_on_device(lent.ctx, prepared.demosaic, prepared, settings, stop) {
            Ok(rgb) => {
                lent.ran = true;
                times.push(StageTime::since(NAME, On::Gpu, started));
                return Ok(Some(rgb));
            }
            // The walk's give-way, not the device's failure.
            Err(greycard_gpu::Error::GaveWay) => return Ok(None),
            Err(greycard_gpu::Error::Unsupported(why)) => {
                on_the_cpu("learned pair's plain demosaic", &why);
            }
            Err(e) => lent.failed = Some(e),
        }
        // A failure is named however short; a decline only when it
        // took long enough to show.
        let lost = StageTime::since(NAME, On::GivenUp, started);
        if lent.failed.is_some() || lost.seconds >= StageTime::WORTH_SAYING {
            times.push(lost);
        }
        started = Instant::now();
    }
    let made = demosaic_prepared_until(prepared, settings, stop)?;
    times.push(StageTime::since(NAME, On::Cpu, started));
    Ok(made.map(|(rgb, _, _)| rgb))
}

/// A stage on the CPU; the learned denoiser asks `hold` between its
/// tiles whether to give way, the Mimizan demosaic before each of its
/// priors, and the learned pair's plain demosaic runs on the device
/// where one is `lent`, its time beside it.
fn cpu_op(
    stage: &Stage,
    input: &Input,
    st: &mut Carried,
    models: &mut dyn Models,
    walked: &mut Walked,
    hold: &dyn Hold,
    pair: (Option<&mut Lent>, &mut Vec<StageTime>),
) -> Result<(), Retry> {
    let take =
        |buf: &mut Buf| std::mem::replace(buf, Buf::Working(Arc::new(WorkingImage::new(0, 0))));
    match stage {
        Stage::Prepare(options) => {
            let Input::Raw(frame) = input else {
                unreachable!("a prepare is a raw's")
            };
            st.settings = options.settings.clone();
            let prepared = if options.clip && options.ca_follows {
                core_develop::prepare_before_ca(frame, &options.settings, options.measure_noise)
            } else if options.clip {
                prepare_with(frame, &options.settings, options.measure_noise, None)
            } else {
                core_develop::prepare_unclipped(frame, &options.settings, options.measure_noise)
            }
            .map_err(failed)?;
            st.meta.white = Some(prepared.white_balance);
            st.meta.radius = prepared.sharpen_radius;
            st.meta.profile = options
                .settings
                .profile
                .as_ref()
                .map(|p| p.camera.clone())
                .or_else(|| greycard_core::color::profile_from_frame(frame).ok())
                .map(Arc::new);
            st.meta.full = (prepared.width as u32, prepared.height as u32);
            st.meta.gave_way = prepared
                .pattern
                .as_ref()
                .and_then(|_| demosaic_gave_way(prepared.demosaic, options.settings.demosaic));
            st.buf = Buf::Mosaic(prepared);
        }
        Stage::Ca(options) => {
            let Buf::Mosaic(prepared) = &mut st.buf else {
                unreachable!("the CA is the mosaic's")
            };
            // Measured on the reference where the prepare kept one.
            let stats = core_develop::correct_prepared_ca(prepared, options).map_err(failed)?;
            prepared.chromatic_aberration = Some(stats);
            walked.ca = Some(stats);
        }
        Stage::CaFit(options) => {
            let Buf::Mosaic(prepared) = &mut st.buf else {
                unreachable!("the CA is the mosaic's")
            };
            let pattern = prepared.pattern.as_ref().expect("a CA is a mosaic's");
            let (samples, fit) = ca::fit_ca_knowing(
                &prepared.samples,
                prepared.width,
                prepared.height,
                pattern,
                options,
                prepared.noise_model().as_ref(),
            )
            .map_err(failed)?;
            prepared.samples = samples;
            prepared.chromatic_aberration = Some(fit.stats);
            walked.ca = Some(fit.stats);
            walked.ca_fit = Some(Arc::new(fit));
        }
        Stage::CaApply(fit) => {
            let Buf::Mosaic(prepared) = &mut st.buf else {
                unreachable!("the CA is the mosaic's")
            };
            let pattern = prepared.pattern.as_ref().expect("a CA is a mosaic's");
            prepared.samples = ca::apply_ca(
                &prepared.samples,
                prepared.width,
                prepared.height,
                pattern,
                &fit.0,
            )
            .map_err(failed)?;
            prepared.chromatic_aberration = Some(fit.0.stats);
            walked.ca = Some(fit.0.stats);
        }
        Stage::Demosaic(..) => {
            let Buf::Mosaic(prepared) = take(&mut st.buf) else {
                unreachable!("the demosaic is the mosaic's")
            };
            let settings = DevelopSettings {
                denoise: None,
                ..st.settings.clone()
            };
            let stop = || hold.give_way_inside(stage);
            let (rgb, _, _) = demosaic_prepared_until(&prepared, &settings, &stop)
                .map_err(failed)?
                .ok_or(Retry::Stop(Stopped::GaveWay(stage.name())))?;
            st.buf = Buf::Camera { prepared, rgb };
        }
        Stage::Bin(bin) => {
            let Buf::Mosaic(prepared) = take(&mut st.buf) else {
                unreachable!("the bin is the mosaic's")
            };
            let pattern = prepared.pattern.as_ref().expect("a bin is a mosaic's");
            let (rgb, width, height) = core_develop::reduced::bin_mosaic(
                &prepared.samples,
                prepared.width,
                prepared.height,
                pattern,
                *bin,
            );
            st.meta.bin = *bin;
            st.buf = Buf::Camera {
                prepared: Prepared {
                    samples: Vec::new(),
                    width,
                    height,
                    pattern: None,
                    gain_table: prepared.gain_table.clone().map(|at| at.binned(*bin)),
                    // The clip codes, when read, stay the full-size
                    // mosaic's.
                    ..prepared
                },
                rgb,
            };
        }
        Stage::Learned(model) => {
            let Input::Raw(frame) = input else {
                unreachable!("the learned denoiser is a raw's")
            };
            let Buf::Mosaic(prepared) = take(&mut st.buf) else {
                unreachable!("the learned denoiser is the mosaic's")
            };
            let stop = || hold.give_way_inside(stage);
            // Stopped part way, it is the walk's give-way, never the
            // model's failure: nothing stands in, nothing is kept.
            let network = models
                .denoise_until(model, frame, &prepared, &stop)
                .map_err(|why| {
                    if stop() {
                        Retry::Stop(Stopped::GaveWay(stage.name()))
                    } else {
                        Retry::Learned(why)
                    }
                })?;
            // The network is the demosaic: the one the edit chose gave
            // way to nothing.
            st.meta.gave_way = None;
            let plain = plain_for_pair(pair, &prepared, &st.settings, &stop)
                .map_err(failed)?
                .ok_or(Retry::Stop(Stopped::GaveWay(stage.name())))?;
            st.buf = Buf::CameraPair {
                prepared,
                network,
                plain,
            };
        }
        Stage::Denoise(options) if matches!(st.buf, Buf::Working(_)) => {
            let mut image = owned(working(&mut st.buf));
            let (w, h) = (image.width, image.height);
            denoise::denoise_rendered(&mut image.data, w, h, options).map_err(failed)?;
            st.buf = Buf::Working(Arc::new(image));
        }
        Stage::Denoise(options) => {
            let Buf::Camera { prepared, rgb } = &mut st.buf else {
                unreachable!("the denoise is camera RGB's or a picture's")
            };
            if let Some(model) = prepared.noise_model() {
                denoise::denoise_picture(
                    rgb,
                    prepared.width,
                    prepared.height,
                    &model,
                    &prepared.denoise_options(options),
                    prepared.monochrome,
                )
                .map_err(failed)?;
            }
        }
        Stage::HighlightFill(_) | Stage::HighlightStandIn(_) => {
            unreachable!("the walk runs the highlight fill itself (`fill_op`)")
        }
        Stage::Warp(options) => match &mut st.buf {
            Buf::Camera { prepared, rgb } => {
                let limit = prepared.warp_limit();
                apply_post_ops(
                    rgb,
                    prepared.width,
                    prepared.height,
                    options.area,
                    st.meta.bin,
                    limit,
                    &options.ops,
                );
            }
            Buf::CameraPair {
                prepared,
                network,
                plain,
            } => {
                let limit = prepared.warp_limit();
                apply_post_ops(
                    network,
                    prepared.width,
                    prepared.height,
                    options.area,
                    st.meta.bin,
                    limit,
                    &options.ops,
                );
                apply_post_ops(
                    plain,
                    prepared.width,
                    prepared.height,
                    options.area,
                    st.meta.bin,
                    limit,
                    &options.ops,
                );
            }
            _ => unreachable!("the file's warp is camera RGB's"),
        },
        Stage::IntoWorking {
            orientation,
            gain_table,
            ..
        } => {
            // The map is the move's alone: the prepare before it is the
            // same with the map or without, and keeps its key.
            st.settings.gain_table = *gain_table;
            let swapped = |o: Orientation| {
                matches!(
                    o,
                    Orientation::Transpose
                        | Orientation::Rotate90
                        | Orientation::Transverse
                        | Orientation::Rotate270
                )
            };
            if swapped(*orientation) {
                st.meta.full = (st.meta.full.1, st.meta.full.0);
            }
            match take(&mut st.buf) {
                Buf::Camera { mut prepared, rgb } => {
                    prepared.orientation = *orientation;
                    let d = core_develop::finish(prepared, rgb, None, None, &st.settings)
                        .map_err(failed)?;
                    st.meta.clip_level = d.clip_level;
                    st.buf = Buf::Working(Arc::new(d.image));
                }
                Buf::CameraPair {
                    mut prepared,
                    network,
                    plain,
                } => {
                    prepared.orientation = *orientation;
                    // The mosaic is the demosaic's and nothing in the
                    // move reads it: dropped, not copied for the plain.
                    prepared.samples = Vec::new();
                    let p = core_develop::finish(prepared.clone(), plain, None, None, &st.settings)
                        .map_err(failed)?;
                    let m = core_develop::finish(prepared, network, None, None, &st.settings)
                        .map_err(failed)?;
                    st.meta.clip_level = m.clip_level;
                    st.buf = Buf::Pair {
                        model: Arc::new(m.image),
                        plain: Arc::new(p.image),
                    };
                }
                _ => unreachable!("the move into the working space is camera RGB's"),
            }
        }
        Stage::Blend { luma, chroma } => {
            let Buf::Pair { model, plain } = take(&mut st.buf) else {
                unreachable!("the blend is the pair's")
            };
            st.buf = Buf::Working(blend(&model, &plain, *luma, *chroma));
        }
        Stage::White { own, light } => {
            let image = working(&mut st.buf);
            let m = greycard_edit::white::adaptation(*own, *light).ok_or_else(|| {
                failed(format!(
                    "no white balance from {:.0} K {:+.4} to {:.0} K {:+.4}",
                    own.cct, own.duv, light.cct, light.duv
                ))
            })?;
            st.buf = Buf::Working(Arc::new(white_matrix(owned(image), &m)));
            st.meta.picture = Some((*own, *light));
        }
        Stage::Orient(o) => {
            let image = working(&mut st.buf);
            st.buf = Buf::Working(Arc::new(core_develop::orient(owned(image), *o)));
            if swaps(*o) {
                st.meta.full = (st.meta.full.1, st.meta.full.0);
            }
        }
        Stage::Reduce(bin) => {
            let image = working(&mut st.buf);
            st.meta.bin = *bin;
            st.buf = Buf::Working(Arc::new(greycard_render::reduce::reduce(&image, *bin)));
        }
        Stage::ReduceHeld(factor) => {
            let image = working(&mut st.buf);
            st.meta.bin = *factor as usize;
            st.buf = Buf::Working(Arc::new(greycard_render::reduce::reduce_to_cover(
                &image,
                *factor as usize,
            )));
        }
        Stage::Lens(corrections) => match &mut st.buf {
            // In camera space, before the move into the working space:
            // a merge's frame. The corrections are linear in the
            // samples and carry no colorimetry, so they run on camera
            // RGB as they run on the working picture.
            Buf::Camera { prepared, rgb } => {
                lens_in_camera(rgb, prepared.width, prepared.height, corrections);
            }
            Buf::CameraPair {
                prepared,
                network,
                plain,
            } => {
                lens_in_camera(network, prepared.width, prepared.height, corrections);
                lens_in_camera(plain, prepared.width, prepared.height, corrections);
            }
            _ => {
                let image = working(&mut st.buf);
                st.buf = Buf::Working(lens_working(image, corrections));
            }
        },
        Stage::Defringe(options) => {
            let mut image = owned(working(&mut st.buf));
            greycard_core::develop::defringe::defringe(&mut image, options);
            st.buf = Buf::Working(Arc::new(image));
        }
        Stage::Retouch(retouch, fills, shown) => {
            let image = working(&mut st.buf);
            let chosen = retouch.choose_sources(&image);
            let applied = retouch.with_sources(&chosen);
            walked.sources = applied.chosen_patches(&chosen);
            // Patched in place when nothing else holds it, as every
            // other stage on the working picture is.
            let mut picture = owned(image);
            let mut unmade = Vec::new();
            models.shown(shown.as_ref());
            models.fills_ahead(&applied, &picture);
            applied.apply_with(&mut picture, |patch, region, before| {
                let made = match fills {
                    Fills::Run => models.fill(patch, region, before),
                    Fills::Read { factor, full } => {
                        let read =
                            models.fill_read(patch, region, before, *factor, *full, shown.as_ref());
                        if read.is_none() {
                            walked.without.push(format!("the fill {}", patch.name()));
                        }
                        read
                    }
                };
                if made.is_some() {
                    return made;
                }
                unmade.push(patch.id);
                match fills {
                    Fills::Run => models.stand_in(patch, region, before),
                    Fills::Read { .. } => None,
                }
            });
            if models.fill_given_up() {
                return Err(Retry::Stop(Stopped::GaveWay(stage.name())));
            }
            st.retouch = Some(Applied {
                retouch: applied,
                unmade,
                shown: *shown,
            });
            st.buf = Buf::Working(Arc::new(picture));
        }
        Stage::LocalContrast(options) => {
            let mut image = owned(working(&mut st.buf));
            walked.detail = Some(local_contrast(&mut image, options, st.meta.clip_level));
            st.buf = Buf::Working(Arc::new(image));
        }
        Stage::Negative(options) => {
            let mut image = owned(working(&mut st.buf));
            // Read on the scan, where the holder is told by its density.
            st.meta.picture_cells = negative::picture_cells(&image, options.measure).map(Arc::new);
            let stats = negative::negative(&mut image, options);
            log_negative(&stats, image.width, image.height);
            walked.negative = Some(stats);
            st.buf = Buf::Working(Arc::new(image));
        }
        Stage::Dehaze(options) => {
            let mut image = owned(working(&mut st.buf));
            // The sharpen's guide is dehazed as the picture is, so the
            // dehaze moves what the sharpen calls flat as it did before
            // the guide.
            walked.dehaze = Some(match st.taps.sharpen_guide.take() {
                Some(SharpenGuide::Working(guide)) => {
                    let mut guide = owned(guide);
                    let stats = dehaze::dehaze_also(&mut image, &mut guide, options);
                    st.taps.sharpen_guide = Some(SharpenGuide::Working(Arc::new(guide)));
                    stats
                }
                guide => {
                    // One on the device cannot be dehazed here; the
                    // sharpen then reads its input ([`SharpenGuide::working`]).
                    st.taps.sharpen_guide = guide;
                    dehaze::dehaze(&mut image, options)
                }
            });
            st.buf = Buf::Working(Arc::new(image));
        }
        Stage::LensBlur(stage) => {
            // Reads the depth it was given; without it the picture is
            // left as it is, and what it was made with says so.
            let image = working(&mut st.buf);
            let blurred = crate::lens_blur::apply(&image, stage, st.meta.clip_level);
            st.buf = Buf::Working(blurred.map_or(image, Arc::new));
            st.meta.depth = Some(DepthRead::of(stage.depth.as_ref()));
        }
        Stage::Effects(options) => {
            // The sharpen's guide, where there is one, is left as it
            // was: the spread light is smooth at the sharpen's scale,
            // and what is flat there is the scene's.
            let mut image = owned(working(&mut st.buf));
            greycard_core::develop::effects::effects(&mut image, options);
            st.buf = Buf::Working(Arc::new(image));
        }
        Stage::Sharpen(options, Delta::Only) => {
            // The picture as it was; the delta of what the sharpen
            // would have done, for the masks' Sharpen.
            let Buf::Working(image) = &st.buf else {
                unreachable!("a stage on the working picture")
            };
            let guide = SharpenGuide::working(&st.taps.sharpen_guide);
            let (_, _, delta) =
                sharpen_delta(image, guide, options, st.meta.radius, st.meta.clip_level);
            st.taps.sharpen = Some(SharpenTap::of(image, options, false, &delta));
            st.taps.sharpen_guide = None;
        }
        Stage::Sharpen(options, delta) => {
            let mut image = owned(working(&mut st.buf));
            let guide = SharpenGuide::working(&st.taps.sharpen_guide);
            let (radius, clip) = (st.meta.radius, st.meta.clip_level);
            let (stats, mask) = if delta.made() {
                let (stats, mask, delta) =
                    sharpen_with_delta(&mut image, guide, options, radius, clip);
                st.taps.sharpen = Some(SharpenTap::of(&image, options, true, &delta));
                (stats, mask)
            } else {
                sharpen_with_mask(&mut image, guide, options, radius, clip)
            };
            st.taps.sharpen_guide = None;
            walked.sharpen = Some(stats);
            walked.sharpen_mask = Some(mask);
            st.buf = Buf::Working(Arc::new(image));
        }
        Stage::Film(stage) => {
            // Giving way before it starts, as it runs to its end; the
            // print is a picture rendered already, which the finish
            // takes as one.
            let image = owned(working(&mut st.buf));
            let asked = Stage::Film(stage.clone());
            let give_way = || hold.give_way_inside(&asked);
            // A drag's print the device was to make at the frame's size,
            // here after it declined or failed: the quick one, as the
            // drag would have had without a device.
            let quick = match stage.size {
                None => models.film_on_cpu().map(|size| crate::film::FilmStage {
                    size: Some(size),
                    ..stage.clone()
                }),
                Some(_) => None,
            };
            let stage = quick.as_ref().unwrap_or(stage);
            let before = scene_printed(st.unlit.as_ref(), &image, st.meta.source, stage);
            match crate::film::apply(image, stage, &give_way).map_err(failed)? {
                crate::film::Applied::Printed(print, read) => {
                    // The regions stay the scene's, placed on the print.
                    place_on_print(st, &print, stage, before);
                    st.buf = Buf::Working(Arc::new(print));
                    st.meta.source = Source::Film(read);
                }
                crate::film::Applied::GaveWay => {
                    return Err(Retry::Stop(Stopped::GaveWay("film")));
                }
            }
        }
        Stage::FilmLight(_) => unreachable!("the film's light is the walk's own"),
        Stage::Finish(_) => unreachable!("the finish is the caller's"),
        // Reads the depth it was given and leaves the picture as it is.
        #[cfg(any(test, feature = "testing"))]
        Stage::DepthProbe(depth) => {
            debug_assert!(
                matches!(st.buf, Buf::Working(_)),
                "the depth's stages read a picture in memory"
            );
            st.meta.depth = Some(DepthRead::of(depth.as_ref()));
        }
    }
    Ok(())
}

/// Whether `steps` are a held slider's ([`Purpose::Held`]).
fn is_held(steps: &Steps) -> bool {
    steps.ops().any(|s| matches!(s, Stage::ReduceHeld(_)))
}

/// The regions' plane under `stage`'s `print`, whose cells place a
/// pixel in them ([`greycard_render::finish::Guide::over`]), and beside
/// it the scene printed, which Auto reads.
fn place_on_print(
    st: &mut Carried,
    print: &WorkingImage,
    stage: &crate::film::FilmStage,
    before: BeforeFilm,
) {
    let full = (st.meta.full.0 as usize, st.meta.full.1 as usize);
    st.taps.guide = st.taps.guide.take().map(|g| {
        let over = match stage.reduced_by {
            1 => g.over(print),
            k => g.over_reduced(print, k as usize, full),
        };
        Arc::new(over.with_before_film(before))
    });
}

/// What the Negative stage used, in one line of the log: the base,
/// the points, and, for auto points, what the measure read and left
/// out.
fn log_negative(stats: &NegativeStats, width: usize, height: usize) {
    let round = |v: [f32; 3]| v.map(|x| (x * 1000.0).round() / 1000.0);
    let measured = stats.measured.map_or(String::new(), |m| {
        let r3 = |x: f32| (x * 1000.0).round() / 1000.0;
        let points = match (m.axis, m.fallback) {
            (Some(a), _) => format!(
                "points {} of the way from the percentiles to the neutral axis{}, \
                 red {} x green {:+}, blue {} x green {:+}, {} cells in {} bands",
                r3(a.weight),
                a.limit
                    .map_or(String::new(), |t| format!(" (held by {})", t.reason())),
                r3(a.red.slope),
                r3(a.red.offset),
                r3(a.blue.slope),
                r3(a.blue.offset),
                a.cells,
                r3(a.bands)
            ),
            (None, Some(why)) => format!("points at each channel's percentiles: {}", why.reason()),
            (None, None) => "points at the percentiles".to_owned(),
        };
        format!(
            "; {points}; read {} of {}x{} cells, left out {} outside the crop, {} holder, \
             {} light past the film, {} outside the picture area {:?}",
            m.cells,
            m.grid.0,
            m.grid.1,
            m.outside_crop,
            m.holder,
            m.bright,
            m.border,
            m.area.map(|a| a.map(|x| (x * 1000.0).round() / 1000.0)),
        )
    });
    tracing::info!(
        "negative at {width}x{height}: base {:?}, {} black {:?}, white {:?}, \
         {} pixels at the floor, {} samples taken for specks{measured}",
        round(stats.base),
        if stats.auto { "auto" } else { "manual" },
        round(stats.black),
        round(stats.white),
        stats.clipped,
        stats.despeckled,
    );
}

/// `corrections` made of camera RGB `rgb`, `width` by `height`, in
/// place. A correction that moves no pixel, such as a panorama's
/// vignetting, changes the samples where they lie, with no second frame.
fn lens_in_camera(
    rgb: &mut Vec<f32>,
    width: usize,
    height: usize,
    corrections: &[greycard_core::develop::lens::LensCorrection],
) {
    for c in corrections {
        let image = WorkingImage {
            width,
            height,
            data: std::mem::take(rgb),
        };
        *rgb = greycard_core::develop::lens::correct_owned(image, c).0.data;
    }
}

/// `corrections` made of the working picture `image`. A picture
/// something else holds too, such as the learned denoiser's at full
/// strength, is read where it lies and corrected into a new one, not
/// copied first. One nothing else holds is vignetted in place when the
/// correction moves no pixel.
fn lens_working(
    mut image: Arc<WorkingImage>,
    corrections: &[greycard_core::develop::lens::LensCorrection],
) -> Arc<WorkingImage> {
    use greycard_core::develop::lens;
    for c in corrections {
        image = Arc::new(match Arc::try_unwrap(image) {
            Ok(own) => lens::correct_owned(own, c).0,
            Err(shared) => lens::correct(&shared, c).0,
        });
    }
    image
}

/// A run of stages on the device, `i..end` of `steps`: the CA and the
/// lens one at a time on pictures in memory, the Detail section and the
/// sharpen as one run with one upload at its head and the device's
/// picture between, a run ending at the shader writing its texture and
/// one ending at the CPU's finish read back in full floats. The
/// viewport's sharpen asks `hold` between its submissions whether to
/// give way inside it. `retried`: the card is tried again for want of
/// room, and the run keeps nothing more on it.
// The steps and the run, the device, what the walk carries and keeps,
// the models, the hold, and whether the card is tried again.
#[allow(clippy::too_many_arguments)]
fn device_run(
    steps: &Steps,
    std::ops::Range { start: i, end }: std::ops::Range<usize>,
    ctx: &greycard_gpu::Context,
    st: &mut Carried,
    kept: &mut Kept,
    models: &mut dyn Models,
    places: &mut Vec<Place>,
    (walked, seconds): (&mut Walked, &mut Vec<StageTime>),
    hold: &dyn Hold,
    retried: bool,
) -> greycard_gpu::Result<()> {
    match &steps.steps[i] {
        Step::Op(Stage::Ca(options)) => {
            let Buf::Mosaic(prepared) = &mut st.buf else {
                unreachable!("the CA is the mosaic's")
            };
            let started = Instant::now();
            let pattern = prepared.pattern.clone().expect("a CA is a mosaic's");
            // A frame with headroom is measured on the mosaic it makes
            // without it, and corrected by that fit. The reference is
            // let go only once the device has corrected: a device that
            // declines or fails leaves it for the CPU's run. An X-Trans
            // frame's guards read the noise the prepare measured.
            let measured = prepared
                .ca_reference
                .as_ref()
                .map(|r| r.mosaic(&prepared.samples));
            let (samples, stats) = ctx.correct_ca_knowing(
                &prepared.samples,
                measured.as_deref(),
                prepared.width,
                prepared.height,
                &pattern,
                options,
                prepared.noise_model().as_ref(),
            )?;
            prepared.samples = samples;
            prepared.ca_reference = None;
            prepared.chromatic_aberration = Some(stats);
            walked.ca = Some(stats);
            seconds.push(StageTime::since("CA", On::Gpu, started));
            places.push(Place::Gpu);
            return Ok(());
        }
        Step::Op(stage @ Stage::Demosaic(method, _)) => {
            let Buf::Mosaic(prepared) = &st.buf else {
                unreachable!("the demosaic is the mosaic's")
            };
            let started = Instant::now();
            let give_way = || hold.give_way_inside(stage);
            let rgb = demosaic_on_device(ctx, *method, prepared, &st.settings, &give_way)?;
            let Buf::Mosaic(prepared) =
                std::mem::replace(&mut st.buf, Buf::Working(Arc::new(WorkingImage::new(0, 0))))
            else {
                unreachable!("checked above")
            };
            st.buf = Buf::Camera { prepared, rgb };
            seconds.push(StageTime::since("demosaic", On::Gpu, started));
            places.push(Place::Gpu);
            return Ok(());
        }
        Step::Op(stage @ Stage::Denoise(options)) => {
            let started = Instant::now();
            // Its working set asked of the card first, as a model's
            // run is: short, the CPU's for the frame.
            let models = std::cell::RefCell::new(models);
            let room = |need| {
                crate::ai::op_room(
                    need,
                    "the denoise",
                    || ctx.release(),
                    |need, free| models.borrow_mut().let_go_for_op(need, free),
                )
            };
            let terms = greycard_gpu::DenoiseTerms {
                room: &room,
                budget: hold.budget().piece,
                give_way: &|| hold.give_way_inside(stage),
            };
            if let Buf::Working(_) = &st.buf {
                // As `denoise::denoise_rendered` does it, the picture
                // put back as it was where the card declines.
                let mut image = owned(working(&mut st.buf));
                let (w, h) = (image.width, image.height);
                let (model, kept) = noise::rendered_noise(&image.data, w, h);
                let options = options.with_kept([kept; 3]);
                let below = denoise::take_below_zero(&mut image.data);
                let ran = ctx.denoise_profiled(&mut image.data, w, h, &model, &options, &terms);
                denoise::put_below_zero(&mut image.data, &below);
                st.buf = Buf::Working(Arc::new(image));
                ran?;
                seconds.push(StageTime::since("denoise", On::Gpu, started));
                places.push(Place::Gpu);
                return Ok(());
            }
            let Buf::Camera { prepared, rgb } = &mut st.buf else {
                unreachable!("the denoise is camera RGB's or a picture's")
            };
            // A monochrome frame's one plane is the CPU's; a frame with
            // no noise model is left as the CPU leaves it.
            if prepared.monochrome {
                return Err(greycard_gpu::Error::Unsupported(
                    "a monochrome frame's denoise".into(),
                ));
            }
            if let Some(model) = prepared.noise_model() {
                ctx.denoise_profiled(
                    rgb,
                    prepared.width,
                    prepared.height,
                    &model,
                    &prepared.denoise_options(options),
                    &terms,
                )?;
            }
            seconds.push(StageTime::since("denoise", On::Gpu, started));
            places.push(Place::Gpu);
            return Ok(());
        }
        Step::Op(Stage::Lens(corrections)) => {
            let started = Instant::now();
            let Buf::Working(input) = &st.buf else {
                unreachable!("the lens is the working picture's")
            };
            let mut image: Option<WorkingImage> = None;
            // Those that move pixels one after another are one trip to
            // the device. One that moves nothing is a multiply a pixel,
            // quicker on the CPU than the trip.
            for run in corrections.chunk_by(|a, b| a.moves() && b.moves()) {
                let from = image.as_ref().unwrap_or(input);
                image = Some(if run[0].moves() {
                    ctx.correct_lenses(from, run)?.0
                } else {
                    greycard_core::develop::lens::correct(from, &run[0]).0
                });
            }
            if let Some(image) = image {
                st.buf = Buf::Working(Arc::new(image));
            }
            seconds.push(StageTime::since("lens", On::Gpu, started));
            places.push(Place::Gpu);
            return Ok(());
        }
        Step::Op(stage @ Stage::Defringe(options)) => {
            let started = Instant::now();
            let Buf::Working(input) = &st.buf else {
                return Err(greycard_gpu::Error::Unsupported(
                    "a defringe of a picture not in memory".into(),
                ));
            };
            let (image, _) = ctx.defringe_within(
                input,
                options,
                (hold.budget().piece, &|| hold.give_way_inside(stage)),
            )?;
            st.buf = Buf::Working(Arc::new(image));
            seconds.push(StageTime::since("defringe", On::Gpu, started));
            places.push(Place::Gpu);
            return Ok(());
        }
        Step::Op(Stage::LensBlur(stage)) => {
            let started = Instant::now();
            let Buf::Working(input) = &st.buf else {
                return Err(greycard_gpu::Error::Unsupported(
                    "a lens blur of a picture not in memory".into(),
                ));
            };
            // The viewport's walk keeps what the focus made for an
            // Amount drag (off a discrete card only until the picture
            // rests, [`Kept::at_rest`]); an export's keeps nothing on the
            // device, nor a walk made again for want of room, whose
            // later ops would run short again for the planes it kept,
            // nor one at a size whose planes lately had to go to fit.
            let viewport = steps
                .steps
                .iter()
                .any(|s| matches!(s, Step::Op(Stage::Finish(crate::stages::Finish::Shader))));
            let keeps =
                viewport && !retried && ctx.may_keep_lens_blur_planes(input.width, input.height);
            if !keeps {
                kept.blurred = None;
            }
            let held = keeps.then_some(&mut kept.blurred);
            let blurred =
                crate::lens_blur::apply_on_device(ctx, input, stage, st.meta.clip_level, held)?;
            if let Some(image) = blurred {
                st.buf = Buf::Working(Arc::new(image));
            }
            st.meta.depth = Some(DepthRead::of(stage.depth.as_ref()));
            seconds.push(StageTime::since("lens blur", On::Gpu, started));
            places.push(Place::Gpu);
            return Ok(());
        }
        Step::Op(asked @ Stage::Film(stage)) => {
            let started = Instant::now();
            let Buf::Working(input) = &st.buf else {
                return Err(greycard_gpu::Error::Unsupported(
                    "a film of a picture not in memory".into(),
                ));
            };
            let give_way = || hold.give_way_inside(asked);
            let mut let_go = |need, free| models.let_go_for_op(need, free);
            // A held slider's print stays on the device, its scene there
            // from one move to the next where the move leaves it.
            if stage.reduced_by > 1 {
                let size = (input.width, input.height);
                let made = crate::film::Made::of(ctx, stage, size, kept.film_made.take())?;
                kept.film_made = Some(made.clone());
                let (scene, before) = match kept.film_scene.take() {
                    // The scene is the last move's; what it is printed on
                    // is this one's.
                    Some((from, scene, before)) if Arc::ptr_eq(&from, input) => {
                        (scene, before.printed_on(stage.stock()))
                    }
                    _ => (
                        Arc::new(ctx.upload(input)?),
                        scene_printed(st.unlit.as_ref(), input, st.meta.source, stage),
                    ),
                };
                kept.film_scene = Some((input.clone(), scene.clone(), before.clone()));
                let full = (st.meta.full.0 as usize, st.meta.full.1 as usize);
                let Some(drawn) =
                    crate::film::draw_on_device(ctx, &scene, full, &made, &give_way, &mut let_go)?
                else {
                    return Err(greycard_gpu::Error::GaveWay);
                };
                let guide = st.taps.guide.take();
                st.taps.guide =
                    guide.map(|g| Arc::new(g.over_cells(drawn.cells).with_before_film(before)));
                st.buf = Buf::Texture(drawn.texture);
                st.meta.source = Source::Film(drawn.print);
                seconds.push(StageTime::since("film", On::Gpu, started));
                places.push(Place::Gpu);
                return Ok(());
            }
            let before = scene_printed(st.unlit.as_ref(), input, st.meta.source, stage);
            // The viewport's print is left on the device as it is drawn,
            // and read back for what the guide measures of it.
            let shown = walked.sharpen_mask.is_none()
                && matches!(
                    steps.steps.get(end),
                    Some(Step::Op(Stage::Finish(crate::stages::Finish::Shader)))
                );
            let (applied, texture) =
                crate::film::print_on_device(ctx, input, stage, shown, &give_way, &mut let_go)?;
            match applied {
                crate::film::Applied::Printed(print, read) => {
                    // The regions stay the scene's, placed on the print.
                    place_on_print(st, &print, stage, before);
                    st.buf = match texture {
                        Some(texture) => Buf::Texture(texture),
                        None => Buf::Working(Arc::new(print)),
                    };
                    st.meta.source = Source::Film(read);
                }
                crate::film::Applied::GaveWay => return Err(greycard_gpu::Error::GaveWay),
            }
            seconds.push(StageTime::since("film", On::Gpu, started));
            places.push(Place::Gpu);
            return Ok(());
        }
        _ => {}
    }
    let shader = matches!(
        steps.steps.get(end),
        Some(Step::Op(Stage::Finish(crate::stages::Finish::Shader)))
    );
    // An export's run: its picture is read back for the CPU's finish,
    // and nothing of it is kept on the device past the run: no upload,
    // no point, and no working set of a size the context did not hold.
    // So is a run the film follows, which reads a picture in memory
    // wherever it runs.
    let download = matches!(
        steps.steps[end.min(steps.steps.len())..]
            .iter()
            .find(|s| !matches!(s, Step::Keep(_))),
        Some(Step::Op(
            Stage::Finish(crate::stages::Finish::Cpu { .. }) | Stage::FilmLight(_) | Stage::Film(_)
        ))
    );
    // The last op of the run writes the viewport's texture when the
    // shader is next.
    let last = (i..end)
        .rev()
        .find(|&j| matches!(steps.steps[j], Step::Op(_)))
        .expect("a run holds an op");
    // The picture in memory the run began at, while nothing in the
    // run has changed it: an export's run that only reads it (the
    // sharpen's delta alone) gives it back rather than its copy.
    let mut unchanged = match &st.buf {
        Buf::Working(picture) => Some(picture.clone()),
        _ => None,
    };
    let sets = ctx.kept_sizes();
    // The picture the run began at and its upload, while the sharpen's
    // guide is that picture: the guide on the device without a second
    // upload.
    let mut began = None;
    let mut image = match &st.buf {
        Buf::Device(image) => image.clone(),
        Buf::Working(picture) => match &kept.uploaded {
            Some((from, image)) if Arc::ptr_eq(from, picture) => image.clone(),
            _ => {
                // The dehaze's copy was read off the old upload's run.
                kept.uploaded = None;
                kept.haze = None;
                let started = Instant::now();
                let image = Arc::new(ctx.upload(picture)?);
                seconds.push(StageTime::since("upload", On::Queued, started));
                // Held past the first op it would hold a frame's
                // picture on the card for nothing, but a held slider's,
                // which its next move reads again.
                if !download || is_held(steps) {
                    kept.uploaded = Some((picture.clone(), image.clone()));
                }
                image
            }
        },
        _ => unreachable!("a run on the device begins at a picture"),
    };
    if let (Buf::Working(picture), Some(SharpenGuide::Working(guide))) =
        (&st.buf, &st.taps.sharpen_guide)
        && Arc::ptr_eq(picture, guide)
    {
        began = Some((picture.clone(), image.clone()));
    }
    let texture = shader
        .then(|| ctx.viewport_texture(image.width(), image.height()))
        .transpose()?;
    // Once the texture is written there is no picture to keep.
    let mut written = None;
    for j in i..end {
        let started = Instant::now();
        match &steps.steps[j] {
            Step::Keep(_) if written.is_some() || download => places.push(Place::Cpu),
            Step::Keep(keep) => {
                places.push(Place::Cpu);
                kept.put(Point {
                    keep: *keep,
                    steps: steps.steps[..=j].to_vec(),
                    places: places.clone(),
                    buf: KeptBuf::Device(image.clone()),
                    meta: st.meta.clone(),
                    taps: st.taps.clone(),
                    retouch: st.retouch.clone(),
                    ran: Ran::of(walked),
                    by: None,
                    rested: false,
                });
            }
            Step::Op(Stage::LocalContrast(options)) => {
                match texture.as_ref().filter(|_| j == last) {
                    Some(out) => {
                        walked.detail = Some(ctx.local_contrast_to_viewport_within(
                            &image,
                            options,
                            st.meta.clip_level,
                            out,
                            hold.budget(),
                        )?);
                        written = Some(out.clone());
                    }
                    None => {
                        let (out, stats) = ctx.local_contrast_within(
                            &image,
                            options,
                            st.meta.clip_level,
                            hold.budget(),
                        )?;
                        walked.detail = Some(stats);
                        image = Arc::new(out);
                        unchanged = None;
                    }
                }
                places.push(Place::Gpu);
            }
            Step::Op(Stage::Dehaze(options)) => {
                let to = steps.steps[..j].to_vec();
                let reduced = match &kept.haze {
                    Some((s, reduced)) if same_picture(s, &to) => reduced.clone(),
                    _ => {
                        kept.haze = None;
                        let reduced = Arc::new(ctx.dehaze_reduced(&image)?);
                        kept.haze = Some((to, reduced.clone()));
                        reduced
                    }
                };
                let Some(model) = reduced.model(options) else {
                    return Err(greycard_gpu::Error::Unsupported(format!(
                        "a strength of zero at {}",
                        options.amount
                    )));
                };
                // The sharpen's guide dehazed as the picture is, by the
                // picture's model.
                if let Some(guide) = st.taps.sharpen_guide.take() {
                    let guide = guide_on_device(&guide, ctx, &began, kept)?;
                    let (dehazed, _) = ctx.dehaze_within(&guide, &model, hold.budget())?;
                    st.taps.sharpen_guide = Some(SharpenGuide::Device(Arc::new(dehazed)));
                    began = None;
                }
                match texture.as_ref().filter(|_| j == last) {
                    Some(out) => {
                        walked.dehaze = Some(ctx.dehaze_to_viewport_within(
                            &image,
                            &model,
                            out,
                            hold.budget(),
                        )?);
                        written = Some(out.clone());
                    }
                    None => {
                        let (out, stats) = ctx.dehaze_within(&image, &model, hold.budget())?;
                        walked.dehaze = Some(stats);
                        image = Arc::new(out);
                        unchanged = None;
                    }
                }
                places.push(Place::Gpu);
            }
            Step::Op(Stage::Effects(options)) => {
                match texture.as_ref().filter(|_| j == last) {
                    Some(out) => {
                        ctx.effects_to_viewport(&image, options, out)?;
                        written = Some(out.clone());
                    }
                    None => {
                        image = Arc::new(ctx.effects(&image, options)?);
                        unchanged = None;
                    }
                }
                places.push(Place::Gpu);
            }
            Step::Op(Stage::Sharpen(options, delta)) if texture.is_none() && download => {
                let (radius, clip) = (st.meta.radius, st.meta.clip_level);
                let guide = match st.taps.sharpen_guide.take() {
                    Some(g) => Some(guide_on_device(&g, ctx, &began, kept)?),
                    None => None,
                };
                began = None;
                let (out, stats, d) = ctx.sharpen_to_image(
                    &image,
                    guide.as_deref(),
                    options,
                    radius,
                    clip,
                    delta.sharpens(),
                    delta.made(),
                )?;
                if let Some(d) = d {
                    st.taps.sharpen = Some(SharpenTap {
                        width: image.width() as usize,
                        height: image.height() as usize,
                        options: *options,
                        sharpened: delta.sharpens(),
                        delta: greycard_render::detail::sharpen_delta(&d),
                    });
                }
                if let Some(out) = out {
                    walked.sharpen = Some(stats);
                    image = Arc::new(out);
                    unchanged = None;
                }
                places.push(Place::Gpu);
            }
            Step::Op(stage @ Stage::Sharpen(options, delta)) => {
                let out = match &texture {
                    Some(out) => out.clone(),
                    None => ctx.viewport_texture(image.width(), image.height())?,
                };
                let (radius, clip) = (st.meta.radius, st.meta.clip_level);
                let guide = match st.taps.sharpen_guide.take() {
                    Some(g) => Some(guide_on_device(&g, ctx, &began, kept)?),
                    None => None,
                };
                began = None;
                let (stats, d) = ctx.sharpen_or_give_way(
                    &image,
                    guide.as_deref(),
                    options,
                    radius,
                    clip,
                    &out,
                    (delta.made(), delta.sharpens()),
                    (hold.budget(), &|| hold.give_way_inside(stage)),
                )?;
                if let Some(d) = d {
                    let (w, h) = (image.width() as usize, image.height() as usize);
                    st.taps.sharpen = Some(SharpenTap {
                        width: w,
                        height: h,
                        options: *options,
                        sharpened: delta.sharpens(),
                        delta: greycard_render::detail::sharpen_delta(&d),
                    });
                }
                if delta.sharpens() {
                    walked.sharpen = Some(stats);
                }
                places.push(Place::Gpu);
                written = Some(out);
            }
            Step::Op(stage) => unreachable!("no device version of the {}", stage.name()),
            Step::Tap(_) => unreachable!("a run holds no tap"),
        }
        // The local contrast returns once its work is queued, and
        // whatever reads the device back next waits for it. The others
        // read back what they measured, and so wait themselves.
        if let Step::Op(stage) = &steps.steps[j] {
            let on = match stage {
                Stage::LocalContrast(_) => On::Queued,
                _ => On::Gpu,
            };
            seconds.push(StageTime::since(stage.name(), on, started));
        }
    }
    if download {
        // A set made here for a picture of another size than the one
        // the context held (a frame not open, or a set's) goes with
        // the run, rather than stay on the card where the viewport's
        // was until its next develop. One of the size held stays: the
        // open frame's export shares it with the viewport.
        let size = Some((image.width(), image.height()));
        let ran = |f: &dyn Fn(&Stage) -> bool| {
            steps.steps[i..end]
                .iter()
                .any(|s| matches!(s, Step::Op(op) if f(op)))
        };
        if ran(&|s| matches!(s, Stage::Sharpen(..))) && sets.sharpen != size {
            ctx.release_sharpen();
        }
        if ran(&|s| matches!(s, Stage::LocalContrast(_))) && sets.local_contrast != size {
            ctx.release_local_contrast();
        }
    }
    st.buf = match (written, texture) {
        (Some(out), _) => Buf::Texture(out),
        // Neither the Detail section nor the sharpen wrote it: the
        // upload goes to the viewport as it is.
        (None, Some(_)) => {
            return Err(greycard_gpu::Error::Unsupported(
                "nothing on the device to write the viewport's texture".into(),
            ));
        }
        (None, None) if download && unchanged.is_some() => {
            Buf::Working(unchanged.expect("checked"))
        }
        (None, None) if download => {
            let started = Instant::now();
            let picture = ctx.download(&image)?;
            seconds.push(StageTime::since("download", On::Gpu, started));
            Buf::Working(Arc::new(picture))
        }
        (None, None) => Buf::Device(image),
    };
    Ok(())
}

/// The sharpen's guide on the device: the device's own; the run's
/// upload, or the one kept, when the guide is the picture it was made
/// from; or uploaded now.
fn guide_on_device(
    guide: &SharpenGuide,
    ctx: &greycard_gpu::Context,
    began: &Option<(Arc<WorkingImage>, Arc<greycard_gpu::Image>)>,
    kept: &Kept,
) -> greycard_gpu::Result<Arc<greycard_gpu::Image>> {
    let picture = match guide {
        SharpenGuide::Device(image) => return Ok(image.clone()),
        SharpenGuide::Working(picture) => picture,
    };
    let held = [began.as_ref(), kept.uploaded.as_ref()];
    match held
        .into_iter()
        .flatten()
        .find(|(from, _)| Arc::ptr_eq(from, picture))
    {
        Some((_, image)) => Ok(image.clone()),
        None => Ok(Arc::new(ctx.upload(picture)?)),
    }
}

/// The working picture out of `buf`.
fn working(buf: &mut Buf) -> Arc<WorkingImage> {
    match std::mem::replace(buf, Buf::Working(Arc::new(WorkingImage::new(0, 0)))) {
        Buf::Working(image) => image,
        _ => unreachable!("a stage on the working picture"),
    }
}

/// The picture to change in place: its own when nothing else holds
/// it, a copy otherwise.
fn owned(image: Arc<WorkingImage>) -> WorkingImage {
    Arc::try_unwrap(image).unwrap_or_else(|a| (*a).clone())
}

/// A picture's white balance: the matrix `m` (rows) on every pixel of
/// the linear picture. The CPU reference, and the only version: the
/// stage runs where the picture's decode to linear does.
pub fn white_matrix(mut image: WorkingImage, m: &greycard_core::color::Matrix3) -> WorkingImage {
    use rayon::prelude::*;
    image.data.par_chunks_mut(3).for_each(|px| {
        let out = greycard_core::color::apply3(m, [px[0], px[1], px[2]]);
        px.copy_from_slice(&out);
    });
    image
}

fn swaps(o: Orientation) -> bool {
    matches!(
        o,
        Orientation::Transpose
            | Orientation::Rotate90
            | Orientation::Transverse
            | Orientation::Rotate270
    )
}

/// Rec.2020's luminance weights, the working space's own: the
/// luminance a pixel's change has in that space.
const LUMA: [f32; 3] = [0.2627, 0.6780, 0.0593];

/// `plain` taken toward `model`, the luminance `luma` of the way and
/// the chroma `chroma` of the way: the two are one picture in one
/// space, so the mix is that much of the denoise.
///
/// A pixel's change `d = model - plain` is split into its luminance,
/// `Y = LUMA . d` laid on all three channels (a grey change, whose
/// luminance is `Y` again since the weights sum to 1), and the rest,
/// `d - Y`, which has no luminance and is the change's color. The
/// working space is linear, so this split is exact and the two parts
/// add back to `d`; it costs a dot product a pixel. The luminance
/// is the working space's, not a perceptual one: what is kept at
/// `chroma` 0 is the plain's color noise, measured where it is made.
///
/// With the two equal it is the per-sample mix it always was, bit for
/// bit, and at the ends no copy is made.
///
/// Each pixel is its own, so the pool takes the picture in blocks and
/// writes the output once, without copying the plain first; the sum a
/// pixel makes is the same on any number of threads (§510).
pub fn blend(
    model: &Arc<WorkingImage>,
    plain: &Arc<WorkingImage>,
    luma: f32,
    chroma: f32,
) -> Arc<WorkingImage> {
    use rayon::prelude::*;
    /// Pixels a task: enough that the pool's overhead is lost in the
    /// work, few enough that a viewport's picture spreads over a pool.
    const BLOCK: usize = 3 * 16 * 1024;
    let s = luma.clamp(0.0, 1.0);
    let c = chroma.clamp(0.0, 1.0);
    if s == c && s >= 1.0 {
        return model.clone();
    }
    if s == c && s <= 0.0 {
        return plain.clone();
    }
    let mut data = vec![0f32; plain.data.len()];
    let blocks = data
        .par_chunks_mut(BLOCK)
        .zip(plain.data.par_chunks(BLOCK))
        .zip(model.data.par_chunks(BLOCK));
    if s == c {
        blocks.for_each(|((out, p), m)| {
            for ((o, p), m) in out.iter_mut().zip(p).zip(m) {
                *o = p + (m - p) * s;
            }
        });
    } else {
        // plain + c d + (s - c) Y: the chroma's share of the whole
        // change, and the luminance's difference on top.
        let k = s - c;
        blocks.for_each(|((out, p), m)| {
            for ((o, p), m) in out
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(p.as_chunks::<3>().0)
                .zip(m.as_chunks::<3>().0)
            {
                let d = [m[0] - p[0], m[1] - p[1], m[2] - p[2]];
                let y = k * (LUMA[0] * d[0] + LUMA[1] * d[1] + LUMA[2] * d[2]);
                for ((o, p), d) in o.iter_mut().zip(p).zip(d) {
                    *o = p + (c * d + y);
                }
            }
        });
    }
    Arc::new(WorkingImage {
        width: plain.width,
        height: plain.height,
        data,
    })
}

/// The masks' bands being made on a thread of their own beside the
/// walk: on the device's path the CPU is otherwise idle.
struct PlanesJob {
    made: std::sync::mpsc::Receiver<Option<DetailPlanes>>,
    cancel: Arc<AtomicBool>,
    steps: Vec<Step>,
    wants: DetailWants,
    haze_after: Option<greycard_core::develop::local_contrast::LocalContrastOptions>,
    level_scale: f32,
    started: Instant,
}

impl Drop for PlanesJob {
    /// A walk that ends without taking the planes up stops them.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl PlanesJob {
    /// A thread and not the pool's, whose panic would end the process;
    /// a panic here drops the sender, and the walk goes on without the
    /// planes.
    fn start(
        patched: Arc<WorkingImage>,
        steps: Vec<Step>,
        haze_after: Option<greycard_core::develop::local_contrast::LocalContrastOptions>,
        clip_level: f32,
        level_scale: f32,
        wants: DetailWants,
        reuse: Option<Arc<DetailPlanes>>,
    ) -> Option<Self> {
        let (send, made) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let spawned = std::thread::Builder::new()
            .name("detail planes".into())
            .spawn(move || {
                let planes = DetailPlanes::make_with(
                    &patched,
                    haze_after,
                    clip_level,
                    level_scale,
                    wants,
                    reuse.as_deref(),
                    &stop,
                );
                if !stop.load(Ordering::Relaxed) {
                    let _ = send.send(planes);
                }
            });
        match spawned {
            Ok(_) => Some(Self {
                made,
                cancel,
                steps,
                wants,
                haze_after,
                level_scale,
                started: Instant::now(),
            }),
            Err(e) => {
                log::warn!("the masks' detail bands: no thread to make them on: {e}");
                None
            }
        }
    }

    /// The planes, waited for, and kept for the next walk.
    fn land(self, kept: &mut Kept) -> Option<Arc<DetailPlanes>> {
        let waited = Instant::now();
        let planes = match self.made.recv() {
            Ok(planes) => planes.map(Arc::new),
            Err(_) => {
                log::warn!(
                    "the masks' detail bands: the thread making them died; developing without them"
                );
                None
            }
        };
        log::info!(
            "the masks' detail bands in {:.3} s, {:.3} s of it waited for",
            self.started.elapsed().as_secs_f64(),
            waited.elapsed().as_secs_f64()
        );
        kept.planes = planes.clone().map(|planes| KeptPlanes {
            steps: self.steps.clone(),
            wants: self.wants,
            haze_after: self.haze_after,
            level_scale: self.level_scale,
            planes,
        });
        planes
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;

    use greycard_core::develop::defringe::defringe;
    use greycard_core::develop::demosaic_prepared;
    use greycard_core::raw::{
        Calibration, CfaColor, CfaPattern, LevelPattern, Levels, Samples, SensorLayout,
    };
    use greycard_edit::Edit;

    use super::*;
    use crate::stages::{self, Purpose};

    mod fill_tests;
    mod rested_tests;

    /// A small Bayer raw with edges and texture for every stage to
    /// bite on: a ramp, a bright disk, and a fine checker.
    pub(crate) fn frame() -> Arc<RawFrame> {
        frame_of(160, 120, [1.0, 1.0])
    }

    /// A Bayer raw `w` by `h`, its red and blue drawn from the scene at
    /// `scale` times their radius from the center: a lateral chromatic
    /// aberration for the CA to find.
    fn frame_of(w: usize, h: usize, scale: [f32; 2]) -> Arc<RawFrame> {
        frame_on(CfaPattern::rggb(), w, h, scale)
    }

    /// [`frame_of`] through `pattern`.
    fn frame_on(pattern: CfaPattern, w: usize, h: usize, scale: [f32; 2]) -> Arc<RawFrame> {
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let scene = |x: f32, y: f32| {
            let ramp = 200.0 + 2400.0 * x / w as f32;
            let (dx, dy) = (x - w as f32 * 0.6, y - h as f32 * 0.4);
            let r = (w.min(h) as f32 / 6.0).powi(2);
            let disk = if dx * dx + dy * dy < r { 1200.0 } else { 0.0 };
            let checker = if ((x / 3.0).floor() + (y / 3.0).floor()) as i64 % 2 == 0 {
                150.0
            } else {
                0.0
            };
            ramp + disk + checker
        };
        let mut samples = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (gain, k) = match pattern.color_at(y, x) {
                    CfaColor::Red => (0.55, scale[0]),
                    CfaColor::Green => (1.0, 1.0),
                    CfaColor::Blue => (0.4, scale[1]),
                    CfaColor::Other(_) => unreachable!(),
                };
                let (fx, fy) = (cx + (x as f32 - cx) * k, cy + (y as f32 - cy) * k);
                samples.push((scene(fx, fy) * gain).min(4000.0) as u16);
            }
        }
        Arc::new(RawFrame {
            make: "Test".into(),
            model: "Cam".into(),
            other_names: Vec::new(),
            width: w,
            height: h,
            channels: 1,
            layout: SensorLayout::Cfa(pattern),
            samples: Samples::U16(samples),
            levels: Levels {
                black: LevelPattern::uniform(64.0, 1),
                white: LevelPattern::uniform(4095.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some([2.0, 1.0, 1.6]),
            calibrations: vec![Calibration {
                illuminant: 21,
                color_matrix: vec![
                    0.9766, -0.2953, -0.1254, -0.4276, 1.2116, 0.2433, -0.0437, 0.1336, 0.5131,
                ],
                forward_matrix: None,
            }],
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        })
    }

    /// An edit with every CPU stage after the base on.
    fn edit() -> Edit {
        let mut edit = Edit::default();
        edit.noise.profiled = true;
        edit.lens.defringe = true;
        edit.detail.texture = 0.3;
        edit.detail.clarity = 0.4;
        edit.detail.dehaze = 0.25;
        edit
    }

    fn walk_cpu(
        edit: &Edit,
        purpose: &Purpose,
        input: &Input,
        turn: u8,
        kept: &mut Kept,
    ) -> Walked {
        let steps = stages::stages(edit, purpose, &input.facts(turn), None);
        let plan = plan(&steps, purpose, false);
        walk(
            &steps,
            &plan,
            input,
            kept,
            &mut NoModels,
            &mut None,
            &NoHold,
        )
        .expect("walks")
    }

    /// A device of the tests' own, none where there is no adapter;
    /// under CI (GREYCARD_REQUIRE_GPU) a missing one fails the test
    /// rather than pass it.
    fn device() -> Option<Option<greycard_gpu::Context>> {
        match greycard_gpu::Context::own() {
            Ok(ctx) => Some(Some(ctx)),
            Err(e) => {
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "no device for the walk ({e}) and GREYCARD_REQUIRE_GPU is set"
                );
                eprintln!("SKIPPED: no device for the walk ({e})");
                None
            }
        }
    }

    fn picture(w: &Walked) -> Arc<WorkingImage> {
        match &w.buf {
            Buf::Working(image) => image.clone(),
            _ => panic!("a CPU walk ends at a picture in memory"),
        }
    }

    /// A walk's picture wherever it ends: the viewport's print is left on
    /// the device `gpu` as its texture, and read back.
    fn picture_on(w: &Walked, gpu: &Option<greycard_gpu::Context>) -> Arc<WorkingImage> {
        match &w.buf {
            Buf::Texture(texture) => {
                let ctx = gpu.as_ref().expect("a texture's device");
                Arc::new(crate::worker::tests::read_viewport(ctx, texture))
            }
            _ => picture(w),
        }
    }

    /// The walk on the CPU is the stages run by hand in their order:
    /// the engine's develop with its CA inside the prepare and its
    /// denoise inside the demosaic, then the defringe, the local
    /// contrast, the dehaze, and the sharpen, to the bit.
    #[test]
    fn a_walk_on_the_cpu_is_the_stages_run_by_hand() {
        // Past the CA's smallest side, with an aberration for it to
        // correct, so its half of the split is held too.
        walks_as_by_hand(frame_of(640, 480, [1.004, 0.996]));
    }

    /// A frame with light over its white walks as the core develops
    /// it, its CA measured on the mosaic it makes without that light
    /// (`Prepared::ca_reference`), on the CPU.
    #[test]
    fn a_frame_with_headroom_walks_as_by_hand() {
        walks_as_by_hand(headroom_frame());
        let settings = edit().settings(&greycard_edit_io::Stores::user());
        let prepared =
            core_develop::prepare_before_ca(&headroom_frame(), &settings, false).unwrap();
        assert!(
            prepared.ca_reference.is_some(),
            "the reference kept for the CA"
        );
    }

    /// [`frame_of`]'s frame with its white under where its samples
    /// stop (4000) and its saturation there: a disk and a ramp past
    /// the white.
    fn headroom_frame() -> Arc<RawFrame> {
        headroom_frame_of(640, 480)
    }

    /// [`headroom_frame`] at another size.
    fn headroom_frame_of(w: usize, h: usize) -> Arc<RawFrame> {
        let mut raw = (*frame_of(w, h, [1.004, 0.996])).clone();
        raw.levels.white = LevelPattern::uniform(3300.0, 1);
        raw.levels.saturation = Some(4000.0);
        assert!(raw.levels.headroom() > 1.2);
        Arc::new(raw)
    }

    fn walks_as_by_hand(raw: Arc<RawFrame>) {
        let edit = edit();
        let walked = walk_cpu(
            &edit,
            &Purpose::Viewport,
            &Input::Raw(raw.clone()),
            0,
            &mut Kept::new(),
        );

        let settings = DevelopSettings {
            orientation: Some(raw.orientation),
            ..edit.settings(&greycard_edit_io::Stores::user())
        };
        let prepared = prepare_with(&raw, &settings, false, None).unwrap();
        let radius = prepared.sharpen_radius;
        let (rgb, dual, denoised) = demosaic_prepared(&prepared, &settings).unwrap();
        assert!(denoised.is_some(), "the profiled denoise ran");
        let d = core_develop::finish(prepared, rgb, dual, denoised, &settings).unwrap();
        let mut want = d.image;
        defringe(&mut want, &edit.lens.defringe().unwrap());
        // The sharpen's guide: the picture before the local contrast,
        // dehazed with the picture.
        let mut guide = want.clone();
        local_contrast(&mut want, &edit.detail.options().unwrap(), d.clip_level);
        dehaze::dehaze_also(
            &mut want,
            &mut guide,
            &edit.detail.dehaze_options().unwrap(),
        );
        let (_, mask) = sharpen_with_mask(
            &mut want,
            Some(&guide),
            &edit.sharpen.options().unwrap(),
            radius,
            d.clip_level,
        );

        let got = picture(&walked);
        assert_eq!((got.width, got.height), (want.width, want.height));
        assert!(got.data == want.data, "the walk is the stages by hand");
        assert_eq!(walked.sharpen_mask.as_deref(), Some(&mask[..]));
        assert_eq!(walked.meta.clip_level, d.clip_level);
        assert!(walked.taps.guide.is_some());
        assert!(walked.ca.is_some_and(|c| c.corrected), "the CA corrected");
        assert_eq!(walked.from, None);
        assert!(walked.places.iter().all(|p| *p == Place::Cpu));
    }

    /// With Texture, Clarity, and Structure at zero there is no guide:
    /// the dehazed picture's own sharpen, as before the guide, to the
    /// bit. And a sharpen moved after a walk with the guide reads the
    /// guide kept with the picture before the sharpen, so the picture
    /// it makes is a walk from nothing's.
    #[test]
    fn detail_at_zero_sharpens_as_before_and_a_kept_guide_serves() {
        let raw = frame_of(640, 480, [1.0, 1.0]);
        let mut edit = edit();
        edit.detail.texture = 0.0;
        edit.detail.clarity = 0.0;
        let input = Input::Raw(raw.clone());
        let walked = walk_cpu(&edit, &Purpose::Viewport, &input, 0, &mut Kept::new());
        let settings = DevelopSettings {
            orientation: Some(raw.orientation),
            ..edit.settings(&greycard_edit_io::Stores::user())
        };
        let prepared = prepare_with(&raw, &settings, false, None).unwrap();
        let radius = prepared.sharpen_radius;
        let (rgb, dual, denoised) = demosaic_prepared(&prepared, &settings).unwrap();
        let d = core_develop::finish(prepared, rgb, dual, denoised, &settings).unwrap();
        let mut want = d.image;
        defringe(&mut want, &edit.lens.defringe().unwrap());
        dehaze::dehaze(&mut want, &edit.detail.dehaze_options().unwrap());
        let (_, mask) = sharpen_with_mask(
            &mut want,
            None,
            &edit.sharpen.options().unwrap(),
            radius,
            d.clip_level,
        );
        assert!(picture(&walked).data == want.data, "the unguided sharpen");
        assert_eq!(walked.sharpen_mask.as_deref(), Some(&mask[..]));

        // Texture on, then the sharpen moved: from the kept point.
        edit.detail.texture = 0.8;
        let mut kept = Kept::new();
        walk_cpu(&edit, &Purpose::Viewport, &input, 0, &mut kept);
        edit.sharpen.iterations = 7;
        let resumed = walk_cpu(&edit, &Purpose::Viewport, &input, 0, &mut kept);
        assert_eq!(resumed.from, Some(Keep::PreSharpen));
        let fresh = walk_cpu(&edit, &Purpose::Viewport, &input, 0, &mut Kept::new());
        assert!(picture(&resumed).data == picture(&fresh).data);
        assert_eq!(resumed.sharpen, fresh.sharpen);
        assert!(resumed.taps.sharpen_guide.is_none(), "read and let go");
    }

    /// The dehazed guide a point holds is a picture of its own, and
    /// the kept bytes count it, once.
    #[test]
    fn the_kept_bytes_count_a_dehazed_guide() {
        let mut kept = Kept::new();
        walk_cpu(
            &edit(),
            &Purpose::Viewport,
            &Input::Raw(frame()),
            0,
            &mut kept,
        );
        let point = kept
            .points
            .iter()
            .find(|p| p.keep == Keep::PreSharpen)
            .expect("the point before the sharpen");
        let Some(SharpenGuide::Working(guide)) = &point.taps.sharpen_guide else {
            panic!("the guide is kept with the point");
        };
        let size = |i: &WorkingImage| (i.data.len() * std::mem::size_of::<f32>()) as u64;
        let mut pictures: Vec<&Arc<WorkingImage>> = Vec::new();
        for p in &kept.points {
            if let KeptBuf::Working(image) = &p.buf
                && !pictures.iter().any(|q| Arc::ptr_eq(q, image))
            {
                pictures.push(image);
            }
        }
        assert!(
            !pictures.iter().any(|q| Arc::ptr_eq(q, guide)),
            "dehazed, the guide is no point's picture"
        );
        let held: u64 = pictures.iter().map(|p| size(p)).sum();
        let masks = kept.mask_picture().map_or(0, |p| p.bytes());
        assert_eq!(kept.bytes(), held + size(guide) + masks);
    }

    /// A walk after another starts from the last point they share: a
    /// sharpen moved starts at the picture before the sharpen, a
    /// Detail move (Structure's as Clarity's) at the patched picture,
    /// a white balance at the decode; and what each makes is what a
    /// walk from nothing makes.
    #[test]
    fn a_kept_prefix_is_reused_and_a_changed_stage_past_it_is_not() {
        let input = Input::Raw(frame());
        let mut kept = Kept::new();
        let first = walk_cpu(&edit(), &Purpose::Viewport, &input, 0, &mut kept);
        assert_eq!(first.from, None);

        let again = walk_cpu(&edit(), &Purpose::Viewport, &input, 0, &mut kept);
        assert_eq!(again.from, Some(Keep::Developed));
        assert!(Arc::ptr_eq(&picture(&again), &picture(&first)));

        // An edit's change, and the point the walk after it starts at.
        type Case<'a> = (&'a dyn Fn(&mut Edit), Option<Keep>);
        let cases: [Case; 4] = [
            (&|e| e.sharpen.iterations = 5, Some(Keep::PreSharpen)),
            (&|e| e.detail.clarity = -0.2, Some(Keep::Patched)),
            (&|e| e.detail.structure = 0.6, Some(Keep::Patched)),
            (
                &|e| {
                    e.white_balance = greycard_edit::WhiteBalance::Custom {
                        temperature: 4300.0,
                        tint: 0.0,
                    }
                },
                None,
            ),
        ];
        for (change, from) in cases {
            let mut e = edit();
            change(&mut e);
            let walked = walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut kept);
            assert_eq!(walked.from, from);
            let fresh = walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut Kept::new());
            assert!(picture(&walked).data == picture(&fresh).data);
            assert!(picture(&walked).data != picture(&first).data);
        }

        // An export of the same edit takes the developed picture: the
        // list is the viewport's up to the finish, and all of it ran on
        // the CPU.
        let mut kept = Kept::new();
        let viewport = walk_cpu(&edit(), &Purpose::Viewport, &input, 0, &mut kept);
        let export = walk_cpu(
            &edit(),
            &Purpose::Export(Box::default()),
            &input,
            0,
            &mut kept,
        );
        assert_eq!(export.from, Some(Keep::Developed));
        assert!(Arc::ptr_eq(&picture(&export), &picture(&viewport)));
    }

    /// Two frames of a burst under one synced edit have the same steps,
    /// and what one kept never serves the other: the walk of B from A's
    /// points is a walk of B from nothing, to the bit, and lets A's go.
    /// The same frame read again resumes only once adopted.
    #[test]
    fn a_kept_point_never_serves_another_frame_of_the_same_steps() {
        let a = Input::Raw(frame_of(160, 120, [1.0, 1.0]));
        let b = Input::Raw(frame_of(160, 120, [1.004, 0.996]));
        let e = edit();
        let steps = |input: &Input| stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        assert!(same_picture(&steps(&a).steps, &steps(&b).steps));

        let mut kept = Kept::new();
        let first = walk_cpu(&e, &Purpose::Viewport, &a, 0, &mut kept);
        let crossed = walk_cpu(&e, &Purpose::Viewport, &b, 0, &mut kept);
        assert_eq!(crossed.from, None, "A's points are not B's");
        let fresh = walk_cpu(&e, &Purpose::Viewport, &b, 0, &mut Kept::new());
        assert!(picture(&crossed).data == picture(&fresh).data);
        assert!(picture(&crossed).data != picture(&first).data);
        // B's own points now, and B resumes from them.
        let again = walk_cpu(&e, &Purpose::Viewport, &b, 0, &mut kept);
        assert_eq!(again.from, Some(Keep::Developed));

        // A read again is another frame in memory until adopted.
        let Input::Raw(frame) = &a else {
            unreachable!()
        };
        let mut kept = Kept::new();
        walk_cpu(&e, &Purpose::Viewport, &a, 0, &mut kept);
        let reread = Input::Raw(Arc::new((**frame).clone()));
        let mut unadopted = kept.clone();
        let walked = walk_cpu(&e, &Purpose::Viewport, &reread, 0, &mut unadopted);
        assert_eq!(walked.from, None);
        kept.adopt(&reread);
        let walked = walk_cpu(&e, &Purpose::Viewport, &reread, 0, &mut kept);
        assert_eq!(walked.from, Some(Keep::Developed));
        assert!(picture(&walked).data == picture(&first).data);

        // A picture's points are bound to its image in the same way.
        let picture_of = |input: &Input| Input::Picture {
            image: picture(&walk_cpu(
                &e,
                &Purpose::Viewport,
                input,
                0,
                &mut Kept::new(),
            )),
            meta: Arc::new(Picture {
                image: WorkingImage::new(0, 0),
                make: String::new(),
                model: String::new(),
                shot: Default::default(),
                metadata: Default::default(),
                space: "sRGB".into(),
                bits: 16,
                white: greycard_core::illuminant::D65,
            }),
        };
        let (pa, pb) = (picture_of(&a), picture_of(&b));
        let plain = Edit::default();
        let mut kept = Kept::new();
        walk_cpu(&plain, &Purpose::Viewport, &pa, 0, &mut kept);
        let crossed = walk_cpu(&plain, &Purpose::Viewport, &pb, 0, &mut kept);
        assert_eq!(crossed.from, None);
        let fresh = walk_cpu(&plain, &Purpose::Viewport, &pb, 0, &mut Kept::new());
        assert!(picture(&crossed).data == picture(&fresh).data);
    }

    /// [`a_kept_point_never_serves_another_frame_of_the_same_steps`] on
    /// a device: B's walk from A's points, some of them on the device,
    /// is B's walk from nothing there.
    #[test]
    fn a_device_s_kept_point_never_serves_another_frame() {
        let Some(mut gpu) = device() else {
            return;
        };
        let a = Input::Raw(frame_of(160, 120, [1.0, 1.0]));
        let b = Input::Raw(frame_of(160, 120, [1.004, 0.996]));
        let mut e = edit();
        e.lens.defringe = false;
        let purpose = Purpose::Export(Box::default());
        let go = |input: &Input, kept: &mut Kept, gpu: &mut Option<greycard_gpu::Context>| {
            let steps = stages::stages(&e, &purpose, &input.facts(0), None);
            let plan = plan(&steps, &purpose, gpu.is_some());
            walk(&steps, &plan, input, kept, &mut NoModels, gpu, &NoHold).unwrap()
        };
        let mut kept = Kept::new();
        go(&a, &mut kept, &mut gpu);
        assert!(
            go(&a, &mut kept.clone(), &mut gpu).from.is_some(),
            "A resumes"
        );
        let crossed = go(&b, &mut kept, &mut gpu);
        assert_eq!(crossed.from, None);
        let fresh = go(&b, &mut Kept::new(), &mut gpu);
        assert!(picture(&crossed).data == picture(&fresh).data);
    }

    /// A plan all on the CPU never starts from a point the device
    /// touched, however much of its list it shares; a plan that puts
    /// the same step on the device does.
    #[test]
    fn the_all_cpu_plan_never_matches_a_kept_buffer_the_device_touched() {
        let input = Input::Raw(frame());
        let edit = edit();
        let mut kept = Kept::new();
        let first = walk_cpu(&edit, &Purpose::Viewport, &input, 0, &mut kept);
        let steps = stages::stages(&edit, &Purpose::Viewport, &input.facts(0), None);
        let ca = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Ca(_))))
            .unwrap();
        // As the viewport's CA would have left them, on the device.
        for p in &mut kept.points {
            p.places[ca] = Place::Gpu;
        }
        let cpu = plan(&steps, &Purpose::Viewport, false);
        let device = plan(&steps, &Purpose::Viewport, true);
        assert_eq!(device[ca], Place::Gpu);
        assert!(!kept.serves(&steps, &cpu, Keep::Base));
        assert!(kept.serves(&steps, &device, Keep::Base));
        let export = stages::stages(
            &edit,
            &Purpose::Export(Box::default()),
            &input.facts(0),
            None,
        );
        // An export with no device (`--cpu`) is all the CPU's, and takes
        // none of it; one lent a device takes the base.
        let lent = plan(&export, &Purpose::Export(Box::default()), true);
        assert!(kept.serves(&export, &lent, Keep::Base));
        let export_plan = plan(&export, &Purpose::Export(Box::default()), false);
        assert!(export_plan.iter().all(|p| *p == Place::Cpu));
        assert!(!kept.serves(&export, &export_plan, Keep::Base));
        let walked = walk(
            &export,
            &export_plan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut None,
            &NoHold,
        )
        .unwrap();
        assert_eq!(walked.from, None);
        assert!(picture(&walked).data == picture(&first).data);
    }

    /// A turn of the frame with nothing after it that minds which way
    /// up the picture is permutes the kept base rather than develop it
    /// again, and the picture is the one a develop at that turn makes,
    /// to the bit. With a defringe on, it develops again.
    #[test]
    fn a_turn_permutes_the_kept_base() {
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        let mut kept = Kept::new();
        walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut kept);
        let turned = walk_cpu(&e, &Purpose::Viewport, &input, 1, &mut kept);
        assert_eq!(turned.from, Some(Keep::Base));
        let fresh = walk_cpu(&e, &Purpose::Viewport, &input, 1, &mut Kept::new());
        let (a, b) = (picture(&turned), picture(&fresh));
        assert_eq!((a.width, a.height), (120, 160));
        assert!(a.data == b.data);
        assert_eq!(turned.meta.full, fresh.meta.full);

        let mut kept = Kept::new();
        walk_cpu(&edit(), &Purpose::Viewport, &input, 0, &mut kept);
        let turned = walk_cpu(&edit(), &Purpose::Viewport, &input, 1, &mut kept);
        assert_eq!(turned.from, None);
    }

    /// A DNG's warp is walked on camera RGB as core's develop runs it,
    /// to the bit, and moves the picture; the reduced walk warps its
    /// binned picture as well.
    #[test]
    fn a_files_warp_is_walked_as_cores_develop_runs_it() {
        let mut frame = (*frame_of(96, 64, [1.0, 1.0])).clone();
        let mut lens = greycard_core::opcodes::WarpPlane::identity();
        (lens.radial[0], lens.radial[2]) = (0.97, 0.06);
        frame.dng.post = vec![greycard_core::opcodes::PostOp::Warp(
            greycard_core::opcodes::Warp {
                planes: vec![lens],
                center_x: 0.48,
                center_y: 0.53,
                reciprocal: false,
            },
        )];
        let warped = Arc::new(frame.clone());
        frame.dng.post.clear();
        let plain = Arc::new(frame);
        let mut edit = Edit::default();
        edit.sharpen.enabled = false;
        let steps = stages::stages(
            &edit,
            &Purpose::Viewport,
            &Input::Raw(warped.clone()).facts(0),
            None,
        );
        assert_eq!(
            steps.ops().map(Stage::name).collect::<Vec<_>>(),
            [
                "prepare",
                "CA",
                "demosaic",
                "the file's warp",
                "move into the working space",
                "finish"
            ]
        );
        let walked = walk_cpu(
            &edit,
            &Purpose::Viewport,
            &Input::Raw(warped.clone()),
            0,
            &mut Kept::new(),
        );
        let Some(Stage::Prepare(prepare)) = steps.ops().next() else {
            unreachable!("a raw's list starts at its prepare")
        };
        let ca = steps.ops().find_map(|s| match s {
            Stage::Ca(o) => Some(*o),
            _ => None,
        });
        // Core's develop runs the CA inside its prepare.
        let settings = DevelopSettings {
            chromatic_aberration: ca,
            ..prepare.settings.clone()
        };
        let want = core_develop::develop(&warped, &settings).unwrap().image;
        let got = picture(&walked);
        assert!(got.data == want.data, "the walk is core's develop");
        let unwarped = walk_cpu(
            &edit,
            &Purpose::Viewport,
            &Input::Raw(plain),
            0,
            &mut Kept::new(),
        );
        assert!(
            picture(&unwarped).data != got.data,
            "the warp moved nothing"
        );

        let reduced = walk_cpu(
            &edit,
            &Purpose::Reduced,
            &Input::Raw(warped),
            0,
            &mut Kept::new(),
        );
        assert!(picture(&reduced).data.iter().all(|v| v.is_finite()));
    }

    /// A DNG's `OpcodeList3` gain map, before its warp as the file
    /// lists them, is walked as core's develop runs it, to the bit, and
    /// moves the picture; the reduced walk takes it on its binned
    /// picture as well.
    #[test]
    fn a_files_gain_map_is_walked_as_cores_develop_runs_it() {
        use greycard_core::opcodes::{GainMap, PostOp, Warp, WarpPlane};
        let (w, h) = (96, 64);
        let mut frame = (*frame_of(w, h, [1.0, 1.0])).clone();
        let mut lens = WarpPlane::identity();
        (lens.radial[0], lens.radial[2]) = (0.97, 0.06);
        let warp = PostOp::Warp(Warp {
            planes: vec![lens],
            center_x: 0.48,
            center_y: 0.53,
            reciprocal: false,
        });
        // Brighter toward the corners, and each color by its own.
        let gains = (0..3)
            .flat_map(|v| (0..3).map(move |x| (v, x)))
            .flat_map(|(v, x)| {
                let edge = u8::from(v != 1) + u8::from(x != 1);
                [1.0, 1.1, 1.2].map(|c| c + 0.3 * f32::from(edge))
            })
            .collect();
        let map = GainMap {
            top: 0,
            left: 0,
            bottom: h as u32,
            right: w as u32,
            plane: 0,
            planes: 3,
            row_pitch: 1,
            col_pitch: 1,
            points_v: 3,
            points_h: 3,
            spacing_v: 0.5,
            spacing_h: 0.5,
            origin_v: 0.0,
            origin_h: 0.0,
            map_planes: 3,
            gains,
        };
        frame.dng.post = vec![PostOp::GainMap(map), warp.clone()];
        let shaded = Arc::new(frame.clone());
        frame.dng.post = vec![warp];
        let unshaded = Arc::new(frame);
        let mut edit = Edit::default();
        edit.sharpen.enabled = false;
        let steps = stages::stages(
            &edit,
            &Purpose::Viewport,
            &Input::Raw(shaded.clone()).facts(0),
            None,
        );
        assert!(
            steps.ops().any(|s| s.name() == "the file's warp"),
            "the map is in the file's step"
        );
        let walked = walk_cpu(
            &edit,
            &Purpose::Viewport,
            &Input::Raw(shaded.clone()),
            0,
            &mut Kept::new(),
        );
        let Some(Stage::Prepare(prepare)) = steps.ops().next() else {
            unreachable!("a raw's list starts at its prepare")
        };
        let ca = steps.ops().find_map(|s| match s {
            Stage::Ca(o) => Some(*o),
            _ => None,
        });
        let settings = DevelopSettings {
            chromatic_aberration: ca,
            ..prepare.settings.clone()
        };
        let want = core_develop::develop(&shaded, &settings).unwrap().image;
        let got = picture(&walked);
        assert!(got.data == want.data, "the walk is core's develop");
        let plain = walk_cpu(
            &edit,
            &Purpose::Viewport,
            &Input::Raw(unshaded),
            0,
            &mut Kept::new(),
        );
        assert!(
            picture(&plain).data != got.data,
            "the gain map moved nothing"
        );

        let reduced = walk_cpu(
            &edit,
            &Purpose::Reduced,
            &Input::Raw(shaded),
            0,
            &mut Kept::new(),
        );
        assert!(picture(&reduced).data.iter().all(|v| v.is_finite()));
    }

    /// Vignetting Off leaves a DNG's own shading as shot: its gain
    /// maps, in either list, are walked out and its warp kept, so the
    /// picture is the same file's with no map, full and reduced; and a
    /// base the maps went into is not taken for it, nor its for Auto.
    #[test]
    fn vignetting_off_walks_the_file_without_its_gain_maps() {
        use greycard_core::opcodes::{GainMap, MosaicOp, PostOp, Warp, WarpPlane};
        let (w, h) = (96, 64);
        let mut frame = (*frame_of(w, h, [1.0, 1.0])).clone();
        let mut lens = WarpPlane::identity();
        (lens.radial[0], lens.radial[2]) = (0.97, 0.06);
        let warp = PostOp::Warp(Warp {
            planes: vec![lens],
            center_x: 0.48,
            center_y: 0.53,
            reciprocal: false,
        });
        frame.dng.post = vec![warp.clone()];
        let unshaded = Input::Raw(Arc::new(frame.clone()));
        // Brighter toward the corners, on every plane.
        let map = |planes: u32| GainMap {
            top: 0,
            left: 0,
            bottom: h as u32,
            right: w as u32,
            plane: 0,
            planes,
            row_pitch: 1,
            col_pitch: 1,
            points_v: 3,
            points_h: 3,
            spacing_v: 0.5,
            spacing_h: 0.5,
            origin_v: 0.0,
            origin_h: 0.0,
            map_planes: 1,
            gains: (0..9)
                .map(|i| 1.0 + 0.2 * f32::from(u8::from(i / 3 != 1) + u8::from(i % 3 != 1)))
                .collect(),
        };
        frame.dng.mosaic = vec![MosaicOp::GainMap(map(1))];
        frame.dng.post = vec![PostOp::GainMap(map(3)), warp];
        let shaded = Input::Raw(Arc::new(frame));
        let mut auto = Edit::default();
        auto.sharpen.enabled = false;
        let mut off = auto.clone();
        off.lens.vignetting = false;

        let steps = stages::stages(&off, &Purpose::Viewport, &shaded.facts(0), None);
        let Some(Stage::Warp(warp)) = steps.ops().find(|s| s.name() == "the file's warp") else {
            panic!("the warp stays")
        };
        assert!(warp.ops.iter().all(|op| matches!(op, PostOp::Warp(_))));
        let Some(Stage::Prepare(prepare)) = steps.ops().next() else {
            unreachable!("a raw's list starts at its prepare")
        };
        assert!(!prepare.settings.file_shading);

        for purpose in [Purpose::Viewport, Purpose::Reduced] {
            let mut kept = Kept::new();
            let shaded_auto = walk_cpu(&auto, &purpose, &shaded, 0, &mut kept);
            let shaded_off = walk_cpu(&off, &purpose, &shaded, 0, &mut kept);
            let plain_off = walk_cpu(&off, &purpose, &unshaded, 0, &mut Kept::new());
            let plain_auto = walk_cpu(&auto, &purpose, &unshaded, 0, &mut Kept::new());
            assert!(
                picture(&shaded_off).data == picture(&plain_off).data,
                "{purpose:?}: Off is the file without its maps"
            );
            assert!(
                picture(&plain_off).data == picture(&plain_auto).data,
                "{purpose:?}: nothing to leave on a file with no map"
            );
            assert!(
                picture(&shaded_auto).data != picture(&shaded_off).data,
                "{purpose:?}: the maps act under Auto"
            );
            let again = walk_cpu(&auto, &purpose, &shaded, 0, &mut kept);
            assert!(
                picture(&again).data == picture(&shaded_auto).data,
                "{purpose:?}: Auto again is Auto's picture"
            );
        }
    }

    /// The give-way is asked before each stage, and a walk told to
    /// stop says before which.
    #[test]
    fn a_walk_gives_way_between_its_stages() {
        struct Before(&'static str, Cell<usize>);
        impl Hold for Before {
            fn give_way(&self, next: &Stage) -> bool {
                self.1.set(self.1.get() + 1);
                next.name() == self.0
            }
        }
        let input = Input::Raw(frame());
        let steps = stages::stages(&edit(), &Purpose::Prefetch, &input.facts(0), None);
        let plan = plan(&steps, &Purpose::Prefetch, false);
        let hold = Before("demosaic", Cell::new(0));
        let mut kept = Kept::new();
        let stopped = walk(
            &steps,
            &plan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut None,
            &hold,
        );
        assert!(matches!(stopped, Err(Stopped::GaveWay("demosaic"))));
        assert_eq!(
            hold.1.get(),
            3,
            "asked before the prepare, the CA, and the demosaic"
        );
        assert!(!kept.holds(Keep::Base));
        let walked = walk(
            &steps,
            &plan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut None,
            &NoHold,
        )
        .unwrap();
        assert_eq!(walked.from, None);
        assert!(kept.holds(Keep::Base));
    }

    /// A learned tier whose model is not to be had stands the engine's
    /// own path in, and says why.
    #[test]
    fn a_missing_learned_model_stands_the_engine_in() {
        let input = Input::Raw(frame());
        let mut learned = edit();
        learned.noise.learned = greycard_edit::Learned::Fast;
        let walked = walk_cpu(&learned, &Purpose::Viewport, &input, 0, &mut Kept::new());
        assert!(matches!(walked.meta.stood_in, Some(NoLearned::Missing(_))));
        let mut plain = learned.clone();
        plain.noise.learned = greycard_edit::Learned::Off;
        plain.noise.profiled = false;
        let engine = walk_cpu(&plain, &Purpose::Viewport, &input, 0, &mut Kept::new());
        assert!(picture(&walked).data == picture(&engine).data);
    }

    /// The reduced develop is the same walk under its purpose: the
    /// mosaic binned, the defringe's radius over the bin, no sharpen.
    #[test]
    fn the_reduced_walk_bins_and_leaves_the_sharpen_out() {
        let raw = frame();
        let input = Input::Raw(raw.clone());
        // Small enough that no bin is taken; a bin of two by hand.
        let walked = walk_cpu(&edit(), &Purpose::Reduced, &input, 0, &mut Kept::new());
        assert_eq!(walked.meta.bin, 1);
        assert!(walked.sharpen.is_none());
        assert!(walked.sharpen_mask.is_none());

        let mut steps = stages::stages(&edit(), &Purpose::Reduced, &input.facts(0), None);
        for s in &mut steps.steps {
            if let Step::Op(stage @ Stage::Demosaic(..)) = s {
                *stage = Stage::Bin(2);
            }
        }
        let plan = plan(&steps, &Purpose::Reduced, false);
        let binned = walk(
            &steps,
            &plan,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut None,
            &NoHold,
        )
        .unwrap();
        let got = picture(&binned);
        assert_eq!((got.width, got.height), (80, 60));
        assert_eq!(binned.meta.full, (160, 120));
        assert_eq!(binned.meta.bin, 2);
    }

    /// On a device, the viewport's walk runs the CA, the Detail
    /// section, and the sharpen there and ends at the viewport's
    /// texture; a sharpen moved starts from the picture before it, kept
    /// on the device; and an export after it with no device (`--cpu`)
    /// takes none of it and makes the reference's picture. Skipped where no
    /// adapter is, unless GREYCARD_REQUIRE_GPU says one must be.
    #[test]
    fn on_a_device_the_viewport_s_run_ends_at_its_texture() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        let mut kept = Kept::new();
        let go = |e: &Edit,
                  purpose: &Purpose,
                  kept: &mut Kept,
                  gpu: &mut Option<greycard_gpu::Context>| {
            let steps = stages::stages(e, purpose, &input.facts(0), None);
            let plan = plan(&steps, purpose, gpu.is_some());
            walk(&steps, &plan, &input, kept, &mut NoModels, gpu, &NoHold).unwrap()
        };
        let first = go(&e, &Purpose::Viewport, &mut kept, &mut gpu);
        assert!(matches!(first.buf, Buf::Texture(_)));
        assert!(first.places.contains(&Place::Gpu));
        assert!(first.sharpen.is_some() && first.sharpen_mask.is_none());

        e.sharpen.iterations = 5;
        let sharper = go(&e, &Purpose::Viewport, &mut kept, &mut gpu);
        assert_eq!(sharper.from, Some(Keep::PreSharpen));
        assert!(matches!(sharper.buf, Buf::Texture(_)));

        let export = go(&e, &Purpose::Export(Box::default()), &mut kept, &mut None);
        assert_eq!(export.from, None);
        assert!(export.places.iter().all(|p| *p == Place::Cpu));
        let reference = go(
            &e,
            &Purpose::Export(Box::default()),
            &mut Kept::new(),
            &mut None,
        );
        assert!(picture(&export).data == picture(&reference).data);
    }

    /// The profiled denoise runs on a device that runs the demosaic: the
    /// walk with it there is the walk with only it on the CPU, to the
    /// denoise's rounding, and its step is marked as run there.
    #[test]
    fn the_profiled_denoise_runs_on_the_device() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(640, 480, [1.0, 1.0]));
        let mut e = edit();
        e.lens.defringe = false;
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Denoise(_))))
            .expect("the edit denoises");
        let on_device = plan(&steps, &purpose, true);
        assert_eq!(on_device[at], Place::Gpu);
        let mut on_cpu = on_device.clone();
        on_cpu[at] = Place::Cpu;
        let mut go = |places: &[Place]| {
            walk(
                &steps,
                places,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .expect("walks")
        };
        let device = go(&on_device);
        let cpu = go(&on_cpu);
        assert_eq!(device.places[at], Place::Gpu);
        assert_eq!(cpu.places[at], Place::Cpu);
        let (device, cpu) = (picture(&device), picture(&cpu));
        let worst = cpu
            .data
            .iter()
            .zip(&device.data)
            .map(|(a, b)| (a - b).abs() / a.abs().max(1e-2))
            .fold(0f32, f32::max);
        println!("the walk's denoise on the device against the CPU: {worst:.3e} relative at worst");
        assert!(worst <= 1e-4, "{worst:.3e}");
    }

    /// A picture's denoise is the reference's on the decoded picture; on
    /// a device it is that within the denoise's rounding; and where the
    /// card fails, the CPU's to the bit, the picture not lost.
    #[test]
    fn a_pictures_denoise_is_the_references() {
        let (w, h) = (320, 240);
        let mut image = WorkingImage::new(w, h);
        let mut seed = 1u32;
        for (i, px) in image.data.chunks_mut(3).enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 16) as f32 / 65536.0 - 0.5;
            px.fill(0.1 + 0.4 * (i % w) as f32 / w as f32 + 0.04 * noise);
        }
        // A color outside the working space.
        image.data[(100 * w + 100) * 3] = -0.05;
        let Input::Picture { meta, .. } = grey_picture(greycard_core::illuminant::D65) else {
            unreachable!()
        };
        let input = Input::Picture {
            image: Arc::new(image.clone()),
            meta,
        };
        let mut edit = Edit::for_picture();
        edit.noise.profiled = true;
        let steps = stages::stages(&edit, &Purpose::Prefetch, &input.facts(0), None);
        let Step::Op(Stage::Denoise(options)) = &steps.steps[0] else {
            panic!("the denoise is first: {steps:?}")
        };
        let mut want = image.data.clone();
        denoise::denoise_rendered(&mut want, w, h, options).unwrap();
        assert_ne!(want, image.data, "the denoise did something");
        let go = |gpu: &mut Option<greycard_gpu::Context>| {
            let plan = plan(&steps, &Purpose::Prefetch, gpu.is_some());
            let mut kept = Kept::new();
            walk(
                &steps,
                &plan,
                &input,
                &mut kept,
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("walks")
        };
        assert!(picture(&go(&mut None)).data == want);

        let Some(mut gpu) = device() else {
            return;
        };
        let walked = go(&mut gpu);
        assert_eq!(walked.places[0], Place::Gpu);
        let worst = want
            .iter()
            .zip(&picture(&walked).data)
            .map(|(a, b)| (a - b).abs() / a.abs().max(1e-2))
            .fold(0f32, f32::max);
        assert!(worst <= 1e-4, "{worst:.3e}");
        gpu.as_ref().unwrap().fail_next_denoise();
        let walked = go(&mut gpu);
        assert_eq!(walked.places[0], Place::Cpu);
        assert!(picture(&walked).data == want);
    }

    /// A denoise the card fails for its working set (out of memory,
    /// here as a test asks) is the CPU's for the frame: the walk goes
    /// on with the device kept and the stages after it still there, and
    /// its picture is the walk's with only the denoise on the CPU.
    #[test]
    fn a_denoise_the_card_fails_is_the_cpu_s_and_keeps_the_device() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(640, 480, [1.0, 1.0]));
        let mut e = edit();
        e.lens.defringe = false;
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Denoise(_))))
            .expect("the edit denoises");
        let on_device = plan(&steps, &purpose, true);
        assert_eq!(on_device[at], Place::Gpu);
        let later = (at + 1..steps.steps.len())
            .find(|&i| on_device[i] == Place::Gpu)
            .expect("a stage after the denoise on the device");
        let mut on_cpu = on_device.clone();
        on_cpu[at] = Place::Cpu;
        let go = |places: &[Place], gpu: &mut Option<greycard_gpu::Context>| {
            walk(
                &steps,
                places,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("the develop goes on")
        };
        gpu.as_ref().unwrap().fail_next_denoise();
        let failed = go(&on_device, &mut gpu);
        assert!(gpu.is_some(), "the device is kept");
        assert_eq!(failed.places[at], Place::Cpu);
        assert_eq!(failed.places[later], Place::Gpu, "the rest stays there");
        let cpu = go(&on_cpu, &mut gpu);
        assert!(picture(&failed).data == picture(&cpu).data);
    }

    /// A count of the errors that reach the device's uncaptured
    /// handler, whose default panics.
    fn uncaptured(ctx: &greycard_gpu::Context) -> Arc<std::sync::atomic::AtomicUsize> {
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = count.clone();
        ctx.device().on_uncaptured_error(Arc::new(move |e| {
            eprintln!("uncaptured: {e}");
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        count
    }

    /// A card out of memory short of losing the device (issue 195): the
    /// walk the viewport waits on lets go of what the card keeps and
    /// tries once more, then finishes on the CPU with the reference's
    /// picture, the device kept. The same size again does not ask the
    /// card, and a smaller frame is the card's.
    #[test]
    fn a_card_out_of_memory_steps_down_to_the_cpu_and_keeps_the_device() {
        let Some(mut gpu) = device() else {
            return;
        };
        let count = uncaptured(gpu.as_ref().unwrap());
        let (w, h) = (640, 480);
        let large = Input::Raw(frame_of(w, h, [1.0, 1.0]));
        let e = edit();
        let purpose = Purpose::Export(Box::default());
        let go = |input: &Input, gpu: &mut Option<greycard_gpu::Context>| {
            let steps = stages::stages(&e, &purpose, &input.facts(0), None);
            let plan = plan(&steps, &purpose, gpu.is_some());
            assert_eq!(plan.contains(&Place::Gpu), gpu.is_some());
            walk(
                &steps,
                &plan,
                input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("the develop goes on")
        };
        let reference = go(&large, &mut None);
        gpu.as_ref().unwrap().fail_memory_from(Some((w * h) as u64));
        // The shortage's while is wall clock: held, so a slow develop
        // between the asks does not outlast it.
        gpu.as_ref().unwrap().hold_shortage();

        let short = go(&large, &mut gpu);
        assert!(gpu.is_some(), "the device is kept");
        assert!(short.places.iter().all(|p| *p == Place::Cpu));
        assert!(picture(&short).data == picture(&reference).data);
        let ctx = gpu.as_ref().unwrap();
        assert_eq!(ctx.memory_failures(), 2, "the card is tried once more");
        assert!(!ctx.is_lost());

        let again = go(&large, &mut gpu);
        assert!(picture(&again).data == picture(&reference).data);
        let ctx = gpu.as_ref().unwrap();
        assert_eq!(
            ctx.memory_failures(),
            2,
            "the same size does not ask the card"
        );

        let small = go(&Input::Raw(frame_of(w / 2, h / 2, [1.0, 1.0])), &mut gpu);
        assert!(
            small.places.contains(&Place::Gpu),
            "a smaller frame is the card's"
        );
        assert_eq!(gpu.as_ref().unwrap().memory_failures(), 2);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// The viewport's walk, which ends at the shader's texture, steps
    /// down the same way: the texture itself is made in a scope.
    #[test]
    fn the_viewport_s_walk_out_of_memory_finishes_on_the_cpu() {
        let Some(mut gpu) = device() else {
            return;
        };
        let count = uncaptured(gpu.as_ref().unwrap());
        let input = Input::Raw(frame_of(640, 480, [1.0, 1.0]));
        let mut e = edit();
        e.lens.defringe = false;
        let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        let on_device = plan(&steps, &Purpose::Viewport, true);
        let mut kept = Kept::new();
        gpu.as_ref().unwrap().fail_memory_from(Some(640 * 480));
        let walked = walk(
            &steps,
            &on_device,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the develop goes on");
        assert!(gpu.is_some(), "the device is kept");
        // The finish is the shader's still; every op before it the CPU's.
        let ops = steps.steps.iter().zip(&walked.places);
        for (step, place) in ops.filter(|(s, _)| !matches!(s, Step::Op(Stage::Finish(_)))) {
            assert_eq!(*place, Place::Cpu, "{step:?}");
        }
        assert!(matches!(walked.buf, Buf::Working(_)));
        assert_eq!(gpu.as_ref().unwrap().memory_failures(), 2);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// A base whose denoise alone ran on the device ran there, as one
    /// whose CA, demosaic, or lens did; one whose only stage there was
    /// past the base, or none, did not.
    #[test]
    fn a_base_with_the_denoise_on_the_device_says_so() {
        let input = Input::Raw(frame_of(64, 48, [1.0, 1.0]));
        let mut e = edit();
        e.lens.defringe = false;
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let on_device = plan(&steps, &purpose, true);
        let at = |find: &dyn Fn(&Stage) -> bool| {
            steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(stage) if find(stage)))
                .expect("the stage")
        };
        let denoise = at(&|s| matches!(s, Stage::Denoise(_)));
        let alone = |i: usize| {
            let mut places = vec![Place::Cpu; steps.steps.len()];
            places[i] = on_device[i];
            places
        };
        assert!(base_on_device(&steps, &alone(denoise)));
        assert!(base_on_device(
            &steps,
            &alone(at(&|s| matches!(s, Stage::Demosaic(..))))
        ));
        let past = (denoise + 1..steps.steps.len())
            .find(|&i| {
                on_device[i] == Place::Gpu
                    && !matches!(&steps.steps[i], Step::Op(s) if s.in_memory_on_device())
            })
            .expect("a stage past the base on the device");
        assert!(!base_on_device(&steps, &alone(past)));
        assert!(!base_on_device(
            &steps,
            &vec![Place::Cpu; steps.steps.len()]
        ));
    }

    /// A denoise asks the card for its working set before it makes
    /// any of it: on a card short of it, after the kept working sets
    /// are given back and the card asked again, it is the CPU's for the
    /// frame, the device kept; with the room after the give-back, the
    /// device's.
    #[test]
    fn a_denoise_the_card_has_no_room_for_is_the_cpu_s() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(640, 480, [1.0, 1.0]));
        let mut e = edit();
        e.lens.defringe = false;
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Denoise(_))))
            .expect("the edit denoises");
        let on_device = plan(&steps, &purpose, true);
        let mut on_cpu = on_device.clone();
        on_cpu[at] = Place::Cpu;
        let go = |places: &[Place], gpu: &mut Option<greycard_gpu::Context>| {
            walk(
                &steps,
                places,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("the develop goes on")
        };
        crate::ai::set_free_by_test(Some(vec![Some(0)]));
        let short = go(&on_device, &mut gpu);
        crate::ai::set_free_by_test(Some(vec![Some(0), Some(u64::MAX)]));
        let given_back = go(&on_device, &mut gpu);
        crate::ai::set_free_by_test(None);
        assert!(gpu.is_some(), "the device is kept");
        assert_eq!(short.places[at], Place::Cpu);
        assert_eq!(given_back.places[at], Place::Gpu);
        // Short with the ops' own sets gone, the models are asked to let
        // go of theirs, and only what they free is looked at again.
        for (went, after, place) in [
            (true, u64::MAX, Place::Gpu),
            (true, 0, Place::Cpu),
            (false, u64::MAX, Place::Cpu),
        ] {
            let mut models = LetsGo { went, asked: 0 };
            crate::ai::set_free_by_test(Some(vec![Some(0), Some(0), Some(after)]));
            let walked = walk(
                &steps,
                &on_device,
                &input,
                &mut Kept::new(),
                &mut models,
                &mut gpu,
                &NoHold,
            )
            .expect("the develop goes on");
            crate::ai::set_free_by_test(None);
            assert_eq!(walked.places[at], place, "{went}, {after} free after");
            assert_eq!(models.asked, 1);
        }
        let cpu = go(&on_cpu, &mut gpu);
        assert!(picture(&short).data == picture(&cpu).data);
    }

    /// No models but what an op short of the card asks of them.
    struct LetsGo {
        went: bool,
        asked: usize,
    }

    impl Models for LetsGo {
        fn can_denoise(&mut self, m: &'static greycard_ai::Model) -> Result<(), NoLearned> {
            NoModels.can_denoise(m)
        }
        fn denoise(
            &mut self,
            m: &'static greycard_ai::Model,
            f: &RawFrame,
            p: &Prepared,
        ) -> Result<Vec<f32>, NoLearned> {
            NoModels.denoise(m, f, p)
        }
        fn let_go_for_op(&mut self, need: u64, _free: u64) -> bool {
            assert!(need > 0);
            self.asked += 1;
            self.went
        }
        fn fill(
            &mut self,
            _: &Patch,
            _: &Region,
            _: &WorkingImage,
        ) -> Option<crate::ai::FillValues> {
            None
        }
        fn could_fill_more(&mut self, _: &Retouch, _: &WorkingImage) -> bool {
            false
        }
        fn rasters(
            &mut self,
            how: Masks,
            base: &Arc<WorkingImage>,
            patched: Option<Patched<'_>>,
            meta: &Meta,
        ) -> Rasters {
            NoModels.rasters(how, base, patched, meta)
        }
    }

    /// A lens stage of several corrections makes on the device what a
    /// trip each made, to the bit: those that move pixels one after
    /// another at once, and one that moves nothing on the CPU between
    /// them. The guide the walk taps after it is of that picture. A
    /// device that fails it leaves the CPU's, the reference's to the bit.
    #[test]
    fn lens_corrections_in_a_row_are_a_trip_each_to_the_bit() {
        use greycard_core::develop::lens::{Distortion, LensCorrection, Vignetting, correct};
        let Some(mut gpu) = device() else {
            return;
        };
        let moving = |k1| LensCorrection {
            distortion: Some(Distortion::Poly3 { k1 }),
            ..Default::default()
        };
        let still = LensCorrection {
            vignetting: Some(Vignetting {
                k: [-0.45, 0.08, -0.05],
            }),
            ..Default::default()
        };
        let input = Input::Raw(frame_of(320, 240, [1.0, 1.0]));
        let purpose = Purpose::Export(Box::default());
        let mut e = edit();
        e.lens.defringe = false;
        e.lens.manual = 0.02;
        for list in [
            vec![moving(-0.05), moving(0.02)],
            vec![moving(-0.05), moving(0.02), moving(0.03)],
            vec![moving(-0.05), still, moving(0.02), moving(0.03)],
        ] {
            let mut steps = stages::stages(&e, &purpose, &input.facts(0), None);
            let at = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::Lens(_))))
                .expect("the edit corrects the lens");
            steps.steps[at] = Step::Op(Stage::Lens(list.clone()));
            // The stages before the lens and it alone, so the walk ends
            // at its picture.
            let before = Steps {
                steps: steps.steps[..at].to_vec(),
                ..steps.clone()
            };
            let with = Steps {
                steps: steps.steps[..=at].to_vec(),
                ..steps.clone()
            };
            let go = |steps: &Steps, lens: Place, gpu: &mut Option<greycard_gpu::Context>| {
                let mut plan = vec![Place::Cpu; steps.steps.len()];
                if let Some(p) = plan.get_mut(at) {
                    *p = lens;
                }
                walk(
                    steps,
                    &plan,
                    &input,
                    &mut Kept::new(),
                    &mut NoModels,
                    gpu,
                    &NoHold,
                )
                .expect("walks")
            };
            let from = picture(&go(&before, Place::Cpu, &mut gpu));
            let on_device = go(&with, Place::Gpu, &mut gpu);
            assert_eq!(on_device.places[at], Place::Gpu);
            let mut trips = (*from).clone();
            for c in &list {
                trips = if c.moves() {
                    gpu.as_ref().unwrap().correct_lens(&trips, c).unwrap().0
                } else {
                    correct(&trips, c).0
                };
            }
            assert!(*picture(&on_device) == trips, "{} corrections", list.len());

            let whole = go(&steps, Place::Gpu, &mut gpu);
            assert_eq!(whole.places[at], Place::Gpu);
            let guide = whole.taps.guide.as_ref().expect("a guide");
            assert!(
                guide.data == guide_plane(&trips).data,
                "the guide's picture"
            );

            let cpu = go(&with, Place::Cpu, &mut gpu);
            gpu.as_ref().unwrap().fail_memory_from(Some(1));
            let short = go(&with, Place::Gpu, &mut gpu);
            gpu.as_ref().unwrap().fail_memory_from(None);
            assert_eq!(short.places[at], Place::Cpu);
            assert!(picture(&short).data == picture(&cpu).data);
            // The shortage noted would hold the size back.
            gpu = device().expect("a device again");
        }
    }

    /// A demosaic the device declines falls back to the CPU's for the
    /// frame, the develop going on and the device kept: a frame too
    /// small for the device's bands, here, as a card too small for its
    /// working set would decline it.
    #[test]
    fn a_demosaic_the_device_declines_is_the_cpu_s() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(14, 12, [1.0, 1.0]));
        let mut e = Edit::default();
        e.lens.chromatic_aberration = false;
        let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        let i = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Demosaic(..))))
            .unwrap();
        let places = plan(&steps, &Purpose::Viewport, true);
        assert_eq!(places[i], Place::Gpu);
        let mut kept = Kept::new();
        let walked = walk(
            &steps,
            &places,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the develop goes on");
        assert_eq!(walked.places[i], Place::Cpu);
        assert!(gpu.is_some(), "the device is kept");
        let mut reference = Kept::new();
        walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut reference);
        assert!(
            kept.picture(Keep::Base).unwrap().data == reference.picture(Keep::Base).unwrap().data
        );
    }

    /// The viewport's walk over a read back that fails short of a lost
    /// device (issue 694): the frame finishes on the CPU with the
    /// reference's base, the context kept, and the next develop's
    /// demosaic is the device's again.
    #[test]
    fn a_failed_read_back_keeps_the_device_for_the_next_develop() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(64, 48, [1.0, 1.0]));
        let mut e = Edit::default();
        e.lens.chromatic_aberration = false;
        let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Demosaic(..))))
            .unwrap();
        let places = plan(&steps, &Purpose::Viewport, true);
        assert_eq!(places[at], Place::Gpu);
        let go = |kept: &mut Kept, gpu: &mut Option<greycard_gpu::Context>| {
            walk(&steps, &places, &input, kept, &mut NoModels, gpu, &NoHold)
                .expect("the develop goes on")
        };
        let mut reference = Kept::new();
        walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut reference);
        for _ in 0..READ_BACK_TRIES {
            gpu.as_ref().unwrap().fail_read_backs(1);
            let mut kept = Kept::new();
            let failed = go(&mut kept, &mut gpu);
            assert!(gpu.is_some(), "the device is kept");
            assert_eq!(failed.places[at], Place::Cpu);
            assert!(
                kept.picture(Keep::Base).unwrap().data
                    == reference.picture(Keep::Base).unwrap().data
            );
            // A read back that lands between failures starts the count
            // again.
            let next = go(&mut Kept::new(), &mut gpu);
            assert_eq!(
                next.places[at],
                Place::Gpu,
                "the next develop's on the card"
            );
        }
    }

    /// Read backs that keep failing, with none landed between, let the
    /// context go at the [`READ_BACK_TRIES`]th, as a lost device does.
    #[test]
    fn read_backs_failing_running_let_the_device_go() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(64, 48, [1.0, 1.0]));
        let mut e = Edit::default();
        e.lens.chromatic_aberration = false;
        let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        let places = plan(&steps, &Purpose::Viewport, true);
        gpu.as_ref().unwrap().fail_read_backs(u32::MAX);
        for tried in 1..=READ_BACK_TRIES {
            walk(
                &steps,
                &places,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .expect("the develop goes on");
            assert_eq!(gpu.is_some(), tried < READ_BACK_TRIES, "after {tried}");
        }
    }

    /// A device that declines a headroom frame's CA (a side past what
    /// it takes with the CA's border: 16376 + 16 is over the 16384 any
    /// device is asked for) leaves the reference to the CPU's run: the
    /// walk's fit is the one measured without the headroom, not the
    /// one on the samples.
    #[test]
    fn a_declined_device_ca_keeps_the_reference() {
        let Some(mut gpu) = device() else {
            return;
        };
        // The disk past the old flag on a frame this narrow: the white
        // lower, so the disk's top reaches it.
        let mut raw = (*headroom_frame_of(16376, 256)).clone();
        raw.levels.white = LevelPattern::uniform(2900.0, 1);
        let raw = Arc::new(raw);
        let settings = Edit::default().settings(&greycard_edit_io::Stores::user());
        let with = core_develop::prepare(&raw, &settings, false)
            .unwrap()
            .chromatic_aberration
            .unwrap();
        let mut bare = core_develop::prepare_before_ca(&raw, &settings, false).unwrap();
        assert!(bare.ca_reference.is_some());
        bare.ca_reference = None;
        let without = core_develop::correct_prepared_ca(
            &mut bare,
            settings.chromatic_aberration.as_ref().unwrap(),
        )
        .unwrap();
        assert_ne!(with, without, "the reference moves the fit here");
        let input = Input::Raw(raw);
        let e = Edit::default();
        let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        let i = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Ca(_))))
            .unwrap();
        let places = plan(&steps, &Purpose::Viewport, true);
        assert_eq!(places[i], Place::Gpu);
        let walked = walk(
            &steps,
            &places,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the develop goes on");
        assert_eq!(walked.places[i], Place::Cpu, "the device declined");
        assert_eq!(walked.ca, Some(with));
    }

    /// A device keeps the CA of a frame whose headroom rebuilt
    /// something, measured on the mosaic it makes without it: the
    /// tiles that vote and the polynomial's order are the CPU's.
    #[test]
    fn a_device_keeps_a_headroom_frames_ca() {
        let Some(mut gpu) = device() else {
            return;
        };
        for raw in [headroom_frame(), frame_of(640, 480, [1.004, 0.996])] {
            let settings = Edit::default().settings(&greycard_edit_io::Stores::user());
            let cpu = core_develop::prepare(&raw, &settings, false)
                .unwrap()
                .chromatic_aberration
                .unwrap();
            let input = Input::Raw(raw);
            let e = Edit::default();
            let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
            let i = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::Ca(_))))
                .unwrap();
            let places = plan(&steps, &Purpose::Viewport, true);
            assert_eq!(places[i], Place::Gpu);
            let walked = walk(
                &steps,
                &places,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .expect("the develop goes on");
            assert_eq!(walked.places[i], Place::Gpu);
            let ca = walked.ca.unwrap();
            assert!(ca.corrected);
            assert_eq!((ca.blocks, ca.order), (cpu.blocks, cpu.order));
            assert!(gpu.is_some(), "the device is kept");
        }
    }

    /// The viewport, the prefetch, and the export make the same
    /// demosaic on a device: the prefetch's base is the viewport's to
    /// the bit, and the viewport's points serve the prefetch's list and
    /// the export's, whose picture is the one an export from nothing on
    /// the device makes; the export with no device takes none of them.
    #[test]
    fn the_viewport_and_the_prefetch_make_the_same_demosaic_on_a_device() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        let go = |purpose: &Purpose, kept: &mut Kept, gpu: &mut Option<greycard_gpu::Context>| {
            let steps = stages::stages(&e, purpose, &input.facts(0), None);
            let plan = plan(&steps, purpose, gpu.is_some());
            walk(&steps, &plan, &input, kept, &mut NoModels, gpu, &NoHold).unwrap()
        };
        let mut viewport_kept = Kept::new();
        let viewport = go(&Purpose::Viewport, &mut viewport_kept, &mut gpu);
        assert!(
            viewport
                .seconds
                .iter()
                .any(|t| t.name == "demosaic" && t.on == On::Gpu),
            "{:?}",
            viewport.seconds
        );
        assert!(viewport_kept.ran_on_device(Keep::Base, |s| matches!(s, Stage::Demosaic(..))));
        let mut prefetch_kept = Kept::new();
        go(&Purpose::Prefetch, &mut prefetch_kept, &mut gpu);
        let base = |k: &Kept| k.picture(Keep::Base).cloned().unwrap();
        assert!(
            base(&viewport_kept).data == base(&prefetch_kept).data,
            "the prefetch's base is the viewport's to the bit"
        );
        let steps = stages::stages(&e, &Purpose::Prefetch, &input.facts(0), None);
        let prefetch_plan = plan(&steps, &Purpose::Prefetch, true);
        assert!(viewport_kept.serves(&steps, &prefetch_plan, Keep::Base));
        let export = go(
            &Purpose::Export(Box::default()),
            &mut viewport_kept.clone(),
            &mut gpu,
        );
        // The viewport's picture before the sharpen, on the device,
        // serves an export whose sharpen runs there too.
        assert_eq!(
            export.from,
            Some(Keep::PreSharpen),
            "the viewport's points serve"
        );
        let sharpen = |w: &Walked| {
            let steps = stages::stages(&e, &Purpose::Export(Box::default()), &input.facts(0), None);
            let i = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::Sharpen(..))))
                .unwrap();
            w.places[i]
        };
        assert_eq!(sharpen(&export), Place::Gpu);
        let fresh = go(&Purpose::Export(Box::default()), &mut Kept::new(), &mut gpu);
        assert_eq!(fresh.from, None);
        assert!(
            picture(&export).data == picture(&fresh).data,
            "the export from the viewport's points is the export from nothing"
        );
        let cpu = go(
            &Purpose::Export(Box::default()),
            &mut viewport_kept.clone(),
            &mut None,
        );
        assert_eq!(cpu.from, None, "with no device the export makes its own");
    }

    /// [`an_export_on_a_device_runs_the_detail_and_the_sharpen_there`]
    /// on every raw in the folder `GREYCARD_SAMPLES` names: the device's
    /// run of the Detail section, the dehaze, and the sharpen against
    /// the CPU's on the same base, so the difference is theirs alone,
    /// and not the demosaic's carried through them.
    #[test]
    #[ignore = "reads the folder named by GREYCARD_SAMPLES"]
    fn the_detail_and_the_sharpen_on_a_device_on_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_SAMPLES") else {
            eprintln!("set GREYCARD_SAMPLES to a folder of raws");
            return;
        };
        let Some(mut gpu) = device() else {
            return;
        };
        let mut frames: Vec<_> = std::fs::read_dir(&dir)
            .expect("read GREYCARD_SAMPLES")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file())
            .filter(|p| greycard_core::decode::decode_path(p).is_ok())
            .collect();
        frames.sort();
        let mut e = Edit::default();
        e.detail.texture = 0.3;
        e.detail.clarity = 0.4;
        e.detail.structure = 0.2;
        e.detail.dehaze = 0.25;
        e.sharpen.iterations = 30;
        let purpose = Purpose::Export(Box::default());
        for path in &frames {
            let input = Input::Raw(Arc::new(greycard_core::decode::decode_path(path).unwrap()));
            let mut steps = stages::stages(&e, &purpose, &input.facts(0), None);
            steps.steps.retain(|s| !matches!(s, Step::Keep(_)));
            let lent = plan(&steps, &purpose, true);
            let mut cpu_plan = lent.clone();
            for (s, p) in steps.steps.iter().zip(&mut cpu_plan) {
                if matches!(
                    s,
                    Step::Op(Stage::LocalContrast(_) | Stage::Dehaze(_) | Stage::Sharpen(..))
                ) {
                    *p = Place::Cpu;
                }
            }
            let mut go = |plan: &[Place]| {
                let w = walk(
                    &steps,
                    plan,
                    &input,
                    &mut Kept::new(),
                    &mut NoModels,
                    &mut gpu,
                    &NoHold,
                )
                .unwrap();
                picture(&w)
            };
            let (device, cpu) = (go(&lent), go(&cpu_plan));
            let mut worst = 0f32;
            let mut past = 0usize;
            for (a, b) in cpu.data.iter().zip(&device.data) {
                let r = (a - b).abs() / a.abs().max(1e-2);
                worst = worst.max(r);
                past += usize::from(r > 1e-4);
            }
            println!(
                "{}: {worst:.3e} relative at worst, {past} of {} past 1e-4",
                path.file_name().unwrap().to_string_lossy(),
                cpu.data.len()
            );
            assert!(worst <= 1e-4, "{worst:.3e}");
        }
    }

    /// An edit with the film walks as the same edit without it, then
    /// the film's print of that picture (`film::apply`) to the bit, and
    /// hands the finish a film's print. On a device the run before it
    /// is read back for it, in the viewport too, whose print is left
    /// there as its texture; a move of the film alone walks again from the
    /// developed picture kept before it. On greycard-film's made pack.
    #[test]
    fn the_film_walks_as_its_stage_on_the_developed_picture() {
        let pack = crate::film::use_made_pack();
        let input = Input::Raw(frame());
        let mut plain = edit();
        plain.lens.defringe = false;
        let mut on = plain.clone();
        on.film.enabled = true;
        on.film.negative = crate::film::default_negative(&pack).unwrap();
        on.film.paper = crate::film::default_paper(&pack, &on.film.negative).unwrap();
        on.film.base = Some(-0.5);
        let purpose = Purpose::Export(Box::default());
        let before = walk_cpu(&plain, &purpose, &input, 0, &mut Kept::new());
        let after = walk_cpu(&on, &purpose, &input, 0, &mut Kept::new());
        let stage = stages::stages(&on, &purpose, &input.facts(0), None)
            .ops()
            .find_map(|s| match s {
                Stage::Film(f) => Some(f.clone()),
                _ => None,
            })
            .expect("the film is a step");
        let crate::film::Applied::Printed(print, read) =
            crate::film::apply((*picture(&before)).clone(), &stage, &|| false).unwrap()
        else {
            panic!("gave way unasked")
        };
        assert_eq!(picture(&after).data, print.data);
        assert_eq!(read, crate::film::tests::print_with(&pack, &stage));
        assert_ne!(read, Default::default());
        assert_eq!(after.meta.source, Source::Film(read));
        assert!(before.meta.source.is_scene());
        // The regions the finish's shifts read stay the scene's.
        let guide = before.taps.guide.clone().expect("a guide plane");
        // Placed on the print, whose own cells they are read among.
        let printed = after.taps.guide.clone().expect("a guide plane");
        // Beside them the scene printed, which Auto reads: it aims at it,
        // not at the print of it.
        let scene = BeforeFilm::of(&picture(&before), before.meta.source, stage.stock());
        assert_eq!(
            *printed,
            guide.over(&picture(&after)).with_before_film(scene)
        );
        assert!(guide.before_film.is_none(), "no film, nothing before it");
        assert_eq!((&printed.data, printed.range), (&guide.data, guide.range));
        assert_ne!(printed.cells, guide.cells);

        let Some(mut gpu) = device() else {
            return;
        };
        let viewport = stages::stages(&on, &Purpose::Viewport, &input.facts(0), None);
        let vplan = plan(&viewport, &Purpose::Viewport, true);
        let mut kept = Kept::new();
        let walked = walk(
            &viewport,
            &vplan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the viewport walks");
        assert!(matches!(walked.buf, Buf::Texture(_)));
        assert_eq!(walked.meta.source, Source::Film(read));
        let mut warmer = on.clone();
        warmer.film.exposure = 0.5;
        let again = stages::stages(&warmer, &Purpose::Viewport, &input.facts(0), None);
        let developed = again
            .steps
            .iter()
            .position(|s| matches!(s, Step::Keep(Keep::Developed)))
            .unwrap();
        let aplan = plan(&again, &Purpose::Viewport, true);
        assert!(kept.picture(Keep::Developed).is_some());
        assert!(kept.starts_past(&again, &aplan, developed - 1));
        let walked = walk(
            &again,
            &aplan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the film's move walks");
        assert_eq!(walked.from, Some(Keep::Developed));
        assert!(
            walked.taps.guide.is_some(),
            "the guide comes with the kept point"
        );
    }

    /// What stands for light goes on before the film: a mask over the
    /// whole picture at an Exposure prints as the picture's own Exposure
    /// does, on the CPU and with a device, and a move of it walks again
    /// from the developed picture. A mask over part of it changes the
    /// print there and leaves the rest, and a vignette in the scene
    /// darkens the corners the film is given.
    #[test]
    fn a_masks_light_goes_on_before_the_film() {
        use greycard_edit::mask::{Component, Shape};
        crate::film::use_made_pack();
        let input = Input::Raw(frame());
        let mut on = film_edit();
        on.film.grain = false;
        on.film.halation = false;
        let masked = |from: [f32; 2], to: [f32; 2], exposure: f32| {
            let mut e = on.clone();
            let mut look = greycard_edit::Look::default();
            look.light.exposure = exposure;
            e.adjustments.push(greycard_edit::Adjustment {
                id: 1,
                mask: greycard_edit::Mask {
                    components: vec![Component {
                        shape: Shape::Linear {
                            from,
                            to,
                            curvature: 0.0,
                        },
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                look,
                ..Default::default()
            });
            e
        };
        let whole = |exposure| masked([0.0, 8.0], [0.0, 9.0], exposure);
        let apart = |a: &WorkingImage, b: &WorkingImage| {
            let far = a.data.iter().zip(&b.data).map(|(a, b)| (a - b).abs());
            far.fold(0.0f32, f32::max)
        };
        let purpose = Purpose::Export(Box::default());
        let mut kept = Kept::new();
        let bare = picture(&walk_cpu(&on, &purpose, &input, 0, &mut kept));
        let mut darker = on.clone();
        darker.light.exposure -= 1.35;
        let darker = picture(&walk_cpu(&darker, &purpose, &input, 0, &mut Kept::new()));
        assert!(apart(&bare, &darker) > 0.05, "the Exposure prints darker");
        let walked = walk_cpu(&whole(-1.35), &purpose, &input, 0, &mut kept);
        assert_eq!(walked.from, Some(Keep::Developed));
        let d = apart(&picture(&walked), &darker);
        assert!(d < 1e-3, "a mask's Exposure is not the picture's: {d}");

        // The left third alone.
        let left = picture(&walk_cpu(
            &masked([0.3, 0.0], [0.35, 0.0], -1.35),
            &purpose,
            &input,
            0,
            &mut kept,
        ));
        assert!((left.pixel(20, 60)[1] - darker.pixel(20, 60)[1]).abs() < 1e-3);
        assert_eq!(left.pixel(140, 60), bare.pixel(140, 60));

        let mut cornered = on.clone();
        cornered.vignette.enabled = true;
        cornered.vignette.amount = -2.0;
        let shown = picture(&walk_cpu(&cornered, &purpose, &input, 0, &mut kept));
        assert!(shown.pixel(1, 1)[1] < bare.pixel(1, 1)[1]);
        let (w, h) = (bare.width, bare.height);
        assert!((shown.pixel(w / 2, h / 2)[1] - bare.pixel(w / 2, h / 2)[1]).abs() < 1e-3);

        let Some(mut gpu) = device() else {
            return;
        };
        for p in [&purpose, &Purpose::Viewport] {
            let steps = stages::stages(&whole(-1.35), p, &input.facts(0), None);
            let lent = plan(&steps, p, true);
            let walked = walk(
                &steps,
                &lent,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .expect("the walk with a device");
            let d = apart(&picture_on(&walked, &gpu), &darker);
            assert!(d < 0.02, "with a device: {d}");
        }
    }

    /// `on` with a mask over the whole picture, of `look`.
    fn with_whole_mask(on: &Edit, look: greycard_edit::Look) -> Edit {
        use greycard_edit::mask::{Component, Shape};
        let mut e = on.clone();
        e.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            mask: greycard_edit::Mask {
                components: vec![Component {
                    shape: Shape::Linear {
                        from: [0.0, 8.0],
                        to: [0.0, 9.0],
                        curvature: 0.0,
                    },
                    ..Default::default()
                }],
                ..Default::default()
            },
            look,
            ..Default::default()
        });
        e
    }

    /// Auto reads the scene from before the masks' light and the
    /// vignette, as it does with Film off: a mask's Exposure or white
    /// balance, or a vignette, changes the print and leaves what Auto
    /// reads as it was, on the CPU and with a device.
    #[test]
    fn auto_reads_the_scene_before_the_masks_light() {
        let input = Input::Raw(frame());
        let on = film_edit();
        let mut dark = greycard_edit::Look::default();
        dark.light.exposure = -1.35;
        let warm = greycard_edit::Look {
            white_balance: greycard_edit::LocalWhite::Relative {
                mired: 60.0,
                tint: 0.0,
            },
            ..Default::default()
        };
        let mut cornered = on.clone();
        cornered.vignette.enabled = true;
        cornered.vignette.amount = -2.0;
        let lit = [
            ("a mask's Exposure", with_whole_mask(&on, dark)),
            ("a warm mask", with_whole_mask(&on, warm)),
            ("a vignette", cornered),
        ];
        let read = |w: &Walked| {
            let guide = w.taps.guide.as_ref().expect("a guide plane");
            guide.before_film.clone().expect("the scene printed")
        };
        let export = Purpose::Export(Box::default());
        let bare = walk_cpu(&on, &export, &input, 0, &mut Kept::new());
        let mut off = on.clone();
        off.film.enabled = false;
        let off = walk_cpu(&off, &export, &input, 0, &mut Kept::new());
        let scene = BeforeFilm::of(&picture(&off), off.meta.source, PrintedOn::default());
        assert_eq!(read(&bare).grid(), scene.grid(), "as with Film off");
        for (what, edit) in &lit {
            assert!(edit.film_light().is_some(), "{what} is the film's");
            let walked = walk_cpu(edit, &export, &input, 0, &mut Kept::new());
            assert_ne!(picture(&walked).data, picture(&bare).data, "{what}");
            assert!(read(&walked) == read(&bare), "{what} moved what Auto reads");
        }

        let Some(mut gpu) = device() else {
            return;
        };
        for p in [&export, &Purpose::Viewport] {
            let mut go = |edit: &Edit| {
                let steps = stages::stages(edit, p, &input.facts(0), None);
                let lent = plan(&steps, p, true);
                let walked = walk(
                    &steps,
                    &lent,
                    &input,
                    &mut Kept::new(),
                    &mut NoModels,
                    &mut gpu,
                    &NoHold,
                )
                .expect("the walk with a device");
                read(&walked)
            };
            let bare = go(&on);
            for (what, edit) in &lit {
                assert!(go(edit) == bare, "{what} with a device");
            }
        }
    }

    /// Auto white balance under a film finds the white it finds with no
    /// mask, a warm mask over the picture or not.
    #[test]
    fn auto_white_balance_leaves_a_warm_mask_out() {
        let input = Input::Raw(frame());
        let on = film_edit();
        let warm = greycard_edit::Look {
            white_balance: greycard_edit::LocalWhite::Relative {
                mired: 60.0,
                tint: 0.0,
            },
            ..Default::default()
        };
        let export = Purpose::Export(Box::default());
        let found = |edit: &Edit| {
            let walked = walk_cpu(edit, &export, &input, 0, &mut Kept::new());
            let guide = walked.taps.guide.as_ref().expect("a guide plane");
            let before = guide.before_film.as_ref().expect("the scene printed");
            let (grid, across) = before.grid();
            let wb = walked.meta.white.as_ref().expect("a raw's white");
            let base = crate::worker::WhiteBase::from(wb, walked.meta.clip_level);
            // As shot, so the camera's white is the develop's.
            greycard_core::color::auto_neutral(
                grid,
                across,
                base.gains,
                base.matrix,
                base.clip,
                base.gains,
            )
        };
        let bare = found(&on);
        assert!(bare.is_some(), "enough of the picture to read");
        assert_eq!(found(&with_whole_mask(&on, warm)), bare);
    }

    /// A mask's Detail is the film's to take: over the whole picture it
    /// prints what the picture's own prints, whichever slider, in an
    /// export, in the window, and with a device, the bands waited for
    /// where they are made beside the walk. What finishes the print is
    /// handed no bands, and an amount moved walks from the developed
    /// picture.
    #[test]
    fn a_masks_detail_goes_on_before_the_film() {
        use greycard_edit::mask::{Component, Shape};
        crate::film::use_made_pack();
        let input = Input::Raw(frame());
        let mut on = film_edit();
        on.film.grain = false;
        on.film.halation = false;
        on.film.exposure = 1.5;
        on.detail = Default::default();
        // The picture's Texture is under its sharpen, a mask's over it.
        on.sharpen.enabled = false;
        let masked = |set: &dyn Fn(&mut greycard_edit::Detail)| {
            let mut e = on.clone();
            let mut look = greycard_edit::Look::default();
            set(&mut look.detail);
            e.adjustments.push(greycard_edit::Adjustment {
                id: 1,
                mask: greycard_edit::Mask {
                    components: vec![Component {
                        shape: Shape::Linear {
                            from: [0.0, 8.0],
                            to: [0.0, 9.0],
                            curvature: 0.0,
                        },
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                look,
                ..Default::default()
            });
            e
        };
        let own = |set: &dyn Fn(&mut greycard_edit::Detail)| {
            let mut e = on.clone();
            set(&mut e.detail);
            e
        };
        let apart = |a: &WorkingImage, b: &WorkingImage| {
            let far = a.data.iter().zip(&b.data).map(|(a, b)| (a - b).abs());
            far.sum::<f32>() / a.data.len() as f32
        };
        let export = Purpose::Export(Box::default());
        let mut gpu = device();
        type Set = fn(&mut greycard_edit::Detail);
        let sets: [(&str, Set); 4] = [
            ("Texture", |d| d.texture = 0.8),
            ("Clarity", |d| d.clarity = 0.8),
            ("Structure", |d| d.structure = 0.8),
            ("Dehaze", |d| d.dehaze = 0.6),
        ];
        let mut cases: Vec<(&str, Edit, Edit)> = sets
            .iter()
            .map(|(name, set)| (*name, masked(set), own(set)))
            .collect();
        let mut sharp = on.clone();
        sharp.sharpen.enabled = true;
        cases.push(("Sharpen", masked(&|d| d.sharpen = 1.0), sharp));
        let bare = picture(&walk_cpu(&on, &export, &input, 0, &mut Kept::new()));
        for (name, mask, global) in &cases {
            let global = picture(&walk_cpu(global, &export, &input, 0, &mut Kept::new()));
            let acts = apart(&global, &bare);
            for p in [&export, &Purpose::Viewport] {
                let walked = walk_cpu(mask, p, &input, 0, &mut Kept::new());
                assert!(walked.taps.planes.is_none(), "{name}: bands for a print");
                let d = apart(&picture(&walked), &global);
                assert!(d < 0.15 * acts, "{name}: {d} from the picture's {acts}");
                let Some(gpu) = gpu.as_mut() else {
                    continue;
                };
                let steps = stages::stages(mask, p, &input.facts(0), None);
                let lent = plan(&steps, p, true);
                let walked = walk(
                    &steps,
                    &lent,
                    &input,
                    &mut Kept::new(),
                    &mut NoModels,
                    gpu,
                    &NoHold,
                )
                .expect("the walk with a device");
                let d = apart(&picture_on(&walked, gpu), &global);
                assert!(
                    d < 0.15 * acts + 2e-3,
                    "{name}, with a device: {d} of {acts}"
                );
            }
        }

        let mut kept = Kept::new();
        walk_cpu(
            &masked(&|d| d.dehaze = 0.3),
            &Purpose::Viewport,
            &input,
            0,
            &mut kept,
        );
        let further = masked(&|d| d.dehaze = 0.6);
        let moved = walk_cpu(&further, &Purpose::Viewport, &input, 0, &mut kept);
        assert_eq!(moved.from, Some(Keep::Developed));
        let whole = walk_cpu(&further, &Purpose::Viewport, &input, 0, &mut Kept::new());
        assert!(picture(&moved).data == picture(&whole).data);
    }

    /// A range mask under a film reads the scene from before the Detail
    /// section, whichever purpose walks: the window's, which keeps that
    /// picture, prints what an export, which taps it, does.
    #[test]
    fn a_range_mask_under_a_film_reads_one_picture() {
        use greycard_edit::mask::{Component, Shape};
        crate::film::use_made_pack();
        let input = Input::Raw(frame());
        let mut e = film_edit();
        e.detail.clarity = 0.8;
        let mut look = greycard_edit::Look::default();
        look.light.exposure = -1.5;
        e.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            mask: greycard_edit::Mask {
                components: vec![Component {
                    shape: Shape::LUMINANCE,
                    ..Default::default()
                }],
                refine: 0.4,
                ..Default::default()
            },
            look,
            ..Default::default()
        });
        let export = Purpose::Export(Box::default());
        let a = walk_cpu(&e, &export, &input, 0, &mut Kept::new());
        let b = walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut Kept::new());
        assert!(picture(&a).data == picture(&b).data);
        let mut off = e.clone();
        off.adjustments[0].enabled = false;
        let off = walk_cpu(&off, &export, &input, 0, &mut Kept::new());
        assert!(picture(&a).data != picture(&off).data, "the mask acts");
    }

    /// The learned masks a film's light is read through are had before
    /// it prints, once a walk: an export's are those it hands back.
    #[test]
    fn a_learned_mask_is_made_before_the_film_and_once() {
        use greycard_edit::mask::{Component, Shape};
        struct Half(usize);
        impl Models for Half {
            fn can_denoise(&mut self, m: &'static greycard_ai::Model) -> Result<(), NoLearned> {
                NoModels.can_denoise(m)
            }
            fn denoise(
                &mut self,
                m: &'static greycard_ai::Model,
                f: &RawFrame,
                p: &Prepared,
            ) -> Result<Vec<f32>, NoLearned> {
                NoModels.denoise(m, f, p)
            }
            fn fill(
                &mut self,
                _: &Patch,
                _: &Region,
                _: &WorkingImage,
            ) -> Option<crate::ai::FillValues> {
                None
            }
            fn could_fill_more(&mut self, _: &Retouch, _: &WorkingImage) -> bool {
                false
            }
            fn rasters(
                &mut self,
                how: Masks,
                base: &Arc<WorkingImage>,
                _: Option<Patched<'_>>,
                _: &Meta,
            ) -> Rasters {
                assert_eq!(how, Masks::Make);
                self.0 += 1;
                let aspect = base.height as f32 / base.width as f32;
                let h = greycard_edit::brush::raster_height(64, aspect);
                let data = (0..64 * h).map(|i| if i % 64 < 32 { 255 } else { 0 });
                let raster = greycard_edit::brush::Raster::from_data(aspect, 64, data.collect());
                let mut out = Rasters::new();
                out.insert((1, 0), Arc::new(raster));
                out
            }
        }
        crate::film::use_made_pack();
        let input = Input::Raw(frame());
        let mut e = film_edit();
        e.film.grain = false;
        e.film.halation = false;
        let bare = walk_cpu(
            &e,
            &Purpose::Export(Box::default()),
            &input,
            0,
            &mut Kept::new(),
        );
        let mut look = greycard_edit::Look::default();
        look.light.exposure = -1.5;
        e.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            mask: greycard_edit::Mask {
                components: vec![Component {
                    shape: Shape::Subject { fine: false },
                    ..Default::default()
                }],
                ..Default::default()
            },
            look,
            ..Default::default()
        });
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let mut models = Half(0);
        let walked = walk(
            &steps,
            &plan(&steps, &purpose, false),
            &input,
            &mut Kept::new(),
            &mut models,
            &mut None,
            &NoHold,
        )
        .expect("the export walks");
        assert_eq!(models.0, 1);
        assert!(walked.rasters.get(&(1, 0)).is_some(), "the finish's too");
        let (a, b) = (picture(&walked), picture(&bare));
        assert!(a.pixel(20, 60)[1] < b.pixel(20, 60)[1] - 0.02);
        assert_eq!(a.pixel(140, 60), b.pixel(140, 60));
    }

    /// A film's light is held back as the finish is where no model has
    /// made a mask's shape: a gradient less a Subject leaves the print
    /// as it is without the mask, in an export and in the window.
    #[test]
    fn a_mask_no_model_made_lights_nothing_under_a_film() {
        use greycard_edit::mask::{Component, Mode, Shape};
        let input = Input::Raw(frame());
        let on = film_edit();
        let mut look = greycard_edit::Look::default();
        look.light.exposure = -1.5;
        let whole = with_whole_mask(&on, look);
        let mut less = whole.clone();
        less.adjustments[0].mask.components.push(Component {
            shape: Shape::Subject { fine: false },
            mode: Mode::Subtract,
            ..Default::default()
        });
        for purpose in [Purpose::Export(Box::default()), Purpose::Viewport] {
            let print = |e: &Edit| picture(&walk_cpu(e, &purpose, &input, 0, &mut Kept::new()));
            let bare = print(&on);
            assert!(print(&whole).data != bare.data, "the gradient acts");
            assert!(print(&less).data == bare.data, "{purpose:?}");
        }
    }

    /// The film runs on a device where the walk has one: the export's
    /// plan puts it there, it runs there, and its print is the CPU
    /// walk's within the film's device tolerance
    /// (`film::tests::assert_device_print`).
    /// The steps and their keys are the CPU walk's: no kept point or
    /// stored key changes with where the film ran.
    #[test]
    fn the_film_runs_on_a_device_where_there_is_one() {
        let pack = crate::film::use_made_pack();
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let mut on = edit();
        on.lens.defringe = false;
        on.film.enabled = true;
        on.film.negative = crate::film::default_negative(&pack).unwrap();
        on.film.paper = crate::film::default_paper(&pack, &on.film.negative).unwrap();
        on.film.base = Some(-0.5);
        let purpose = Purpose::Export(Box::default());
        let cpu = walk_cpu(&on, &purpose, &input, 0, &mut Kept::new());
        let steps = stages::stages(&on, &purpose, &input.facts(0), None);
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Film(_))))
            .expect("the film is a step");
        let lent = plan(&steps, &purpose, true);
        assert_eq!(lent[at], Place::Gpu);
        let walked = walk(
            &steps,
            &lent,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the export walks");
        assert_eq!(walked.places[at], Place::Gpu);
        let Step::Op(Stage::Film(stage)) = &steps.steps[at] else {
            unreachable!()
        };
        let read = crate::film::tests::print_with(&pack, stage);
        assert_ne!(read, Default::default());
        assert_eq!(walked.meta.source, Source::Film(read));
        let mut plain = on.clone();
        plain.film.enabled = false;
        let developed = walk_cpu(&plain, &purpose, &input, 0, &mut Kept::new());
        crate::film::tests::assert_device_print(
            &pack,
            stage,
            &picture(&developed),
            &picture(&walked),
            &picture(&cpu),
        );
    }

    /// An edit with the film on, on greycard-film's made pack.
    fn film_edit() -> Edit {
        let pack = crate::film::use_made_pack();
        let mut on = edit();
        on.lens.defringe = false;
        on.film.enabled = true;
        on.film.negative = crate::film::default_negative(&pack).unwrap();
        on.film.paper = crate::film::default_paper(&pack, &on.film.negative).unwrap();
        on.film.base = Some(-0.5);
        on
    }

    /// The film's steps for an export of `input`, the film's place among
    /// them, and a plan with the film alone on the device.
    fn film_alone(e: &Edit, input: &Input) -> (Steps, usize, Vec<Place>) {
        let steps = stages::stages(e, &Purpose::Export(Box::default()), &input.facts(0), None);
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Film(_))))
            .expect("the film is a step");
        let mut plan = vec![Place::Cpu; steps.steps.len()];
        plan[at] = Place::Gpu;
        (steps, at, plan)
    }

    /// A card out of room for the film's print steps down as the lens
    /// blur's does: tried once more, then the CPU's print, the
    /// reference's to the bit, with the device kept; and the shortage is
    /// the film's own, so the next walk at that size prints on the CPU
    /// without asking the card (the card still failing every ask, and
    /// none counted), while every other op it has stays there.
    #[test]
    fn a_card_out_of_memory_for_the_film_steps_down_alone() {
        let e = film_edit();
        let Some(mut gpu) = device() else {
            return;
        };
        let count = uncaptured(gpu.as_ref().unwrap());
        // Large enough for the CA, which runs nowhere below its least
        // side, to be on the card.
        let input = Input::Raw(frame_of(320, 240, [1.0, 1.0]));
        let purpose = Purpose::Export(Box::default());
        let reference = walk_cpu(&e, &purpose, &input, 0, &mut Kept::new());
        let (steps, at, alone) = film_alone(&e, &input);
        let ctx = gpu.as_ref().unwrap();
        ctx.fail_memory_from(Some(1));
        ctx.hold_shortage();
        let go = |plan: &[Place], gpu: &mut Option<greycard_gpu::Context>| {
            walk(
                &steps,
                plan,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("the develop goes on")
        };
        let short = go(&alone, &mut gpu);
        assert!(gpu.is_some(), "the device is kept");
        assert_eq!(short.places[at], Place::Cpu);
        assert!(picture(&short).data == picture(&reference).data);
        let ctx = gpu.as_ref().unwrap();
        assert_eq!(ctx.memory_failures(), 2, "the card is tried once more");
        assert!(!ctx.is_lost());

        // Held back without asking: the card would fail an ask.
        let held = go(&alone, &mut gpu);
        assert_eq!(held.places[at], Place::Cpu);
        assert!(picture(&held).data == picture(&reference).data);
        let ctx = gpu.as_ref().unwrap();
        assert_eq!(ctx.memory_failures(), 2, "the card is not asked");

        // The card's room back: the film held back, the other ops on
        // the card.
        ctx.fail_memory_from(None);
        let lent = plan(&steps, &purpose, true);
        assert_eq!(lent[at], Place::Gpu);
        let others: Vec<usize> = (0..lent.len())
            .filter(|&j| j != at && lent[j] == Place::Gpu)
            .collect();
        assert!(!others.is_empty(), "the walk has other ops on the card");
        let walked = go(&lent, &mut gpu);
        assert_eq!(walked.places[at], Place::Cpu, "the film held back");
        for j in others {
            assert_eq!(walked.places[j], Place::Gpu, "step {j} keeps the card");
        }
        assert_eq!(gpu.as_ref().unwrap().memory_failures(), 2);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// A card whose free memory is short of the film's peak declines the
    /// print before anything is made for it: the CPU's print, the
    /// reference's to the bit, for that frame alone, nothing noted, and
    /// the next frame with the room on the card.
    #[test]
    fn a_card_short_of_the_films_peak_declines_it_for_the_frame() {
        let e = film_edit();
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let purpose = Purpose::Export(Box::default());
        let reference = walk_cpu(&e, &purpose, &input, 0, &mut Kept::new());
        let (steps, at, alone) = film_alone(&e, &input);
        let go = |gpu: &mut Option<greycard_gpu::Context>| {
            walk(
                &steps,
                &alone,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("the develop goes on")
        };
        crate::ai::set_free_by_test(Some(vec![Some(0)]));
        let short = go(&mut gpu);
        crate::ai::set_free_by_test(Some(vec![Some(u64::MAX)]));
        let roomy = go(&mut gpu);
        crate::ai::set_free_by_test(None);
        assert!(gpu.is_some(), "the device is kept");
        assert_eq!(short.places[at], Place::Cpu);
        assert!(picture(&short).data == picture(&reference).data);
        assert_eq!(gpu.as_ref().unwrap().memory_failures(), 0);
        assert_eq!(roomy.places[at], Place::Gpu, "the next frame's on the card");
    }

    /// The models are told of a print on the device before it, with the
    /// picture's pixels and what the print holds, and of none on the CPU.
    #[test]
    fn the_models_are_told_before_the_device_prints_a_film() {
        struct Told(Vec<(u64, u64)>);
        impl Models for Told {
            fn can_denoise(&mut self, m: &'static greycard_ai::Model) -> Result<(), NoLearned> {
                NoModels.can_denoise(m)
            }
            fn denoise(
                &mut self,
                m: &'static greycard_ai::Model,
                f: &RawFrame,
                p: &Prepared,
            ) -> Result<Vec<f32>, NoLearned> {
                NoModels.denoise(m, f, p)
            }
            fn film_ahead(&mut self, pixels: u64, need: u64) {
                self.0.push((pixels, need));
            }
            fn fill(
                &mut self,
                _: &Patch,
                _: &Region,
                _: &WorkingImage,
            ) -> Option<crate::ai::FillValues> {
                None
            }
            fn could_fill_more(&mut self, _: &Retouch, _: &WorkingImage) -> bool {
                false
            }
            fn rasters(
                &mut self,
                how: Masks,
                base: &Arc<WorkingImage>,
                patched: Option<Patched<'_>>,
                meta: &Meta,
            ) -> Rasters {
                NoModels.rasters(how, base, patched, meta)
            }
        }
        let e = film_edit();
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let (steps, at, alone) = film_alone(&e, &input);
        for place in [Place::Gpu, Place::Cpu] {
            let mut plan = alone.clone();
            plan[at] = place;
            let mut told = Told(Vec::new());
            let walked = walk(
                &steps,
                &plan,
                &input,
                &mut Kept::new(),
                &mut told,
                &mut gpu,
                &NoHold,
            )
            .expect("the export walks");
            assert_eq!(walked.places[at], place);
            let print = picture(&walked);
            let need = greycard_gpu::Context::film_print_bytes(print.width, print.height);
            let expected = match place {
                Place::Gpu => vec![((print.width * print.height) as u64, need)],
                Place::Cpu => Vec::new(),
            };
            assert_eq!(told.0, expected, "{place:?}");
        }
    }

    /// A hold that loses the device part way through the film's print:
    /// at its `at`th ask inside a stage.
    struct LoseDevice {
        device: greycard_gpu::wgpu::Device,
        asked: std::cell::Cell<usize>,
        at: usize,
    }

    impl Hold for LoseDevice {
        fn give_way_inside(&self, _stage: &Stage) -> bool {
            self.asked.set(self.asked.get() + 1);
            if self.asked.get() == self.at {
                self.device.destroy();
            }
            false
        }
    }

    /// A device lost part way through the film's print: the CPU's print,
    /// the reference's to the bit, and the context let go.
    #[test]
    fn a_device_lost_mid_print_leaves_the_cpus_print() {
        let e = film_edit();
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let purpose = Purpose::Export(Box::default());
        let reference = walk_cpu(&e, &purpose, &input, 0, &mut Kept::new());
        let (steps, at, alone) = film_alone(&e, &input);
        let hold = LoseDevice {
            device: gpu.as_ref().unwrap().device().clone(),
            asked: std::cell::Cell::new(0),
            at: 40,
        };
        let walked = walk(
            &steps,
            &alone,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &hold,
        )
        .expect("the develop goes on");
        assert!(hold.asked.get() > hold.at, "lost part way, not before");
        assert!(gpu.is_none(), "a lost device's context goes");
        assert_eq!(walked.places[at], Place::Cpu);
        assert!(picture(&walked).data == picture(&reference).data);
    }

    /// The effects run on a device: in an export, before the sharpen
    /// and as the run's last op, its picture within rounding of the
    /// same walk with the device's ops on the CPU; and in the viewport,
    /// where with no sharpen after them they write its texture.
    #[test]
    fn the_effects_run_on_a_device_and_match_the_cpu() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        for sharpen in [true, false] {
            let mut e = edit();
            e.lens.defringe = false;
            e.sharpen.enabled = sharpen;
            e.effects.bloom.amount = 0.6;
            e.effects.bloom.threshold = 0.1;
            e.effects.halation.amount = 0.5;
            e.effects.diffusion.amount = 0.3;
            let purpose = Purpose::Export(Box::default());
            let steps = stages::stages(&e, &purpose, &input.facts(0), None);
            let at = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::Effects(_))))
                .expect("the effects are a step");
            let lent = plan(&steps, &purpose, true);
            assert_eq!(lent[at], Place::Gpu);
            let mut go = |plan: &[Place]| {
                walk(
                    &steps,
                    plan,
                    &input,
                    &mut Kept::new(),
                    &mut NoModels,
                    &mut gpu,
                    &NoHold,
                )
                .expect("the export walks")
            };
            let walked = go(&lent);
            assert_eq!(walked.places[at], Place::Gpu, "sharpen {sharpen}");
            let device = picture(&walked);
            let mut cpu_plan = lent.clone();
            for (s, p) in steps.steps.iter().zip(&mut cpu_plan) {
                if matches!(
                    s,
                    Step::Op(
                        Stage::LocalContrast(_)
                            | Stage::Dehaze(_)
                            | Stage::Effects(_)
                            | Stage::Sharpen(..)
                    )
                ) {
                    *p = Place::Cpu;
                }
            }
            let cpu = picture(&go(&cpu_plan));
            let mut moved = 0f32;
            for (a, b) in cpu.data.iter().zip(&device.data) {
                let r = (a - b).abs() / a.abs().max(1e-2);
                assert!(
                    r <= 1e-3,
                    "sharpen {sharpen}: {a} on the CPU, {b} on the device"
                );
                moved = moved.max(r);
            }
            println!("sharpen {sharpen}: {moved:.3e} relative at worst");

            let viewport = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
            let at = viewport
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::Effects(_))))
                .unwrap();
            let vplan = plan(&viewport, &Purpose::Viewport, true);
            let walked = walk(
                &viewport,
                &vplan,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .expect("the viewport walks");
            assert_eq!(walked.places[at], Place::Gpu);
            assert!(matches!(walked.buf, Buf::Texture(_)));
        }
    }

    /// A depth step at the model's size: the left half at the near
    /// plane, the right half five times as far.
    fn step_depth() -> crate::stages::DepthRef {
        let (w, h) = (24, 16);
        crate::stages::DepthRef {
            key: 5,
            map: Arc::new(greycard_ai::Mask::new(
                w,
                h,
                (0..w * h)
                    .map(|i| if i % w < w / 2 { 1.0 } else { 0.2 })
                    .collect(),
            )),
            af: None,
        }
    }

    /// An edit with the lens blur on at `amount` (0 to 100), focused on
    /// `focus`.
    fn blurring(amount: f32, focus: f32) -> Edit {
        let mut e = Edit::default();
        e.lens_blur.enabled = true;
        e.lens_blur.amount = amount / 100.0;
        e.lens_blur.focus = Some(focus);
        e.lens_blur.boost = 0.5;
        e
    }

    /// A bound on a walk's picture with the lens blur on the device
    /// against the walk's with it on the CPU: within 1e-3 of the peak on
    /// the mean absolute difference, 2e-2 at the 99.9th percentile. The
    /// op itself is held tighter by its twin's tests (`greycard-gpu`'s
    /// `tests/lens_blur.rs`); this asks only that the walk hands it the
    /// same picture and settings.
    fn within_the_twins_bound(what: &str, cpu: &WorkingImage, device: &WorkingImage) {
        assert_eq!((cpu.width, cpu.height), (device.width, device.height));
        let peak = cpu.data.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
        let mut d: Vec<f32> = cpu
            .data
            .iter()
            .zip(&device.data)
            .map(|(a, b)| (a - b).abs())
            .collect();
        let mean = d.iter().map(|&v| v as f64).sum::<f64>() / d.len() as f64;
        d.sort_by(f32::total_cmp);
        let p999 = d[((d.len() as f64 * 0.999) as usize).min(d.len() - 1)];
        println!("{what}: mean {mean:.2e}, 99.9th {p999:.2e} of a peak {peak:.3}");
        assert!(mean <= 1e-3 * peak as f64, "{what}: mean {mean:.3e}");
        assert!(p999 <= 2e-2 * peak, "{what}: 99.9th {p999:.3e}");
    }

    /// The lens blur runs on a device: in an export, its blurred picture
    /// and the export's picture are the same walk's with the lens blur on
    /// the CPU within the twin's bound, and nothing of it stays on the
    /// device; in the viewport, a move of the Amount blurs again from
    /// the planes the focus made, the very ones, to the picture a fresh
    /// walk at that Amount draws, and a move of the focus makes them
    /// again.
    #[test]
    fn the_lens_blur_runs_on_a_device_and_matches_the_cpu() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(480, 320, [1.0, 1.0]));
        let map = step_depth();
        let purpose = Purpose::Export(Box::default());
        let mut steps = stages::stages(&blurring(100.0, 1.0), &purpose, &input.facts(0), None);
        steps.given_depth(Some(&map));
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::LensBlur(_))))
            .expect("the lens blur is a step");
        let lent = plan(&steps, &purpose, true);
        assert_eq!(lent[at], Place::Gpu);
        let mut go = |plan: &[Place]| {
            let mut kept = Kept::new();
            let walked = walk(
                &steps,
                plan,
                &input,
                &mut kept,
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .expect("the export walks");
            (walked, kept)
        };
        let (walked, kept) = go(&lent);
        assert_eq!(walked.places[at], Place::Gpu);
        assert!(
            kept.blurred.is_none(),
            "an export keeps nothing on the device"
        );
        let device_blurred = kept.picture(Keep::Blurred).expect("kept").clone();
        let mut cpu_plan = lent.clone();
        cpu_plan[at] = Place::Cpu;
        let (cpu_walked, cpu_kept) = go(&cpu_plan);
        assert_eq!(cpu_walked.places[at], Place::Cpu);
        let cpu_blurred = cpu_kept.picture(Keep::Blurred).expect("kept").clone();
        let patched = cpu_kept.picture(Keep::Patched).expect("kept").clone();
        assert!(
            cpu_blurred.data != patched.data,
            "the blur moved the picture"
        );
        within_the_twins_bound("blurred", &cpu_blurred, &device_blurred);
        within_the_twins_bound("exported", &picture(&cpu_walked), &picture(&walked));

        // The viewport: an Amount drag from the planes kept.
        let viewport = |e: &Edit, kept: &mut Kept, gpu: &mut Option<greycard_gpu::Context>| {
            let mut steps = stages::stages(e, &Purpose::Viewport, &input.facts(0), None);
            steps.given_depth(Some(&map));
            let plan = plan(&steps, &Purpose::Viewport, true);
            let at = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::LensBlur(_))))
                .unwrap();
            assert_eq!(plan[at], Place::Gpu);
            let walked = walk(&steps, &plan, &input, kept, &mut NoModels, gpu, &NoHold)
                .expect("the viewport walks");
            assert_eq!(walked.places[at], Place::Gpu);
            walked.from
        };
        let ctx = gpu.as_ref().unwrap();
        assert_eq!(
            ctx.keeps_lens_blur_planes(),
            ctx.device().adapter_info().device_type == greycard_gpu::wgpu::DeviceType::DiscreteGpu,
            "a discrete card keeps the planes at rest, another not"
        );
        // As an integrated or unified card: kept through the drag, let
        // go at rest.
        ctx.keep_lens_blur_planes(false);
        let planes = |kept: &Kept| kept.blurred.as_ref().map(|b| b.planes_ptr());
        let mut kept = Kept::new();
        viewport(&blurring(100.0, 1.0), &mut kept, &mut gpu);
        let first = planes(&kept).expect("the viewport keeps the planes");
        let from = viewport(&blurring(60.0, 1.0), &mut kept, &mut gpu);
        assert_eq!(from, Some(Keep::Patched));
        assert_eq!(
            planes(&kept),
            Some(first),
            "an Amount move keeps the planes"
        );
        let dragged = kept.picture(Keep::Blurred).unwrap().clone();
        let mut fresh = Kept::new();
        viewport(&blurring(60.0, 1.0), &mut fresh, &mut gpu);
        assert!(
            fresh.picture(Keep::Blurred).unwrap().data == dragged.data,
            "the drag's picture is a fresh walk's"
        );
        viewport(&blurring(60.0, 0.5), &mut kept, &mut gpu);
        assert_ne!(planes(&kept), Some(first), "a focus move makes them again");
        kept.at_rest(gpu.as_ref().unwrap());
        assert!(
            kept.blurred.is_none(),
            "off a discrete card, let go at rest"
        );
        // As a discrete card: kept at rest too.
        gpu.as_ref().unwrap().keep_lens_blur_planes(true);
        viewport(&blurring(60.0, 1.0), &mut kept, &mut gpu);
        assert!(kept.picture(Keep::Blurred).unwrap().data == dragged.data);
        let held = planes(&kept).expect("kept");
        kept.at_rest(gpu.as_ref().unwrap());
        assert_eq!(
            planes(&kept),
            Some(held),
            "a discrete card keeps them at rest"
        );

        // Out of memory with the planes kept: an Amount move's blur
        // from them runs short once, the walk lets them go and is made
        // again, and that walk blurs on the card from planes made
        // afresh and keeps none, so the ops after it have the room.
        viewport(&blurring(100.0, 1.0), &mut kept, &mut gpu);
        assert_eq!(planes(&kept), Some(held), "a cache hit");
        let ctx = gpu.as_ref().unwrap();
        let failures = ctx.memory_failures();
        // However slow the walks, the planes' shortage outlasts them.
        ctx.hold_shortage();
        ctx.fail_memory_next(1);
        viewport(&blurring(60.0, 1.0), &mut kept, &mut gpu);
        let ctx = gpu.as_ref().unwrap();
        assert_eq!(
            ctx.memory_failures(),
            failures + 1,
            "the blur ran short once"
        );
        assert_eq!(
            ctx.memory_failed_last(),
            Some("the lens blur"),
            "what ran short was the blur from the kept planes"
        );
        assert!(kept.blurred.is_none(), "a walk made again keeps no planes");
        assert!(kept.picture(Keep::Blurred).unwrap().data == dragged.data);
        // Planes let go to fit are not kept at that size for a while: the
        // next walk with the blur to run makes them for itself alone, and
        // runs nothing short.
        viewport(&blurring(70.0, 1.0), &mut kept, &mut gpu);
        assert!(kept.blurred.is_none(), "none kept at that size");
        assert_eq!(gpu.as_ref().unwrap().memory_failures(), failures + 1);
        kept.forget_device();
        assert!(kept.blurred.is_none());
    }

    /// An edit upstream of the base, the focus the same: the walk
    /// starts afresh and lets go of the planes kept at once, before the
    /// base is made (a walk given way at its first stage holds none),
    /// and the lens blur prepares again from the new picture, to a fresh
    /// walk's picture.
    #[test]
    fn an_upstream_edit_lets_the_lens_blurs_planes_go_and_prepares_again() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(240, 160, [1.0, 1.0]));
        let map = step_depth();
        let viewport = |e: &Edit,
                        kept: &mut Kept,
                        gpu: &mut Option<greycard_gpu::Context>,
                        hold: &dyn Hold| {
            let mut steps = stages::stages(e, &Purpose::Viewport, &input.facts(0), None);
            steps.given_depth(Some(&map));
            let plan = plan(&steps, &Purpose::Viewport, true);
            walk(&steps, &plan, &input, kept, &mut NoModels, gpu, hold)
        };
        let mut kept = Kept::new();
        viewport(&blurring(100.0, 1.0), &mut kept, &mut gpu, &NoHold).expect("walks");
        // Held here so the planes made next cannot take their address.
        let old = kept.blurred.clone().expect("the planes kept");
        // The white balance, ahead of the base (the exposure is the
        // finish's, after the lens blur, and runs nothing of it again).
        let mut warmer = blurring(100.0, 1.0);
        warmer.white_balance = greycard_edit::WhiteBalance::Custom {
            temperature: 3500.0,
            tint: 10.0,
        };

        struct First;
        impl Hold for First {
            fn give_way(&self, _next: &Stage) -> bool {
                true
            }
        }
        let stopped = viewport(&warmer, &mut kept, &mut gpu, &First);
        assert!(matches!(stopped, Err(Stopped::GaveWay(_))), "given way");
        assert!(kept.points.is_empty(), "a fresh start");
        assert!(kept.blurred.is_none(), "the planes let go at the start");

        viewport(&warmer, &mut kept, &mut gpu, &NoHold).expect("walks");
        let new = kept.blurred.as_ref().expect("the planes kept");
        assert_ne!(new.planes_ptr(), old.planes_ptr(), "prepared again");
        let mut fresh = Kept::new();
        viewport(&warmer, &mut fresh, &mut gpu, &NoHold).expect("walks");
        assert!(
            kept.picture(Keep::Blurred).unwrap().data == fresh.picture(Keep::Blurred).unwrap().data,
            "the blur is the new picture's"
        );
    }

    /// A card with no room for the lens blur steps down as every op does
    /// (§851): the walk lets go of what it keeps there and tries once
    /// more, then blurs on the CPU to the reference's picture with the
    /// device kept; the same size again does not ask the card for its
    /// lens blur, a smaller frame is the card's again, and the other ops
    /// keep the card at the large size: the shortage is the lens blur's.
    #[test]
    fn a_card_out_of_memory_for_the_lens_blur_steps_down_to_the_cpu() {
        let Some(mut gpu) = device() else {
            return;
        };
        let count = uncaptured(gpu.as_ref().unwrap());
        let map = step_depth();
        let purpose = Purpose::Export(Box::default());
        let go = |input: &Input, gpu: &mut Option<greycard_gpu::Context>, device: bool| {
            let mut steps = stages::stages(&blurring(100.0, 1.0), &purpose, &input.facts(0), None);
            steps.given_depth(Some(&map));
            // The lens blur alone on the card: the rest asks it nothing.
            let plan: Vec<Place> = steps
                .steps
                .iter()
                .map(|s| match s {
                    Step::Op(Stage::LensBlur(_)) if device => Place::Gpu,
                    _ => Place::Cpu,
                })
                .collect();
            let at = plan.iter().position(|p| *p == Place::Gpu);
            let walked = walk(
                &steps,
                &plan,
                input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("the develop goes on");
            (walked, at)
        };
        let (w, h) = (320, 240);
        let large = Input::Raw(frame_of(w, h, [1.0, 1.0]));
        let (reference, _) = go(&large, &mut gpu, false);
        let ctx = gpu.as_ref().unwrap();
        ctx.fail_memory_from(Some((w * h) as u64));
        ctx.hold_shortage();

        let (short, at) = go(&large, &mut gpu, true);
        let at = at.expect("the lens blur on the card");
        assert!(gpu.is_some(), "the device is kept");
        assert_eq!(short.places[at], Place::Cpu);
        assert!(picture(&short).data == picture(&reference).data);
        let ctx = gpu.as_ref().unwrap();
        assert_eq!(ctx.memory_failures(), 2, "the card is tried once more");
        assert!(!ctx.is_lost());

        let (again, _) = go(&large, &mut gpu, true);
        assert!(picture(&again).data == picture(&reference).data);
        assert_eq!(
            gpu.as_ref().unwrap().memory_failures(),
            2,
            "the same size does not ask the card"
        );

        let (small, at) = go(
            &Input::Raw(frame_of(w / 2, h / 2, [1.0, 1.0])),
            &mut gpu,
            true,
        );
        assert_eq!(
            small.places[at.unwrap()],
            Place::Gpu,
            "a smaller frame is the card's"
        );
        assert_eq!(gpu.as_ref().unwrap().memory_failures(), 2);

        // The shortage is the lens blur's own: with the card's room back,
        // a walk at the large size with every op the card has where the
        // plan puts it blurs on the CPU, held back without asking, and
        // the others run on the card.
        gpu.as_ref().unwrap().fail_memory_from(None);
        let mut steps = stages::stages(&blurring(100.0, 1.0), &purpose, &large.facts(0), None);
        steps.given_depth(Some(&map));
        let lent = plan(&steps, &purpose, true);
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::LensBlur(_))))
            .unwrap();
        assert_eq!(lent[at], Place::Gpu);
        let others: Vec<usize> = (0..lent.len())
            .filter(|&j| j != at && lent[j] == Place::Gpu)
            .collect();
        assert!(!others.is_empty(), "the walk has other ops on the card");
        let walked = walk(
            &steps,
            &lent,
            &large,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the develop goes on");
        assert_eq!(walked.places[at], Place::Cpu, "the lens blur held back");
        for j in others {
            assert_eq!(walked.places[j], Place::Gpu, "step {j} keeps the card");
        }
        assert_eq!(gpu.as_ref().unwrap().memory_failures(), 2);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// An export lent a device runs the Detail section, the dehaze, and
    /// the sharpen there and reads the picture back in full floats for
    /// the CPU's finish. It keeps nothing of the run on the device: no
    /// upload, no point (its list's keeps included), and no working set
    /// of a size the context did not hold, while one of the size the
    /// viewport left stays. Against the same run on the CPU from the
    /// same base it is within the sharpen's GPU test tolerance.
    #[test]
    fn an_export_on_a_device_runs_the_detail_and_the_sharpen_there() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        e.detail.structure = 0.2;
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let at = |f: &dyn Fn(&Stage) -> bool| {
            steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(op) if f(op)))
                .unwrap()
        };
        let ops = [
            at(&|s| matches!(s, Stage::LocalContrast(_))),
            at(&|s| matches!(s, Stage::Dehaze(_))),
            at(&|s| matches!(s, Stage::Sharpen(..))),
        ];
        let lent = plan(&steps, &purpose, true);
        assert!(ops.iter().all(|&i| lent[i] == Place::Gpu));
        let mut kept = Kept::new();
        let walked = walk(
            &steps,
            &lent,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the export walks");
        assert!(gpu.is_some());
        assert!(ops.iter().all(|&i| walked.places[i] == Place::Gpu));
        assert!(walked.sharpen.is_some() && walked.detail.is_some() && walked.dehaze.is_some());
        assert!(
            walked.seconds.iter().any(|t| t.name == "download"),
            "{:?}",
            walked.seconds
        );
        for (name, on) in [
            ("local contrast", On::Queued),
            ("dehaze", On::Gpu),
            ("sharpen", On::Gpu),
        ] {
            assert!(
                walked.seconds.iter().any(|t| t.name == name && t.on == on),
                "{name}: {:?}",
                walked.seconds
            );
        }
        assert!(kept.uploaded.is_none(), "no upload stays");
        assert!(
            !kept
                .points
                .iter()
                .any(|p| matches!(p.buf, KeptBuf::Device(_))),
            "no point on the device"
        );
        let none = greycard_gpu::KeptSizes {
            sharpen: None,
            local_contrast: None,
        };
        assert_eq!(
            gpu.as_ref().unwrap().kept_sizes(),
            none,
            "no set the context did not hold"
        );
        let device = picture(&walked);

        // The viewport's sets at this size stay through an export.
        let viewport = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        let viewport_plan = plan(&viewport, &Purpose::Viewport, true);
        let ctx_keeps = |gpu: &Option<greycard_gpu::Context>| gpu.as_ref().unwrap().kept_sizes();
        gpu.as_ref().unwrap().keep_local_contrast_planes(true);
        gpu.as_ref().unwrap().keep_sharpen_planes(true);
        walk(
            &viewport,
            &viewport_plan,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .unwrap();
        let held = ctx_keeps(&gpu);
        assert!(held.sharpen.is_some() && held.local_contrast.is_some());
        walk(
            &steps,
            &lent,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .unwrap();
        assert_eq!(ctx_keeps(&gpu), held, "the viewport's sets stay");
        // An export of a frame of another size makes its own sets and
        // lets them go: the viewport's were evicted either way, and its
        // next develop makes them again.
        let other = Input::Raw(frame_of(200, 140, [1.0, 1.0]));
        let other_steps = stages::stages(&e, &purpose, &other.facts(0), None);
        let other_plan = plan(&other_steps, &purpose, true);
        walk(
            &other_steps,
            &other_plan,
            &other,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .unwrap();
        assert_eq!(ctx_keeps(&gpu), none, "a set of another size goes");
        gpu.as_ref().unwrap().keep_local_contrast_planes(false);
        gpu.as_ref().unwrap().keep_sharpen_planes(false);

        // The stages before the run as the device ran them, the run on
        // the CPU: the ops' rounding alone.
        let mut cpu_plan = lent.clone();
        ops.iter().for_each(|&i| cpu_plan[i] = Place::Cpu);
        let cpu = walk(
            &steps,
            &cpu_plan,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .unwrap();
        let cpu = picture(&cpu);
        assert_eq!(cpu.data.len(), device.data.len());
        let worst = cpu
            .data
            .iter()
            .zip(&device.data)
            .map(|(a, b)| (a - b).abs() / a.abs().max(1e-2))
            .fold(0f32, f32::max);
        println!("the device's run against the CPU's: {worst:.3e} relative at worst");
        assert!(worst <= 1e-4, "{worst:.3e}");
        assert!(device.data != cpu.data, "did the device run?");
    }

    /// No white tints a monochrome raw, on a device or on the CPU: the
    /// edit's 3000 K light with a tint develops grey, the edit keeps
    /// it, and a mask's white from the walk's shift moves nothing.
    #[test]
    fn no_white_tints_a_monochrome_raw_on_either_path() {
        let input = Input::Raw(Arc::new(RawFrame {
            layout: SensorLayout::Monochrome,
            samples: Samples::U16(
                (0..160 * 120)
                    .map(|i| 300 + (i % 160) as u16 * 20)
                    .collect(),
            ),
            as_shot_coefficients: Some([1.0; 3]),
            calibrations: Vec::new(),
            ..(*frame()).clone()
        }));
        let mut e = edit();
        e.lens.defringe = false;
        e.white_balance = greycard_edit::WhiteBalance::Custom {
            temperature: 3000.0,
            tint: 0.01,
        };
        let held = e.white_balance.clone();
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let mut runs = vec![(plan(&steps, &purpose, false), None)];
        if let Some(gpu) = device() {
            runs.push((plan(&steps, &purpose, true), gpu));
        }
        for (plan, mut gpu) in runs {
            let walked = walk(
                &steps,
                &plan,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .unwrap();
            for px in picture(&walked).pixels() {
                assert!((px[0] - px[1]).abs() < 1e-5 && (px[2] - px[1]).abs() < 1e-5);
            }
            let local = greycard_edit::white::LocalWhite::Absolute {
                temperature: 2500.0,
                tint: -0.01,
            };
            let m = walked.meta.white_shift().unwrap().local(&local).unwrap();
            assert_eq!(m, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        }
        assert_eq!(e.white_balance, held);
    }

    /// A monochrome raw on a device: no mosaic for the device's
    /// demosaic, so the base is the CPU's, and the Detail section, the
    /// dehaze, and the sharpen run there; the picture stays grey and is
    /// the CPU's run within the sharpen's tolerance.
    #[test]
    fn a_monochrome_raw_on_a_device_is_the_cpu_s_in_grey() {
        let Some(mut gpu) = device() else {
            return;
        };
        let (w, h) = (160, 120);
        let samples = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let checker = if (x / 3 + y / 3) % 2 == 0 { 150 } else { 0 };
                (200 + 2400 * x / w + checker) as u16
            })
            .collect();
        let input = Input::Raw(Arc::new(RawFrame {
            layout: SensorLayout::Monochrome,
            samples: Samples::U16(samples),
            as_shot_coefficients: Some([1.0; 3]),
            calibrations: Vec::new(),
            ..(*frame()).clone()
        }));
        let mut e = edit();
        e.lens.defringe = false;
        let purpose = Purpose::Export(Box::default());
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let go = |plan: &[Place], gpu: &mut Option<greycard_gpu::Context>| {
            let walked = walk(
                &steps,
                plan,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .unwrap();
            (picture(&walked), walked.places)
        };
        let (device, places) = go(&plan(&steps, &purpose, true), &mut gpu);
        assert!(places.contains(&Place::Gpu));
        let (cpu, _) = go(&plan(&steps, &purpose, false), &mut None);
        for image in [&device, &cpu] {
            for px in image.pixels() {
                assert!((px[0] - px[1]).abs() < 1e-5 && (px[2] - px[1]).abs() < 1e-5);
            }
        }
        let worst = cpu
            .data
            .iter()
            .zip(&device.data)
            .map(|(a, b)| (a - b).abs() / a.abs().max(1e-2))
            .fold(0f32, f32::max);
        println!("a monochrome raw on the device against the CPU: {worst:.3e} relative at worst");
        assert!(worst <= 1e-4, "{worst:.3e}");
    }

    /// A float raw's NaN photosites are repaired before the mosaic
    /// reaches the device: the picture made there is finite, the CPU's
    /// within the demosaics' tolerance, and the clean frame's where the
    /// defects were.
    #[test]
    fn a_float_raws_nan_photosites_leave_no_mark_on_a_device() {
        let Some(mut gpu) = device() else {
            return;
        };
        let e = Edit::default();
        let purpose = Purpose::Export(Box::default());
        for pattern in [CfaPattern::rggb(), CfaPattern::xtrans()] {
            let raw = frame_on(pattern.clone(), 160, 120, [1.0, 1.0]);
            let floats = raw.samples.to_f32();
            let with = |defects: &[(usize, f32)]| {
                let mut v = floats.clone();
                for &(i, bad) in defects {
                    v[i] = bad;
                }
                Input::Raw(Arc::new(RawFrame {
                    samples: Samples::F32(v),
                    ..(*raw).clone()
                }))
            };
            // Off the checker's edges and the disk's: singles and a pair
            // on the ramp.
            let defects = [
                (100 * 160 + 40, f32::NAN),
                (100 * 160 + 41, f32::NAN),
                (20 * 160 + 30, f32::NAN),
                (60 * 160 + 20, f32::NAN),
            ];
            let mut go = |input: &Input, on_device: bool| {
                let mut none = None;
                let steps = stages::stages(&e, &purpose, &input.facts(0), None);
                let plan = plan(&steps, &purpose, on_device);
                let walked = walk(
                    &steps,
                    &plan,
                    input,
                    &mut Kept::new(),
                    &mut NoModels,
                    if on_device { &mut gpu } else { &mut none },
                    &NoHold,
                )
                .unwrap();
                assert_eq!(walked.places.contains(&Place::Gpu), on_device);
                picture(&walked)
            };
            let broken = with(&defects);
            let (device, cpu) = (go(&broken, true), go(&broken, false));
            let clean = go(&with(&[]), true);
            let worst = |a: &WorkingImage, b: &WorkingImage| {
                a.data
                    .iter()
                    .zip(&b.data)
                    .map(|(a, b)| {
                        if a.is_finite() {
                            (a - b).abs()
                        } else {
                            f32::MAX
                        }
                    })
                    .fold(0f32, f32::max)
            };
            let (apart, mark) = (worst(&device, &cpu), worst(&device, &clean));
            println!("{pattern}: {apart:.3e} from the CPU, {mark:.3e} from the clean frame");
            assert!(apart < 2e-3, "{pattern}: {apart:.3e} from the CPU");
            assert!(mark < 0.1, "{pattern}: {mark:.3e} from the clean frame");
        }
    }

    /// An export lent a device whose ops fail goes on on the CPU, as
    /// the viewport does: a lost device lets the context go and the
    /// export is the CPU's to the bit; a demosaic the device declines
    /// (a frame too small for its bands) is the CPU's for the frame
    /// with the context kept.
    #[test]
    fn an_export_on_a_failing_device_falls_back_to_the_cpu() {
        let Some(mut gpu) = device() else {
            return;
        };
        let purpose = Purpose::Export(Box::default());
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        let steps = stages::stages(&e, &purpose, &input.facts(0), None);
        let lent = plan(&steps, &purpose, true);
        assert!(lent.contains(&Place::Gpu));
        let reference = walk_cpu(&e, &purpose, &input, 0, &mut Kept::new());
        gpu.as_ref().unwrap().mark_lost();
        let walked = walk(
            &steps,
            &lent,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the export goes on");
        assert!(gpu.is_none(), "a lost device's context goes");
        let demosaic = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Demosaic(..))))
            .unwrap();
        assert_eq!(lent[demosaic], Place::Gpu);
        // A CA on a frame below its smallest side runs nowhere, so only
        // the steps past the demosaic say where the rest went.
        assert!(walked.places[demosaic..].iter().all(|p| *p == Place::Cpu));
        assert!(picture(&walked).data == picture(&reference).data);

        let Some(mut gpu) = device() else {
            return;
        };
        let small = Input::Raw(frame_of(14, 12, [1.0, 1.0]));
        let mut e = Edit::default();
        e.lens.chromatic_aberration = false;
        // The sharpen would run on the device and differ from the
        // reference by its rounding; what is checked here is the
        // demosaic's fall to the CPU, so the picture must be exact.
        e.sharpen.enabled = false;
        let steps = stages::stages(&e, &purpose, &small.facts(0), None);
        let i = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Demosaic(..))))
            .unwrap();
        let lent = plan(&steps, &purpose, true);
        assert_eq!(lent[i], Place::Gpu);
        let walked = walk(
            &steps,
            &lent,
            &small,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the export goes on");
        assert_eq!(walked.places[i], Place::Cpu);
        assert!(gpu.is_some(), "the device is kept");
        let reference = walk_cpu(&e, &purpose, &small, 0, &mut Kept::new());
        assert!(picture(&walked).data == picture(&reference).data);
    }

    /// A grey picture, `white` its color space's.
    fn grey_picture(white: greycard_core::Chromaticity) -> Input {
        let mut image = WorkingImage::new(8, 6);
        image.data.fill(0.18);
        Input::Picture {
            image: Arc::new(image),
            meta: Arc::new(Picture {
                image: WorkingImage::new(0, 0),
                make: String::new(),
                model: String::new(),
                shot: Default::default(),
                metadata: Default::default(),
                space: "sRGB".into(),
                bits: 16,
                white,
            }),
        }
    }

    /// The tone sliders' range on a converted negative is the
    /// picture's own: not the holder's, which converts to light far
    /// over white and took Midtones and Highlights off the picture,
    /// with auto points and manual, uncropped and cropped. A
    /// photograph keeps the whole frame's range, cropped or not (§250).
    #[test]
    fn a_converted_negatives_range_leaves_the_holder_out() {
        // Black and white film: no neutral axis to find, which is slow.
        const BASE: [f32; 3] = [0.8; 3];
        let (w, h) = (450, 300);
        // Blocks of a neutral scene over seven stops, in a holder
        // `border` of each side wide.
        let scan = |border: f32| {
            let (bx, by) = ((w as f32 * border) as usize, (h as f32 * border) as usize);
            let mut image = WorkingImage::new(w, h);
            for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                let holder = x < bx || x >= w - bx || y < by || y >= h - by;
                let stops = 7.0 * ((x / 30 * 7 + y / 30 * 5) % 16) as f32 / 15.0;
                let density = negative::DENSITY_PER_STOP * stops;
                for (v, base) in px.iter_mut().zip(BASE) {
                    *v = if holder {
                        0.0004
                    } else {
                        base * 10f32.powf(-density)
                    };
                }
            }
            let Input::Picture { meta, .. } = grey_picture(greycard_core::illuminant::D65) else {
                unreachable!()
            };
            Input::Picture {
                image: Arc::new(image),
                meta,
            }
        };
        let range = |input: &Input, edit: &Edit| {
            walk_cpu(edit, &Purpose::Reduced, input, 0, &mut Kept::new())
                .taps
                .guide
                .expect("a guide")
                .range
        };
        let cropped = |mut edit: Edit| {
            edit.geometry.crop = Some(greycard_edit::geometry::Crop {
                x: 0.07,
                y: 0.07,
                w: 0.86,
                h: 0.86,
            });
            edit
        };
        let mut auto = Edit::for_picture();
        auto.negative =
            greycard_edit::Negative::on(greycard_edit::NegativeKind::BlackWhiteNegative);
        auto.negative.base = BASE;
        auto.negative.base_source = greycard_edit::BaseSource::Sampled;
        let mut manual = auto.clone();
        manual.negative.auto_black_white = false;
        manual.negative.white = [1.26; 3];
        let (bare, held) = (scan(0.0), scan(0.05));
        for (name, edit) in [("auto", auto), ("manual", manual)] {
            let want = range(&bare, &edit);
            for (how, edit) in [("whole", edit.clone()), ("cropped", cropped(edit))] {
                let got = range(&held, &edit);
                for i in 0..2 {
                    assert!(
                        (got[i] - want[i]).abs() < 0.5,
                        "{name}, {how}: {got:?} against {want:?}"
                    );
                }
            }
        }
        let photo = Edit::for_picture();
        let whole = range(&held, &photo);
        assert_eq!(range(&held, &cropped(photo)), whole);
    }

    /// A picture's white balance on the CPU, the reference: an offset of
    /// none is the picture at As shot to the bit, there being no step;
    /// a warmer one makes a grey warm by the adaptation's own amount,
    /// and the masks' white balances are made from the light it names.
    #[test]
    fn a_pictures_offset_warms_its_grey_by_the_adaptation() {
        let input = grey_picture(greycard_core::illuminant::D65);
        let go = |wb: greycard_edit::WhiteBalance| {
            let mut edit = Edit::for_picture();
            edit.white_balance = wb;
            let steps = stages::stages(&edit, &Purpose::Reduced, &input.facts(0), None);
            let plan = plan(&steps, &Purpose::Reduced, false);
            walk(
                &steps,
                &plan,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                &mut None,
                &NoHold,
            )
            .unwrap()
        };
        let shot = go(greycard_edit::WhiteBalance::AsShot);
        let none = go(greycard_edit::WhiteBalance::Offset {
            mired: 0.0,
            tint: 0.0,
        });
        assert!(picture(&shot).data == picture(&none).data);
        assert!(picture(&shot).data.iter().all(|&v| v == 0.18));
        let warm = go(greycard_edit::WhiteBalance::Offset {
            mired: 25.0,
            tint: 0.0,
        });
        let own = greycard_core::picture::white_temp_tint(greycard_core::illuminant::D65);
        let light = greycard_edit::white::picture_light(
            &greycard_edit::WhiteBalance::Offset {
                mired: 25.0,
                tint: 0.0,
            },
            own,
        )
        .unwrap();
        let want = greycard_core::color::apply3(
            &greycard_edit::white::adaptation(own, light).unwrap(),
            [0.18; 3],
        );
        let px = &picture(&warm).data[..3];
        assert_eq!(px, want);
        assert!(px[0] > 0.18 && px[2] < 0.18, "{px:?}");
        assert_eq!(warm.meta.white_shift().unwrap().global, light);
        assert_eq!(shot.meta.white_shift().unwrap().global, own);
    }

    /// A reduce drops the pixels past its last whole block, which a
    /// turn puts on another edge: an odd-sized picture's kept base is
    /// developed again at a new turn, not permuted, and is the picture
    /// a walk from nothing makes.
    #[test]
    fn a_reduced_picture_of_an_odd_size_is_not_permuted() {
        let mut image = WorkingImage::new(9, 7);
        for (i, v) in image.data.iter_mut().enumerate() {
            *v = (i % 23) as f32 / 23.0;
        }
        let input = Input::Picture {
            image: Arc::new(image),
            meta: Arc::new(Picture {
                image: WorkingImage::new(0, 0),
                make: String::new(),
                model: String::new(),
                shot: Default::default(),
                metadata: Default::default(),
                space: "sRGB".into(),
                bits: 16,
                white: greycard_core::illuminant::D65,
            }),
        };
        let edit = Edit::default();
        let reduced = |turn: u8| {
            let mut steps = stages::stages(&edit, &Purpose::Reduced, &input.facts(turn), None);
            // Too small for the reduced develop's own bin: one by hand.
            let at = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Keep(Keep::Base)))
                .unwrap();
            steps.steps.insert(at, Step::Op(Stage::Reduce(2)));
            steps
        };
        let go = |turn: u8, kept: &mut Kept| {
            let steps = reduced(turn);
            let plan = plan(&steps, &Purpose::Reduced, false);
            walk(
                &steps,
                &plan,
                &input,
                kept,
                &mut NoModels,
                &mut None,
                &NoHold,
            )
            .unwrap()
        };
        let mut kept = Kept::new();
        go(0, &mut kept);
        let turned = go(1, &mut kept);
        assert_eq!(turned.from, None);
        let fresh = go(1, &mut Kept::new());
        let (a, b) = (picture(&turned), picture(&fresh));
        assert_eq!((a.width, a.height), (3, 4));
        assert!(a.data == b.data);
    }

    /// A device op that declines the picture (a dehaze whose strength
    /// comes to zero has no model to apply) runs its whole run again on
    /// the CPU, the context kept, and the picture is the CPU's.
    #[test]
    fn a_declined_run_runs_again_on_the_cpu_with_the_context_kept() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        let mut steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        for s in &mut steps.steps {
            if let Step::Op(Stage::Dehaze(o)) = s {
                o.amount = 0.0;
            }
        }
        let device_plan = plan(&steps, &Purpose::Viewport, true);
        let walked = walk(
            &steps,
            &device_plan,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .unwrap();
        assert!(gpu.is_some(), "the context is kept");
        let dehaze = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Dehaze(_))))
            .unwrap();
        assert_eq!(walked.places[dehaze], Place::Cpu);
        assert!(
            walked.sharpen_mask.is_some(),
            "the sharpen ran on the CPU too"
        );
        // Everything on the CPU but the demosaic, which is the
        // device's picture whatever runs after it.
        let cpu_plan = places(&steps, false, true, false);
        let cpu = walk(
            &steps,
            &cpu_plan,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .unwrap();
        assert!(picture(&walked).data == picture(&cpu).data);
    }

    /// The sharpen switched off after it ran on the device: the Detail
    /// section's run writes the viewport's texture itself, from the
    /// patched picture, and not from the picture before the sharpen
    /// left on the device.
    #[test]
    fn the_sharpen_switched_off_on_a_device_ends_at_the_detail_s_texture() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        let mut kept = Kept::new();
        let mut go = |e: &Edit, kept: &mut Kept| {
            let steps = stages::stages(e, &Purpose::Viewport, &input.facts(0), None);
            let plan = plan(&steps, &Purpose::Viewport, true);
            walk(
                &steps,
                &plan,
                &input,
                kept,
                &mut NoModels,
                &mut gpu,
                &NoHold,
            )
            .unwrap()
        };
        let on = go(&e, &mut kept);
        assert!(on.sharpen.is_some());
        e.sharpen.enabled = false;
        let off = go(&e, &mut kept);
        assert_eq!(off.from, Some(Keep::Patched));
        assert!(matches!(off.buf, Buf::Texture(_)));
        assert!(off.sharpen.is_none());
        assert!(off.dehaze.is_some());
    }

    /// Whether two pictures are the same to the bit (a zero of the
    /// other sign is apart).
    fn same_bits(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
    }

    /// A learned pair's plain demosaic on a lent device runs there, on
    /// Bayer and X-Trans alike: it is the device's demosaic to the bit,
    /// and on X-Trans, whose device Markesteijn is the reference's to
    /// the bit and whose blend into it is within its tolerance, the
    /// CPU's within that tolerance. With a profiled denoise to run
    /// beside it, it stays the CPU's.
    #[test]
    fn a_learned_pair_s_plain_demosaic_runs_on_the_device() {
        let Some(Some(ctx)) = device() else {
            return;
        };
        for pattern in [CfaPattern::rggb(), CfaPattern::xtrans().shifted(2, 1)] {
            let xtrans = pattern.is_xtrans();
            let frame = frame_on(pattern, 300, 220, [1.0, 1.0]);
            let mut settings = Edit::default().settings(&greycard_edit_io::Stores::user());
            settings.denoise = None;
            let prepared = core_develop::prepare_before_ca(&frame, &settings, false).unwrap();
            let device =
                demosaic_on_device(&ctx, prepared.demosaic, &prepared, &settings, &|| false)
                    .expect("the frame's demosaic has a device version");
            let mut lent = Lent::new(&ctx);
            let plain = plain_for_pair(
                (Some(&mut lent), &mut Vec::new()),
                &prepared,
                &settings,
                &|| false,
            )
            .unwrap()
            .unwrap();
            assert!(lent.ran, "the device declined (X-Trans: {xtrans})");
            assert!(lent.failed.is_none());
            assert!(same_bits(&plain, &device), "X-Trans: {xtrans}");
            if xtrans {
                // Markesteijn is the reference's to the bit, and the
                // blend into it within the blend's tolerance
                // (greycard-gpu's `tests/xtrans_blend.rs`): a few
                // values in a thousand past 1e-4, where a lightness
                // took the next entry of the threshold's table, none
                // past 0.05.
                let cpu = plain_for_pair((None, &mut Vec::new()), &prepared, &settings, &|| false)
                    .unwrap()
                    .unwrap();
                assert_eq!(cpu.len(), plain.len());
                let apart: Vec<f32> = plain.iter().zip(&cpu).map(|(a, b)| (a - b).abs()).collect();
                let over = apart.iter().filter(|&&d| d > 1e-4).count();
                let worst = apart.iter().copied().fold(0.0, f32::max);
                assert!(
                    worst <= 0.05 && over as f64 <= (cpu.len() as f64 * 1e-3).max(75.0),
                    "the device's is not the reference's: {over} past 1e-4, the largest {worst}"
                );
            }
            // A denoise beside it: the reference's, demosaic and
            // denoise, and the step the CPU's.
            let mut denoised = settings.clone();
            denoised.denoise = edit().settings(&greycard_edit_io::Stores::user()).denoise;
            if denoised.denoise.is_some() {
                let want = demosaic_prepared(&prepared, &denoised).unwrap().0;
                let mut lent = Lent::new(&ctx);
                let got = plain_for_pair(
                    (Some(&mut lent), &mut Vec::new()),
                    &prepared,
                    &denoised,
                    &|| false,
                )
                .unwrap()
                .unwrap();
                assert!(!lent.ran);
                assert!(same_bits(&got, &want), "X-Trans: {xtrans}");
            }
        }
    }

    /// The walk's Mimizan on the device is the reference's within the
    /// device's tolerance (greycard-gpu's tests hold it, 2e-4), under
    /// the frame's own gains: made without them it is past it.
    #[test]
    fn the_walk_s_mimizan_on_the_device_is_the_reference_s() {
        let Some(Some(ctx)) = device() else {
            return;
        };
        let frame = frame_on(CfaPattern::xtrans().shifted(2, 1), 120, 96, [1.0, 1.0]);
        let settings = DevelopSettings {
            demosaic: DemosaicMethod::Mimizan,
            denoise: None,
            ..Edit::default().settings(&greycard_edit_io::Stores::user())
        };
        let prepared = core_develop::prepare_before_ca(&frame, &settings, false).unwrap();
        assert_eq!(prepared.demosaic, DemosaicMethod::Mimizan);
        let device =
            demosaic_on_device(&ctx, prepared.demosaic, &prepared, &settings, &|| false).unwrap();
        let cpu = demosaic_prepared(&prepared, &settings).unwrap().0;
        let apart = |a: &[f32]| {
            a.iter()
                .zip(&cpu)
                .map(|(a, b)| (a - b).abs() / b.max(1.0))
                .fold(0.0, f32::max)
        };
        assert_eq!(device.len(), cpu.len());
        assert!(apart(&device) <= 2e-4, "{} apart", apart(&device));
        let pattern = prepared.pattern.as_ref().unwrap();
        let (w, h) = (prepared.width, prepared.height);
        let unbalanced = ctx
            .demosaic_mimizan(&prepared.samples, w, h, pattern, None)
            .unwrap();
        assert!(apart(&unbalanced) > 2e-4, "the gains change nothing here");
        // Blended with bilinear: the device's Mimizan, the same blend,
        // within the same tolerance.
        let blended = DevelopSettings {
            demosaic: DemosaicMethod::MimizanBilinear,
            ..settings
        };
        let prepared = core_develop::prepare_before_ca(&frame, &blended, false).unwrap();
        assert_eq!(prepared.demosaic, DemosaicMethod::MimizanBilinear);
        let device =
            demosaic_on_device(&ctx, prepared.demosaic, &prepared, &blended, &|| false).unwrap();
        let cpu = demosaic_prepared(&prepared, &blended).unwrap().0;
        let apart = device
            .iter()
            .zip(&cpu)
            .map(|(a, b)| (a - b).abs() / b.max(1.0))
            .fold(0.0, f32::max);
        assert!(apart <= 2e-4, "blended, {apart} apart");
    }

    /// A card out of memory for the Mimizan demosaic is asked once more,
    /// then the CPU makes it, the reference's to the bit, and the same
    /// size again does not ask. The shortage is Mimizan's: another
    /// demosaic as large keeps the card.
    #[test]
    fn a_card_out_of_memory_for_mimizan_keeps_the_other_ops() {
        let Some(mut gpu) = device() else {
            return;
        };
        let (w, h) = (96, 66);
        let input = Input::Raw(frame_on(CfaPattern::xtrans(), w, h, [1.0, 1.0]));
        let purpose = Purpose::Export(Box::default());
        // The demosaic alone on the card: the rest asks it nothing.
        let go = |demosaic, gpu: &mut Option<greycard_gpu::Context>, lent: bool| {
            let edit = Edit {
                demosaic,
                ..Edit::default()
            };
            let steps = stages::stages(&edit, &purpose, &input.facts(0), None);
            let plan: Vec<Place> = steps
                .steps
                .iter()
                .map(|s| match s {
                    Step::Op(Stage::Demosaic(..)) if lent => Place::Gpu,
                    _ => Place::Cpu,
                })
                .collect();
            let at = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::Demosaic(..))))
                .expect("a demosaic");
            let walked = walk(
                &steps,
                &plan,
                &input,
                &mut Kept::new(),
                &mut NoModels,
                gpu,
                &NoHold,
            )
            .expect("the develop goes on");
            let place = walked.places[at];
            (walked, place)
        };
        use greycard_edit::Demosaic::{Markesteijn3, Mimizan};
        let (reference, _) = go(Mimizan, &mut gpu, false);
        assert_eq!(go(Mimizan, &mut gpu, true).1, Place::Gpu);
        let ctx = gpu.as_ref().unwrap();
        ctx.fail_memory_from(Some(1));
        ctx.hold_shortage();
        for _ in 0..2 {
            let (short, place) = go(Mimizan, &mut gpu, true);
            assert_eq!(place, Place::Cpu);
            assert!(picture(&short).data == picture(&reference).data);
            let failures = gpu.as_ref().expect("the device is kept").memory_failures();
            assert_eq!(failures, 2, "asked once more, and not again");
        }
        gpu.as_ref().unwrap().fail_memory_from(None);
        assert_eq!(go(Mimizan, &mut gpu, true).1, Place::Cpu, "held back");
        assert_eq!(go(Markesteijn3, &mut gpu, true).1, Place::Gpu);
    }

    /// Mimizan on the device gives way to a newer request between its
    /// bank's priors: the walk stops there, asking no more, and does not
    /// make the demosaic again on the CPU. The device is kept, and the
    /// next walk's Mimizan runs on it.
    #[test]
    fn a_mimizan_on_the_device_gives_way_inside() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_on(CfaPattern::xtrans(), 120, 96, [1.0, 1.0]));
        let purpose = Purpose::Export(Box::default());
        let edit = Edit {
            demosaic: greycard_edit::Demosaic::Mimizan,
            ..Edit::default()
        };
        let steps = stages::stages(&edit, &purpose, &input.facts(0), None);
        let plan: Vec<Place> = steps
            .steps
            .iter()
            .map(|s| match s {
                Step::Op(Stage::Demosaic(..)) => Place::Gpu,
                _ => Place::Cpu,
            })
            .collect();
        let at = steps
            .steps
            .iter()
            .position(|s| matches!(s, Step::Op(Stage::Demosaic(..))))
            .expect("a demosaic");
        // Yes at the third ask: after the search and the first prior.
        struct Third(Cell<usize>);
        impl Hold for Third {
            fn give_way_inside(&self, stage: &Stage) -> bool {
                if !matches!(stage, Stage::Demosaic(DemosaicMethod::Mimizan, _)) {
                    return false;
                }
                self.0.set(self.0.get() + 1);
                self.0.get() == 3
            }
        }
        let hold = Third(Cell::new(0));
        let mut kept = Kept::new();
        let stopped = walk(
            &steps,
            &plan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &hold,
        );
        assert!(
            matches!(stopped, Err(Stopped::GaveWay("demosaic"))),
            "{:?}",
            stopped.as_ref().err()
        );
        assert_eq!(hold.0.get(), 3, "no more asked, and not of the CPU's");
        let ctx = gpu.as_ref().expect("the device is kept");
        assert_eq!(ctx.memory_failures(), 0);
        let walked = walk(
            &steps,
            &plan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the develop goes on");
        assert_eq!(walked.places[at], Place::Gpu);
        assert!(picture(&walked).data.iter().all(|v| v.is_finite()));
    }

    /// A walk whose learned pair's plain demosaic ran on the device
    /// records the learned step as the device's, so what it keeps
    /// serves only a plan that puts it there.
    #[test]
    fn a_learned_step_with_a_device_demosaic_is_the_device_s() {
        let Some(mut gpu) = device() else {
            return;
        };
        for pattern in [CfaPattern::rggb(), CfaPattern::xtrans().shifted(2, 1)] {
            let input = Input::Raw(frame_on(pattern, 300, 220, [1.0, 1.0]));
            let mut e = edit();
            e.noise.learned = greycard_edit::Learned::Fast;
            let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
            let i = steps
                .steps
                .iter()
                .position(|s| matches!(s, Step::Op(Stage::Learned(_))))
                .expect("a learned step");
            let places = plan(&steps, &Purpose::Viewport, true);
            assert_eq!(places[i], Place::Gpu);
            let mut models = Fake {
                there: true,
                ..Fake::default()
            };
            let walked = walk(
                &steps,
                &places,
                &input,
                &mut Kept::new(),
                &mut models,
                &mut gpu,
                &NoHold,
            )
            .expect("walks");
            assert_eq!(walked.places[i], Place::Gpu);
            assert!(!allowed(&walked.places, &vec![Place::Cpu; places.len()]));
        }
    }

    /// Models of the tests' own: a network that is the plain demosaic
    /// when it is `there`, no fills, and the unmade Fill patches each
    /// raster was made beside.
    #[derive(Default)]
    struct Fake {
        there: bool,
        unmade: Vec<Option<Vec<u64>>>,
    }

    impl Models for Fake {
        fn can_denoise(&mut self, model: &'static greycard_ai::Model) -> Result<(), NoLearned> {
            if self.there {
                Ok(())
            } else {
                Err(NoLearned::Missing(model))
            }
        }

        fn denoise(
            &mut self,
            _: &'static greycard_ai::Model,
            _: &RawFrame,
            prepared: &Prepared,
        ) -> Result<Vec<f32>, NoLearned> {
            let (rgb, _, _) = demosaic_prepared(prepared, &DevelopSettings::default())
                .map_err(|e| NoLearned::Failed(e.to_string()))?;
            Ok(rgb)
        }

        fn fill(
            &mut self,
            _: &Patch,
            _: &Region,
            _: &WorkingImage,
        ) -> Option<crate::ai::FillValues> {
            None
        }

        fn could_fill_more(&mut self, _: &Retouch, _: &WorkingImage) -> bool {
            false
        }

        fn rasters(
            &mut self,
            _: Masks,
            _: &Arc<WorkingImage>,
            patched: Option<Patched<'_>>,
            _: &Meta,
        ) -> Rasters {
            self.unmade.push(patched.map(|p| p.unmade.to_vec()));
            Rasters::new()
        }
    }

    fn walk_with(
        edit: &Edit,
        purpose: &Purpose,
        input: &Input,
        kept: &mut Kept,
        models: &mut dyn Models,
    ) -> Walked {
        walk_at(edit, purpose, input, 0, kept, models)
    }

    fn walk_at(
        edit: &Edit,
        purpose: &Purpose,
        input: &Input,
        turn: u8,
        kept: &mut Kept,
        models: &mut dyn Models,
    ) -> Walked {
        let steps = stages::stages(edit, purpose, &input.facts(turn), None);
        let plan = plan(&steps, purpose, false);
        walk(&steps, &plan, input, kept, models, &mut None, &NoHold).expect("walks")
    }

    /// `edit` with a learned Subject mask, which puts the masks' tap
    /// in its list.
    fn with_subject(mut edit: Edit) -> Edit {
        edit.adjustments.push(greycard_edit::Adjustment {
            id: 11,
            mask: greycard_edit::mask::Mask {
                components: vec![greycard_edit::mask::Component {
                    shape: greycard_edit::mask::Shape::Subject { fine: false },
                    ..Default::default()
                }],
                invert: false,
                refine: 0.0,
            },
            ..Default::default()
        });
        edit
    }

    /// The export's list, its keeps left out as an export leaves them,
    /// starts from the last point the viewport's walk kept on the CPU:
    /// the two lists make the same picture to there, whatever each
    /// purpose makes of the masks. The picture is the one a fresh
    /// export walk makes, and the masks are made as the export makes
    /// them.
    #[test]
    fn an_export_list_resumes_from_the_viewport_s_kept_points_on_the_cpu() {
        let input = Input::Raw(frame());
        let edit = with_subject(edit());
        let mut kept = Kept::new();
        walk_cpu(&edit, &Purpose::Viewport, &input, 0, &mut kept);
        let purpose = Purpose::Export(Box::default());
        let mut export = stages::stages(&edit, &purpose, &input.facts(0), None);
        export.steps.retain(|s| !matches!(s, Step::Keep(_)));
        let export_plan = plan(&export, &purpose, false);
        let resumed = walk(
            &export,
            &export_plan,
            &input,
            &mut kept,
            &mut NoModels,
            &mut None,
            &NoHold,
        )
        .unwrap();
        assert_eq!(resumed.from, Some(Keep::Developed));
        assert!(matches!(resumed.taps.masks, Some((Masks::Make, _))));
        assert_eq!(resumed.places.len(), export.steps.len());
        let fresh = walk(
            &export,
            &export_plan,
            &input,
            &mut Kept::new(),
            &mut NoModels,
            &mut None,
            &NoHold,
        )
        .unwrap();
        assert_eq!(fresh.from, None);
        assert!(picture(&resumed).data == picture(&fresh).data);
        assert!(kept.holds(Keep::Developed), "the viewport's points stay");
    }

    /// Every op a walk ran is timed once, in the order it ran, on the
    /// CPU where the plan put it there; the finish is the caller's.
    #[test]
    fn a_walk_times_every_op_and_says_where_it_ran() {
        let input = Input::Raw(frame());
        let steps = stages::stages(&edit(), &Purpose::Viewport, &input.facts(0), None);
        let walked = walk_cpu(&edit(), &Purpose::Viewport, &input, 0, &mut Kept::new());
        let ops: Vec<&str> = steps
            .ops()
            .filter(|s| !matches!(s, Stage::Finish(_)))
            .map(|s| s.name())
            .collect();
        let timed: Vec<&str> = walked
            .seconds
            .iter()
            .map(|t| t.name)
            .filter(|n| ops.contains(n))
            .collect();
        assert_eq!(timed, ops);
        assert!(walked.seconds.iter().all(|t| t.on == On::Cpu));
        // The prepare's steps are timed too, and come to no more than it.
        let prepare = &walked.seconds[0];
        assert_eq!(prepare.name, "prepare");
        let names: Vec<&str> = prepare.steps.iter().map(|(n, _)| n.as_ref()).collect();
        assert_eq!(
            names,
            [
                "levels",
                "crop",
                "DNG opcodes",
                "noise",
                "hot pixels",
                "white balance",
                "sharpen radius",
                "clip map",
                "highlights"
            ]
        );
        assert!(prepare.steps.iter().map(|(_, s)| s).sum::<f64>() <= prepare.seconds);
    }

    /// The learned pair's plain demosaic is no model's: it is timed as a
    /// stage of its own, where it ran, after the denoiser.
    #[test]
    fn the_pair_s_plain_demosaic_is_timed_apart() {
        let input = Input::Raw(frame());
        let mut learned = edit();
        learned.noise.learned = greycard_edit::Learned::Fast;
        let mut models = Fake {
            there: true,
            ..Fake::default()
        };
        let mut kept = Kept::new();
        let walked = walk_with(&learned, &Purpose::Viewport, &input, &mut kept, &mut models);
        let at = |name: &str| {
            let mut found = walked
                .seconds
                .iter()
                .enumerate()
                .filter(|(_, t)| t.name == name);
            let (i, t) = found.next().expect("timed");
            assert!(found.next().is_none(), "{name} once");
            (i, t.on, t.seconds)
        };
        let (denoiser, plain) = (at("learned denoiser"), at("plain demosaic"));
        assert_eq!((denoiser.1, plain.1), (On::Model, On::Cpu));
        assert_eq!(plain.0, denoiser.0 + 1);
        assert!(denoiser.2 >= 0.0);
    }

    /// A device run that fails part way keeps the times of the ops it
    /// got through and gives up the one that failed, by its own name:
    /// here the dehaze, the first to read back.
    #[test]
    fn a_failed_run_names_the_op_that_failed() {
        let Some(mut gpu) = device() else {
            return;
        };
        let input = Input::Raw(frame_of(640, 480, [1.0, 1.0]));
        let mut e = edit();
        e.lens.defringe = false;
        let steps = stages::stages(&e, &Purpose::Viewport, &input.facts(0), None);
        // The Detail section's run alone on the device, so its read
        // back is the one that fails.
        let mut places = plan(&steps, &Purpose::Viewport, true);
        for (step, place) in steps.steps.iter().zip(&mut places) {
            if matches!(step, Step::Op(s) if s.in_memory_on_device()) {
                *place = Place::Cpu;
            }
        }
        gpu.as_ref().unwrap().fail_read_backs(1);
        let mut kept = Kept::new();
        let walked = walk(
            &steps,
            &places,
            &input,
            &mut kept,
            &mut NoModels,
            &mut gpu,
            &NoHold,
        )
        .expect("the develop goes on");
        let ran: Vec<_> = walked.seconds.iter().map(|t| (t.name, t.on)).collect();
        assert!(ran.contains(&("local contrast", On::Queued)), "{ran:?}");
        assert!(ran.contains(&("dehaze", On::GivenUp)), "{ran:?}");
        assert!(ran.contains(&("dehaze", On::Cpu)), "{ran:?}");
        assert!(!ran.contains(&("local contrast", On::GivenUp)), "{ran:?}");
        // The walk was made again, and the first try's times kept.
        assert_eq!(ran.iter().filter(|(n, _)| *n == "prepare").count(), 1);
        assert!(walked.seconds.iter().all(|t| t.seconds >= 0.0));
    }

    /// A denoiser that fails as it runs is timed, with its steps, and so
    /// is the engine's own path after it.
    #[test]
    fn a_failed_denoiser_s_time_is_kept_by_the_walk_after_it() {
        struct Fails(Fake);
        impl Models for Fails {
            fn can_denoise(&mut self, _: &'static greycard_ai::Model) -> Result<(), NoLearned> {
                Ok(())
            }
            fn denoise(
                &mut self,
                _: &'static greycard_ai::Model,
                _: &RawFrame,
                _: &Prepared,
            ) -> Result<Vec<f32>, NoLearned> {
                Err(NoLearned::Failed("by test".into()))
            }
            fn denoise_steps(&mut self) -> StepTimes {
                vec![("network failed".into(), 0.5)]
            }
            fn fill(
                &mut self,
                patch: &Patch,
                region: &Region,
                picture: &WorkingImage,
            ) -> Option<crate::ai::FillValues> {
                self.0.fill(patch, region, picture)
            }
            fn could_fill_more(&mut self, retouch: &Retouch, picture: &WorkingImage) -> bool {
                self.0.could_fill_more(retouch, picture)
            }
            fn rasters(
                &mut self,
                how: Masks,
                base: &Arc<WorkingImage>,
                patched: Option<Patched<'_>>,
                meta: &Meta,
            ) -> Rasters {
                self.0.rasters(how, base, patched, meta)
            }
        }
        let input = Input::Raw(frame());
        let mut learned = edit();
        learned.noise.learned = greycard_edit::Learned::Fast;
        let walked = walk_with(
            &learned,
            &Purpose::Viewport,
            &input,
            &mut Kept::new(),
            &mut Fails(Fake::default()),
        );
        let at = |name: &str| walked.seconds.iter().position(|t| t.name == name);
        let failed = at("failed learned denoiser").expect("the failure is timed");
        assert_eq!(walked.seconds[failed].on, On::Model);
        assert_eq!(walked.seconds[failed].steps[0].0, "network failed");
        assert!(at("prepare").expect("the first try's") < failed);
        assert!(failed < at("demosaic").expect("the second's"));
    }

    /// A stage's steps follow its time: the ones too short to show left
    /// out, and what no step accounts for said as other.
    #[test]
    fn a_stage_s_steps_are_said_after_it() {
        let mut time = StageTime {
            name: "prepare",
            on: On::Cpu,
            seconds: 0.6,
            steps: vec![
                ("levels".into(), 0.1),
                ("crop".into(), 0.001),
                ("noise".into(), 0.3),
            ],
        };
        assert_eq!(
            time.to_string(),
            "prepare on the CPU 0.60 s (levels 0.10 s, noise 0.30 s, other 0.20 s)"
        );
        time.steps = vec![("levels".into(), 0.001)];
        assert_eq!(time.to_string(), "prepare on the CPU 0.60 s");
    }

    /// A learned denoiser not to be had is known before the walk: the
    /// mosaic is prepared once, and the walk after it, of the same
    /// stand-in, starts from its points and still says why.
    #[test]
    fn a_stand_in_is_known_before_the_walk_and_kept_with_its_points() {
        let input = Input::Raw(frame());
        let mut learned = edit();
        learned.noise.learned = greycard_edit::Learned::Fast;
        let mut kept = Kept::new();
        let first = walk_cpu(&learned, &Purpose::Viewport, &input, 0, &mut kept);
        let prepares = first.seconds.iter().filter(|t| t.name == "prepare").count();
        assert_eq!(prepares, 1);
        assert!(matches!(first.meta.stood_in, Some(NoLearned::Missing(_))));
        let again = walk_cpu(&learned, &Purpose::Viewport, &input, 0, &mut kept);
        assert_eq!(again.from, Some(Keep::Developed));
        assert!(matches!(again.meta.stood_in, Some(NoLearned::Missing(_))));
    }

    /// An edit without the learned denoiser makes the stand-in's list,
    /// so it starts from the stand-in's points; it says no stand-in.
    #[test]
    fn a_plain_edit_resumed_from_a_stand_in_s_points_says_none() {
        let input = Input::Raw(frame());
        let mut e = edit();
        e.noise.profiled = false;
        e.noise.learned = greycard_edit::Learned::Fast;
        let mut kept = Kept::new();
        let stood = walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut kept);
        assert!(matches!(stood.meta.stood_in, Some(NoLearned::Missing(_))));
        e.noise.learned = greycard_edit::Learned::Off;
        let plain = walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut kept);
        assert_eq!(plain.from, Some(Keep::Developed));
        assert!(plain.meta.stood_in.is_none());
    }

    /// A walk that starts past the retouch never asks for its fills,
    /// and the masks are still told which were left as they were.
    #[test]
    fn a_resumed_patched_picture_carries_its_unmade_fills() {
        use greycard_edit::retouch::Method;
        let input = Input::Raw(frame());
        let mut e = with_subject(edit());
        e.retouch.patches.push(Patch {
            id: 21,
            method: Method::Fill,
            points: vec![[0.5, 0.5]],
            radius: 0.08,
            ..Patch::default()
        });
        let mut kept = Kept::new();
        let mut models = Fake::default();
        walk_with(&e, &Purpose::Viewport, &input, &mut kept, &mut models);
        e.detail.clarity = 0.1;
        let again = walk_with(&e, &Purpose::Viewport, &input, &mut kept, &mut models);
        assert_eq!(again.from, Some(Keep::Patched));
        assert_eq!(models.unmade, [Some(vec![21]), Some(vec![21])]);
    }

    /// The learned denoiser is the demosaic: a method of the other
    /// mosaic chosen in the edit gives way to nothing when it runs,
    /// and to the frame's own when it does not.
    #[test]
    fn the_learned_denoiser_clears_a_demosaic_that_gave_way() {
        let input = Input::Raw(frame());
        let mut e = edit();
        e.demosaic = greycard_edit::Demosaic::Markesteijn3;
        let plain = walk_cpu(&e, &Purpose::Viewport, &input, 0, &mut Kept::new());
        assert!(plain.meta.gave_way.is_some());
        e.noise.learned = greycard_edit::Learned::Fast;
        let mut models = Fake {
            there: true,
            ..Fake::default()
        };
        let learned = walk_with(
            &e,
            &Purpose::Viewport,
            &input,
            &mut Kept::new(),
            &mut models,
        );
        assert!(learned.meta.stood_in.is_none());
        assert_eq!(learned.meta.gave_way, None);
    }

    /// The learned pair turns with the base: at either end of the
    /// strength the base is one of the pair itself and stays shared
    /// with it, turned once; in between it is a blend of its own,
    /// turned. Each is the picture a walk at the new turn makes.
    #[test]
    fn a_turned_base_takes_the_learned_pair_with_it() {
        let input = Input::Raw(frame());
        let mut e = edit();
        e.lens.defringe = false;
        e.noise.learned = greycard_edit::Learned::Fast;
        let pair = |kept: &Kept| match &kept
            .points
            .iter()
            .find(|p| p.keep == Keep::Pair)
            .expect("a pair")
            .buf
        {
            KeptBuf::Pair { model, plain } => (model.clone(), plain.clone()),
            _ => panic!("a pair in memory"),
        };
        // The two strengths as one, as an edit from before the chroma's
        // is brought up: the ends share as they did.
        for strength in [0.0f32, 0.5, 1.0] {
            e.noise.learned_strength = strength;
            e.noise.learned_chroma_strength = strength;
            let mut models = Fake {
                there: true,
                ..Fake::default()
            };
            let mut kept = Kept::new();
            walk_at(&e, &Purpose::Viewport, &input, 0, &mut kept, &mut models);
            let turned = walk_at(&e, &Purpose::Viewport, &input, 1, &mut kept, &mut models);
            assert_eq!(turned.from, Some(Keep::Base), "strength {strength}");
            let mut fresh = Kept::new();
            let made = walk_at(&e, &Purpose::Viewport, &input, 1, &mut fresh, &mut models);
            assert!(
                picture(&turned).data == picture(&made).data,
                "strength {strength}"
            );
            let ((model, plain), (fresh_model, fresh_plain)) = (pair(&kept), pair(&fresh));
            assert!(model.data == fresh_model.data && plain.data == fresh_plain.data);
            let base = kept.picture(Keep::Base).expect("a base");
            assert!(base.data == fresh.picture(Keep::Base).unwrap().data);
            match strength {
                1.0 => assert!(Arc::ptr_eq(base, &model), "the model, shared"),
                0.0 => assert!(Arc::ptr_eq(base, &plain), "the plain, shared"),
                _ => assert!(!Arc::ptr_eq(base, &model) && !Arc::ptr_eq(base, &plain)),
            }
        }
    }

    /// A walk resumed from a turned base still makes its masks: the
    /// masks' tap is turned with the base, not left behind.
    #[test]
    fn a_turned_base_still_makes_the_masks() {
        let input = Input::Raw(frame());
        let mut e = with_subject(edit());
        e.lens.defringe = false;
        let mut models = Fake::default();
        let mut kept = Kept::new();
        walk_at(&e, &Purpose::Viewport, &input, 0, &mut kept, &mut models);
        let turned = walk_at(&e, &Purpose::Viewport, &input, 1, &mut kept, &mut models);
        assert_eq!(turned.from, Some(Keep::Base));
        assert_eq!(models.unmade.len(), 2, "the masks made at each turn");
    }

    #[test]
    fn the_blend_is_linear_and_shares_at_the_ends() {
        let model = Arc::new(WorkingImage::from_data(2, 1, vec![1.0; 6]).unwrap());
        let plain = Arc::new(WorkingImage::from_data(2, 1, vec![0.0; 6]).unwrap());
        assert!(Arc::ptr_eq(&blend(&model, &plain, 1.0, 1.0), &model));
        assert!(Arc::ptr_eq(&blend(&model, &plain, 0.0, 0.0), &plain));
        assert!(Arc::ptr_eq(&blend(&model, &plain, 2.0, 2.0), &model));
        let half = blend(&model, &plain, 0.25, 0.25);
        assert!(half.data.iter().all(|v| (*v - 0.25).abs() < 1e-6));
    }

    /// The per-sample mix the blend was before the chroma had a
    /// strength of its own, its ends included.
    fn one_strength(model: &WorkingImage, plain: &WorkingImage, s: f32) -> Vec<f32> {
        if s >= 1.0 {
            return model.data.clone();
        }
        let mut out = plain.data.clone();
        for (o, m) in out.iter_mut().zip(&model.data) {
            *o += (m - *o) * s;
        }
        out
    }

    /// A pair of noisy pictures, the same scene apart.
    fn noisy_pair(w: usize, h: usize) -> (Arc<WorkingImage>, Arc<WorkingImage>) {
        let mut seed = 0x9e37_79b9_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let plain: Vec<f32> = (0..w * h * 3).map(|_| next()).collect();
        let model: Vec<f32> = (0..w * h * 3).map(|_| next()).collect();
        (
            Arc::new(WorkingImage::from_data(w, h, model).unwrap()),
            Arc::new(WorkingImage::from_data(w, h, plain).unwrap()),
        )
    }

    #[test]
    fn equal_strengths_blend_as_one_did_bit_for_bit() {
        let (model, plain) = noisy_pair(16, 8);
        for s in [0.0f32, 0.05, 0.25, 0.41, 0.5, 0.9, 1.0] {
            let both = blend(&model, &plain, s, s);
            assert!(both.data == one_strength(&model, &plain, s), "strength {s}");
        }
    }

    /// A picture of several of the pool's blocks and a part of one
    /// blends as one pass over it would, bit for bit, at either path.
    #[test]
    fn the_blend_in_blocks_is_the_blend_in_one_pass() {
        let (model, plain) = noisy_pair(301, 167);
        for (s, c) in [(0.41f32, 0.41f32), (0.41, 1.0), (0.8, 0.2)] {
            let k = s - c;
            let mut one = plain.data.clone();
            for (o, m) in one
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(model.data.as_chunks::<3>().0)
            {
                let d = [m[0] - o[0], m[1] - o[1], m[2] - o[2]];
                let y = k * (LUMA[0] * d[0] + LUMA[1] * d[1] + LUMA[2] * d[2]);
                for (o, d) in o.iter_mut().zip(d) {
                    *o += if s == c { d * s } else { c * d + y };
                }
            }
            let out = blend(&model, &plain, s, c);
            assert_eq!((out.width, out.height), (301, 167));
            assert!(out.data == one, "luma {s}, chroma {c}");
        }
    }

    #[test]
    fn the_chroma_and_the_luminance_blend_apart() {
        let lum = |px: &[f32; 3]| LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2];
        let (model, plain) = noisy_pair(16, 8);
        // Chroma whole, luminance at 0.41: each pixel's luminance is
        // the plain's taken 0.41 of the way, its color the model's.
        let out = blend(&model, &plain, 0.41, 1.0);
        for ((o, m), p) in out
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(model.data.as_chunks::<3>().0)
            .zip(plain.data.as_chunks::<3>().0)
        {
            let y = lum(p) + (lum(m) - lum(p)) * 0.41;
            assert!((lum(o) - y).abs() < 1e-5);
            for i in 0..3 {
                assert!(((o[i] - lum(o)) - (m[i] - lum(m))).abs() < 1e-5);
            }
        }
        // And the other way: the luminance whole, the plain's color.
        let out = blend(&model, &plain, 1.0, 0.0);
        for ((o, m), p) in out
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(model.data.as_chunks::<3>().0)
            .zip(plain.data.as_chunks::<3>().0)
        {
            assert!((lum(o) - lum(m)).abs() < 1e-5);
            for i in 0..3 {
                assert!(((o[i] - lum(o)) - (p[i] - lum(p))).abs() < 1e-5);
            }
        }
        // A grey change has no chroma: the chroma's strength leaves it.
        let grey = Arc::new(WorkingImage::from_data(1, 1, vec![0.6; 3]).unwrap());
        let dark = Arc::new(WorkingImage::from_data(1, 1, vec![0.2; 3]).unwrap());
        let out = blend(&grey, &dark, 0.5, 0.0);
        assert!(out.data.iter().all(|v| (*v - 0.4).abs() < 1e-6));
    }

    /// The fill print's tolerances, measured: the largest relative move
    /// of any block's mean ([`crate::ai::print_distance`]) under five
    /// fills' windows, between the CPU's base and the device's (the
    /// rounding a fill must survive), between the base and the base
    /// under the smallest edits a user makes (one mired of white
    /// balance, one step of the lens's distortion, one of exposure),
    /// and between the full develop's and the reduced develop's.
    /// `GREYCARD_PRINT_RAW` names a raw to measure on; the engine's
    /// test frame otherwise. Run it on lavapipe.
    #[test]
    #[ignore = "a measurement, printed: run on lavapipe, GREYCARD_PRINT_RAW naming a raw"]
    fn the_fill_print_measured() {
        use greycard_edit::retouch::{Method, Patch};
        type Prints = Vec<Vec<[u16; 3]>>;
        /// Each fill's print of the picture it would be made from;
        /// none made, so every one sees the base.
        struct Printer(Prints);
        impl Models for Printer {
            fn can_denoise(&mut self, m: &'static greycard_ai::Model) -> Result<(), NoLearned> {
                NoModels.can_denoise(m)
            }
            fn denoise(
                &mut self,
                m: &'static greycard_ai::Model,
                f: &RawFrame,
                p: &Prepared,
            ) -> Result<Vec<f32>, NoLearned> {
                NoModels.denoise(m, f, p)
            }
            fn fill(
                &mut self,
                _: &Patch,
                region: &Region,
                before: &WorkingImage,
            ) -> Option<crate::ai::FillValues> {
                self.0.push(crate::ai::fill_print(
                    region,
                    before,
                    before.width,
                    before.height,
                    1,
                ));
                None
            }
            fn fill_read(
                &mut self,
                patch: &Patch,
                _: &Region,
                picture: &WorkingImage,
                factor: usize,
                full: (usize, usize),
                _: Option<&crate::shown::Shown>,
            ) -> Option<crate::ai::FillValues> {
                let region = patch.region(full.0, full.1)?;
                self.0.push(crate::ai::fill_print(
                    &region, picture, full.0, full.1, factor,
                ));
                None
            }
            fn could_fill_more(&mut self, _: &Retouch, _: &WorkingImage) -> bool {
                false
            }
            fn rasters(
                &mut self,
                how: crate::stages::Masks,
                base: &Arc<WorkingImage>,
                patched: Option<Patched<'_>>,
                meta: &Meta,
            ) -> Rasters {
                NoModels.rasters(how, base, patched, meta)
            }
        }
        let Some(mut gpu) = device() else {
            return;
        };
        let input = match std::env::var_os("GREYCARD_PRINT_RAW") {
            Some(path) => Input::Raw(Arc::new(
                greycard_core::decode::decode_path_in_turn(std::path::Path::new(&path))
                    .expect("the raw decodes"),
            )),
            None => Input::Raw(frame_of(640, 480, [1.0, 1.0])),
        };
        let mut base = Edit {
            white_balance: greycard_edit::WhiteBalance::Custom {
                temperature: 5000.0,
                tint: 0.0,
            },
            ..Edit::default()
        };
        base.retouch.enabled = true;
        for (i, at) in [[0.3, 0.3], [0.7, 0.3], [0.5, 0.5], [0.3, 0.7], [0.7, 0.7]]
            .into_iter()
            .enumerate()
        {
            base.retouch.patches.push(Patch {
                id: i as u64 + 1,
                method: Method::Fill,
                points: vec![at],
                radius: 0.03,
                remove: true,
                ..Default::default()
            });
        }
        let prints = |edit: &Edit, purpose: &Purpose, gpu: &mut Option<greycard_gpu::Context>| {
            let steps = stages::stages(edit, purpose, &input.facts(0), None);
            let plan = plan(&steps, purpose, gpu.is_some());
            let mut printer = Printer(Vec::new());
            let walked = walk(
                &steps,
                &plan,
                &input,
                &mut Kept::new(),
                &mut printer,
                gpu,
                &NoHold,
            )
            .expect("walks");
            (printer.0, walked.places.contains(&Place::Gpu))
        };
        let export = Purpose::Export(Box::default());
        let distance = |a: &Prints, b: &Prints| {
            assert_eq!(a.len(), b.len());
            a.iter()
                .zip(b)
                .map(|(a, b)| crate::ai::print_distance(a, b))
                .fold(0.0f32, f32::max)
        };
        let (cpu, _) = prints(&base, &export, &mut None);
        let (device, on_device) = prints(&base, &export, &mut gpu);
        assert!(on_device, "the device ran some of the walk");
        let (again, _) = prints(&base, &export, &mut None);
        let edited = |change: &dyn Fn(&mut Edit)| {
            let mut e = base.clone();
            change(&mut e);
            prints(&e, &export, &mut None).0
        };
        let mired = edited(&|e| {
            e.white_balance = greycard_edit::WhiteBalance::Custom {
                temperature: 1.0 / (1.0 / 5000.0 - 1e-6),
                tint: 0.0,
            }
        });
        let lens = edited(&|e| e.lens.manual = 0.005);
        let exposure = edited(&|e| e.light.exposure = 0.1);
        // Where the device walk ran each stage, and how far its
        // pictures under the windows are from the CPU's, pixel by pixel.
        {
            let steps = stages::stages(&base, &export, &input.facts(0), None);
            let plan = plan(&steps, &export, true);
            let on: Vec<&str> = steps
                .steps
                .iter()
                .zip(&plan)
                .filter_map(|(s, p)| match s {
                    Step::Op(stage) if *p == Place::Gpu => Some(stage.name()),
                    _ => None,
                })
                .collect();
            eprintln!("on the device: {on:?}");
        }
        let (reduced, _) = prints(&base, &Purpose::Reduced, &mut None);
        let spread = |a: &Prints, b: &Prints| {
            let mut all: Vec<f32> = a
                .iter()
                .zip(b)
                .flat_map(|(a, b)| a.iter().zip(b))
                .flat_map(|(a, b)| a.iter().zip(b))
                .filter(|(a, b)| **a != u16::MAX && **b != u16::MAX)
                .map(|(&a, &b)| crate::ai::print_distance(&[[a; 3]], &[[b; 3]]))
                .collect();
            all.sort_by(f32::total_cmp);
            let q = |f: f64| all[((all.len() - 1) as f64 * f) as usize];
            format!(
                "{} values: median {:.5}, 90% {:.5}, 99% {:.5}, max {:.5}",
                all.len(),
                q(0.5),
                q(0.9),
                q(0.99),
                q(1.0)
            )
        };
        let reduced_distance = |full: &Prints| {
            full.iter()
                .zip(&reduced)
                .map(|(a, b)| crate::ai::print_distance(a, b))
                .fold(0.0f32, f32::max)
        };
        eprintln!("CPU against CPU: {:.5}", distance(&cpu, &again));
        eprintln!("CPU against the device: {:.5}", distance(&cpu, &device));
        eprintln!("one mired: {:.5}", distance(&cpu, &mired));
        eprintln!("one lens step: {:.5}", distance(&cpu, &lens));
        eprintln!("an exposure step: {:.5}", distance(&cpu, &exposure));
        eprintln!("reduced against the CPU: {:.5}", reduced_distance(&cpu));
        eprintln!(
            "reduced against the device: {:.5}",
            reduced_distance(&device)
        );
        let reduced_mired = {
            let mut e = base.clone();
            e.white_balance = greycard_edit::WhiteBalance::Custom {
                temperature: 1.0 / (1.0 / 5000.0 - 1e-6),
                tint: 0.0,
            };
            prints(&e, &Purpose::Reduced, &mut None).0
        };
        eprintln!(
            "reduced, one mired against none: {:.5}",
            distance(&reduced, &reduced_mired)
        );
        eprintln!("one mired, spread: {}", spread(&cpu, &mired));
        eprintln!("one lens step, spread: {}", spread(&cpu, &lens));
        let three = edited(&|e| {
            e.white_balance = greycard_edit::WhiteBalance::Custom {
                temperature: 1.0 / (1.0 / 5000.0 - 3e-6),
                tint: 0.0,
            }
        });
        eprintln!("three mired, spread: {}", spread(&cpu, &three));
        eprintln!(
            "reduced against the CPU, spread: {}",
            spread(&cpu, &reduced)
        );
        eprintln!(
            "reduced, one mired, spread: {}",
            spread(&reduced, &reduced_mired)
        );
    }

    mod lens_stage {
        use greycard_core::develop::lens::{self, Distortion, LensCorrection, Vignetting};

        use super::*;

        /// The Sigma 50mm f/1.4 DG HSM | A's vignetting at f/2.8: a
        /// correction that moves no pixel.
        const VIGNETTING: LensCorrection = LensCorrection {
            distortion: None,
            chromatic_aberration: None,
            vignetting: Some(Vignetting {
                k: [-0.3100, -0.1997, 0.2306],
            }),
            radius_scale: 1.0,
            vignetting_scale: 1.0,
            scale: lens::Scale::Auto,
        };

        /// A picture `w` by `h` whose samples differ by pixel and
        /// channel.
        fn picture(w: usize, h: usize) -> WorkingImage {
            let mut image = WorkingImage::new(w, h);
            for (i, v) in image.data.iter_mut().enumerate() {
                *v = 0.1 + (i % 97) as f32 * 0.01;
            }
            image
        }

        /// The picture's bits, so that a NaN or a signed zero counts.
        fn bits(image: &WorkingImage) -> Vec<u32> {
            image.data.iter().map(|v| v.to_bits()).collect()
        }

        /// `corrections` made of `image` one after another by `correct`.
        fn corrected(image: &WorkingImage, corrections: &[LensCorrection]) -> WorkingImage {
            corrections
                .iter()
                .fold(image.clone(), |image, c| lens::correct(&image, c).0)
        }

        #[test]
        fn a_picture_nothing_else_holds_is_vignetted_where_it_lies() {
            // One correction: after two, a copy could land where the
            // freed picture was and pass for it.
            let corrections = [VIGNETTING];
            let want = corrected(&picture(97, 61), &corrections);
            let image = Arc::new(picture(97, 61));
            let at = image.data.as_ptr();
            let out = lens_working(image, &corrections);
            assert_eq!(out.data.as_ptr(), at);
            assert_eq!(bits(&out), bits(&want));
        }

        #[test]
        fn a_picture_held_twice_is_corrected_into_a_new_one_and_left_as_it_was() {
            let moving = LensCorrection {
                distortion: Some(Distortion::Poly3 { k1: -0.05 }),
                ..VIGNETTING
            };
            assert!(moving.moves() && !VIGNETTING.moves());
            for first in [VIGNETTING, moving] {
                let corrections = [first, VIGNETTING];
                let image = Arc::new(picture(97, 61));
                // The second holder, as the kept pair holds the learned
                // denoiser's picture at full strength.
                let kept = Arc::clone(&image);
                let before = bits(&kept);
                let want = corrected(&kept, &corrections);
                let out = lens_working(image, &corrections);
                assert!(!Arc::ptr_eq(&out, &kept));
                assert_eq!(Arc::strong_count(&kept), 1);
                assert_eq!(bits(&kept), before);
                assert_eq!(bits(&out), bits(&want));
            }
        }

        #[test]
        fn a_frame_in_camera_space_is_vignetted_where_it_lies() {
            // One correction, as in the first test: after two, a copy
            // could land where the freed frame was and pass for it.
            let corrections = [VIGNETTING];
            let want = corrected(&picture(97, 61), &corrections);
            let mut rgb = picture(97, 61).data;
            let at = rgb.as_ptr();
            lens_in_camera(&mut rgb, 97, 61, &corrections);
            assert_eq!(rgb.as_ptr(), at);
            assert_eq!(
                rgb.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                bits(&want)
            );
        }
    }
}
