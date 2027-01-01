//! Local previews: a mid-size picture of each frame under a root, kept
//! in the thumbnail cache under the thumbnails' own key with a long
//! edge of [`SIZE`], so the culling loupe and the compare view can show
//! a frame whose file is out of reach (its root offline) or slow to
//! read (on a network mount) without reading it.
//!
//! A preview is what the thumbnails are made from, larger: the camera's
//! embedded JPEG, or the picture itself for a JPEG, PNG, TIFF, or JPEG
//! XL, or the raw's quick develop when the file has no preview in it,
//! turned by the camera's orientation tag and nothing of the edit. It is made
//! once a frame and made again only when the file's stamp moves, which
//! is the key's to see; the eviction takes it with the rest.
//!
//! Who makes it: the thumbnails' pool, behind the thumbnails. A
//! thumbnail's lookup already has the file's hash and stamp in hand,
//! and notes here a frame under a root with no preview kept
//! ([`Previews::note`]); the pool then makes it at its lowest priority
//! ([`Previews::make`]), for the frames near the screen, and while
//! culling for those within a long reach of the one shown. A frame
//! the culling loupe decodes from its file meanwhile has its preview
//! made from the picture in hand ([`Previews::make_from`]), with no
//! second read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use greycard_core::raw::Orientation;
use greycard_library::thumbs::{Tag, Thumb};

use crate::worker::{ThumbCache, earlier_recipes, file_stat, thumb_recipe, thumb_tag, thumbnail};

/// A preview's long edge. Past a 1440p loupe's fitted view and half a
/// 4K one, so a fitted frame is not magnified on a desktop screen; at
/// 1:1 it is a preview and says so. A decision for the user to move:
/// 2560 would fill a 4K loupe at about 1.6 times the bytes.
pub const SIZE: u32 = 2048;

// A thumbnail is never made at a preview's size, so the two can never
// be each other's entry.
const _: () = assert!(SIZE > crate::made::MAX_RENDER);

/// A preview's JPEG quality: a little under the thumbnails' 90, where
/// the bytes of a picture this size start to count (about a third of a
/// megabyte for a 24 MP frame's preview), and still well past where
/// culling for focus and expression can see the difference.
pub const QUALITY: u8 = 88;

/// The share of the previews' own cap (`preview_cache_mb`, apart from
/// the thumbnails') a preview may be made into: past it, none is made,
/// so the previews never evict one another round and round to make room
/// for themselves at every open of the roots' view. At the default 8 GB
/// that is 6 GB of previews, some 13,000 frames at the 472 KB a frame
/// measured on the samples; the rest of a library larger than that
/// culls from its files as before.
pub const ROOM: f64 = 0.75;

/// A preview's bytes to reckon with before the cache holds enough of
/// them to say: the 472 KB a frame measured on the samples (see
/// [`ROOM`]).
pub const TYPICAL_BYTES: u64 = 472 * 1024;

/// How many previews kept make their mean a better reckoning than
/// [`TYPICAL_BYTES`].
const MEAN_FROM: usize = 20;

/// How long a folder asked for ahead is given to answer a listing,
/// after a file in it failed or was slow, before the run takes it for
/// gone: a share that went away fails each file in turn, or hangs.
const ANSWER_WAIT: Duration = Duration::from_secs(3);

/// How often a run waiting on the cache's count looks again.
const COUNT_LOOK: Duration = Duration::from_millis(100);

/// How many previews made from a picture the loupe decoded may be in
/// hand at once on rayon's pool. Each holds the whole camera picture
/// (72 MB at 24 MP, 135 at 45), and a develop begun meanwhile queues its
/// work behind them on the same pool; past this many the loupe skips
/// the preview, leaves it owed, and the thumbnails' pool makes it
/// later from the file.
pub const FROM_PICTURES_AT_ONCE: usize = 2;

/// A preview owed: the key the thumbnail's lookup found, and the
/// file's stat then, which a making checks again so a file changed
/// since is not kept under its old key.
#[derive(Debug, Clone)]
pub struct Owed {
    hash: String,
    tag: Tag,
    stat: (u64, u64),
}

/// A preview made and kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Made {
    pub width: u32,
    pub height: u32,
    /// The entry's bytes on disk.
    pub bytes: u64,
    pub seconds: f64,
}

/// The local previews: the cache they are kept in, the roots whose
/// frames get one, and the frames owed one.
pub struct Previews {
    cache: ThumbCache,
    roots: Mutex<Vec<PathBuf>>,
    owed: Mutex<HashMap<PathBuf, Owed>>,
    /// Previews being made from a picture in hand: see
    /// [`FROM_PICTURES_AT_ONCE`].
    from_pictures: AtomicUsize,
    /// Which frames show their edit, for the loupe, which reads the
    /// previews through this: an edited frame stands in for its develop,
    /// and is compared with its versions, on the picture of its edit
    /// (`edited`); Cull on the camera's JPEG asks for the camera's alone.
    edited: Option<Arc<crate::edited_pictures::Edited>>,
}

/// One preview being made from a picture in hand, counted while it is
/// held.
pub struct InHand(Arc<Previews>);

impl InHand {
    pub fn previews(&self) -> &Previews {
        &self.0
    }
}

impl Drop for InHand {
    fn drop(&mut self) {
        self.0.from_pictures.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Previews {
    pub fn new(cache: ThumbCache) -> Self {
        Self {
            cache,
            roots: Mutex::new(Vec::new()),
            owed: Mutex::new(HashMap::new()),
            from_pictures: AtomicUsize::new(0),
            edited: None,
        }
    }

    /// The same previews, with the frames that show their edit.
    pub fn with_edited(mut self, edited: Arc<crate::edited_pictures::Edited>) -> Self {
        self.edited = Some(edited);
        self
    }

    /// Which frames show their edit, when the previews were told.
    pub fn edited(&self) -> Option<&crate::edited_pictures::Edited> {
        self.edited.as_deref()
    }

    /// The preview owed `path`, taken to be made from a picture in hand
    /// on another thread, with its place among the
    /// [`FROM_PICTURES_AT_ONCE`]; `None`, and the preview left owed for
    /// the pool, when that many are in hand already.
    pub fn take_for_picture(self: &Arc<Self>, path: &Path) -> Option<(Owed, InHand)> {
        self.from_pictures
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < FROM_PICTURES_AT_ONCE).then_some(n + 1)
            })
            .ok()?;
        let in_hand = InHand(self.clone());
        let owed = self.take(path)?;
        Some((owed, in_hand))
    }

    /// The roots whose frames get a preview: the ones online when the
    /// list was opened. A frame of a folder under no root gets none;
    /// its file is where the user put it and read from there.
    pub fn set_roots(&self, roots: Vec<PathBuf>) {
        *self.roots.lock().expect("preview roots") = roots;
        // What was owed was the last list's; this list's thumbnails
        // note their own.
        self.owed.lock().expect("previews owed").clear();
    }

    fn under_a_root(&self, path: &Path) -> bool {
        self.roots
            .lock()
            .expect("preview roots")
            .iter()
            .any(|r| path.starts_with(r))
    }

    /// A thumbnail's lookup found `path`'s key: note the frame as owed
    /// a preview when it is under a root and the cache has none for
    /// that key. One stat of the cache's own entry; nothing of the file.
    pub fn note(&self, path: &Path, stat: (u64, u64), hash: &str) {
        if !self.under_a_root(path) {
            return;
        }
        let tag = thumb_tag(path, stat);
        let kept = self
            .cache
            .lock()
            .expect("thumbnail cache")
            .as_ref()
            .is_none_or(|c| c.cap() == 0 || c.preview_cap() == 0 || c.has(hash, SIZE, tag));
        let mut owed = self.owed.lock().expect("previews owed");
        if kept {
            owed.remove(path);
        } else {
            owed.insert(
                path.to_path_buf(),
                Owed {
                    hash: hash.to_string(),
                    tag,
                    stat,
                },
            );
        }
    }

    /// Whether `path` is owed a preview: a question of memory.
    pub fn owes(&self, path: &Path) -> bool {
        self.owed.lock().expect("previews owed").contains_key(path)
    }

    /// The preview owed `path`, taken off the list, when it is still
    /// under a root and the cache is known to have room for it: see
    /// [`ROOM`]. Until the cache's startup count is in, nothing is
    /// made, so no preview's write walks the cache under its lock.
    pub fn take(&self, path: &Path) -> Option<Owed> {
        let owed = self.owed.lock().expect("previews owed").remove(path)?;
        if !self.under_a_root(path) {
            return None;
        }
        if !self.has_room() {
            tracing::debug!(
                "preview {}: the cache has no room for previews",
                path.display()
            );
            return None;
        }
        Some(owed)
    }

    /// Whether the cache is on, counted, and under [`ROOM`] of the
    /// previews' cap.
    fn has_room(&self) -> bool {
        self.cache
            .lock()
            .expect("thumbnail cache")
            .as_ref()
            .is_some_and(|c| {
                c.cap() > 0
                    && c.preview_cap() > 0
                    && c.known_split()
                        .is_some_and(|u| (u.previews.bytes as f64) < c.preview_cap() as f64 * ROOM)
            })
    }

    /// The bytes a folder's run may hold of thumbnails: [`ROOM`] of
    /// their cap, as the previews may hold of theirs, so the grid in use
    /// meanwhile keeps the rest.
    fn thumbs_room(&self) -> u64 {
        self.cache
            .lock()
            .expect("thumbnail cache")
            .as_ref()
            .map_or(0, |c| (c.cap() as f64 * ROOM) as u64)
    }

    /// Make `path`'s preview now, owed or not, and the grid's and the
    /// strip's thumbnails beside it: for a folder asked for ahead
    /// ([`Previews::make_folder`]), whose frames no thumbnail has looked
    /// up. Offline the grid reads its thumbnails alone, at the sizes the
    /// pool makes them at ([`crate::made::MADE`]), never the preview, so
    /// a preview with none would cull offline in the loupe and leave the
    /// grid blank. Reads the file's head for its key, and the file only
    /// when no preview is kept under that key; a preview kept with its
    /// thumbnails missing has them made from it. A preview it makes is
    /// taken off the owed list first, so the pool does not make it a
    /// second time. With `thumbs` false the preview alone is made, and
    /// the thumbnails kept are left as they are: a run whose own
    /// thumbnails would pass their share of the cap
    /// ([`Previews::make_folder`]).
    pub fn make_now(&self, path: &Path, thumbs: bool) -> anyhow::Result<Ahead> {
        if !self.under_a_root(path) {
            return Ok(Ahead::NotUnderARoot);
        }
        let stat = file_stat(path).ok_or_else(|| anyhow::anyhow!("no stat"))?;
        let hash = greycard_library::hash_file(path)?;
        let owed = Owed {
            hash,
            tag: thumb_tag(path, stat),
            stat,
        };
        let (missing, held) = if thumbs {
            self.thumbs_held(&owed)
        } else {
            (Vec::new(), 0)
        };
        let none = FrameThumbs {
            made: 0,
            bytes: held,
        };
        if self.kept_already(&owed) {
            if missing.is_empty() {
                return Ok(Ahead::Kept { thumbs: none });
            }
            let Some(preview) = self.get_at(&owed.hash, owed.tag.recipe, owed.tag.stamp) else {
                return Ok(Ahead::Kept { thumbs: none });
            };
            let made = self.keep_thumbs(path, &owed, &preview, &missing);
            return Ok(Ahead::Kept {
                thumbs: made.and(held),
            });
        }
        if !self.has_room() {
            return Ok(Ahead::NoRoom);
        }
        self.owed.lock().expect("previews owed").remove(path);
        let started = Instant::now();
        let preview = from_file(path)?;
        let thumbs = self.keep_thumbs(path, &owed, &preview, &missing).and(held);
        Ok(match self.keep(path, &owed, preview, started) {
            Some(made) => Ahead::Made { made, thumbs },
            None => Ahead::Changed,
        })
    }

    /// The thumbnail sizes the pool makes ([`crate::made::MADE`]) with
    /// none kept under `owed`'s key, and the bytes of those kept, each
    /// of which is marked used now: a run's frames found with their
    /// thumbnails are its own work as much as those it makes, and the
    /// eviction, which goes by last use, must not take them first to
    /// make room for the rest. None with the thumbnails' cache off.
    fn thumbs_held(&self, owed: &Owed) -> (Vec<u32>, u64) {
        let mut cache = self.cache.lock().expect("thumbnail cache");
        let Some(c) = cache.as_mut().filter(|c| c.cap() > 0) else {
            return (Vec::new(), 0);
        };
        let (mut missing, mut held) = (Vec::new(), 0);
        for size in crate::made::MADE {
            match std::fs::metadata(c.entry_path(&owed.hash, size, owed.tag)) {
                Ok(m) if m.is_file() => {
                    c.settle(&owed.hash, size, owed.tag, true, m.len());
                    held += m.len();
                }
                _ => missing.push(size),
            }
        }
        (missing, held)
    }

    /// The thumbnail sizes the pool makes ([`crate::made::MADE`]) with
    /// none kept under `owed`'s key; none with the thumbnails' cache
    /// off.
    fn thumbs_missing(&self, owed: &Owed) -> Vec<u32> {
        let cache = self.cache.lock().expect("thumbnail cache");
        let Some(c) = cache.as_ref().filter(|c| c.cap() > 0) else {
            return Vec::new();
        };
        crate::made::MADE
            .iter()
            .copied()
            .filter(|&size| !c.has(&owed.hash, size, owed.tag))
            .collect()
    }

    /// Keep `preview` brought down to each of `sizes` under `owed`'s
    /// key, as the pool would have kept the thumbnails it made from the
    /// camera's picture; nothing when the file changed meanwhile. How
    /// many were kept, and their bytes.
    fn keep_thumbs(&self, path: &Path, owed: &Owed, preview: &Thumb, sizes: &[u32]) -> FrameThumbs {
        let mut kept = FrameThumbs::default();
        if sizes.is_empty() || file_stat(path) != Some(owed.stat) {
            return kept;
        }
        let Some(picture) =
            image::RgbImage::from_raw(preview.width, preview.height, preview.rgb.clone())
        else {
            return kept;
        };
        for &size in sizes {
            // Encoded outside the cache's lock, as `keep` encodes the
            // preview: the grid's lookups take the lock, and a run's
            // encodes would hold them up.
            let thumb = shrunk(&picture, size);
            let entry = match greycard_library::thumbs::encode(
                &thumb,
                owed.tag,
                greycard_library::thumbs::QUALITY,
            ) {
                Ok(entry) => entry,
                Err(e) => {
                    tracing::debug!("thumbnail {} at {size}: not encoded: {e}", path.display());
                    continue;
                }
            };
            let mut cache = self.cache.lock().expect("thumbnail cache");
            let Some(c) = cache.as_mut() else {
                break;
            };
            match c.put_bytes(&owed.hash, size, owed.tag, &entry) {
                Ok(()) => {
                    kept.made += 1;
                    kept.bytes += entry.len() as u64;
                }
                Err(e) => tracing::debug!("thumbnail {} at {size}: not kept: {e}", path.display()),
            }
        }
        kept
    }

    /// What [`Previews::make_folder`] would do, without making
    /// anything: the frames in `folder` (and below it when `below`),
    /// how many have their preview kept already, the bytes the rest
    /// would take, and how many of those the previews' room holds. Reads
    /// each frame's head for its key, as a making would, and nothing
    /// more; `stop` is read between files, and `progress` told after
    /// each, so a sheet can count a share as it goes.
    pub fn estimate_folder(
        self: &Arc<Self>,
        folder: &Path,
        below: bool,
        apart: bool,
        stop: &AtomicBool,
        mut progress: impl FnMut(&Estimate),
    ) -> Estimate {
        let listed = {
            let dir = folder.to_path_buf();
            watched(folder, stop, ANSWER_WAIT, move || {
                frames_in(&dir, below, apart)
            })
        };
        let files = match listed {
            Watched::Done(Ok(files)) => files,
            Watched::Stopped => {
                return Estimate {
                    stopped: true,
                    ..Estimate::default()
                };
            }
            Watched::Done(Err(_)) | Watched::Gone | Watched::Lost => {
                let est = Estimate {
                    gone: true,
                    ..Estimate::default()
                };
                progress(&est);
                return est;
            }
        };
        let mut est = Estimate {
            frames: files.len(),
            ..Estimate::default()
        };
        self.reckon_room(&mut est);
        progress(&est);
        for file in &files {
            if stop.load(Ordering::Acquire) {
                est.stopped = true;
                break;
            }
            if !self.under_a_root(file) {
                est.outside += 1;
            } else {
                // The head read on a thread of its own, watched: a share
                // gone away hangs it, and the count ends rather than wait.
                let path = file.clone();
                let key = match watched(folder, stop, ANSWER_WAIT, move || {
                    file_stat(&path).and_then(|stat| {
                        let hash = greycard_library::hash_file(&path).ok()?;
                        Some(Owed {
                            hash,
                            tag: thumb_tag(&path, stat),
                            stat,
                        })
                    })
                }) {
                    Watched::Done(key) => key,
                    Watched::Stopped => {
                        est.stopped = true;
                        break;
                    }
                    Watched::Gone => {
                        est.gone = true;
                        break;
                    }
                    Watched::Lost => None,
                };
                match key {
                    Some(owed) if self.kept_already(&owed) => {
                        est.kept += 1;
                        if !self.thumbs_missing(&owed).is_empty() {
                            est.thumbs_owed += 1;
                        }
                    }
                    Some(_) => est.to_make += 1,
                    None if !answers(folder, ANSWER_WAIT) => {
                        est.gone = true;
                        break;
                    }
                    None => est.unread += 1,
                }
            }
            est.counted += 1;
            if est.cache_counting {
                self.reckon_room(&mut est);
            }
            est.settle();
            progress(&est);
        }
        est.settle();
        est
    }

    /// The room left and a preview's size, into `est`, and whether the
    /// cache is still being counted (the room not known yet).
    fn reckon_room(&self, est: &mut Estimate) {
        let (room_left, per_frame) = self.room_and_size();
        est.room_left = room_left;
        est.per_frame = per_frame;
        est.cache_counting = self.cache_state() == CacheState::Counting;
    }

    /// Whether the cache is off, still being counted after a launch,
    /// or counted.
    fn cache_state(&self) -> CacheState {
        let cache = self.cache.lock().expect("thumbnail cache");
        match cache.as_ref() {
            None => CacheState::Off,
            Some(c) if c.cap() == 0 || c.preview_cap() == 0 => CacheState::Off,
            Some(c) if c.known_split().is_none() => CacheState::Counting,
            Some(_) => CacheState::Counted,
        }
    }

    /// The bytes the previews may still take before [`ROOM`] (`None`
    /// with the cache off or not counted yet), and a preview's size to
    /// reckon with: the mean of those kept, once there are enough of
    /// them to say, else [`TYPICAL_BYTES`].
    fn room_and_size(&self) -> (Option<u64>, u64) {
        let cache = self.cache.lock().expect("thumbnail cache");
        let Some(c) = cache.as_ref() else {
            return (None, TYPICAL_BYTES);
        };
        let Some(split) = c.known_split() else {
            return (None, TYPICAL_BYTES);
        };
        let per_frame = if split.previews.entries >= MEAN_FROM {
            (split.previews.bytes / split.previews.entries as u64).max(1)
        } else {
            TYPICAL_BYTES
        };
        if c.cap() == 0 || c.preview_cap() == 0 {
            return (Some(0), per_frame);
        }
        let room = (c.preview_cap() as f64 * ROOM) as u64;
        (Some(room.saturating_sub(split.previews.bytes)), per_frame)
    }

    /// Make the previews of every frame in `folder`, and in its
    /// folders below when `below`, ahead of any look at them: a shoot
    /// on a NAS made ready to cull before the drive is away or the
    /// link is slow. One file at a time, so the share is read as a
    /// copy would read it; `stop` is read between files, and the run
    /// ends early when the cache has no more room. `progress` is told
    /// after each file.
    pub fn make_folder(
        self: &Arc<Self>,
        folder: &Path,
        below: bool,
        apart: bool,
        stop: &AtomicBool,
        mut progress: impl FnMut(&AheadCount),
    ) -> AheadCount {
        let mut count = AheadCount::default();
        let listed = {
            let dir = folder.to_path_buf();
            watched(folder, stop, ANSWER_WAIT, move || {
                frames_in(&dir, below, apart)
            })
        };
        let files = match listed {
            Watched::Done(Ok(files)) => files,
            Watched::Stopped => {
                count.stopped = true;
                return self.made_folder(folder, count);
            }
            Watched::Done(Err(_)) | Watched::Gone | Watched::Lost => {
                count.gone = true;
                progress(&count);
                return self.made_folder(folder, count);
            }
        };
        count.total = files.len();
        // Just after a launch the cache is still being counted, and
        // without the count no room can be told: the run waits for it,
        // rather than end at once as though the cache were full.
        loop {
            match self.cache_state() {
                CacheState::Counted => break,
                CacheState::Off => {
                    count.off = true;
                    progress(&count);
                    return self.made_folder(folder, count);
                }
                CacheState::Counting => {
                    if stop.load(Ordering::Acquire) {
                        count.stopped = true;
                        count.waiting = false;
                        return self.made_folder(folder, count);
                    }
                    if !count.waiting {
                        count.waiting = true;
                        progress(&count);
                    }
                    std::thread::sleep(COUNT_LOOK);
                }
            }
        }
        count.waiting = false;
        progress(&count);
        let thumbs_room = self.thumbs_room();
        let mut thumbed = 0usize;
        for file in &files {
            if stop.load(Ordering::Acquire) {
                count.stopped = true;
                break;
            }
            // The run's own thumbnails kept under [`ROOM`] of their cap:
            // past it, the eviction, which goes by last use, would take
            // the run's first frames' to make room for its last, and
            // those would be blank in the grid offline. A frame's are
            // reckoned at the mean of those so far, so it has all its
            // sizes or none; the previews go on.
            let mean = count.thumb_bytes / thumbed.max(1) as u64;
            if !count.thumbs_full && thumbed > 0 && count.thumb_bytes + mean > thumbs_room {
                count.thumbs_full = true;
            }
            let thumbs = !count.thumbs_full;
            // The file's work on a thread of its own, watched: on a
            // share gone away a read hangs in the system until it gives
            // up, minutes on, and neither the stop nor the folder's
            // answer would be heard meanwhile.
            let (me, path) = (self.clone(), file.clone());
            let (ahead, error) = match watched(folder, stop, ANSWER_WAIT, move || {
                me.make_now(&path, thumbs)
            }) {
                Watched::Done(Ok(ahead)) => (Some(ahead), None),
                Watched::Done(Err(e)) => (None, Some(e)),
                Watched::Stopped => {
                    count.stopped = true;
                    break;
                }
                Watched::Gone => {
                    count.gone = true;
                    break;
                }
                Watched::Lost => (None, Some(anyhow::anyhow!("its thread was lost"))),
            };
            let mut thumbs_of = |t: FrameThumbs| {
                count.thumbs += t.made;
                count.thumb_bytes += t.bytes;
                thumbed += usize::from(t.bytes > 0);
            };
            match ahead {
                Some(Ahead::Made { made, thumbs }) => {
                    thumbs_of(thumbs);
                    count.made += 1;
                    count.bytes += made.bytes;
                }
                Some(Ahead::Kept { thumbs }) => {
                    thumbs_of(thumbs);
                    count.kept += 1;
                }
                Some(Ahead::NoRoom) => {
                    count.full = true;
                    break;
                }
                Some(Ahead::NotUnderARoot) | Some(Ahead::Changed) => count.skipped += 1,
                None => {}
            }
            // A file that failed may be the share going: the folder
            // asked, and one that no longer answers ends the run, rather
            // than fail each file left in turn.
            if error.is_some() && !answers(folder, ANSWER_WAIT) {
                count.gone = true;
                break;
            }
            if let Some(e) = &error {
                tracing::debug!("preview {}: not made: {e:#}", file.display());
                count.failed += 1;
            }
            count.done += 1;
            progress(&count);
        }
        self.made_folder(folder, count)
    }

    /// A folder's run over: logged, and handed back.
    fn made_folder(&self, folder: &Path, count: AheadCount) -> AheadCount {
        tracing::info!(
            "previews of {}: {} made ({} KB), {} kept already, {} skipped, {} failed of {}; \
             {} thumbnails made, {} KB held{}{}",
            folder.display(),
            count.made,
            count.bytes / 1024,
            count.kept,
            count.skipped,
            count.failed,
            count.total,
            count.thumbs,
            count.thumb_bytes / 1024,
            if count.thumbs_full {
                ", thumbnails stopped at their share of the cap"
            } else {
                ""
            },
            if count.gone {
                ", the folder no longer answers"
            } else if count.off {
                ", the cache is off"
            } else if count.full {
                ", the cache is full"
            } else if count.stopped {
                ", stopped"
            } else {
                ""
            },
        );
        count
    }

    /// Make `path`'s preview from its file, if it is owed one: the
    /// pool's work, behind the thumbnails. `None` when none was owed,
    /// the cache had no room, one was kept meanwhile, or the file
    /// changed under it.
    pub fn make(&self, path: &Path) -> anyhow::Result<Option<Made>> {
        let Some(owed) = self.take(path) else {
            return Ok(None);
        };
        if self.kept_already(&owed) || file_stat(path) != Some(owed.stat) {
            return Ok(None);
        }
        let started = Instant::now();
        let thumb = from_file(path)?;
        Ok(self.keep(path, &owed, thumb, started))
    }

    /// Make `path`'s preview from the camera's picture decoded for
    /// something else (the culling loupe), if it is owed one: no read
    /// of the file beyond a stat to see it has not changed.
    #[cfg(any(test, feature = "testing"))]
    pub fn make_from(
        &self,
        path: &Path,
        picture: &image::RgbImage,
        orientation: Orientation,
    ) -> Option<Made> {
        let owed = self.take(path)?;
        self.make_taken(path, &owed, picture, orientation)
    }

    /// Make a preview [`take`](Self::take)n off the list from a picture
    /// in hand: the cull threads take it, which is a question of
    /// memory, and hand this to another thread, so the next decode is
    /// not held up by the resize and the encode.
    pub fn make_taken(
        &self,
        path: &Path,
        owed: &Owed,
        picture: &image::RgbImage,
        orientation: Orientation,
    ) -> Option<Made> {
        if self.kept_already(owed) || file_stat(path) != Some(owed.stat) {
            return None;
        }
        let started = Instant::now();
        self.keep(path, owed, sized(picture, orientation), started)
    }

    fn kept_already(&self, owed: &Owed) -> bool {
        self.cache
            .lock()
            .expect("thumbnail cache")
            .as_ref()
            .is_some_and(|c| c.has(&owed.hash, SIZE, owed.tag))
    }

    /// Put a preview made under `owed`'s key, unless the file changed
    /// while it was made. The JPEG is encoded outside the cache's lock,
    /// which every thumbnail lookup and the window's delete take; only
    /// the write, the rename and the count are under it.
    fn keep(&self, path: &Path, owed: &Owed, thumb: Thumb, started: Instant) -> Option<Made> {
        if file_stat(path) != Some(owed.stat) {
            tracing::debug!(
                "preview {}: the file changed while it was made; not kept",
                path.display()
            );
            return None;
        }
        let entry = match greycard_library::thumbs::encode(&thumb, owed.tag, QUALITY) {
            Ok(entry) => entry,
            Err(e) => {
                tracing::debug!("preview {}: not encoded: {e}", path.display());
                return None;
            }
        };
        let mut cache = self.cache.lock().expect("thumbnail cache");
        let cache = cache.as_mut()?;
        if let Err(e) = cache.put_bytes(&owed.hash, SIZE, owed.tag, &entry) {
            tracing::debug!("preview {}: not kept: {e}", path.display());
            return None;
        }
        let bytes = entry.len() as u64;
        let made = Made {
            width: thumb.width,
            height: thumb.height,
            bytes,
            seconds: started.elapsed().as_secs_f64(),
        };
        tracing::debug!(
            "preview {}: {}x{}, {} KB in {:.0} ms",
            path.display(),
            made.width,
            made.height,
            made.bytes / 1024,
            made.seconds * 1e3
        );
        Some(made)
    }

    /// The preview kept under the hash and stamp of the file at `path`,
    /// under its recipe ([`thumb_recipe`]), or, the file out of reach,
    /// under one it had before ([`earlier_recipes`]): from the cache
    /// alone, nothing of the file read but a stat after a miss. The
    /// entry is read under the cache's lock and decoded outside it.
    pub fn get(&self, path: &Path, hash: &str, stamp: u64) -> Option<Thumb> {
        self.get_at(hash, thumb_recipe(path), stamp)
            .or_else(|| earlier_recipes(path).find_map(|earlier| self.get_at(hash, earlier, stamp)))
    }

    fn get_at(&self, hash: &str, recipe: u16, stamp: u64) -> Option<Thumb> {
        let tag = Tag { recipe, stamp };
        let bytes = self
            .cache
            .lock()
            .expect("thumbnail cache")
            .as_ref()?
            .read(hash, SIZE, tag)?;
        let thumb = greycard_library::thumbs::decode(&bytes, tag);
        if let Some(cache) = self.cache.lock().expect("thumbnail cache").as_mut() {
            cache.settle(hash, SIZE, tag, thumb.is_some(), bytes.len() as u64);
        }
        thumb
    }

    /// The hash and stamp a file's preview is kept under: a stat and a
    /// read of its first 64 KB, for a frame with no row to say them.
    #[cfg(any(test, feature = "testing"))]
    pub fn key_of(path: &Path) -> Option<(String, u64)> {
        crate::worker::thumb_key(path)
    }
}

/// A frame's thumbnails after [`Previews::make_now`]: how many it made,
/// and the bytes of all it has in the store, made or found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameThumbs {
    pub made: usize,
    pub bytes: u64,
}

impl FrameThumbs {
    /// These, with `found` bytes of thumbnails found kept.
    fn and(self, found: u64) -> Self {
        Self {
            made: self.made,
            bytes: self.bytes + found,
        }
    }
}

/// What [`Previews::make_now`] did with one file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ahead {
    /// The preview made, and the thumbnails beside it.
    Made { made: Made, thumbs: FrameThumbs },
    /// A preview was kept under the file's key already; the thumbnails
    /// it lacked made from it.
    Kept { thumbs: FrameThumbs },
    /// The cache is off, not counted yet, or past [`ROOM`].
    NoRoom,
    /// The file is under no root: it gets no preview.
    NotUnderARoot,
    /// The file changed while it was made; nothing kept.
    Changed,
}

/// Where a [`Previews::make_folder`] has got.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AheadCount {
    /// The frames found in the folder.
    pub total: usize,
    /// The frames looked at so far.
    pub done: usize,
    pub made: usize,
    /// Bytes the previews made take in the cache.
    pub bytes: u64,
    pub kept: usize,
    /// Thumbnails made beside the previews, at the grid's and the
    /// strip's sizes.
    pub thumbs: usize,
    /// Bytes the thumbnails of the frames looked at take in the store,
    /// made or found.
    pub thumb_bytes: u64,
    /// The thumbnails stopped: more would pass [`ROOM`] of their cap,
    /// and the eviction would take the run's first ones. The previews
    /// went on.
    pub thumbs_full: bool,
    pub skipped: usize,
    pub failed: usize,
    /// Ended by `stop`.
    pub stopped: bool,
    /// Ended because the cache has no more room.
    pub full: bool,
    /// Ended because the folder no longer answers: a share gone away.
    pub gone: bool,
    /// Ended at once: the previews' cache is off.
    pub off: bool,
    /// Waiting for the cache's count, just after a launch.
    pub waiting: bool,
}

/// Where the cache stands for a folder made ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheState {
    Off,
    Counting,
    Counted,
}

/// What a [`watched`] piece of work came to.
enum Watched<R> {
    Done(R),
    /// `stop` was set while it ran; it is left to end on its own.
    Stopped,
    /// It ran past the wait and the folder no longer answers: a share
    /// gone away. It is left to end on its own, whenever the system
    /// gives up on the share.
    Gone,
    /// No thread could be had for it, or it panicked.
    Lost,
}

/// `work` on a thread of its own, waited on with `stop` heard every
/// [`COUNT_LOOK`], and, each time it has run `wait` more, `folder`
/// asked whether it still answers ([`answers`]). A thread left behind
/// (stopped, or the folder gone) ends on its own, its answer dropped.
fn watched<R: Send + 'static>(
    folder: &Path,
    stop: &AtomicBool,
    wait: Duration,
    work: impl FnOnce() -> R + Send + 'static,
) -> Watched<R> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("previews ahead".into())
        .spawn(move || {
            let _ = tx.send(work());
        });
    if spawned.is_err() {
        return Watched::Lost;
    }
    let mut since = Instant::now();
    loop {
        match rx.recv_timeout(COUNT_LOOK) {
            Ok(r) => return Watched::Done(r),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Watched::Lost,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::Acquire) {
            return Watched::Stopped;
        }
        if since.elapsed() >= wait {
            if !answers(folder, wait) {
                // Its answer may have come while the folder was asked.
                return match rx.try_recv() {
                    Ok(r) => Watched::Done(r),
                    Err(_) => Watched::Gone,
                };
            }
            since = Instant::now();
        }
    }
}

/// Whether `folder` can still be listed: asked on a thread of its own
/// and given `wait`, since on a share gone away the listing itself may
/// hang. A thread that cannot be had takes it for there.
fn answers(folder: &Path, wait: Duration) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let dir = folder.to_path_buf();
    let asked = std::thread::Builder::new()
        .name("previews answer".into())
        .spawn(move || {
            let _ = tx.send(std::fs::read_dir(&dir).is_ok());
        });
    if asked.is_err() {
        return true;
    }
    rx.recv_timeout(wait).unwrap_or(false)
}

/// A preview read from `path`: the camera's picture, or the picture
/// file itself; a raw with neither goes the thumbnail's way, through a
/// quick develop.
fn from_file(path: &Path) -> anyhow::Result<Thumb> {
    match crate::camera::camera_picture_at_least(path, SIZE) {
        Ok((picture, orientation)) => Ok(sized(&picture, orientation)),
        // A picture's thumbnail is the same decode of the same file,
        // so what refused it here would refuse it again.
        Err(e) if greycard_core::picture::is_picture_path(path) => Err(e),
        Err(_) => {
            let (width, height, rgb) = thumbnail(path, SIZE)?;
            Ok(Thumb { width, height, rgb })
        }
    }
}

/// What [`Previews::estimate_folder`] found.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Estimate {
    /// The frames found in the folder.
    pub frames: usize,
    /// The frames looked at so far.
    pub counted: usize,
    /// With a preview kept under their key already.
    pub kept: usize,
    /// Owed a preview.
    pub to_make: usize,
    /// Of those `kept`, the ones owed a thumbnail all the same, made
    /// from the preview kept: a preview made ahead by an earlier build
    /// that made it alone.
    pub thumbs_owed: usize,
    /// Under no root: they get no preview.
    pub outside: usize,
    /// Their head could not be read.
    pub unread: usize,
    /// The bytes a preview is reckoned at.
    pub per_frame: u64,
    /// `to_make` previews at `per_frame`.
    pub bytes: u64,
    /// The bytes the previews may still take before [`ROOM`]; `None`
    /// with the cache off or not counted yet.
    pub room_left: Option<u64>,
    /// How many of `to_make` the room holds.
    pub fits: usize,
    /// Ended by `stop`: the counts are of the files looked at.
    pub stopped: bool,
    /// The folder could not be listed, or stopped answering: a share
    /// gone away. The counts are of the files looked at.
    pub gone: bool,
    /// The cache is still being counted after a launch: `room_left`
    /// is not known yet, and `fits` holds all of `to_make`.
    pub cache_counting: bool,
}

impl Estimate {
    fn settle(&mut self) {
        self.bytes = self.to_make as u64 * self.per_frame;
        self.fits = match self.room_left {
            Some(room) => self.to_make.min(
                (room / self.per_frame.max(1))
                    .try_into()
                    .unwrap_or(usize::MAX),
            ),
            // Not known: not said to be none.
            None => self.to_make,
        };
    }
}

/// The frames in `folder`, and below it when `below`, in name order:
/// each folder listed as the window lists it
/// (`greycard_library::files::list_files`), so a folder made ahead
/// has the frames its grid shows: regular files only, no hidden ones,
/// no HEIF in PQ or HLG, and a camera's JPEG beside its raw the raw's
/// unless `apart` (the Settings' Separate frames). Folders below are
/// not links, and not those the library index's walk passes over
/// (`greycard_core::decode::is_passed_over`: hidden ones, and another
/// program's package, as Lightroom's `.lrdata` or a Photos library),
/// asked by the same function. An error when `folder` itself cannot
/// be listed; a folder below that cannot is passed over.
fn frames_in(folder: &Path, below: bool, apart: bool) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    let mut first = true;
    while let Some(dir) = folders.pop() {
        if below {
            match std::fs::read_dir(&dir) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        // The index's own test, so the two walks pass
                        // over the same folders.
                        if greycard_core::decode::is_passed_over(Path::new(&entry.file_name())) {
                            continue;
                        }
                        if entry.file_type().is_ok_and(|k| k.is_dir()) {
                            folders.push(entry.path());
                        }
                    }
                }
                Err(e) if first => return Err(e),
                Err(e) => {
                    tracing::debug!("previews: {} not listed: {e}", dir.display());
                    continue;
                }
            }
        }
        match greycard_library::files::list_files(&dir, apart) {
            Ok(frames) => out.extend(frames),
            Err(e) if first => return Err(std::io::Error::other(e)),
            Err(e) => tracing::debug!("previews: {} not listed: {e:#}", dir.display()),
        }
        first = false;
    }
    out.sort();
    Ok(out)
}

/// `picture` brought down to `size` on its long edge, area-averaged,
/// or left as it is when no larger.
fn shrunk(picture: &image::RgbImage, size: u32) -> Thumb {
    let (w, h) = picture.dimensions();
    let long = w.max(h);
    if long <= size {
        return Thumb {
            width: w,
            height: h,
            rgb: picture.as_raw().clone(),
        };
    }
    let scale = size as f64 / long as f64;
    let (sw, sh) = (
        ((w as f64 * scale).round() as u32).clamp(1, size),
        ((h as f64 * scale).round() as u32).clamp(1, size),
    );
    let small = image::imageops::thumbnail(picture, sw, sh);
    Thumb {
        width: sw,
        height: sh,
        rgb: small.into_raw(),
    }
}

/// A picture brought to [`SIZE`] on its long edge (area-averaged, so
/// the long edge is the size and not the nearest whole factor under
/// it: a 24 MP frame's 6000 would be 1500 by a whole factor), left as
/// it is when smaller, and turned as the camera says.
fn sized(picture: &image::RgbImage, orientation: Orientation) -> Thumb {
    let (w, h) = (picture.width(), picture.height());
    let long = w.max(h);
    let small;
    let picture = if long > SIZE {
        let scale = SIZE as f64 / long as f64;
        let (sw, sh) = (
            ((w as f64 * scale).round() as u32).clamp(1, SIZE),
            ((h as f64 * scale).round() as u32).clamp(1, SIZE),
        );
        small = image::imageops::thumbnail(picture, sw, sh);
        &small
    } else {
        picture
    };
    let (width, height, rgb) = crate::camera::turn_rgb8(
        picture.width(),
        picture.height(),
        picture.as_raw(),
        orientation,
    );
    Thumb { width, height, rgb }
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_library::thumbs::Thumbs;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-previews-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A PNG of `w` by `h`, a smooth ramp: a picture file the
    /// thumbnail's maker reads whole, as it reads a camera's preview.
    fn png(path: &Path, w: u32, h: u32) {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 90])
        });
        img.save(path).unwrap();
    }

    /// Previews over a cache of the test's own, its count seeded as the
    /// editor's startup seeds it.
    fn previews_at(dir: &Path, cap: u64) -> Arc<Previews> {
        let mut thumbs = Thumbs::at(dir.join("thumbs"), cap).with_previews(SIZE, cap);
        thumbs.seed_split(greycard_library::thumbs::split_at(thumbs.root(), SIZE));
        let cache: ThumbCache = Arc::new(Mutex::new(Some(thumbs)));
        Arc::new(Previews::new(cache))
    }

    /// The key is the thumbnails' own with a long edge of `SIZE`: the
    /// file's content hash, the recipe and the file's mtime stamp.
    #[test]
    fn a_preview_is_kept_under_the_thumbnails_key_at_its_own_size() {
        let dir = scratch("key");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.png");
        png(&file, 4000, 3000);
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let (hash, stamp) = Previews::key_of(&file).unwrap();
        previews.note(&file, file_stat(&file).unwrap(), &hash);
        assert!(previews.owes(&file));
        let made = previews.make(&file).unwrap().expect("made");
        assert_eq!(
            (made.width, made.height),
            (2048, 1536),
            "to the size, not a whole factor"
        );
        assert!(made.bytes > 0);
        let cache = previews.cache.lock().unwrap();
        let entry = cache
            .as_ref()
            .unwrap()
            .entry_path(&hash, SIZE, thumb_tag(&file, (0, stamp)));
        assert!(
            entry.ends_with(format!(
                "{hash}-2048-r{}-{stamp}.thumb",
                thumb_recipe(&file)
            )),
            "{}",
            entry.display()
        );
        assert_eq!(std::fs::metadata(&entry).unwrap().len(), made.bytes);
        drop(cache);
        assert!(!previews.owes(&file), "made once");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Made, then read back from the cache alone with the file gone:
    /// the round trip the offline loupe rests on. Noted again, a frame
    /// with its preview kept is owed nothing; and a file changed since
    /// its note is not kept under the old key.
    #[test]
    fn a_preview_made_is_read_back_with_the_file_gone() {
        let dir = scratch("round");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("b.png");
        png(&file, 3000, 2000);
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let stat = file_stat(&file).unwrap();
        let (hash, stamp) = Previews::key_of(&file).unwrap();
        previews.note(&file, stat, &hash);
        previews.make(&file).unwrap().expect("made");
        previews.note(&file, stat, &hash);
        assert!(!previews.owes(&file), "kept already");
        std::fs::remove_file(&file).unwrap();
        let got = previews
            .get(&file, &hash, stamp)
            .expect("read from the cache");
        assert_eq!((got.width, got.height), (2048, 1365));
        assert!(
            previews.get(&file, &hash, stamp + 1).is_none(),
            "another stamp"
        );

        // A second file, changed after its note: not kept.
        let other = root.join("c.png");
        png(&other, 1000, 800);
        let (hash, _) = Previews::key_of(&other).unwrap();
        previews.note(&other, (1, 1), &hash);
        assert_eq!(previews.make(&other).unwrap(), None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A picture's preview kept before its profile was read, under the
    /// raws' recipe or an earlier step's: read for a file out of reach,
    /// which cannot be made again until it is back; never for one in
    /// reach, which is made again the new way.
    #[test]
    fn a_pictures_preview_kept_before_profiles_stands_in_offline_only() {
        let dir = scratch("earlier");
        let file = dir.join("exported.png");
        png(&file, 300, 200);
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        let (hash, stamp) = Previews::key_of(&file).unwrap();
        let kept = Thumb {
            width: 3,
            height: 2,
            rgb: vec![60; 18],
        };
        let keep = |recipe, thumb: &Thumb| {
            previews
                .cache
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .put_at(&hash, SIZE, Tag { recipe, stamp }, thumb, QUALITY)
                .unwrap();
        };
        let raws = crate::worker::THUMB_RECIPE;
        keep(raws, &kept);
        assert_eq!(earlier_recipes(&file).count(), 0);
        assert!(previews.get(&file, &hash, stamp).is_none(), "in reach");
        std::fs::remove_file(&file).unwrap();
        let earlier: Vec<u16> = earlier_recipes(&file).collect();
        assert_eq!(earlier, [raws | 1 << 8, raws], "the latest first");
        let got = previews.get(&file, &hash, stamp).expect("out of reach");
        assert_eq!((got.width, got.height), (3, 2));
        // One kept since, before a grey profile was read, is the nearer.
        let nearer = Thumb {
            width: 2,
            height: 2,
            rgb: vec![60; 12],
        };
        keep(raws | 1 << 8, &nearer);
        let got = previews.get(&file, &hash, stamp).expect("out of reach");
        assert_eq!((got.width, got.height), (2, 2));
        // A raw has no earlier recipe: its own is the same.
        assert_eq!(earlier_recipes(&dir.join("gone.CR3")).count(), 0);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The cost of a preview on the frames of `GREYCARD_SAMPLES`: made
    /// from each file as the pool makes it, into a cache of the test's
    /// own, the bytes and the time of each and the whole folder's.
    /// Nothing is written beside the samples. Run with `--release
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "reads the folder named by GREYCARD_SAMPLES"]
    fn the_samples_previews() {
        let Some(samples) = std::env::var_os("GREYCARD_SAMPLES").map(PathBuf::from) else {
            eprintln!("set GREYCARD_SAMPLES to a folder of raws");
            return;
        };
        let dir = scratch("samples");
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![samples.clone()]);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&samples)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && (greycard_core::picture::is_picture_path(p)
                        || p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                            greycard_core::decode::RAW_EXTENSIONS
                                .iter()
                                .any(|r| r.eq_ignore_ascii_case(e))
                        }))
            })
            .collect();
        files.sort();
        let (mut bytes, mut seconds, mut made, mut read) = (0u64, 0.0f64, 0usize, 0.0f64);
        for f in &files {
            let (hash, stamp) = Previews::key_of(f).unwrap();
            previews.note(f, file_stat(f).unwrap(), &hash);
            match previews.make(f) {
                Ok(Some(m)) => {
                    // Read back as the offline loupe reads it.
                    let started = Instant::now();
                    previews.get(f, &hash, stamp).expect("kept");
                    let back = started.elapsed().as_secs_f64();
                    println!(
                        "{}: {}x{}, {} KB, made in {:.0} ms, read in {:.1} ms",
                        f.file_name().unwrap().to_string_lossy(),
                        m.width,
                        m.height,
                        m.bytes / 1024,
                        m.seconds * 1e3,
                        back * 1e3
                    );
                    bytes += m.bytes;
                    seconds += m.seconds;
                    read += back;
                    made += 1;
                }
                other => println!("{}: {other:?}", f.display()),
            }
        }
        let n = made.max(1) as f64;
        println!(
            "{made} of {} made: {:.1} MB, {:.0} KB, {:.0} ms to make and {:.1} ms to read a frame, \
             {:.2} s in all",
            files.len(),
            bytes as f64 / 1e6,
            bytes as f64 / n / 1024.0,
            seconds * 1e3 / n,
            read * 1e3 / n,
            seconds
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// Only frames under a root are owed one; none is made with the
    /// cache off or past its share of the cap; one made from a picture
    /// in hand reads nothing of the file but its stat.
    #[test]
    fn previews_are_owed_under_a_root_and_made_only_with_room() {
        let dir = scratch("room");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let (inside, outside) = (root.join("in.png"), dir.join("out.png"));
        png(&inside, 600, 400);
        png(&outside, 600, 400);
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        for f in [&inside, &outside] {
            let (hash, _) = Previews::key_of(f).unwrap();
            previews.note(f, file_stat(f).unwrap(), &hash);
        }
        assert!(previews.owes(&inside));
        assert!(!previews.owes(&outside), "under no root");

        // From a picture in hand: nothing of the file read for it.
        let picture = image::RgbImage::from_pixel(600, 400, image::Rgb([10, 20, 30]));
        let made = previews
            .make_from(&inside, &picture, Orientation::Rotate90)
            .expect("made from the picture in hand");
        assert_eq!((made.width, made.height), (400, 600), "turned");
        assert!(
            !crate::camera::FILE_READS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&inside),
            "the file's picture is not read"
        );

        // The cache off: owed nothing.
        let off = previews_at(&dir.join("off"), 0);
        off.set_roots(vec![root.clone()]);
        let (hash, _) = Previews::key_of(&outside).unwrap();
        off.note(&inside, file_stat(&inside).unwrap(), &hash);
        assert!(!off.owes(&inside));

        // A cache whose count is not in yet: owed, and not made, so no
        // write walks the cache under its lock; and one past its share
        // of the cap: owed, and not made.
        let unknown = |cap: u64| {
            let cache: ThumbCache = Arc::new(Mutex::new(Some(
                Thumbs::at(dir.join(format!("fresh-{cap}")), cap).with_previews(SIZE, cap),
            )));
            let previews = Previews::new(cache);
            previews.set_roots(vec![root.clone()]);
            previews
        };
        let (hash, _) = Previews::key_of(&inside).unwrap();
        let uncounted = unknown(greycard_library::thumbs::DEFAULT_CAP);
        uncounted.note(&inside, file_stat(&inside).unwrap(), &hash);
        assert!(uncounted.owes(&inside));
        assert_eq!(uncounted.make(&inside).unwrap(), None, "not counted yet");
        let tiny = unknown(4);
        tiny.cache
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .seed_split(greycard_library::thumbs::Split {
                previews: greycard_library::thumbs::Usage {
                    bytes: 3,
                    entries: 1,
                },
                ..Default::default()
            });
        tiny.note(&inside, file_stat(&inside).unwrap(), &hash);
        assert!(tiny.owes(&inside));
        assert_eq!(tiny.make(&inside).unwrap(), None, "no room");
        // The previews' room is their own cap's: thumbnails filling the
        // thumbnails' cap leave it, and previews filling theirs take it,
        // whatever the thumbnails hold.
        let own = |thumbs_mb: u64, previews_mb: u64, thumbs_held: u64, previews_held: u64| {
            let mb = 1024 * 1024;
            let mut cache = Thumbs::at(
                dir.join(format!("own-{thumbs_mb}-{previews_mb}")),
                thumbs_mb * mb,
            )
            .with_previews(SIZE, previews_mb * mb);
            cache.seed_split(greycard_library::thumbs::Split {
                thumbs: greycard_library::thumbs::Usage {
                    bytes: thumbs_held * mb,
                    entries: 1,
                },
                previews: greycard_library::thumbs::Usage {
                    bytes: previews_held * mb,
                    entries: 1,
                },
            });
            let previews = Previews::new(Arc::new(Mutex::new(Some(cache))));
            previews.set_roots(vec![root.clone()]);
            previews.note(&inside, file_stat(&inside).unwrap(), &hash);
            previews.take(&inside).is_some()
        };
        assert!(
            own(300, 8192, 299, 0),
            "a full thumbnail cap leaves the previews room"
        );
        assert!(own(300, 8192, 0, 6000), "under three quarters of their own");
        assert!(!own(300, 8192, 0, 6200), "past three quarters of their own");
        assert!(!own(300, 0, 0, 0), "a previews' cap of nothing keeps none");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Past `FROM_PICTURES_AT_ONCE` previews in hand from pictures, the
    /// next is skipped and left owed for the pool; one let go makes room.
    #[test]
    fn previews_from_pictures_past_the_limit_are_left_for_the_pool() {
        let dir = scratch("at-once");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let files: Vec<PathBuf> = (0..3).map(|i| root.join(format!("{i}.png"))).collect();
        for f in &files {
            png(f, 64, 48);
            let (hash, _) = Previews::key_of(f).unwrap();
            previews.note(f, file_stat(f).unwrap(), &hash);
        }
        let first = previews.take_for_picture(&files[0]).expect("room");
        let second = previews.take_for_picture(&files[1]).expect("room");
        assert_eq!(FROM_PICTURES_AT_ONCE, 2);
        assert!(previews.take_for_picture(&files[2]).is_none(), "skipped");
        assert!(previews.owes(&files[2]), "left owed for the pool");
        drop(first);
        assert!(previews.take_for_picture(&files[2]).is_some(), "room again");
        drop(second);
        crate::testing::remove_dir_retry(&dir);
    }

    /// What was owed is the last list's: new roots clear it, and a
    /// frame whose root is no longer one is not made, whoever takes it.
    #[test]
    fn a_preview_owed_under_a_root_gone_is_not_made() {
        let dir = scratch("stale");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("s.png");
        png(&file, 500, 300);
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let (hash, _) = Previews::key_of(&file).unwrap();
        previews.note(&file, file_stat(&file).unwrap(), &hash);
        assert!(previews.owes(&file));
        previews.set_roots(vec![dir.join("elsewhere")]);
        assert!(!previews.owes(&file), "cleared with the roots");
        // Noted under the old roots and taken under the new.
        previews.set_roots(vec![root.clone()]);
        previews.note(&file, file_stat(&file).unwrap(), &hash);
        *previews.roots.lock().unwrap() = Vec::new();
        assert!(previews.take(&file).is_none());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder asked for ahead: every frame in it and below it made
    /// with no thumbnail looked up, a hidden file and a file under no
    /// root left alone, and a second run finds them all kept.
    #[test]
    fn a_folder_asked_for_ahead_has_every_preview_made() {
        let dir = scratch("folder");
        let root = dir.join("root");
        let shoot = root.join("2026").join("Skye");
        std::fs::create_dir_all(shoot.join("day2")).unwrap();
        png(&shoot.join("a.png"), 3000, 2000);
        png(&shoot.join("b.png"), 2000, 3000);
        png(&shoot.join("day2").join("c.png"), 1200, 800);
        png(&shoot.join("._a.png"), 10, 10);
        std::fs::write(shoot.join("notes.txt"), "not a frame").unwrap();
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let stop = AtomicBool::new(false);

        let mut told = Vec::new();
        let flat = previews.make_folder(&shoot, false, false, &stop, |c| told.push(c.done));
        assert_eq!((flat.total, flat.made, flat.failed), (2, 2, 0));
        assert_eq!(told, [0, 1, 2], "told after each file");

        let deep = previews.make_folder(&shoot, true, false, &stop, |_| {});
        assert_eq!((deep.total, deep.made, deep.kept), (3, 1, 2));

        for file in ["a.png", "b.png", "day2/c.png"] {
            let file = shoot.join(file);
            let (hash, stamp) = Previews::key_of(&file).unwrap();
            assert!(previews.get(&file, &hash, stamp).is_some(), "{file:?}");
        }

        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        png(&elsewhere.join("d.png"), 800, 600);
        let outside = previews.make_folder(&elsewhere, false, false, &stop, |_| {});
        assert_eq!((outside.made, outside.skipped), (0, 1), "under no root");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A stop is read between files, and a cache with no room ends the
    /// run at once rather than failing file after file.
    #[test]
    fn a_folder_ahead_stops_when_told_and_when_the_cache_is_full() {
        let dir = scratch("folder-stop");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        for n in 0..3 {
            png(&root.join(format!("{n}.png")), 1600, 1200);
        }
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let stop = AtomicBool::new(false);
        let count = previews.make_folder(&root, false, false, &stop, |c| {
            if c.done == 1 {
                stop.store(true, Ordering::Release);
            }
        });
        assert!(count.stopped);
        assert_eq!((count.done, count.made), (1, 1));

        // A cache whose previews fill their room: the run ends before
        // the first file is read.
        let cap = 1024 * 1024;
        let mut thumbs = Thumbs::at(dir.join("full"), cap).with_previews(SIZE, cap);
        thumbs.seed_split(greycard_library::thumbs::Split {
            previews: greycard_library::thumbs::Usage {
                bytes: cap,
                entries: 1,
            },
            ..Default::default()
        });
        let full_cache = Arc::new(Previews::new(Arc::new(Mutex::new(Some(thumbs)))));
        full_cache.set_roots(vec![root.clone()]);
        let full = full_cache.make_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        assert!(full.full, "{full:?}");
        assert_eq!((full.total, full.done, full.made), (3, 0, 0));
        crate::testing::remove_dir_retry(&dir);
    }

    /// An estimate makes nothing: it counts the frames, finds those
    /// kept already, reckons the rest at the typical size while the
    /// cache holds too few to say, and says how many fit.
    #[test]
    fn an_estimate_counts_what_a_folder_would_take_and_makes_nothing() {
        let dir = scratch("estimate");
        let root = dir.join("root");
        let shoot = root.join("Skye");
        std::fs::create_dir_all(shoot.join("day2")).unwrap();
        for name in ["a.png", "b.png", "day2/c.png"] {
            png(&shoot.join(name), 1600, 1200);
        }
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let stop = AtomicBool::new(false);

        let mut told = Vec::new();
        let first = previews.estimate_folder(&shoot, true, false, &stop, |e| told.push(e.counted));
        assert_eq!(told, [0, 1, 2, 3], "told after each file");
        assert_eq!((first.frames, first.kept, first.to_make), (3, 0, 3));
        assert_eq!(first.per_frame, TYPICAL_BYTES, "too few kept to say");
        assert_eq!(first.bytes, 3 * TYPICAL_BYTES);
        assert_eq!(first.fits, 3);
        let again = previews.estimate_folder(&shoot, true, false, &stop, |_| {});
        assert_eq!(again.to_make, 3, "the estimate made nothing");

        previews.make_folder(&shoot, false, false, &stop, |_| {});
        let after = previews.estimate_folder(&shoot, true, false, &stop, |_| {});
        assert_eq!((after.kept, after.to_make), (2, 1));
        let flat = previews.estimate_folder(&shoot, false, false, &stop, |_| {});
        assert_eq!((flat.frames, flat.kept, flat.to_make), (2, 2, 0));
        crate::testing::remove_dir_retry(&dir);
    }

    /// The room left is the previews' [`ROOM`] less what they hold, and
    /// a preview is reckoned at the mean of those kept once there are
    /// enough of them; a frame under no root is owed nothing.
    #[test]
    fn an_estimate_says_how_many_fit_the_room_left() {
        let dir = scratch("estimate-room");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        for n in 0..4 {
            png(&root.join(format!("{n}.png")), 800, 600);
        }
        let cap = 1000 * 1024;
        let mut thumbs = Thumbs::at(dir.join("thumbs"), cap).with_previews(SIZE, cap);
        // 700 KB held in 20 previews: 35 KB a frame, 50 KB of room
        // left under 75 % of the cap (750 KB).
        thumbs.seed_split(greycard_library::thumbs::Split {
            previews: greycard_library::thumbs::Usage {
                bytes: 700 * 1024,
                entries: 20,
            },
            ..Default::default()
        });
        let previews = Arc::new(Previews::new(Arc::new(Mutex::new(Some(thumbs)))));
        previews.set_roots(vec![root.clone()]);
        let est = previews.estimate_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        assert_eq!(est.per_frame, 35 * 1024);
        assert_eq!(est.room_left, Some(50 * 1024));
        assert_eq!((est.to_make, est.fits), (4, 1));

        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        png(&elsewhere.join("d.png"), 800, 600);
        let outside =
            previews.estimate_folder(&elsewhere, false, false, &AtomicBool::new(false), |_| {});
        assert_eq!((outside.outside, outside.to_make), (1, 0));

        let unknown = Arc::new(Previews::new(Arc::new(Mutex::new(Some(
            Thumbs::at(dir.join("uncounted"), cap).with_previews(SIZE, cap),
        )))));
        unknown.set_roots(vec![root.clone()]);
        let blind = unknown.estimate_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        assert!(blind.cache_counting, "not counted yet");
        assert_eq!(
            (blind.room_left, blind.fits),
            (None, blind.to_make),
            "not said to be none"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder made ahead has the grid's and the strip's thumbnails
    /// beside each preview, under the key the offline grid reads them
    /// by; a preview made without them (an earlier build's) has them
    /// made from it on the next run, and the file is not read again.
    #[test]
    fn a_folder_ahead_makes_the_grids_thumbnails_too() {
        let dir = scratch("folder-thumbs");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.png");
        png(&file, 3000, 2000);
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let stop = AtomicBool::new(false);
        let count = previews.make_folder(&root, false, false, &stop, |_| {});
        assert_eq!((count.made, count.thumbs), (1, crate::made::MADE.len()));

        let (hash, _) = Previews::key_of(&file).unwrap();
        let tag = thumb_tag(&file, file_stat(&file).unwrap());
        for size in crate::made::MADE {
            let mut cache = previews.cache.lock().unwrap();
            let thumb = cache.as_mut().unwrap().get(&hash, size, tag).expect("kept");
            assert_eq!(thumb.width.max(thumb.height), size, "{size}");
        }

        // An earlier run's preview alone: its thumbnails made from it,
        // the preview left as it was.
        for size in crate::made::MADE {
            let entry = previews
                .cache
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .entry_path(&hash, size, tag);
            std::fs::remove_file(entry).unwrap();
        }
        let preview = previews
            .cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .entry_path(&hash, SIZE, tag);
        let before = std::fs::read(&preview).unwrap();
        let Ahead::Kept { thumbs: again } = previews.make_now(&file, true).unwrap() else {
            panic!("kept");
        };
        assert_eq!(again.made, crate::made::MADE.len());
        assert!(again.bytes > 0);
        assert_eq!(std::fs::read(&preview).unwrap(), before, "not made again");
        assert_eq!(
            previews.make_now(&file, true).unwrap(),
            Ahead::Kept {
                thumbs: FrameThumbs {
                    made: 0,
                    bytes: again.bytes
                }
            },
            "found, and counted"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder whose thumbnails would pass their share of the cap has
    /// them made until then and the previews to the end: the first
    /// frames' thumbnails are still in the store, not evicted for the
    /// last ones', and the run says it stopped making them. Those it
    /// found kept are counted and marked used, so a cache at its cap
    /// evicts others before them.
    #[test]
    fn a_folder_ahead_does_not_evict_its_own_thumbnails() {
        let dir = scratch("folder-thumbs-cap");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let files: Vec<PathBuf> = (0..8u32)
            .map(|n| {
                let file = root.join(format!("{n}.png"));
                png(&file, 1200 + n * 8, 800);
                file
            })
            .collect();
        let thumbs_of = |previews: &Previews, file: &Path| {
            let (hash, _) = Previews::key_of(file).unwrap();
            let tag = thumb_tag(file, file_stat(file).unwrap());
            let cache = previews.cache.lock().unwrap();
            crate::made::MADE
                .iter()
                .filter(|&&size| cache.as_ref().unwrap().has(&hash, size, tag))
                .count()
        };

        // One frame's thumbnails measured, for a cap that holds about
        // three frames' under its share.
        let probe = previews_at(&dir.join("probe"), greycard_library::thumbs::DEFAULT_CAP);
        probe.set_roots(vec![root.clone()]);
        let one = match probe.make_now(&files[0], true).unwrap() {
            Ahead::Made { thumbs, .. } => thumbs.bytes,
            other => panic!("{other:?}"),
        };
        let cap = (one as f64 * 3.5 / ROOM) as u64;
        let mut store = Thumbs::at(dir.join("thumbs"), cap)
            .with_previews(SIZE, greycard_library::thumbs::DEFAULT_PREVIEW_CAP);
        store.seed_split(greycard_library::thumbs::split_at(store.root(), SIZE));
        let previews = Arc::new(Previews::new(Arc::new(Mutex::new(Some(store)))));
        previews.set_roots(vec![root.clone()]);

        let count = previews.make_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        assert!(count.thumbs_full, "{count:?}");
        assert!(!count.full && !count.stopped, "{count:?}");
        assert_eq!(count.made, files.len(), "the previews went on");
        assert!(
            count.thumb_bytes < cap,
            "under the cap, so none evicted: {count:?}"
        );
        let full = crate::made::MADE.len();
        let with: Vec<usize> = files.iter().map(|f| thumbs_of(&previews, f)).collect();
        assert_eq!(with[0], full, "the first frame's kept: {with:?}");
        let n = count.thumbs / full;
        assert!(n >= 2 && n < files.len(), "{with:?}");
        assert!(with[..n].iter().all(|&k| k == full), "{with:?}");
        assert!(with[n..].iter().all(|&k| k == 0), "all or none: {with:?}");

        // Again: what is kept is found and counted, nothing more made,
        // and it stops at the same frame.
        let again = previews.make_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        assert!(again.thumbs_full, "{again:?}");
        assert_eq!((again.kept, again.thumbs), (files.len(), 0), "{again:?}");
        assert_eq!(again.thumb_bytes, count.thumb_bytes);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder made ahead has the frames its grid shows, listed as the
    /// window lists them: a camera's JPEG beside its raw is the raw's
    /// unless apart, a TIFF beside it is a frame of its own, and a named
    /// pipe with a raw's name is no frame (its read would hang).
    #[test]
    fn a_folder_ahead_lists_the_frames_the_grid_shows() {
        let dir = scratch("pairs");
        for name in [
            "P1.ORF", "P1.JPG", "p2.orf", "P2.jpg", "P3.JPG", "P4.ORF", "P4.TIF",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        #[cfg(unix)]
        {
            let made = std::process::Command::new("mkfifo")
                .arg(dir.join("P5.ORF"))
                .status()
                .is_ok_and(|s| s.success());
            assert!(made, "a named pipe for the test");
        }
        let names = |apart| {
            frames_in(&dir, false, apart)
                .unwrap()
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let listed = |apart| {
            greycard_library::files::list_files(&dir, apart)
                .unwrap()
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false), listed(false), "as the window lists them");
        assert_eq!(names(true), listed(true));
        assert!(!names(false).contains(&"P1.JPG".to_string()), "the raw's");
        assert!(names(true).contains(&"P1.JPG".to_string()), "apart");
        assert!(
            names(false).contains(&"P4.TIF".to_string()),
            "a frame of its own"
        );
        assert!(!names(false).contains(&"P5.ORF".to_string()), "no pipe");
        assert!(frames_in(&dir.join("gone"), false, false).is_err());
        crate::testing::remove_dir_retry(&dir);
    }

    /// The walk below passes over what the library index's walk passes
    /// over: Lightroom's `.lrdata` with its smart previews, a Photos
    /// library, and a hidden folder; the ordinary folders' frames are
    /// listed.
    #[test]
    fn a_folder_ahead_passes_over_what_the_index_passes_over() {
        let dir = scratch("packages");
        let passed = [
            "Catalog Smart Previews.lrdata/a/b",
            "Photos Library.photoslibrary/resources/derivatives",
            ".cache",
        ];
        for sub in ["day1", "day1/picks"].iter().chain(&passed) {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            std::fs::write(dir.join(sub).join("F1.ORF"), b"x").unwrap();
        }
        std::fs::write(dir.join("F0.ORF"), b"x").unwrap();
        for sub in passed {
            let top = Path::new(sub).components().next().unwrap().as_os_str();
            assert!(
                greycard_core::decode::is_passed_over(Path::new(top)),
                "{sub}"
            );
        }
        let listed: Vec<PathBuf> = frames_in(&dir, true, false)
            .unwrap()
            .into_iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_path_buf())
            .collect();
        assert_eq!(
            listed,
            [
                PathBuf::from("F0.ORF"),
                Path::new("day1").join("F1.ORF"),
                Path::new("day1").join("picks").join("F1.ORF"),
            ]
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A share gone away mid-run: the first file that fails finds the
    /// folder no longer answers, and the run ends there, said as such,
    /// rather than fail each file left. A folder gone before is said so
    /// by the estimate and the run alike.
    #[test]
    fn a_folder_ahead_ends_when_the_folder_goes() {
        let dir = scratch("folder-gone");
        let root = dir.join("root");
        let shoot = root.join("Skye");
        std::fs::create_dir_all(&shoot).unwrap();
        for n in 0..4 {
            png(&shoot.join(format!("{n}.png")), 1600, 1200);
        }
        let previews = previews_at(&dir, greycard_library::thumbs::DEFAULT_CAP);
        previews.set_roots(vec![root.clone()]);
        let count = previews.make_folder(&shoot, false, false, &AtomicBool::new(false), |c| {
            if c.done == 1 {
                crate::testing::remove_dir_retry(&shoot);
            }
        });
        assert!(count.gone, "{count:?}");
        assert_eq!((count.done, count.made, count.failed), (1, 1, 0));

        let est = previews.estimate_folder(&shoot, false, false, &AtomicBool::new(false), |_| {});
        assert!(est.gone && est.frames == 0, "{est:?}");
        let run = previews.make_folder(&shoot, false, false, &AtomicBool::new(false), |_| {});
        assert!(run.gone && run.total == 0, "{run:?}");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Work that hangs, as a read on a share gone away hangs: watched,
    /// the folder is asked once it has run the wait, and a folder that
    /// no longer answers ends the wait with the work left behind; a
    /// folder there lets slow work finish; a stop is heard at once.
    #[test]
    fn work_that_hangs_on_a_folder_gone_is_left_behind() {
        let dir = scratch("watched");
        let here = dir.join("here");
        std::fs::create_dir_all(&here).unwrap();
        let wait = Duration::from_millis(200);
        let never = AtomicBool::new(false);
        let hang = || std::thread::sleep(Duration::from_secs(30));

        let started = Instant::now();
        let gone = watched(&dir.join("gone"), &never, wait, hang);
        assert!(matches!(gone, Watched::Gone));
        assert!(started.elapsed() < Duration::from_secs(5), "not waited out");

        let slow = watched(&here, &never, wait, || {
            std::thread::sleep(Duration::from_millis(700));
            7
        });
        assert!(matches!(slow, Watched::Done(7)), "slow but there");

        let stop = AtomicBool::new(true);
        let started = Instant::now();
        let stopped = watched(&here, &stop, Duration::from_secs(60), hang);
        assert!(matches!(stopped, Watched::Stopped));
        assert!(started.elapsed() < Duration::from_secs(1), "heard at once");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Just after a launch the cache is not counted yet: the estimate
    /// says so and does not say nothing fits, and the run waits for the
    /// count (its Stop heard meanwhile) rather than end as full. Once
    /// counted, it runs. A cache that is off ends it at once, said so.
    #[test]
    fn a_folder_ahead_waits_for_the_cache_to_be_counted() {
        let dir = scratch("folder-count");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        png(&root.join("a.png"), 1600, 1200);
        let cap = greycard_library::thumbs::DEFAULT_CAP;
        let thumbs = Thumbs::at(dir.join("thumbs"), cap).with_previews(SIZE, cap);
        let cache: ThumbCache = Arc::new(Mutex::new(Some(thumbs)));
        let previews = Arc::new(Previews::new(cache.clone()));
        previews.set_roots(vec![root.clone()]);

        let est = previews.estimate_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        assert!(est.cache_counting, "{est:?}");
        assert_eq!((est.room_left, est.to_make, est.fits), (None, 1, 1));

        let stop = AtomicBool::new(false);
        let mut waited = false;
        let stopped = previews.make_folder(&root, false, false, &stop, |c| {
            if c.waiting {
                waited = true;
                stop.store(true, Ordering::Release);
            }
        });
        assert!(waited, "said it waits");
        assert!(stopped.stopped && !stopped.full, "{stopped:?}");
        assert_eq!(stopped.made, 0);

        // Counted on another thread, as a launch counts it.
        let counting = cache.clone();
        let counted = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let mut c = counting.lock().unwrap();
            let c = c.as_mut().unwrap();
            let split = greycard_library::thumbs::split_at(c.root(), SIZE);
            c.seed_split(split);
        });
        let run = previews.make_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        counted.join().unwrap();
        assert_eq!((run.made, run.full), (1, false), "{run:?}");

        let off = Arc::new(Previews::new(Arc::new(Mutex::new(Some(
            Thumbs::at(dir.join("off"), 0).with_previews(SIZE, 0),
        )))));
        off.set_roots(vec![root.clone()]);
        let none = off.make_folder(&root, false, false, &AtomicBool::new(false), |_| {});
        assert!(none.off && !none.full, "{none:?}");
        crate::testing::remove_dir_retry(&dir);
    }
}
