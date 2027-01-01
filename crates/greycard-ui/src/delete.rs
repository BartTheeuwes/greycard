//! Delete from disk: the frames chosen, or the rejects folder's, each
//! with its sidecars, to the system trash where there is one and for
//! good where there is not.
//!
//! What goes with a frame is what belongs to it and nothing else: the
//! raw or picture itself, its `.gcd` in either place a sidecar is kept
//! (beside it, or under the shoot's hidden folder), and the XMPs whose
//! names are this frame's, as [`greycard_edit_io::xmp::paths_of`] names
//! them for the move of the rejects. The short `IMG.xmp` is only this
//! frame's when no other picture in the folder answers to `IMG`, so a
//! raw deleted beside a JPEG listed apart leaves the XMP the two share.
//! The camera's JPEG beside a raw (`greycard_library::pairs`) is the
//! raw's and goes with it, its own sidecars with it, unless the JPEGs
//! are listed apart; a raw and its JPEG with one short XMP between them
//! take the XMP too, since nothing of its stem is left to answer to it.
//!
//! Nothing outside the folders the caller allows is touched, and no
//! link is followed: a frame, a sidecar or the hidden folder that is
//! a symbolic link keeps the whole frame where it is, since deleting
//! a link would delete nothing the user meant, and deleting through
//! one could delete what they did not.
//!
//! Everything here is pure over the disk and the paths handed in, so
//! it is tested on a scratch folder; the sheet and the window are
//! `panel::delete`'s. The trash itself is handed in as a function, so
//! no test ever puts anything in the user's trash.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::tr;

use greycard_edit::{Placement, SIDECAR_FOLDER, Sidecar};

/// Whether this build has a system trash to move files to: the
/// freedesktop trash on Linux and the BSDs, the Finder's on macOS,
/// the Recycle Bin on Windows. The `trash` crate has no other
/// platforms. Whether the trash takes a given file is only known by
/// asking it: on Linux a file on another disk or a network mount may
/// have none, and that failure is remembered for the folder
/// ([`offer`]).
pub const TRASH_SUPPORTED: bool = cfg!(any(
    windows,
    target_os = "macos",
    all(unix, not(target_os = "android"), not(target_os = "ios"))
));

/// What the sheet offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// "Move to the trash": the default button, and what Enter does.
    pub trash: bool,
    /// "Delete permanently": never the default, never Enter's.
    pub permanent: bool,
}

/// What the sheet offers: the trash wherever the platform has one;
/// permanent removal where it has none, and beside the trash, as a
/// choice the user has to make with the pointer, where the trash has
/// already refused files from this folder this session. A trash that
/// fails never becomes a permanent delete of its own accord.
pub fn offer(supported: bool, refused_here: bool) -> Offer {
    Offer {
        trash: supported,
        permanent: !supported || refused_here,
    }
}

/// How the files go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Trash,
    Permanent,
}

/// One frame to delete, and what goes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doomed {
    pub frame: PathBuf,
    /// The camera's JPEGs beside the raw, which go with it.
    pub companions: Vec<PathBuf>,
    pub sidecars: Vec<PathBuf>,
}

/// What a delete would touch, and what it refuses.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Plan {
    pub frames: Vec<Doomed>,
    /// The frames left alone, and why.
    pub refused: Vec<(PathBuf, String)>,
}

impl Plan {
    pub fn sidecars(&self) -> usize {
        self.frames.iter().map(|d| d.sidecars.len()).sum()
    }

    pub fn companions(&self) -> usize {
        self.frames.iter().map(|d| d.companions.len()).sum()
    }
}

/// What a delete did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Deleted {
    /// The frames no longer on disk: deleted now, or found gone
    /// already between the sheet and the confirm.
    pub frames: Vec<PathBuf>,
    /// How many of them were gone already.
    pub vanished: usize,
    /// How many sidecars went with them.
    pub sidecars: usize,
    /// The camera's JPEGs beside them that went with them: the index
    /// forgets their rows with the frames'.
    pub companions: Vec<PathBuf>,
    /// The camera's JPEGs left behind when their raw went, and why: half
    /// a pair, said so.
    pub companions_left: Vec<(PathBuf, String)>,
    /// The frames that could not be deleted, and why; each is whole
    /// where it was, its sidecars with it.
    pub failed: Vec<(PathBuf, String)>,
    /// The trash refused something, and the delete stopped there.
    pub trash_refused: Option<Refusal>,
    /// The frames after a refusal, not tried.
    pub untried: usize,
}

/// What the trash refused, as found on disk afterwards: `trash`
/// stops at its first error, so part of a frame may have gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub frame: PathBuf,
    pub why: String,
    /// Whether the frame itself went (to the trash, or before).
    pub frame_gone: bool,
    /// Whether it had gone before the confirm, by another hand: the
    /// trash never had it.
    pub was_gone: bool,
    /// Its sidecars still where they were.
    pub left: Vec<PathBuf>,
    /// How many of its sidecars went to the trash.
    pub sidecars_gone: usize,
}

/// The folders a delete may reach, as the disk spells them: each of
/// `dirs` canonical. A folder that will not canonicalize (gone, or
/// not the user's to read) is left out, and so is everything in it.
pub fn allowed(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for d in dirs {
        if let Ok(c) = dunce::canonicalize(d)
            && !out.contains(&c)
        {
            out.push(c);
        }
    }
    out
}

/// Whether `path` may be deleted: a regular file, not a link, whose
/// folder is one of `allowed` (canonical) or the hidden sidecar
/// folder under one. `Ok(false)` when there is nothing there.
fn deletable(path: &Path, allowed: &[PathBuf]) -> Result<bool, String> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    // The folder as the disk has it: a link anywhere above resolves
    // here, and the answer is checked against the allowed folders'
    // own canonical spellings, so a hidden folder that is a link to
    // elsewhere is refused.
    let Ok(folder) = dunce::canonicalize(parent) else {
        return Err(tr!("{} cannot be read", parent.display()));
    };
    let hidden = std::ffi::OsStr::new(SIDECAR_FOLDER);
    let inside = allowed
        .iter()
        .any(|a| *a == folder || a.join(hidden) == folder);
    if !inside {
        return Err(tr!(
            "{} is not in the folder open",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(tr!(
            "{} is a link",
            path.file_name().unwrap_or_default().to_string_lossy()
        )),
        Ok(m) if !m.is_file() => Err(tr!(
            "{} is not a file",
            path.file_name().unwrap_or_default().to_string_lossy()
        )),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

/// Every sidecar of `frame` that is there: its `.gcd` in both places
/// (a folder whose setting was flipped can hold both), with what saves
/// put aside beside each ([`greycard_edit::asides_among`], of `folders`'
/// names), and its XMPs.
pub fn sidecars_of(frame: &Path, folders: &mut Folders) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = [Placement::Beside, Placement::Folder]
        .into_iter()
        .map(|p| Sidecar::path_in(frame, p))
        .flat_map(|gcd| {
            let names = gcd.parent().map_or(&[][..], |dir| folders.names(dir));
            let asides = greycard_edit::asides_among(&gcd, names);
            std::iter::once(gcd).chain(asides)
        })
        .chain(greycard_edit_io::xmp::paths_of(frame))
        .filter(|p| std::fs::symlink_metadata(p).is_ok())
        .collect();
    out.dedup();
    out
}

/// What deleting `frames` would touch, each checked against `allowed`
/// (as [`allowed`] makes it). A frame that is refused, or any of
/// whose sidecars or companions is, stays whole: its raw never goes
/// without its sidecars or its JPEG, or the other way round. A frame
/// already gone is planned with whatever sidecars it left behind.
/// Unless `apart`, each raw takes the camera's JPEGs beside it as its
/// folder holds them now, but for a JPEG `listed` (the window's files),
/// which is a frame of its own there.
pub fn plan(frames: &[PathBuf], listed: &[PathBuf], allowed: &[PathBuf], apart: bool) -> Plan {
    plan_with(frames, companions_of(frames, listed, apart), allowed)
}

/// [`plan`] with each raw's companions as an earlier [`companions_of`]
/// found them: the sheet's, at its confirm, so the folders' JPEGs are
/// not asked again on the window's thread whether they are ours. The
/// sidecars are looked for again, as saves may have written them since.
pub fn plan_with(
    frames: &[PathBuf],
    mut pairs: HashMap<PathBuf, Vec<PathBuf>>,
    allowed: &[PathBuf],
) -> Plan {
    let mut plan = Plan::default();
    let mut folders = Folders::default();
    for frame in frames {
        if let Err(why) = deletable(frame, allowed) {
            plan.refused.push((frame.clone(), why));
            continue;
        }
        let companions = pairs.remove(frame).unwrap_or_default();
        let mut sidecars = sidecars_of(frame, &mut folders);
        for c in &companions {
            sidecars.extend(sidecars_of(c, &mut folders));
        }
        if !companions.is_empty()
            && let Some(shared) = shared_xmp(frame, &companions, &mut folders)
            && !sidecars.contains(&shared)
        {
            sidecars.push(shared);
        }
        let refused = companions
            .iter()
            .chain(&sidecars)
            .find_map(|s| deletable(s, allowed).err());
        if let Some(why) = refused {
            plan.refused.push((frame.clone(), why));
            continue;
        }
        plan.frames.push(Doomed {
            frame: frame.clone(),
            companions,
            sidecars,
        });
    }
    plan
}

/// The camera's JPEGs beside each of `raws` that go where it goes, as
/// their folders hold them now, each folder read once: none when the
/// JPEGs are listed `apart`, none that `listed` names, which is a
/// frame of its own, and never an export of ours named as the camera's
/// JPEG is (`greycard_library::pairs::companions_carried`).
pub fn companions_of(
    raws: &[PathBuf],
    listed: &[PathBuf],
    apart: bool,
) -> HashMap<PathBuf, Vec<PathBuf>> {
    companions_known(raws, listed, apart, None)
}

/// A companion's size and time as the sheet found it; none for one that
/// would not stat.
pub type Stamp = Option<(u64, Option<std::time::SystemTime>)>;

/// The size and time of the file at `path` now.
fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

/// Each raw's companions ([`companions_known`]) with their size and time
/// now, for the confirm to tell which changed since ([`still_companions`]).
pub fn stamped(
    companions: HashMap<PathBuf, Vec<PathBuf>>,
) -> HashMap<PathBuf, Vec<(PathBuf, Stamp)>> {
    companions
        .into_iter()
        .map(|(raw, with)| {
            let with = with
                .into_iter()
                .map(|c| {
                    let s = stamp(&c);
                    (c, s)
                })
                .collect();
            (raw, with)
        })
        .collect()
}

/// The companions the sheet found ([`stamped`]) as the confirm takes
/// them: none listed as a frame of its own since (in `listed`), and each
/// whose size or time changed since asked again
/// ([`greycard_library::pairs::stays`]), so a JPEG written over with
/// an export of ours while the sheet was open stays.
pub fn still_companions(
    found: HashMap<PathBuf, Vec<(PathBuf, Stamp)>>,
    listed: &[PathBuf],
) -> HashMap<PathBuf, Vec<PathBuf>> {
    let listed: HashSet<&PathBuf> = listed.iter().collect();
    found
        .into_iter()
        .map(|(raw, with)| {
            let with: Vec<PathBuf> = with
                .into_iter()
                .filter(|(c, _)| !listed.contains(c))
                .filter(|(c, then)| stamp(c) == *then || !greycard_library::pairs::stays(&raw, c))
                .map(|(c, _)| c)
                .collect();
            (raw, with)
        })
        .filter(|(_, with)| !with.is_empty())
        .collect()
}

/// What `lib`, the library's index, last knew of the folders `frames`
/// are in ([`greycard_library::Library::marks_in`]), for
/// [`companions_known`]; none with no library, or one that will not
/// answer (said in the log).
pub fn marks_of(
    lib: Option<&greycard_library::Library>,
    frames: &[PathBuf],
) -> Option<HashMap<PathBuf, greycard_library::Mark>> {
    let lib = lib?;
    let folders: Vec<PathBuf> = frames
        .iter()
        .filter_map(|f| f.parent())
        .collect::<HashSet<&Path>>()
        .into_iter()
        .map(greycard_library::key_folder)
        .collect();
    lib.marks_in(&folders)
        .map_err(|e| tracing::warn!("library: {e}"))
        .ok()
}

/// [`companions_of`] with what the index last knew of the raws' folders
/// (`marks`, [`greycard_library::Library::marks_in`]): a JPEG and a raw
/// it knows as they are now are told apart from its rows, with no head
/// or sidecar read (`greycard_library::pairs::companions_carried_known`).
pub fn companions_known(
    raws: &[PathBuf],
    listed: &[PathBuf],
    apart: bool,
    marks: Option<&HashMap<PathBuf, greycard_library::Mark>>,
) -> HashMap<PathBuf, Vec<PathBuf>> {
    if apart {
        return HashMap::new();
    }
    let listed: HashSet<&PathBuf> = listed.iter().collect();
    match marks {
        Some(marks) => greycard_library::pairs::companions_carried_known(raws, marks),
        None => greycard_library::pairs::companions_carried(raws),
    }
    .into_iter()
    .map(|(raw, with)| {
        let with: Vec<PathBuf> = with.into_iter().filter(|c| !listed.contains(c)).collect();
        (raw, with)
    })
    .filter(|(_, with)| !with.is_empty())
    .collect()
}

/// The names in each folder asked about, each folder read once.
#[derive(Default)]
pub struct Folders(HashMap<PathBuf, Vec<std::ffi::OsString>>);

impl Folders {
    pub(crate) fn names(&mut self, dir: &Path) -> &[std::ffi::OsString] {
        self.0.entry(dir.to_path_buf()).or_insert_with(|| {
            let read = if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            };
            std::fs::read_dir(read)
                .map(|entries| entries.flatten().map(|e| e.file_name()).collect())
                .unwrap_or_default()
        })
    }
}

/// The short XMP (`IMG.xmp`) a raw and its JPEGs share, when it is
/// there, the raw owns its stem's short names among what is in the
/// folder (`greycard_core::decode::owns_short_names`: alone, or an
/// `.ORF` there beside its `.ORI`), and no other picture of its stem
/// ([`greycard_edit_io::xmp::shares_short_xmp_with_raw`]: an export of
/// ours is none) is there but raws it
/// owns them over: the pair's, which goes where the
/// pair goes, though it is neither file's alone
/// ([`greycard_edit_io::xmp::paths_of`]).
pub fn shared_xmp(raw: &Path, companions: &[PathBuf], folders: &mut Folders) -> Option<PathBuf> {
    let short = greycard_edit_io::xmp::short_path(raw);
    std::fs::symlink_metadata(&short).ok()?;
    let (dir, stem) = (
        raw.parent()?,
        raw.file_stem()?.to_string_lossy().to_lowercase(),
    );
    let names = folders.names(dir);
    if !greycard_core::decode::owns_short_names(raw, names.iter().map(Path::new)) {
        return None;
    }
    let others = names.iter().any(|name| {
        let p = raw.with_file_name(name);
        let same = p
            .file_stem()
            .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem);
        same && p != raw
            && !companions.contains(&p)
            && !greycard_core::decode::is_raw_path(&p)
            && greycard_edit_io::xmp::shares_short_xmp_with_raw(raw, &p)
    });
    (!others).then_some(short)
}

/// The most that goes to the trash in one call; one frame always does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Batch {
    pub frames: usize,
    /// Of paths, each with [`PATH_OVERHEAD`].
    pub bytes: usize,
}

/// The bound for the Finder. A call is one `osascript`, which waits for
/// it: a call a frame made twenty frames take minutes. The Finder is
/// given two minutes to answer an Apple event, so a call is not let
/// grow without end either. The whole list is one argument of the
/// `osascript`, and macOS allows 1 MiB of arguments and environment
/// together; escaping can at worst triple a path, which still leaves
/// most of it.
pub const FINDER: Batch = Batch {
    frames: 32,
    bytes: 64 * 1024,
};

/// A call a frame, where a call costs next to nothing: a refusal then
/// stops before any other frame is asked for.
pub const ONE_FRAME: Batch = Batch {
    frames: 1,
    bytes: usize::MAX,
};

/// This platform's.
pub const BATCH: Batch = if cfg!(target_os = "macos") {
    FINDER
} else {
    ONE_FRAME
};

/// What the script puts around each path: `POSIX file "", `.
const PATH_OVERHEAD: usize = 16;

/// A frame checked at the moment it goes, and what of it is there.
struct Ready {
    frame: PathBuf,
    /// Whether the frame itself is; its sidecars go without it too.
    there: bool,
    companions: Vec<PathBuf>,
    sidecars: Vec<PathBuf>,
}

impl Ready {
    /// Each of `d`'s files checked again, or why the frame is refused.
    fn check(d: &Doomed, allowed: &[PathBuf]) -> Result<Self, String> {
        let present = |paths: &[PathBuf]| -> Result<Vec<PathBuf>, String> {
            let (mut out, mut refused) = (Vec::new(), None);
            for p in paths {
                match deletable(p, allowed) {
                    Ok(true) => out.push(p.clone()),
                    Ok(false) => {}
                    Err(why) => refused = Some(why),
                }
            }
            refused.map_or(Ok(out), Err)
        };
        Ok(Self {
            there: deletable(&d.frame, allowed)?,
            sidecars: present(&d.sidecars)?,
            companions: present(&d.companions)?,
            frame: d.frame.clone(),
        })
    }

    /// Its files that are there, the frame first.
    fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.there
            .then_some(&self.frame)
            .into_iter()
            .chain(&self.companions)
            .chain(&self.sidecars)
    }

    /// Count it as deleted whole.
    fn went(self, done: &mut Deleted) {
        done.sidecars += self.sidecars.len();
        done.companions.extend(self.companions);
        done.vanished += usize::from(!self.there);
        done.frames.push(self.frame);
    }

    /// Count what of it the disk says went, when the trash stopped: a
    /// frame whose raw went is gone though a sidecar stayed. Its files
    /// still there are given back, and how many sidecars went.
    fn went_in_part(self, done: &mut Deleted) -> (Vec<PathBuf>, usize) {
        let left: Vec<PathBuf> = self
            .companions
            .iter()
            .chain(&self.sidecars)
            .filter(|p| still(p))
            .cloned()
            .collect();
        let sidecars_gone = self.sidecars.iter().filter(|s| !still(s)).count();
        if !still(&self.frame) {
            done.sidecars += sidecars_gone;
            done.companions
                .extend(self.companions.into_iter().filter(|c| !still(c)));
            done.vanished += usize::from(!self.there);
            done.frames.push(self.frame);
        }
        (left, sidecars_gone)
    }

    /// The trash refused it, `why`: what went is counted, and the
    /// refusal said from what is on disk.
    fn refused(self, why: String, done: &mut Deleted) {
        let (frame, was_gone) = (self.frame.clone(), !self.there);
        let frame_gone = !still(&frame);
        let (left, sidecars_gone) = self.went_in_part(done);
        done.trash_refused = Some(Refusal {
            frame,
            why,
            frame_gone,
            was_gone,
            left,
            sidecars_gone,
        });
    }
}

/// Whether anything is at `p`, a link itself included, or may be: a file
/// is known gone only where its folder is still there without it. A
/// drive pulled out or a share dropped while the trash had a batch
/// would else have every frame of it counted deleted.
fn still(p: &Path) -> bool {
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let folder = p.parent().filter(|d| !d.as_os_str().is_empty());
            !folder.unwrap_or(Path::new(".")).is_dir()
        }
        _ => true,
    }
}

/// Delete what `plan` names, `how`. `trash` is the system trash for
/// [`How::Trash`] (the window's `panel::delete::system_trash`, or a
/// stand-in under test) and is never called for [`How::Permanent`].
///
/// Each frame is checked again just before it goes: one gone since
/// the sheet counts as gone and its sidecars still go; one that has
/// become a link, or whose folder has, is refused. The trash takes the
/// files of up to [`BATCH`]'s frames in one call, each frame's
/// together and the frame first; what a call that failed left is read
/// back from the disk and tried a frame at a time, so what is said is
/// what a call a frame would have said. A frame whose raw went is
/// counted gone even when a sidecar stayed. The first frame refused
/// stops the delete, the frames after it untried, and the permanent
/// path is never taken in its place.
pub fn delete(
    plan: &Plan,
    how: How,
    allowed: &[PathBuf],
    trash: impl Fn(&[PathBuf]) -> Result<(), String>,
) -> Deleted {
    delete_in(plan, how, allowed, BATCH, trash)
}

/// [`delete`] with the most a call may take given, so the batches are
/// tested on every platform.
fn delete_in(
    plan: &Plan,
    how: How,
    allowed: &[PathBuf],
    most: Batch,
    trash: impl Fn(&[PathBuf]) -> Result<(), String>,
) -> Deleted {
    let mut done = Deleted::default();
    match how {
        How::Trash => {
            let mut rest = &plan.frames[..];
            while !rest.is_empty() && done.trash_refused.is_none() {
                let batch = next_batch(rest, allowed, most);
                let (now, after) = rest.split_at(batch.len());
                trash_batch(now, batch, allowed, &trash, &mut done);
                rest = after;
            }
            done.untried += rest.len();
        }
        How::Permanent => {
            for d in &plan.frames {
                match Ready::check(d, allowed) {
                    Ok(ready) => remove(ready, &mut done),
                    Err(why) => done.failed.push((d.frame.clone(), why)),
                }
            }
        }
    }
    done
}

/// The first of `frames` that go to the trash in one call, each checked:
/// as many as `most` lets, and always one. A frame naming a file the
/// batch already has waits for the next, where it is found gone.
fn next_batch(frames: &[Doomed], allowed: &[PathBuf], most: Batch) -> Vec<Result<Ready, String>> {
    let mut batch = Vec::new();
    let mut held: HashSet<PathBuf> = HashSet::new();
    let mut bytes = 0;
    for d in frames.iter().take(most.frames) {
        let checked = Ready::check(d, allowed);
        if let Ok(ready) = &checked {
            bytes += ready
                .files()
                .map(|p| p.as_os_str().len() + PATH_OVERHEAD)
                .sum::<usize>();
            if !held.is_empty() && (bytes > most.bytes || ready.files().any(|p| held.contains(p))) {
                break;
            }
            held.extend(ready.files().cloned());
        }
        batch.push(checked);
    }
    batch
}

/// Put `batch`, the frames `doomed` as checked, in the trash: in one
/// call, then a call a frame for those the disk says it left. A frame
/// it took part of before it failed is the one it refused.
fn trash_batch(
    doomed: &[Doomed],
    batch: Vec<Result<Ready, String>>,
    allowed: &[PathBuf],
    trash: &impl Fn(&[PathBuf]) -> Result<(), String>,
    done: &mut Deleted,
) {
    let files: Vec<PathBuf> = batch
        .iter()
        .flatten()
        .flat_map(Ready::files)
        .cloned()
        .collect();
    let failed = if files.is_empty() {
        None
    } else {
        trash(&files).err()
    };
    let asked: Vec<usize> = (0..batch.len())
        .filter(|&n| batch[n].as_ref().is_ok_and(|r| r.files().next().is_some()))
        .collect();
    // A frame alone in its call: the call's answer is the frame's.
    let alone = asked.len() == 1;
    if let Some(why) = &failed
        && !alone
    {
        tracing::warn!(
            "the trash failed on {} frames in one call: {why}",
            asked.len()
        );
    }
    // Failed, with no frame left to ask it again about: it stopped at
    // the last.
    let stopped_at = asked
        .last()
        .copied()
        .filter(|_| alone || !files.iter().any(|p| still(p)));
    for (n, (d, checked)) in doomed.iter().zip(batch).enumerate() {
        if done.trash_refused.is_some() {
            after_refusal(checked, failed.as_deref(), done);
            continue;
        }
        let ready = match checked {
            Ok(ready) => ready,
            Err(why) => {
                done.failed.push((d.frame.clone(), why));
                continue;
            }
        };
        let all = ready.files().count();
        let left = ready.files().filter(|p| still(p)).count();
        match &failed {
            Some(why) if stopped_at == Some(n) || (0 < left && left < all) => {
                ready.refused(why.clone(), done);
            }
            _ if alone || left == 0 => ready.went(done),
            _ => {
                // Checked again, as it goes now and not with the batch.
                let again: Vec<PathBuf> = match Ready::check(d, allowed) {
                    Ok(now) => now.files().cloned().collect(),
                    Err(why) => {
                        done.failed.push((d.frame.clone(), why));
                        continue;
                    }
                };
                let answer = if again.is_empty() {
                    Ok(())
                } else {
                    trash(&again)
                };
                match answer {
                    Ok(()) => ready.went(done),
                    Err(why) => ready.refused(why, done),
                }
            }
        }
    }
}

/// A frame of a batch after the one refused: not tried on its own, but
/// the call may have taken it, or part of it, all the same. `failed` is
/// the call's error, said of a JPEG it left when it took the raw.
fn after_refusal(checked: Result<Ready, String>, failed: Option<&str>, done: &mut Deleted) {
    let Ok(ready) = checked else {
        done.untried += 1;
        return;
    };
    if ready.files().all(|p| still(p)) {
        done.untried += 1;
        return;
    }
    let frame = ready.frame.clone();
    if still(&frame) {
        done.untried += 1;
    } else if let Some(why) = failed {
        let left = ready.companions.iter().filter(|c| still(c));
        done.companions_left
            .extend(left.map(|c| (c.clone(), why.to_string())));
    }
    let (left, _) = ready.went_in_part(done);
    if !left.is_empty() {
        tracing::warn!("{}: the trash left {left:?} of it", frame.display());
    }
}

/// Remove a frame and what goes with it for good. A sidecar or a JPEG
/// that will not go stays, said; the frame itself that will not go
/// keeps them all.
fn remove(ready: Ready, done: &mut Deleted) {
    if ready.there
        && let Err(e) = std::fs::remove_file(&ready.frame)
    {
        done.failed.push((ready.frame, e.to_string()));
        return;
    }
    for c in ready.companions {
        match std::fs::remove_file(&c) {
            Ok(()) => done.companions.push(c),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("{}: not deleted with its raw: {e}", c.display());
                done.companions_left.push((c, e.to_string()));
            }
        }
    }
    for s in &ready.sidecars {
        match std::fs::remove_file(s) {
            Ok(()) => done.sidecars += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("{}: not deleted: {e}", s.display()),
        }
    }
    done.vanished += usize::from(!ready.there);
    done.frames.push(ready.frame);
}

/// The camera's JPEGs that go with the frames, as a list's middle
/// item: ", 2 camera JPEGs"; empty for none.
pub fn companion_words(n: usize) -> String {
    if n == 0 {
        String::new()
    } else {
        tr!(", {n} camera JPEG" | ", {n} camera JPEGs" % n)
    }
}

fn name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// What a delete did, said as the status line says it: what went and
/// how, then what the trash refused, worded from what is on disk
/// after, then what was left and why. `refused` are the frames the
/// confirm's own check left alone.
pub fn summary(done: &Deleted, how: How, refused: &[(PathBuf, String)]) -> String {
    let mut out = if done.frames.is_empty() {
        tr!("nothing was deleted")
    } else {
        tr!(
            "{how} {frames}{companions} and {sidecars}{gone}",
            how = match how {
                How::Trash => tr!("moved to the trash:"),
                How::Permanent => tr!("deleted permanently:"),
            },
            frames = tr!("{n} frame" | "{n} frames" % done.frames.len()),
            companions = companion_words(done.companions.len()),
            sidecars = tr!("{n} sidecar" | "{n} sidecars" % done.sidecars),
            gone = if done.vanished > 0 {
                tr!(" ({} gone already)", done.vanished)
            } else {
                String::new()
            }
        )
    };
    if let Some(r) = &done.trash_refused {
        // Each sidecar left, and where: under the hidden folder, or in
        // the frame's own.
        let hidden = std::ffi::OsStr::new(SIDECAR_FOLDER);
        let left: Vec<String> = r
            .left
            .iter()
            .map(|p| {
                let place = if p.parent().and_then(Path::file_name) == Some(hidden) {
                    tr!("left in {folder}", folder = SIDECAR_FOLDER)
                } else {
                    tr!("left in the folder")
                };
                format!("{} ({place})", name(p))
            })
            .collect();
        let what = if r.frame_gone && left.is_empty() {
            tr!("the trash stopped at {}: {}", name(&r.frame), r.why)
        } else if r.was_gone {
            tr!(
                "{} was gone already, and the trash refused {}: {}",
                name(&r.frame),
                left.join(", "),
                r.why
            )
        } else if r.frame_gone {
            tr!(
                "the trash took {} but refused {}: {}",
                name(&r.frame),
                left.join(", "),
                r.why
            )
        } else if r.sidecars_gone > 0 {
            tr!(
                "the trash refused {} ({}) after taking {} of it",
                name(&r.frame),
                r.why,
                tr!("{n} sidecar" | "{n} sidecars" % r.sidecars_gone)
            )
        } else {
            tr!("the trash refused {} ({})", name(&r.frame), r.why)
        };
        out.push_str(&format!("; {what}"));
        let stayed = usize::from(!r.frame_gone) + done.untried;
        if stayed > 0 {
            out.push_str(&tr!(
                "; {n} frame still where it was: ask again to delete permanently"
                    | "; {n} frames still where they were: ask again to delete permanently"
                        % stayed
            ));
        }
    }
    let not: Vec<&(PathBuf, String)> = refused.iter().chain(&done.failed).collect();
    if let Some((frame, why)) = not.first() {
        out.push_str(&tr!(
            "; {n} frame not deleted ({name}: {why}{each})"
                | "; {n} frames not deleted ({name}: {why}{each})" % not.len(),
            name = name(frame),
            why = why,
            each = if not.len() > 1 {
                tr!("; see the log for each")
            } else {
                String::new()
            }
        ));
    }
    if let Some((jpeg, why)) = done.companions_left.first() {
        out.push_str(&tr!(
            "; {n} camera JPEG left where it was when its raw went ({name}: {why})"
                | "; {n} camera JPEGs left where they were when their raws went ({name}: {why})"
                    % done.companions_left.len(),
            name = name(jpeg),
            why = why
        ));
    }
    out
}

/// Take away a folder a delete emptied: its hidden sidecar folder,
/// then the folder itself, each only when there is nothing left in
/// it. For the rejects folder, which the move of the rejects made.
pub fn remove_if_empty(dir: &Path) {
    // Fails, as it is meant to, on a folder with anything in it, and
    // never follows a link: a link is not a directory to remove_dir.
    let _ = std::fs::remove_dir(dir.join(SIDECAR_FOLDER));
    let _ = std::fs::remove_dir(dir);
}

/// What the tests of a delete, a move, and a move to the rejects share
/// for telling exports of ours from the camera's JPEGs: shoots built in
/// code, their times put back past [`greycard_library::pairs::SETTLING`],
/// the index's rows of them, and the reads counted.
#[cfg(test)]
pub(crate) mod known {
    use super::*;
    use greycard_core::testing::exports;

    /// A day ago: long settled.
    pub(crate) fn yesterday() -> std::time::SystemTime {
        std::time::SystemTime::now() - std::time::Duration::from_secs(86_400)
    }

    /// Give `path` the time `at`.
    pub(crate) fn set_time(path: &Path, at: std::time::SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|f| f.set_modified(at))
            .unwrap();
    }

    /// Give every file under `dir`, its hidden folder's too, the time
    /// `at`.
    pub(crate) fn set_times(dir: &Path, at: std::time::SystemTime) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                set_times(&e.path(), at);
            } else {
                set_time(&e.path(), at);
            }
        }
    }

    /// Every file under `dir`, by its path below it, sorted.
    pub(crate) fn names_under(dir: &Path) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if e.file_type().unwrap().is_dir() {
                    walk(root, &p, out);
                } else {
                    let below = p.strip_prefix(root).unwrap();
                    out.push(below.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    /// `raw`'s `.gcd`, wherever it is.
    pub(crate) fn gcd(raw: &Path) -> PathBuf {
        [Placement::Beside, Placement::Folder]
            .into_iter()
            .map(|p| Sidecar::path_in(raw, p))
            .find(|p| p.exists())
            .expect("a sidecar")
    }

    /// `n` of the camera's pairs in `dir`, each raw with a sidecar, a
    /// day old: the raws and the JPEGs.
    pub(crate) fn camera_pairs(dir: &Path, n: usize) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let camera = exports::plain_jpeg();
        let (mut raws, mut jpegs) = (Vec::new(), Vec::new());
        for i in 0..n {
            let raw = dir.join(format!("P{i:04}.CR3"));
            std::fs::write(&raw, b"x").unwrap();
            Sidecar::default().save(&raw).unwrap();
            let jpeg = dir.join(format!("P{i:04}.JPG"));
            std::fs::write(&jpeg, &camera).unwrap();
            raws.push(raw);
            jpegs.push(jpeg);
        }
        set_times(dir, yesterday());
        (raws, jpegs)
    }

    /// The bytes of an export with no packet of ours, as under Metadata
    /// None, recorded in `raw`'s sidecar as written to `out`; the
    /// sidecar saved.
    pub(crate) fn recorded_export(raw: &Path, out: &Path, tag: &[u8]) -> Vec<u8> {
        let mut bytes = exports::plain_jpeg();
        bytes.extend(tag);
        let mut sidecar = Sidecar::load_as_file(raw)
            .ok()
            .flatten()
            .unwrap_or_default();
        let edit = sidecar.current().clone();
        assert!(sidecar.record_export(
            &edit,
            greycard_edit::Exported {
                file: out.to_string_lossy().into_owned(),
                preset: None,
                at: 1,
                fingerprint: None,
                bytes: Some(bytes.len() as u64),
                hash: Some(blake3::hash(&bytes).to_hex().to_string()),
            }
        ));
        sidecar.save(raw).unwrap();
        bytes
    }

    /// A shoot copied with its exports by a copy that keeps no times:
    /// `P.jpg` an export of ours by its packet, `Q.JPG` the camera's,
    /// `R.jpg` an export with no packet that `R.CR3`'s sidecar records,
    /// every file of one time a day ago. The raws.
    pub(crate) fn copied_shoot(dir: &Path) -> [PathBuf; 3] {
        for name in ["P.CR3", "Q.CR3", "R.CR3"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join("P.jpg"), exports::marked_jpeg("P.CR3")).unwrap();
        std::fs::write(dir.join("Q.JPG"), exports::plain_jpeg()).unwrap();
        let out = dir.join("R.jpg");
        let bytes = recorded_export(&dir.join("R.CR3"), &out, b"R");
        std::fs::write(&out, &bytes).unwrap();
        set_times(dir, yesterday());
        ["P.CR3", "Q.CR3", "R.CR3"].map(|n| dir.join(n))
    }

    /// A shoot with a retouched export: `P.jpg`, recorded by `P.CR3`'s
    /// sidecar as an export there and written over since by a program
    /// that drops our mark; `Q.JPG`, the camera's, its raw exported into
    /// another folder under the same name; and `R.JPG`, the camera's,
    /// its raw with no sidecar. The raws.
    pub(crate) fn retouched_shoot(dir: &Path) -> [PathBuf; 3] {
        let raws = ["P.CR3", "Q.CR3", "R.CR3"].map(|n| dir.join(n));
        for raw in &raws {
            std::fs::write(raw, b"x").unwrap();
        }
        recorded_export(&raws[0], &dir.join("P.jpg"), b"P");
        recorded_export(&raws[1], &dir.join("web").join("Q.jpg"), b"Q");
        for name in ["P.jpg", "Q.JPG", "R.JPG"] {
            std::fs::write(dir.join(name), exports::plain_jpeg()).unwrap();
        }
        set_times(dir, yesterday());
        raws
    }

    /// A library at `db` with `dirs` indexed, and its rows of them.
    pub(crate) fn indexed(
        db: &Path,
        dirs: &[&Path],
    ) -> (
        greycard_library::Library,
        HashMap<PathBuf, greycard_library::Mark>,
    ) {
        let mut lib = greycard_library::Library::open(db).unwrap();
        for dir in dirs {
            lib.index_folder(dir, &mut |_| {}).unwrap();
        }
        let folders: Vec<PathBuf> = dirs
            .iter()
            .map(|d| greycard_library::key_folder(d))
            .collect();
        let marks = lib.marks_in(&folders).unwrap();
        (lib, marks)
    }

    /// Issue 469: an export of ours alone in `dir` as a library from
    /// before schema 37 has its row (its words read, its mark never
    /// looked for), and then a raw of its stem come beside it with no
    /// pass since. The library, its rows of `dir`, the raw, and the
    /// export.
    pub(crate) fn export_from_before_the_step(
        db: &Path,
        dir: &Path,
    ) -> (
        greycard_library::Library,
        HashMap<PathBuf, greycard_library::Mark>,
        PathBuf,
        PathBuf,
    ) {
        let (raw, export) = (dir.join("IMG_1.CR3"), dir.join("IMG_1.jpg"));
        std::fs::write(&export, exports::marked_jpeg("IMG_1.CR3")).unwrap();
        set_times(dir, yesterday());
        drop(indexed(db, &[dir]));
        rusqlite::Connection::open(db)
            .unwrap()
            .execute_batch("UPDATE files SET made_from = NULL")
            .unwrap();
        std::fs::write(&raw, b"x").unwrap();
        set_time(&raw, yesterday());
        let (lib, marks) = {
            let lib = greycard_library::Library::open(db).unwrap();
            let marks = lib.marks_in(&[greycard_library::key_folder(dir)]).unwrap();
            (lib, marks)
        };
        (lib, marks, raw, export)
    }

    /// A raw whose `.gcd` will not parse (`broken`) or that a newer
    /// build wrote speaking of exports, beside a JPEG with no packet (an
    /// export under Metadata None the sidecar may record), all a day old
    /// and indexed. The library, its rows of `dir`, the raw, and the JPEG.
    pub(crate) fn unsure_sidecar(
        db: &Path,
        dir: &Path,
        broken: bool,
    ) -> (
        greycard_library::Library,
        HashMap<PathBuf, greycard_library::Mark>,
        PathBuf,
        PathBuf,
    ) {
        let (raw, jpeg) = (dir.join("IMG_1.CR3"), dir.join("IMG_1.JPG"));
        std::fs::write(&raw, b"x").unwrap();
        std::fs::write(&jpeg, exports::plain_jpeg()).unwrap();
        Sidecar::default().save(&raw).unwrap();
        let body = if broken {
            "{ not a sidecar".to_string()
        } else {
            r#"{"floors":{"read":1,"write":999999},"exports_elsewhere":[{"file":"IMG_1.JPG"}]}"#
                .to_string()
        };
        std::fs::write(gcd(&raw), body).unwrap();
        set_times(dir, yesterday());
        let (lib, marks) = indexed(db, &[dir]);
        (lib, marks, raw, jpeg)
    }

    /// The raws under `dir` whose sidecars were asked for an export
    /// record, each time one was.
    pub(crate) fn sidecars_read(dir: &Path) -> usize {
        greycard_edit_io::ours::RECORD_READS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|p| p.starts_with(dir))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::known::*;
    use super::*;
    use greycard_edit::meta::Flag;

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-delete-{what}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Every file under `dir`, by its path below it, sorted.
    fn all(dir: &Path) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if e.file_type().unwrap().is_dir() {
                    walk(root, &p, out);
                } else {
                    out.push(p.strip_prefix(root).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    /// A shoot of five: A with a `.gcd` beside and an XMP of each name,
    /// B with its `.gcd` under the hidden folder, C with nothing, D a
    /// JPEG beside a raw of the same stem sharing an XMP, and a note
    /// that is no one's.
    fn shoot(dir: &Path) -> Vec<PathBuf> {
        let names = ["A.CR3", "B.CR3", "C.CR3", "D.CR3", "D.JPG"];
        let files: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
        for f in &files {
            std::fs::write(f, b"raw").unwrap();
        }
        let mut s = Sidecar::default();
        s.meta.flag = Flag::Reject;
        s.save(&files[0]).unwrap();
        greycard_edit_io::xmp::save(&files[0], &s.meta, None).unwrap();
        std::fs::write(
            greycard_edit_io::xmp::long_path(&files[0]),
            greycard_edit_io::xmp::fresh(&s.meta, None),
        )
        .unwrap();
        s.save_unchecked(&files[1], Placement::Folder).unwrap();
        std::fs::write(dir.join("D.xmp"), b"shared").unwrap();
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
        files
    }

    fn never(_: &[PathBuf]) -> Result<(), String> {
        panic!("the trash is not for a permanent delete");
    }

    #[test]
    fn the_sheet_offers_the_trash_where_there_is_one_and_never_both_unasked() {
        // A platform with a trash: the trash alone.
        assert_eq!(
            offer(true, false),
            Offer {
                trash: true,
                permanent: false
            }
        );
        // The trash refused this folder before: both, the trash still
        // the default and the permanent one a choice.
        assert_eq!(
            offer(true, true),
            Offer {
                trash: true,
                permanent: true
            }
        );
        // No trash at all: the permanent one alone.
        for refused in [false, true] {
            assert_eq!(
                offer(false, refused),
                Offer {
                    trash: false,
                    permanent: true
                }
            );
        }
        // Every platform this is built for has one.
        const { assert!(TRASH_SUPPORTED) };
    }

    #[test]
    fn a_permanent_delete_takes_the_frames_and_their_sidecars_and_nothing_else() {
        let dir = scratch("selection");
        let files = shoot(&dir);
        let ok = allowed(std::slice::from_ref(&dir));
        // A, B and the JPEG of D.
        let chosen = [files[0].clone(), files[1].clone(), files[4].clone()];
        let p = plan(&chosen, &[], &ok, false);
        assert!(p.refused.is_empty(), "{:?}", p.refused);
        assert_eq!(p.frames.len(), 3);
        // A's .gcd and both XMPs, B's .gcd under the hidden folder;
        // D's XMP is the raw's and the JPEG's both, so neither's.
        assert_eq!(p.sidecars(), 4);
        let done = delete(&p, How::Permanent, &ok, never);
        assert_eq!(done.frames, chosen);
        assert_eq!(done.sidecars, 4);
        assert_eq!(done.vanished, 0);
        assert!(done.failed.is_empty() && done.trash_refused.is_none());
        assert_eq!(all(&dir), ["C.CR3", "D.CR3", "D.xmp", "notes.txt"]);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// What saves put aside beside a frame's `.gcd`, in either place
    /// (other writers' files kept, files that would not parse), goes to
    /// the trash with it; names of the shape that are another frame's,
    /// or none of ours, stay.
    #[test]
    fn what_saves_put_aside_goes_to_the_trash_with_the_frame() {
        let dir = scratch("asides");
        let bin = dir.join("bin");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(shoot_dir.join(greycard_edit::SIDECAR_FOLDER)).unwrap();
        let files = shoot(&shoot_dir);
        for name in [
            "A.CR3.gcd.other",
            "A.CR3.gcd.3.other",
            "A.CR3.gcd.bad",
            ".greycard/A.CR3.gcd.2.other",
            "A.CR3.gcd.1.other",
            "AA.CR3.gcd.other",
            "C.CR3.gcd.other",
        ] {
            std::fs::write(shoot_dir.join(name), b"x").unwrap();
        }
        let ok = allowed(std::slice::from_ref(&shoot_dir));
        let p = plan(&[files[0].clone()], &[], &ok, false);
        assert_eq!(
            p.sidecars(),
            3 + 4,
            "the .gcd, two XMPs, and four set aside"
        );
        let trashed = std::cell::RefCell::new(Vec::new());
        let done = delete(&p, How::Trash, &ok, |paths: &[PathBuf]| {
            for p in paths {
                let to = bin.join(trashed.borrow().len().to_string());
                greycard_core::testing::rename_retry(p, &to);
                trashed
                    .borrow_mut()
                    .push(p.strip_prefix(&shoot_dir).unwrap().to_path_buf());
            }
            Ok(())
        });
        assert_eq!(done.sidecars, 7);
        let mut trashed = trashed.into_inner();
        trashed.sort();
        let want: Vec<PathBuf> = [
            ".greycard/A.CR3.gcd.2.other",
            "A.CR3",
            "A.CR3.gcd",
            "A.CR3.gcd.3.other",
            "A.CR3.gcd.bad",
            "A.CR3.gcd.other",
            "A.CR3.xmp",
            "A.xmp",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(trashed, want);
        for stays in ["A.CR3.gcd.1.other", "AA.CR3.gcd.other", "C.CR3.gcd.other"] {
            assert!(shoot_dir.join(stays).exists(), "{stays}");
        }
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// A raw takes the camera's JPEG beside it, the JPEG's own sidecar
    /// and the short XMP the two share, said in the summary; apart, or
    /// with the JPEG chosen as a frame of its own, the raw goes alone.
    #[test]
    fn a_raw_takes_its_jpeg_and_their_shared_xmp_unless_apart() {
        let dir = scratch("pair");
        for name in [
            "P.CR3",
            "P.JPG",
            "P.xmp",
            "P.JPG.gcd",
            "Q.CR3",
            "Q.JPG",
            "R.CR3",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let ok = allowed(std::slice::from_ref(&dir));
        let p = plan(&[dir.join("P.CR3"), dir.join("R.CR3")], &[], &ok, false);
        assert!(p.refused.is_empty(), "{:?}", p.refused);
        assert_eq!(p.frames[0].companions, [dir.join("P.JPG")]);
        assert!(p.frames[1].companions.is_empty());
        assert_eq!(p.companions(), 1);
        assert_eq!(p.sidecars(), 2, "the JPEG's .gcd and the pair's XMP");
        let done = delete(&p, How::Permanent, &ok, never);
        assert_eq!(
            (done.frames.len(), done.companions.len(), done.sidecars),
            (2, 1, 2)
        );
        assert_eq!(all(&dir), ["Q.CR3", "Q.JPG"]);
        assert_eq!(
            summary(&done, How::Permanent, &[]),
            "deleted permanently: 2 frames, 1 camera JPEG and 2 sidecars"
        );
        // Half a pair, a JPEG that would not go with its raw, is said.
        let half = Deleted {
            companions_left: vec![(dir.join("P.JPG"), "denied".into())],
            ..done.clone()
        };
        assert!(
            summary(&half, How::Permanent, &[])
                .ends_with("; 1 camera JPEG left where it was when its raw went (P.JPG: denied)"),
            "{}",
            summary(&half, How::Permanent, &[])
        );
        // Apart, the raw is planned alone; and a JPEG chosen beside its
        // raw is a frame of its own, not the raw's.
        let p = plan(&[dir.join("Q.CR3")], &[], &ok, true);
        assert!(p.frames[0].companions.is_empty());
        let both = [dir.join("Q.CR3"), dir.join("Q.JPG")];
        let p = plan(&both, &both, &ok, false);
        assert_eq!(p.frames.len(), 2);
        assert_eq!(p.companions(), 0);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// Issue 469: an export of ours named as the camera's JPEG beside
    /// its raw is no companion. A delete of the raw leaves it, and takes
    /// the raw's short XMP, which the export makes no claim on; one with
    /// no packet that the raw's sidecar records is left too. The camera's
    /// JPEG beside another raw goes with it as ever.
    #[test]
    fn a_raw_leaves_an_export_of_ours_named_as_its_jpeg() {
        use greycard_core::testing::exports;
        let dir = scratch("export");
        for name in ["P.CR3", "P.xmp", "Q.CR3", "R.CR3"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        exports::write_later(&dir.join("P.jpg"), &exports::marked_jpeg("P.CR3"));
        std::fs::write(dir.join("Q.JPG"), exports::plain_jpeg()).unwrap();
        // R's exported with no packet, as under Metadata None, and on
        // record in its sidecar.
        let (r, out) = (dir.join("R.CR3"), dir.join("R.jpg"));
        let mut bytes = exports::plain_jpeg();
        bytes.extend(b"R");
        exports::write_later(&out, &bytes);
        let mut sidecar = Sidecar::default();
        let edit = sidecar.current().clone();
        assert!(sidecar.record_export(
            &edit,
            greycard_edit::Exported {
                file: out.to_string_lossy().into_owned(),
                preset: None,
                at: 1,
                fingerprint: None,
                bytes: Some(bytes.len() as u64),
                hash: Some(blake3::hash(&bytes).to_hex().to_string()),
            }
        ));
        sidecar.save(&r).unwrap();
        let ok = allowed(std::slice::from_ref(&dir));
        let chosen = [dir.join("P.CR3"), dir.join("Q.CR3"), r.clone()];
        let p = plan(&chosen, &[], &ok, false);
        assert!(p.refused.is_empty(), "{:?}", p.refused);
        assert!(p.frames[0].companions.is_empty());
        assert_eq!(p.frames[0].sidecars, [dir.join("P.xmp")]);
        assert_eq!(p.frames[1].companions, [dir.join("Q.JPG")]);
        assert!(p.frames[2].companions.is_empty());
        delete(&p, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.jpg", "R.jpg"]);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// What a delete of 2,000 of the camera's pairs, each raw with a
    /// sidecar, reads on the window's thread to tell the JPEGs from
    /// exports of ours. With the library's rows of the folder: no head
    /// and no sidecar, a stat of each JPEG and of each raw's `.gcd`
    /// only. Without them: each JPEG's head once, kept for the next
    /// plan, and each raw's sidecar, since a JPEG with no packet of ours
    /// may be an export under Metadata None that the sidecar records.
    #[test]
    fn a_plan_over_the_cameras_pairs_reads_each_head_once_and_none_the_index_knows() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        const PAIRS: usize = 2000;
        let root = scratch("camera-pairs");
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let (raws, jpegs) = camera_pairs(&dir, PAIRS);
        let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
        let ok = allowed(std::slice::from_ref(&dir));
        let heads = || jpegs.iter().map(|j| reads_of(j)).sum::<u64>();
        watch_reads_under(&dir, std::time::Duration::ZERO);
        let known = plan_with(
            &raws,
            companions_known(&raws, &[], false, Some(&marks)),
            &ok,
        );
        let by_index = (heads(), sidecars_read(&dir));
        let p = plan(&raws, &[], &ok, false);
        let first = (heads(), sidecars_read(&dir));
        let again = plan(&raws, &[], &ok, false);
        let second = (heads(), sidecars_read(&dir));
        unwatch_reads_under(&dir);
        assert_eq!(by_index, (0, 0), "the index's rows, nothing read");
        assert_eq!(first, (PAIRS as u64, PAIRS), "each head and sidecar once");
        assert_eq!(second, (PAIRS as u64, 2 * PAIRS), "the heads kept");
        assert_eq!(p.companions(), PAIRS);
        assert_eq!(known, p);
        assert_eq!(again, p);
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }

    /// Issue 469, a shoot copied with its exports by a copy that keeps
    /// no times: a raw and an export of ours of one time. A delete of
    /// the raw leaves the export, by its packet, and leaves one with no
    /// packet that the raw's sidecar records; the camera's JPEG of the
    /// same time goes with its raw. With the index's rows too, a JPEG
    /// written over since the index read it is read again.
    #[test]
    fn a_raw_copied_with_its_export_leaves_it_whatever_the_times() {
        use greycard_core::testing::exports;
        let root = scratch("copied");
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let chosen = copied_shoot(&dir);
        let ok = allowed(std::slice::from_ref(&dir));
        let check = |p: &Plan| {
            assert!(p.refused.is_empty(), "{:?}", p.refused);
            assert!(p.frames[0].companions.is_empty(), "the export stays");
            assert_eq!(p.frames[1].companions, [dir.join("Q.JPG")]);
            assert!(p.frames[2].companions.is_empty(), "the recorded one stays");
        };
        check(&plan(&chosen, &[], &ok, false));
        let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
        let known = |chosen: &[PathBuf]| {
            plan_with(
                chosen,
                companions_known(chosen, &[], false, Some(&marks)),
                &ok,
            )
        };
        check(&known(&chosen));
        // The camera's JPEG written over with an export since the pass:
        // its row is stale, so it is read, and stays.
        exports::write_later(&dir.join("Q.JPG"), &exports::marked_jpeg("Q.CR3"));
        assert!(known(&chosen).frames[1].companions.is_empty());
        let p = plan(&chosen, &[], &ok, false);
        delete(&p, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.jpg", "Q.JPG", "R.jpg"]);
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }

    /// An export retouched in a program that drops our mark is neither
    /// marked nor the bytes on record: a delete of its raw leaves it by
    /// the record's name and folder, with the index's rows and without.
    /// The camera's JPEG goes, its raw exported elsewhere or never.
    #[test]
    fn a_retouched_export_stays_when_its_raw_is_deleted() {
        for by_index in [false, true] {
            let root = scratch(if by_index {
                "retouched-known"
            } else {
                "retouched"
            });
            let dir = root.join("shoot");
            std::fs::create_dir_all(&dir).unwrap();
            let raws = retouched_shoot(&dir);
            let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
            let ok = allowed(std::slice::from_ref(&dir));
            let found = companions_known(&raws, &[], false, by_index.then_some(&marks));
            let p = plan_with(&raws, found, &ok);
            assert!(p.refused.is_empty(), "{:?}", p.refused);
            delete(&p, How::Permanent, &ok, never);
            assert_eq!(all(&dir), ["P.jpg"], "by index: {by_index}");
            drop(lib);
            greycard_render::testing::remove_dir_retry(&root);
        }
    }

    /// A `.dng` beside the camera's raw, exported and the export
    /// retouched: a delete of the camera's raw, which the JPEG pairs with
    /// by name, or of both raws, leaves it, with the index's rows and
    /// without, and when the export was written while the sheet was open.
    #[test]
    fn a_retouched_export_of_the_dng_stays_when_the_cameras_raw_is_deleted() {
        use greycard_core::testing::exports;
        for (by_index, both) in [(false, false), (false, true), (true, false), (true, true)] {
            let root = scratch("retouched-dng");
            let dir = root.join("shoot");
            std::fs::create_dir_all(&dir).unwrap();
            let raws = [dir.join("P.CR3"), dir.join("P.DNG")];
            for raw in &raws {
                std::fs::write(raw, b"x").unwrap();
            }
            let jpeg = dir.join("P.jpg");
            std::fs::write(&jpeg, exports::plain_jpeg()).unwrap();
            let before = stamped(companions_known(&raws, &[], false, None));
            assert_eq!(before[&raws[0]].len(), 1, "the camera's so far");
            recorded_export(&raws[1], &jpeg, b"P");
            let mut retouched = exports::plain_jpeg();
            retouched.extend(b"retouched");
            std::fs::write(&jpeg, &retouched).unwrap();
            assert!(still_companions(before, &[]).is_empty());
            set_times(&dir, yesterday());
            let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
            let ok = allowed(std::slice::from_ref(&dir));
            let chosen = if both { &raws[..] } else { &raws[..1] };
            let found = companions_known(chosen, &[], false, by_index.then_some(&marks));
            delete(&plan_with(chosen, found, &ok), How::Permanent, &ok, never);
            assert!(!raws[0].exists());
            assert!(jpeg.is_file(), "by index: {by_index}, both: {both}");
            drop(lib);
            greycard_render::testing::remove_dir_retry(&root);
        }
    }

    /// Issue 469: a raw whose `.gcd` will not parse, or a newer build
    /// wrote speaking of exports, keeps the JPEG beside it with the
    /// index's rows too: the row says the `.gcd` is not to be taken at
    /// its word, so the sidecar is asked, and fails safe.
    #[test]
    fn a_raw_whose_sidecar_will_not_read_leaves_its_jpeg() {
        for broken in [true, false] {
            let root = scratch(if broken { "broken-gcd" } else { "newer-gcd" });
            let dir = root.join("shoot");
            std::fs::create_dir_all(&dir).unwrap();
            let (lib, marks, raw, jpeg) =
                unsure_sidecar(&root.join("library.sqlite"), &dir, broken);
            let row = &marks[&greycard_library::key_folder(&dir).join("IMG_1.CR3")];
            assert!(row.sidecar_unsure && !row.exported, "{row:?}");
            let ok = allowed(std::slice::from_ref(&dir));
            let chosen = std::slice::from_ref(&raw);
            let p = plan_with(
                chosen,
                companions_known(chosen, &[], false, Some(&marks)),
                &ok,
            );
            assert!(p.frames[0].companions.is_empty(), "broken {broken}");
            delete(&p, How::Permanent, &ok, never);
            assert!(jpeg.is_file());
            drop(lib);
            greycard_render::testing::remove_dir_retry(&root);
        }
    }

    /// Issue 469: a JPEG the index cannot vouch for, whose head will not
    /// read, stays with the index's rows as without them.
    #[test]
    fn a_jpeg_whose_head_will_not_read_stays_with_the_index_too() {
        use greycard_core::testing::exports;
        let root = scratch("head-fails");
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let (raws, jpegs) = camera_pairs(&dir, 1);
        let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
        // Written over since the pass, and not to be read.
        let mut other = exports::plain_jpeg();
        other.extend(b"since");
        std::fs::write(&jpegs[0], &other).unwrap();
        set_time(&jpegs[0], yesterday());
        greycard_edit_io::ours::fail_reads_of(&jpegs[0]);
        let ok = allowed(std::slice::from_ref(&dir));
        let known = plan_with(
            &raws,
            companions_known(&raws, &[], false, Some(&marks)),
            &ok,
        );
        let blind = plan(&raws, &[], &ok, false);
        greycard_edit_io::ours::read_again(&jpegs[0]);
        assert!(known.frames[0].companions.is_empty());
        assert!(blind.frames[0].companions.is_empty());
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }

    /// Issue 469: a raw come beside an export of ours whose row is from
    /// before schema 37 (its mark never looked for) leaves the export:
    /// the row vouches for nothing, so the export is read.
    #[test]
    fn a_raw_come_beside_an_export_from_before_the_step_leaves_it() {
        let root = scratch("before-step");
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let (lib, marks, raw, export) =
            export_from_before_the_step(&root.join("library.sqlite"), &dir);
        let row = &marks[&greycard_library::key_folder(&dir).join("IMG_1.jpg")];
        assert!(!row.read && row.made_from.is_none());
        let ok = allowed(std::slice::from_ref(&dir));
        let chosen = std::slice::from_ref(&raw);
        let p = plan_with(
            chosen,
            companions_known(chosen, &[], false, Some(&marks)),
            &ok,
        );
        assert!(p.frames[0].companions.is_empty(), "{:?}", p.frames[0]);
        delete(&p, How::Permanent, &ok, never);
        assert!(export.is_file());
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }

    /// Issue 469: a camera's JPEG written over with an export of ours
    /// while the delete's sheet is open stays at the confirm; another
    /// companion, unchanged, goes as the sheet said.
    #[test]
    fn a_jpeg_written_over_while_the_sheet_is_open_is_asked_again() {
        use greycard_core::testing::exports;
        let dir = scratch("confirm");
        for n in ["P", "Q"] {
            std::fs::write(dir.join(format!("{n}.CR3")), b"x").unwrap();
            std::fs::write(dir.join(format!("{n}.JPG")), exports::plain_jpeg()).unwrap();
        }
        let raws = [dir.join("P.CR3"), dir.join("Q.CR3")];
        let found = stamped(companions_known(&raws, &[], false, None));
        assert_eq!(found.len(), 2);
        exports::write_later(&dir.join("P.JPG"), &exports::marked_jpeg("P.CR3"));
        let at_confirm = still_companions(found, &[]);
        assert!(!at_confirm.contains_key(&raws[0]), "{at_confirm:?}");
        assert_eq!(at_confirm[&raws[1]], [dir.join("Q.JPG")]);
        let ok = allowed(std::slice::from_ref(&dir));
        let p = plan_with(&raws, at_confirm, &ok);
        delete(&p, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.JPG"]);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// Issue 469: the index's row is taken for a file only while it can
    /// vouch for the file as it is on disk now; in every other case the
    /// file is read. Each case a pair of its own, against a pass a day
    /// old, said by whether the JPEG goes with its raw and what was
    /// read: the JPEG's head, the raw's sidecar.
    #[test]
    fn a_row_the_disk_has_moved_on_from_is_read_past() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        use greycard_core::testing::exports;
        let root = scratch("stale");
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let names = [
            "Fresh", "Replaced", "SameTime", "Recorded", "Coarse", "Grown", "JpegGone", "GcdGone",
        ];
        for n in names {
            std::fs::write(dir.join(format!("{n}.CR3")), b"x").unwrap();
            std::fs::write(dir.join(format!("{n}.JPG")), exports::plain_jpeg()).unwrap();
            Sidecar::default()
                .save(&dir.join(format!("{n}.CR3")))
                .unwrap();
        }
        // Coarse: a sidecar padded to the length it will have once it
        // records an export, so the record changes neither its size nor,
        // on a coarse clock, its time: only that it was written a moment
        // ago says the row may be behind.
        let (raw, jpg) = (dir.join("Coarse.CR3"), dir.join("Coarse.JPG"));
        let plain = std::fs::read(gcd(&raw)).unwrap();
        let bytes = recorded_export(&raw, &jpg, b"C");
        let recording = std::fs::read(gcd(&raw)).unwrap();
        let mut padded = plain.clone();
        padded.resize(recording.len(), b' ');
        std::fs::write(gcd(&raw), &padded).unwrap();
        std::fs::write(&jpg, &bytes).unwrap();
        let day = yesterday();
        set_times(&dir, day);
        let now = std::time::SystemTime::now() - std::time::Duration::from_secs(1);
        set_time(&gcd(&raw), now);
        let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);

        // Since the pass:
        // Replaced: the JPEG written over with an export of ours.
        let older = day - std::time::Duration::from_secs(3600);
        std::fs::write(
            dir.join("Replaced.JPG"),
            exports::marked_jpeg("Replaced.CR3"),
        )
        .unwrap();
        set_time(&dir.join("Replaced.JPG"), older);
        // SameTime: the same, given back the time the row has.
        std::fs::write(
            dir.join("SameTime.JPG"),
            exports::marked_jpeg("SameTime.CR3"),
        )
        .unwrap();
        set_time(&dir.join("SameTime.JPG"), day);
        let row = |n: &str| &marks[&greycard_library::key_folder(&dir).join(n)];
        assert_eq!(
            greycard_library::mtime_of(&std::fs::metadata(dir.join("SameTime.JPG")).unwrap()),
            row("SameTime.JPG").mtime
        );
        // Recorded: the JPEG an export with no packet, now on record in
        // the raw's sidecar, both of another time than the row's.
        let (raw, jpg) = (dir.join("Recorded.CR3"), dir.join("Recorded.JPG"));
        let bytes = recorded_export(&raw, &jpg, b"R");
        std::fs::write(&jpg, &bytes).unwrap();
        set_time(&jpg, older);
        set_time(&gcd(&raw), older);
        // Coarse: the record written over the padding, of the same size
        // and the time the row has.
        let raw = dir.join("Coarse.CR3");
        std::fs::write(gcd(&raw), &recording).unwrap();
        set_time(&gcd(&raw), now);
        assert_eq!(row("Coarse.CR3").sidecar_size, Some(recording.len() as u64));
        assert!(!row("Coarse.CR3").exported, "the pass saw no record");
        // Grown: the same, of the time the row has and another size.
        let (raw, jpg) = (dir.join("Grown.CR3"), dir.join("Grown.JPG"));
        let at = std::fs::metadata(gcd(&raw)).unwrap().modified().unwrap();
        let bytes = recorded_export(&raw, &jpg, b"G");
        std::fs::write(&jpg, &bytes).unwrap();
        set_time(&jpg, older);
        set_time(&gcd(&raw), at);
        // JpegGone and GcdGone: a file the row is of, removed.
        std::fs::remove_file(dir.join("JpegGone.JPG")).unwrap();
        std::fs::remove_file(gcd(&dir.join("GcdGone.CR3"))).unwrap();

        let raws: Vec<PathBuf> = names.iter().map(|n| dir.join(format!("{n}.CR3"))).collect();
        watch_reads_under(&dir, std::time::Duration::ZERO);
        let before = sidecars_read(&dir);
        let found = companions_known(&raws, &[], false, Some(&marks));
        let asked: Vec<PathBuf> = greycard_edit_io::ours::RECORD_READS
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.starts_with(&dir))
            .skip(before)
            .cloned()
            .collect();
        let heads: Vec<u64> = names
            .iter()
            .map(|n| reads_of(&dir.join(format!("{n}.JPG"))))
            .collect();
        unwatch_reads_under(&dir);
        let goes = |n: &str| {
            found
                .get(&dir.join(format!("{n}.CR3")))
                .is_some_and(|c| c.contains(&dir.join(format!("{n}.JPG"))))
        };
        let read = |n: &str| asked.contains(&dir.join(format!("{n}.CR3")));
        // (goes with its raw, head read, sidecar read)
        let said = |n: &str, i: usize| (goes(n), heads[i] > 0, read(n));
        assert_eq!(said("Fresh", 0), (true, false, false), "the row vouches");
        assert_eq!(said("Replaced", 1), (false, true, false), "another time");
        assert_eq!(said("SameTime", 2), (false, true, false), "another size");
        assert_eq!(said("Recorded", 3), (false, true, true), "another .gcd");
        assert_eq!(
            said("Coarse", 4),
            (false, false, true),
            "a .gcd just written"
        );
        assert_eq!(
            said("Grown", 5),
            (false, true, true),
            "a .gcd of another size"
        );
        assert_eq!(
            said("JpegGone", 6),
            (false, false, false),
            "nothing to ask of"
        );
        assert_eq!(said("GcdGone", 7), (true, false, true), "the .gcd gone");
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }

    /// Issue 229: another program's sidecar of the stem (`P.on1`) is no
    /// picture. A raw's short XMP beside one goes with the raw, and so
    /// does the one a raw and its JPEG share; the `.on1` stays.
    #[test]
    fn another_programs_sidecar_of_the_stem_leaves_the_short_xmp_with_the_raw() {
        let dir = scratch("on1");
        for name in [
            "P.CR3", "P.xmp", "P.on1", "Q.CR3", "Q.JPG", "Q.xmp", "Q.on1",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let ok = allowed(std::slice::from_ref(&dir));
        let p = plan(&[dir.join("P.CR3"), dir.join("Q.CR3")], &[], &ok, false);
        assert!(p.refused.is_empty(), "{:?}", p.refused);
        assert_eq!(p.frames[0].sidecars, [dir.join("P.xmp")]);
        assert_eq!(p.frames[1].sidecars, [dir.join("Q.xmp")]);
        delete(&p, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.on1", "Q.on1"]);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// The first `.ORF` in `GREYCARD_SAMPLES` with its `.ORI` beside
    /// it, copied to a scratch folder with a stem XMP: deleted with the
    /// ORI there, the XMP goes with the ORF; with the ORF gone first,
    /// it stays, nobody's. Nothing is touched beside the samples.
    #[test]
    #[ignore = "reads the folder named by GREYCARD_SAMPLES"]
    fn the_samples_orf_deleted_beside_its_ori() {
        let Some(samples) = std::env::var_os("GREYCARD_SAMPLES").map(PathBuf::from) else {
            eprintln!("set GREYCARD_SAMPLES to a folder with an ORF and its ORI");
            return;
        };
        let mut orfs: Vec<PathBuf> = std::fs::read_dir(&samples)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("orf")))
            .filter(|p| p.with_extension("ORI").is_file())
            .collect();
        orfs.sort();
        let orf = orfs.first().expect("an ORF with its ORI");
        for gone_first in [false, true] {
            let dir = scratch("samples-ori");
            let (here, ori) = (
                dir.join(orf.file_name().unwrap()),
                dir.join(orf.with_extension("ORI").file_name().unwrap()),
            );
            std::fs::copy(orf, &here).unwrap();
            std::fs::copy(orf.with_extension("ORI"), &ori).unwrap();
            let xmp = greycard_edit_io::xmp::short_path(&here);
            std::fs::write(&xmp, b"<x/>").unwrap();
            if gone_first {
                std::fs::remove_file(&here).unwrap();
            }
            let ok = allowed(std::slice::from_ref(&dir));
            let p = plan(std::slice::from_ref(&here), &[], &ok, false);
            let done = delete(&p, How::Permanent, &ok, never);
            println!(
                "ORF {}: {} sidecars went; left {:?}",
                if gone_first { "gone first" } else { "there" },
                done.sidecars,
                all(&dir)
            );
            assert_eq!(xmp.exists(), gone_first);
            assert!(ori.exists());
            greycard_render::testing::remove_dir_retry(&dir);
        }
    }

    /// A High Res Shot's merge goes with its JPEG and the stem's XMP;
    /// its single frame stays, with its own sidecars, and takes none of
    /// the merge's.
    #[test]
    fn an_orf_takes_the_stems_xmp_and_leaves_its_ori_whole() {
        let dir = scratch("ori");
        for name in [
            "P.ORF",
            "P.ORI",
            "P.JPG",
            "P.xmp",
            "P.ORF.gcd",
            "P.ORI.gcd",
            "P.ORI.xmp",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        // A JPEG and sidecars that read, the ORI's too: where one will
        // not, the JPEG is left as an export of ours may be.
        std::fs::write(
            dir.join("P.JPG"),
            greycard_core::testing::exports::plain_jpeg(),
        )
        .unwrap();
        std::fs::write(dir.join("P.ORF.gcd"), b"{}").unwrap();
        std::fs::write(dir.join("P.ORI.gcd"), b"{}").unwrap();
        let ok = allowed(std::slice::from_ref(&dir));
        let ori = plan(&[dir.join("P.ORI")], &[], &ok, false);
        assert!(ori.frames[0].companions.is_empty());
        assert_eq!(ori.sidecars(), 2, "its .gcd and its own XMP");
        let p = plan(&[dir.join("P.ORF")], &[], &ok, false);
        assert_eq!(p.frames[0].companions, [dir.join("P.JPG")]);
        assert_eq!(p.sidecars(), 2, "its .gcd and the stem's XMP");
        delete(&p, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.ORI", "P.ORI.gcd", "P.ORI.xmp"]);
        greycard_render::testing::remove_dir_retry(&dir);

        // The ORF gone from the disk already: a delete of the ORF
        // takes its `.gcd` alone, and the ORI's takes its own only;
        // the stem's XMP is neither's and stays.
        let dir = scratch("ori-gone");
        for name in ["P.ORI", "P.ORI.gcd", "P.xmp", "P.ORF.gcd"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let ok = allowed(std::slice::from_ref(&dir));
        let p = plan(&[dir.join("P.ORF")], &[], &ok, false);
        assert_eq!(p.sidecars(), 1, "its .gcd, not the stem's XMP");
        delete(&p, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.ORI", "P.ORI.gcd", "P.xmp"]);
        let ori = plan(&[dir.join("P.ORI")], &[], &ok, false);
        assert_eq!(ori.sidecars(), 1, "its .gcd alone");
        delete(&ori, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.xmp"]);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_path_outside_the_folder_or_a_link_is_refused_whole() {
        let dir = scratch("outside");
        let shoot_dir = dir.join("shoot");
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let files = shoot(&shoot_dir);
        let away = elsewhere.join("E.CR3");
        std::fs::write(&away, b"raw").unwrap();
        let ok = allowed(std::slice::from_ref(&shoot_dir));
        // Outside the folder; and through `..` back out of it.
        let sneaky = shoot_dir.join("..").join("elsewhere").join("E.CR3");
        let p = plan(&[away.clone(), sneaky, files[2].clone()], &[], &ok, false);
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.refused.len(), 2);
        assert!(p.refused[0].1.contains("not in the folder open"));
        let done = delete(&p, How::Permanent, &ok, never);
        assert_eq!(done.frames, [files[2].clone()]);
        assert!(away.exists());
        #[cfg(unix)]
        {
            // A frame that is a link, and a frame whose sidecar is:
            // each stays, whole, and the file linked to is untouched.
            let link = shoot_dir.join("L.CR3");
            std::os::unix::fs::symlink(&away, &link).unwrap();
            let linked_gcd = Sidecar::path_for(&files[3]);
            std::os::unix::fs::symlink(&away, &linked_gcd).unwrap();
            let p = plan(&[link.clone(), files[3].clone()], &[], &ok, false);
            assert!(p.frames.is_empty(), "{p:?}");
            assert!(p.refused[0].1.contains("is a link"));
            assert!(p.refused[1].1.contains("is a link"));
            // A hidden folder that is a link to elsewhere: B's sidecar
            // is outside, and B stays.
            let hidden = shoot_dir.join(SIDECAR_FOLDER);
            greycard_core::testing::rename_retry(&hidden, dir.join("hidden"));
            std::os::unix::fs::symlink(dir.join("hidden"), &hidden).unwrap();
            let p = plan(std::slice::from_ref(&files[1]), &[], &ok, false);
            assert!(p.frames.is_empty(), "{p:?}");
            assert!(link.exists() && away.exists() && files[3].exists());
            assert!(files[1].exists());
        }
        greycard_render::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_frame_gone_between_the_sheet_and_the_confirm_is_counted_gone() {
        let dir = scratch("vanished");
        let files = shoot(&dir);
        let ok = allowed(std::slice::from_ref(&dir));
        let p = plan(&[files[0].clone(), files[2].clone()], &[], &ok, false);
        // Both gone by another hand, one of them with its sidecar.
        std::fs::remove_file(&files[0]).unwrap();
        std::fs::remove_file(&files[2]).unwrap();
        std::fs::remove_file(Sidecar::path_for(&files[0])).unwrap();
        let done = delete(&p, How::Permanent, &ok, never);
        assert_eq!(done.frames, [files[0].clone(), files[2].clone()]);
        assert_eq!(done.vanished, 2);
        // A's two XMPs were still there, and went.
        assert_eq!(done.sidecars, 2);
        assert!(done.failed.is_empty());
        let hidden_b = Path::new(SIDECAR_FOLDER).join("B.CR3.gcd");
        assert_eq!(
            all(&dir),
            [
                hidden_b.to_string_lossy().as_ref(),
                "B.CR3",
                "D.CR3",
                "D.JPG",
                "D.xmp",
                "notes.txt"
            ]
        );
        // And a whole folder gone: nothing to do, nothing panics.
        greycard_render::testing::remove_dir_retry(&dir);
        let done = delete(&p, How::Permanent, &ok, never);
        assert!(done.frames.is_empty());
        assert_eq!(done.failed.len(), 2);
    }

    /// The trash's side, with a stand-in for the trash: the frames and
    /// their sidecars go in one call, that refused a call a frame, or a
    /// call a frame from the start, and a refusal stops there with the
    /// rest where they were and nothing deleted for good in its place.
    #[test]
    fn a_trash_that_refuses_stops_the_delete_and_deletes_nothing_for_good() {
        for (most, expected) in [(FINDER, &[7, 4, 2][..]), (ONE_FRAME, &[4, 2])] {
            let dir = scratch("trash");
            let bin = dir.join("bin");
            let shoot_dir = dir.join("shoot");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::create_dir_all(&shoot_dir).unwrap();
            let files = shoot(&shoot_dir);
            let ok = allowed(std::slice::from_ref(&shoot_dir));
            let calls = std::cell::RefCell::new(Vec::new());
            // Takes A's, refuses B's.
            let stand_in = |paths: &[PathBuf]| {
                calls.borrow_mut().push(paths.len());
                if paths.iter().any(|p| p.ends_with("B.CR3")) {
                    return Err("no trash on this disk".to_string());
                }
                for p in paths {
                    greycard_core::testing::rename_retry(p, bin.join(p.file_name().unwrap()));
                }
                Ok(())
            };
            let chosen = [files[0].clone(), files[1].clone(), files[2].clone()];
            let p = plan(&chosen, &[], &ok, false);
            let done = delete_in(&p, How::Trash, &ok, most, stand_in);
            assert_eq!(*calls.borrow(), expected);
            assert_eq!(done.frames, [files[0].clone()]);
            assert_eq!(done.sidecars, 3);
            let r = done.trash_refused.clone().unwrap();
            assert_eq!(r.frame, files[1]);
            assert_eq!(r.why, "no trash on this disk");
            assert!(!r.frame_gone && r.sidecars_gone == 0);
            assert_eq!(done.untried, 1);
            assert!(files[1].exists() && files[2].exists());
            assert!(Sidecar::path_in(&files[1], Placement::Folder).exists());
            assert_eq!(all(&bin), ["A.CR3", "A.CR3.gcd", "A.CR3.xmp", "A.xmp"]);
            let said = summary(&done, How::Trash, &[]);
            assert_eq!(
                said,
                "moved to the trash: 1 frame and 3 sidecars; the trash refused B.CR3 \
             (no trash on this disk); 2 frames still where they were: ask again to \
             delete permanently"
            );
            greycard_render::testing::remove_dir_retry(&dir);
        }
    }

    /// The trash stops at its first error: here it takes the raw and
    /// refuses the sidecar. The frame is gone and counted so, and the
    /// status says the sidecar stayed rather than that the raw was
    /// refused.
    #[test]
    fn a_trash_that_takes_the_raw_and_refuses_the_sidecar_is_said_as_it_was() {
        let dir = scratch("half");
        let bin = dir.join("bin");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let files = shoot(&shoot_dir);
        let ok = allowed(std::slice::from_ref(&shoot_dir));
        let stand_in = |paths: &[PathBuf]| {
            greycard_core::testing::rename_retry(
                &paths[0],
                bin.join(paths[0].file_name().unwrap()),
            );
            Err("the sidecar would not go".to_string())
        };
        // B, whose one sidecar is under the hidden folder, then C.
        let p = plan(&[files[1].clone(), files[2].clone()], &[], &ok, false);
        let done = delete_in(&p, How::Trash, &ok, FINDER, stand_in);
        assert_eq!(done.frames, [files[1].clone()]);
        assert_eq!(done.sidecars, 0);
        assert_eq!(done.untried, 1);
        let r = done.trash_refused.clone().unwrap();
        assert!(r.frame_gone);
        assert_eq!(r.left, [Sidecar::path_in(&files[1], Placement::Folder)]);
        assert!(!files[1].exists() && files[2].exists());
        assert_eq!(all(&bin), ["B.CR3"]);
        assert_eq!(
            summary(&done, How::Trash, &[]),
            "moved to the trash: 1 frame and 0 sidecars; the trash took B.CR3 but \
             refused B.CR3.gcd (left in .greycard): the sidecar would not go; 1 frame \
             still where it was: ask again to delete permanently"
        );
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// A shoot of `n` raws, each with its JPEG, its `.gcd`, and an XMP,
    /// planned, and an empty folder beside it for the trash.
    fn many(what: &str, n: usize) -> (PathBuf, PathBuf, Vec<PathBuf>, Plan, Vec<PathBuf>) {
        let dir = scratch(what);
        let bin = dir.join("bin");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let frames: Vec<PathBuf> = (0..n)
            .map(|i| shoot_dir.join(format!("F{i:03}.CR3")))
            .collect();
        let doomed = frames.iter().map(|f| Doomed {
            frame: f.clone(),
            companions: vec![f.with_extension("JPG")],
            sidecars: vec![Sidecar::path_for(f), f.with_extension("xmp")],
        });
        let plan = Plan {
            frames: doomed.collect(),
            refused: Vec::new(),
        };
        for d in &plan.frames {
            for p in std::iter::once(&d.frame)
                .chain(&d.companions)
                .chain(&d.sidecars)
            {
                std::fs::write(p, b"file").unwrap();
            }
        }
        let ok = allowed(std::slice::from_ref(&shoot_dir));
        (dir, bin, frames, plan, ok)
    }

    fn take(p: &Path, bin: &Path) {
        greycard_core::testing::rename_retry(p, bin.join(p.file_name().unwrap()));
    }

    /// `plan` deleted a frame to a call, as it was before the batches:
    /// what a delete in batches has to come out as.
    fn a_call_a_frame(
        plan: &Plan,
        ok: &[PathBuf],
        trash: impl Fn(&[PathBuf]) -> Result<(), String>,
    ) -> Deleted {
        let mut out = Deleted::default();
        for (n, d) in plan.frames.iter().enumerate() {
            let one = Plan {
                frames: vec![d.clone()],
                refused: Vec::new(),
            };
            let done = delete_in(&one, How::Trash, ok, ONE_FRAME, &trash);
            out.frames.extend(done.frames);
            out.vanished += done.vanished;
            out.sidecars += done.sidecars;
            out.companions.extend(done.companions);
            out.failed.extend(done.failed);
            if done.trash_refused.is_some() {
                out.trash_refused = done.trash_refused;
                out.untried = plan.frames.len() - n - 1;
                break;
            }
        }
        out
    }

    #[test]
    fn many_frames_go_in_few_calls_each_whole_in_one() {
        for n in [
            0,
            1,
            FINDER.frames,
            FINDER.frames + 1,
            3 * FINDER.frames + 5,
        ] {
            let (dir, bin, frames, p, ok) = many("many", n);
            let calls = std::cell::RefCell::new(Vec::new());
            let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
                calls.borrow_mut().push(paths.to_vec());
                paths.iter().for_each(|p| take(p, &bin));
                Ok(())
            });
            let calls = calls.into_inner();
            assert_eq!(calls.len(), n.div_ceil(FINDER.frames));
            // Each frame's four files side by side, the frame first.
            for call in &calls {
                assert!(call.len() <= 4 * FINDER.frames);
                for four in call.chunks(4) {
                    let stem = four[0].file_stem().unwrap().to_str().unwrap();
                    assert!(four[0].ends_with(format!("{stem}.CR3")));
                    assert!(four.iter().all(|p| {
                        let name = p.file_name().unwrap().to_str().unwrap();
                        name.starts_with(stem)
                    }));
                }
            }
            assert_eq!(done.frames, frames);
            assert_eq!((done.sidecars, done.companions.len()), (2 * n, n));
            assert_eq!((done.vanished, done.untried), (0, 0));
            assert!(done.trash_refused.is_none() && done.failed.is_empty());
            assert_eq!(all(&bin).len(), 4 * n);
            greycard_render::testing::remove_dir_retry(&dir);
        }
    }

    /// Only the Finder is asked for many frames at once: elsewhere each
    /// frame has a call of its own, and none after the one refused.
    #[test]
    fn only_the_finder_is_given_more_than_a_frame_a_call() {
        let mac = cfg!(target_os = "macos");
        assert_eq!(BATCH, if mac { FINDER } else { ONE_FRAME });
        assert_eq!(ONE_FRAME.frames, 1);
        let (dir, bin, frames, p, ok) = many("bound", 5);
        let calls = std::cell::RefCell::new(Vec::new());
        // Goes on past what it refuses, as the Recycle Bin does.
        let done = delete(&p, How::Trash, &ok, |paths: &[PathBuf]| {
            calls.borrow_mut().push(paths.len());
            let (stay, go): (Vec<_>, Vec<_>) = paths.iter().partition(|p| **p == frames[2]);
            go.into_iter().for_each(|p| take(p, &bin));
            if stay.is_empty() {
                Ok(())
            } else {
                Err("in use".to_string())
            }
        });
        assert_eq!(done.trash_refused.as_ref().unwrap().frame, frames[2]);
        if mac {
            assert_eq!(*calls.borrow(), [20]);
        } else {
            assert_eq!(*calls.borrow(), [4, 4, 4]);
            assert_eq!((done.frames.len(), done.untried), (2, 2));
            assert_eq!(all(&bin).len(), 11);
        }
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// The paths of one call stay under the bytes a command line may
    /// have, whole frames to a call, and a frame over them goes alone.
    #[test]
    fn long_paths_make_a_batch_shorter() {
        let dir = scratch("long");
        let mut deep = dir.clone();
        // Short of the 260 of Windows with a file's name after it.
        while deep.as_os_str().len() < 150 {
            deep.push("a folder's name");
        }
        std::fs::create_dir_all(&deep).unwrap();
        let ok = allowed(std::slice::from_ref(&deep));
        let doomed = |n: usize, sidecars: usize| {
            let frame = deep.join(format!("F{n}.CR3"));
            std::fs::write(&frame, b"raw").unwrap();
            let sidecars = (0..sidecars)
                .map(|s| {
                    let p = deep.join(format!("F{n}.{s}.xmp"));
                    std::fs::write(&p, b"xmp").unwrap();
                    p
                })
                .collect();
            Doomed {
                frame,
                companions: Vec::new(),
                sidecars,
            }
        };
        let bytes = |call: &[PathBuf]| -> usize {
            call.iter()
                .map(|p| p.as_os_str().len() + PATH_OVERHEAD)
                .sum()
        };
        let p = Plan {
            frames: vec![doomed(0, 150), doomed(1, 150), doomed(2, 500), doomed(3, 0)],
            refused: Vec::new(),
        };
        let calls = std::cell::RefCell::new(Vec::new());
        let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
            calls.borrow_mut().push(paths.to_vec());
            for p in paths {
                std::fs::remove_file(p).unwrap();
            }
            Ok(())
        });
        assert_eq!(done.frames.len(), 4);
        let calls = calls.into_inner();
        for call in &calls {
            let frames = call
                .iter()
                .filter(|p| p.extension().is_some_and(|e| e == "CR3"))
                .count();
            assert!(bytes(call) <= FINDER.bytes || frames == 1);
        }
        assert!(bytes(&calls[calls.len() - 2]) > FINDER.bytes);
        assert_eq!(calls.last().unwrap().len(), 1);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// One file refused in a batch, whichever of a frame's it is, by a
    /// trash that stops at its first error, one that refuses a call
    /// whole, and one that is asked with a frame gone already: what
    /// went, what stayed, and what is said are a call a frame's.
    #[test]
    fn a_file_refused_in_a_batch_comes_out_as_a_call_a_frame() {
        for whole in [false, true] {
            for bad in ["F003.CR3", "F003.JPG", "F003.xmp", "F000.CR3", "F005.xmp"] {
                let run = |most: Option<Batch>| {
                    let (dir, bin, frames, p, ok) = many("refused", 6);
                    std::fs::remove_file(&frames[1]).unwrap();
                    let trash = |paths: &[PathBuf]| {
                        let refused = |p: &PathBuf| p.ends_with(bad);
                        if whole && paths.iter().any(refused) {
                            return Err("refused".to_string());
                        }
                        for p in paths {
                            if refused(p) {
                                return Err("refused".to_string());
                            }
                            take(p, &bin);
                        }
                        Ok(())
                    };
                    let done = match most {
                        Some(most) => delete_in(&p, How::Trash, &ok, most, trash),
                        None => a_call_a_frame(&p, &ok, trash),
                    };
                    let said = summary(&done, How::Trash, &[]);
                    let r = done.trash_refused.clone().unwrap();
                    let left = (r.left.len(), r.sidecars_gone, r.frame_gone, r.was_gone);
                    let counts = (done.frames.len(), done.vanished, done.sidecars);
                    let jpegs = (done.companions.len(), done.untried);
                    let disk = (all(&bin), all(&dir.join("shoot")));
                    greycard_render::testing::remove_dir_retry(&dir);
                    (said, left, counts, jpegs, disk)
                };
                let each = run(None);
                assert_eq!(run(Some(FINDER)), each, "{bad}, whole: {whole}");
                assert_eq!(run(Some(ONE_FRAME)), each, "{bad}, whole: {whole}");
            }
        }
    }

    /// A trash that takes what it can and fails for the rest, as the
    /// Recycle Bin does: the frames after the one refused that went are
    /// counted gone, and the rest are where they were.
    #[test]
    fn frames_gone_after_the_one_refused_are_counted_gone() {
        let (dir, bin, frames, p, ok) = many("skips", 7);
        let calls = std::cell::Cell::new(0);
        let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
            calls.set(calls.get() + 1);
            // Of F001 nothing goes, F003 leaves its XMP, F004 is left
            // whole, and F006 leaves its JPEG.
            let stays = |p: &PathBuf| {
                let name = p.file_name().unwrap().to_str().unwrap();
                name.starts_with("F001")
                    || name == "F003.xmp"
                    || name.starts_with("F004")
                    || name == "F006.JPG"
            };
            for p in paths.iter().filter(|p| !stays(p)) {
                take(p, &bin);
            }
            if paths.iter().any(stays) {
                return Err("some would not go".to_string());
            }
            Ok(())
        });
        assert_eq!(calls.get(), 2);
        let gone = [0, 2, 3, 5, 6].map(|n: usize| frames[n].clone());
        assert_eq!(done.frames, gone);
        assert_eq!((done.sidecars, done.companions.len()), (9, 4));
        // The JPEG left without its raw is said, as a permanent delete
        // says it.
        let jpeg = frames[6].with_extension("JPG");
        assert_eq!(
            done.companions_left,
            [(jpeg, "some would not go".to_string())]
        );
        let r = done.trash_refused.as_ref().unwrap();
        assert_eq!(r.frame, frames[1]);
        assert!(!r.frame_gone && r.left.len() == 3);
        assert_eq!(done.untried, 1);
        assert!(frames[1].exists() && frames[4].exists());
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// A call that fails after some of its files went, where each frame
    /// goes on its own: every frame goes, and nothing is refused.
    #[test]
    fn a_call_that_fails_part_way_is_made_again_a_frame_at_a_time() {
        let (dir, bin, frames, p, ok) = many("part-way", FINDER.frames + 3);
        let calls = std::cell::RefCell::new(Vec::new());
        let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
            calls.borrow_mut().push(paths.len());
            // Two whole frames, then no more in this call.
            let most = if paths.len() > 4 * 10 { 8 } else { paths.len() };
            paths[..most].iter().for_each(|p| take(p, &bin));
            if most < paths.len() {
                return Err("too many".to_string());
            }
            Ok(())
        });
        let mut expected = vec![4 * FINDER.frames];
        expected.extend([4].repeat(FINDER.frames - 2));
        expected.push(12);
        assert_eq!(calls.into_inner(), expected);
        assert_eq!(done.frames, frames);
        assert_eq!(done.sidecars, 2 * frames.len());
        assert!(done.trash_refused.is_none() && done.untried == 0);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// A call that takes every file and fails all the same stops the
    /// delete there; one that says it took them all and did not is not
    /// believed of the frames it left.
    #[test]
    fn a_calls_answer_is_held_against_the_disk() {
        let (dir, bin, frames, p, ok) = many("all-gone", FINDER.frames + 2);
        let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
            paths.iter().for_each(|p| take(p, &bin));
            Err("no answer".to_string())
        });
        assert_eq!(done.frames, frames[..FINDER.frames]);
        let r = done.trash_refused.as_ref().unwrap();
        assert_eq!(r.frame, frames[FINDER.frames - 1]);
        assert!(r.frame_gone && r.left.is_empty());
        assert_eq!(done.untried, 2);
        greycard_render::testing::remove_dir_retry(&dir);

        let (dir, bin, frames, p, ok) = many("not-gone", 3);
        let calls = std::cell::RefCell::new(Vec::new());
        let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
            calls.borrow_mut().push(paths.len());
            // The first five alone: F001's raw with F000.
            paths.iter().take(5).for_each(|p| take(p, &bin));
            Ok(())
        });
        assert_eq!(calls.into_inner(), [12, 3, 4]);
        assert_eq!(done.frames, frames);
        assert_eq!((done.vanished, done.sidecars), (0, 6));
        assert_eq!(all(&bin).len(), 12);
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// A drive pulled out while the trash has a batch: nothing is at any
    /// path then, and no frame of it is counted deleted.
    #[test]
    fn a_folder_that_goes_away_under_the_trash_counts_nothing_deleted() {
        for n in [1, 5] {
            let (dir, _, frames, p, ok) = many("pulled", n);
            let (shoot_dir, away) = (dir.join("shoot"), dir.join("away"));
            let done = delete_in(&p, How::Trash, &ok, FINDER, |_: &[PathBuf]| {
                greycard_core::testing::rename_retry(&shoot_dir, &away);
                Err("the disk is gone".to_string())
            });
            assert!(done.frames.is_empty() && done.companions.is_empty());
            assert_eq!(done.sidecars, 0);
            let refused = usize::from(done.trash_refused.is_some());
            assert_eq!(refused + done.failed.len() + done.untried, frames.len());
            assert!(summary(&done, How::Trash, &[]).starts_with("nothing was deleted"));
            assert_eq!(all(&away).len(), 4 * n);
            greycard_render::testing::remove_dir_retry(&dir);
        }
    }

    /// A frame named twice is in no call twice: the second time it is
    /// found gone, as it was with a call a frame.
    #[test]
    fn a_frame_named_twice_is_gone_already_the_second_time() {
        let (dir, bin, frames, mut p, ok) = many("twice", 2);
        p.frames.push(p.frames[0].clone());
        let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
            assert_eq!(paths.len(), 8);
            paths.iter().for_each(|p| take(p, &bin));
            Ok(())
        });
        assert_eq!(done.frames.len(), 3);
        assert_eq!(done.frames[2], frames[0]);
        assert_eq!((done.vanished, done.sidecars), (1, 4));
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// A raw gone before the confirm, and the trash refusing the
    /// sidecar it left: the frame is counted gone already, and the
    /// status does not say the trash took it.
    #[test]
    fn a_raw_gone_before_and_its_sidecar_refused_is_not_said_as_trashed() {
        let dir = scratch("gone-refused");
        let files = shoot(&dir);
        let ok = allowed(std::slice::from_ref(&dir));
        let p = plan(std::slice::from_ref(&files[0]), &[], &ok, false);
        std::fs::remove_file(&files[0]).unwrap();
        let done = delete(&p, How::Trash, &ok, |_: &[PathBuf]| {
            Err("refused".to_string())
        });
        assert_eq!(done.frames, [files[0].clone()]);
        assert_eq!(done.vanished, 1);
        let r = done.trash_refused.clone().unwrap();
        assert!(r.frame_gone && r.was_gone);
        assert_eq!(r.left.len(), 3);
        assert_eq!(
            summary(&done, How::Trash, &[]),
            "moved to the trash: 1 frame and 0 sidecars (1 gone already); A.CR3 was \
             gone already, and the trash refused A.CR3.gcd (left in the folder), \
             A.CR3.xmp (left in the folder), A.xmp (left in the folder): refused"
        );
        greycard_render::testing::remove_dir_retry(&dir);
    }

    /// `delete` checks each path again whatever the plan says: a plan
    /// made by hand with a frame outside the folder deletes nothing
    /// of it, and a folder swapped for a link after the plan was made
    /// is refused at the confirm.
    #[test]
    fn delete_refuses_what_the_plan_should_not_have_held() {
        let dir = scratch("handmade");
        let shoot_dir = dir.join("shoot");
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        // The symlink swap below is unix only; the files are the
        // shoot's either way.
        #[cfg_attr(not(unix), allow(unused_variables))]
        let files = shoot(&shoot_dir);
        let away = elsewhere.join("A.CR3");
        std::fs::write(&away, b"raw").unwrap();
        let ok = allowed(std::slice::from_ref(&shoot_dir));
        let handmade = Plan {
            frames: vec![Doomed {
                frame: away.clone(),
                companions: Vec::new(),
                sidecars: Vec::new(),
            }],
            refused: Vec::new(),
        };
        let done = delete(&handmade, How::Permanent, &ok, never);
        assert!(done.frames.is_empty());
        assert_eq!(done.failed.len(), 1);
        assert!(away.exists());
        let said = summary(&done, How::Permanent, &[]);
        assert!(said.ends_with("; 1 frame not deleted (A.CR3: A.CR3 is not in the folder open)"));
        #[cfg(unix)]
        {
            // Planned, then the folder swapped for a link to one
            // holding files of the same names.
            let p = plan(&files[..2], &[], &ok, false);
            assert_eq!(p.frames.len(), 2);
            std::fs::write(elsewhere.join("B.CR3"), b"raw").unwrap();
            greycard_core::testing::rename_retry(&shoot_dir, dir.join("moved"));
            std::os::unix::fs::symlink(&elsewhere, &shoot_dir).unwrap();
            let done = delete(&p, How::Permanent, &ok, never);
            assert!(done.frames.is_empty());
            assert_eq!(done.failed.len(), 2);
            assert!(away.exists() && elsewhere.join("B.CR3").exists());
            assert!(dir.join("moved").join("A.CR3").exists());
        }
        greycard_render::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn an_emptied_rejects_folder_goes_and_one_with_anything_left_stays() {
        let dir = scratch("rejects");
        let rejects = dir.join("rejects");
        std::fs::create_dir_all(rejects.join(SIDECAR_FOLDER)).unwrap();
        std::fs::write(rejects.join("notes.txt"), b"mine").unwrap();
        remove_if_empty(&rejects);
        assert!(rejects.join("notes.txt").exists());
        assert!(!rejects.join(SIDECAR_FOLDER).exists());
        std::fs::remove_file(rejects.join("notes.txt")).unwrap();
        remove_if_empty(&rejects);
        assert!(!rejects.exists() && dir.exists());
        greycard_render::testing::remove_dir_retry(&dir);
    }
}
