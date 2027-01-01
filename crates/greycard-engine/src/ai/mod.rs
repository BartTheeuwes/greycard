//! The learned masks, on the worker: the models, the preview they see,
//! and the rasters they made. A mask is made once for a shape and kept
//! until the shape or the base it was made from changes, or another
//! file is opened. Made rasters are also kept on disk, keyed by the
//! base's print (`mask_base`: the file, what made the base, the turn,
//! and the size), the model, and the shape, so opening a file again or
//! exporting it does not run the model again, and the viewport and an
//! export read one raster; so are made fills, beside them.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use greycard_ai::fill::Window;
use greycard_ai::landscape::{self, Offer, Scene};
use greycard_ai::sam::Embedding;
use greycard_ai::sam3::{self, Choice, Encodings, Picture, Presets, Sam3};
use greycard_ai::sky;
#[cfg(any(test, feature = "testing"))]
use greycard_ai::sky::Prior;
use greycard_ai::{
    Denoiser, Fill, Model, Prompt, Provider, REMOVE, REMOVE_FAST, Remove, Rgb8, Rgbf, SAM, SAM3,
    SKY, Sam, Sky, Store, Subject,
};
use greycard_core::develop::noise;
use greycard_core::develop::retouch::Region;
use greycard_core::image::WorkingImage;
use greycard_edit::Edit;
use greycard_edit::retouch::FillChoice;
// The learned rasters' stages, by version, in the disk cache's keys
// below: the develop key takes the same in for an edit with such a
// mask, so the pictures kept of it are made again too.
use greycard_edit::brush::{RASTER_WIDTH, Raster, WIDE_RASTER_WIDTH, raster_height, raster_width};
use greycard_edit::key::{
    LANDSCAPE_PIPELINE, OBJECT_PIPELINE, PART_PIPELINE, PERSON_EDGE, SKY_PIPELINE,
};
use greycard_edit::mask::Shape;
use greycard_edit::retouch::{Patch, Retouch};

mod card;
mod depth;
mod edges;
mod fill;
mod fill_disk;
mod fill_mark;
mod mattes;
mod memory;
mod merge_room;
mod models;
mod object;
mod parts;
mod rasters;
#[cfg(test)]
pub(crate) mod test_support;
mod unified;

pub use card::*;
pub use depth::*;
pub use edges::*;
pub use fill::*;
pub use fill_disk::*;
pub use fill_mark::let_go_of_fill_marks;
pub use mattes::*;
pub use memory::*;
pub use models::*;
pub use object::OnTheWay;
pub use parts::*;
pub use rasters::*;
pub use unified::*;

pub use crate::mask_base::{Base, Print};

/// A learned component: its adjustment's id and its index in the mask.
pub type Key = (u64, usize);

pub use crate::stages::prompted;

/// Each window's crop key by the window and the picture's size
/// ([`Ai::hidden_key`]).
type HiddenKeys = HashMap<(Window, (usize, usize)), Option<u64>>;

/// The long side of the preview the models see.
const PREVIEW: u32 = 2048;

pub struct Ai {
    store: Option<Store>,
    /// Whether `store` is the user's, looked at again when the user
    /// chooses another folder ([`Ai::follow_user_store`]); a test's is
    /// its own. The choice it was read at.
    follows_user: bool,
    store_seen: u64,
    /// Where the made rasters and fills are kept on disk: the cache's,
    /// wherever the models are.
    masks_root: Option<PathBuf>,
    /// The open file, for the disk cache's key.
    file: Option<PathBuf>,
    providers: Vec<Provider>,
    subject: Option<Subject>,
    sam: Option<Sam>,
    sky: Option<Sky>,
    /// The sky's prior and the landscape's groups of base develop
    /// `stamp`, from one model run and one labeling, kept like the
    /// embedding: a pick on a Sky shape decodes again without running
    /// it, and the Landscape button, a Sky and every Landscape shape on
    /// the picture share it.
    scene: Option<(u64, Scene, Provider)>,
    /// The found sky Foliage is cut by, of base develop `stamp` at a
    /// raster size, or none where the sky's gate finds no sky.
    sky_cut: Option<SkyCut>,
    /// What the last Sky raster took, stage by stage.
    pub last_sky: Option<SkyReport>,
    fill: Option<Fill>,
    /// The generative remove, loaded at the first Fill patch it makes.
    remove: Option<Remove>,
    /// More fills of the open picture are queued behind the next one:
    /// the remove keeps its UNet open across them ([`Ai::fills_queued`]).
    fills_queued: bool,
    /// What is free of the machine's memory beside the editor for the
    /// window's fills now, as the worker reckons it
    /// ([`Ai::set_fill_room`]): on unified memory the remove's way is
    /// fitted to it, the other models' guards count it, and the shelf's
    /// bases are let go for it. None outside a round of the window's
    /// fills and, on unified memory, the open frame's develops and masks.
    fill_room: Option<crate::memory::Beside>,
    /// What the system could give without swapping as a round of the
    /// window's fills began ([`Ai::set_fill_available`]): on unified
    /// memory off Apple's hardware no removal is fitted past it, read
    /// at each round, never held from the remove's load.
    fill_available: Option<u64>,
    /// The open frame's learned pair, and its bytes, lent for a learned
    /// mask on unified memory ([`Ai::lend_pair`]): the first to go for a
    /// model short of room ([`Ai::fit_shared`]).
    pair_lent: Option<(crate::walk::DroppedPair, u64)>,
    /// The worker's other models (a set's, the masks' of frames not
    /// open, a person's looked for), lent for a round of the window's
    /// fills ([`Ai::lend_others`]): idle on the worker's thread while it
    /// runs, so what keeps ONNX Runtime's context alive is read and let
    /// go across them.
    lent: Vec<Option<Ai>>,
    /// Holders of WebGPU sessions on other threads, behind their own
    /// locks ([`Elsewhere`]): the thumbnails' reducer.
    elsewhere: Vec<std::sync::Arc<dyn Elsewhere>>,
    /// Lets the oldest bases of the shelf of frames left go, for so many
    /// bytes at least: how many went and their bytes. The worker's, for
    /// a round of the window's fills.
    shelf_let_go: Option<ShelfLetGo>,
    /// A removal ran since the remove's sessions were last let go
    /// ([`give_back_unified`]): LaMa's fills and fills kept do not count.
    removes_ran: bool,
    /// The learned denoiser loaded, by its model's id: one at a time,
    /// since each holds the GPU's memory.
    denoiser: Option<(&'static str, Denoiser)>,
    /// The tier of that denoiser when it was loaded without its fp16
    /// file for Core ML, which the store may yet fetch: loaded again
    /// once the file is here ([`Ai::denoiser`]).
    awaiting_fp16: Option<&'static str>,
    /// Fills made, by patch id and seed, with the patch, the window,
    /// the picture's print, and the engine each was made for: a seed's
    /// fill is kept when "Another" moves the patch on to the next, so
    /// undo is free. Each
    /// is kept on disk too (`fill_path`), so opening the file again
    /// does not run the model again; a failure is kept here alone.
    fills: HashMap<(u64, u32), FillMade>,
    /// Fills whose model ran and failed or was refused, by patch id and
    /// seed, with the patch, the window and why: not run again for the
    /// open file, where each develop would wait on it again, until the
    /// patch or its seed changes.
    failed: HashMap<(u64, u32), FillFailed>,
    /// Each Fill patch's window and depth ([`window_for`]), by patch
    /// id, with the patch and the picture's size they were found for:
    /// finding them reads the whole region, which a stroke across the
    /// frame makes about the frame.
    windows: HashMap<u64, (Patch, (usize, usize), Window, f32)>,
    /// What the crop shows of the open file's picture where it may
    /// reach a Fill's window, as the last walk's retouch had it
    /// ([`Ai::set_shown`]).
    shown: Option<crate::shown::Shown>,
    /// The strips of the corners' canvas not made yet while one before
    /// them is ([`Ai::edges`]): hidden from its fill as what the crop
    /// hides is. Empty at any other time.
    unmade: Vec<Window>,
    /// [`Ai::hidden_key`] of each window and picture size asked under
    /// [`Ai::shown`], let go when the crop changes: working one out
    /// reads every pixel of the window against the outline, and a
    /// develop asks for each Fill's several times.
    hidden_keys: std::sync::Mutex<HiddenKeys>,
    /// Each fill refused for the card's memory, by patch id, with the
    /// patch, its window, the card's free memory then, the need, why,
    /// and whether the rest was greycard's own ([`Holder::Editor`]): neither
    /// counted ahead nor asked of the card again by a develop
    /// ([`Ai::still_refused`]) until something changes, so a fill the
    /// card stays short of does not bring a fill round, and a
    /// give-back, on every develop.
    refused: HashMap<u64, (Patch, Window, u64, u64, String, bool)>,
    /// The last let-go for an op of the develop that left the card short
    /// of it all the same ([`Ai::give_back_for_op`]).
    op_unhelped: Option<card::Unhelped>,
    /// Removals of a window run at 1024 refused at 1024, by patch id,
    /// with the patch and its window, before the card was given back
    /// across the worker's models ([`Ai::card_given_back`]).
    short_at_1024: HashMap<u64, (Patch, Window)>,
    /// Those refused at 1024 with the card given back across the
    /// worker's models since: the full way at 1024 gone, each is asked
    /// again and runs at 512 where 1024 is still short
    /// ([`Ai::room_for_remove`]).
    due_at_512: HashMap<u64, (Patch, Window)>,
    /// Removals past four times the remove's side ([`fill::past_four`])
    /// LaMa makes in this process, by patch id, with the patch and its
    /// window: the remove failed on it, or the card was short of it when
    /// asked. Made by LaMa, as before the remove took such windows, and
    /// not asked of the remove again until the file is opened again.
    lama_past_four: HashMap<u64, (Patch, Window)>,
    /// LaMa's fills read from disk for removals past four times the
    /// remove's side, which the remove now makes here
    /// ([`Ai::fill_from_disk`]): shown while it makes them
    /// ([`Ai::stand_in`]), and served where the card is short of it
    /// when asked, so nothing is made again for it.
    superseded: HashMap<(u64, u32), FillMade>,
    /// Whether a removal at 1024 short of the card runs at 512 at once
    /// ([`Ai::set_fill_fallback`]).
    fill_fallback: bool,
    /// The preview of base develop `stamp`, and its luma.
    preview: Option<(u64, Rgb8, Vec<f32>)>,
    /// The open frame's own render's curve (`walk::Meta::own_curve`),
    /// which the preview is finished under where the edit asks for the
    /// file's own render, as the window finishes it ([`Ai::frame_curve`]).
    own_curve: Option<Arc<greycard_core::tone_curve::ToneCurve>>,
    embedding: Option<(u64, Embedding)>,
    /// The Object masks' views of the open picture, the whole of it and
    /// crops, with their embeddings (`greycard_ai::object`). The whole
    /// one is not `embedding`, which a Sky reads: that one is sampled a
    /// point a pixel, and a Sky's outline would move with it.
    object_views: greycard_ai::object::Views<Embedding>,
    /// The People model and its phrase table, loaded on the first part.
    sam3: Option<Sam3>,
    presets: Option<Presets>,
    /// The People model's encodings of base develop `stamp`: the
    /// preview's and its crops', dropped with the preview.
    encodings: Encodings,
    /// The people on the preview of base develop `stamp`, found once
    /// for every part and pick made on it.
    people: Option<(u64, Vec<sam3::Person>)>,
    /// What the People model sees of base develop `stamp` made at
    /// `turn`: the picture under no edit at all and turned back to the
    /// camera's own orientation, and its luma. Look-neutral and
    /// unturned, so a person's signature does not move with the
    /// exposure, the look or a turn (`PartsView`).
    parts_view: Option<PartsView>,
    /// The open file's content hash (greycard-library's), the name a
    /// Part's person records the picture they were picked on by.
    picture: Option<(PathBuf, Option<String>)>,
    /// What has been made, by component and the base's turn, with the
    /// shape it was made for and the print of the base it was made
    /// from ([`crate::mask_base::print`]).
    cache: HashMap<(Key, u8), (Shape, Print, Arc<Raster>)>,
    /// The print of the base the raster being made or read is of, set
    /// by each way in with its base: its size names the disk slot, and
    /// its hash the raster in it.
    print: Print,
    /// What has been made again on the retouched picture, by component
    /// and the base's turn, with the shape and the print of the patches
    /// it was made under ([`Retouched::print_over`]), and the base's
    /// print.
    retouched: HashMap<(Key, u8), Remade>,
    /// What the open frame's panel was last given for each component:
    /// the shape, the model asked with, and the print of the Fill
    /// patches over it, none when none is, and the print of the base it
    /// was made from. A develop whose retouch or base changes either
    /// print asks for it again ([`Ai::to_ask_again`]).
    given: HashMap<Key, Given>,
    /// The raster itself, and the turn it is at: what the panel draws
    /// that component with until another is given, and so what a film's
    /// light is read through meanwhile ([`Ai::film_raster`]).
    given_rasters: HashMap<Key, (u8, Shape, Arc<Raster>)>,
    /// The components whose second run on the retouched picture failed
    /// and were given the base's raster: tried again when a model
    /// arrives ([`Ai::retry_fallbacks`]), since the failure may be one.
    fell_back: std::collections::HashSet<Key>,
    /// The print a raster is being made again under: hashed into its
    /// disk slot, so it is kept apart from the base's.
    salt: Option<u64>,
    /// The last depth map made or read, by its key ([`Ai::depth_map`]):
    /// one for every Depth shape on the frame.
    depth: Option<depth::KeptDepth>,
    /// The model's answer last made or read, in half floats, and its
    /// disparity, by the map's key ([`Ai::depth_answer_cached`]): what a
    /// develop stage that reads the depth is given. Under 2 MB at the
    /// model's 504 px, beside a frame's hundreds. With it, whether it is
    /// on disk: a Depth mask's run holds it unwritten until a develop
    /// asks for it.
    depth_answer: Option<(depth::KeptAnswer, bool)>,
    /// A develop's depth whose making failed, by its key, and why: not
    /// made again for the open frame until the key moves
    /// ([`Ai::develop_depth_missing`]), so the window's rounds end.
    /// With whether it was the card's room, twice in one round: that
    /// one goes when a later give-back frees the card
    /// ([`Ai::depth_card_freed`]).
    depth_failed: Option<(Print, String, bool)>,
    /// The AF area of a file at a turn, as fractions of its develop's
    /// frame, read from its head once (`depth::af_area`) against a map
    /// of the shape whose aspect's bits it holds: what a lens blur's
    /// Auto focus is found at.
    depth_af: Option<(PathBuf, u8, u32, Option<[f32; 4]>)>,
    /// The depth model's session, held for an export set alone
    /// ([`Ai::set_patience`]); the window's runs let it go.
    depth_session: Option<greycard_ai::Depth>,
    /// The lens database the depth picture is corrected with, loaded
    /// at its first use.
    depth_lenses: Option<(Option<String>, Option<Arc<greycard_lens::Database>>)>,
    /// The depth model's session held while the thumbnails' masks are
    /// made frame after frame ([`Ai::keep_depth`]).
    depth_kept: bool,
    /// The depth model's session was loaded for Core ML without its
    /// fp16 file, which is fetched after the model: loaded again once
    /// the file is here, as a denoiser tier is (`awaiting_fp16`).
    depth_awaiting_fp16: bool,
    /// The key and fills of the map last given to the window
    /// ([`Ai::gave_depth`]): what a develop's map is stale against.
    depth_given: Option<(Print, Option<u64>)>,
    /// The test's stand-in counts as loaded until it would be let go.
    #[cfg(any(test, feature = "testing"))]
    depth_test_loaded: bool,
    /// How many times the depth model was loaded: for a test.
    #[cfg(any(test, feature = "testing"))]
    depth_loads: usize,
    /// A depth map made with no model, from the model's picture, at
    /// the model's own scale, near 0 and far 1: for a test of when the
    /// map is made and what reads it.
    #[cfg(any(test, feature = "testing"))]
    pub depth_by_test: Option<fn(&Rgb8) -> greycard_ai::depth::Raw>,
    /// How many times the depth model, or the test's stand-in, ran.
    #[cfg(any(test, feature = "testing"))]
    depth_runs: usize,
    /// How many of the stand-in's next runs are refused for the card's
    /// room: for a test.
    #[cfg(any(test, feature = "testing"))]
    pub depth_short_by_test: usize,
    /// The retouched picture's kept work while the base's is in the
    /// fields, and the other way round while a shape is made again.
    other_side: Side,
    /// Whether made rasters and fills are kept on disk (`cached_path`,
    /// `fill_path`); never for a test that runs the models.
    disk: bool,
    /// Whether a denoiser tier's file for Core ML is fetched in the
    /// background when the store lacks it ([`fetch_core_ml_quietly`]);
    /// never in a test build.
    quiet_fetch: bool,
    /// The Subject matte at the raster's size, of base develop
    /// `stamp`, and the provider that made it: run once and read by a
    /// Background sharing it, so a mask with both costs the model one
    /// call, not two, whichever shape asks for it first. The provider
    /// is carried along so a hit here still says where its run
    /// happened and still turns Show mask on, as an actual run does.
    subject_matte: Option<(u64, Vec<u8>, Provider)>,
    /// The same with fine edges, for a Subject and a Background that ask
    /// for them.
    subject_fine: Option<(u64, Vec<u8>, Provider)>,
    /// The model's own answer both are made of, at its own size.
    subject_look: Option<(u64, greycard_ai::Mask, Provider)>,
    /// A Whole person and an Object keep SAM's edge whatever the store
    /// has: for a test to set the two edges side by side.
    #[cfg(any(test, feature = "testing"))]
    pub sams_edge_only: bool,
    /// How many times the sky model has run for a scene: for a test
    /// that the Landscape button, a Sky and the Landscape shapes share
    /// one run.
    #[cfg(any(test, feature = "testing"))]
    pub scene_runs: usize,
    /// A Fill made with no model, every value this one, by LaMa's
    /// name: for a test of when the fills are made. Below nothing, each
    /// fails as a model that will not load fails, not remembered, and at
    /// minus infinity as one that ran, which is; at infinity each is at
    /// work until nobody wants it; no number, each panics.
    #[cfg(any(test, feature = "testing"))]
    pub fill_by_test: Option<f32>,
    /// What the system says it could give, for a test of a fill too
    /// large for it ([`fill_ram`]).
    #[cfg(any(test, feature = "testing"))]
    pub(crate) ram_by_test: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Each room the worker lent for a develop or a mask on unified
    /// memory ([`Ai::set_fill_room`]), for a test.
    #[cfg(any(test, feature = "testing"))]
    pub rooms_lent_by_test: Vec<crate::memory::Beside>,
    /// The machine a model's room is counted on where its GPU shares the
    /// memory ([`Ai::fit_shared`]), as a test has it; `None` is a card's,
    /// whatever machine runs the test.
    #[cfg(any(test, feature = "testing"))]
    pub machine_by_test: Option<SharedMachine>,
    /// Whether the adapter's shaders take 16-bit floats, as a test has
    /// it, in place of the adapter's answer; `None` asks the adapter.
    #[cfg(any(test, feature = "testing"))]
    pub f16_by_test: Option<bool>,
    /// The card's free memory as a test has it, in bytes, in place of
    /// the backend's answer; `None` leaves it not known.
    #[cfg(any(test, feature = "testing"))]
    pub free_memory_by_test: Option<u64>,
    /// What the card gets back when a test's sessions are dropped, as
    /// the test has it; counted as sessions held until then.
    #[cfg(any(test, feature = "testing"))]
    pub freed_by_test: u64,
    /// Whether the remove's UNet is held open, as a test has it.
    #[cfg(any(test, feature = "testing"))]
    pub unet_held_by_test: Option<bool>,
    /// The card's whole memory, as a test has it ([`Ai::card_whole`]).
    #[cfg(any(test, feature = "testing"))]
    pub card_by_test: Option<Option<u64>>,
    /// The card's budget each read of a test's free figure reads, kept
    /// at its most as the backend's is ([`Ai::card_offer`]).
    #[cfg(any(test, feature = "testing"))]
    pub offer_by_test: Option<u64>,
    /// The most of [`Ai::offer_by_test`] read so far, 0 for none.
    #[cfg(any(test, feature = "testing"))]
    offer_read_by_test: std::sync::atomic::AtomicU64,
    /// The budget the backend offers this process now, beside a test's
    /// free figure ([`Ai::card_budget`]): its own, apart from the most
    /// offered ([`Ai::offer_by_test`]).
    #[cfg(any(test, feature = "testing"))]
    pub budget_by_test: Option<u64>,
    /// Bytes of the card a test has held by something outside the
    /// models (a picture delivered and not yet let go), taken off its
    /// free figure at every read.
    #[cfg(any(test, feature = "testing"))]
    pub held_by_test: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Each fill begun, by name, and the side it ran at
    /// ([`Ai::room_for_remove`]), a test's fill being made with no model.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) ran_at_by_test: Vec<(String, usize)>,
    /// The room each removal begun was fitted to ([`Ai::set_fill_room`]),
    /// for a test.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) rooms_by_test: Vec<Option<u64>>,
    /// The way each removal begun was fitted to, where a remove was
    /// loaded, for a test.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) ways_by_test: Vec<greycard_ai::remove::Way>,
    /// A session outside ONNX Runtime's WebGPU context (Core ML's, the
    /// CPU's), as a test has it: held until every session is dropped.
    #[cfg(any(test, feature = "testing"))]
    pub core_ml_by_test: bool,
    /// A UNet held open for a queue, as a test has it: the side it runs
    /// at and the bytes it holds of the card, given back when it is let
    /// go ([`Ai::let_go_unet_by_test`]).
    #[cfg(any(test, feature = "testing"))]
    pub unet_by_test: Option<(usize, u64)>,
    /// The last run refused for the card's memory since it was taken
    /// ([`Ai::take_short`]): an export asks again on it, and fails its
    /// item when it stays short.
    short: Option<String>,
    /// The need and the free figure, bytes, of the last removal refused
    /// for the card's memory, taken with the refusal: what the window
    /// says of it ([`Ai::take_short_figures`]).
    short_figures: Option<(u64, u64)>,
    /// The last short `room` met was greycard's own memory
    /// ([`Holder::Editor`]): the window says so rather than blame
    /// another program. Taken with the figures.
    short_ours: bool,
    /// The window's side of the card, lent for a removal still short
    /// once the engine has let go of what it can
    /// ([`Ai::set_window_card`]).
    window_card: Option<Arc<dyn WindowCard>>,
    /// What the window lent for the open frame's removals, held across
    /// them until the worker ends it ([`Ai::end_window_loan`]).
    window_loan: Option<WindowLoan>,
    /// A fill's model ran since the card was last given back
    /// ([`give_back_card`]).
    fills_ran: bool,
    /// The learned denoiser held was loaded by a run ahead, and the open
    /// frame has not asked for it since ([`Ai::ahead_begins`]).
    denoiser_ahead: bool,
    /// A run ahead is under way: nothing is let go to make room for it
    /// ([`Ai::ahead_begins`]).
    takes_nothing: bool,
    /// What the learned denoiser's load gives, as a test has it.
    #[cfg(any(test, feature = "testing"))]
    pub denoiser_by_test: Option<DenoiserByTest>,
    /// The tiling of a test's denoiser, known before its load.
    #[cfg(any(test, feature = "testing"))]
    pub tiling_by_test: Option<greycard_ai::denoise::Tiling>,
    /// A fill was refused for the card's memory since the shorts were
    /// cleared ([`Ai::take_fill_short`]).
    fill_short: bool,
    /// A learned mask was, likewise ([`Ai::take_mask_short`]), and ran
    /// on the CPU for it.
    mask_short: bool,
    /// What the worker lets go of the card when a learned mask or a
    /// removal is short of it ([`Ai::set_card_release`]).
    card_release: Option<CardRelease>,
    /// Asked in the making of a fill whether its patch is still wanted
    /// ([`Ai::set_fill_wanted`]).
    fill_wanted: Option<fill::FillWanted>,
    /// Whether a develop waits on a removal ([`Ai::set_fill_pauses`]).
    fill_pauses: Option<fill::FillPauses>,
    /// A removal put aside for one, half a megabyte. Past a frame left
    /// ([`Ai::forget`]): it is known by its own window's pixels, and the
    /// frame opened again goes on with it.
    partway: Option<greycard_ai::remove::Partway>,
    /// One was, since last asked ([`Ai::take_fill_put_aside`]).
    fill_put_aside: bool,
    /// Told before a learned mask's run on the CPU for the card's
    /// memory ([`Ai::set_on_cpu`]).
    on_cpu: Option<OnCpu>,
    /// The next Object's calls on its way ([`Ai::set_on_the_way`]).
    on_the_way: Option<object::OnTheWay>,
    /// This job's learned masks run on the CPU: the card was short of
    /// them after it was given back and the engine let go of what it
    /// could ([`Ai::mask_room`]). Cleared with the shorts.
    mask_cpu: bool,
    /// A removal below its size for the card's memory, made or taken
    /// from the fills kept, since this was last taken
    /// ([`Ai::take_stepped_down`]). An export with one is recorded with
    /// no fingerprint: a card with the room would make another file. The
    /// learned denoiser at a smaller tile is not one: its answer is the
    /// same (`DENOISE_SMALLER_TILES`); nor is a learned mask on the CPU,
    /// the same model at the same size.
    stepped_down: bool,
    /// Which of the learned masks' sessions, and LaMa's, were loaded on
    /// the CPU for the card's memory: dropped when the card has the room again, so
    /// the next load is the card's. Set at each load, cleared where the
    /// sessions go, and carried with a lent one. LaMa's outlasts a
    /// give-back ([`Ai::lama_room`]).
    cpu_chosen: CpuChosen,
    /// A learned mask short of the card may run on the CPU rather than
    /// be refused ([`Ai::set_cpu_fallback`]).
    cpu_fallback: bool,
    /// How an export or a merge waits on a card that is short; none
    /// for the window's jobs ([`Ai::set_patience`]).
    patience: Option<Patience>,
    /// A patient walk met a short it gave up on: the rest of it does
    /// not wait again.
    hit_short: bool,
    /// A patient walk was refused a run for the card's memory, no
    /// fallback taking it ([`Ai::short_failed`]).
    short_failed: bool,
    /// The tiling the learned denoiser last loaded ran at, and what on,
    /// by tier ([`Ai::denoiser_tiling`]).
    denoiser_tiling: Option<(
        &'static str,
        greycard_ai::denoise::Tiling,
        greycard_ai::denoise::Runs,
    )>,
}

/// A raster made again on the retouched picture: the shape, the print
/// of the Fill patches it was made under, the base's print, and the
/// raster.
type Remade = (Shape, u64, Print, Arc<Raster>);

/// What the panel was given of a component: the shape, the model asked
/// with, the print of the Fill patches over it, and the base's print.
type Given = (Shape, Option<&'static Model>, Option<u64>, Print);

/// What the models keep of one picture, by its stamp: the preview, the
/// Object model's embedding, the sky's scene and cut, the Subject
/// matte, and the people. The base's and the retouched picture's are
/// kept apart, so a shape asked on one does not throw the other's away.
#[derive(Default)]
struct Side {
    preview: Option<(u64, Rgb8, Vec<f32>)>,
    embedding: Option<(u64, Embedding)>,
    object_views: greycard_ai::object::Views<Embedding>,
    scene: Option<(u64, Scene, Provider)>,
    sky_cut: Option<SkyCut>,
    subject_matte: Option<(u64, Vec<u8>, Provider)>,
    subject_fine: Option<(u64, Vec<u8>, Provider)>,
    subject_look: Option<(u64, greycard_ai::Mask, Provider)>,
    people: Option<(u64, Vec<sam3::Person>)>,
    parts_view: Option<PartsView>,
}

/// A raster made, and how.
pub struct Made {
    pub raster: Arc<Raster>,
    /// None when it came from the cache.
    pub provider: Option<Provider>,
    pub seconds: f64,
    /// What the status line says in place of the usual: a Sky shape
    /// on a frame with no sky, whose raster is empty; a Part whose
    /// person is not settled.
    pub note: Option<String>,
    /// A Part made empty because its person is not settled on this
    /// picture: asked about, or not on it.
    pub part: Option<Unresolved>,
}

/// What a test has the learned denoiser's load give ([`Ai::denoiser`]).
#[cfg(any(test, feature = "testing"))]
pub type DenoiserByTest = Arc<dyn Fn() -> greycard_ai::Denoiser + Send + Sync>;

impl Ai {
    // Not `Default`: it reads the model store, which a default should
    // not go to disk for.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let store_seen = greycard_ai::store::user_folder_generation();
        Self {
            store: Store::user().ok(),
            follows_user: true,
            store_seen,
            masks_root: Store::default_user()
                .ok()
                .and_then(|s| Some(s.root().parent()?.join("masks"))),
            file: None,
            providers: Vec::new(),
            subject: None,
            sam: None,
            sky: None,
            scene: None,
            sky_cut: None,
            last_sky: None,
            fill: None,
            remove: None,
            fills_queued: false,
            fill_room: None,
            fill_available: None,
            pair_lent: None,
            lent: Vec::new(),
            elsewhere: Vec::new(),
            shelf_let_go: None,
            removes_ran: false,
            denoiser: None,
            fills: HashMap::new(),
            failed: HashMap::new(),
            windows: HashMap::new(),
            shown: None,
            unmade: Vec::new(),
            hidden_keys: Default::default(),
            refused: HashMap::new(),
            op_unhelped: None,
            short_at_1024: HashMap::new(),
            due_at_512: HashMap::new(),
            lama_past_four: HashMap::new(),
            superseded: HashMap::new(),
            fill_fallback: false,
            preview: None,
            own_curve: None,
            embedding: None,
            object_views: Default::default(),
            sam3: None,
            presets: None,
            encodings: Encodings::new(PART_CROPS),
            people: None,
            parts_view: None,
            picture: None,
            cache: HashMap::new(),
            print: crate::mask_base::Print {
                hash: 0,
                size: crate::mask_base::Size::Full,
            },
            retouched: HashMap::new(),
            given: HashMap::new(),
            given_rasters: HashMap::new(),
            fell_back: std::collections::HashSet::new(),
            salt: None,
            depth: None,
            depth_answer: None,
            depth_failed: None,
            depth_af: None,
            depth_session: None,
            depth_lenses: None,
            depth_kept: false,
            depth_awaiting_fp16: false,
            depth_given: None,
            #[cfg(any(test, feature = "testing"))]
            depth_test_loaded: false,
            #[cfg(any(test, feature = "testing"))]
            depth_loads: 0,
            #[cfg(any(test, feature = "testing"))]
            depth_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            depth_runs: 0,
            #[cfg(any(test, feature = "testing"))]
            depth_short_by_test: 0,
            other_side: Side::default(),
            awaiting_fp16: None,
            disk: true,
            // Never in a test build, whichever constructor it uses.
            quiet_fetch: !cfg!(any(test, feature = "testing")),
            subject_matte: None,
            subject_fine: None,
            subject_look: None,
            #[cfg(any(test, feature = "testing"))]
            sams_edge_only: false,
            #[cfg(any(test, feature = "testing"))]
            scene_runs: 0,
            #[cfg(any(test, feature = "testing"))]
            fill_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            ram_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            machine_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            rooms_lent_by_test: Vec::new(),
            #[cfg(any(test, feature = "testing"))]
            f16_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            free_memory_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            freed_by_test: 0,
            #[cfg(any(test, feature = "testing"))]
            unet_held_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            card_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            offer_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            offer_read_by_test: std::sync::atomic::AtomicU64::new(0),
            #[cfg(any(test, feature = "testing"))]
            budget_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            held_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            ran_at_by_test: Vec::new(),
            #[cfg(any(test, feature = "testing"))]
            rooms_by_test: Vec::new(),
            #[cfg(any(test, feature = "testing"))]
            ways_by_test: Vec::new(),
            #[cfg(any(test, feature = "testing"))]
            core_ml_by_test: false,
            #[cfg(any(test, feature = "testing"))]
            unet_by_test: None,
            short: None,
            fills_ran: false,
            denoiser_ahead: false,
            takes_nothing: false,
            #[cfg(any(test, feature = "testing"))]
            denoiser_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            tiling_by_test: None,
            fill_short: false,
            mask_short: false,
            card_release: None,
            fill_wanted: None,
            fill_pauses: None,
            partway: None,
            fill_put_aside: false,
            on_cpu: None,
            on_the_way: None,
            mask_cpu: false,
            stepped_down: false,
            cpu_chosen: CpuChosen::default(),
            cpu_fallback: false,
            patience: None,
            hit_short: false,
            short_failed: false,
            short_figures: None,
            short_ours: false,
            window_card: None,
            window_loan: None,
            denoiser_tiling: None,
        }
    }

    /// The sky prior of the last develop a Sky raster was made on.
    #[cfg(any(test, feature = "testing"))]
    pub fn sky_prior(&self) -> Option<&Prior> {
        self.scene.as_ref().map(|s| &s.1.prior)
    }

    /// Models from `store` on `providers` alone, and no file, so no
    /// disk cache: for a test that runs the models.
    #[cfg(any(test, feature = "testing"))]
    pub fn for_test(store: Store, providers: Vec<Provider>) -> Self {
        Self {
            masks_root: store.root().parent().map(|p| p.join("masks")),
            store: Some(store),
            follows_user: false,
            providers,
            disk: false,
            quiet_fetch: false,
            ..Self::new()
        }
    }

    /// The print of the open file's base under `edit` at `turn`, made
    /// at `size` ([`crate::mask_base::print`]).
    pub fn base_print(&self, edit: &Edit, turn: u8, size: crate::mask_base::Size) -> Print {
        crate::mask_base::print(self.file.as_deref(), edit, turn, size)
    }

    /// The open frame's own render's curve, from the develop the masks
    /// are made on (`walk::Meta::own_curve`): the models' preview is
    /// finished under it where the edit asks for the file's own render,
    /// so the models see the picture the window shows. A new curve makes
    /// the preview again, and what was made on the one before goes.
    pub fn frame_curve(&mut self, curve: Option<Arc<greycard_core::tone_curve::ToneCurve>>) {
        if self.own_curve != curve {
            self.own_curve = curve;
            self.preview = None;
            self.embedding = None;
            self.object_views.clear();
            self.encodings.clear();
            self.people = None;
        }
    }

    /// The user's store again, where the user chose another folder
    /// for it since it was read: asked before each job, so a change
    /// in Settings takes without a restart. The models' sessions are
    /// dropped when the folder is another, so none holds the old
    /// folder's files open (a move removes them), and each loads again
    /// from the new one at its next use. A test's store is its own.
    pub fn follow_user_store(&mut self) {
        let now = greycard_ai::store::user_folder_generation();
        if !self.follows_user || now == self.store_seen {
            return;
        }
        self.store_seen = now;
        let before = self.store.as_ref().map(|s| s.root().to_path_buf());
        self.store = Store::user().ok();
        if self.store.as_ref().map(|s| s.root()) != before.as_deref() {
            self.drop_sessions();
        }
        tracing::info!(
            "model store now {}",
            self.store
                .as_ref()
                .map_or("none".to_string(), |s| s.root().display().to_string())
        );
    }

    /// A test's store, with the disk cache of the rasters beside it as
    /// before the user could choose the store's folder; it never
    /// follows the user's.
    #[cfg(test)]
    pub(crate) fn set_store_by_test(&mut self, store: Store) {
        self.masks_root = store.root().parent().map(|p| p.join("masks"));
        self.store = Some(store);
        self.follows_user = false;
    }

    /// The store the models are read from.
    pub fn store(&self) -> Option<&Store> {
        self.store.as_ref()
    }

    /// The open file, which the frame's depth picture is read from.
    pub fn open_file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Another file: nothing made so far applies.
    pub fn forget(&mut self, file: Option<PathBuf>) {
        self.file = file;
        self.cache.clear();
        self.retouched.clear();
        self.given.clear();
        self.given_rasters.clear();
        self.fell_back.clear();
        self.depth = None;
        self.depth_answer = None;
        self.depth_failed = None;
        self.depth_given = None;
        self.other_side = Side::default();
        self.fills.clear();
        self.failed.clear();
        self.windows.clear();
        self.shown = None;
        self.hidden_keys_kept().clear();
        self.refused.clear();
        self.short_at_1024.clear();
        self.due_at_512.clear();
        self.lama_past_four.clear();
        self.superseded.clear();
        self.preview = None;
        self.own_curve = None;
        self.embedding = None;
        self.object_views.clear();
        self.scene = None;
        self.sky_cut = None;
        self.subject_matte = None;
        self.subject_fine = None;
        self.subject_look = None;
        self.encodings.clear();
        self.people = None;
        self.parts_view = None;
        // Its hash read again too: a file written again under its name
        // (a merge made again) is another picture.
        self.picture = None;
    }

    /// The base's kept work for the retouched picture's, or back: the
    /// People model's encodings are not kept for both, at about 2 GB,
    /// and go at each change of side.
    fn swap_side(&mut self) {
        let o = &mut self.other_side;
        std::mem::swap(&mut self.preview, &mut o.preview);
        std::mem::swap(&mut self.embedding, &mut o.embedding);
        std::mem::swap(&mut self.object_views, &mut o.object_views);
        std::mem::swap(&mut self.scene, &mut o.scene);
        std::mem::swap(&mut self.sky_cut, &mut o.sky_cut);
        std::mem::swap(&mut self.subject_matte, &mut o.subject_matte);
        std::mem::swap(&mut self.subject_fine, &mut o.subject_fine);
        std::mem::swap(&mut self.subject_look, &mut o.subject_look);
        std::mem::swap(&mut self.people, &mut o.people);
        std::mem::swap(&mut self.parts_view, &mut o.parts_view);
        self.encodings.clear();
    }

    /// The providers offered, as a test has them.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_providers_by_test(&mut self, providers: Vec<Provider>) {
        self.providers = providers;
    }

    /// Models from `store`, with the disk cache of the rasters beside
    /// it: for a test of the reduced develop's masks.
    #[cfg(any(test, feature = "testing"))]
    pub fn for_test_on_disk(store: Store) -> Self {
        Self {
            masks_root: store.root().parent().map(|p| p.join("masks")),
            store: Some(store),
            follows_user: false,
            quiet_fetch: false,
            ..Self::new()
        }
    }
}
