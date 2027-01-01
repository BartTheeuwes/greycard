//! The open frame, its develop and the tools on it: [`Develop`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use greycard_core::CameraProfile;
use greycard_core::color::Matrix3;
use greycard_core::raw::RawFrame;
use greycard_edit::brush::Raster;
use greycard_edit::geometry::{Crop, Guiding};
use greycard_edit::mask::Shape;
use greycard_edit::preset::Entry;
use greycard_edit::retouch::{Method as RetouchMethod, Patch};
use greycard_edit::{Edit, preset};
use slint::VecModel;

use crate::ai::Key;
use crate::panel::color::WhiteKey;
use crate::panel::deliver::Landed;
use crate::panel::mask::{MaskDrag, Placing};
use crate::panel::retouch::PatchShape;
use crate::panel::viewport::Picking;
use crate::render::Renderer;
use crate::worker::{LensReport, WhiteBase};
use crate::{MaskBox, MaskPick, PersonBox, Pt, ai, display, export, finish, panel, scope};

/// A drag of Texture, Clarity, Structure, or Dehaze at fit, or of what a
/// film's print is made by, whose develops are reduced
/// (`worker::Job::DevelopHeld`).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct HeldReduced {
    /// The factor its newest move is developed by; none for in full, as
    /// every other slider's is.
    pub(crate) by: Option<u32>,
    /// The generation of the reduced develop sent last, until one in
    /// full is: owed only while it is the window's, as anything else
    /// that moves the generation on develops the edit itself.
    pub(crate) owed: Option<u64>,
    /// Its slider has been still for a while since its last move, under
    /// a film: the whole print is due (`edit::print_at_a_pause`).
    pub(crate) paused: bool,
    /// What the log has said of this drag's factor.
    pub(crate) said: Option<Option<u32>>,
}

/// The develop side: the open frame and its edit, the develop out and
/// the picture on the GPU, the viewport and its zoom, the tools in hand
/// on the picture (crop, masks, parts, retouch), the panel's lists
/// (looks, profiles, presets, models) and the display tables.
pub(crate) struct Develop {
    /// The edit the worker is developing, or last developed.
    pub(crate) edit: Edit,
    /// The developed image waiting to go to the GPU, if any.
    pub(crate) pending: Option<Landed>,
    /// The white balance of the image on the GPU.
    pub(crate) base_white: Option<WhiteBase>,
    /// The open frame and its profile, for the white balance preview.
    pub(crate) frame: Option<(Arc<RawFrame>, Box<CameraProfile>)>,
    /// The file the panel is for and what is known of its mosaic, set
    /// by `browser::panel_frame` wherever the panel's file changes and
    /// brought up to date by `browser::learn_mosaic` as the worker
    /// finds out; read through [`State::open_mosaic`].
    pub(crate) panel_mosaic: Option<(PathBuf, crate::panel::browser::OpenMosaic)>,
    /// What the session has learned of files' mosaics from the worker:
    /// its read ahead of a decode, and the decoded frames.
    pub(crate) mosaics: HashMap<PathBuf, crate::panel::browser::OpenMosaic>,
    /// The files the session has decoded as a monochrome sensor's:
    /// the white balance rests on one from the moment it is chosen
    /// again (`panel::color::open_is_monochrome`).
    pub(crate) monochromes: HashSet<PathBuf>,
    /// The kind of the picture on the GPU, set where its develop is
    /// uploaded: what the viewport finishes it as. Until the open
    /// frame's develop lands the picture there is the last frame's,
    /// and drawn as the open frame's kind a picture already rendered
    /// would take a raw's baseline and shoulder, or a raw's scene go
    /// to the screen without them.
    pub(crate) drawn_kind: finish::Source,
    /// The guide plane of the picture on the GPU, whose picture on the
    /// masks' grid the refined masks are made against; set with the
    /// picture, as `drawn_kind` is.
    pub(crate) drawn_guide: Arc<finish::Guide>,
    /// The generation of the develop on the GPU, set with it.
    pub(crate) drawn_generation: u64,
    /// The masks' detail planes of the picture on the GPU, set with
    /// it, so the picture can go up again as it was.
    pub(crate) drawn_planes: Option<Arc<crate::detail::DetailPlanes>>,
    /// The develop whose refined masks' picture was asked of the
    /// worker (`Job::MaskPicture`), so it is asked once.
    pub(crate) picture_asked: Option<u64>,
    /// The crop's corners past the picture's edge: asked for, and made
    /// (`panel::corners`).
    pub(crate) corners: crate::panel::corners::Corners,
    /// The open raw's own white as a temperature and tint, as its
    /// decode read it: what the white balance sliders show under As
    /// shot. None until the decode lands, and for a picture.
    pub(crate) as_shot_white: Option<(f32, f32)>,
    /// The custom white balance As shot's switch replaced, and whose
    /// frame: what switching it off gives back. Window state only,
    /// never the edit's; dropped when the white is set any other way
    /// (`panel::color::forget_before_as_shot`).
    pub(crate) before_as_shot: Option<(crate::versions::Key, (f32, f32))>,
    /// The last preview matrix, keyed by what it was computed for.
    pub(crate) white_cache: Option<(WhiteKey, Matrix3)>,
    /// What the picture on screen's masks made their white balances
    /// from, kept from its own develop: a picture held up while the
    /// next frame's develop is on the way keeps its masks' whites,
    /// though the frame and its profile are the next one's by then
    /// (`panel::color::local_white_shift`).
    pub(crate) shown_white: Option<greycard_edit::WhiteShift>,
    /// Holds a develop back until the sliders rest.
    pub(crate) debounce: slint::Timer,
    /// The last develop `edit::send_develop` sent and not yet answered,
    /// by its generation, and whether a held slider has moved since: in
    /// flight only while it is the generation waited on
    /// (`edit::in_flight`).
    pub(crate) live: Option<(u64, bool)>,
    /// The next develop goes at once rather than after the sliders'
    /// rest: a dropper in hand reads the develop its own edit asks
    /// for, so the pick a moment later must not read the picture on
    /// screen. Set where the dropper is taken up, spent where the
    /// develop is asked for (`panel::edit`).
    pub(crate) send_now: bool,
    /// Counts a held slider's pause (`edit::print_at_a_pause`).
    pub(crate) held_pause: slint::Timer,
    /// What a held slider has been drawn reduced by,
    /// and the develop in full it owes (`edit::full_owed`).
    pub(crate) held_reduced: HeldReduced,
    /// The masks the film on show was printed without, or with the
    /// raster before the one asked for (`FillReport::film_waits`).
    pub(crate) film_waits: Vec<crate::ai::Key>,
    /// One of them was answered: the film is to be printed again
    /// (`edit::film_light_when_due`).
    pub(crate) film_mask_landed: bool,
    /// The engine's device is not trusted with a held slider's
    /// reduced picture, so none is asked for (`startup::held_in_full_said`).
    pub(crate) held_in_full: bool,
    /// Holds a sidecar write back until the sliders rest.
    pub(crate) save_timer: slint::Timer,
    /// The panel as the last change to it left it, what that change
    /// moved, and the state it was made over (`edit::schedule_save`): a
    /// change that moves another setting records it first, so two
    /// settings moved within the rest are two steps.
    pub(crate) moving: Option<crate::panel::edit::Moving>,
    /// How long, in milliseconds, each change since the last rest took
    /// to find the settings it moved (`edit::step_a_setting`): summed up
    /// in the log at the rest, and kept only while the log takes debug.
    pub(crate) checked: Vec<f64>,
    /// The image the viewport shows, in pixels, for fit and zoom.
    pub(crate) image_size: (u32, u32),
    /// The size each of the last few files opened develops at before
    /// its turn, as the worker's open said, newest last: none for a
    /// picture that is not a raw, whose open does not say. What the
    /// edit's picture, a 2048 px copy, stands in for (`cull_frame`);
    /// more than one, so a frame still on screen while the next opens
    /// keeps its size.
    pub(crate) opened_sizes: Vec<(PathBuf, Option<(u32, u32)>)>,
    /// Display pixels per image pixel; 0 means the default view (Fit or Fill).
    pub(crate) zoom: f32,
    /// Whether the default view (`zoom == 0`) fills the viewport instead of fitting.
    pub(crate) fill: bool,
    /// Whether crop mode is active (keeps the default view on Fit so edges and handles stay visible).
    pub(crate) crop_mode: bool,
    /// The mat: a band of the canvas around the fitted picture, by
    /// its key, kept in the settings.
    pub(crate) mat: bool,
    /// The image pixel at the view's center.
    pub(crate) center: (f32, f32),
    /// What the view showed of the picture when the worker was last
    /// told (`viewport::tell_seen`).
    pub(crate) seen_told: Option<crate::worker::Seen>,
    /// The generation whose develop landed as a first round, the
    /// settle still to come under it (`Outcome::Developed::settles`):
    /// the picture on screen is not the edit's at rest while it is the
    /// generation's.
    pub(crate) settle_for: Option<u64>,
    /// The frame as the render last laid it out, which `center` is a
    /// point of: a change of the geometry carries the center through
    /// it (`viewport::frame_on_show`).
    pub(crate) laid: Option<Laid>,
    /// Where a middle click's 200% came from, until any other change
    /// of the zoom.
    pub(crate) zoom_back: Option<ZoomBack>,
    pub(crate) zoom_glide: Option<ZoomGlide>,
    /// A zoom chosen on the picture standing in for the open frame's
    /// develop, carried onto that develop's frame when it is first
    /// laid out (`viewport::frame_on_show`).
    pub(crate) stood_view: Option<StoodView>,
    /// With the Settings switch to keep the zoom between frames, the
    /// view the frame chosen arrives at, until its picture is first
    /// laid out (`viewport::leaving`).
    pub(crate) arriving: Option<Arriving>,
    /// With the same switch, the place each frame whose view was moved
    /// by hand was left zoomed at, as fractions of its frame laid out,
    /// for a return to it this session: never written anywhere.
    pub(crate) places: HashMap<crate::versions::Key, (f32, f32)>,
    /// The open frame, once its view was moved by hand (a zoom, a fit,
    /// a pan) since it was chosen: only such a frame's place is kept
    /// (`viewport::view_taken`).
    pub(crate) placed: Option<crate::versions::Key>,
    /// The size of the picture `center` is a point of, as it was last
    /// laid out: `image_size` while that is not cleared to center the
    /// next picture (`viewport::view_size`).
    pub(crate) centered_in: (u32, u32),
    /// When the touchpad last panned, and the frame open when that
    /// scroll began: what is left of one begun on the frame before is
    /// no move by hand of this one's (`viewport::Moved::Glide`).
    pub(crate) scrolled: Option<(std::time::Instant, Option<crate::versions::Key>)>,
    /// With the same switch, the frame a zoom was carried to (or chosen
    /// on before its picture was up), and the zoom: its camera picture standing in is drawn at it once the
    /// full-size copy is in (`cull::stand_in_most`), while the zoom is
    /// still that one.
    pub(crate) carried_stand_in: Option<(crate::versions::Key, f32)>,
    /// The zoom came from the wheel, a pinch, or the + and - keys, not
    /// a named level (a key, a click to 1:1, the zoom menu).
    pub(crate) zoom_free: bool,
    pub(crate) renderer: Option<Renderer>,
    /// The viewport's adapter as the log names it, for a report; none
    /// until the rendering setup has run.
    pub(crate) gpu: Option<String>,
    /// Where the window draws on a software adapter, the start's line
    /// saying so (`adapter::Lines::shown`), left for the run's first
    /// develop to land on the status line once, since that develop's
    /// "developing..." covers it at once.
    pub(crate) start_note: Option<String>,
    /// The curve editor's last histogram, where in the look it was
    /// taken, and the mask it was weighed by: drawn only behind a curve
    /// that reads there under that weighing (`curve::backdrop`).
    pub(crate) bins: Option<(greycard_viewport::render::Tap, Option<usize>, Vec<u32>)>,
    /// Which scope the panel shows.
    pub(crate) scope: scope::Scope,
    /// The pointer on the view, logical pixels, while it is there:
    /// the color under it is marked on the scope.
    pub(crate) hover: Option<(f32, f32)>,
    /// What the scope shows of the color under the pointer, and on
    /// which scope: a move that reads the same leaves the marks be,
    /// rather than restart their glide to where they already are.
    pub(crate) hover_shown: Option<(scope::Scope, scope::Reading)>,
    pub(crate) readouts: Vec<crate::panel::viewport::Readout>,
    /// The readouts' display mode for this run, across photos.
    pub(crate) readouts_luma_only: bool,
    /// The curve point under the pointer while it is held.
    pub(crate) curve_drag: Option<usize>,
    /// The parametric region held on the curve.
    pub(crate) para_drag: Option<crate::panel::curve::ParaDrag>,
    /// The developed picture's size, the source of the geometry.
    /// Cleared on every select: until this frame's develop lands
    /// nothing may take the last frame's shape for this one's.
    pub(crate) source_size: (u32, u32),
    /// The size of the developed picture on the GPU, which is what
    /// the viewport draws while a develop is pending and no camera
    /// picture stands in. Not cleared by a select: the picture stays
    /// on screen until another replaces it.
    pub(crate) shown_size: (u32, u32),
    /// The frame that picture is a develop of and the quarter turns
    /// it was developed at. A turn pressed since is drawn at once by
    /// turning that picture in the viewport (`lagging_turn`) rather
    /// than waiting a second for the develop at the new turn.
    pub(crate) shown_turn: Option<(usize, u8)>,
    /// The camera's frame of the raw that picture is a develop of and
    /// the tag its develop turns it by: what an edit with no crop is
    /// framed to (`viewport::camera_crop`). None for a frame whose
    /// camera framed all of it, and for a picture.
    pub(crate) drawn_camera: Option<(
        greycard_core::raw::CameraFrame,
        greycard_core::raw::Orientation,
    )>,
    /// Where the camera focused on the raw that picture is a develop
    /// of, and the tag its develop turns it by: where the zoom key's
    /// 1:1 goes (`viewport::focus_center`). None for a frame whose
    /// camera does not say, and for a picture.
    pub(crate) drawn_focus: Option<(
        greycard_core::raw::FocusPoint,
        greycard_core::raw::Orientation,
    )>,
    /// The zoom key took this frame from fit to its zoom about the
    /// middle before its focus point was known: when the point comes,
    /// the view goes to it if it is still there untouched
    /// (`viewport::focus_arrived`).
    pub(crate) focus_pending: Option<FocusPending>,
    /// When the open frame was last turned, for the log's line on the
    /// first frame drawn after it.
    pub(crate) turn_pressed: Option<std::time::Instant>,
    /// The crop as it was when a handle was pressed.
    pub(crate) crop_drag: Option<Crop>,
    /// The anchor of a crop being drawn fresh from a press outside
    /// today's, fractions of the leveled plane, [`Crop`]'s own units.
    pub(crate) crop_draw: Option<(f32, f32)>,
    /// A turn of the picture by a drag from off the photo, in flight.
    pub(crate) crop_turn: Option<crate::panel::crop::Turn>,
    /// The aspect the crop opens under on a frame with no crop of its
    /// own (the Settings sheet's choice, `settings.crop_start`), and
    /// the aspect last picked from the list, which "Last used" opens
    /// under (`settings.crop_last`, as `panel::crop::aspect_key`
    /// spells it).
    pub(crate) crop_start: crate::panel::crop::Start,
    pub(crate) crop_last: String,
    /// Which way up "Last used" lays its ratio, where the user turned
    /// it against the frame (`settings.crop_last_portrait`): tall
    /// even on a wide frame, or wide even on a tall one. None follows
    /// each frame's way up.
    pub(crate) crop_last_portrait: Option<bool>,
    /// A frame opened with crop mode on: the starting aspect is laid
    /// on it once, when its develop lands and its shape is known.
    pub(crate) crop_start_due: bool,
    /// A ratio taken with the Crop button before the frame's develop
    /// said its size: its crop is fitted when that frame's develop
    /// lands. The frame (its file and version) it was taken on, so a
    /// develop of any other frame, reached however, fits nothing.
    pub(crate) crop_fit_due: Option<crate::panel::crop::FrameId>,
    /// What a Fill drawn next asks to be made by, as last chosen
    /// (`settings.fill_choice`); None until one is, for the machine's
    /// default (`ai::FillHaves::default_choice`).
    pub(crate) fill_choice: Option<greycard_edit::retouch::FillChoice>,
    /// Which look the panel edits: an adjustment by index, or the
    /// global one. The panel is the truth for that look; `edit` is
    /// for everything else, the other adjustments included.
    pub(crate) target: Option<usize>,
    /// The id of a mask "New mask" made that has not yet taken a
    /// shape: still nameless work in progress, so a shape drawn into
    /// it and abandoned takes the mask with it. Cleared the moment a
    /// shape lands in any mask, so a mask once emptied by deleting
    /// its shapes, or the mask "New mask" made once it has moved on
    /// to something else, is never taken by mistake.
    pub(crate) fresh_mask: Option<u64>,
    /// A learned shape its button just added while its model is not
    /// in the store: the download declined, the shape goes again and
    /// the mask stays.
    pub(crate) fresh_learned: Option<panel::mask::FreshLearned>,
    /// Whether the next Object starts with fine edges: as the switch in
    /// one's card was last left, in this run or an earlier one
    /// (`settings.object_fine`), and off before any.
    pub(crate) object_fine: bool,
    /// The same of a Subject and a Background.
    pub(crate) subject_fine: bool,
    /// A mask shape being drawn in the viewport.
    pub(crate) placing: Option<Placing>,
    /// The brush row was put on Subtract by a brush asked for under
    /// Subtract, and goes back to Add when that brush is put down.
    pub(crate) brush_row_cuts: bool,
    /// A part's person being picked on the picture.
    pub(crate) choosing: Option<panel::parts::Choosing>,
    /// A part chosen from the menu, waiting on the people (or its
    /// model's download).
    pub(crate) part_pending: Option<panel::parts::Pending>,
    /// The Landscape button pressed, waiting on what the model finds
    /// (or on its model's download), for the mask it was pressed on.
    pub(crate) landscape_pending: Option<panel::landscape::Pending>,
    /// The worker was asked for the people a part chosen waits on, or
    /// for what a Landscape press waits on: the model is at work, where
    /// a press that waits on a download is not yet
    /// (`panel::mask::finding`). Read only while its press waits.
    pub(crate) people_asked: bool,
    pub(crate) landscape_asked: bool,
    /// What it found is on its menu: the mask a pick from it goes to.
    pub(crate) landscape_offer: Option<panel::landscape::Pending>,
    /// The open picture's placed parts that ask which person they are
    /// of, by component.
    pub(crate) part_asks: HashMap<Key, ai::Ask>,
    /// The asks put down with Escape on the open picture: not brought
    /// back by returning to the Masks tab, only by choosing their mask.
    pub(crate) part_dismissed: std::collections::HashSet<Key>,
    /// The frames a paste or a sync took People shapes to, a person
    /// picked on one of them offered for the rest, and the run that
    /// looks for them there ("use this person on all").
    pub(crate) people_all: panel::parts_all::All,
    /// A dropper's press, while the pointer is down.
    pub(crate) picking: Option<Picking>,
    /// The panel's edit as the wheel in hand was taken, its own
    /// section left out (`color::without_wheel`): anything else
    /// moving from this puts the wheel down.
    pub(crate) wheel_rest: Option<Edit>,
    /// The same for the curve's dropper, its curves left out
    /// (`curve::without_curves`); set again where another edit goes on
    /// the panel, which leaves the dropper in hand.
    pub(crate) curve_rest: RefCell<Option<Edit>>,
    /// A shape's handle being dragged.
    pub(crate) mask_drag: Option<MaskDrag>,
    /// The brushes' rasters, by adjustment id and component index,
    /// kept up with their strokes a stamp at a time.
    pub(crate) rasters: HashMap<(u64, usize), Arc<Raster>>,
    /// The masks refined (Refine edge), by adjustment id, with what
    /// each was made from: made again only when that changes.
    pub(crate) refined: HashMap<u64, crate::panel::mask::Refined>,
    /// The repair tool in hand, the stroke under way (a patch index),
    /// and a patch's handle being dragged: the patch as grabbed, the
    /// handle, and where it was on the view.
    pub(crate) retouching: Option<RetouchMethod>,
    pub(crate) patch_stroke: Option<usize>,
    /// The repair tool's strokes since it was taken, for Shift's
    /// straight stroke on from the last one's end.
    pub(crate) straight: Option<crate::panel::straight::Session>,
    /// The strokes painted with the Fill in hand and not yet made.
    pub(crate) painted: crate::panel::painted::Painted,
    /// A chosen Fill resized by a slider still held: made again when
    /// it is let go.
    pub(crate) fill_resized: bool,
    /// The engine each Fill patch of the open file was made by, by
    /// patch id, as the last develop to apply them said: a patch the
    /// generative remove made has "Another" on its row.
    pub(crate) fill_engines: HashMap<u64, crate::ai::Engine>,
    /// The Fill patches of the open frame's edit that did not run as it
    /// asks, by patch id, and why, as its last develop said: each row
    /// has a sign while it is so. Every develop says it again, a kept
    /// one included, and another frame shows none of them, its panel
    /// up before its develop lands.
    pub(crate) fills_missed: crate::panel::retouch::FillsMissed,
    pub(crate) patch_drag: Option<(Patch, usize, (f32, f32))>,
    /// The patch handles' positions on the view, one model for the
    /// life of the window, as the masks' are.
    pub(crate) patch_handles: Rc<VecModel<Pt>>,
    /// The chosen patch's rings in the picture's units, for the
    /// patch they were made for, so a frame maps them and no more.
    pub(crate) patch_shape: Option<PatchShape>,
    /// The same for the patch whose row is under the pointer.
    pub(crate) lit_shape: Option<PatchShape>,
    /// The Fill patches the last develop left for the worker to make
    /// after it, by id, until a develop lands with none: their outlines
    /// are drawn, dimmed, while they wait; and their rings, by id.
    pub(crate) fills_pending: Vec<u64>,
    /// The last develop of the open frame came without the learned
    /// highlight fill, which its next round brings
    /// (`FillReport::highlight_pending`): the status line says so until
    /// a develop lands without it, fails, or another frame opens.
    pub(crate) highlight_pending: bool,
    /// Whether the frame chosen takes the highlight fill, as its open
    /// said; none until it says. The switch is free while none.
    pub(crate) fill_takes: Option<bool>,
    pub(crate) pending_shapes: HashMap<u64, Option<PatchShape>>,
    /// The perspective guide's first stroke, while it waits for the
    /// second.
    pub(crate) guiding: Guiding,
    /// That stroke's two ends where they are in the view now, for the
    /// overlay to draw.
    pub(crate) guide_kept: Rc<VecModel<Pt>>,
    /// How each frame stands in its own file — its orientation tag
    /// and the size a develop comes out at — read once and kept. No
    /// pixel is decoded for it, and nothing asks until a turn is
    /// pressed or an XMP is written, so a folder of frames nobody
    /// turns and nobody shares never pays for it.
    pub(crate) stances: HashMap<PathBuf, greycard_core::decode::Stance>,
    /// The learned masks' rasters as the worker made them, with the
    /// shape each was made for.
    pub(crate) learned: HashMap<Key, (Shape, Arc<Raster>)>,
    /// The Objects' masks before their finer edge is drawn, the ask for
    /// each still out: drawn meanwhile (`panel::mask::so_far_locals`),
    /// and apart from `learned`, which holds only what was answered.
    pub(crate) so_far: HashMap<Key, (Shape, Arc<Raster>)>,
    /// The copy open's depth map as the worker last made it for what
    /// the copy wants (`panel::mask::depth_held`), which every Depth
    /// shape on it reads; let go with `learned`.
    pub(crate) depth: Option<Arc<greycard_edit::brush::Raster16>>,
    /// Whether the depth model was in the store when it was last looked
    /// for: one there since lets the failed Depth shapes be asked again
    /// (`panel::mask::depth_offered_now`).
    pub(crate) depth_in_store: bool,
    /// The map the open frame's lens blur was last given
    /// (`panel::lens_blur`): what Pick focus reads and Show focus draws.
    pub(crate) lens_depth: Option<greycard_engine::stages::DepthRef>,
    /// Whether the open frame's last develop said its lens blur's map
    /// is being made (`DepthReport::Pending`): what a Pick focus before
    /// the map says.
    pub(crate) lens_depth_pending: bool,
    /// Show focus's overlay as last made, by the map's key, the focus
    /// (Auto as `u32::MAX`), and the range, so a redraw uploads it once.
    pub(crate) focus_shown: Option<((u64, u32, u32), greycard_render::finish::RasterRef)>,
    /// The shapes asked of the worker and not yet answered.
    pub(crate) asked: HashMap<Key, Shape>,
    /// Original row key for each pending entry in `asked` whose shape moved
    /// (`panel::mask::answer_row`).
    pub(crate) sent_from: HashMap<Key, Key>,
    /// Newly added learned shapes awaiting their first result, mapped to the
    /// auto-assigned mask name (if the mask was named for this shape). Empty
    /// first results are removed by `mask::retract`.
    pub(crate) tried: HashMap<Key, Option<String>>,
    /// The shapes the worker answered by failing (no runtime here, a
    /// provider that would not run it), with the file they were asked
    /// of. They stay in `asked`, so the same shape is not asked again
    /// and again, but count as answered for a capture's wait, which
    /// would otherwise wait on them for ever.
    pub(crate) masks_failed: HashMap<Key, (Shape, Option<PathBuf>)>,
    /// How many times each learned mask that failed was asked for again
    /// in this open of its frame (`panel::mask::failed_ask_again`), and
    /// the words of its last failure, for the log.
    pub(crate) mask_tries: HashMap<Key, (u8, String)>,
    /// The learned masks asked for again by `failed_ask_again` and not
    /// yet answered, with the shape asked: their asks and answers are
    /// the log's, and say nothing on the status line or in the overlay.
    pub(crate) retries: HashMap<Key, Shape>,
    /// The file `learned` and `asked` are of: the one last sent to the
    /// worker to open (`panel::mask::learned_for`).
    pub(crate) learned_of: Option<PathBuf>,
    /// The version of `learned_of` they are of, once one is opened
    /// (`panel::mask::learned_anew`).
    pub(crate) learned_version: Option<Option<std::sync::Arc<str>>>,
    /// Rasters kept drawn across a reopen of the same frame, to be asked
    /// for again: the worker starts the open afresh, and its answer
    /// takes their place.
    pub(crate) reasks: std::collections::HashSet<Key>,
    /// Those of `reasks` asked for: their answers do not turn the
    /// overlay on.
    pub(crate) quiet: std::collections::HashSet<Key>,
    /// The learned shapes of the edit the open frame was last sent to
    /// the worker with (`panel::mask::opened_with`): a mask made of one
    /// of these was made as the frame opened, unasked by the user, and
    /// is said in the log, not on the status line.
    pub(crate) opened_shapes: HashMap<Key, Shape>,
    /// The masks asked for again from their rows in this open: said on
    /// the status line once made, as a shape just added is.
    pub(crate) sought: std::collections::HashSet<Key>,
    /// The learned shapes a preset put in the open edit: one that finds
    /// nothing says so on the status line, not in a toast, since the
    /// user pressed a look and not that shape.
    pub(crate) preset_shapes: HashMap<Key, Shape>,
    /// What those did not find, each said once, since the last press.
    pub(crate) none_found: Vec<String>,
    /// The model store, to know what is there.
    pub(crate) store: Option<greycard_ai::Store>,
    /// What the lens database made of the open file.
    pub(crate) lens: LensReport,
    /// The lenses the LENS picker offers for it.
    pub(crate) lens_options: Vec<greycard_engine::lens::LensOption>,
    /// Another list of them come from a look at the profile folder
    /// while Find a lens is being typed in: held, so its rows do not
    /// move under the typing, and shown when the field lets go.
    pub(crate) lens_options_held: Option<Vec<greycard_engine::lens::LensOption>>,
    /// The frame the LENS filter and Maker row were last set for: a
    /// filter typed is kept while it stays open.
    pub(crate) lens_frame: Option<crate::versions::Key>,
    /// While Find a lens has words, the maker the Maker row showed when
    /// they began (none for All): the row goes back to it when they are
    /// cleared on a maker chosen meanwhile with no lens for the body.
    pub(crate) lens_search_maker: Option<Option<String>>,
    /// The camera profiles the profile directory holds, and the open
    /// file's camera, for the panel's list and its warning.
    /// Replaced through `panel::assets::set_profiles`, which lets go
    /// of what `profiles_kept` worked out from the last list.
    pub(crate) profiles: Vec<greycard_edit::camera::Entry>,
    pub(crate) profiles_kept: panel::assets::ProfilesKept,
    pub(crate) camera: (String, String),
    /// The other names the open file's camera is sold under.
    pub(crate) other_names: Vec<String>,
    /// The look tables the look directory holds, for the panel's list,
    /// as its listing had them (`panel::assets::take_looks`).
    pub(crate) looks: Vec<greycard_edit::look::Entry>,
    pub(crate) looks_kept: panel::assets::LooksKept,
    /// The files the edit names, read off the window's thread for the
    /// draw.
    pub(crate) by_name: panel::by_name::Named,
    /// The look the viewport draws through, and the section it was
    /// asked for: while that one's table is being read, the last one of
    /// the same frame, or none. `None` for the section has the file
    /// looked at again, which is what a re-listing sets it to.
    /// It is resolved through the gate for the picture's display
    /// curve, so the curve is part of what it was resolved for: a
    /// fitted table is no look under another curve.
    pub(crate) look: Option<greycard_core::lut::Look>,
    pub(crate) look_for: Option<(greycard_edit::LookLut, greycard_edit::DisplayCurve)>,
    /// The camera profile's tone curve the viewport and the dropper
    /// render with, and the choice and switch it was made for: made
    /// once the profile is read, the last one standing in until then.
    /// `None` for the key makes it again, which a re-listing of the
    /// profiles sets it to.
    pub(crate) profile_tone: Option<greycard_render::profile_tone::ProfileTone>,
    pub(crate) profile_tone_for: Option<(greycard_edit::camera::ProfileChoice, bool)>,
    /// The look list's groups the user has opened (true) or folded,
    /// by key (`greycard_edit::look::Listing::open`).
    pub(crate) look_groups_open: std::collections::BTreeMap<String, bool>,
    /// The profile list's camera groups the user has opened (true) or
    /// folded, by key, while every camera is shown
    /// (`greycard_edit::camera::Listing::open`).
    pub(crate) profile_groups_open: std::collections::BTreeMap<String, bool>,
    /// The look list's row under the pointer and the look previewed
    /// from it, drawn in place of `look` while it stands.
    pub(crate) look_hover: RefCell<panel::look_preview::Hover>,
    /// The profile the white balance is solved through, and the name
    /// it was resolved for: the edit's DCP (the Original's, for drawing
    /// it) when it names one that reads, else the file's own. The
    /// develop converts temperature and tint through the chosen
    /// profile's matrices, so the panel's preview and the neutral
    /// dropper have to use the same ones or they answer for a camera
    /// the picture was not developed as.
    pub(crate) white_profile: Option<(String, CameraProfile)>,
    /// The handles' positions on the view, one model for the life of
    /// the window: replaced, the handle under the pointer would be
    /// made anew mid-drag and lose the press.
    pub(crate) mask_handles: Rc<VecModel<Pt>>,
    /// A linear's lines on the view, one a handle, degrees.
    pub(crate) mask_line_angles: Rc<VecModel<f32>>,
    /// A curved linear's lines on the view, one a handle, as a Path's
    /// commands; none for a straight one.
    pub(crate) mask_line_curves: Rc<VecModel<slint::SharedString>>,
    /// An object's boxes and picks on the view.
    pub(crate) mask_boxes: Rc<VecModel<MaskBox>>,
    pub(crate) mask_picks: Rc<VecModel<MaskPick>>,
    /// The people a part may be of, outlined while one is picked.
    pub(crate) person_boxes: Rc<VecModel<PersonBox>>,
    /// The displays the system's color manager knows, primary first, for the panel's
    /// "System" choice.
    pub(crate) monitors: Vec<display::Monitor>,
    /// What the display table on the renderer was built for: the
    /// output space, the proof if one is on, and the monitor.
    pub(crate) lut_for: Option<(
        export::Output,
        Option<display::Proof>,
        display::MonitorProfile,
    )>,
    /// What the encoded path's table was built for: the monitor
    /// alone, since the camera's JPEG is sRGB and takes no proof.
    pub(crate) encoded_lut_for: Option<display::MonitorProfile>,
    /// The presets, as the store lists them, and the store.
    pub(crate) presets: Vec<Entry>,
    pub(crate) preset_store: Option<preset::Store>,
    /// The favorite presets and the list's folded sections, as the
    /// settings keep them (`panel::preset_list`).
    pub(crate) preset_favorites: Vec<String>,
    pub(crate) preset_folds: Vec<String>,
    /// What the group sheet up is asking for.
    pub(crate) preset_group_asked: Option<crate::panel::preset_list::GroupAsked>,
    /// A preset click's own words ("Muted Slide onto 3 frames"),
    /// waiting for the current frame's develop (its generation) to
    /// land: its "developing..." would otherwise take them away, and
    /// the landing puts them back. Of the kind their call site said
    /// they are: a finished action's word fades once they land.
    pub(crate) status_after_develop: Option<(u64, crate::panel::plate::Said)>,
    /// The status plate's finished word, on its timer, and the line
    /// the plate stands on under it.
    pub(crate) plate: crate::panel::plate::Plate,
    /// The hint the tool in hand put on the status line, which
    /// putting the tool down takes off while the line still says it.
    pub(crate) hint: Option<String>,
    /// A state shown in the viewport in place of the panel's while a
    /// history or snapshot row is under the pointer, and the status
    /// line it covers meanwhile.
    pub(crate) peek: Option<Edit>,
    /// The frame's Original on show in place of the edit, on its key,
    /// and the two pictures it swaps between.
    pub(crate) original: panel::original::Original,
    /// The frame's Original beside its edit (Y), and the renderer it
    /// is drawn on.
    pub(crate) beside: panel::beside::Beside,
    /// The edit of the picture still on the GPU after another file was
    /// chosen: the viewport shows that picture under this look until
    /// the new file's develop lands, rather than the new look over the
    /// old picture.
    pub(crate) held: Option<Edit>,
    /// The masks `held` is drawn with: its frame's learned rasters and
    /// depth map as they were when it was held, kept while it is and
    /// let go with it (`panel::mask::held_let_go`).
    pub(crate) held_masks: panel::mask::HeldMasks,
    pub(crate) status_kept: Option<slint::SharedString>,
    /// The view (the frame's size, the center, and the frame laid out)
    /// before a peek, put back after it: a hover over a row is not to
    /// lose a zoomed place.
    pub(crate) view_kept: Option<ViewKept>,
    /// The mask toggle as it was before a tool went in hand; the mask
    /// shows while a shape is placed, and the toggle comes back after,
    /// unless it was thrown meanwhile.
    pub(crate) show_mask_kept: Option<bool>,
    /// The look as the panel last showed it, read back from the panel
    /// where it is written (`show_edit`) and where it is changed
    /// (`mask::look_edited`), so the next change can tell a look slider
    /// from a shape control or the mask's Opacity.
    pub(crate) look_seen: RefCell<Option<greycard_edit::Look>>,
    /// The detail planes the shown develop came with: a mask's Detail
    /// moved to ask for one it lacks develops again
    /// (`panel::mask::detail_asks`).
    pub(crate) planes_wants: greycard_edit::DetailWants,
    /// The planes a develop has been asked for by a mask's Detail and
    /// has not yet brought: none asked for twice while one is on its
    /// way. Cleared when a develop lands.
    pub(crate) planes_asked: greycard_edit::DetailWants,
    pub(crate) generation: u64,
    /// The last open sent to the worker: its generation and its frame,
    /// the file and the version. What that open says of the frame is
    /// taken while the frame is still the one chosen, a develop asked
    /// since or not (`browser::opened_is_current`).
    pub(crate) open_sent: Option<(u64, crate::worker::DevelopOf)>,
    /// The frame on screen's file followed to other paths in this
    /// visit: the path it is at now, and every earlier one. What a job
    /// the worker was running on it says under an earlier path is the
    /// frame's (`browser::is_open_file`).
    pub(crate) moved_from: Option<(PathBuf, Vec<PathBuf>)>,
    /// The frame on screen's file moved while the worker held it under
    /// the old path: it is opened again under the new one by the
    /// follow's caller (`browser::reopen_moved`).
    pub(crate) reopen_due: bool,
    /// What the worker was last told of the open frame's neighbors, for
    /// them to be sent again once when what they are moves
    /// (`browser::neighbors_moved`).
    pub(crate) neighbors_sent: Option<crate::panel::browser::NeighborsSent>,
    /// Which way the strip is being walked, for which neighbors are
    /// sent (`browser::Walk`).
    pub(crate) walk: crate::panel::browser::Walk,
}

/// A zoom key's press waiting on its frame's focus point: the frame
/// (the version, not only the file), the zoom it went to, and whether
/// it was pressed in Cull or the lightbox's loupe, whose leaving or
/// entering drops it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FocusPending {
    pub(crate) frame: crate::versions::Key,
    pub(crate) level: f32,
    pub(crate) culling: bool,
}

/// Active zoom glide (`asked == 0.0` for Fit, `last` detects external view changes).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ZoomGlide {
    pub(crate) from: (f32, (f32, f32)),
    pub(crate) to: (f32, (f32, f32)),
    pub(crate) asked: f32,
    pub(crate) started: std::time::Instant,
    pub(crate) last: (f32, (f32, f32)),
}

/// Where a middle click's 200% came from: the zoom (0 for fit) and the
/// image pixel at the view's center, on which frame (the version, not
/// only the file) at which size (a turn swaps it), so a middle click
/// back anywhere else fits rather than land on a place in this one.
#[derive(Clone)]
pub(crate) struct ZoomBack {
    pub(crate) frame: Option<(crate::versions::Key, (u32, u32))>,
    pub(crate) zoom: f32,
    /// That zoom came from the wheel or a pinch (`Develop::zoom_free`).
    pub(crate) free: bool,
    pub(crate) center: (f32, f32),
}

/// The view a frame chosen arrives at with the zoom kept between
/// frames: the zoom of the frame left, and the place, as fractions of
/// the frame laid out, the frame's own from earlier this session or
/// else the one left.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Arriving {
    pub(crate) frame: crate::versions::Key,
    pub(crate) zoom: f32,
    /// That zoom came from the wheel or a pinch (`Develop::zoom_free`).
    pub(crate) free: bool,
    pub(crate) at: (f32, f32),
}

/// The view on a picture standing in for a develop
/// (`cull::stood_view`), for the develop of `generation` to take on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StoodView {
    pub(crate) generation: u64,
    /// Display pixels per pixel of the picture standing in.
    pub(crate) zoom: f32,
    /// A named level, which the develop takes as that level of itself;
    /// a free zoom keeps its scale on screen.
    pub(crate) named: bool,
    /// The view's center, as fractions of the picture standing in.
    pub(crate) at: (f32, f32),
    /// The picture standing in's width, in the units of `zoom`.
    pub(crate) width: f32,
    /// What the picture standing in shows of the frame.
    pub(crate) shows: Stood,
}

/// The frame on show as the render laid it out: the frame (the file
/// and the version) whose develop was drawn, none for no develop, the
/// geometry it was drawn under, the size of the source drawn and the
/// frame's own quarter turns clockwise it stands at (`Sidecar::turn`),
/// and the frame on the leveled plane, so a point of the frame can be
/// taken to the source and onto the next frame laid out of the same
/// picture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Laid {
    pub(crate) of: Option<(PathBuf, Option<Arc<str>>)>,
    pub(crate) geometry: greycard_edit::geometry::Geometry,
    pub(crate) source: (f32, f32),
    pub(crate) turn: u8,
    pub(crate) frame: greycard_edit::geometry::Frame,
}

/// A view kept across a peek: the frame's size, the center, and the
/// frame laid out.
pub(crate) type ViewKept = ((u32, u32), (f32, f32), Option<Laid>);

/// What a picture standing in for a develop shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Stood {
    /// The edit's picture: the frame as the develop shows it.
    Frame,
    /// The camera's: its frame where `cut`, else the whole sensor,
    /// turned and mirrored as the frame is, and nothing else.
    Camera { cut: bool },
}
