//! The engine on its own thread: decodes and develops, one job at a
//! time, the newest develop winning. Thumbnails are made beside it,
//! on a pool of their own (`thumbpool`).

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use greycard_core::CameraProfile;
use greycard_core::color::{as_shot_temp_tint, profile_from_frame};
use greycard_core::develop::dehaze::DehazeStats;
use greycard_core::develop::local_contrast::LocalContrastStats;
use greycard_core::develop::sharpen::SharpenStats;
use greycard_core::develop::{DemosaicMethod, DevelopSettings, Prepared, develop};
use greycard_core::image::WorkingImage;
use greycard_core::picture::{Opened, Picture, decode_picture_path_for, is_picture_path};
use greycard_core::raw::{Shot, ShotSummary};
use greycard_library::thumbs::{Tag, Thumb, Thumbs};

mod ahead;
#[cfg(test)]
mod ahead_tests;
mod base;
mod decode;
mod depth;
#[cfg(test)]
mod depth_tests;
mod develop;
#[cfg(test)]
mod drag_tests;
mod edges;
#[cfg(test)]
mod edges_tests;
mod engine;
mod export;
#[cfg(test)]
mod fill_aside_tests;
#[cfg(test)]
mod film_drag_tests;
#[cfg(test)]
mod film_keep_tests;
mod handle;
mod held;
#[cfg(test)]
mod held_tests;
#[cfg(test)]
mod highlight_rounds;
mod keep;
mod let_go;
mod masks;
mod merge_memory;
#[cfg(test)]
mod merge_memory_tests;
// One measurement, read from /proc: Linux only, its helpers with it.
#[cfg(all(test, target_os = "linux"))]
mod memory_tests;
#[cfg(test)]
mod pan_tests;
mod prefetch;
#[cfg(test)]
mod render_gate;
#[cfg(test)]
mod samples;
mod seen;
#[cfg(test)]
mod seen_tests;
#[cfg(test)]
mod settle_tests;
mod shelf;
#[cfg(test)]
mod stop_tests;
mod supersede;
#[cfg(test)]
pub(crate) mod tests;
mod thumbs;
mod unified;
mod writer;

#[cfg(test)]
use self::decode::open;
#[cfg(test)]
use self::develop::develop_job;
use self::{
    base::{FrameKept, KeptMaskPicture, Stages, WorkerModels, spent, timed, window_steps},
    decode::{kept_open, lens_report, open_told, timed_open},
    develop::{Round, develop_aside, develop_round},
    engine::{left_out_of, left_out_words, run},
    export::{Written, export_open, export_other, seeded, walk_for_export},
    held::{Held, develop_held},
    keep::keep_open,
    masks::{MasksMade, learned_masks, masks_for, person_on},
    thumbs::{cached_thumbnail_noting, thumb_lookup},
};

pub use self::base::{cached, run_tiling};
pub(crate) use self::base::{learned_failure, network};
pub use self::merge_memory::MergeMemory;
#[cfg(any(test, feature = "testing"))]
pub use self::prefetch::{behind_prefetch, claim};
pub use self::thumbs::{
    THUMB_RECIPE, THUMB_WIDTH, count_thumb_cache, earlier_recipes, thumb_recipe,
};
pub use self::{
    handle::order_thumbnails,
    prefetch::{DEEPEST, Depth, Heading, Neighbor, ReadFirst, RemoteFs, STREAK_FOR_ONE, Side},
    seen::Seen,
    shelf::FileNow,
    thumbs::{file_stat, thumb_key, thumb_tag, thumbnail, thumbnail_of_raw},
};

/// A developed picture for the viewport: half floats for it to
/// upload, or a texture the engine's GPU op already left on the
/// device, the sharpen's mask in its alpha either way.
pub enum Developed {
    Halves(Arc<Halves>),
    Texture(greycard_gpu::wgpu::Texture),
    /// A held slider's picture ([`Job::DevelopHeld`]): a texture on the
    /// device reduced by a whole factor from a develop of `full`, which
    /// it is drawn over the frame of. Never the edit's picture at rest,
    /// nor kept as one: the release's develop takes its place.
    Reduced {
        texture: greycard_gpu::wgpu::Texture,
        full: (u32, u32),
    },
}

/// The size of the develop the picture is of: for one reduced, that of
/// the whole one it stands for.
impl Developed {
    pub fn width(&self) -> u32 {
        match self {
            Developed::Halves(h) => h.width,
            Developed::Texture(t) => t.width(),
            Developed::Reduced { full, .. } => full.0,
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Developed::Halves(h) => h.height,
            Developed::Texture(t) => t.height(),
            Developed::Reduced { full, .. } => full.1,
        }
    }
}

/// The picture the viewport uploads, the render crate's.
pub use greycard_render::halves::Halves;

use greycard_core::RgbSpace;
use greycard_core::raw::RawFrame;
use greycard_edit::brush::Raster;
use greycard_edit::mask::Shape;
use greycard_edit::retouch::Retouch;
use greycard_edit::{Edit, Noise};

use crate::ai::{Ai, DenoiseOn, Key, NoDenoiser, NoFill};
use crate::version_key::Key as Frame;

/// The frame a develop is for: its file, and its version, none for the
/// file's own, as an open of it names them.
pub type DevelopOf = (PathBuf, Option<std::sync::Arc<str>>);

pub enum Job {
    Open {
        path: PathBuf,
        /// The version of the file whose line `edit` is, none for the
        /// file's own: the frame the editor has open, which the pool
        /// leaves to the worker's own develop.
        version: Option<std::sync::Arc<str>>,
        edit: Edit,
        generation: u64,
        /// A raw with no sidecar yet: its learned-denoiser blend is
        /// seeded from the frame's ISO here, where the frame is
        /// decoded anyway, and reported back in `Opened`.
        seed_blend: bool,
        /// The frame's quarter turns clockwise on top of the camera's
        /// orientation tag (`Sidecar::turn`). The worker keeps it
        /// with the open file, so an export does not have to carry
        /// it as well.
        turn: u8,
        /// The window knows the file's mosaic already (its library row,
        /// an open before): no stance is read ahead of the decode.
        stance_known: bool,
        /// The learned shapes whose raster the window would ask for at
        /// once, each with the model its own choice names: read from
        /// the mask cache and answered ahead of the first picture when
        /// made already. One the window would offer a model for, or
        /// wait on, is not here, and is asked for after the picture.
        learned: Vec<(Key, &'static greycard_ai::Model)>,
    },
    Develop {
        edit: Edit,
        generation: u64,
        turn: u8,
        /// The frame it is for, its file and version, as the window had
        /// it current when it sent it: one sent while an open of that
        /// frame still waits becomes that open (`handle::into_slot`).
        /// None for one the worker makes itself.
        of: Option<DevelopOf>,
    },
    /// A develop of the open frame while a slider is held, its long
    /// submissions cut short for the window's frames behind them
    /// ([`crate::walk::Hold::budget`]).
    ///
    /// With a `factor`, for the screen alone, while Texture, Clarity,
    /// Structure, or Dehaze is held at fit: reduced by it
    /// ([`crate::stages::held_factor`]) from what the frame keeps, with
    /// no capture sharpen, and answered with [`Developed::Reduced`].
    /// The window sends the develop itself after it. Where the frame
    /// keeps nothing to start from, or there is no device, it is
    /// that develop, answered as one, as it is with no factor.
    DevelopHeld {
        edit: Edit,
        generation: u64,
        turn: u8,
        /// As a develop's.
        of: Option<DevelopOf>,
        factor: Option<u32>,
    },
    /// Another edit of the open frame developed beside its own, as a
    /// before and after shows it: answered as a develop of
    /// `generation` is, and nothing of the frame's own develop (its
    /// kept points, its base, the develop it last delivered) changes.
    DevelopAside {
        edit: Edit,
        generation: u64,
        turn: u8,
        /// As a develop's.
        of: Option<DevelopOf>,
    },
    /// The next fill of the open frame's develop `generation`, which
    /// landed with fills still to make: queued by the worker itself,
    /// behind any develop asked for, which gives the rest up.
    #[doc(hidden)]
    Fill { generation: u64 },
    /// The whole sharpen of the open frame's develop `generation`,
    /// whose first round sharpened only what the window shows
    /// (`seen`): queued by the worker itself, behind any develop asked
    /// for, which it gives way to.
    #[doc(hidden)]
    Settle { generation: u64 },
    /// The picture of a frame (a file, and the version of it) for the
    /// list's cell `index`: the picture kept of its edit when one is,
    /// else the camera's, made and kept if need be.
    Thumbnail { index: usize, frame: Frame },
    /// A frame's thumbnail from the cache alone, under the key its row
    /// in the index gives (the content hash and the mtime stamp): for
    /// a frame whose file cannot be read, its root being offline. A
    /// miss is a `NoThumbnail`, and nothing is made.
    CachedThumbnail {
        index: usize,
        frame: Frame,
        hash: String,
        stamp: u64,
    },
    /// Write a set of frames, each under its own edit and all under
    /// the set's settings: queued as one export a frame, so a develop
    /// asked for meanwhile goes first between any two of them.
    ExportSet {
        set: Arc<crate::queue::Set>,
        frames: Vec<crate::queue::Frame>,
    },
    /// Frame `index` of a set, as the queue holds it.
    ExportFrame {
        set: Arc<crate::queue::Set>,
        index: usize,
        frame: crate::queue::Frame,
    },
    /// A learned mask's raster for `shape`, the component `key`. For a
    /// shape whose model can be more than one file (Subject), `model`
    /// is the one the panel's `step` already chose — with the
    /// session's declines and the providers record folded in, which
    /// the worker has no way to re-derive on its own; `None` for a
    /// shape whose model is not in question.
    Mask {
        key: Key,
        shape: Shape,
        model: Option<&'static greycard_ai::Model>,
    },
    /// The people on the open picture, as the People model finds them,
    /// for a Part chosen to be picked among: answered with `People`.
    People,
    /// What the Landscape button offers on the open picture, from the
    /// sky's model run once on it: answered with `Landscape`.
    Landscape,
    /// The picture the refined masks of `edit` are made against, for
    /// the open picture's develop `generation` drawn without one: made
    /// from the base in hand, answered with `MaskPicture`.
    MaskPicture { edit: Box<Edit>, generation: u64 },
    /// What the open picture's develop `generation` leaves empty past its
    /// edge, filled to `reach`: made of the picture in hand once its fills
    /// and its whole sharpen are done and the editor is quiet, answered
    /// with `Edges`. `again` for one asked after a failure or a making cut
    /// short, by turning the fill on.
    Edges {
        reach: greycard_render::edges::Reach,
        generation: u64,
        again: bool,
    },
    /// `frame` was saved under `edit` at `turn`: when it is the open
    /// frame and its develop is in hand, the edit's pictures are made
    /// from it and kept (`edited`); when the develop is still to land,
    /// they are made when it does, or when the frame is left with it in
    /// hand. Answered with `EditedKept` once the frame's pictures may
    /// have changed.
    Keep {
        frame: Frame,
        edit: Edit,
        turn: u8,
        /// The frame's ISO from its row, which the learned blend is
        /// judged against in saying whether this is an edit at all.
        iso: crate::edited_pictures::Iso,
        /// The start the frame's line noted (`Sidecar::noted_start`),
        /// which it is judged against with it; none for one begun at
        /// what a frame starts from with no default preset.
        start: Option<Box<Edit>>,
    },
    /// Make the learned masks' rasters of a frame under its line's edit
    /// and put them in the mask cache, so the reduced develop of its
    /// pictures (`reduced`) can read them: the lowest thing the worker
    /// does, taken only when nothing else is queued. Answered with
    /// `EditedKept` so the frame is asked for again.
    MasksFor(Frame),
    /// A person picked on one frame looked for on another the same
    /// People shape reached ("use this person on all"): answered with
    /// `PersonOn`. One a frame, so a develop asked for goes first
    /// between any two.
    PersonOn(Box<PersonJob>),
    /// Fetch a model into the store; on its own thread. `warm`: on a
    /// Mac, Core ML's compile of it is made once it lands
    /// (`ai::warm_core_ml`), for a fetch of every model at once.
    Fetch {
        model: &'static greycard_ai::Model,
        warm: bool,
    },
    /// Fetch Microsoft's CPU-only ONNX Runtime into the store, and load
    /// it; on its own thread.
    FetchRuntime {
        runtime: &'static greycard_ai::Runtime,
    },
    /// Fetch the lens database into its store; on its own thread.
    FetchLenses,
    /// Fetch the film data into its store and read it
    /// (`film_fetch::fetch`); on its own thread, ended by `stop`.
    FetchFilm {
        stop: Arc<std::sync::atomic::AtomicBool>,
    },
    /// The worker's own: a device arrived and nothing else is queued.
    Gpu,
}

impl Job {
    /// What the job is, in a word or two for the log.
    pub fn kind(&self) -> &'static str {
        match self {
            Job::Open { .. } => "an open",
            Job::Develop { .. } => "a develop",
            Job::DevelopHeld { .. } => "a held slider's develop",
            Job::DevelopAside { .. } => "the Original's develop",
            Job::Fill { .. } => "a fill",
            Job::Settle { .. } => "the whole sharpen",
            Job::Thumbnail { .. } | Job::CachedThumbnail { .. } => "a thumbnail",
            Job::ExportSet { .. } | Job::ExportFrame { .. } => "an export",
            Job::Mask { .. } => "a mask",
            Job::People => "finding people",
            Job::Landscape => "the landscape masks",
            Job::MaskPicture { .. } => "the refined masks' picture",
            Job::Edges { .. } => "the crop's corners",
            Job::Keep { .. } => "a save",
            Job::MasksFor(_) => "another frame's masks",
            Job::PersonOn(_) => "a person on another frame",
            Job::Fetch { .. }
            | Job::FetchRuntime { .. }
            | Job::FetchLenses
            | Job::FetchFilm { .. } => "a download",
            Job::Gpu => "the GPU's context",
        }
    }
}

/// A frame to look for a person on ([`Job::PersonOn`]).
#[derive(Debug, Clone)]
pub struct PersonJob {
    /// Which run of "use this person on all" it is of.
    pub batch: u64,
    pub frame: Frame,
    /// The frame's line's edit, and its quarter turns.
    pub edit: Edit,
    pub turn: u8,
    /// The person the shape came to the frame of, which is left where
    /// it is decided alone; none for everyone's.
    pub carried: Option<greycard_edit::mask::Person>,
    /// The person picked on the other frame, and how.
    pub wanted: crate::ai::Picked,
}

/// What the learned denoiser did for a develop.
#[derive(Debug, Clone)]
pub enum LearnedReport {
    /// The edit did not ask for it.
    Off,
    Ran {
        version: String,
        provider: &'static str,
        seconds: f64,
    },
    /// Its answer read back from the disk cache.
    Cached { seconds: f64 },
    /// Its answer from an earlier develop served, blended anew.
    Kept,
    /// The tier is not in the store; the engine's own path stood in.
    Missing(&'static greycard_ai::Model),
    /// It could not run; the engine's own path stood in.
    Failed(String),
    /// The learned denoiser does not take this frame's mosaic (X-Trans):
    /// the edit asked for it, and the develop ran without it. Says why.
    Unavailable(&'static str),
}

/// What the fill model did for a develop's Fill patches, by name.
/// Nothing at all when every fill was kept from an earlier develop.
#[derive(Debug, Clone, Default)]
pub struct FillReport {
    /// Patches made up this develop, and the seconds they took together.
    pub made: Vec<String>,
    pub seconds: f64,
    /// The seconds of the fills whose model ran and failed.
    pub failed_seconds: f64,
    /// Patches left as they were, and the model each waits on: it is
    /// not in the store.
    pub missing: Vec<(String, &'static greycard_ai::Model)>,
    /// Patches the generative remove made, left as they were: this
    /// machine has no WebGPU.
    pub no_gpu: Vec<String>,
    /// The engine each Fill patch applied this develop was made by,
    /// kept or made, by patch id: none when the retouch was kept whole.
    pub engines: Vec<(u64, crate::ai::Engine)>,
    /// Patches left as they were, and why: the model could not run.
    pub failed: Vec<(String, String)>,
    /// Of those, the ones refused for the system's memory before the
    /// model ran ([`crate::ai::NoFill::Memory`]).
    pub no_memory: Vec<String>,
    /// Of those, the ones whose making was cut short, greycard having
    /// ended in it ([`crate::ai::NoFill::CutShort`]).
    pub cut_short: Vec<String>,
    /// Of those, the ones no try again can help on this machine: no
    /// ONNX Runtime and none to fetch, a card whose whole memory is
    /// under the remove's need, or one whose shaders take no 16-bit
    /// floats ([`crate::ai::Ai::never_here`]). The window offers a try
    /// again for the others.
    pub never: Vec<String>,
    /// Of those, the removals refused for the card's memory: the name,
    /// the need, and the card's free memory, bytes, for the window's
    /// word on them; the reason in `failed` is the log's.
    pub short: Vec<(String, u64, u64)>,
    /// Of those, the names of the ones short of memory greycard itself
    /// held, not another program's nor the card's size: the window says
    /// so rather than blame another program.
    pub short_ours: Vec<String>,
    /// Of those, the names of the ones too large for this card at any
    /// size they may run at, refused from the window alone before the
    /// walk ([`crate::ai::NoFill::TooLarge`]): the window says the fill
    /// is too large, with no free figure, since freeing would not help.
    pub too_large: Vec<String>,
    /// The learned shapes and Depth shapes a film's light was read
    /// without, or through the raster before the one asked for: the
    /// film is printed again once each is answered.
    pub film_waits: Vec<crate::ai::Key>,
    /// The regions slow to work out this develop (past a tenth of a
    /// second), by patch name, and the seconds: the develop's line.
    pub regions: Vec<(String, f64)>,
    /// Fill patches left as they were for now, by id: the picture is
    /// delivered first, and the worker makes these after it, one a
    /// develop of the same generation.
    pub pending: Vec<u64>,
    /// The learned highlight fill is still to make: the picture is the
    /// edit's with the fill off, or the last fields standing in under
    /// another white balance, and the worker's next round of the same
    /// generation makes it (notes §719 §3).
    pub highlight_pending: bool,
    /// Whether a stage of the develop read the frame's depth, and how it
    /// stood ([`DepthReport`]).
    pub depth: DepthReport,
    /// The map the lens blur was given, where it was: what the window's
    /// Pick focus reads and Show focus draws.
    pub depth_given: Option<crate::stages::DepthRef>,
}

/// The frame's depth, for a develop whose stage reads it
/// ([`crate::stages::DepthRef`]): read from the cache by the window's
/// develop, made by the worker's round after it.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum DepthReport {
    /// No stage of the develop reads it.
    #[default]
    Off,
    /// The stages had the map.
    Given,
    /// Not in the cache yet: the picture is without what reads it, and
    /// the worker's next round of the same generation makes the map and
    /// walks again from the patched picture.
    Pending,
    /// Not to be had (its model not downloaded, the runtime not here, or
    /// its run failed): the picture is without what reads it, and says
    /// why in the Depth mask's words. Nothing is fetched.
    Missing(String),
}

/// The white balance a develop used: camera gains and the camera to
/// working matrix, rows; and the working-space value its channels
/// clip at, for the auto white balance to leave clipped pixels out.
#[derive(Debug, Clone, Copy)]
pub struct WhiteBase {
    pub gains: [f32; 3],
    pub matrix: [[f32; 3]; 3],
    pub clip: f32,
    /// The same white as a temperature and tint, what a mask's offset
    /// is from; none for a picture already in the working space.
    pub temp_tint: Option<greycard_core::TempTint>,
    /// The white stage's own white and the light it showed the
    /// picture at: a picture's, or a converting Negative's positive.
    /// None where no white stage ran.
    pub picture: Option<(greycard_core::TempTint, greycard_core::TempTint)>,
}

impl WhiteBase {
    /// No gains and no matrix: a picture already in the working space.
    pub const IDENTITY: Self = Self {
        gains: [1.0; 3],
        matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        clip: f32::INFINITY,
        temp_tint: None,
        picture: None,
    };

    /// The white balance `wb`, with channels clipping at `clip`.
    pub fn from(wb: &greycard_core::WhiteBalance, clip: f32) -> Self {
        let cols = wb.matrix_f32();
        Self {
            gains: wb.coefficients_f32(),
            matrix: std::array::from_fn(|r| std::array::from_fn(|c| cols[c][r])),
            clip,
            temp_tint: Some(wb.temp_tint),
            picture: None,
        }
    }
}

/// What the lens database made of a file.
#[derive(Debug, Clone, PartialEq)]
pub enum LensReport {
    /// Nothing read yet: the panel's for a frame picked whose open has
    /// not said, or one that does not develop. Never sent.
    Unread,
    /// No database on this machine.
    NoDatabase,
    /// The file names no lens.
    NoLensName,
    /// The lens is not in the database.
    Unknown(String),
    /// The lens found, whether the body was, whether the profile was
    /// measured on a smaller sensor than the body's, and which
    /// corrections it has for the frame.
    Found {
        lens: String,
        camera: bool,
        smaller_sensor: bool,
        carries: crate::lens::Carries,
    },
}

/// What kind of file is open.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceKind {
    Raw,
    /// A picture that is not a raw: what its samples were taken to be
    /// in, and their depth.
    Picture {
        space: String,
        bits: u8,
    },
}

// `Developed` carries the develop's picture, its guide plane and every
// stat the panel shows, 400 bytes against the next variant's 160; an
// outcome is made a few times a second at most, so the size is not
// worth an indirection.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    Opened {
        generation: u64,
        /// The frame's own white balance as temperature and tint: a
        /// raw's As shot, a picture's own white.
        as_shot: (f64, f64),
        /// The frame and its profile, for the white balance preview;
        /// neither for a picture that is not a raw.
        frame: Option<Arc<RawFrame>>,
        profile: Option<Box<CameraProfile>>,
        /// What the lens database made of it.
        lens: LensReport,
        /// The lenses a picker offers for it.
        lens_options: Vec<crate::lens::LensOption>,
        kind: SourceKind,
        /// What the file says the frame was shot at, for the panel.
        shot: ShotSummary,
        /// When the camera's clock says it was taken, the index's form
        /// (`greycard_library::normalize_taken`): the panel's capture
        /// time line for a frame the library index does not hold.
        taken: Option<String>,
        /// The learned-denoiser blend seeded from the ISO, when the
        /// job asked for one and the file was a raw.
        blend: Option<f32>,
    },
    /// The lenses a picker offers for the open of `generation`, again:
    /// a look at the profile folder behind the open found another list
    /// than the one `Opened` carried.
    LensOptions {
        generation: u64,
        options: Vec<crate::lens::LensOption>,
    },
    Developed {
        generation: u64,
        /// The frame's quarter turns it was developed at, which a
        /// turn pressed since has moved on from until its own lands.
        turn: u8,
        image: Developed,
        /// What the picture is, a raw's scene or a picture already
        /// rendered, which says how the viewport finishes it: the
        /// panel's open frame may be another kind by the time this
        /// is drawn, and the picture keeps its own.
        kind: greycard_render::finish::Source,
        /// The tone equalizer's plane for this develop, for the
        /// viewport's own texture.
        guide: Arc<greycard_render::finish::Guide>,
        /// The bands the masks' Detail is put on from, when a mask
        /// asks for one ([`greycard_render::detail::DetailPlanes`]).
        planes: Option<Arc<greycard_render::detail::DetailPlanes>>,
        white: WhiteBase,
        seconds: f64,
        /// What the local contrast did, when it ran, and where: on
        /// the CPU in so many seconds, on the GPU, or kept from the
        /// last develop. For the tests: the log says it otherwise.
        #[cfg(test)]
        detail: Option<(LocalContrastStats, DetailRan)>,
        /// What the sharpen did, when it ran: its measure, for the
        /// sharpen section.
        sharpen: Option<SharpenStats>,
        /// What the dehaze did, when it ran. For the tests, as
        /// `detail` is.
        #[cfg(test)]
        dehaze: Option<DehazeStats>,
        /// The patches that had no source and were given one here,
        /// each whole, as developed, with the source the engine chose.
        sources: Vec<greycard_edit::retouch::Patch>,
        /// What the learned denoiser did.
        learned: LearnedReport,
        /// What the fill model did.
        fills: FillReport,
        /// A first round that sharpened only what the window showed:
        /// the settle, the whole picture, follows under the same
        /// generation, unless a newer develop takes its place. Not the
        /// edit's picture at rest until then: not kept as its pictures,
        /// nor put back after the Original. So is a held slider's
        /// reduced picture, which the window's next develop follows.
        settles: bool,
    },
    /// Whether the merge of ours just opened, one that keeps its recipe,
    /// can be made again with its frames denoised
    /// ([`crate::merge::can_denoise_again`]): said after its develop,
    /// since it reads the frames.
    MergeAgain {
        path: PathBuf,
        can: bool,
    },
    /// The kind of mosaic of a raw being opened (`None`: it is not a
    /// mosaic), read beside its decode so the demosaic menu is the
    /// file's before its pixels are.
    Mosaic {
        path: PathBuf,
        mosaic: Option<greycard_core::raw::Mosaic>,
    },
    /// The fill model is at work on the patch named, for a develop
    /// still on its way: `made` of the `of` fills the develop had to
    /// make are done. `lesser` where it is a removal LaMa makes
    /// instead, a thin hole in a window past four times the remove's
    /// largest, or a window past it the remove cannot make here
    /// ([`crate::ai::engine_for`], [`crate::ai::Ai::removal_made_by_lama`]),
    /// so the window says so rather than fall back quietly.
    Filling {
        generation: u64,
        name: String,
        made: usize,
        of: usize,
        lesser: bool,
    },
    /// The fill at work for develop `generation` has made `step` of
    /// its `of` steps: the generative remove's UNet calls.
    FillStep {
        generation: u64,
        step: usize,
        of: usize,
    },
    /// A frame's thumbnail, with the frame it was made for: the list
    /// may have changed under it, so the index alone is not enough.
    /// `size` is the long edge it was asked for, which the grid uses
    /// to tell a picture it has outgrown from one it has not.
    /// `cached` when it came from the thumbnail cache, and `seconds`
    /// what the worker spent on it, for the folder's account in the
    /// log. `picture` is what it is of, the camera's or the edit's, and
    /// whether the edit's are on their way or failed: the tile's marks.
    /// `began` is when the worker took the job up, so the window tells
    /// an answer to its latest ask from one to an ask before it.
    Thumbnail {
        index: usize,
        frame: Frame,
        size: u32,
        width: u32,
        height: u32,
        rgb: Vec<u8>,
        cached: bool,
        seconds: f64,
        began: std::time::Instant,
        picture: crate::edited_pictures::Picture,
    },
    /// A frame no thumbnail could be made of, so the folder's count
    /// still closes. `began` as a `Thumbnail`'s.
    NoThumbnail {
        index: usize,
        frame: Frame,
        began: std::time::Instant,
    },
    /// Thumbnails and `NoThumbnail`s waiting in the pool's outbox, for
    /// a worker made with [`Worker::batched`]: one of these for as
    /// many as the threads finish before the window takes them in.
    Thumbnails(crate::thumbpool::Batch),
    Failed {
        generation: u64,
        message: String,
    },
    /// Frame `index` of a set is begun; `name` is the name it is
    /// asked to be written under.
    SetFrameStarted {
        set: Arc<crate::queue::Set>,
        index: usize,
        name: String,
    },
    /// What came of frame `index` of a set.
    SetFrameDone {
        set: Arc<crate::queue::Set>,
        index: usize,
        source: PathBuf,
        /// The edit the frame was written under: the one asked for,
        /// its learned blend seeded from the ISO when the frame's was
        /// still to be seeded.
        edit: Edit,
        /// The id of the version the frame was, none for the file's
        /// own line: the export is recorded on that line.
        version: Option<String>,
        done: crate::queue::Done,
    },
    /// The set's last frame is done with, whichever way.
    SetDone {
        set: Arc<crate::queue::Set>,
        tally: crate::queue::Tally,
    },
    /// A learned mask made (or found made) for `shape` at `key`, on
    /// `file`, the picture open when it was made.
    Mask {
        key: Key,
        shape: Shape,
        file: Option<PathBuf>,
        raster: Arc<Raster>,
        /// The provider that ran it; none when it was cached.
        provider: Option<&'static str>,
        seconds: f64,
        /// What the status line says instead: a Sky shape on a frame
        /// with no sky; a Part whose person is not settled.
        note: Option<String>,
        /// A Part made empty, its person not settled on this picture.
        part: Option<crate::ai::Unresolved>,
    },
    /// An Object's mask with SAM's edge, as far as it is while Subject
    /// draws the finer one: to show until its `Mask` or `MaskFailed`,
    /// which still comes.
    MaskSoFar {
        key: Key,
        shape: Shape,
        file: Option<PathBuf>,
        raster: Arc<Raster>,
        /// All that was asked for is in it, but for that edge. One that is
        /// not may have less in it than the mask last made there.
        whole: bool,
    },
    /// Mask generation failed for `shape` at `key` on `file` (`None` if no
    /// frame was open).
    MaskFailed {
        key: Key,
        shape: Shape,
        file: Option<PathBuf>,
        message: String,
    },
    /// The frame's depth map made (or found made), asked for by the
    /// Depth shape at `key`, on `file`, the picture open when it was
    /// made: every Depth shape on the frame reads it.
    Depth {
        key: Key,
        file: Option<PathBuf>,
        map: Arc<greycard_edit::brush::Raster16>,
        /// What of the edit it was made for: the window draws it only on
        /// a copy that wants the same.
        made_for: crate::ai::DepthFor,
        /// The provider that ran it; none when it was cached.
        provider: Option<&'static str>,
        seconds: f64,
    },
    /// A learned mask of `file`, the picture open, runs on the CPU, the
    /// card short of it once the engine let go of what it could: the
    /// mask at `key`, or the People or Landscape model (none). `status`
    /// is the line the parts' runs on the CPU say
    /// ([`crate::ai::part_on_cpu`]), said before the run.
    MaskOnCpu {
        key: Option<Key>,
        file: Option<PathBuf>,
        status: &'static str,
    },
    /// The people on the open picture, `file`, for a Part to be
    /// picked among; or why they could not be found.
    People {
        file: Option<PathBuf>,
        people: Result<(Vec<crate::ai::Candidate>, &'static str, f64), String>,
    },
    /// What came of a person looked for on `frame`, for run `batch` of
    /// "use this person on all"; or why they could not be looked for.
    PersonOn {
        batch: u64,
        frame: Frame,
        found: Result<crate::ai::PersonOn, String>,
    },
    /// What the Landscape button offers on the open picture, `file`,
    /// the largest first, with the provider and the seconds; or why it
    /// could not be found.
    Landscape {
        file: Option<PathBuf>,
        offers: Result<(Vec<greycard_ai::landscape::Offer>, &'static str, f64), String>,
    },
    /// The picture the refined masks are made against, for the develop
    /// `generation` asked with (`Job::MaskPicture`); none with no base
    /// in hand.
    MaskPicture {
        generation: u64,
        picture: Option<Arc<greycard_render::refine::MaskPicture>>,
    },
    /// What lies past the edge of the develop `generation`'s picture, to
    /// `reach` (`Job::Edges`), or why it is left empty.
    /// [`crate::ai::NoFill::GivenUp`] for one something else asked for
    /// was ahead of: to be asked for again, if it is still wanted.
    Edges {
        generation: u64,
        reach: greycard_render::edges::Reach,
        edges: Result<Arc<greycard_render::edges::Edges>, crate::ai::NoFill>,
    },
    /// A file of a model (or of the runtime) coming: its bytes so far
    /// and in all, zero when the server did not say.
    Fetching {
        name: &'static str,
        file: &'static str,
        done: u64,
        total: u64,
    },
    Fetched {
        model: &'static greycard_ai::Model,
    },
    /// Microsoft's CPU-only ONNX Runtime arrived and is loaded: the AI
    /// features are on, on the CPU.
    RuntimeFetched {
        runtime: &'static greycard_ai::Runtime,
    },
    /// Microsoft's CPU-only ONNX Runtime arrived whole and cannot be
    /// used: it would not load here. The line says so, not that the
    /// download failed.
    RuntimeUnusable {
        /// The runtime's registry id.
        id: &'static str,
        message: String,
    },
    FetchFailed {
        /// The model's registry id.
        id: &'static str,
        name: &'static str,
        message: String,
    },
    LensesFetching {
        done: u64,
        total: u64,
    },
    /// The lens database arrived and the worker has it.
    LensesFetched,
    LensesFetchFailed {
        message: String,
    },
    /// The film data coming: its bytes so far and in all.
    FilmFetching {
        done: u64,
        total: u64,
    },
    /// The film data arrived and reads: `film::pack` has it.
    FilmFetched,
    /// The film data did not come, or was stopped, and nothing of it
    /// was kept as a pack.
    FilmFetchFailed {
        message: String,
        stopped: bool,
    },
    /// The pictures `frame` shows in the strip, the grid and the loupe
    /// may have changed: its edit's were kept, or its edit was reset or
    /// left without them, or they were found not to be made. Its cell
    /// asks for its picture again.
    EditedKept {
        frame: Frame,
    },
    /// A frame's reduced develop did not produce a picture: failed
    /// (`error: Some(...)`) or left aside (`error: None`, e.g. missing
    /// model).
    EditedFailed {
        frame: Frame,
        error: Option<String>,
    },
    /// The thumbnails' pool is making pictures the cache did not have
    /// (camera thumbnails, local previews, the edit's pictures): how
    /// many are left, or that it has nothing left in hand.
    Making(crate::thumbpool::Making),
    /// The masks of frames not open (`Job::MasksFor`): how many frames
    /// still wait on theirs, the one in hand among them, and whether
    /// they are held back, a frame being open in the editor or a
    /// develop or a save asked for. Said as the worker takes a frame
    /// up and as it puts one down; no frames once the last is made.
    MasksWaiting {
        frames: usize,
        held: bool,
    },
}

impl Queue {
    /// `generation`, an open's as the window sent it, as the worker has
    /// it now: the develop's it was folded into, if it was.
    fn folded_to(&self, generation: u64) -> u64 {
        match self.folded {
            Some((from, to)) if from == generation => to,
            _ => generation,
        }
    }

    /// The open sent at `old` lands at `to` now, a develop of its frame
    /// folded into it: its neighbors are retagged to `to`, and the
    /// window, which knows them by the generation it sent the open at,
    /// is answered as under `to` (`Worker::neighbors_again`).
    fn open_folded(&mut self, old: u64, to: u64) {
        let from = self
            .folded
            .filter(|&(_, at)| at == old)
            .map_or(old, |(from, _)| from);
        self.folded = Some((from, to));
        if let Some(n) = self.neighbors.as_mut()
            && n.generation == old
        {
            n.generation = to;
        }
    }

    /// A develop of the frame `path`, `version` waiting in the slot,
    /// taken out of it for the open of that frame the worker is in the
    /// middle of: its edit, generation, and turn, the open landing at
    /// that generation from `old` (`handle::into_slot`, for an open
    /// still waiting). Anything else waiting stays.
    fn take_develop_of(
        &mut self,
        path: &std::path::Path,
        version: &Option<Arc<str>>,
        old: u64,
    ) -> Option<(Edit, u64, u8)> {
        if !self
            .develop
            .as_ref()
            .is_some_and(|job| handle::develops(job, path, version))
        {
            return None;
        }
        let taken = match self.develop.take() {
            Some(
                Job::Develop {
                    edit,
                    generation,
                    turn,
                    ..
                }
                | Job::DevelopHeld {
                    edit,
                    generation,
                    turn,
                    ..
                }
                | Job::DevelopAside {
                    edit,
                    generation,
                    turn,
                    ..
                },
            ) => (edit, generation, turn),
            _ => unreachable!("a develop of the frame, just seen"),
        };
        self.open_folded(old, taken.1);
        Some(taken)
    }
}

#[derive(Default)]
struct Queue {
    /// A lens database fetched since the worker read its own, for it
    /// to take up before its next develop, with its name
    /// ([`crate::edited_pictures::lens_database`]).
    lenses: Option<(Arc<greycard_lens::Database>, String)>,
    /// The open frame's body and shot, for the window to have the
    /// profile folder looked at again behind it.
    lens_look: Option<engine::LensLook>,
    /// The editor's device and queue, handed over once the window has
    /// them, for the engine's GPU ops to run on: the picture they
    /// leave is then the viewport's without a copy.
    gpu: Option<(greycard_gpu::wgpu::Device, greycard_gpu::wgpu::Queue)>,
    /// The window's side of the card, handed over once, for a removal
    /// still short once the engine let go of what it can
    /// (`Worker::set_window_card`).
    window_card: Option<Arc<dyn crate::ai::WindowCard>>,
    /// A context built by whoever holds the device (the command line's
    /// export, on a device of its own), taken as it is.
    context: Option<greycard_gpu::Context>,
    /// The window's device was lost (`Worker::gpu_lost_teller`): the engine's
    /// ops go to the CPU, and with `Some(true)` the develop on screen is
    /// made again there; `Some(false)` when the editor is about to
    /// start again, which develops it anew.
    gpu_lost: Option<bool>,
    /// The window's check of what a folder is on, handed over for the
    /// prefetch's reads of the neighbors' sidecars (`Worker::set_remote_check`).
    remote_check: Option<prefetch::RemoteFs>,
    /// How many checks were handed over, and the last: for a test of
    /// the window's wiring.
    #[cfg(any(test, feature = "testing"))]
    remote_checks_by_test: (usize, Option<prefetch::RemoteFs>),
    /// Merges short of the machine's memory, for the worker to let go of
    /// what it can make again ([`MergeMemory`]).
    merge_asks: std::collections::VecDeque<merge_memory::Ask>,
    /// How many merges under way were let have the editor's memory: no
    /// neighbor is prefetched into it.
    merges_hold: usize,
    /// The newest open or develop; an older one still queued is dropped.
    develop: Option<Job>,
    /// What the worker's thread is on, by `Job::kind`, and since when:
    /// none while it waits for work (`Worker::doing`).
    doing: Option<(&'static str, std::time::Instant)>,
    /// What the window shows of the open frame (`Worker::set_seen`),
    /// which a develop's first round sharpens alone.
    seen: Option<Seen>,
    /// Masks wanted, the newest shape for a key replacing an older,
    /// with the model chosen for a learned shape that needs one
    /// picked (Subject; `None` for a shape whose model is not in
    /// question, Object among them, which always wants SAM), and the
    /// file each is of: an ask of a frame since left is let go, never
    /// made on the frame opened after it.
    masks: std::collections::VecDeque<masks::Wanted>,
    /// The file of the last open the window sent: the frame a mask it
    /// asks for after it is of.
    opening: Option<PathBuf>,
    /// The masks a develop's new base asks for, moved to `masks` once
    /// the develops have been quiet a while (`masks::Settling`).
    settling: Option<masks::Settling>,
    /// The people on the open picture are wanted (`Job::People`).
    people: bool,
    /// What the Landscape button offers is wanted (`Job::Landscape`).
    landscape: bool,
    /// The refined masks' picture is wanted (`Job::MaskPicture`), the
    /// newest ask replacing an older.
    mask_picture: Option<Job>,
    /// The crop's corners are wanted filled (`Job::Edges`), the newest
    /// ask replacing an older.
    edges: Option<Job>,
    /// The saves of the open frame (`Job::Keep`), the newest a frame,
    /// taken ahead of a develop or an open queued after them, so a frame
    /// left at once still has its picture in hand when its save is seen.
    keeps: std::collections::VecDeque<Job>,
    exports: std::collections::VecDeque<Job>,
    /// Frames whose learned masks the reduced develop found missing
    /// from the mask cache (`Job::MasksFor`): made here, behind
    /// everything else, since each is a decode and a model run.
    masks_for: std::collections::VecDeque<Frame>,
    /// Frames to look for a person picked on another on
    /// (`Job::PersonOn`), behind the open frame's own masks and the
    /// exports.
    people_on: std::collections::VecDeque<Job>,
    /// A Subject model arrived since the one loaded, if any: drop it,
    /// so the next Subject mask picks up the new file rather than the
    /// one already running.
    forget_subject: bool,
    /// The models' folder is about to move: every model session the
    /// worker holds is dropped, so fewer of the old folder's files are
    /// held open while their copies replace them.
    drop_sessions: bool,
    /// Fill patches, by id, whose failure is let go, so the next develop
    /// asks their model again: the window's try again from a row, with
    /// the file it was pressed on, so one of a frame since left is let
    /// go rather than let go of a failure of the frame opened after.
    fills_again: Vec<(u64, Option<PathBuf>)>,
    /// A model arrived in the store: the learned masks whose second run
    /// failed are asked for again (`Ai::retry_fallbacks`).
    models_arrived: bool,
    /// The editor is leaving: finish what is in hand and stop, so the
    /// engine's GPU context is dropped on this thread rather than
    /// under a process that is already on its way out.
    stopping: bool,
    /// The frames beside the one opened last, whose bases are made
    /// onto the shelf when nothing else is asked for (`prefetch`).
    neighbors: Option<prefetch::Neighbors>,
    /// The generation and the file of the last open whose develop
    /// landed, as the worker has it: what neighbors sent again for the
    /// frame open (`Worker::neighbors_again`) are for.
    landed: Option<(u64, PathBuf)>,
    /// A develop folded into a waiting open (`handle::into_slot`): the
    /// generation the window sent the open at, and the one it lands at
    /// now. Until the next open, neighbors the window sends under the
    /// first are taken as under the second.
    folded: Option<(u64, u64)>,
    /// Files whose edit changed without an open of them, with the edit
    /// now when the window has it: their shelved bases that no open
    /// would take are let go (`Worker::edit_changed`).
    edits_changed: Vec<(PathBuf, Option<FileNow>)>,
    /// The open frame's fills made with no model, of this value
    /// (`Ai::fill_by_test`): for a test of the rounds.
    #[cfg(any(test, feature = "testing"))]
    fill_by_test: Option<f32>,
    /// The removals made by a test's own remove, an export's too: for a
    /// test of one put aside.
    #[cfg(test)]
    remove_by_test: Option<engine::RemoveByTest>,
    /// The open frame's depth made with no model, by this stand-in
    /// (`Ai::depth_by_test`): for a test of the depth's rounds.
    #[cfg(test)]
    depth_by_test: Option<fn(&greycard_ai::Rgb8) -> greycard_ai::depth::Raw>,
    /// The patient waits the worker had slept by the end of each export
    /// frame, in order (`crate::ai::waits_by_test`).
    #[cfg(test)]
    waits_by_test: Vec<usize>,
    /// The shelf's budget, as a test has it, for a shelf made anew.
    #[cfg(test)]
    shelf_by_test: Option<(shelf::Budget, Option<shelf::Machine>)>,
    /// Where a test has the shelf give what it lets go of.
    #[cfg(test)]
    let_go_by_test: Option<let_go::LetGo<shelf::Gone>>,
    /// A develop a test sends as a fill round asks its hold first, as
    /// the window would send one while the round runs.
    #[cfg(test)]
    develop_on_fill_ask: Option<Job>,
    /// A request a test sends as a window's first round asks its hold
    /// at the stage named, as the window would send one while it runs.
    #[cfg(test)]
    newer_at_by_test: Option<(&'static str, Job)>,
    /// The stages a window's first round gave way at, for a test.
    #[cfg(test)]
    gave_way_by_test: Vec<&'static str>,
    /// What the window shows, as a test has it moved when the settle
    /// asks its hold first.
    #[cfg(test)]
    seen_on_settle_ask: Option<Seen>,
    /// The card's free memory, and what its sessions give back when
    /// dropped, as a test has them (`Ai::free_memory_by_test`).
    #[cfg(test)]
    free_by_test: Option<(u64, u64)>,
    /// What LaMa answers everywhere, for a test (`Ai::fill_by_test`).
    #[cfg(test)]
    lama_by_test: Option<f32>,
    /// Bytes of the card a test's window holds (`Ai::held_by_test`).
    #[cfg(test)]
    held_by_test: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// The machine's free memory as an export's hand-off reads it, as a
    /// test has it (`writer::room_beside`): none to read the machine's.
    #[cfg(test)]
    export_free_by_test: Option<Option<u64>>,
    /// What the worker's other models give back each time the card is
    /// given back across them, as a test has it.
    #[cfg(test)]
    elsewhere_by_test: u64,
    /// How many times the worker gave the card back, for a test.
    #[cfg(test)]
    gave_back_by_test: usize,
    /// The machine the worker reads for the remove's room, as a test
    /// has it, in place of the adapter's word, the maker, and the
    /// machine's memory.
    #[cfg(test)]
    here_by_test: Option<unified::Here>,
    /// What the system could give without swapping, as a test has it.
    #[cfg(test)]
    available_by_test: Option<u64>,
    /// How many fills had begun at each give-back on unified memory
    /// that let anything go, for a test.
    #[cfg(test)]
    unified_gave_by_test: Vec<usize>,
    /// The frame landed (its develop delivered) at each of those
    /// give-backs, for a test: a give-back before the next frame's
    /// develop does not see that frame landed.
    #[cfg(test)]
    unified_gave_landed_by_test: Vec<Option<u64>>,
    /// A UNet held for a queue of fills, as a test has it
    /// (`Ai::unet_by_test`).
    #[cfg(test)]
    unet_by_test: Option<(usize, u64)>,
    /// A test's denoiser in the open frame's models, its tiling, and the
    /// disk cache its answers go in.
    #[cfg(test)]
    denoiser_by_test: Option<(
        crate::ai::DenoiserByTest,
        greycard_ai::denoise::Tiling,
        greycard_ai::DenoiseCache,
    )>,
    /// Which of the worker's other models a test has it hold: those of a
    /// person looked for, of a set, and of the masks of frames not open.
    #[cfg(test)]
    others_by_test: Option<[bool; 3]>,
    /// Each of the open frame's fills begun, by name, and the side it
    /// ran at, for a test.
    #[cfg(test)]
    ran_at_by_test: Vec<(String, usize)>,
    /// Each room lent for a develop or a mask of the open frame, for a
    /// test.
    #[cfg(test)]
    rooms_lent_by_test: Vec<crate::memory::Beside>,
    /// The room each of the open frame's removals was fitted to, for a
    /// test.
    #[cfg(test)]
    rooms_by_test: Vec<Option<u64>>,
    /// What the open frame's fills let go of the card, as a test has
    /// it for a worker with no device.
    #[cfg(test)]
    fills_release_by_test: Option<engine::FillsReleaseByTest>,
    /// A card release was still set on the open frame's models between
    /// two jobs, for a test.
    #[cfg(test)]
    release_left_by_test: bool,
    /// The models' store, and the mask cache beside it, the open
    /// frame's masks are read from and made with, as a test has them.
    #[cfg(any(test, feature = "testing"))]
    models_by_test: Option<greycard_ai::Store>,
    /// The learned denoiser a prefetch asks, in place of the worker's.
    #[cfg(test)]
    denoises_by_test: Option<Box<dyn DenoisesByTest>>,
    /// The next open holds once its file is read, before what it read
    /// is said: it tells the first, then waits on the second.
    #[cfg(test)]
    open_held_by_test: Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
    /// Where the next open panics, as a test has it.
    #[cfg(test)]
    open_panics_by_test: Option<OpenPanic>,
    /// The next settle fails as a walk that errs does, its base left
    /// as it was, without walking, and this ask for the refined masks'
    /// picture comes in as it runs.
    #[cfg(test)]
    settle_fails_by_test: Option<Job>,
}

/// A test's learned denoiser for the neighbors
/// ([`ahead::Denoises`]), told whether a run is allowed before each
/// prefetch.
#[cfg(test)]
trait DenoisesByTest: ahead::Denoises + Send {
    fn may_run(&mut self, run: bool);
}

/// Where a test has an open panic: in the read of its file, once it
/// has read it and taken in any develop asked meanwhile, or last of all
/// before the file is the worker's, the frame left on the shelf.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum OpenPanic {
    Reading,
    Landing,
    Taking,
}

/// The words a job that panicked fails with: the window's, for the
/// open that panicked as for any other job.
fn panicked(message: &str) -> String {
    format!("the worker panicked: {message}")
}

pub type Deliver = Arc<dyn Fn(Outcome) + Send + Sync>;

/// How long the editor waits on its way out for the worker to finish
/// what it is in the middle of. A develop is a second or two; a job
/// that outlasts this is left where it is, which is what leaving did
/// before there was any waiting at all.
pub const LEAVING: std::time::Duration = std::time::Duration::from_secs(5);

/// The thumbnail cache on disk, shared between the worker, which
/// reads and writes it, and the settings sheet, which counts and
/// clears it. `None` until the editor hands one over, and in tests.
pub type ThumbCache = Arc<Mutex<Option<Thumbs>>>;

/// The thumbnail cache's caps as last set, shared with the threads
/// that apply them.
pub type ThumbCaps = Arc<Mutex<Option<(u64, u64)>>>;

pub struct Worker {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    deliver: Deliver,
    /// The worker's thread, until it is joined on the way out.
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    thumbs: ThumbCache,
    /// The cache's two caps in bytes, thumbnails' then previews', as
    /// last handed over or set: what the settings sheet shows without
    /// waiting on the cache's lock, which a count or an eviction holds
    /// for seconds. `None` while there is no cache.
    caps: ThumbCaps,
    /// The thumbnails' pool and the reduced develops, none for a
    /// worker with no background side (headless export).
    background: Option<Arc<Background>>,
    /// The local previews the pool makes behind the thumbnails, in
    /// the same cache.
    previews: Arc<crate::previews::Previews>,
    /// Which frames show their edit, and the pictures made from it, in
    /// the same cache (`edited`).
    edited: Arc<crate::edited_pictures::Edited>,
    /// The masks' and the vignette's light the last develop sent of the
    /// open frame prints its film with ([`Worker::film_light_sent`]).
    film_light: Mutex<Option<greycard_edit::FilmLight>>,
}

/// The worker's background side: the thumbnails' own threads, shared
/// with the worker's thread, which holds them back while a develop
/// runs, and the reduced develops of the edit's pictures they run
/// (`reduced`). A window's worker has one; headless export's has none,
/// so it starts no thread it would leave idle.
pub struct Background {
    pool: Arc<crate::thumbpool::Pool>,
    reducer: Arc<crate::reduced::Reducer>,
}

impl crate::walk::Hold for Background {
    /// While a develop runs, the pool begins no thumbnail
    /// ([`engine::during_develop`]); after it, all its threads may.
    fn hold(&self, on: bool) {
        let threads = self.pool.threads();
        self.pool.set_limit(if on {
            engine::during_develop(threads)
        } else {
            threads
        });
    }
}

/// A save of the open frame's edit, waiting on the worker for the
/// develop it is the picture of (`Job::Keep`).
struct Keep {
    frame: Frame,
    edit: Edit,
    turn: u8,
    iso: crate::edited_pictures::Iso,
    start: Option<Box<Edit>>,
}

/// The develop the viewport shows, as a texture the engine's GPU ops
/// left on the device, with the edit and the turn it was made under:
/// held until the next develop begins, so a save of the open frame can
/// read a reduced copy of it back for the pictures kept of its edit.
struct ShownTexture {
    edit: Edit,
    turn: u8,
    /// The develop's generation, for a develop again of the same.
    generation: u64,
    texture: greycard_gpu::wgpu::Texture,
    /// What the develop left out of what the edit asked for
    /// ([`left_out_of`]): a picture without it is not kept.
    left_out: Vec<String>,
    /// Sharpened only as far as the window shows, the settle still to
    /// come: not the edit's picture, and not kept as it.
    quick: bool,
}

impl ShownTexture {
    /// The texture a develop's outcome carries, for `edit` at `turn`,
    /// from `base`.
    fn of(edit: &Edit, turn: u8, outcome: &Outcome, base: Option<&FrameKept>) -> Option<Self> {
        match outcome {
            Outcome::Developed {
                image: Developed::Texture(texture),
                generation,
                ..
            } => Some(Self {
                edit: edit.clone(),
                turn,
                generation: *generation,
                texture: texture.clone(),
                left_out: left_out_of(outcome, base),
                quick: false,
            }),
            _ => None,
        }
    }
}

/// What the worker holds of the open frame that the edit's pictures
/// can be made from.
struct InHand<'a> {
    opened: Option<&'a std::path::Path>,
    /// The open file as it was before its decode, which the base in
    /// hand was made from.
    file: Option<&'a shelf::FileKey>,
    shown: Option<&'a ShownTexture>,
    base: Option<&'a mut FrameKept>,
    gpu: Option<&'a greycard_gpu::Context>,
    /// The lens database the frame's list reads.
    lenses: Option<&'a greycard_lens::Database>,
}

/// A frame developed once on the CPU, as an export of a frame that is
/// not open develops it, and finished as often as asked: the camera
/// match's develop, which finishes each frame at two exposures.
/// Everything the walk does before the finish (the lens, the retouch,
/// the detail, the sharpen) is in `image`, with what the finish reads
/// beside it made under the develop's edit; the finish under another
/// edit of the same develop is [`FrameDevelop::finish`].
pub struct FrameDevelop {
    image: Arc<WorkingImage>,
    input: crate::finish::FinishInput,
    /// The lift the frame gives a new edit of it
    /// (`greycard_edit::baseline::FrameStart::of_frame`: its capture's
    /// and its DNG's own `BaselineExposure`'s), carried into the finish
    /// by the camera match and baseline measures.
    lift: Option<f32>,
    /// What of the develop's edit was left out, said with each finish.
    left_out: Vec<String>,
}

impl FrameDevelop {
    /// Open the raw at `path` and walk it under `edit` through the
    /// export's list to the finish, with the lens database for the lens
    /// corrections: the export's own develop, with no GPU and no
    /// learned denoiser's cache.
    pub fn develop(
        path: &std::path::Path,
        edit: &Edit,
        lenses: Option<&greycard_lens::Database>,
    ) -> Result<FrameDevelop, String> {
        let (input, _) = timed_open(path).map_err(|e| format!("{e:#}"))?;
        let Input::Raw(ref raw) = input else {
            return Err("not a raw".into());
        };
        let lift = greycard_edit::baseline::FrameStart::of_frame(raw).lift;
        let mut ai = Ai::new();
        let deliver: Deliver = Arc::new(|_| {});
        let (image, input, left_out) = walk_for_export(
            input.walked(),
            edit,
            0,
            &mut WorkerModels::new(&mut ai, None, &deliver, 0),
            lenses,
            &greycard_render::export::Settings::default(),
            &mut crate::walk::Kept::new(),
            &mut None,
        )?;
        // Its pictures are laid over the camera's JPEG or another
        // editor's export of the whole frame (the camera match, the
        // measures): framed by the edit's own crop alone, never by the
        // camera's frame.
        let input = crate::finish::FinishInput {
            camera: None,
            ..input
        };
        Ok(FrameDevelop {
            image,
            input,
            lift,
            left_out,
        })
    }

    /// What the finish reads beside the picture, for a test that changes
    /// it.
    #[cfg(test)]
    pub(crate) fn finish_input(&self) -> crate::finish::FinishInput {
        self.input.clone()
    }

    /// The developed picture before its finish, in the working space:
    /// for a test that renders it another way.
    #[cfg(test)]
    pub(crate) fn image(&self) -> &WorkingImage {
        &self.image
    }

    /// A picture standing in for a develop, with no base: for a test
    /// of the finish.
    #[cfg(any(test, feature = "testing"))]
    pub fn of_image(image: WorkingImage) -> FrameDevelop {
        let source = (image.width as u32, image.height as u32);
        FrameDevelop {
            image: Arc::new(image),
            input: crate::finish::FinishInput {
                source,
                full: source,
                guide: None,
                planes: None,
                rasters: Default::default(),
                white: None,
                clip_level: f32::INFINITY,
                kind: Default::default(),
                camera: None,
                eight_bit: false,
                own_curve: None,
                edges: None,
            },
            lift: None,
            left_out: Vec::new(),
        }
    }

    /// Set the frame's capture lift on a synthetic develop, for tests.
    #[cfg(test)]
    pub(crate) fn with_lift(mut self, stops: Option<f32>) -> Self {
        self.lift = greycard_edit::baseline::lift(stops);
        self
    }

    /// What the finish is handed: a raw's develop and its body's
    /// baseline, as the export finishes it.
    pub fn source(&self) -> greycard_render::finish::Source {
        self.input.kind
    }

    /// The stops the frame lifts its meant brightness by
    /// (`greycard_edit::baseline::FrameStart::of_frame`).
    pub fn lift(&self) -> Option<f32> {
        self.lift
    }

    /// The bytes the developed picture holds.
    pub(crate) fn bytes(&self) -> u64 {
        std::mem::size_of_val(self.image.data.as_slice()) as u64
    }

    /// Reduce the developed picture once in linear light to `long_edge`,
    /// using the same filter [`Self::finish`] uses for `settings.long_edge`.
    /// Callers that finish one develop at several exposures at that edge
    /// avoid repeating the full-size resize on each pass. Nothing
    /// changes when the picture already fits.
    ///
    /// The finish places masks and reads the guide by the source's
    /// size, so the source becomes the reduced picture's. The guide
    /// plane's cells and the masks' detail bands were made on the
    /// full-size develop and cannot be carried to the reduced grid, so
    /// they go: a tone shift then reads each pixel's own luminance, as
    /// it does where no plane was made, and a mask's detail is left
    /// out. The full develop's size (`full`) stays what it was, as it
    /// does for a binned develop.
    pub(crate) fn fit_long_edge(&mut self, long_edge: u32) {
        let Some(fitted) = greycard_render::export::fit(&self.image, Some(long_edge)) else {
            return;
        };
        self.input.source = (fitted.width as u32, fitted.height as u32);
        self.input.guide = None;
        self.input.planes = None;
        self.image = Arc::new(fitted);
    }

    /// The developed picture finished under `edit` (whose develop is
    /// the one this was made under) and `settings`, as an export
    /// finishes it, or refused as an export refuses a frame too large
    /// to hold.
    pub fn finish(
        &mut self,
        edit: &Edit,
        settings: &greycard_render::export::Settings,
    ) -> Result<greycard_render::export::Rendered, greycard_render::geometry::TooLarge> {
        for item in &self.left_out {
            tracing::warn!("{item}");
        }
        crate::finish::render(&self.image, edit, &self.input, settings)
    }

    /// What the finish would be handed for `edit` and `settings`,
    /// before any pixel goes through it ([`greycard_render::export::Scene`]),
    /// or refused for a frame too large to hold.
    pub fn scene(
        &self,
        edit: &Edit,
        settings: &greycard_render::export::Settings,
    ) -> Result<greycard_render::export::Scene, greycard_render::geometry::TooLarge> {
        let framed;
        let (w, h) = (self.image.width as f32, self.image.height as f32);
        let image: &WorkingImage = if edit.geometry.is_identity_on(w, h, self.input.camera) {
            &self.image
        } else {
            framed = greycard_render::geometry::apply(&self.image, &edit.geometry)?;
            &framed
        };
        Ok(greycard_render::export::scene_framed(
            image,
            edit,
            self.input.source,
            settings,
            self.input.guide.as_deref(),
        ))
    }
}

/// Who a job's panic is reported to: the outcome the UI is waiting
/// on for that job, when it is waiting on one.
#[derive(Debug, Clone, PartialEq)]
enum Blame {
    Develop(u64),
    Mask {
        key: Key,
        shape: Shape,
        file: Option<PathBuf>,
    },
    People,
    Landscape,
    PersonOn(u64, Frame),
    Edges(u64, greycard_render::edges::Reach),
    Nobody,
}

impl Blame {
    fn of(job: &Job, opened: Option<&std::path::Path>) -> Self {
        match job {
            Job::Open { generation, .. }
            | Job::Develop { generation, .. }
            | Job::DevelopHeld { generation, .. }
            | Job::DevelopAside { generation, .. }
            | Job::Fill { generation }
            | Job::Settle { generation } => Blame::Develop(*generation),
            // A frame of a set is caught where it runs, and counted
            // there as the set's failure.
            Job::ExportSet { .. } | Job::ExportFrame { .. } => Blame::Nobody,
            Job::Mask { key, shape, .. } => Blame::Mask {
                key: *key,
                shape: shape.clone(),
                file: opened.map(std::path::Path::to_path_buf),
            },
            Job::People => Blame::People,
            Job::Landscape => Blame::Landscape,
            Job::Edges {
                generation, reach, ..
            } => Blame::Edges(*generation, *reach),
            Job::PersonOn(job) => Blame::PersonOn(job.batch, job.frame.clone()),
            Job::Thumbnail { .. }
            | Job::CachedThumbnail { .. }
            | Job::Fetch { .. }
            | Job::FetchRuntime { .. }
            | Job::FetchLenses
            | Job::FetchFilm { .. }
            | Job::Gpu
            | Job::MasksFor(_)
            | Job::MaskPicture { .. }
            | Job::Keep { .. } => Blame::Nobody,
        }
    }

    fn outcome(self, message: String) -> Option<Outcome> {
        let message = panicked(&message);
        Some(match self {
            Blame::Develop(generation) => Outcome::Failed {
                generation,
                message,
            },
            Blame::Mask { key, shape, file } => Outcome::MaskFailed {
                key,
                shape,
                file,
                message,
            },
            Blame::People => Outcome::People {
                file: None,
                people: Err(message),
            },
            Blame::Landscape => Outcome::Landscape {
                file: None,
                offers: Err(message),
            },
            Blame::PersonOn(batch, frame) => Outcome::PersonOn {
                batch,
                frame,
                found: Err(message),
            },
            Blame::Edges(generation, reach) => Outcome::Edges {
                generation,
                reach,
                edges: Err(crate::ai::NoFill::Failed(message)),
            },
            Blame::Nobody => return None,
        })
    }
}

/// Whether a panic's message is wgpu's for a lost device: what it
/// panics with when a wait, or a buffer it maps for itself, meets one.
pub fn says_lost(message: &str) -> bool {
    message.contains("device is lost")
}

/// A panic's message, the GPU crate's.
pub use greycard_gpu::panic_message;

pub use crate::stages::quarters;

/// The open file: a raw to develop, or a picture already in the
/// working space (its image taken out of its record, so the base
/// shares it rather than copying it).
#[derive(Clone)]
enum Input {
    Raw(Arc<RawFrame>),
    Picture {
        image: Arc<WorkingImage>,
        meta: Arc<Picture>,
    },
}

impl Input {
    /// The file as a walk takes it, sharing its picture.
    fn walked(&self) -> crate::walk::Input {
        match self {
            Input::Raw(f) => crate::walk::Input::Raw(f.clone()),
            Input::Picture { image, meta } => crate::walk::Input::Picture {
                image: image.clone(),
                meta: meta.clone(),
            },
        }
    }

    /// Whether the file is the sensor's data rather than a rendered
    /// picture.
    fn is_raw(&self) -> bool {
        matches!(self, Input::Raw(_))
    }

    /// What the file says of its body and its lens.
    fn identity(&self) -> (&str, &str, &Shot) {
        match self {
            Input::Raw(f) => (&f.make, &f.model, &f.shot),
            Input::Picture { meta, .. } => (&meta.make, &meta.model, &meta.shot),
        }
    }
}

/// Where a develop's local contrast ran: on the CPU, in so many
/// seconds; on the GPU, where the time to submit is not the time it
/// takes, so none is given (as for the sharpen); or not in this
/// develop, the picture after it kept from the last.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DetailRan {
    Cpu(f64),
    Gpu,
    Kept,
}

#[cfg(test)]
mod reduced_check;
