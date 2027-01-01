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
mod tests;
