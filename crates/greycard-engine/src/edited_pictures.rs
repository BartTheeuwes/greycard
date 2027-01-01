//! Thumbnails from the edit: a frame with an edit shows its edit in the
//! strip, the grid, the lightbox, a versions compare and the develop
//! view's stand-in for its develop, and a frame without one keeps the
//! camera's JPEG. Cull on the camera's JPEG shows the camera's JPEG,
//! as its switch says; Developed is the switch for culling on the edit.
//!
//! The pictures made from an edit are kept in the thumbnail cache
//! beside the camera's, under the file's content hash, at each made size
//! (`made::MADE`) and at the local previews' 2048, with the edit's
//! develop key ([`greycard_edit::Edit::develop_key`]) in the place of the
//! camera's stamp and [`EDITED_RECIPE`] in the place of its recipe. The
//! camera's entries stay: they stand in until the edited ones land, and
//! they are the picture again when the edit is reset. Like the camera's,
//! an edited picture is kept as the camera's tag turns it and no
//! further: its crop and straighten are in it, and the frame's own
//! quarter turns and mirror are taken back out, so the strip and the
//! loupe turn it at draw time exactly as they turn the camera's.
//!
//! Which frames show an edit is [`Edited`]'s to say. A frame here is a
//! [`Key`]: a file's path and the version of it, the file's own for
//! none, since each version of a file is a line of its own with an
//! edit of its own, kept under its own key beside the others' under
//! the one content hash. The window tells it, with each list, which
//! frames it holds as edited (the index's `edited` for a frame standing
//! in from its row, the sidecar's edit against the frame's default for
//! one read); the key of each is found the first time a picture of it
//! is looked up, by reading its sidecar on the thumbnail's own thread,
//! and kept. A frame whose sidecar cannot
//! be read (its root offline) shows the last edited picture kept of its
//! content, since nothing else can say which it is.
//!
//! This part makes them one way only: from the open frame, for nothing.
//! When the window's develop has landed and the edit is saved, or the
//! frame is left with its develop in hand, the worker takes the picture
//! it already has (on the CPU, or read back from the viewport's texture
//! a whole factor smaller), and a thread of its own reduces it,
//! straightens and crops it, brings it to 2048 and finishes it as an
//! export at that size is finished, then shrinks that to the made sizes
//! and keeps them all. The cells showing the frame are then asked again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use greycard_core::image::WorkingImage;
use greycard_edit::Edit;
use greycard_edit::geometry::Geometry;
use greycard_library::thumbs::{Tag, Thumb};
use greycard_render::edges::Past;

pub use greycard_render::reduce::reduce;
use greycard_render::reduce::reduce_halves;

use crate::version_key::Key;
use crate::worker::ThumbCache;

/// The recipe the pictures made from an edit are kept under, where the
/// camera's carry `worker::thumb_recipe` (a raw's `THUMB_RECIPE`, a
/// picture file's that with `PICTURE_STEP` in its high byte): the high
/// bit says "made from the edit", so the two never name one entry. Raise the low bits when
/// the shrink, the un-turn or the encode below make another picture
/// from the same finished one; a change to the develop or the finish
/// is `greycard_edit::key::DEVELOP_RECIPE`'s, unless it changes these
/// pictures alone, which raise both recipes past every value either
/// held ([`RETIRED_RECIPES`]).
///
/// 0x8003: the resize to [`BIG`] keeps light over one and values under
/// zero, and a mask's Sharpen there is the delta between the resized
/// pictures, 2026-11-21. Raised here, not in `DEVELOP_RECIPE`, which
/// also names the learned masks' rasters.
///
/// 0x8005: the gamut op at the output in the clamp's place, for every
/// edit (`greycard_render::gamut`), 2026-11-22. Here and not in
/// `DEVELOP_RECIPE`: a change of finish is a change of the global look,
/// which a mask's print leaves out by design (`mask_base`), though the
/// models' preview, made through the finish, shows it.
///
/// 0x8007: the capture sharpen reads a merge's levels at its reference
/// frame's exposure (`SharpenOptions::at_headroom`), 2026-11-24. Here
/// and not in `DEVELOP_RECIPE`: the sharpen comes after the masks' tap,
/// so no mask's raster moves, and raising that would make every one
/// again.
///
/// 0x8009: the capture sharpen measures its radius on an X-Trans
/// mosaic, 2026-11-30. Here for 0x8007's reason.
///
/// 0x800b: the black and white reads its weights over a stretch of hue
/// from a wide mean (process 6), 2026-12-03. Here for 0x8005's reason.
///
/// 0x800d: the X-Trans CA anchors its estimates and edge means on the
/// first sample (process 7), 2026-12-05. Here with the process, as the
/// others; the CA is before the masks' tap, so a learned mask's raster
/// of an X-Trans frame keeps its key (`DEVELOP_RECIPE` is not raised).
///
/// 0x800f: Texture's wider epsilon and soft knee (process 8),
/// 2026-12-08. Here for 0x8007's reason: the Detail section comes after
/// the full develop's masks' tap. The reduced develop's models see
/// their picture through it, but only with Texture on, and as at 7 a
/// raster keeps its key rather than every mask be made again.
///
/// 0x8011: the X-Trans CA's shift fitted as a lens and its guards
/// widened above green's noise (process 9), 2026-12-15. Here for
/// 0x800d's reason: the CA is before the masks' tap, so a learned
/// mask's raster of an X-Trans frame keeps its key.
///
/// 0x8013: the profiled denoise's inverse corrects for the share of
/// the noise the demosaic kept (process 11), 2026-12-18. Here for
/// 0x800d's reason: the denoise is before the masks' tap, so a learned
/// mask's raster of a denoised frame keeps its key.
///
/// 0x8015: the X-Trans default demosaic blends Markesteijn with
/// bilinear where the picture is flat (process 12), 2026-12-18. Here
/// for 0x800d's reason: the demosaic is before the masks' tap, so a
/// learned mask's raster of an X-Trans frame keeps its key.
///
/// 0x8017: Dehaze scales its guided filter's epsilon and airlight floor
/// by a merge's headroom (process 15), 2026-12-20. Here and not in
/// `DEVELOP_RECIPE`: Dehaze is past the masks' tap, so no mask's raster
/// moves.
///
/// 0x8019: local contrast shifts Clarity's and Structure's shadow fade
/// and luminance floor by a merge's headroom (process 17), 2026-12-21.
/// Here and not in `DEVELOP_RECIPE`: the Detail section is past the
/// masks' tap.
///
/// 0x801b: the Bayer CA's shift fitted as a lens, and no correction
/// where none fits (process 18), 2026-12-24. Here for 0x800d's reason:
/// the CA is before the masks' tap, so a learned mask's raster of a
/// Bayer frame keeps its key.
///
/// 0x801d: the guide Highlights, Midtones, and Shadows read steeper at
/// an edge and placed by each pixel's own luminance (process 18 too),
/// 2026-12-24. Here for 0x8005's reason: a change of finish.
///
/// 0x801f: a mask's Refine edge leaves out the Exposure of a Light
/// section switched off (process 18 too), 2026-12-26. Here for 0x8005's
/// reason: the refining is the finish's, and a learned mask's raster is
/// kept from before it.
///
/// 0x8021: a Heal carries the light around it along its slope (process
/// 18 too), 2026-12-27. Here for 0x800d's reason: a repair is before
/// the finish, and a learned mask's raster is made from the picture
/// without its Heals.
///
/// 0x8023: that slope followed only as far as the rim bears it out, and
/// a stroke's light from across its width (process 18 too), 2026-12-27.
/// Here for 0x8021's reason.
///
/// 0x8025: the resample of the lens correction, and of a straighten or a
/// perspective, held to the range of the four pixels round each position
/// (process 18 too), 2026-12-28. Here for 0x800d's reason: the lens is
/// before the masks' tap, so a learned mask's raster of a corrected
/// frame keeps its key; and the straighten is past it.
///
/// 0x8027: a noisy Bayer raw's noise that comes in clumps is read at the
/// clumps' strength by both denoisers (process 18 too), 2026-12-31. Here
/// for 0x8013's reason: the denoise is before the masks' tap, so a
/// learned mask's raster of such a frame keeps its key.
///
/// On a Mac it also carries [`FP16_CHECKED_MAC`].
pub const EDITED_RECIPE: u16 = 0x8027 | FP16_CHECKED_MAC;

/// What a Mac's [`EDITED_RECIPE`] carries beside the low bits: the
/// learned denoiser's fp16 file, which ran on Core ML only, answered
/// some chips with blocks of black and white that passed its tile
/// check, and the pictures made from those answers are kept under the
/// recipe the others are; since its tiles are checked strictly
/// (`greycard_ai::denoise`), none kept before is read again on a Mac.
/// Nothing elsewhere, where fp16 never ran, so no picture there is
/// made again. A bit the edit's recipes never use otherwise (their low
/// bits are small), so a raise of the low bits never meets it. Not in
/// [`REDUCED_RECIPE`]: the reduced develop runs no denoise.
pub const FP16_CHECKED_MAC: u16 = if cfg!(target_os = "macos") { 0x4000 } else { 0 };

/// The recipe the pictures the reduced develop made are kept under
/// (`reduced`): the edit's too, and looked up after
/// [`EDITED_RECIPE`]'s, but made from the binned mosaic with no capture
/// sharpen and no denoise. The open frame's develop makes the edit's
/// pictures under [`EDITED_RECIPE`] when the frame is opened, and they
/// take these ones' place. 0x8028 with [`EDITED_RECIPE`]'s 0x8027.
pub const REDUCED_RECIPE: u16 = 0x8028;

/// The process the edit's recipes were last raised for, and the recipe:
/// a new process (`greycard_edit::PROCESS`) that changes the finish
/// alone, or the develop past the masks' tap, raises both recipes and
/// this with it. One re-keyed by the DNG, the Sony, or the picture
/// files' decode alone
/// (`greycard_edit::key::PROCESS_BY_DNG_DECODE`,
/// `greycard_edit::key::PROCESS_BY_SONY_DECODE`), or by the Negative's
/// measure in the develop key
/// (`greycard_edit::key::PROCESS_BY_NEGATIVE_MEASURE`) or conversion
/// (`greycard_edit::key::PROCESS_BY_NEGATIVE_CONVERT`), leaves both.
#[cfg(test)]
const RECIPE_FOR_PROCESS: (u32, u16) = (18, 0x8027);

/// The values the two recipes held before, never used again: a picture
/// kept under one is never asked for.
#[cfg(test)]
const RETIRED_RECIPES: [u16; 38] = [
    0x8001, 0x8002, 0x8003, 0x8004, 0x8005, 0x8006, 0x8007, 0x8008, 0x8009, 0x800a, 0x800b, 0x800c,
    0x800d, 0x800e, 0x800f, 0x8010, 0x8011, 0x8012, 0x8013, 0x8014, 0x8015, 0x8016, 0x8017, 0x8018,
    0x8019, 0x801a, 0x801b, 0x801c, 0x801d, 0x801e, 0x801f, 0x8020, 0x8021, 0x8022, 0x8023, 0x8024,
    0x8025, 0x8026,
];

/// Both recipes of the edit's pictures, in the order they are looked
/// up.
const EDIT_RECIPES: [u16; 2] = [EDITED_RECIPE, REDUCED_RECIPE];

/// The stamp the reduced develop keeps the pictures of an edit's `key`
/// under when they were made without the frame's depth, which a stage
/// of the edit reads (a lens blur; the owner's decision: a thumbnail
/// shows the blur only once the map is cached). Looked up after the
/// edit's own, and only while the map they wait on is not cached
/// ([`Edited::undepthed_stands`]), so once it is the frame is made again
/// with it.
pub fn undepthed(key: u64) -> u64 {
    // "lensblur"
    key ^ 0x6c65_6e73_626c_7572
}

/// The long edge of the larger picture, the one the culling loupe and
/// compare show: the local previews' own.
pub const BIG: u32 = crate::previews::SIZE;

/// How often work standing aside for the window looks again
/// ([`Edited::stand_aside`]).
const STAND_ASIDE_LOOK: std::time::Duration = std::time::Duration::from_millis(50);

/// The thumbnails' JPEG quality, the cache's own for them.
const THUMB_QUALITY: u8 = 90;

/// A frame's ISO as the window has it from its row (`Some(None)`: the
/// camera gave none; `None`: no row stood in for it), which the learned
/// blend's seed is judged against (`greycard_library::is_untouched`).
pub type Iso = Option<Option<u32>>;

/// Returned when another thread holds the edited-frames map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

/// What is known of a frame the window holds as edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    /// Its key is still to be read from its sidecar.
    Read,
    /// Its current edit's key.
    Key(u64),
    /// Its sidecar could not be read: the last picture kept of its
    /// content is the best there is.
    Unread,
}

/// A frame held as edited: what is known of its key, its ISO, and the
/// key its row in the index gave, if any.
///
/// The row's key is a first guess only: the index made it when it last
/// read the sidecar, under the looks, the lens database and the recipe
/// as they were then. Online the sidecar's own key is read the first
/// time a picture of the frame is looked up and wins; the row's stands
/// only for a frame whose sidecar cannot be read (its root offline),
/// where it is better than the picture kept last for the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    want: Want,
    iso: Iso,
    row: Option<u64>,
    /// The key the frame's line is at as far as the window knows while
    /// its key is to be read again: the key its save computed (`note`),
    /// or the one last found. A hint of what it may show, for the guard
    /// on another frame's pictures (`wanted_elsewhere`); none when the
    /// line changed under the window and nobody knows its key.
    hint: Option<u64>,
}

impl Held {
    fn read(iso: Iso) -> Self {
        Self {
            want: Want::Read,
            iso,
            row: None,
            hint: None,
        }
    }

    /// Held with its key to be read, and the key its row gives as the
    /// guess for when it cannot be.
    fn from_row(iso: Iso, key: Option<u64>) -> Self {
        Self {
            want: Want::Read,
            iso,
            row: key,
            hint: None,
        }
    }

    /// Whether the frame may show `key`: it does, or its own key is not
    /// found yet and its hint is `key`, or it has none. A frame still to
    /// read its key whose line is known to be at another key is not
    /// holding `key`'s pictures.
    fn may_show(&self, key: u64) -> bool {
        match self.want {
            Want::Key(k) => k == key,
            Want::Read | Want::Unread => self.hint.is_none_or(|h| h == key),
        }
    }

    /// Best known develop key for this frame (see [`Edited::key_held`]).
    fn known(&self) -> Option<u64> {
        match self.want {
            Want::Key(k) => Some(k),
            Want::Read | Want::Unread => self.hint.or(self.row),
        }
    }

    /// What it shows when its sidecar is not read: the key found, else
    /// the row's, else the picture kept last for its content.
    fn unread(&self) -> Shows {
        match (self.want, self.row) {
            (Want::Key(k), _) => Shows::Edit(k),
            (_, Some(k)) => Shows::Edit(k),
            _ => Shows::Newest,
        }
    }
}

/// What a frame shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    /// The camera's JPEG: no edit.
    Camera,
    /// The pictures kept under this key, the camera's until they are.
    Edit(u64),
    /// The picture of the edit kept last for its content, whatever its
    /// key.
    Newest,
}

/// What a frame's thumbnail is of as the pool hands it to the window,
/// for the tile's marks: the camera's, the edit's, or the camera's
/// standing in for an edit whose pictures are not kept, on their way
/// or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Picture {
    /// The frame shows no edit (or there is no cache to keep an edit's
    /// pictures in): the camera's picture is the frame's.
    #[default]
    Camera,
    /// The picture of the frame's edit as it stands.
    Edit,
    /// The edit's pictures are not kept yet: the camera's stands in
    /// until they are made.
    Behind,
    /// The edit's pictures could not be made under its key (a failed
    /// develop, a look or a model not there): the camera's stands in.
    Unmade,
}

/// Result of [`Edited::tile_wants`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileWants {
    /// Needs reduced pictures made under this key.
    Made(u64),
    /// Nothing to make: already cached, not a tile, or cache is off.
    Nothing,
    /// Cannot be developed because the file or sidecar is unreadable.
    Unreadable,
}

/// Which frames show an edit and under what key, with the cache their
/// pictures are kept in and the thread that makes them.
pub struct Edited {
    cache: ThumbCache,
    wants: Mutex<HashMap<Key, Held>>,
    keeper: Keeper,
    /// The pictures being made or waiting to be, by content hash and
    /// key, so a second save of the same picture before the first is
    /// kept (a develop landing, then a rating) makes it once.
    in_hand: InHand,
    /// The lens database the develop reads, by where it was found and
    /// when it was made ([`lens_database`]): part of every key whose
    /// edit corrects the lens by its profile.
    lenses: Mutex<Option<String>>,
    /// The frame open in the editor, whose pictures the worker keeps
    /// from its own develop: the reduced develop never takes it, and
    /// runs one at a time while there is one (`thumbpool`). None while
    /// culling, in the grid, or with no frame open.
    open: Mutex<Option<Key>>,
    /// When the window last asked for a develop, one ended, or a
    /// control on the frame moved (a slider's preview, which asks for
    /// no develop until it rests): the background work waits for the
    /// editor to be quiet (`reduced::begin`, the prefetch's quiet, a
    /// save's pictures) and stands aside when it is not.
    touched: Mutex<Instant>,
    /// The worker is making a neighbor's base onto its shelf: the
    /// reduced develops wait for it, so the two decoded frames beside
    /// the open one are never in hand at once.
    prefetching: std::sync::atomic::AtomicBool,
    /// The look and profile directories the keys read: the user's
    /// (`None`), or a test's.
    dirs: Mutex<Option<(PathBuf, PathBuf)>>,
    /// What the keys found so far were made under
    /// (`greycard_edit_io::key::keys_made_under`): a look or a profile
    /// written, refitted, renamed or removed since moves it
    /// ([`Edited::files_moved`]).
    made_under: Mutex<String>,
    /// The pictures kept without the frame's depth ([`undepthed`]), by
    /// content hash and key, and the file the depth's answer is kept in
    /// once made, which ends them (none where the depth is kept in no
    /// file: the window's round alone ends them then,
    /// [`Edited::depth_arrived`]). Not kept across runs: such a picture
    /// not known here counts as not kept, and the reduced develop notes
    /// it again without a decode where its map is still not made.
    undepthed: Mutex<HashMap<(String, u64), DepthWait>>,
    /// The frames a view shows developed whether or not they hold an
    /// edit (Compare on Developed's tiles), each with what a raw with no
    /// sidecar starts with by the window's settings: one with no edit
    /// shows the pictures of the edit the one-frame view opens it with
    /// ([`Edited::shows_tile`]), its thumbnail the camera's all the same.
    tiles: Mutex<HashMap<Key, greycard_edit_io::on_disk::Fresh>>,
}

/// What the reduced develop's pictures wait on when they are made
/// without the frame's depth: the file its answer is kept in once made
/// (`Ai::develop_depth_file`), if it is kept in one, and that file as
/// it stood when the cache could not read it, if it was there (damaged,
/// or half written): only a file that is there and not that one is a
/// map made, so one that will not read never sends the frame round
/// again and again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepthWait {
    file: Option<PathBuf>,
    unread: Option<(u64, Option<std::time::SystemTime>)>,
}

impl DepthWait {
    /// The wait on the answer file `file`, asked just after the cache
    /// could not read it: as it stands now, if it is there, it is not a
    /// map made.
    pub fn on(file: Option<PathBuf>) -> Self {
        let unread = file.as_deref().and_then(Self::stat);
        Self { file, unread }
    }

    fn stat(path: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
        let m = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
        Some((m.len(), m.modified().ok()))
    }

    /// Whether the map waited on is made: its file is there, and not as
    /// the cache found it unreadable.
    fn made(&self) -> bool {
        self.file
            .as_deref()
            .and_then(Self::stat)
            .is_some_and(|now| Some(now) != self.unread)
    }
}

type Frame = Option<greycard_core::raw::CameraFrame>;

/// The camera frame of each raw that may have one
/// ([`greycard_core::decode::may_have_camera_frame`]), by path, from
/// two sources kept apart. What a row read or a decode told
/// ([`note_camera`], [`note_decoded`]) is kept unbounded: a row is in
/// memory anyway, and a decode is the last word. What a file's head
/// said ([`camera_of`]) is kept up to `held` entries, the map emptied
/// past that, to be read again; a told entry wins over a read one.
pub struct Cameras {
    told: HashMap<PathBuf, Frame>,
    read: HashMap<PathBuf, Frame>,
    held: usize,
}

impl Cameras {
    pub fn new(held: usize) -> Self {
        Self {
            told: HashMap::new(),
            read: HashMap::new(),
            held,
        }
    }

    /// What is known of `path`: `Some(frame)` told or read, `None` not
    /// known.
    pub fn known(&self, path: &Path) -> Option<Frame> {
        self.told.get(path).or_else(|| self.read.get(path)).copied()
    }

    /// Told by a row read or a decode; true when that moved the frame
    /// known.
    pub fn tell(&mut self, path: &Path, camera: Frame) -> bool {
        let before = self.known(path).flatten();
        self.read.remove(path);
        self.told.insert(path.to_path_buf(), camera);
        before != camera
    }

    /// Read from the head.
    pub fn read(&mut self, path: &Path, camera: Frame) {
        if self.read.len() >= self.held && !self.read.contains_key(path) {
            self.read.clear();
        }
        self.read.insert(path.to_path_buf(), camera);
    }

    /// The row says its tags are not read: nothing known stands.
    pub fn forget(&mut self, path: &Path) {
        self.told.remove(path);
        self.read.remove(path);
    }
}

static CAMERAS: std::sync::LazyLock<Mutex<Cameras>> =
    std::sync::LazyLock::new(|| Mutex::new(Cameras::new(CAMERAS_READ_HELD)));

/// The most head reads [`CAMERAS`] keeps.
const CAMERAS_READ_HELD: usize = 1 << 16;

/// The camera frame of the file at `path`, as told or read: what its
/// keys take, and what the camera's pictures of it are cut to
/// (`worker::thumbs::cut_to_camera`). Reads the file's head on a miss
/// (`decode::camera_frame_path`, which takes the frame as the decode
/// does), so only for a thread that reads the file anyway (a thumbnail
/// made, a decode, a develop); a read that fails is not kept, and is
/// tried again when next asked. [`camera_known`] reads nothing.
pub fn camera_of(path: &Path) -> Frame {
    if let Some(c) = CAMERAS.lock().expect("cameras").known(path) {
        return c;
    }
    if !greycard_core::decode::may_have_camera_frame(path) {
        return None;
    }
    match greycard_core::decode::camera_frame_path(path) {
        Ok(read) => {
            CAMERAS.lock().expect("cameras").read(path, read);
            read
        }
        Err(e) => {
            tracing::debug!("{}: the camera's frame: {e}", path.display());
            None
        }
    }
}

/// The camera frame of the file at `path` when it is known (told or
/// read before), with nothing read: for the window's thread, and for a
/// picture of a file out of reach or not yet read over a share.
pub fn camera_known(path: &Path) -> Frame {
    camera_state(path).flatten()
}

/// What is known of the camera frame of the file at `path`, with
/// nothing read: `None` when nothing is, `Some(None)` when it is known
/// that the camera framed the whole.
pub fn camera_state(path: &Path) -> Option<Frame> {
    CAMERAS.lock().expect("cameras").known(path)
}

/// Whether [`note_camera`] of `row`, or [`forget_camera`] where the row
/// has none read, would leave what is known of the file at `path` as it
/// is.
pub fn camera_is(path: &Path, row: Option<Frame>) -> bool {
    !greycard_core::decode::may_have_camera_frame(path) || camera_state(path) == row
}

/// The camera frame of the file at `path` as its index row, read, holds
/// it. True when that moved what was known of it, so the pictures cut
/// to it are asked for again.
pub fn note_camera(path: &Path, camera: Frame) -> bool {
    if !greycard_core::decode::may_have_camera_frame(path) {
        return false;
    }
    CAMERAS.lock().expect("cameras").tell(path, camera)
}

/// The camera frame a decode of the file at `path` took
/// (`Shot::camera_frame`, checked against the decoder's crop): the
/// last word, over a row's or a head's, so the thumbnails, the
/// stand-in and the keys frame as the develop does.
pub fn note_decoded(path: &Path, camera: Frame) {
    if greycard_core::decode::may_have_camera_frame(path) {
        CAMERAS.lock().expect("cameras").tell(path, camera);
    }
}

/// The file at `path` has a row whose maker's tags are not read: what
/// was known of its frame goes, to be read with them.
pub fn forget_camera(path: &Path) {
    CAMERAS.lock().expect("cameras").forget(path);
}

/// The pictures in hand, and word to whoever waits on one when any is
/// let go ([`Edited::wait_in_hand`]).
type InHand = Arc<(Mutex<Hands>, std::sync::Condvar)>;

/// A picture in hand: its content hash, key, and recipe.
type Which = (String, u64, u16);

/// The pictures in hand, and those of them whose content was written
/// over while they were (`Edited::content_rewritten`): made of bytes
/// that are gone, they are never kept. Each leaves both with its
/// making, so neither outgrows what is in hand.
#[derive(Default)]
pub struct Hands {
    held: std::collections::HashSet<Which>,
    written_over: std::collections::HashSet<Which>,
    /// How many wait on a picture in hand now: for a test's stage.
    #[cfg(any(test, feature = "testing"))]
    waiting: usize,
}

/// A picture in hand on the keeping thread, let go when the making that
/// holds it is done or dropped unbegun.
pub struct Marked {
    in_hand: InHand,
    which: Which,
}

impl Drop for Marked {
    fn drop(&mut self) {
        let (hands, let_go) = &*self.in_hand;
        if let Ok(mut hands) = hands.lock() {
            hands.held.remove(&self.which);
            hands.written_over.remove(&self.which);
        }
        let_go.notify_all();
    }
}

/// The lens database a develop reads now, named by the directory it is
/// found in (the first of `greycard_lens::Store::candidates` with any
/// XML in it, which is the one `Store::load` reads) and the fetch's
/// `timestamp.txt` there: a fetch or an update moves it. With the
/// matching's version, [`greycard_lens::MATCHING`]: the same database
/// matched another way gives a file another profile. `None` with none.
/// A listing or two and one small read, never the database.
pub fn lens_database() -> Option<String> {
    let store = greycard_lens::Store::user().ok()?;
    let dir = store.candidates().into_iter().find(|dir| {
        std::fs::read_dir(dir).is_ok_and(|mut entries| {
            entries.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "xml")))
        })
    })?;
    Some(lens_database_named(&dir))
}

/// [`lens_database`] for the database in `dir`.
pub(crate) fn lens_database_named(dir: &std::path::Path) -> String {
    let made = std::fs::read_to_string(dir.join("timestamp.txt")).unwrap_or_default();
    format!(
        "{} {} matching {}",
        dir.display(),
        made.trim(),
        greycard_lens::MATCHING
    )
}

impl Edited {
    pub fn new(cache: ThumbCache) -> Self {
        let this = Self {
            cache,
            wants: Mutex::new(HashMap::new()),
            keeper: Keeper::default(),
            in_hand: Arc::default(),
            lenses: Mutex::new(lens_database()),
            open: Mutex::new(None),
            touched: Mutex::new(Instant::now()),
            prefetching: std::sync::atomic::AtomicBool::new(false),
            dirs: Mutex::new(None),
            made_under: Mutex::new(String::new()),
            undepthed: Mutex::new(HashMap::new()),
            tiles: Mutex::new(HashMap::new()),
        };
        *this.made_under.lock().expect("made under") = this.under_now();
        // The index makes its keys with the same name.
        greycard_library::set_lens_database(this.lenses());
        this
    }

    /// The frame open in the editor, or none (culling, the grid, no
    /// frame). Whether that changed.
    pub fn set_open(&self, frame: Option<Key>) -> bool {
        let mut open = self.open.lock().expect("open frame");
        let changed = *open != frame;
        *open = frame;
        changed
    }

    /// Whether `frame` is the one open in the editor: another version
    /// of the open file is not.
    pub fn is_open(&self, frame: &Key) -> bool {
        self.open.lock().expect("open frame").as_ref() == Some(frame)
    }

    /// A develop was asked for or ended, or a control on the frame
    /// moved.
    pub fn touch(&self) {
        *self.touched.lock().expect("touched") = Instant::now();
    }

    /// A develop the worker began at `began` ended, which is a touch as
    /// any end is ([`Edited::touch`]): when that was, if nothing else
    /// had touched the editor since the develop began.
    pub fn touch_at_rest(&self, began: Instant) -> Option<Instant> {
        let mut touched = self.touched.lock().expect("touched");
        let at_rest = *touched <= began;
        *touched = Instant::now();
        at_rest.then_some(*touched)
    }

    /// How long since a develop was last asked for or ended, or a
    /// control on the frame last moved.
    pub fn idle_for(&self) -> std::time::Duration {
        self.touched.lock().expect("touched").elapsed()
    }

    /// Whether the editor was touched ([`Edited::touch`]) after `at`.
    pub fn touched_after(&self, at: Instant) -> bool {
        *self.touched.lock().expect("touched") > at
    }

    /// Whether the window is at work on a frame open in the editor: it
    /// has been quiet for less than [`crate::reduced::IDLE`].
    pub fn window_at_work(&self) -> bool {
        self.any_open() && self.idle_for() < crate::reduced::IDLE
    }

    /// Stand aside for the window: while a frame is open in the editor
    /// and it has been quiet for less than [`crate::reduced::IDLE`],
    /// wait until it has. How long that was. For background work that
    /// can pause on a thread of its own holding little (a reduced
    /// develop before its finish), so a slider moved meanwhile has the
    /// machine and the card, and nothing made so far is thrown away.
    pub fn stand_aside(&self) -> std::time::Duration {
        let started = Instant::now();
        loop {
            let idle = self.idle_for();
            if !self.any_open() || idle >= crate::reduced::IDLE {
                return started.elapsed();
            }
            std::thread::sleep((crate::reduced::IDLE - idle).min(STAND_ASIDE_LOOK));
        }
    }

    /// The worker's prefetch of a neighbor's base begins (`true`) or
    /// ends.
    pub fn set_prefetching(&self, on: bool) {
        self.prefetching
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the worker is making a neighbor's base.
    pub fn prefetching(&self) -> bool {
        self.prefetching.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether any frame is open in the editor.
    pub fn any_open(&self) -> bool {
        self.open.lock().expect("open frame").is_some()
    }

    /// The ISO the frame is held with, as its row gave it.
    pub fn iso_of(&self, frame: &Key) -> Iso {
        self.wants().get(frame).and_then(|h| h.iso)
    }

    /// What `frame`'s thumbnail is of now, and the key of the edit it is
    /// behind: the camera's for a frame held as no edit, with no cache to
    /// keep pictures in, or not to be read; the edit's when every picture
    /// of its key is kept (offline, the newest kept); else behind it,
    /// under that key (`Picture::Unmade` is the reducer's to say). Reads
    /// the sidecar for the key when that is not known yet, so on a
    /// thumbnail's thread.
    pub fn picture(&self, frame: &Key) -> (Picture, Option<u64>) {
        if !self.holds(frame) || !self.cache_on() {
            return (Picture::Camera, None);
        }
        match self.shows(frame) {
            Shows::Camera => (Picture::Camera, None),
            Shows::Newest => (Picture::Edit, None),
            Shows::Edit(key) => match greycard_library::hash_file(&frame.path) {
                Ok(hash) if self.all_kept(&hash, key) => (Picture::Edit, None),
                Ok(_) => (Picture::Behind, Some(key)),
                Err(_) => (Picture::Camera, None),
            },
        }
    }

    fn wants(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Held>> {
        self.wants.lock().expect("edited frames")
    }

    /// The lens database's name for the keys ([`lens_database`]).
    pub fn lenses(&self) -> Option<String> {
        self.lenses.lock().expect("edited lenses").clone()
    }

    /// The lens database changed (fetched, or updated): every key found
    /// is read again, since a key of an edit that corrects the lens
    /// names the database. Whether it changed.
    pub fn set_lenses(&self, now: Option<String>) -> bool {
        let mut lenses = self.lenses.lock().expect("edited lenses");
        if *lenses == now {
            return false;
        }
        *lenses = now.clone();
        drop(lenses);
        greycard_library::set_lens_database(now);
        *self.made_under.lock().expect("made under") = self.under_now();
        // A look moved since is in that too, and [`Edited::files_moved`]
        // will find nothing to say of it.
        let (looks, profiles) = self.key_dirs();
        greycard_edit_io::key::forget_kept(looks.as_deref(), profiles.as_deref());
        self.read_all_again();
        true
    }

    /// Every frame held under a key found has its key read again from
    /// its sidecar when it is next looked up.
    fn read_all_again(&self) {
        for held in self.wants().values_mut() {
            held.want = Want::Read;
        }
    }

    /// What keys are made under now: the recipe, the lens database, the
    /// look and profile directories as they stand.
    fn under_now(&self) -> String {
        let lenses = self.lenses();
        // Let go of before the walk: the window's thread takes it for a
        // key ([`Edited::key_known`]).
        let (looks, profiles) = self.key_dirs();
        greycard_edit_io::key::keys_made_under_in(
            looks.as_deref(),
            profiles.as_deref(),
            lenses.as_deref(),
        )
    }

    /// A look or a profile may have been written, refitted, renamed or
    /// removed (the camera match's fit, a look removed or renamed, the
    /// LOOK or CAMERA PROFILE section read again): when what the keys
    /// are made under moved, every frame held under a key has it read
    /// again, as a new lens database has (`set_lenses`). Whether it
    /// moved, which is when the cells ask again and the index's keys go.
    /// A walk of the two directories, nothing read: for a thread, not the
    /// window's.
    pub fn files_moved(&self) -> bool {
        let now = self.under_now();
        let mut was = self.made_under.lock().expect("made under");
        if *was == now {
            return false;
        }
        *was = now;
        drop(was);
        let (looks, profiles) = self.key_dirs();
        greycard_edit_io::key::forget_kept(looks.as_deref(), profiles.as_deref());
        self.read_all_again();
        true
    }

    /// The film's pack read, or read again after a download: a film
    /// keyed before as off, or as neither while the read was out
    /// (`film::keyed`), keys otherwise now, so every frame held under a
    /// key has it read again when it is next looked up, as after
    /// [`Edited::files_moved`].
    pub fn film_moved(&self) {
        self.read_all_again();
    }

    /// The frames held as edited.
    pub fn held_frames(&self) -> Vec<Key> {
        self.wants().keys().cloned().collect()
    }

    /// The keys read with the looks and profiles in these directories:
    /// for a test.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_dirs(&self, looks: PathBuf, profiles: PathBuf) {
        *self.dirs.lock().expect("key dirs") = Some((looks, profiles));
        *self.made_under.lock().expect("made under") = self.under_now();
    }

    /// The key of `edit` on the file at `path` under the lens database
    /// the develop reads now, the file's camera frame taken in as the
    /// index takes it (`greycard_edit::key::framed_key`).
    pub fn key_of(&self, path: &Path, edit: &Edit) -> u64 {
        // A film that acts in the edit is keyed by the pack's read, which
        // this thread (never the window's) waits for; nothing else does.
        if edit.film.acts() {
            crate::film::pack();
        }
        self.key_under(edit, path, camera_of(path), |edit, looks, profiles, l| {
            Some(greycard_edit_io::key::develop_key_in(
                edit, looks, profiles, l,
            ))
        })
        .expect("a key read now is always one")
    }

    /// [`Edited::key_of`] with the camera's frame as known, and the look
    /// and the profile as they were last read for a key: nothing is
    /// looked at on disk, so the window's thread may ask. A frame whose
    /// row is not read yet gets its edit's own key, and a table replaced
    /// a moment ago its old one, a hint the thumbnail's read corrects.
    /// `None` when the edit names a look or a profile no key has been
    /// made with yet.
    pub fn key_known(&self, path: &Path, edit: &Edit) -> Option<u64> {
        self.key_under(
            edit,
            path,
            camera_known(path),
            greycard_edit_io::key::develop_key_kept,
        )
    }

    /// The look and the profile directories the keys are made under.
    fn key_dirs(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        match self.dirs.lock().expect("key dirs").clone() {
            Some((looks, profiles)) => (Some(looks), Some(profiles)),
            None => (
                greycard_edit_io::looks::store_dir(),
                greycard_edit_io::profiles::store_dir(),
            ),
        }
    }

    fn key_under(
        &self,
        edit: &Edit,
        path: &Path,
        camera: Option<greycard_core::raw::CameraFrame>,
        make: impl Fn(&Edit, Option<&Path>, Option<&Path>, Option<&str>) -> Option<u64>,
    ) -> Option<u64> {
        let lenses = self.lenses();
        // The film keyed as it acts here: a film carried to a machine
        // with no pack keys as the picture made without it, and one
        // keyed before the pack's read answers keys as neither.
        let (keyed, unread) = crate::film::keyed(edit);
        let edit = &*keyed;
        let (looks, profiles) = self.key_dirs();
        let key = make(
            edit,
            looks.as_deref(),
            profiles.as_deref(),
            lenses.as_deref(),
        )?;
        let key = match unread {
            Some(salt) => {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (key, salt, "film unread").hash(&mut h);
                h.finish()
            }
            None => key,
        };
        Some(Self::framed(key, edit, path, camera))
    }

    /// An edit's develop key `key` on the file at `path` as its pictures
    /// are kept: the file's decode and the camera's frame taken in.
    pub(crate) fn framed(
        key: u64,
        edit: &Edit,
        path: &Path,
        camera: Option<greycard_core::raw::CameraFrame>,
    ) -> u64 {
        let key = greycard_edit::key::decode_key(key, path);
        greycard_edit::key::framed_key(
            key,
            edit.geometry.crop.is_none(),
            matches!(
                edit.geometry.aspect,
                greycard_edit::geometry::Aspect::Ratio { .. }
            ),
            camera.as_ref(),
        )
    }

    /// A new list: these frames are held as edited (true) or not, each
    /// with its ISO and the key its row gives, if any. An edited one
    /// without a key from its row has it read from its sidecar when it
    /// is next looked up; the frames of other lists are forgotten.
    pub fn note_all(&self, list: impl IntoIterator<Item = (Key, bool, Iso, Option<u64>)>) {
        let wants: HashMap<Key, Held> = list
            .into_iter()
            .filter(|(_, edited, _, _)| *edited)
            .map(|(frame, _, iso, key)| (frame, Held::from_row(iso, key)))
            .collect();
        *self.wants() = wants;
    }

    /// One frame saved, or found changed on disk: held as edited or not,
    /// its key read again when next looked up. `key` is the key its line
    /// is at now, when the caller knows it (a save computes it from the
    /// edit it wrote); none when the line changed under the window. It
    /// is the frame's hint until its key is read: what the frame may
    /// show, which the guard on another frame's pictures asks, so a
    /// line whose edit moved (a swap, a paste onto it) never keeps the
    /// key it was at before. Whether the frame was or is edited, which
    /// is when its pictures may have changed.
    pub fn note(&self, frame: &Key, edited: bool, iso: Iso, key: Option<u64>) -> bool {
        let mut wants = self.wants();
        let was = if edited {
            wants.insert(
                frame.clone(),
                Held {
                    hint: key,
                    ..Held::read(iso)
                },
            )
        } else {
            wants.remove(frame)
        };
        edited || was.is_some()
    }

    /// What the window holds of one frame changed (its row came in, or
    /// its sidecar was read): held as edited or not from now on, a key
    /// already found kept unless the row gives another than it gave
    /// before, when the sidecar is read again (the row's key is the
    /// guess for when it cannot be). Whether that changed what it
    /// shows, which is when its pictures change.
    pub fn hold(&self, frame: &Key, edited: bool, iso: Iso, key: Option<u64>) -> bool {
        let mut wants = self.wants();
        match (edited, wants.get_mut(frame)) {
            (true, None) => {
                wants.insert(frame.clone(), Held::from_row(iso, key));
                true
            }
            (true, Some(held)) => {
                held.iso = iso;
                // Another key from the row: the sidecar moved under it,
                // and its own key is read again on the next lookup.
                match key {
                    Some(k) if held.row != Some(k) => {
                        held.row = Some(k);
                        held.want = Want::Read;
                        true
                    }
                    _ => false,
                }
            }
            (false, Some(_)) => {
                wants.remove(frame);
                true
            }
            (false, None) => false,
        }
    }

    /// The key the frame is held at as far as it is known, nothing read:
    /// `None` when it is not held as edited, `Some(None)` when it is but
    /// its key is not known yet; the key found, else its save's hint,
    /// else its row's. What a save compares its new key with, to tell a
    /// change of the picture from a rating.
    pub fn key_held(&self, frame: &Key) -> Option<Option<u64>> {
        self.wants().get(frame).map(Held::known)
    }

    /// Run `work` while holding the map lock, matching [`Edited::settle_key`].
    #[cfg(test)]
    pub(crate) fn while_held(&self, work: impl FnOnce()) {
        let _wants = self.wants();
        work();
    }

    /// Non-blocking version of [`Edited::key_held`]. Returns [`Busy`] if
    /// another thread holds the map lock (for example during
    /// [`Edited::settle_key`]).
    pub fn try_key_held(&self, frame: &Key) -> Result<Option<Option<u64>>, Busy> {
        match self.wants.try_lock() {
            Ok(wants) => Ok(wants.get(frame).map(Held::known)),
            Err(_) => Err(Busy),
        }
    }

    /// True when the frame is held as edited with no key (unreadable
    /// sidecar and no row key). No develop starts for it, and the last
    /// cached picture for its content stays up.
    pub fn keyless(&self, frame: &Key) -> bool {
        self.wants()
            .get(frame)
            .is_some_and(|held| held.want == Want::Unread && held.row.is_none())
    }

    /// Whether the frame is held as edited.
    pub fn holds(&self, frame: &Key) -> bool {
        self.wants().contains_key(frame)
    }

    /// The key this frame was last shown under, when one was found, on
    /// a `wants` already locked, for a check-and-set that holds one
    /// lock throughout.
    fn shown_key_in(wants: &HashMap<Key, Held>, frame: &Key) -> Option<u64> {
        match wants.get(frame) {
            Some(Held {
                want: Want::Key(k), ..
            }) => Some(*k),
            _ => None,
        }
    }

    /// The frame's pictures are kept under `key`, or its sidecar was
    /// found to make `key`: it shows them from now on, and the pictures
    /// of the key it showed before are taken out of the cache. Only that
    /// key's, a key it was found to show and not its row's guess:
    /// another copy of the same content may show its own. Whether that
    /// changed what it shows.
    pub fn settle_key(&self, frame: &Key, hash: &str, key: u64, iso: Iso) -> bool {
        // The whole check-and-set under one lock: with the lookups and
        // the insert in separate ones, a version of the same file
        // settled in between would have its `Held` overwritten here,
        // and its key's pictures taken out while it shows them.
        let mut wants = self.wants();
        let was = Self::shown_key_in(&wants, frame);
        let stale = was.filter(|&old| old != key && !Self::wanted_elsewhere_in(&wants, frame, old));
        let row = wants.get(frame).and_then(|h| h.row);
        wants.insert(
            frame.clone(),
            Held {
                want: Want::Key(key),
                iso,
                row,
                hint: Some(key),
            },
        );
        // The removal under the same lock: a version of the same file
        // settling onto `old` in between would find its pictures kept,
        // and then have them taken out. `remove_key` locks only the
        // cache, and nothing in this file takes the cache and then
        // `wants`, so the wants → cache order cannot deadlock.
        if let Some(old) = stale {
            self.remove_key(hash, old);
        }
        drop(wants);
        was != Some(key)
    }

    /// Whether another frame of the same file than `frame` shows `key`,
    /// or may (`Held::may_show`): one still to read its own key whose key
    /// last found was `key`, or that never found one. A version at the
    /// same edit as its file's own (a New version's first state, the two
    /// sides of a swap) is the case: its pictures under that key are not
    /// this frame's to take out until it has found a key of its own. A
    /// frame that last showed another key, and another file at the same
    /// key (its pictures are under its own hash), are no reason to keep
    /// ours.
    /// On a `wants` already locked, for a check-and-set that holds one
    /// lock throughout.
    fn wanted_elsewhere_in(wants: &HashMap<Key, Held>, frame: &Key, key: u64) -> bool {
        wants
            .iter()
            .any(|(other, held)| other != frame && other.path == frame.path && held.may_show(key))
    }

    /// Every picture of `key` for content `hash` taken out, under both
    /// recipes; how many. Runs under the `wants` lock, so that no
    /// settle can land between the stale-key decision and the removal.
    fn remove_key(&self, hash: &str, key: u64) -> usize {
        #[cfg(any(test, feature = "testing"))]
        assert!(
            self.wants.try_lock().is_err(),
            "remove_key must run while holding the wants lock"
        );
        self.undepthed
            .lock()
            .expect("undepthed")
            .remove(&(hash.to_string(), key));
        match self.cache.lock().expect("thumbnail cache").as_mut() {
            Some(cache) => {
                EDIT_RECIPES
                    .iter()
                    .map(|&recipe| cache.remove_tag(hash, Tag { recipe, stamp: key }))
                    .sum::<usize>()
                    + cache.remove_tag(
                        hash,
                        Tag {
                            recipe: REDUCED_RECIPE,
                            stamp: undepthed(key),
                        },
                    )
            }
            None => 0,
        }
    }

    /// What `frame` shows, its sidecar read here for its key when that
    /// is not known yet: on a thumbnail's thread or a loupe's, never the
    /// window's.
    pub fn shows(&self, frame: &Key) -> Shows {
        let held = self.wants().get(frame).copied();
        let Some(held) = held else {
            return Shows::Camera;
        };
        match held.want {
            Want::Key(k) => Shows::Edit(k),
            Want::Unread => held.unread(),
            Want::Read => {
                let read = read_key(frame, held.iso, |e| self.key_of(&frame.path, e));
                let mut wants = self.wants();
                // A save or a keep since the read began has the last word.
                if wants.get(frame) != Some(&held) {
                    drop(wants);
                    return self.shows(frame);
                }
                let want = match read {
                    Read::Key(k) => Want::Key(k),
                    Read::Default => {
                        wants.remove(frame);
                        return Shows::Camera;
                    }
                    Read::Unread => Want::Unread,
                };
                let now = Held { want, ..held };
                wants.insert(frame.clone(), now);
                now.unread()
            }
        }
    }

    /// The frames a view shows developed, with or without an edit, in
    /// place of those it showed: Compare on Developed's tiles, or none.
    pub fn set_tiles(
        &self,
        tiles: impl IntoIterator<Item = (Key, greycard_edit_io::on_disk::Fresh)>,
    ) {
        *self.tiles.lock().expect("developed tiles") = tiles.into_iter().collect();
    }

    /// What a raw with no sidecar starts with, for a frame shown
    /// developed with or without an edit ([`Edited::set_tiles`]); none
    /// for any other.
    pub fn tile_fresh(&self, frame: &Key) -> Option<greycard_edit_io::on_disk::Fresh> {
        self.tiles
            .lock()
            .expect("developed tiles")
            .get(frame)
            .cloned()
    }

    /// What `frame` shows where it is shown developed whether or not it
    /// holds an edit (a tile of Compare on Developed): what it
    /// [`shows`](Edited::shows), and for a frame with no edit the
    /// pictures of the edit the one-frame view opens it with
    /// ([`opening_edit`]), under that edit's key, the camera's until they
    /// are kept. Its sidecar read here, so off the window's thread; a
    /// frame not shown so is [`Edited::shows`]'s.
    pub fn shows_tile(&self, frame: &Key) -> Shows {
        let shows = self.shows(frame);
        match (shows, self.tile_fresh(frame)) {
            (Shows::Camera, Some(fresh)) => opening_edit(frame, &fresh)
                .map_or(Shows::Camera, |(edit, _)| {
                    Shows::Edit(self.key_of(&frame.path, &edit))
                }),
            _ => shows,
        }
    }

    /// Checks whether a frame whose thumbnail is the camera JPEG still
    /// needs reduced pictures made: an unedited tile shown developed
    /// ([`Edited::shows_tile`]) when the cache is on. An edited frame only
    /// has a camera thumbnail when its file could not be read
    /// ([`Edited::picture`]).
    pub fn tile_wants(&self, frame: &Key) -> TileWants {
        if !self.cache_on() {
            return TileWants::Nothing;
        }
        if self.holds(frame) {
            return TileWants::Unreadable;
        }
        if self.tile_fresh(frame).is_none() {
            return TileWants::Nothing;
        }
        let Shows::Edit(key) = self.shows_tile(frame) else {
            return TileWants::Unreadable;
        };
        match greycard_library::hash_file(&frame.path) {
            Err(_) => TileWants::Unreadable,
            Ok(hash) if self.all_kept(&hash, key) => TileWants::Nothing,
            Ok(_) => TileWants::Made(key),
        }
    }

    /// What a frame whose file and sidecar are out of reach shows: the
    /// pictures of the key found when one was, else of the key its row
    /// gave, else the edit's picture kept last for its content, when the
    /// window holds it as edited. Nothing of it is read.
    pub fn shows_offline(&self, frame: &Key) -> Shows {
        match self.wants().get(frame) {
            Some(held) => held.unread(),
            None => Shows::Camera,
        }
    }

    /// The picture of the edit kept for content `hash` at `size`, as
    /// `shows` says, or `None`: the camera's then stands in. The open
    /// frame's develop's picture first, then the reduced develop's. The
    /// JPEG is decoded outside the cache's lock.
    pub fn lookup(&self, hash: &str, size: u32, shows: Shows) -> Option<Thumb> {
        // Asked outside the cache's lock: it may stat a file.
        let undepthed_too = match shows {
            Shows::Edit(k) => self.undepthed_stands(hash, k) != Some(false),
            _ => false,
        };
        let (tag, bytes) = {
            let cache = self.cache.lock().expect("thumbnail cache");
            let cache = cache.as_ref().filter(|c| c.cap() > 0)?;
            let tags: Vec<Tag> = match shows {
                Shows::Camera => return None,
                Shows::Edit(k) => EDIT_RECIPES
                    .iter()
                    .map(|&recipe| Tag { recipe, stamp: k })
                    .chain(undepthed_too.then_some(Tag {
                        recipe: REDUCED_RECIPE,
                        stamp: undepthed(k),
                    }))
                    .collect(),
                Shows::Newest => vec![cache.newest(hash, &EDIT_RECIPES)?],
            };
            tags.into_iter()
                .find_map(|tag| Some((tag, cache.read(hash, size, tag)?)))?
        };
        let thumb = greycard_library::thumbs::decode(&bytes, tag);
        if let Some(cache) = self.cache.lock().expect("thumbnail cache").as_mut() {
            cache.settle(hash, size, tag, thumb.is_some(), bytes.len() as u64);
        }
        thumb
    }

    /// Whether every picture of the edit is kept for `hash` under `key`,
    /// by either develop: a save that changed nothing of the picture (a
    /// rating) makes none. Those kept without the frame's depth count
    /// only while the map they wait on is known not to be made
    /// ([`Edited::undepthed_stands`]).
    pub fn all_kept(&self, hash: &str, key: u64) -> bool {
        EDIT_RECIPES
            .iter()
            .any(|&recipe| self.all_kept_by(hash, key, recipe))
            || (self.undepthed_stands(hash, key) == Some(true)
                && self.all_kept_by(hash, undepthed(key), REDUCED_RECIPE))
    }

    /// Whether the pictures of content `hash` under `key` kept without
    /// the frame's depth still stand: the map they wait on is not made
    /// (a stat of its file); none where they are not known this run, and
    /// a lookup shows them then as it would, but they do not count as
    /// kept, so the reduced develop looks again.
    pub fn undepthed_stands(&self, hash: &str, key: u64) -> Option<bool> {
        let wait = self
            .undepthed
            .lock()
            .expect("undepthed")
            .get(&(hash.to_string(), key))
            .cloned()?;
        Some(!wait.made())
    }

    /// Whether every picture of content `hash` under `key` is kept
    /// without the frame's depth, waiting on `wait`, which is noted:
    /// the reduced develop's look after a run that did not know them,
    /// the map still not made, so they count as kept without a decode.
    pub fn note_undepthed(&self, hash: &str, key: u64, wait: &DepthWait) -> bool {
        if wait.made() || !self.all_kept_by(hash, undepthed(key), REDUCED_RECIPE) {
            return false;
        }
        self.undepthed
            .lock()
            .expect("undepthed")
            .insert((hash.to_string(), key), wait.clone());
        true
    }

    /// The pictures of content `hash` under `key` kept without the
    /// frame's depth taken out, and forgotten; whether there were any.
    fn drop_undepthed(&self, hash: &str, key: u64) -> bool {
        self.undepthed
            .lock()
            .expect("undepthed")
            .remove(&(hash.to_string(), key));
        let tag = Tag {
            recipe: REDUCED_RECIPE,
            stamp: undepthed(key),
        };
        self.cache
            .lock()
            .expect("thumbnail cache")
            .as_mut()
            .is_some_and(|c| c.remove_tag(hash, tag) > 0)
    }

    /// The frame's depth map was made for the file at `path` (by the
    /// window's round, or an export): the pictures the reduced develop
    /// kept of its frames without it ([`undepthed`]) are taken out where
    /// the map they wait on is the one made, or they wait on no file, so
    /// their cells ask again and they are made with it. The frames whose
    /// were.
    pub fn depth_arrived(&self, path: &Path) -> Vec<Key> {
        let Ok(hash) = greycard_library::hash_file(path) else {
            return Vec::new();
        };
        let keys: Vec<(Key, u64)> = self
            .wants()
            .iter()
            .filter(|(frame, _)| frame.path == path)
            .filter_map(|(frame, held)| match held.want {
                Want::Key(k) => Some((frame.clone(), k)),
                _ => None,
            })
            .collect();
        keys.into_iter()
            .filter(|(_, k)| {
                let wait = self
                    .undepthed
                    .lock()
                    .expect("undepthed")
                    .get(&(hash.clone(), *k))
                    .cloned();
                // One waiting on another map (another lens correction
                // of the same file) stays.
                wait.is_none_or(|w| w.file.is_none())
                    || self.undepthed_stands(&hash, *k) == Some(false)
            })
            .filter(|(_, k)| self.drop_undepthed(&hash, *k))
            .map(|(frame, _)| frame)
            .collect()
    }

    /// Whether every picture of the edit is kept for `hash` under `key`
    /// and `recipe`: the open frame's develop asks after its own alone,
    /// so it takes the reduced develop's pictures' place.
    pub fn all_kept_by(&self, hash: &str, key: u64, recipe: u16) -> bool {
        let tag = Tag { recipe, stamp: key };
        let cache = self.cache.lock().expect("thumbnail cache");
        cache.as_ref().is_some_and(|c| {
            c.cap() > 0
                && crate::made::MADE
                    .iter()
                    .chain([BIG].iter())
                    .all(|&size| c.has(hash, size, tag))
        })
    }

    /// The picture of content `hash` under `key` by `recipe` taken in
    /// hand, or `None` when it is in hand already. Each develop marks
    /// its own: a frame opened while the reduced develop of it is under
    /// way has its pictures made from its own develop all the same.
    pub fn mark(&self, hash: &str, key: u64, recipe: u16) -> Option<Marked> {
        let which = (hash.to_string(), key, recipe);
        let fresh = self
            .in_hand
            .0
            .lock()
            .expect("edited in hand")
            .held
            .insert(which.clone());
        fresh.then(|| Marked {
            in_hand: self.in_hand.clone(),
            which,
        })
    }

    /// Wait, `at_most`, for the picture of content `hash` under `key`
    /// by `recipe` to be let go by the making that has it in hand: for
    /// another frame of the same content (a second link, a copy), whose
    /// pictures that making keeps, or lets go of unkept (its content
    /// written over meanwhile): the waiter asks again either way, and
    /// finds them kept or makes its own. Whether it was let go.
    pub fn wait_in_hand(
        &self,
        hash: &str,
        key: u64,
        recipe: u16,
        at_most: std::time::Duration,
    ) -> bool {
        let which = (hash.to_string(), key, recipe);
        let (hands, let_go) = &*self.in_hand;
        #[allow(unused_mut)]
        let mut hands = hands.lock().expect("edited in hand");
        #[cfg(any(test, feature = "testing"))]
        {
            hands.waiting += 1;
        }
        #[allow(unused_mut)]
        let (mut hands, _) = let_go
            .wait_timeout_while(hands, at_most, |h| h.held.contains(&which))
            .expect("edited in hand");
        #[cfg(any(test, feature = "testing"))]
        {
            hands.waiting -= 1;
        }
        !hands.held.contains(&which)
    }

    /// How many wait on a picture in hand now ([`Edited::wait_in_hand`]):
    /// a test's stage, so it lets the making go only once one waits.
    #[cfg(any(test, feature = "testing"))]
    pub fn waiting_in_hand(&self) -> usize {
        self.in_hand.0.lock().expect("edited in hand").waiting
    }

    /// Whether there is a cache to keep pictures in.
    pub fn cache_on(&self) -> bool {
        self.cache
            .lock()
            .expect("thumbnail cache")
            .as_ref()
            .is_some_and(|c| c.cap() > 0)
    }

    /// The frame's edit was reset: it shows the camera's, and the
    /// pictures of the key it showed are taken out (another copy's of
    /// the same content are left). Whether it showed anything else.
    pub fn reset(&self, frame: &Key, hash: Option<&str>) -> bool {
        // The removal under the same lock as the check, as in
        // `settle_key`: a version of the same file settling onto `old`
        // in between would find its pictures kept, and then have them
        // taken out.
        let mut wants = self.wants();
        let old = Self::shown_key_in(&wants, frame);
        let held = wants.remove(frame).is_some();
        let removed = match (old, hash) {
            (Some(old), Some(hash)) if !Self::wanted_elsewhere_in(&wants, frame, old) => {
                self.remove_key(hash, old)
            }
            _ => 0,
        };
        drop(wants);
        held || removed > 0
    }

    /// The file of content `hash` was written over in place: every
    /// picture of an edit kept for that content is of bytes that are
    /// gone, whatever key it is under. All of them are taken out, not
    /// only those of the key a frame was last found to show ([`reset`]):
    /// a frame whose key is still to be read (a list taken in since its
    /// last lookup) shows none yet, and its read would find the old
    /// pictures under its unchanged key when the hash did not move (a
    /// change past the hashed head at the same length). The makings of
    /// that content in hand now are of the old bytes too: each is let go
    /// unkept when it lands ([`Edited::store`], [`Edited::store_reduced`]),
    /// in step with this under the lock of what is in hand. How many went.
    ///
    /// The limit of a hash of the head and the length: an identical copy
    /// of the file elsewhere, still holding the old bytes, at the same
    /// key puts its pictures back under the same hash and key, and this
    /// file would show them.
    ///
    /// [`reset`]: Edited::reset
    pub fn content_rewritten(&self, hash: &str) -> usize {
        let mut hands = self.in_hand.0.lock().expect("edited in hand");
        let over: Vec<Which> = hands
            .held
            .iter()
            .filter(|(h, _, _)| h == hash)
            .cloned()
            .collect();
        hands.written_over.extend(over);
        match self.cache.lock().expect("thumbnail cache").as_mut() {
            Some(cache) => cache.remove_recipes(hash, &EDIT_RECIPES),
            None => 0,
        }
    }

    /// Keep `made`, from the open frame's develop, for content `hash`
    /// under `key` as `frame`'s, and take the pictures of the key it
    /// showed before out of the cache, and the reduced develop's of
    /// this key, which these replace. The encoding is done outside the
    /// cache's lock. Answers the bytes kept, or `None` when the content
    /// was written over while `marked` was in hand: nothing is kept.
    pub fn store(
        &self,
        frame: &Key,
        hash: &str,
        key: u64,
        iso: Iso,
        made: &Made,
        marked: &Marked,
    ) -> std::io::Result<Option<u64>> {
        let tag = Tag {
            recipe: EDITED_RECIPE,
            stamp: key,
        };
        let Some(bytes) = self.put_made(hash, tag, made, marked)? else {
            return Ok(None);
        };
        if let Some(cache) = self.cache.lock().expect("thumbnail cache").as_mut() {
            cache.remove_tag(
                hash,
                Tag {
                    recipe: REDUCED_RECIPE,
                    stamp: key,
                },
            );
        }
        self.drop_undepthed(hash, key);
        self.settle_key(frame, hash, key, iso);
        Ok(Some(bytes))
    }

    /// Keep `made`, from the reduced develop, for content `hash` under
    /// `key`, unless the open frame's develop kept its own meanwhile or
    /// the content was written over while `marked` was in hand: `None`
    /// then. The frame was settled on the key before its develop began
    /// (`reduced`), so nothing of what it shows moves here.
    pub fn store_reduced(
        &self,
        hash: &str,
        key: u64,
        made: &Made,
        marked: &Marked,
    ) -> std::io::Result<Option<u64>> {
        self.store_reduced_as(hash, key, made, marked, None)
    }

    /// [`Edited::store_reduced`], under the [`undepthed`] stamp when
    /// made without the depth a stage of the edit reads (`without`, what
    /// they wait on). Made with it, those kept without it go. Made
    /// without it, and its map made meanwhile (the window's round, or an
    /// export, between the develop's look at the cache and here), they go
    /// again at once: the cell asks again, and the frame is made with it.
    pub fn store_reduced_as(
        &self,
        hash: &str,
        key: u64,
        made: &Made,
        marked: &Marked,
        without: Option<&DepthWait>,
    ) -> std::io::Result<Option<u64>> {
        if self.all_kept_by(hash, key, EDITED_RECIPE) {
            return Ok(None);
        }
        let Some(wait) = without else {
            let tag = Tag {
                recipe: REDUCED_RECIPE,
                stamp: key,
            };
            let kept = self.put_made(hash, tag, made, marked)?;
            if kept.is_some() {
                self.drop_undepthed(hash, key);
            }
            return Ok(kept);
        };
        self.undepthed
            .lock()
            .expect("undepthed")
            .insert((hash.to_string(), key), wait.clone());
        let tag = Tag {
            recipe: REDUCED_RECIPE,
            stamp: undepthed(key),
        };
        let kept = self.put_made(hash, tag, made, marked)?;
        if wait.made() {
            tracing::info!(
                "the edit's pictures of {hash}: the depth map was made while they were made \
                 without it; let go"
            );
            self.drop_undepthed(hash, key);
        }
        Ok(kept)
    }

    /// The pictures of `made` encoded and written under `tag`; the bytes
    /// written, or `None` when the content was written over while
    /// `marked` was in hand. Looked at before the writes, to spare them,
    /// and again after under the lock of what is in hand, as
    /// [`Edited::content_rewritten`] takes it: a rewrite during the
    /// writes either took them out of the cache itself or is seen here
    /// and they are taken out. The writes themselves are outside that
    /// lock, so no `mark` or wait waits on the disk.
    fn put_made(
        &self,
        hash: &str,
        tag: Tag,
        made: &Made,
        marked: &Marked,
    ) -> std::io::Result<Option<u64>> {
        let written_over = || {
            self.in_hand
                .0
                .lock()
                .expect("edited in hand")
                .written_over
                .contains(&marked.which)
        };
        let mut encoded = Vec::with_capacity(made.thumbs.len() + 1);
        for (size, thumb) in &made.thumbs {
            encoded.push((
                *size,
                greycard_library::thumbs::encode(thumb, tag, THUMB_QUALITY)?,
            ));
        }
        encoded.push((
            BIG,
            greycard_library::thumbs::encode(&made.big, tag, crate::previews::QUALITY)?,
        ));
        if written_over() {
            return Ok(None);
        }
        let written = {
            let mut cache = self.cache.lock().expect("thumbnail cache");
            match cache.as_mut().filter(|c| c.cap() > 0) {
                None => return Ok(Some(0)),
                Some(cache) => encoded.iter().try_fold(0, |bytes, (size, entry)| {
                    cache
                        .put_bytes(hash, *size, tag, entry)
                        .map(|()| bytes + entry.len() as u64)
                }),
            }
        };
        let hands = self.in_hand.0.lock().expect("edited in hand");
        if hands.written_over.contains(&marked.which) {
            if let Some(cache) = self.cache.lock().expect("thumbnail cache").as_mut() {
                cache.remove_tag(hash, tag);
            }
            return Ok(None);
        }
        drop(hands);
        written.map(Some)
    }

    /// Run `task` on the keeping thread, in place of one still waiting:
    /// the newest save's pictures are the ones wanted.
    pub fn keep_later(&self, task: Task) {
        self.keeper.put(task);
    }

    /// Whether the keeping thread has nothing running or waiting, so it
    /// writes nothing more to the cache until it is given more. For a
    /// test's stop (`Worker::stop_all`).
    #[cfg(any(test, feature = "testing"))]
    pub fn keeping_idle(&self) -> bool {
        self.keeper.idle()
    }
}

/// What reading a frame's sidecar for its key found.
enum Read {
    Key(u64),
    /// Its edit is the frame's default: no edit.
    Default,
    /// The sidecar could not be read.
    Unread,
}

/// A frame's key, from its sidecar on disk as the window reads it (the
/// XMP beside it included), or why there is none: the line of the
/// frame's version, which read as no version at all (deleted since the
/// frame was listed) is no edit.
fn read_key(frame: &Key, iso: Iso, key_of: impl Fn(&Edit) -> u64) -> Read {
    let path = frame.path.as_path();
    let (sidecar, trouble) =
        greycard_edit_io::on_disk::read_sidecar_said(path, greycard_edit_io::on_disk::Lift::Left);
    if trouble.is_some() {
        return Read::Unread;
    }
    let Some(line) = sidecar.line(frame.version()) else {
        return Read::Default;
    };
    if !is_edited(
        path,
        line.current(),
        sidecar.noted_start(frame.version()),
        iso,
    ) {
        return Read::Default;
    }
    Read::Key(key_of(line.current()))
}

/// The edit the one-frame view opens `frame` with, and its turn: its
/// line as the window reads its sidecar (`greycard_edit_io::on_disk`'s
/// load, the XMP beside it included and its lift taken), a raw with no
/// sidecar starting as `fresh` says, the window's settings. Nothing is
/// written: a frame only shown keeps no sidecar. None when there is a
/// sidecar and it cannot be read, or it holds no such version.
pub fn opening_edit(frame: &Key, fresh: &greycard_edit_io::on_disk::Fresh) -> Option<(Edit, u8)> {
    let (sidecar, trouble) = read_line(frame, fresh);
    if let Some(greycard_edit_io::on_disk::Trouble::Unreadable(_)) = trouble {
        return None;
    }
    let line = sidecar.line(frame.version())?;
    Some((line.current().clone(), sidecar.turn))
}

/// `frame`'s sidecar as the window reads it, a raw with none starting as
/// `fresh` says: what the reduced develop and [`opening_edit`] read.
pub fn read_line(
    frame: &Key,
    fresh: &greycard_edit_io::on_disk::Fresh,
) -> (
    greycard_edit::Sidecar,
    Option<greycard_edit_io::on_disk::Trouble>,
) {
    greycard_edit_io::on_disk::read_edit_fresh(
        &frame.path,
        fresh,
        greycard_edit_io::on_disk::frame_shape,
        greycard_edit_io::on_disk::Lift::Read,
    )
}

/// Whether `edit` is an edit of the frame at `path`, by the rule the
/// cell's edited mark and the index's `edited` go by
/// (`greycard_library::is_untouched`): away from `start`, the one its
/// line noted (`Sidecar::noted_start`), or with none from what a frame
/// starts at with no default preset, the learned blend judged against
/// `iso`: a frame only opened, or reset to its original, shows
/// the camera's JPEG.
pub fn is_edited(path: &Path, edit: &Edit, start: Option<&Edit>, iso: Iso) -> bool {
    !greycard_library::is_untouched(edit, start, path, iso)
}

/// A job for the keeping thread.
pub type Task = Box<dyn FnOnce() + Send>;

/// One thread that makes the pictures of an edit, one at a time: a
/// making holds a reduced copy of a frame and runs the finish on rayon,
/// and two at once would only race each other to the same answer.
#[derive(Default)]
struct Keeper {
    inner: Arc<(Mutex<KeeperState>, Condvar)>,
}

#[derive(Default)]
struct KeeperState {
    waiting: Option<Task>,
    started: bool,
    /// A task is running.
    busy: bool,
    /// The keeper was dropped: the thread ends at its next look.
    closed: bool,
}

/// The keeper dropped (with its `Edited`, once the worker and the pool
/// are gone) ends its thread. Nothing can be waiting, since a waiting
/// task holds the `Edited`. Not joined: the thread ends on its own.
impl Drop for Keeper {
    fn drop(&mut self) {
        let (lock, cv) = &*self.inner;
        lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        cv.notify_all();
    }
}

impl Keeper {
    /// Nothing running and nothing waiting.
    #[cfg(any(test, feature = "testing"))]
    fn idle(&self) -> bool {
        let state = self.inner.0.lock().expect("keeper");
        !state.busy && state.waiting.is_none()
    }

    fn put(&self, task: Task) {
        let (lock, cv) = &*self.inner;
        let mut state = lock.lock().expect("keeper");
        state.waiting = Some(task);
        if !state.started {
            state.started = true;
            let inner = self.inner.clone();
            let spawned = std::thread::Builder::new()
                .name("greycard edited pictures".into())
                .spawn(move || {
                    let (lock, cv) = &*inner;
                    loop {
                        let task = {
                            let mut state = lock.lock().expect("keeper");
                            loop {
                                if state.closed {
                                    return;
                                }
                                if let Some(task) = state.waiting.take() {
                                    state.busy = true;
                                    break task;
                                }
                                state = cv.wait(state).expect("keeper");
                            }
                        };
                        // A panic costs this picture and nothing else.
                        if let Err(payload) =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(task))
                        {
                            tracing::warn!(
                                "the edit's pictures: the making panicked: {}",
                                crate::worker::panic_message(payload.as_ref())
                            );
                        }
                        lock.lock().expect("keeper").busy = false;
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!("the edit's pictures: no thread to make them on: {e}");
                state.started = false;
                state.waiting = None;
            }
        }
        cv.notify_one();
    }
}

/// What the finish of the edit's pictures takes beside the picture: the
/// export's inputs, as the worker has them for the open frame.
pub struct Finish {
    pub edit: Edit,
    /// The frame's own quarter turns, the sidecar's.
    pub turn: u8,
    /// The developed picture's size before the geometry, which the
    /// masks and the guide plane are placed by.
    pub source: (u32, u32),
    /// The full develop's size before the geometry: `source` for the
    /// open frame's develop, twice it for the reduced develop's. The
    /// picture is made at the size an export at [`BIG`] of the full
    /// develop has ([`fitted_size`]).
    pub full: (u32, u32),
    pub rasters: greycard_render::finish::Learned,
    pub clip_level: f32,
    pub guide: Option<Arc<greycard_render::finish::Guide>>,
    pub kind: greycard_render::finish::Source,
    pub white: Option<greycard_edit::WhiteShift>,
    /// The masks' bands, of the developed picture `source` is the size
    /// of, when a mask asks for them.
    pub detail: Option<Arc<greycard_render::detail::DetailPlanes>>,
    /// The camera's frame on the developed picture
    /// (`stages::Facts::camera`), which frames an edit with no crop.
    pub camera: Option<greycard_edit::geometry::Crop>,
    /// What is past the picture's edge, of the developed picture `source`
    /// is the size of, where the edit fills it.
    pub edges: Option<Arc<greycard_render::edges::Edges>>,
    /// The frame's own render's curve (`walk::Meta::own_curve`).
    pub own_curve: Option<Arc<greycard_core::tone_curve::ToneCurve>>,
}

/// The pictures of an edit, as they are kept: the larger one and each
/// made size, all turned as the camera's tag turns the frame and no
/// further.
pub struct Made {
    pub big: Thumb,
    pub thumbs: Vec<(u32, Thumb)>,
}

/// The whole factor a developed picture of `source` is reduced by before
/// its geometry, so its frame is still at least [`BIG`] on its long edge
/// and is brought to it by one resize that is less than a halving. A
/// desqueeze makes the frame longer than the pixels it is drawn from, so
/// the source is reduced by that much less.
pub fn factor_for(
    source: (u32, u32),
    geometry: &Geometry,
    camera: Option<greycard_edit::geometry::Crop>,
) -> usize {
    let frame = geometry.frame(source.0 as f32, source.1 as f32, camera);
    let long = frame.size.0.max(frame.size.1);
    let (fx, fy) = geometry.unsqueeze(source.0 as f32, source.1 as f32);
    ((long / fx.max(fy) / BIG as f32).floor() as usize).max(1)
}

/// The viewport's texture read back `factor` times smaller each way:
/// shrunk on the card and the reduced picture read back, an eighth or
/// less of the bytes of the texture's halves. Where the card cannot
/// (no room for the reduced picture, a pipeline it will not build), the
/// texture is read back whole and reduced on the CPU, a band of rows at
/// a time ([`read_back_reduced_on_cpu`]).
pub fn read_back_reduced(
    ctx: &greycard_gpu::Context,
    texture: &greycard_gpu::wgpu::Texture,
    factor: usize,
) -> Result<WorkingImage, String> {
    match ctx.read_viewport_shrunk(texture, factor.max(1) as u32) {
        Ok(reduced) => Ok(reduced),
        Err(e @ greycard_gpu::Error::Lost(_)) => Err(e.to_string()),
        Err(e) => {
            tracing::debug!("the edit's pictures: the shrink on the card failed ({e}); on the CPU");
            read_back_reduced_on_cpu(ctx, texture, factor)
        }
    }
}

/// [`read_back_reduced`] with the reduction on the CPU: the texture
/// read back a band of rows at a time, so the whole picture is never
/// held at full size here, each band averaged as it lands.
pub fn read_back_reduced_on_cpu(
    ctx: &greycard_gpu::Context,
    texture: &greycard_gpu::wgpu::Texture,
    factor: usize,
) -> Result<WorkingImage, String> {
    let factor = factor.max(1);
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let (w, h) = (width / factor, height / factor);
    if w == 0 || h == 0 {
        return Err(format!("a {width}x{height} picture reduced by {factor}"));
    }
    // About 64 MB of halves a band, a whole number of factors of rows.
    let per_band = ((64 << 20) / (width * 8 * factor)).max(1) * factor;
    let mut data = Vec::with_capacity(w * h * 3);
    let mut y = 0;
    while y < h * factor {
        let rows = per_band.min(h * factor - y);
        let bytes = ctx
            .read_viewport_rows(texture, y as u32, rows as u32)
            .map_err(|e| e.to_string())?;
        reduce_halves(&bytes, width, factor, &mut data);
        y += rows;
    }
    Ok(WorkingImage {
        width: w,
        height: h,
        data,
    })
}

/// The edit's pictures from a developed picture already reduced by a
/// whole factor (`reduced`, of the developed picture `finish.source`
/// before its geometry): the geometry, a resize to [`BIG`] on the long
/// edge, the finish as an export at that size is finished (with no
/// output sharpening), the frame's own turns taken back out, and the
/// made sizes shrunk from that. The picture cut here is the reduced
/// one, under 4096 on its long edge, whose limit is at least
/// [`greycard_render::geometry::MAX_FRAME_PIXELS`], so in practice
/// nothing is refused: a frame the export refuses still gets its
/// pictures. The error is passed on all the same.
pub fn make(
    reduced: &WorkingImage,
    finish: &Finish,
) -> Result<Made, greycard_render::geometry::TooLarge> {
    // The crop decided at the full develop's size, the camera's frame
    // where none is stored, as the export decides it, and carried to
    // the reduced picture as fractions: checked again there, a crop
    // flush with a leaning edge could fail on the reduced picture's
    // shape and be refitted, and the thumbnail show another crop.
    let (fw, fh) = (finish.full.0 as f32, finish.full.1 as f32);
    let edit = &Edit {
        geometry: finish.edit.geometry.decided_at(fw, fh, finish.camera),
        ..finish.edit.clone()
    };
    // What is past its edge, reduced as the picture was.
    let edges = finish
        .edges
        .as_ref()
        .filter(|_| edit.geometry.fills_edge())
        .map(|e| {
            let by = (e.size().0 as f32 / reduced.width as f32).round() as usize;
            e.reduced(by.max(1), (reduced.width, reduced.height))
        });
    let framed;
    // Whether the geometry frames anything is asked at the full
    // develop's size, as `fitted_size` asks it, so the two agree.
    let whole = edit.geometry.is_identity_on(fw, fh, None);
    let image = if whole {
        reduced
    } else {
        framed = greycard_render::geometry::apply_past(
            reduced,
            &edit.geometry,
            edges.as_ref().map_or(Past::Held, Past::Made),
        )?;
        &framed
    };
    // At the size an export at BIG of the full develop has, to the
    // pixel, so the two agree and so does the grain laid on each, which
    // is placed by the output's own pixels: a crop rounded at another
    // scale would put the picture a pixel off it.
    let (w, h) = fitted_size(finish.full, &edit.geometry, None);
    let framed_picture = image;
    let fitted = greycard_render::export::fit_exact(image, w, h);
    let image = fitted.as_ref().unwrap_or(image);
    // The masks' bands by the same steps: reduced by the whole factor
    // the picture was, framed, and fitted, the sharpen's delta in the
    // fit made from the picture as the export makes it.
    let detail = finish.detail.as_ref().map(|planes| {
        let mut bands = if (planes.width, planes.height) == (reduced.width, reduced.height) {
            planes.to_image()
        } else {
            // Averaged straight from the half floats, with no
            // full-size copy of three f32 channels in between.
            let bands = planes.to_image_reduced(factor_for(finish.full, &edit.geometry, None));
            let (rw, rh) = (reduced.width as u32, reduced.height as u32);
            bands.fit_exact(rw, rh).unwrap_or(bands)
        };
        if !whole {
            bands = bands.framed(&edit.geometry)?;
        }
        Ok(bands
            .fit_exact_beside(
                w,
                h,
                true,
                framed_picture,
                planes.meta.sharpened,
                planes.meta.pedestal,
            )
            .unwrap_or(bands))
    });
    let detail = detail.transpose()?;
    let (sw, sh) = (finish.source.0 as f32, finish.source.1 as f32);
    let frame_width = edit.geometry.frame(sw, sh, None).size.0;
    let full_width = edit.geometry.frame(fw, fh, None).size.0;
    let settings = greycard_render::export::Settings {
        format: greycard_render::export::Format::Jpeg,
        long_edge: None,
        space: greycard_render::export::Space::Srgb.into(),
        sharpen: greycard_render::export::Sharpen::Off,
        watermark: None,
        // Kept as a JPEG under the dither's quality: rounded.
        dither: false,
        ..greycard_render::export::Settings::default()
    };
    let filled = match edges {
        Some(_) => std::borrow::Cow::Owned(crate::finish::filled_whole(edit)),
        None => std::borrow::Cow::Borrowed(edit),
    };
    let rendered = greycard_render::export::render_framed(
        image,
        frame_width,
        full_width,
        &filled,
        &greycard_edit::ForFrame {
            stores: &greycard_edit_io::Stores::user(),
            own_curve: finish.own_curve.clone(),
        },
        finish.source,
        &settings,
        &finish.rasters,
        finish.clip_level,
        finish.guide.as_deref(),
        finish.kind,
        finish.white.as_ref(),
        detail.as_ref().zip(finish.detail.as_ref().map(|p| &p.meta)),
    );
    let greycard_render::export::Pixels::Eight(rgb) = rendered.pixels else {
        unreachable!("a JPEG's pixels are eight bits")
    };
    let big = unturned(
        Thumb {
            width: rendered.width,
            height: rendered.height,
            rgb,
        },
        edit.geometry.shown_turns(finish.turn),
    );
    let thumbs = crate::made::MADE
        .iter()
        .map(|&size| (size, shrunk(&big, size)))
        .collect();
    Ok(Made { big, thumbs })
}

/// The size an export at [`BIG`] of a full develop of `full` under
/// `geometry` has: the geometry's frame as `geometry::apply` cuts it, then
/// brought to [`BIG`] on its long edge as `export::fit` brings it, or left
/// when it is no larger.
pub fn fitted_size(
    full: (u32, u32),
    geometry: &Geometry,
    camera: Option<greycard_edit::geometry::Crop>,
) -> (u32, u32) {
    let (w, h) = framed_size(full, geometry, camera);
    let long = w.max(h);
    if long <= BIG {
        return (w.max(1), h.max(1));
    }
    let scale = BIG as f64 / long as f64;
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

pub use crate::stages::framed_size;

/// A finished picture turned back by the frame's shown turns, so the
/// strip's and the loupe's own turn at draw time puts it back: a turn is
/// undone by the turn the other way, and a mirror with a turn is its own
/// undoing.
pub fn unturned(thumb: Thumb, (turns, flip): (u8, bool)) -> Thumb {
    let turns = turns % 4;
    if turns == 0 && !flip {
        return thumb;
    }
    let back = if flip { turns } else { (4 - turns) % 4 };
    let (width, height, rgb) =
        greycard_edit::geometry::turn_pixels(thumb.width, thumb.height, &thumb.rgb, back, flip);
    Thumb { width, height, rgb }
}

/// `picture` area-averaged to `size` on its long edge; left as it is
/// when it is no larger. How every made size is made from the 2048. A
/// size of 0 is taken as 1, and a picture with no pixels is left as it is.
pub fn shrunk(picture: &Thumb, size: u32) -> Thumb {
    let size = size.max(1);
    let (w, h) = (picture.width, picture.height);
    let long = w.max(h);
    if w == 0 || h == 0 || long <= size {
        return picture.clone();
    }
    let scale = size as f64 / long as f64;
    let (sw, sh) = (
        ((w as f64 * scale).round() as u32).clamp(1, size),
        ((h as f64 * scale).round() as u32).clamp(1, size),
    );
    let image =
        image::RgbImage::from_raw(w, h, picture.rgb.clone()).expect("a thumb's bytes are its size");
    let small = image::imageops::thumbnail(&image, sw, sh);
    Thumb {
        width: sw,
        height: sh,
        rgb: small.into_raw(),
    }
}

/// The developed picture the edit's pictures are made from.
pub enum Developed {
    /// The develop's own picture on the CPU, at full size.
    Full(Arc<WorkingImage>),
    /// Already reduced, read back from the viewport's texture.
    Reduced(WorkingImage),
    /// The half floats sent to the window, at full size: a film's
    /// print (`FrameKept::printed`), reduced here as a texture read
    /// back is.
    Halves(Arc<greycard_render::halves::Halves>),
}

impl Developed {
    /// The picture's size, before any reduction made here.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Developed::Full(image) => (image.width as u32, image.height as u32),
            Developed::Reduced(image) => (image.width as u32, image.height as u32),
            Developed::Halves(halves) => (halves.width, halves.height),
        }
    }
}

/// `halves` box-averaged by `factor` each way, its alpha dropped: what
/// [`read_back_reduced_on_cpu`] makes of a texture holding them, and
/// refused as it refuses a factor that leaves nothing.
pub fn reduce_halves_by(
    halves: &greycard_render::halves::Halves,
    factor: usize,
) -> Result<WorkingImage, String> {
    let factor = factor.max(1);
    let (width, height) = (halves.width as usize, halves.height as usize);
    let (w, h) = (width / factor, height / factor);
    if w == 0 || h == 0 {
        return Err(format!("a {width}x{height} picture reduced by {factor}"));
    }
    let mut data = Vec::with_capacity(w * h * 3);
    let rows = &halves.pixels[..h * factor * width * 4];
    reduce_halves(bytemuck::cast_slice(rows), width, factor, &mut data);
    Ok(WorkingImage {
        width: w,
        height: h,
        data,
    })
}

/// One keeping: the frame, its content hash and key, the picture and
/// what finishes it.
pub struct Keeping {
    pub frame: Key,
    pub hash: String,
    pub key: u64,
    pub developed: Developed,
    /// The whole factor the developed picture is reduced by: here for a
    /// full-size one, already for one read back reduced.
    pub factor: usize,
    /// How long the read back took, when there was one.
    pub read_back: Option<f64>,
    /// The frame's ISO from its row, as the frame is held.
    pub iso: Iso,
    pub finish: Finish,
    /// The picture's place in hand, let go with the keeping.
    pub marked: Marked,
}

/// Make and keep the edit's pictures of one frame, then say so to
/// `done` with the frame: on the keeping thread.
pub fn keep(edited: &Edited, job: Keeping, done: impl FnOnce(Key)) {
    let started = Instant::now();
    let reduced;
    let image = match &job.developed {
        Developed::Full(full) if job.factor > 1 => {
            reduced = reduce(full, job.factor);
            &reduced
        }
        Developed::Full(full) => &**full,
        Developed::Reduced(r) => r,
        Developed::Halves(halves) => match reduce_halves_by(halves, job.factor) {
            Ok(r) => {
                reduced = r;
                &reduced
            }
            Err(e) => {
                tracing::warn!("the edit's pictures of {}: not made: {e}", job.frame.said());
                return;
            }
        },
    };
    let (rw, rh) = (image.width, image.height);
    let reducing = started.elapsed().as_secs_f64();
    let name = job.frame.said();
    // A frame refused makes nothing, and the pictures kept before it
    // stay as they were.
    let made = match make(image, &job.finish) {
        Ok(made) => made,
        Err(e) => {
            tracing::warn!("the edit's pictures of {name}: not made: {e}");
            return;
        }
    };
    let making = started.elapsed().as_secs_f64() - reducing;
    let stored = edited.store(&job.frame, &job.hash, job.key, job.iso, &made, &job.marked);
    // Kept, or not: a save of the same picture from now on looks for it
    // in the cache rather than waiting on this one.
    drop(job.marked);
    let total = started.elapsed().as_secs_f64();
    match stored {
        // Made of bytes written over while it was made: nothing kept,
        // and the frame's cell asks again, of the new bytes.
        Ok(None) => {
            tracing::info!("the edit's pictures of {name}: the file was written over; let go");
            done(job.frame);
        }
        Ok(Some(bytes)) => {
            tracing::info!(
                "the edit's pictures of {name}: {}x{} and {} thumbnails, {} KB, in {:.0} ms \
                 ({}reduced to {rw}x{rh} by {} in {:.0} ms, made in {:.0} ms, kept in {:.0} ms)",
                made.big.width,
                made.big.height,
                made.thumbs.len(),
                bytes / 1024,
                (total + job.read_back.unwrap_or(0.0)) * 1e3,
                job.read_back
                    .map(|s| format!("read back in {:.0} ms, ", s * 1e3))
                    .unwrap_or_default(),
                job.factor,
                reducing * 1e3,
                making * 1e3,
                (total - reducing - making) * 1e3,
            );
            done(job.frame);
        }
        Err(e) => tracing::warn!("the edit's pictures of {name}: not kept: {e}"),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testing::edited::{Heard, rig};

    /// A develop's end is a touch whether or not the editor was at rest
    /// while it ran, and says which.
    #[test]
    fn a_develops_end_says_whether_the_editor_was_at_rest() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let began = Instant::now();
        let ended = edited.touch_at_rest(began).expect("at rest");
        assert!(ended >= began && !edited.touched_after(ended));

        // A control moved while the next one runs.
        let began = Instant::now();
        while Instant::now() == began {}
        edited.touch();
        let moved = Instant::now();
        while Instant::now() == moved {}
        assert_eq!(edited.touch_at_rest(began), None);
        assert!(edited.touched_after(moved), "a touch all the same");
    }

    /// The edit's two recipes are apart from each other and from the
    /// camera's (the high bit), and from every value they held before,
    /// so a picture kept under a retired one is never read back.
    #[test]
    fn the_edits_recipes_are_new_and_apart() {
        // Raised for this build's process (`greycard_edit::key::PROCESS_KEYED`),
        // unless each process since was the DNG or the Sony decode's to
        // re-key.
        assert_eq!(RECIPE_FOR_PROCESS.1, EDITED_RECIPE & !FP16_CHECKED_MAC);
        let by_decode = |p| {
            greycard_edit::key::PROCESS_BY_DNG_DECODE
                .iter()
                .chain(greycard_edit::key::PROCESS_BY_SONY_DECODE)
                .chain(greycard_edit::key::PROCESS_BY_NEGATIVE_MEASURE)
                .chain(greycard_edit::key::PROCESS_BY_NEGATIVE_CONVERT)
                .any(|&(q, _)| q == p)
        };
        assert!(
            (RECIPE_FOR_PROCESS.0 + 1..=greycard_edit::PROCESS).all(by_decode),
            "a new process: raise both recipes (or DEVELOP_RECIPE, DNG_DECODE, \
             SONY_DECODE, or PICTURE_DECODE) and RECIPE_FOR_PROCESS"
        );
        assert!(RECIPE_FOR_PROCESS.0 <= greycard_edit::PROCESS);
        assert_ne!(EDITED_RECIPE, REDUCED_RECIPE);
        for recipe in EDIT_RECIPES {
            assert_ne!(recipe & 0x8000, 0, "{recipe:#x}");
            assert_ne!(recipe, crate::worker::THUMB_RECIPE);
            assert!(!RETIRED_RECIPES.contains(&recipe), "{recipe:#x} was used");
        }
    }

    /// A Mac's edited pictures made before the fp16 tiles were checked
    /// strictly are never read again, and no other platform's are
    /// made again: the recipe differs on a Mac only, by a bit no recipe
    /// of the edit's, retired or in use, or the camera's, holds.
    #[test]
    fn a_macs_edited_pictures_are_made_again_and_no_others() {
        let before = RECIPE_FOR_PROCESS.1;
        assert_eq!(EDITED_RECIPE == before, !cfg!(target_os = "macos"));
        assert_eq!(FP16_CHECKED_MAC != 0, cfg!(target_os = "macos"));
        let mac = before | 0x4000;
        for held in
            RETIRED_RECIPES
                .into_iter()
                .chain([before, REDUCED_RECIPE, crate::worker::THUMB_RECIPE])
        {
            assert_eq!(held & 0x4000, 0, "{held:#x}");
            assert_ne!(mac, held);
        }
        assert_eq!(
            REDUCED_RECIPE & 0x4000,
            0,
            "the reduced develop runs no denoise"
        );
    }

    /// A CR3's pictures are keyed with the headroom's version, as its
    /// index row is, and every other file's keep the edit's own key;
    /// nothing is read for it.
    #[test]
    fn a_cr3s_pictures_take_the_headroom_in() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let edit = Edit::default();
        let nef = Path::new("not-there/a.NEF");
        let cr3 = Path::new("not-there/a.CR3");
        let own = edited.key_known(nef, &edit).unwrap();
        assert_eq!(edited.key_of(nef, &edit), own);
        let headroom = greycard_edit::key::headroom_key(own, true);
        assert_eq!(edited.key_known(cr3, &edit).unwrap(), headroom);
        assert_eq!(edited.key_of(cr3, &edit), headroom);
    }

    /// A film on with no pack keys as the edit with the film off, and
    /// once the pack is read with its stocks, as a key of its own; before
    /// the read answers, as neither.
    #[test]
    fn a_film_keys_as_it_acts_here() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let pack = crate::film::made_pack();
        let mut on = Edit::default();
        on.film.enabled = true;
        on.film.negative = "test_film".into();
        on.film.paper = "test_paper".into();
        let mut off = on.clone();
        off.film.enabled = false;
        let nef = Path::new("not-there/a.NEF");
        let key = |e: &Edit| edited.key_known(nef, e).unwrap();
        let off_key = crate::film::with_read(Some(None), || key(&off));
        let no_pack = crate::film::with_read(Some(None), || key(&on));
        assert_eq!(no_pack, off_key, "no pack: the picture without the film");
        let with_pack = crate::film::with_read(Some(Some(pack)), || key(&on));
        assert_ne!(with_pack, off_key, "the pack: a key of its own");
        let unread = crate::film::with_read(None, || key(&on));
        assert!(unread != off_key && unread != with_pack, "unread: neither");
    }

    /// The film's pack read again: a key found is read again when the
    /// frame is next looked up, as after a look moved.
    #[test]
    fn the_film_moved_reads_every_key_again() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let path = &Key::file("/x/IMG_0001.CR3");
        assert!(edited.note(path, true, None, None));
        edited.settle_key(path, "ab", 5, None);
        assert_eq!(edited.shows(path), Shows::Edit(5));
        edited.film_moved();
        assert_eq!(
            edited.shows(path),
            Shows::Newest,
            "read again, from a sidecar that is not there"
        );
    }

    /// A DNG's pictures are keyed with the DNG decode's version, as its
    /// index row is; a CR3's and a RAF's are not.
    #[test]
    fn a_dngs_pictures_take_the_dng_decode_in() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let edit = Edit::default();
        let raf = Path::new("not-there/a.RAF");
        let own = edited.key_known(raf, &edit).unwrap();
        assert_eq!(edited.key_of(raf, &edit), own);
        let dng = greycard_edit::key::dng_decode_key(own, true);
        assert_eq!(
            edited
                .key_known(Path::new("not-there/a.DNG"), &edit)
                .unwrap(),
            dng
        );
        assert_eq!(edited.key_of(Path::new("not-there/a.dng"), &edit), dng);
        let cr3 = edited
            .key_known(Path::new("not-there/a.CR3"), &edit)
            .unwrap();
        assert_eq!(cr3, greycard_edit::key::headroom_key(own, true));
    }

    /// An ARW's pictures are keyed with the Sony decode's version, as
    /// its index row is; a RAF's and a NEF's are not.
    #[test]
    fn an_arws_pictures_take_the_sony_decode_in() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let edit = Edit::default();
        let raf = Path::new("not-there/a.RAF");
        let own = edited.key_known(raf, &edit).unwrap();
        let arw = greycard_edit::key::sony_decode_key(own, true);
        assert_ne!(arw, own);
        assert_eq!(
            edited
                .key_known(Path::new("not-there/a.ARW"), &edit)
                .unwrap(),
            arw
        );
        assert_eq!(edited.key_of(Path::new("not-there/a.arw"), &edit), arw);
        assert_eq!(edited.key_of(Path::new("not-there/a.NEF"), &edit), own);
    }

    /// A picture file's pictures are keyed with the picture decode's
    /// version, as its index row is.
    #[test]
    fn a_picture_files_pictures_take_the_picture_decode_in() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let edit = Edit::default();
        let own = edited
            .key_known(Path::new("not-there/a.RAF"), &edit)
            .unwrap();
        let picture = greycard_edit::key::picture_decode_key(own, true);
        assert_ne!(picture, own);
        assert_eq!(
            edited
                .key_known(Path::new("not-there/a.tif"), &edit)
                .unwrap(),
            picture
        );
        assert_eq!(edited.key_of(Path::new("not-there/a.PNG"), &edit), picture);
    }

    /// What the camera's frames are known by: a read only where asked
    /// for one (never for the window's thread, nor a picture from the
    /// cache alone), a failed one tried again; only files that may have
    /// a frame kept; a row's word and a decode's over a read, and an
    /// unread row's forgetting. The window's key reads nothing.
    #[test]
    fn a_cameras_frame_is_read_only_where_asked_and_once() {
        let dir = crate::testing::scratch_dir("camera-frames-known");
        let framed = dir.join("framed.ORF");
        let head =
            greycard_core::testing::olympus_head(1, [8, 8, 5184, 3888], [0, 216, 5183, 3671]);
        std::fs::write(&framed, &head).unwrap();
        let frame = greycard_core::decode::camera_frame_path(&framed)
            .unwrap()
            .expect("a 3:2 frame");
        // Nothing known, nothing read: the window's key is the edit's
        // own; the worker's reads the head and takes the frame in.
        assert_eq!(camera_known(&framed), None);
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let edit = Edit::default();
        let own = edited.key_known(&framed, &edit).unwrap();
        assert_eq!(camera_known(&framed), None, "the window read nothing");
        let worker = edited.key_of(&framed, &edit);
        assert_ne!(worker, own);
        assert_eq!(camera_known(&framed), Some(frame), "read once, kept");
        assert_eq!(edited.key_known(&framed, &edit).unwrap(), worker);
        // A read that fails is not kept: the file that comes after is
        // read, and framed as its decode would frame it.
        let gone = dir.join("gone.ORF");
        assert_eq!(camera_of(&gone), None);
        assert_eq!(camera_state(&gone), None, "nothing kept");
        std::fs::write(&gone, &head).unwrap();
        assert_eq!(camera_of(&gone), Some(frame), "read again");
        // A decode's word over the head's: the decoder took no frame.
        note_decoded(&gone, None);
        assert_eq!(camera_state(&gone), Some(None));
        forget_camera(&gone);
        // A row read since says, and an unread row's forgetting has the
        // file read again.
        assert!(note_camera(&gone, Some(frame)), "moved");
        assert!(!note_camera(&gone, Some(frame)), "the same");
        assert_eq!(camera_known(&gone), Some(frame));
        forget_camera(&gone);
        assert_eq!(camera_known(&gone), None);
        assert_eq!(camera_of(&gone), Some(frame));
        // Another maker's file is never read, nor kept from its row.
        let other = dir.join("other.CR3");
        std::fs::write(&other, &head).unwrap();
        assert_eq!(camera_of(&other), None);
        assert!(!note_camera(&other, Some(frame)));
        assert_eq!(camera_known(&other), None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The head reads are bounded; what rows and decodes told is not,
    /// so a view of more frames than the bound keeps every tile's frame.
    #[test]
    fn the_bound_on_head_reads_spares_what_rows_told() {
        let frame =
            greycard_core::testing::three_two_frame(greycard_core::raw::Orientation::Normal);
        let mut cameras = Cameras::new(4);
        let told: Vec<PathBuf> = (0..10)
            .map(|i| PathBuf::from(format!("/t/{i}.ORF")))
            .collect();
        for p in &told {
            cameras.tell(p, Some(frame));
        }
        for i in 0..10 {
            cameras.read(Path::new(&format!("/r/{i}.ORF")), Some(frame));
        }
        assert!(told.iter().all(|p| cameras.known(p) == Some(Some(frame))));
        assert_eq!(cameras.known(Path::new("/r/0.ORF")), None, "reads emptied");
        assert_eq!(cameras.known(Path::new("/r/9.ORF")), Some(Some(frame)));
    }

    fn picture(w: u32, h: u32) -> Thumb {
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgb.extend_from_slice(&[x as u8, y as u8, (x * 7 + y * 3) as u8]);
            }
        }
        Thumb {
            width: w,
            height: h,
            rgb,
        }
    }

    #[test]
    fn a_picture_unturned_and_turned_at_draw_time_is_the_picture() {
        let p = picture(5, 3);
        for turns in 0..4 {
            for flip in [false, true] {
                let (w, h, rgb) =
                    greycard_edit::geometry::turn_pixels(p.width, p.height, &p.rgb, turns, flip);
                let back = unturned(
                    Thumb {
                        width: w,
                        height: h,
                        rgb,
                    },
                    (turns, flip),
                );
                assert_eq!(back, p, "{turns} turns, mirrored {flip}");
            }
        }
    }

    #[test]
    fn the_factor_keeps_the_frame_at_the_big_size_or_more() {
        let g = Geometry::default();
        assert_eq!(factor_for((6000, 4000), &g, None), 2);
        assert_eq!(factor_for((8192, 5464), &g, None), 4);
        assert_eq!(factor_for((1600, 1200), &g, None), 1);
        let cropped = Geometry {
            crop: Some(greycard_edit::geometry::Crop {
                x: 0.25,
                y: 0.25,
                w: 0.5,
                h: 0.5,
            }),
            ..Geometry::default()
        };
        assert_eq!(factor_for((8192, 5464), &cropped, None), 2);
        // Desqueezed, the frame is longer and its pixels no more.
        let long = Geometry {
            desqueeze: 2.0,
            ..Geometry::default()
        };
        assert_eq!(factor_for((8192, 5464), &long, None), 4);
    }

    /// The reduced develop's pictures read the color mean over the
    /// span the full develop's would: a stripe of teal six full-size
    /// pixels wide, three in the reduced picture, under a color window
    /// that takes the stripe and not four fifths of its chroma. Told
    /// the full develop is twice the picture, the window takes the
    /// stripe's middle and brightens it; told it is the picture, the
    /// 5x5 reads grey in and leaves it.
    #[test]
    fn the_kept_pictures_color_mean_spans_the_full_develops_pixels() {
        use greycard_edit::mask::{Component, Mask, Mode, Shape};
        let (w, h) = (BIG as usize, 16usize);
        let ok = greycard_core::color::Oklab::for_working_space();
        let from_lms = greycard_core::color::invert3(ok.to_lms).unwrap();
        let of_lab = |lab: [f32; 3]| {
            let lms = greycard_core::color::apply3(&greycard_core::color::LAB_TO_LMS, lab)
                .map(|v| v * v * v);
            greycard_core::color::apply3(&from_lms, lms)
        };
        let (grey, teal) = (of_lab([0.5, 0.0, 0.0]), of_lab([0.5, -0.07, -0.07]));
        let mut data = Vec::with_capacity(w * h * 3);
        for _ in 0..h {
            for x in 0..w {
                data.extend(if (1000..1003).contains(&x) {
                    teal
                } else {
                    grey
                });
            }
        }
        let reduced = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let mut edit = Edit::default();
        let mut adjustment = greycard_edit::Adjustment {
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Color {
                        hue: 225.0,
                        width: 30.0,
                        hue_feather: 0.0,
                        chroma: 0.9 * 0.07 * 2f32.sqrt(),
                        chroma_feather: 0.0,
                    },
                    mode: Mode::Add,
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        adjustment.look.light.exposure = 2.0;
        edit.adjustments.push(adjustment);
        let middle = |full: (u32, u32)| {
            let finish = Finish {
                edit: edit.clone(),
                turn: 0,
                source: (w as u32, h as u32),
                full,
                rasters: Default::default(),
                clip_level: 1.0,
                guide: None,
                kind: greycard_render::finish::Source::SCENE,
                white: None,
                detail: None,
                camera: None,
                edges: None,
                own_curve: None,
            };
            let big = make(&reduced, &finish).unwrap().big;
            assert_eq!((big.width, big.height), (w as u32, h as u32));
            let i = ((h / 2) * w + 1001) * 3;
            big.rgb[i..i + 3].iter().map(|v| u32::from(*v)).sum::<u32>()
        };
        let (at_full, at_own) = (
            middle((2 * w as u32, 2 * h as u32)),
            middle((w as u32, h as u32)),
        );
        assert!(at_full > at_own + 60, "{at_full} against {at_own}");
    }

    /// A crop let past the picture's edge is in the edit's thumbnail as
    /// the export has it: the corners the turned picture leaves are
    /// black, and the picture between them is not.
    #[test]
    fn a_thumbnail_of_a_crop_past_the_edge_has_its_black_corners() {
        let (w, h) = (BIG as usize, BIG as usize * 2 / 3);
        let reduced = WorkingImage {
            width: w,
            height: h,
            data: vec![0.18; w * h * 3],
        };
        let edit = Edit {
            geometry: Geometry {
                angle: 10.0,
                crop: Some(greycard_edit::geometry::Crop::of([0.0, 0.0, 1.0, 1.0])),
                past_edge: true,
                ..Geometry::default()
            },
            ..Edit::default()
        };
        let finish = Finish {
            edit,
            turn: 0,
            source: (w as u32, h as u32),
            full: (w as u32, h as u32),
            rasters: Default::default(),
            clip_level: 1.0,
            guide: None,
            kind: greycard_render::finish::Source::SCENE,
            white: None,
            detail: None,
            camera: None,
            edges: None,
            own_curve: None,
        };
        let big = make(&reduced, &finish).unwrap().big;
        let at = |x: u32, y: u32| big.rgb[((y * big.width + x) * 3) as usize];
        assert_eq!(at(0, 0), 0, "a corner");
        assert_eq!(at(big.width - 1, big.height - 1), 0, "the corner across");
        assert!(at(big.width / 2, big.height / 2) > 60, "the picture");
    }

    /// A crop as large as fits on a turned picture, flush with its
    /// edges at the full develop's size, is in the edit's thumbnail as
    /// that size has it: made from a reduced picture a pixel off the
    /// full develop's shape, the thumbnail is the one made under the
    /// crop the full size decides, not one refitted on the reduced
    /// picture.
    #[test]
    fn a_thumbnail_shows_the_crop_the_full_develop_decides() {
        let (fw, fh) = (6000u32, 4006u32);
        let (w, h) = (1500usize, 1001usize);
        let mut reduced = WorkingImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let k = (y * w + x) * 3;
                reduced.data[k] = 0.05 + 0.5 * x as f32 / w as f32;
                reduced.data[k + 1] = 0.05 + 0.5 * y as f32 / h as f32;
                reduced.data[k + 2] = 0.2;
            }
        }
        let leaning = Geometry {
            angle: 10.0,
            ..Geometry::default()
        };
        let largest = leaning.largest_fit((0.5, 0.5), 0.75, fw as f32, fh as f32);
        let stored = Geometry {
            crop: Some(largest),
            ..leaning
        };
        let thumbnail = |geometry: Geometry| {
            let finish = Finish {
                edit: Edit {
                    geometry,
                    ..Edit::default()
                },
                turn: 0,
                source: (w as u32, h as u32),
                full: (fw, fh),
                rasters: Default::default(),
                clip_level: 1.0,
                guide: None,
                kind: greycard_render::finish::Source::SCENE,
                white: None,
                detail: None,
                camera: None,
                edges: None,
                own_curve: None,
            };
            make(&reduced, &finish).unwrap().big
        };
        let decided = stored.decided_at(fw as f32, fh as f32, None);
        assert_eq!(decided.crop, Some(largest), "the crop stands at full size");
        // The same crop drawn in by a two-hundredth about its middle,
        // which stands at every size: the thumbnail all but the same.
        let (cx, cy) = largest.center();
        let inside = Geometry {
            crop: Some(greycard_edit::geometry::Crop {
                x: cx - largest.w * 0.4975,
                y: cy - largest.h * 0.4975,
                w: largest.w * 0.995,
                h: largest.h * 0.995,
            }),
            ..stored.clone()
        };
        let (made, meant) = (thumbnail(stored), thumbnail(inside));
        let shape = |t: &Thumb| t.width as f32 / t.height as f32;
        assert!(
            (shape(&made) / shape(&meant) - 1.0).abs() < 0.01,
            "{}x{} against {}x{}",
            made.width,
            made.height,
            meant.width,
            meant.height
        );
        let at = |t: &Thumb, u: f32, v: f32| {
            let (x, y) = ((u * t.width as f32) as u32, (v * t.height as f32) as u32);
            let k = ((y * t.width + x) * 3) as usize;
            [t.rgb[k], t.rgb[k + 1]].map(i32::from)
        };
        for (u, v) in [(0.05, 0.05), (0.95, 0.05), (0.05, 0.95), (0.95, 0.95)] {
            let (a, b) = (at(&made, u, v), at(&meant, u, v));
            assert!(
                (a[0] - b[0]).abs() <= 3 && (a[1] - b[1]).abs() <= 3,
                "at {u} {v}: {a:?} against {b:?}"
            );
        }
    }

    /// A frame edited without being opened: its sidecar saved on disk
    /// with a brightening, the window holding it as edited, its
    /// thumbnail asked for. The camera's comes first, then the pool's
    /// reduced develop makes the edit's pictures behind it and says so,
    /// and the next ask is the edit's, brighter, at the made size and
    /// at 2048; asked again, nothing is made again. The open frame is
    /// never the pool's.
    #[test]
    fn a_frame_edited_without_being_opened_is_developed_reduced_by_the_pool() {
        let rig = rig("reduced");
        let other = rig.dir.join("other.png");
        let picture = image::RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb([(30 + x / 12) as u8, (40 + y / 10) as u8, 50])
        });
        picture.save(&other).unwrap();
        let mut edit = Edit::for_picture();
        edit.light.exposure = 1.5;
        let mut sidecar = greycard_edit::Sidecar {
            line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
            ..greycard_edit::Sidecar::default()
        };
        sidecar.save(&other).unwrap();
        let edited = rig.worker.edited();
        let other_frame = Key::file(other.clone());
        edited.note_all([
            (Key::file(rig.png.clone()), false, None, None),
            (other_frame.clone(), true, None, None),
        ]);
        assert_eq!(
            edited.picture(&Key::file(&rig.png)),
            (Picture::Camera, None),
            "no edit held"
        );
        assert!(matches!(
            edited.picture(&other_frame),
            (Picture::Behind, Some(_))
        ));
        // Its cell on screen: the pool makes the edit's pictures of the
        // frames near the rows shown.
        rig.worker.near_thumbnails([1].into());
        let ask = || {
            rig.worker.send(crate::worker::Job::Thumbnail {
                index: 1,
                frame: other_frame.clone(),
            });
        };
        ask();
        let camera = loop {
            if let Heard::Thumb { mean, .. } = rig.next() {
                break mean;
            }
        };
        // The pool develops it behind the thumbnail and says so.
        loop {
            if let Heard::Kept(path) = rig.next() {
                assert_eq!(path, other);
                break;
            }
        }
        let hash = greycard_library::hash_file(&other).unwrap();
        let key = edited.key_of(&other, &edit);
        assert!(edited.all_kept(&hash, key), "every size kept under the key");
        assert_eq!(
            edited.picture(&other_frame),
            (Picture::Edit, None),
            "nothing more wanted"
        );
        ask();
        let brightened = loop {
            if let Heard::Thumb { mean, .. } = rig.next() {
                break mean;
            }
        };
        assert!(
            brightened > camera + 20.0,
            "the edit's picture is the brighter: {camera} then {brightened}"
        );
        let big = edited
            .lookup(&hash, BIG, Shows::Edit(key))
            .expect("the 2048 picture");
        assert_eq!(big.width.max(big.height), 600, "no larger than the frame");
        // Nothing else is said: no second making.
        assert!(
            rig.heard
                .recv_timeout(std::time::Duration::from_millis(300))
                .is_err(),
            "quiet"
        );
        rig.quiet();
    }

    /// The reduced develop's pictures of a key stand for the frame until
    /// it is opened: its own develop's are then made in their place,
    /// under their own recipe, and the reduced develop's go. One that
    /// lands after them keeps nothing.
    #[test]
    fn the_open_frame_s_pictures_take_the_reduced_develop_s_place() {
        let rig = rig("replace");
        let edited = rig.worker.edited();
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        let hash = greycard_library::hash_file(&rig.png).unwrap();
        let key = edited.key_of(&rig.png, &bright);
        // A flat dark picture standing for the reduced develop's.
        let big = Thumb {
            width: 600,
            height: 400,
            rgb: vec![12; 600 * 400 * 3],
        };
        let made = Made {
            thumbs: crate::made::MADE
                .iter()
                .map(|&size| (size, shrunk(&big, size)))
                .collect(),
            big,
        };
        let marked = edited.mark(&hash, key, REDUCED_RECIPE).expect("free");
        assert!(
            edited
                .store_reduced(&hash, key, &made, &marked)
                .unwrap()
                .is_some()
        );
        drop(marked);
        edited.settle_key(&Key::file(&rig.png), &hash, key, None);
        assert!(edited.all_kept(&hash, key));
        assert!(!edited.all_kept_by(&hash, key, EDITED_RECIPE));
        let (_, _, reduced) = rig.thumb();
        assert!(
            reduced < 20.0,
            "the reduced develop's is shown: {reduced:.1}"
        );
        rig.save(&bright, 0);
        rig.kept();
        assert!(edited.all_kept_by(&hash, key, EDITED_RECIPE));
        assert!(
            !crate::made::MADE.iter().chain([BIG].iter()).any(|&size| {
                edited.cache.lock().unwrap().as_ref().unwrap().has(
                    &hash,
                    size,
                    Tag {
                        recipe: REDUCED_RECIPE,
                        stamp: key,
                    },
                )
            }),
            "the reduced develop's are gone"
        );
        let (_, _, own) = rig.thumb();
        assert!(own > reduced + 20.0, "the develop's own: {own:.1}");
        assert!(
            edited
                .store_reduced(
                    &hash,
                    key,
                    &made,
                    &edited.mark(&hash, key, REDUCED_RECIPE).unwrap()
                )
                .unwrap()
                .is_none(),
            "a reduced develop landing after keeps nothing"
        );
        rig.quiet();
    }

    /// A picture in hand is not taken in hand again until its making is
    /// done or dropped; another key, another frame's content, or the
    /// other develop's making of it is.
    #[test]
    fn a_picture_in_hand_is_made_once() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let first = edited.mark("ab", 7, EDITED_RECIPE).expect("free");
        assert!(edited.mark("ab", 7, EDITED_RECIPE).is_none(), "in hand");
        let other = edited.mark("ab", 8, EDITED_RECIPE).expect("another key");
        let elsewhere = edited
            .mark("cd", 7, EDITED_RECIPE)
            .expect("another content");
        let reduced = edited
            .mark("ab", 7, REDUCED_RECIPE)
            .expect("the reduced develop's own");
        assert!(edited.mark("ab", 7, REDUCED_RECIPE).is_none());
        drop(first);
        assert!(edited.mark("ab", 7, EDITED_RECIPE).is_some(), "let go");
        drop((other, elsewhere, reduced));
    }

    /// The keeping thread's making in hand when its content is written
    /// over keeps nothing when it lands, and the frame is not settled on
    /// it; another content's making keeps, and a making of the same
    /// picture begun after keeps too.
    #[test]
    fn a_keep_of_content_written_over_keeps_nothing() {
        let dir = crate::testing::scratch_dir("edited-written-over");
        let cache: ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Edited::new(cache);
        let (hash, other) = ("ab".repeat(32), "cd".repeat(32));
        let picture = |size: u32| Thumb {
            width: size,
            height: size / 2,
            rgb: vec![90; (size * (size / 2) * 3) as usize],
        };
        let made = Made {
            big: picture(BIG),
            thumbs: crate::made::MADE.iter().map(|&s| (s, picture(s))).collect(),
        };
        let (frame, beside) = (Key::file("/x/a.tif"), Key::file("/x/b.tif"));
        let marked = edited.mark(&hash, 7, EDITED_RECIPE).expect("free");
        let apart = edited.mark(&other, 7, EDITED_RECIPE).expect("free");
        edited.content_rewritten(&hash);
        let stored = edited
            .store(&frame, &hash, 7, None, &made, &marked)
            .unwrap();
        assert!(stored.is_none(), "nothing of the old bytes kept");
        assert!(!edited.all_kept(&hash, 7));
        assert_eq!(edited.key_held(&frame), None, "not settled on it");
        let stored = edited
            .store(&beside, &other, 7, None, &made, &apart)
            .unwrap();
        assert!(
            stored.is_some() && edited.all_kept(&other, 7),
            "another content's"
        );
        drop((marked, apart));
        // Made again, of the new bytes.
        let again = edited.mark(&hash, 7, EDITED_RECIPE).expect("let go");
        let stored = edited.store(&frame, &hash, 7, None, &made, &again).unwrap();
        assert!(stored.is_some() && edited.all_kept(&hash, 7));
        assert_eq!(edited.key_held(&frame), Some(Some(7)));
        drop(again);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The reduced develop's pictures made without the frame's depth
    /// are kept under a stamp of their own: shown for the edit's key and
    /// counted as kept while the map they wait on is not made, so the
    /// frame is not made again for nothing. Once its file is there (an
    /// export made it, the command line's, or the window's round) they
    /// neither count nor show, though nothing took them out; the window's
    /// word that the map came takes them out and names the frame. The
    /// edit's own pictures are not touched.
    #[test]
    fn pictures_made_without_the_depth_stand_until_the_map_is_made() {
        let dir = crate::testing::scratch_dir("edited-undepthed");
        let edited = Edited::new(undepthed_cache(&dir));
        let file = dir.join("a.tif");
        std::fs::write(&file, b"the frame's bytes").unwrap();
        let hash = greycard_library::hash_file(&file).unwrap();
        let frame = Key::file(&file);
        edited.settle_key(&frame, &hash, 7, None);
        let answer = dir.join("a.answer.png");
        let wait = DepthWait::on(Some(answer.clone()));
        let marked = edited.mark(&hash, 7, REDUCED_RECIPE).expect("free");
        edited
            .store_reduced_as(&hash, 7, &undepthed_made(), &marked, Some(&wait))
            .unwrap()
            .expect("kept");
        drop(marked);
        assert!(edited.all_kept(&hash, 7));
        assert!(!edited.all_kept_by(&hash, 7, REDUCED_RECIPE));
        assert!(edited.lookup(&hash, BIG, Shows::Edit(7)).is_some());
        assert!(edited.depth_arrived(&file).is_empty(), "its map not made");
        // The map made elsewhere: stale at once, untold.
        std::fs::write(&answer, b"the map").unwrap();
        assert!(!edited.all_kept(&hash, 7));
        assert!(edited.lookup(&hash, BIG, Shows::Edit(7)).is_none());
        // And not taken for kept by the next run, which knows nothing of
        // them, while the map is there.
        let next = Edited::new(edited.cache.clone());
        next.settle_key(&frame, &hash, 7, None);
        assert!(!next.all_kept(&hash, 7));
        assert!(!next.note_undepthed(&hash, 7, &wait), "the map is there");
        assert_eq!(edited.depth_arrived(&dir.join("b.tif")), Vec::<Key>::new());
        assert_eq!(edited.depth_arrived(&file), vec![frame]);
        assert!(!edited.all_kept_by(&hash, undepthed(7), REDUCED_RECIPE));
        crate::testing::remove_dir_retry(&dir);
    }

    /// The next run knows nothing of the pictures kept without the
    /// depth: they show, but do not count as kept until the reduced
    /// develop notes them again, which it does only while their map is
    /// not made.
    #[test]
    fn the_next_run_notes_pictures_without_the_depth_again() {
        let dir = crate::testing::scratch_dir("edited-undepthed-next");
        let cache = undepthed_cache(&dir);
        let file = dir.join("a.tif");
        std::fs::write(&file, b"the frame's bytes").unwrap();
        let hash = greycard_library::hash_file(&file).unwrap();
        let wait = DepthWait::on(Some(dir.join("a.answer.png")));
        let first = Edited::new(cache.clone());
        first.settle_key(&Key::file(&file), &hash, 7, None);
        let marked = first.mark(&hash, 7, REDUCED_RECIPE).expect("free");
        first
            .store_reduced_as(&hash, 7, &undepthed_made(), &marked, Some(&wait))
            .unwrap();
        drop(marked);
        let next = Edited::new(cache);
        next.settle_key(&Key::file(&file), &hash, 7, None);
        assert!(!next.all_kept(&hash, 7), "not known this run");
        assert!(next.lookup(&hash, BIG, Shows::Edit(7)).is_some());
        assert!(!next.note_undepthed(&hash, 8, &wait), "none kept under 8");
        assert!(next.note_undepthed(&hash, 7, &wait));
        assert!(next.all_kept(&hash, 7));
        crate::testing::remove_dir_retry(&dir);
    }

    /// The map made between the reduced develop's look at the cache and
    /// its keep: the pictures made without it go at once, so the cell,
    /// which asks again, finds the frame not kept and it is made with
    /// the map. Made with it, the pictures kept without it go.
    #[test]
    fn a_map_made_while_the_pictures_were_made_lets_them_go() {
        let dir = crate::testing::scratch_dir("edited-undepthed-race");
        let edited = Edited::new(undepthed_cache(&dir));
        let file = dir.join("a.tif");
        std::fs::write(&file, b"the frame's bytes").unwrap();
        let hash = greycard_library::hash_file(&file).unwrap();
        edited.settle_key(&Key::file(&file), &hash, 7, None);
        let answer = dir.join("a.answer.png");
        let wait = DepthWait::on(Some(answer.clone()));
        let marked = edited.mark(&hash, 7, REDUCED_RECIPE).expect("free");
        // The window's round makes the map while this develop runs.
        std::fs::write(&answer, b"the map").unwrap();
        edited
            .store_reduced_as(&hash, 7, &undepthed_made(), &marked, Some(&wait))
            .unwrap();
        drop(marked);
        assert!(!edited.all_kept(&hash, 7));
        assert!(
            !edited.all_kept_by(&hash, undepthed(7), REDUCED_RECIPE),
            "let go"
        );
        assert_eq!(edited.undepthed_stands(&hash, 7), None, "and forgotten");
        // Kept without it again (the map gone), then made with it.
        std::fs::remove_file(&answer).unwrap();
        let marked = edited.mark(&hash, 7, REDUCED_RECIPE).expect("free");
        edited
            .store_reduced_as(&hash, 7, &undepthed_made(), &marked, Some(&wait))
            .unwrap();
        drop(marked);
        assert!(edited.all_kept(&hash, 7));
        let marked = edited.mark(&hash, 7, REDUCED_RECIPE).expect("free");
        edited
            .store_reduced_as(&hash, 7, &undepthed_made(), &marked, None)
            .unwrap();
        drop(marked);
        assert!(edited.all_kept_by(&hash, 7, REDUCED_RECIPE));
        assert!(!edited.all_kept_by(&hash, undepthed(7), REDUCED_RECIPE));
        crate::testing::remove_dir_retry(&dir);
    }

    fn undepthed_cache(dir: &Path) -> ThumbCache {
        Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )))
    }

    fn undepthed_made() -> Made {
        let picture = |size: u32| Thumb {
            width: size,
            height: size / 2,
            rgb: vec![90; (size * (size / 2) * 3) as usize],
        };
        Made {
            big: picture(BIG),
            thumbs: crate::made::MADE.iter().map(|&s| (s, picture(s))).collect(),
        }
    }

    /// A save of the open frame queued while the engine is busy, the
    /// file written over past its hashed head before the engine takes
    /// it (the same hash, the same key), and the reread the rewrite
    /// asks for queued behind it: the save, taken first, keeps nothing
    /// of the develop of the old bytes, and the pictures kept after the
    /// reread are of the new bytes.
    #[test]
    fn a_save_taken_after_a_rewrite_keeps_nothing_of_the_old_develop() {
        use crate::worker::{Job, Outcome, Worker};
        let dir = crate::testing::scratch_dir("edited-keep-rewrite");
        let tif = dir.join("frame.tif");
        // An uncompressed TIFF, its bottom half past the hashed head.
        let write = |bottom: u8| {
            image::RgbImage::from_fn(600, 400, |_, y| {
                image::Rgb([if y < 200 { 80 } else { bottom }; 3])
            })
            .save_with_format(&tif, image::ImageFormat::Tiff)
            .unwrap();
        };
        write(25);
        // The engine held in its delivery of the develop at generation
        // 2, until the test lets it go: busy, as with a slider's develop.
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let go_rx = Mutex::new(go_rx);
        let held = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, heard) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let holding = held.clone();
        let worker = Worker::new(move |o| {
            let said = match o {
                Outcome::Developed { generation, .. } => {
                    if generation == 2 {
                        holding.store(true, std::sync::atomic::Ordering::SeqCst);
                        go_rx.lock().unwrap().recv().unwrap();
                    }
                    Heard::Developed
                }
                Outcome::EditedKept { frame } => Heard::Kept(frame.path),
                _ => return,
            };
            let _ = tx.lock().unwrap().send(said);
        });
        worker.set_thumb_cache(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        ));
        let next = || {
            heard
                .recv_timeout(std::time::Duration::from_secs(120))
                .expect("the worker answers")
        };
        let mut edit = Edit::for_picture();
        edit.light.exposure = 0.5;
        let open = |generation: u64| Job::Open {
            path: tif.clone(),
            version: None,
            edit: edit.clone(),
            generation,
            seed_blend: false,
            turn: 0,
            stance_known: false,
            learned: Vec::new(),
        };
        let keep = || Job::Keep {
            frame: Key::file(&tif),
            edit: edit.clone(),
            turn: 0,
            iso: None,
            start: None,
        };
        worker.send(open(1));
        assert!(matches!(next(), Heard::Developed));
        let edited = worker.edited();
        let hash = greycard_library::hash_file(&tif).unwrap();
        let key = edited.key_of(&tif, &edit);
        worker.send(Job::Develop {
            edit: edit.clone(),
            generation: 2,
            turn: 0,
            of: None,
        });
        let deadline = Instant::now() + std::time::Duration::from_secs(120);
        while !held.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the engine busy");
            std::thread::yield_now();
        }
        // Busy: the save waits; the file is written over, the window
        // lets go of what it kept of the content, and asks for the reread.
        worker.send(keep());
        write(200);
        assert_eq!(greycard_library::hash_file(&tif).unwrap(), hash);
        edited.content_rewritten(&hash);
        worker.send(open(3));
        go_tx.send(()).unwrap();
        assert!(matches!(next(), Heard::Developed), "generation 2's");
        // The save, taken before the reread: nothing kept.
        assert!(matches!(next(), Heard::Kept(_)));
        assert!(!edited.all_kept(&hash, key), "nothing of the old develop");
        // The reread lands, and its save (the window's on its landing)
        // keeps the new bytes' pictures.
        assert!(matches!(next(), Heard::Developed));
        worker.send(keep());
        assert!(matches!(next(), Heard::Kept(_)));
        assert!(edited.all_kept(&hash, key));
        let big = edited.lookup(&hash, BIG, Shows::Edit(key)).unwrap();
        let bottom = &big.rgb[big.rgb.len() * 3 / 4..];
        assert!(
            crate::testing::edited::mean(bottom) > 150.0,
            "of the new bytes: {:.1}",
            crate::testing::edited::mean(bottom)
        );
        drop(worker);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame held as edited from its row or its sidecar, and let go,
    /// says when that turned; a key kept and found again is no change.
    #[test]
    fn holding_a_frame_says_when_it_turned() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let path = &Key::file("/x/IMG_0001.CR3");
        assert!(!edited.holds(path));
        assert!(edited.hold(path, true, None, None));
        assert!(!edited.hold(path, true, None, None));
        assert!(edited.settle_key(path, "ab", 5, None));
        assert!(!edited.settle_key(path, "ab", 5, None));
        assert!(!edited.hold(path, true, None, None), "a key found stays");
        assert_eq!(edited.shows(path), Shows::Edit(5));
        // A key known serves a frame out of reach too; one not known
        // falls to the picture kept last for the content.
        assert_eq!(edited.shows_offline(path), Shows::Edit(5));
        // The row's key moves the frame to it, and the same key again
        // is no change.
        assert!(edited.hold(path, true, None, Some(9)));
        assert!(!edited.hold(path, true, None, Some(9)));
        assert_eq!(edited.shows(path), Shows::Edit(9));
        assert_eq!(edited.shows_offline(path), Shows::Edit(9));
        assert!(edited.hold(path, false, None, None));
        assert_eq!(edited.shows_offline(path), Shows::Camera);
        assert!(edited.note(path, true, None, None));
        assert_eq!(
            edited.shows_offline(path),
            Shows::Newest,
            "a key to be read"
        );
        assert!(edited.hold(path, false, None, None));
        assert_eq!(edited.shows(path), Shows::Camera);
        assert!(!edited.note(path, false, None, None), "neither was nor is");
        assert!(edited.note(path, true, None, None));
        edited.settle_key(path, "ab", 6, None);
        // The lens database moved on: the key is read again.
        let looked = Edit {
            look_lut: greycard_edit::look::LookLut {
                enabled: true,
                lut: greycard_edit::look::LutChoice::Named("Set Lenses".into()),
                strength: 1.0,
            },
            ..Edit::default()
        };
        let raw = Path::new("not-there/a.NEF");
        edited.key_of(raw, &looked);
        assert!(edited.key_known(raw, &looked).is_some());
        assert!(edited.set_lenses(Some("another".into())));
        // A look moved before it is no more to be found moved after, so
        // what was read of the looks is let go here.
        assert_eq!(edited.key_known(raw, &looked), None);
        assert!(!edited.set_lenses(Some("another".into())));
        assert_eq!(
            edited.shows(path),
            Shows::Newest,
            "read again, from a sidecar that is not there"
        );
        edited.note_all([(Key::file("/x/IMG_0002.CR3"), true, None, None)]);
        assert!(!edited.holds(path), "another list's frames go");
        // A version of a file is a frame of its own beside the file's.
        let warm = Key::of("/x/IMG_0002.CR3", Some("abcd"));
        assert!(!edited.holds(&warm));
        assert!(edited.note(&warm, true, None, None));
        assert!(edited.holds(&Key::file("/x/IMG_0002.CR3")));
        assert!(edited.settle_key(&warm, "cd", 11, None));
        assert_eq!(edited.shows_offline(&warm), Shows::Edit(11));
        assert_eq!(
            edited.shows_offline(&Key::file("/x/IMG_0002.CR3")),
            Shows::Newest,
            "the file's own is held apart"
        );
    }

    /// `settle_key` settles what it shows and keeps the row's guess:
    /// the key's `Held` over the frame's, and a second settle of the
    /// same key is no change.
    #[test]
    fn settle_key_keeps_the_row_and_says_when_it_turned() {
        let edited = Edited::new(Arc::new(Mutex::new(None)));
        let file = Key::file("/x/IMG_0001.CR3");
        edited
            .wants()
            .insert(file.clone(), Held::from_row(None, Some(11)));
        assert!(edited.settle_key(&file, "ab", 5, None));
        assert!(!edited.settle_key(&file, "ab", 5, None), "already at it");
        let wants = edited.wants();
        let held = wants.get(&file).expect("held");
        assert_eq!(held.want, Want::Key(5));
        assert_eq!(held.row, Some(11), "the row's guess rides along");
        assert_eq!(held.hint, Some(5));
    }

    /// Two threads settling two versions of one file never overwrite
    /// each other's `Held`: each frame ends at the key its own thread
    /// settled, with the row its entry had. The whole check-and-set is
    /// under one lock, so the stale-key decision sees the other frame's
    /// `Held` as the insert does.
    #[test]
    fn settle_key_from_two_threads_of_one_file_keeps_each_held() {
        let edited = Arc::new(Edited::new(Arc::new(Mutex::new(None))));
        let path = "/x/IMG_0001.CR3";
        let own = Key::file(path);
        let warm = Key::of(path, Some("abcd"));
        edited
            .wants()
            .insert(own.clone(), Held::from_row(None, Some(11)));
        edited
            .wants()
            .insert(warm.clone(), Held::from_row(None, Some(22)));
        let mut hands = Vec::new();
        for (frame, key) in [(own.clone(), 5u64), (warm.clone(), 6u64)] {
            let edited = edited.clone();
            hands.push(std::thread::spawn(move || {
                for _ in 0..200 {
                    edited.settle_key(&frame, "ab", key, None);
                }
            }));
        }
        for hand in hands {
            hand.join().expect("a settle thread");
        }
        let wants = edited.wants();
        assert_eq!(
            wants.get(&own).map(|h| (h.want, h.row, h.hint)),
            Some((Want::Key(5), Some(11), Some(5)))
        );
        assert_eq!(
            wants.get(&warm).map(|h| (h.want, h.row, h.hint)),
            Some((Want::Key(6), Some(22), Some(6)))
        );
    }

    /// Two threads exchanging one shared key between two versions of
    /// one file: a version settling onto the key finds its pictures
    /// there, and they stay while it shows them. Without the removal
    /// under the `wants` lock, the other thread's removal can land
    /// after this settle and before it reads the cache, and the
    /// pictures go while the frame shows them.
    #[test]
    fn two_threads_exchanging_a_shared_key_keep_its_pictures() {
        let dir = crate::testing::scratch_dir("edited-shared-key-threads");
        std::fs::create_dir_all(&dir).unwrap();
        let cache: ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Arc::new(Edited::new(cache.clone()));
        let hash = "ab".repeat(32);
        let kept = Thumb {
            width: 2,
            height: 1,
            rgb: vec![0; 6],
        };
        let tag = |key: u64| Tag {
            recipe: EDITED_RECIPE,
            stamp: key,
        };
        cache
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .put(&hash, 128, tag(5), &kept)
            .unwrap();
        let has = |key: u64| {
            cache
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .has(&hash, 128, tag(key))
        };
        let path = "/x/IMG_0001.CR3";
        let own = Key::file(path);
        let warm = Key::of(path, Some("abcd"));
        edited.note_all([
            (own.clone(), true, None, None),
            (warm.clone(), true, None, None),
        ]);
        edited.settle_key(&own, &hash, 5, None);
        edited.settle_key(&warm, &hash, 6, None);
        // The two settling threads and this one, which holds the cache.
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let left_for_5 = |i: u64| if i == 0 { 6 } else { 100 + i - 1 };
        const ROUNDS: u64 = 500;
        let mut hands = Vec::new();
        // On even rounds own leaves 5 for a key of its own while warm
        // leaves its own key for 5; on odd rounds the other way about.
        // Round i's own key is 100 + i, and the key a frame leaves for
        // 5 is the one it took the round before (6 at first). Every
        // round starts with pictures under both keys shown, so every
        // round has something to lose: a version that settled onto 5
        // and found its pictures there must still find them once the
        // other thread's settle is done, and the key it left, which no
        // frame wants now, keeps none. A thread notes what it finds
        // wrong and goes on through the rounds, so that the other is
        // never left waiting at a barrier.
        for (frame, to_5_on_even) in [(own.clone(), false), (warm.clone(), true)] {
            let edited = edited.clone();
            let barrier = barrier.clone();
            let cache = cache.clone();
            let hash = hash.clone();
            hands.push(std::thread::spawn(move || {
                let has = |key: u64| {
                    cache
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .has(&hash, 128, tag(key))
                };
                let mut wrong = Vec::new();
                for i in 0..ROUNDS {
                    let takes_5 = (i % 2 == 0) == to_5_on_even;
                    barrier.wait();
                    let to = if takes_5 { 5 } else { 100 + i };
                    edited.settle_key(&frame, &hash, to, None);
                    let seen = takes_5 && has(5);
                    barrier.wait();
                    if seen && !has(5) {
                        wrong.push(format!(
                            "round {i}: 5's pictures went while a frame showed it"
                        ));
                    }
                    let left = left_for_5(i);
                    if takes_5 && has(left) {
                        wrong.push(format!(
                            "round {i}: {left}'s pictures kept with no frame wanting it"
                        ));
                    }
                    barrier.wait();
                }
                wrong
            }));
        }
        for i in 0..ROUNDS {
            // Each round's pictures put, and the cache held a moment
            // into the settles: a removal waits on it, so where one ran
            // after the `wants` lock was let go, the other thread's
            // settle and its look at the cache would come in between.
            let mut held = cache.lock().unwrap();
            for key in [5, left_for_5(i)] {
                held.as_mut()
                    .unwrap()
                    .put(&hash, 128, tag(key), &kept)
                    .unwrap();
            }
            barrier.wait();
            std::thread::sleep(std::time::Duration::from_micros(200));
            drop(held);
            barrier.wait();
            // The checks done before the next round puts.
            barrier.wait();
        }
        let wrong: Vec<String> = hands
            .into_iter()
            .flat_map(|hand| hand.join().expect("a swap thread"))
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        // Both move on for good: nobody shows 5 any more, and it goes.
        edited.settle_key(&own, &hash, 7, None);
        edited.settle_key(&warm, &hash, 9, None);
        assert!(!has(5));
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_made_sizes_are_shrunk_from_the_big_one() {
        let big = picture(300, 200);
        assert_eq!(shrunk(&big, 128).width, 128);
        assert_eq!(shrunk(&big, 128).height, 85);
        assert_eq!(shrunk(&big, 360), big);
    }

    /// A size of nothing gives one pixel, and a picture with no width or
    /// height is left as it is: neither panics.
    #[test]
    fn shrinking_to_or_from_nothing_does_not_panic() {
        let one = shrunk(&picture(300, 200), 0);
        assert_eq!((one.width, one.height, one.rgb.len()), (1, 1, 3));
        for (w, h) in [(0, 200), (300, 0), (0, 0)] {
            let empty = Thumb {
                width: w,
                height: h,
                rgb: Vec::new(),
            };
            assert_eq!(shrunk(&empty, 128), empty);
            assert_eq!(shrunk(&empty, 0), empty);
        }
    }

    /// Two frames of one content showing the same key (a New version's
    /// first state beside its file's own, the two sides of a swap): one
    /// moving to another key leaves the pictures kept under the old key,
    /// which the other still shows; once no frame wants it, they go.
    #[test]
    fn a_key_another_frame_shows_keeps_its_pictures() {
        let dir = crate::testing::scratch_dir("edited-shared-key");
        std::fs::create_dir_all(&dir).unwrap();
        let cache: ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Edited::new(cache.clone());
        let hash = "ab".repeat(32);
        let kept = Thumb {
            width: 2,
            height: 1,
            rgb: vec![0; 6],
        };
        let tag = |key: u64| Tag {
            recipe: EDITED_RECIPE,
            stamp: key,
        };
        let has = |key: u64| {
            cache
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .has(&hash, 128, tag(key))
        };
        cache
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .put(&hash, 128, tag(5), &kept)
            .unwrap();
        let own = Key::file("/x/IMG_0001.CR3");
        let warm = Key::of("/x/IMG_0001.CR3", Some("abcd"));
        edited.note_all([
            (own.clone(), true, None, None),
            (warm.clone(), true, None, None),
        ]);
        edited.settle_key(&own, &hash, 5, None);
        edited.settle_key(&warm, &hash, 5, None);
        // Warm moves on: the pictures under 5 are version 0's still.
        assert!(edited.settle_key(&warm, &hash, 9, None));
        assert!(has(5), "version 0 still shows the key");
        // Version 0 moves too: nobody shows 5 any more, and it goes.
        assert!(edited.settle_key(&own, &hash, 7, None));
        assert!(!has(5));
        // A reset of a frame whose key another frame shows leaves the
        // pictures as well.
        cache
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .put(&hash, 128, tag(9), &kept)
            .unwrap();
        edited.settle_key(&own, &hash, 9, None);
        assert!(edited.reset(&warm, Some(&hash)));
        assert!(has(9), "the file's own shows 9");
        assert!(edited.reset(&own, Some(&hash)));
        assert!(!has(9));
        crate::testing::remove_dir_retry(&dir);
    }

    /// A save says `note` for every cell of the file but the open one,
    /// which leaves that line's key to be read again: the open cell's
    /// move to a new key leaves the pictures the noted line may still
    /// show (a New version's first edit, a swap on screen).
    #[test]
    fn a_noted_line_keeps_its_pictures_when_the_open_one_moves() {
        let dir = crate::testing::scratch_dir("edited-probe-noted");
        std::fs::create_dir_all(&dir).unwrap();
        let cache: ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Edited::new(cache.clone());
        let hash = "cd".repeat(32);
        let kept = Thumb {
            width: 2,
            height: 1,
            rgb: vec![0; 6],
        };
        let tag = |key: u64| Tag {
            recipe: EDITED_RECIPE,
            stamp: key,
        };
        cache
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .put(&hash, 128, tag(5), &kept)
            .unwrap();
        let own = Key::file("/x/IMG_0001.CR3");
        let warm = Key::of("/x/IMG_0001.CR3", Some("abcd"));
        edited.note_all([
            (own.clone(), true, None, None),
            (warm.clone(), true, None, None),
        ]);
        // A New version: both lines at 5, both shown.
        edited.settle_key(&own, &hash, 5, None);
        edited.settle_key(&warm, &hash, 5, None);
        // Warm is open and edited; the save says `saved` for each cell:
        // the file's own (not open) is noted at its key, Warm's Keep
        // settles at 9.
        edited.note(&own, true, None, Some(5));
        edited.settle_key(&warm, &hash, 9, None);
        let has = cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .has(&hash, 128, tag(5));
        crate::testing::remove_dir_retry(&dir);
        assert!(has, "the file's own line is still at 5: its pictures go");
    }

    /// The file's own line sits at 5, found; a version open is edited
    /// from 9 to 11. The save notes the file's own line, whose key last
    /// found was 5: it may show 5 still, and it never showed 9, so 9 goes
    /// with the version's move and 5 stays.
    #[test]
    fn an_edited_version_s_old_key_is_reclaimed() {
        let dir = crate::testing::scratch_dir("edited-reclaimed-key");
        std::fs::create_dir_all(&dir).unwrap();
        let cache: ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Edited::new(cache.clone());
        let hash = "ef".repeat(32);
        let kept = Thumb {
            width: 2,
            height: 1,
            rgb: vec![0; 6],
        };
        let tag = |key: u64| Tag {
            recipe: EDITED_RECIPE,
            stamp: key,
        };
        for k in [5, 9] {
            cache
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .put(&hash, 128, tag(k), &kept)
                .unwrap();
        }
        let own = Key::file("/x/IMG_0001.CR3");
        let warm = Key::of("/x/IMG_0001.CR3", Some("abcd"));
        edited.note_all([
            (own.clone(), true, None, None),
            (warm.clone(), true, None, None),
        ]);
        edited.settle_key(&own, &hash, 5, None);
        edited.settle_key(&warm, &hash, 9, None);
        edited.note(&own, true, None, Some(5));
        edited.settle_key(&warm, &hash, 11, None);
        let has9 = cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .has(&hash, 128, tag(9));
        let has5 = cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .has(&hash, 128, tag(5));
        crate::testing::remove_dir_retry(&dir);
        assert!(has5, "the file's own pictures stay");
        assert!(!has9, "9 was only Warm's, and Warm moved on: kept anyway");
    }

    /// A swap on screen. The two lines trade edits, so the file's own
    /// goes from 5 to 9 and Warm from 9 to 5. The save notes Warm at
    /// the key its line is at now, 5, and the open own cell's Keep
    /// settles it at 9: Warm shows 5 now, so its pictures under 5 stay.
    /// The same when the open line ends at the defaults and is reset.
    #[test]
    fn a_swap_keeps_the_pictures_the_other_line_now_shows() {
        let dir = crate::testing::scratch_dir("edited-swap-hint");
        std::fs::create_dir_all(&dir).unwrap();
        let cache: ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Edited::new(cache.clone());
        let hash = "a1".repeat(32);
        let kept = Thumb {
            width: 2,
            height: 1,
            rgb: vec![0; 6],
        };
        let tag = |key: u64| Tag {
            recipe: EDITED_RECIPE,
            stamp: key,
        };
        for k in [5, 9] {
            cache
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .put(&hash, 128, tag(k), &kept)
                .unwrap();
        }
        let own = Key::file("/x/IMG_0001.CR3");
        let warm = Key::of("/x/IMG_0001.CR3", Some("abcd"));
        edited.note_all([
            (own.clone(), true, None, None),
            (warm.clone(), true, None, None),
        ]);
        edited.settle_key(&own, &hash, 5, None);
        edited.settle_key(&warm, &hash, 9, None);
        // The swap's save: `saved(own)` sends the Keep, `saved(warm)`
        // notes it at the key the swap put its line at.
        edited.note(&warm, true, None, Some(5));
        edited.settle_key(&own, &hash, 9, None);
        let has5 = cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .has(&hash, 128, tag(5));
        // And a reset of the open line (swapped with a version at the
        // defaults) asks the same guard.
        cache
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .put(&hash, 128, tag(5), &kept)
            .unwrap();
        edited.settle_key(&own, &hash, 5, None);
        edited.settle_key(&warm, &hash, 9, None);
        edited.note(&warm, true, None, Some(5));
        let _ = edited.reset(&own, Some(&hash));
        let has5_reset = cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .has(&hash, 128, tag(5));
        crate::testing::remove_dir_retry(&dir);
        assert!(
            has5 && has5_reset,
            "Warm now shows 5: kept after the Keep {has5}, after a reset {has5_reset}"
        );
    }

    /// Another file at the same develop key (two frames synced to one
    /// edit) keeps its own pictures under its own hash and is no reason
    /// to keep this file's old ones; nor is a frame of this file whose
    /// row guessed the key once it has found its real one.
    #[test]
    fn another_file_at_the_same_key_keeps_only_its_own_pictures() {
        let dir = crate::testing::scratch_dir("edited-cross-file");
        std::fs::create_dir_all(&dir).unwrap();
        let cache: ThumbCache = Arc::new(Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Edited::new(cache.clone());
        let (ha, hb) = ("aa".repeat(32), "bb".repeat(32));
        let kept = Thumb {
            width: 2,
            height: 1,
            rgb: vec![0; 6],
        };
        let tag = |key: u64| Tag {
            recipe: EDITED_RECIPE,
            stamp: key,
        };
        let has = |hash: &str, key: u64| {
            cache
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .has(hash, 128, tag(key))
        };
        for h in [&ha, &hb] {
            cache
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .put(h, 128, tag(5), &kept)
                .unwrap();
        }
        let a = Key::file("/x/A.CR3");
        let b = Key::file("/x/B.CR3");
        edited.note_all([(a.clone(), true, None, None), (b.clone(), true, None, None)]);
        edited.settle_key(&a, &ha, 5, None);
        edited.settle_key(&b, &hb, 5, None);
        // A moves on: its pictures under 5 go, B's stay under B's hash.
        assert!(edited.settle_key(&a, &ha, 7, None));
        assert!(!has(&ha, 5), "A's old pictures go");
        assert!(has(&hb, 5), "B's are B's");
        // A version of A whose row guessed 7 keeps A's pictures under 7
        // only while it has not read its own key.
        let warm = Key::of("/x/A.CR3", Some("abcd"));
        cache
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .put(&ha, 128, tag(7), &kept)
            .unwrap();
        edited.hold(&warm, true, None, Some(7));
        assert!(edited.settle_key(&a, &ha, 8, None));
        assert!(has(&ha, 7), "the version may still be at 7, by its row");
        edited.settle_key(&warm, &ha, 9, None);
        edited.settle_key(&a, &ha, 7, None);
        assert!(edited.settle_key(&a, &ha, 8, None));
        assert!(!has(&ha, 7), "the version found its own key: 7 is nobody's");
        crate::testing::remove_dir_retry(&dir);
    }

    /// The database's name for the keys carries the matching's version,
    /// so a frame whose profile the matching changed is made again.
    #[test]
    fn the_lens_databases_name_carries_the_matching() {
        let dir = crate::testing::scratch_dir("lens-database-name");
        std::fs::write(dir.join("timestamp.txt"), "1700000000\n").unwrap();
        let name = lens_database_named(&dir);
        assert!(name.starts_with(&format!("{} 1700000000 ", dir.display())));
        assert!(name.ends_with(&format!("matching {}", greycard_lens::MATCHING)));
        crate::testing::remove_dir_retry(&dir);
    }

    /// The viewport's texture shrunk on the card is the CPU's reduction
    /// of it read back whole (`reduce_halves`, the reference), to
    /// rounding: at sides the factor does not divide, over values from
    /// below zero to past one, the alpha (the op's mask) left out.
    /// Skipped where no adapter is, unless GREYCARD_REQUIRE_GPU says
    /// one must be.
    #[test]
    fn the_shrink_on_the_card_is_the_cpus() {
        use greycard_gpu::wgpu;
        let ctx = match greycard_gpu::Context::own() {
            Ok(ctx) => ctx,
            Err(e) => {
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "no device for the shrink ({e}) and GREYCARD_REQUIRE_GPU is set"
                );
                eprintln!("SKIPPED: no device for the shrink ({e})");
                return;
            }
        };
        let (w, h) = (1031u32, 677u32);
        let halves: Vec<half::f16> = (0..w * h * 4)
            .map(|i| {
                let x = i.wrapping_mul(2_654_435_761) >> 8;
                half::f16::from_f32((x % 5000) as f32 / 2000.0 - 0.5)
            })
            .collect();
        let texture = ctx.viewport_texture(w, h).unwrap();
        ctx.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&halves),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 8),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        for factor in [1, 2, 3, 5] {
            let card = ctx.read_viewport_shrunk(&texture, factor as u32).unwrap();
            let cpu = read_back_reduced_on_cpu(&ctx, &texture, factor).unwrap();
            assert_eq!((card.width, card.height), (cpu.width, cpu.height));
            assert_eq!(
                (card.width, card.height),
                ((w as usize) / factor, (h as usize) / factor)
            );
            for (i, (a, b)) in card.data.iter().zip(&cpu.data).enumerate() {
                assert!(
                    (a - b).abs() <= 1e-6 * b.abs().max(1.0),
                    "factor {factor}, value {i}: {a} on the card, {b} on the CPU"
                );
            }
        }
        // A factor past the picture's side is refused, on both.
        assert!(read_back_reduced(&ctx, &texture, 2000).is_err());
    }
}
