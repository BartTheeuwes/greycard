//! The export queue: a set of frames developed one at a time on the
//! worker, behind whatever develop is running, each under its own
//! edit and all under one sheet, and each written while the next is
//! developed (`worker::writer`).
//!
//! The set is shared between the window, which holds it to cancel it
//! and to say how far it has got, and the worker, which takes its
//! frames off the export queue one at a time and records what came of
//! each. What is here is the part that needs no engine: the names the
//! frames are written under, the tally, the cancel and the words the
//! status line says, so it is tested without a raw or a window.

use crate::naming::{LONGEST, safe};
use greycard_core::output::{Resolved, occupied};
use greycard_core::stop::Stop;
use greycard_edit::{Edit, Sidecar};
use greycard_render::export::{Format, Metadata, OnExists, Onto, Settings, land};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;

/// One frame of a set: the file, the edit it is written under, and
/// where it goes.
#[derive(Debug, Clone)]
pub struct Frame {
    pub source: PathBuf,
    pub edit: Edit,
    /// The version of the file this frame is: none for the file's own
    /// line (version 0). Its name joins the export's stem ([`named_of`],
    /// through [`sources_of`]); its id is where the export is recorded.
    pub version: Option<Version>,
    /// The frame's quarter turns (`Sidecar::turn`).
    pub turn: u8,
    /// The capture time's shift in seconds (`Meta::time_shift`): what
    /// the export's EXIF and XMP dates are moved by, so the picture says
    /// when it was taken rather than what a wrong clock said.
    pub time_shift: i64,
    /// The frame's own title, caption, keywords, location, stars, and
    /// label from its meta (`export::said_of`), written into the export
    /// over the sheet's author and copyright, under the sheet's
    /// Metadata. Boxed: a set's job carries its frame, and most frames
    /// say nothing.
    pub said: Box<greycard_render::export::Rights>,
    /// Whether the position a geotagger put in the XMP beside `source`
    /// is read into [`Self::said`] ([`Frame::take_position`]), on the
    /// worker before the fingerprint: set where the frame's sidecars
    /// are read (sidecars on, its root online). The window builds a set
    /// without reading it, so a large set on a share does not hold the
    /// window up. The same word lets the worker read the sidecars beside
    /// `source` for the names they speak for ([`Others`]).
    pub read_position: bool,
    /// A raw with no sidecar yet: its learned-denoiser blend is seeded
    /// from its ISO, as its first open would.
    pub seed_blend: bool,
    /// What the frame's records of `out`'s name say it wrote, when the
    /// file there is that size ([`claims`]): the worker hashes the file
    /// before it passes it over or writes over it unasked, under
    /// [`OnExists::OverwriteIfChanged`], and in the frame's own folder
    /// under every policy ([`Set::minds`]). None for a file nobody
    /// recorded, written over only where [`Set::over`] names it, and in
    /// the frame's own folder never.
    pub ours: Option<Ours>,
    /// The numbered names beside `out` that the frame's records say it
    /// wrote, and what of each ([`ours_beside`]): where an export moved
    /// aside went before, to be passed over or written over in place
    /// rather than doubled under the next number.
    pub ours_beside: Vec<(PathBuf, Ours)>,
    /// The name asked for; the policy may write another beside it.
    pub out: PathBuf,
    /// When naming the set moved `out` off a file already on disk
    /// ([`named`]), the name it would have had: the export then says
    /// so, as the policy does for a name taken at the moment of
    /// writing.
    pub moved_from: Option<PathBuf>,
}

impl Frame {
    /// The position beside the frame's source into its words, when the
    /// frame asks for it ([`Self::read_position`]) and its own words say
    /// nothing of where (no position set here, none withheld); a frame
    /// that does not keeps whatever its words hold.
    pub fn take_position(&mut self) {
        if self.read_position && !self.said.says_where() {
            self.said.position = greycard_edit_io::xmp::position_beside(&self.source);
        }
    }
}

/// A version of a file, as the export needs it: the id the sidecar
/// names it by and the name the user gave it.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Version {
    pub id: String,
    pub name: String,
}

/// What came of one frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Done {
    Exported {
        path: PathBuf,
        seconds: f64,
        /// What the policy made of a file of that name being there.
        note: Option<String>,
        /// What the edit names and the file was written without: a
        /// look not in the look directory, a learned model not
        /// downloaded or failing.
        left_out: Vec<String>,
        /// What the frame's record knows the file by.
        proof: Proof,
    },
    /// A file of that name was there and the policy said leave it.
    Skipped {
        path: PathBuf,
    },
    Failed {
        message: String,
    },
    /// The set was canceled before this frame was begun.
    Canceled,
}

/// What a set has come to so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub exported: usize,
    pub skipped: usize,
    pub canceled: usize,
    /// The frames that failed, by source name, and why.
    pub failed: Vec<(String, String)>,
    /// The frames written with a People mask empty: asking which
    /// person, and with their person not in the picture.
    pub parts: (usize, usize),
}

/// A set on its way through the queue.
pub struct Set {
    pub total: usize,
    /// Where the frames go: the folder chosen, for the finished line.
    /// None when each goes beside its own file.
    pub folder: Option<PathBuf>,
    /// The subfolder the frames go into, made when it is not there: of
    /// `folder`, or with none of each frame's own folder. None for right
    /// in the folder, or beside the file.
    pub sub: Option<PathBuf>,
    pub settings: Settings,
    pub on_exists: OnExists,
    /// The export preset the sheet was when the set began, for each
    /// frame's history; none when the sheet was not one as saved.
    pub preset: Option<String>,
    /// The files the overwrite sheet named and was answered Keep both
    /// for: each written beside what is there, as Increment writes,
    /// while the set's other frames keep its policy ([`resolve`]).
    pub beside: Vec<PathBuf>,
    /// Those it was answered Overwrite for under
    /// [`OnExists::OverwriteIfChanged`]: each written over though no
    /// record says it is the frame's ([`resolve`]).
    pub over: Vec<PathBuf>,
    /// The names that are the set's own, as [`name_key`] has them:
    /// every frame's planned one ([`Set::plan`]), and those taken since
    /// by frames moved aside.
    names: Mutex<HashSet<String>>,
    /// The files the set is made from ([`Set::plan`]).
    sources: std::sync::OnceLock<Vec<PathBuf>>,
    /// What every frame's fingerprint takes from the set, made by the
    /// worker as it takes the set's first frame
    /// ([`crate::fingerprint::of`]).
    pub(crate) print: std::sync::OnceLock<String>,
    pub started: std::time::Instant,
    canceled: Stop,
    tally: Mutex<Tally>,
}

impl Set {
    pub fn new(
        total: usize,
        folder: Option<PathBuf>,
        settings: Settings,
        on_exists: OnExists,
    ) -> Self {
        Self {
            total,
            folder,
            sub: None,
            settings,
            on_exists,
            preset: None,
            beside: Vec::new(),
            over: Vec::new(),
            names: Mutex::default(),
            sources: std::sync::OnceLock::new(),
            print: std::sync::OnceLock::new(),
            started: std::time::Instant::now(),
            canceled: Stop::new(),
            tally: Mutex::new(Tally::default()),
        }
    }

    /// The set, with `preset` as the export preset it was begun under.
    pub fn with_preset(self, preset: Option<String>) -> Self {
        Self { preset, ..self }
    }

    /// The set, each frame into `sub`: under the set's folder, or under
    /// the frame's own when the set has none.
    pub fn with_sub(self, sub: Option<PathBuf>) -> Self {
        Self { sub, ..self }
    }

    /// The set, the files `beside` names written beside what is there
    /// ([`Set::beside`]).
    pub fn with_beside(self, beside: Vec<PathBuf>) -> Self {
        Self { beside, ..self }
    }

    /// The set, the files `over` names written over ([`Set::over`]).
    pub fn with_over(self, over: Vec<PathBuf>) -> Self {
        Self { over, ..self }
    }

    /// Hold the names `frames` were given and the files they are of, so
    /// none of them moved aside takes another's: the worker's, as it is
    /// handed the set.
    pub(crate) fn plan(&self, frames: &[Frame]) {
        let mut names = self.names.lock().expect("the set's names");
        names.extend(frames.iter().map(|f| name_key(&f.out)));
        let _ = self
            .sources
            .set(frames.iter().map(|f| f.source.clone()).collect());
    }

    /// Where `frame`, moved aside, went before: the first numbered name
    /// whose file a record of the frame's wrote with `fingerprint`,
    /// passed over, else the first a record wrote at all, written over;
    /// under Overwrite and Skip the first a record wrote, as the policy
    /// has it.
    /// Held from then on, as [`Set::aside`] holds its own. None when
    /// nothing there is proved the frame's; never a name another frame
    /// of the set has, nor a file the set is made from.
    fn aside_before(&self, frame: &Frame, fingerprint: &str) -> Option<Resolved> {
        let mut names = self.names.lock().expect("the set's names");
        let mut stale = None;
        for (path, ours) in &frame.ours_beside {
            if names.contains(&name_key(path)) {
                continue;
            }
            let Some(held) = ours.holding(path) else {
                continue;
            };
            let pass = match self.on_exists {
                OnExists::Skip => true,
                OnExists::Overwrite => false,
                _ => wrote(&held, fingerprint),
            };
            if pass {
                names.insert(name_key(path));
                return Some(Resolved::Skipped(path.clone()));
            }
            let source = || {
                self.sources
                    .get()
                    .is_some_and(|s| s.iter().any(|s| same_file(path, s)))
            };
            if stale.is_none() && !source() {
                stale = Some(path);
                if self.on_exists == OnExists::Overwrite {
                    break;
                }
            }
        }
        let stale = stale?;
        names.insert(name_key(stale));
        Some(Resolved::Replaced(stale.clone()))
    }

    /// `frame`'s name as Increment writes it: itself when nothing is
    /// there, else the first beside the one it asked for that is neither on the disk nor the
    /// set's, which is the set's from then on. A frame of the set may
    /// not have its file on the disk yet (`worker::writer`).
    fn aside(&self, frame: &Frame) -> Resolved {
        if !occupied(&frame.out) {
            return Resolved::Free(frame.out.clone());
        }
        let path = frame.moved_from.as_deref().unwrap_or(&frame.out);
        let others = self
            .minds(frame)
            .then(|| Others::beside(path, frame.read_position));
        let version = frame.version.as_ref().map(|v| v.id.as_str());
        let mut names = self.names.lock().expect("the set's names");
        let free = greycard_core::output::free_name_but(path, |p| {
            names.contains(&name_key(p))
                || others
                    .as_ref()
                    .is_some_and(|o| o.have(p, &frame.source, version, None) || there(p))
        });
        match free {
            Some(free) => {
                names.insert(name_key(&free));
                Resolved::Renamed {
                    path: free,
                    asked: path.to_path_buf(),
                }
            }
            None => Resolved::Skipped(path.to_path_buf()),
        }
    }

    /// Whether `frame` goes into its own folder, where the camera's files
    /// are and a file is left alone, whatever the policy and whoever
    /// answered, unless a record of the frame's wrote those very bytes
    /// ([`Ours::holding`]).
    fn minds(&self, frame: &Frame) -> bool {
        in_own_folder(&frame.source, &frame.out)
    }

    /// Where the frames go, for the status line and the log: "to
    /// FOLDER", "into SUB beside their files" or "beside their files".
    pub fn place(&self) -> String {
        place(self.folder.as_deref(), self.sub.as_deref())
    }

    /// Stop: the frame in hand at its next stage, nothing of it
    /// written, and every frame not yet begun passed over.
    pub fn cancel(&self) {
        self.canceled.stop();
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled.is_stopped()
    }

    /// The flag [`Set::cancel`] sets, for the walk of the frame in hand.
    pub fn stop(&self) -> &Stop {
        &self.canceled
    }

    /// Count what came of the frame named `name` ([`label`]), and say
    /// where the set stands.
    pub fn record(&self, name: &str, done: &Done) -> Tally {
        let mut t = self.tally.lock().expect("the set's tally");
        match done {
            Done::Exported { left_out, .. } => {
                t.exported += 1;
                let (asks, nobody) = crate::ai::parts_left_out(left_out);
                t.parts.0 += usize::from(asks > 0);
                t.parts.1 += usize::from(nobody > 0);
            }
            Done::Skipped { .. } => t.skipped += 1,
            Done::Canceled => t.canceled += 1,
            Done::Failed { message } => t.failed.push((name.to_string(), message.clone())),
        }
        t.clone()
    }

    pub fn tally(&self) -> Tally {
        self.tally.lock().expect("the set's tally").clone()
    }

    /// Whether frame `index` is the set's last, after which the worker
    /// says the set is finished.
    pub fn is_last(&self, index: usize) -> bool {
        index + 1 >= self.total
    }
}

/// A frame of a set as the set's lines name it: the file's name, or for
/// a version of it the file's stem and the version's name, "IMG_0001
/// (Warm)".
pub fn label(frame: &Frame) -> String {
    label_of(&frame.source, frame.version.as_ref())
}

/// [`label`] of a file and the version it is exported as, none for
/// the file's own.
pub fn label_of(source: &Path, version: Option<&Version>) -> String {
    match version {
        None => file_name(source),
        Some(v) => {
            let stem = source
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("{stem} ({})", v.name)
        }
    }
}

/// What a frame's records for its file say was written there
/// ([`greycard_edit::Exported`]), those of the size the file is now:
/// each file's hash, and the fingerprint of what made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ours {
    pub bytes: u64,
    pub written: Vec<Written>,
}

/// One record's file: its hash, and the fingerprint of what made it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Written {
    pub hash: String,
    pub fingerprint: Option<String>,
}

impl Ours {
    /// The records whose file is the one at `path` now, by its size
    /// and then its bytes' hash, the file read once: none for a file of
    /// another size, one that will not read, or one no record wrote.
    pub fn holding(&self, path: &Path) -> Option<Vec<&Written>> {
        if !sized(path, self.bytes) {
            return None;
        }
        let (_, hash) = hash_file(path).ok()?;
        let held: Vec<_> = self.written.iter().filter(|w| w.hash == hash).collect();
        (!held.is_empty()).then_some(held)
    }
}

/// The exports this process put in frames' own folders, by the name each
/// is under now: proof for a set planned before the one ahead of it was
/// recorded. Kept by the frame and version, and hashed again when asked,
/// as a sidecar's record is.
static LANDED: Mutex<BTreeMap<PathBuf, Landed>> = Mutex::new(BTreeMap::new());

struct Landed {
    source: PathBuf,
    version: Option<String>,
    ours: Ours,
}

/// Note `bytes`, `frame`'s export, as put at `path`. With no
/// fingerprint: what it was made without is not known here, so it is
/// never taken for current.
fn landed(frame: &Frame, path: &Path, bytes: &[u8]) {
    let landed = Landed {
        source: frame.source.clone(),
        version: frame.version.as_ref().map(|v| v.id.clone()),
        ours: Ours {
            bytes: bytes.len() as u64,
            written: vec![Written {
                hash: blake3::hash(bytes).to_hex().to_string(),
                fingerprint: None,
            }],
        },
    };
    let mut all = LANDED.lock().unwrap_or_else(|e| e.into_inner());
    all.insert(path.to_path_buf(), landed);
}

/// The records that prove the file at `path` is `frame`'s export: its
/// sidecar's as the set was planned, or this process's own
/// ([`LANDED`]).
fn proof_of(frame: &Frame, path: &Path) -> Option<Vec<Written>> {
    let beside = frame.ours_beside.iter().find(|(p, _)| p == path);
    let recorded = if path == frame.out {
        frame.ours.as_ref()
    } else {
        beside.map(|(_, ours)| ours)
    };
    let held = |ours: &Ours| Some(ours.holding(path)?.into_iter().cloned().collect());
    recorded.and_then(held).or_else(|| {
        let ours = {
            let all = LANDED.lock().unwrap_or_else(|e| e.into_inner());
            let l = all.get(path)?;
            let version = frame.version.as_ref().map(|v| &v.id);
            (l.source == frame.source && l.version.as_ref() == version).then(|| l.ours.clone())?
        };
        held(&ours)
    })
}

/// Whether one of `held` is a record of the export `fingerprint` is of.
fn wrote<W: std::borrow::Borrow<Written>>(held: &[W], fingerprint: &str) -> bool {
    held.iter()
        .map(|w| w.borrow())
        .any(|w| w.fingerprint.as_deref() == Some(fingerprint))
}

/// Whether a plain file of `bytes` is at `path`: a link is none, as no
/// export of ours makes one.
fn sized(path: &Path, bytes: u64) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == bytes)
}

/// [`Ours`] of `sidecar`'s `version` (none for the file's own line) for
/// the file `out`: its records of that file name with a size and a hash,
/// those of the size the file is now, any of them, whatever its time and
/// whatever folder it was written in, as a folder renamed or copied since
/// keeps its files. Only the
/// size is looked at here, for the window's thread; [`resolve`] hashes
/// the file on the worker's. The window asks before writing over any
/// file this is none for, and a set sends it on each frame, so the two
/// take one answer.
pub fn ours(sidecar: &greycard_edit::Sidecar, version: Option<&str>, out: &Path) -> Option<Ours> {
    let name = out.file_name()?;
    ours_among(sidecar.line(version)?.exports_named(name), out)
}

/// [`ours`] of the records `named` as `out` is.
fn ours_among<'a>(
    named: impl IntoIterator<Item = &'a greycard_edit::Exported>,
    out: &Path,
) -> Option<Ours> {
    let there = std::fs::symlink_metadata(out).ok();
    let bytes = there.filter(|m| m.is_file())?.len();
    // The line's last export is also its state's: one record, once. Each
    // record is looked at once, by a set.
    let mut met = HashSet::new();
    let mut written: Vec<Written> = Vec::new();
    for r in named {
        if let (Some(b), Some(hash)) = (r.bytes, &r.hash)
            && b == bytes
            && met.insert((hash, &r.fingerprint))
        {
            written.push(Written {
                hash: hash.clone(),
                fingerprint: r.fingerprint.clone(),
            });
        }
    }
    (!written.is_empty()).then_some(Ours { bytes, written })
}

/// [`ours`] of the numbered names beside `out` (`X-1.jpg`, `X-2.jpg`)
/// that the line's records name, lowest first, a gap among them or not.
/// The records are gone through once, whatever they name.
pub fn ours_beside(
    sidecar: &greycard_edit::Sidecar,
    version: Option<&str>,
    out: &Path,
) -> Vec<(PathBuf, Ours)> {
    let Some(line) = sidecar.line(version) else {
        return Vec::new();
    };
    let mut numbers: BTreeMap<u32, Vec<&greycard_edit::Exported>> = BTreeMap::new();
    for r in line.all_exports() {
        let number = || {
            let name = Path::new(greycard_edit::file_name_of(&r.file));
            let (_, n) = name.file_stem()?.to_str()?.rsplit_once('-')?;
            let n = n.parse().ok()?;
            let beside = greycard_core::output::numbered(out, n);
            (name_key(Path::new(beside.file_name()?)) == name_key(name)).then_some(n)
        };
        if let Some(n) = number() {
            numbers.entry(n).or_default().push(r);
        }
    }
    numbers
        .into_iter()
        .filter_map(|(n, named)| {
            let path = greycard_core::output::numbered(out, n);
            let ours = ours_among(named, &path)?;
            Some((path, ours))
        })
        .collect()
}

/// What `sidecar`'s `version` says of the file at `out` and of the
/// numbered ones beside the name asked for, for [`Frame::ours`] and
/// [`Frame::ours_beside`]: nothing under Increment, which never asks.
pub fn claims(
    sidecar: &greycard_edit::Sidecar,
    version: Option<&str>,
    out: &Path,
    moved_from: Option<&Path>,
    on_exists: OnExists,
) -> (Option<Ours>, Vec<(PathBuf, Ours)>) {
    if on_exists == OnExists::Increment {
        return (None, Vec::new());
    }
    (
        ours(sidecar, version, out),
        ours_beside(sidecar, version, moved_from.unwrap_or(out)),
    )
}

/// What an export's record knows its file by: the fingerprint of what
/// made it, none when it went without something the edit names; and
/// the size and BLAKE3 of the bytes written, hashed as they went to
/// the disk (`export::encode`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proof {
    pub fingerprint: Option<String>,
    pub bytes: Option<u64>,
    pub hash: Option<String>,
}

impl Proof {
    /// The record of the file `path`, written under `preset` at `at`.
    pub fn record(self, path: &Path, preset: Option<String>, at: u64) -> greycard_edit::Exported {
        greycard_edit::Exported {
            file: path.to_string_lossy().into_owned(),
            preset,
            at,
            fingerprint: self.fingerprint,
            bytes: self.bytes,
            hash: self.hash,
        }
    }
}

/// The size of the file at `path` and the BLAKE3 of its bytes, in hex.
pub fn hash_file(path: &Path) -> std::io::Result<(u64, String)> {
    let mut hasher = blake3::Hasher::new();
    let bytes = std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok((bytes, hasher.finalize().to_hex().to_string()))
}

/// What the set's policy makes of frame's name at the moment of
/// writing, with a name [`named`] moved off a file on disk told as
/// the policy tells a name taken then: the file was there already and
/// this one is written beside it.
///
/// Under [`OnExists::OverwriteIfChanged`] a file there is passed over
/// only when a record of the frame's wrote it ([`Ours`], by its hash)
/// with `fingerprint`, this export's; one a record wrote otherwise,
/// an earlier state's, is written over in place. One no record wrote
/// is another's: written over where the user was asked about it and
/// said so ([`Set::over`]), and otherwise beside, never over and never
/// passed over. Beside is where the frame's export went before, when a
/// record proves it is there still ([`Set::aside_before`]), so a run
/// again adds no copy; else as Increment writes. Keep both, answered
/// for the file, always writes as Increment does: a new file each time.
///
/// In the frame's own folder ([`Set::minds`]) Overwrite and Skip ask the
/// records too, and answer only for a file one of them wrote: the
/// camera's JPEG, another frame's export, and an export of ours another
/// program saved over since all stay, whatever is in them, and no answer
/// changes that.
///
/// A name beside is never one planned for or taken by another frame of
/// the set ([`Set::plan`]), and is held from then on: asked once a frame.
pub fn resolve(set: &Set, frame: &Frame, fingerprint: &str) -> Resolved {
    // Keep both, answered for this file.
    let beside = set.beside.contains(&frame.out);
    let own = set.minds(frame);
    let resolved = match set.on_exists {
        _ if beside => set.aside(frame),
        OnExists::Increment => set.aside(frame),
        policy if (own || policy == OnExists::OverwriteIfChanged) && occupied(&frame.out) => {
            if let Some(held) = proof_of(frame, &frame.out) {
                match policy {
                    OnExists::OverwriteIfChanged => {
                        policy.resolve_for(&frame.out, wrote(&held, fingerprint))
                    }
                    policy => policy.resolve(&frame.out),
                }
            } else if !own && set.over.contains(&frame.out) {
                Resolved::Replaced(frame.out.clone())
            } else {
                tracing::info!(
                    "{}: not a file its records wrote; left as it is",
                    frame.out.display()
                );
                set.aside_before(frame, fingerprint)
                    .unwrap_or_else(|| set.aside(frame))
            }
        }
        policy => policy.resolve(&frame.out),
    };
    match (resolved, &frame.moved_from) {
        (Resolved::Free(path), Some(asked)) => Resolved::Renamed {
            path,
            asked: asked.clone(),
        },
        (resolved, _) => resolved,
    }
}

/// `bytes`, the frame's export, put where `resolved` says ([`resolve`]),
/// and where that came to be. The name was chosen before the frame was
/// developed: a file that came there since, or in place of the frame's
/// own that was to be written over, is not the one it was chosen for.
/// It stays, and the policy is asked again with it there: another name,
/// passed over, or, under Overwrite and outside the frame's own folder,
/// written over after all.
pub(crate) fn put(
    set: &Set,
    frame: &Frame,
    fingerprint: &str,
    mut resolved: Resolved,
    bytes: &[u8],
) -> Result<Resolved, String> {
    // More names lost one after another than any program takes by chance.
    let mut tries = 100;
    loop {
        let Some(path) = resolved.path().map(Path::to_path_buf) else {
            return Ok(resolved);
        };
        let still_ours = || proof_of(frame, &path).is_some();
        let proved = set.minds(frame)
            || (set.on_exists == OnExists::OverwriteIfChanged && !set.over.contains(&path));
        let onto = match &resolved {
            Resolved::Replaced(_) if proved => Onto::If(&still_ours),
            Resolved::Replaced(_) => Onto::Any,
            _ => Onto::Nothing,
        };
        match land(&path, bytes, onto) {
            Ok(()) => {
                if set.minds(frame) {
                    landed(frame, &path, bytes);
                }
                return Ok(resolved);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries > 0 => {
                tries -= 1;
                tracing::info!(
                    "{}: another file came there while the frame was developed",
                    path.display()
                );
                resolved = resolve(set, frame, fingerprint);
            }
            Err(e) => return Err(format!("writing {}: {e}", path.display())),
        }
    }
}

/// `path` as a case-blind file system compares it.
fn name_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The folder `path` is in, the one we are in said as `.`.
fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// Whether `out` is in the folder of the frame `source`.
fn in_own_folder(source: &Path, out: &Path) -> bool {
    same_file(folder_of(source), folder_of(out))
}

/// Whether something has the name `path` in a frame's own folder, by the
/// file system's own account of what one name is. The camera's `X.JPG`
/// takes `X.jpg` where the file system would hold both too, as the two
/// are one name once copied to a Mac or to Windows.
fn there(path: &Path) -> bool {
    occupied(path)
        || path
            .extension()
            .is_some_and(|e| occupied(&path.with_extension(e.to_ascii_uppercase())))
}

/// What [`named_as`] is told of a frame whose name is taken.
pub struct Known<'a> {
    /// The frame's sidecar, for its records.
    pub sidecar: Cow<'a, Sidecar>,
    /// The id of the version it is, none for the file's own line.
    pub version: Option<String>,
    /// Whether sidecars are read, and so those beside it too
    /// ([`Others`]).
    pub read: bool,
}

/// The names one sidecar speaks for, gathered once however many names
/// are asked about: the file names its lines' records hold, and what its
/// versions' names add to its stem, each as [`name_key`] has it and with
/// the line that says so.
#[derive(Default)]
struct Spoken {
    /// Each line by its version's id, none for the file's own.
    lines: HashMap<Option<String>, usize>,
    recorded: HashMap<String, Speaker>,
    called: HashMap<String, Speaker>,
}

/// Who says a name: one line, or more than one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Speaker {
    Line(usize),
    Several,
}

impl Spoken {
    fn of(sidecar: &Sidecar) -> Self {
        fn say(names: &mut HashMap<String, Speaker>, name: String, line: usize) {
            names
                .entry(name)
                .and_modify(|s| {
                    if *s != Speaker::Line(line) {
                        *s = Speaker::Several;
                    }
                })
                .or_insert(Speaker::Line(line));
        }
        let mut spoken = Self::default();
        let versions = sidecar
            .versions
            .iter()
            .map(|v| (Some(v.id.clone()), Some(v.name.as_str()), &v.line));
        for (id, called, line) in std::iter::once((None, None, &sidecar.line)).chain(versions) {
            let next = spoken.lines.len();
            let at = *spoken.lines.entry(id).or_insert(next);
            for r in line.all_exports() {
                let name = greycard_edit::file_name_of(&r.file).to_lowercase();
                say(&mut spoken.recorded, name, at);
            }
            let called = called.map(safe).filter(|c| !c.is_empty());
            if let Some(called) = called {
                say(&mut spoken.called, called.to_lowercase(), at);
            }
        }
        spoken
    }

    /// Whether a line but the one of `skip` has a record of the file
    /// `name`, or is a version whose name makes `key` of `stem`
    /// ([`version_stem`]); all three as [`name_key`] has them.
    fn speaks(&self, name: &str, key: &str, stem: &str, skip: Option<Option<&str>>) -> bool {
        let skip = skip.and_then(|id| self.lines.get(&id.map(str::to_string)));
        let said = |by: Option<&Speaker>| match by {
            Some(Speaker::Line(line)) => skip != Some(line),
            Some(Speaker::Several) => true,
            None => false,
        };
        said(self.recorded.get(name))
            || key
                .strip_prefix(stem)
                .and_then(|rest| rest.strip_prefix('-'))
                .is_some_and(|called| said(self.called.get(called)))
    }
}

/// The raws of a frame's own folder and what their sidecars say, for the
/// numbered names an export moved aside may not take: another raw's own,
/// another version's, or one an export of theirs was recorded under, in
/// any folder and there now or not: a recorded path is compared as words,
/// by its file name, and never looked up. A name taken by mistake loses nothing (only a
/// record's own bytes are ever written over): this is what keeps
/// `X-1.jpg` for `X-1.CR3`.
struct Others {
    /// The raws of each stem, as [`name_key`] has it.
    raws: HashMap<String, Vec<PathBuf>>,
    /// Whether sidecars are read at all.
    read: bool,
    /// What each raw's sidecar on the disk says.
    spoken: RefCell<HashMap<PathBuf, Option<Rc<Spoken>>>>,
    /// What the sidecar a caller has of a source says.
    own: RefCell<HashMap<PathBuf, Rc<Spoken>>>,
}

impl Others {
    /// Those of the folder `path` is in; none for one that will not list.
    fn beside(path: &Path, read: bool) -> Self {
        let mut raws: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for raw in std::fs::read_dir(folder_of(path))
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| greycard_core::decode::is_raw_path(p))
        {
            if let Some(stem) = raw.file_stem() {
                raws.entry(name_key(Path::new(stem))).or_default().push(raw);
            }
        }
        Self {
            raws,
            read,
            spoken: RefCell::default(),
            own: RefCell::default(),
        }
    }

    /// Whether a raw of the stem `stem` is here.
    fn has_raw(&self, stem: &str) -> bool {
        self.raws.contains_key(&name_key(Path::new(stem)))
    }

    fn spoken(&self, raw: &Path) -> Option<Rc<Spoken>> {
        if !self.read {
            return None;
        }
        let mut read = self.spoken.borrow_mut();
        read.entry(raw.to_path_buf())
            .or_insert_with(|| {
                let sidecar = Sidecar::load_as_file(raw).ok().flatten();
                sidecar.map(|s| Rc::new(Spoken::of(&s)))
            })
            .clone()
    }

    /// Whether the numbered name `path` is spoken for by any but the
    /// `version` of `source` it would be for. `own` is that frame's
    /// sidecar and stem where the caller has them, read here otherwise.
    fn have(
        &self,
        path: &Path,
        source: &Path,
        version: Option<&str>,
        own: Option<(&Sidecar, &str)>,
    ) -> bool {
        let (Some(name), Some(stem)) = (path.file_name(), path.file_stem()) else {
            return false;
        };
        let (name, key) = (name_key(Path::new(name)), name_key(Path::new(stem)));
        let of_its_own = match own {
            Some((sidecar, stem)) => {
                let mut read = self.own.borrow_mut();
                let spoken = read
                    .entry(source.to_path_buf())
                    .or_insert_with(|| Rc::new(Spoken::of(sidecar)));
                spoken.speaks(&name, &key, &stem.to_lowercase(), Some(version))
            }
            None => self.spoken(source).is_some_and(|s| {
                let stem = source.file_stem().unwrap_or_default();
                s.speaks(&name, &key, &name_key(Path::new(stem)), Some(version))
            }),
        };
        if of_its_own {
            return true;
        }
        let but_the_source = |stem: &str| {
            let raws = self.raws.get(stem).into_iter().flatten();
            raws.filter(|raw| raw.file_name() != source.file_name())
        };
        // A raw of that very stem, or one the stem goes on from after a
        // dash whose sidecar says it.
        but_the_source(&key).next().is_some()
            || key.match_indices('-').any(|(at, _)| {
                let stem = &key[..at];
                but_the_source(stem).any(|raw| {
                    self.spoken(raw)
                        .is_some_and(|s| s.speaks(&name, &key, stem, None))
                })
            })
    }
}

/// Where each frame of a set goes in `folder`: its own name with the
/// format's extension. Without a folder, each goes into `sub` under its
/// own file's folder by that name, or with no `sub` either beside its own
/// file. Two frames of one name (a raw and its camera
/// JPEG) are told apart as the policy would tell them, `-1` on the
/// second (`-2` on a third), so neither writes over the other whatever the policy says;
/// the names are compared as a case-blind file system compares them.
///
/// In a frame's own folder a file there keeps its name under every
/// policy unless a record of the frame's (`known`) says it wrote one of
/// that name and size: the export goes where a record says it went
/// before, else to the next number nobody else's export has or would
/// have ([`Others`]), and the camera's file is never offered to be
/// written over. The bytes are the worker's to hash ([`resolve`]).
///
/// A JPEG with no packet (Metadata None) of a raw's very stem is named
/// `.greycard` there: listed, moved, and deleted by name, it would be
/// taken for the raw's own camera JPEG (`greycard_library::pairs`).
pub fn names(
    sources: &[PathBuf],
    folder: Option<&Path>,
    sub: Option<&Path>,
    format: Format,
    on_exists: OnExists,
) -> Vec<PathBuf> {
    named(sources, folder, sub, format, on_exists)
        .into_iter()
        .map(|(path, _)| path)
        .collect()
}

/// [`names`], and with each the name it was moved off when a file
/// already on disk (under Increment) took it, so the export can say
/// "was there already" for it as it does for a single file.
pub fn named(
    sources: &[PathBuf],
    folder: Option<&Path>,
    sub: Option<&Path>,
    format: Format,
    on_exists: OnExists,
) -> Vec<(PathBuf, Option<PathBuf>)> {
    let sources: Vec<(PathBuf, Option<String>)> =
        sources.iter().map(|s| (s.clone(), None)).collect();
    named_of(&sources, folder, sub, format, on_exists)
}

/// The stem a version's export takes: `<stem>-<name>`, the name made
/// file-safe the way an import's name is ([`crate::naming::safe`]:
/// slashes, colons, quotes and control characters to `_`, whitespace
/// trimmed), and a name with nothing left in it falling back to
/// `v<N>`, `N` the position given. Version 0 never comes here: its
/// stem is the file's.
///
/// Each half may be as long as a name goes, so together they are cut to
/// [`LONGEST`]: the longer gives way, and neither to less than about
/// half the room, so the version is still told by its name.
///
/// Virtual copies part 4: to build. The tests below say what it does.
pub fn version_stem(stem: &str, name: &str, position: usize) -> String {
    let safe_postfix = safe(name);

    let tail = if safe_postfix.is_empty() {
        format!("v{position}")
    } else {
        safe_postfix
    };

    let room = LONGEST - 1;
    let tail = up_to(&tail, room.saturating_sub(stem.len()).max(room / 2));
    let stem = up_to(stem, room - tail.len());
    format!("{stem}-{tail}")
}

/// The start of `text`, `most` bytes of it or less, cut on a
/// character's edge.
fn up_to(text: &str, most: usize) -> &str {
    let mut cut = most.min(text.len());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    &text[..cut]
}

/// A set's frames as [`named_of`] takes them: each frame's file and
/// the name of its version, none for the file's own line.
pub fn sources_of(frames: &[Frame]) -> Vec<(PathBuf, Option<String>)> {
    frames
        .iter()
        .map(|f| (f.source.clone(), f.version.as_ref().map(|v| v.name.clone())))
        .collect()
}

/// [`named`] for sources that may each be a version of their file: the
/// version's name joins the stem through [`version_stem`] before the
/// extension, the infix and the numbering, so `IMG_0001-Warm.jpg`, and
/// `IMG_0001-Warm-1.jpg` under Increment, exactly as the file's own
/// export would. Every
/// name of the set is taken before any is numbered, so a version
/// named "1" and the original's Increment sort themselves out.
pub fn named_of(
    sources: &[(PathBuf, Option<String>)],
    folder: Option<&Path>,
    sub: Option<&Path>,
    format: Format,
    on_exists: OnExists,
) -> Vec<(PathBuf, Option<PathBuf>)> {
    let settings = Settings {
        format,
        ..Settings::default()
    };
    named_as(sources, &[], folder, sub, &settings, on_exists, &|_| None)
}

/// [`named_of`] under the sheet's `settings`, with each frame's stem
/// given, as its Name pattern fills it, in place of its file's; a frame `stems` does not
/// reach takes its file's. The version, the infix, and the numbering
/// go on it as on the file's own, so two frames the pattern names
/// alike are told apart as a raw and its camera JPEG are. `known` is
/// asked only for a frame whose name in its own folder is taken.
pub fn named_as<'a>(
    sources: &[(PathBuf, Option<String>)],
    stems: &[String],
    folder: Option<&Path>,
    sub: Option<&Path>,
    settings: &Settings,
    on_exists: OnExists,
    known: &dyn Fn(usize) -> Option<Known<'a>>,
) -> Vec<(PathBuf, Option<PathBuf>)> {
    // Every source of the set is taken before any name is given: a
    // frame's export must never land on another frame's file (a raw's
    // `X.jpg` on the camera's `X.JPG`, which a case-blind file system
    // holds as one), or that frame would be read back from the export.
    let mut taken: HashSet<String> = sources.iter().map(|(s, _)| name_key(s)).collect();
    // [`same_file`] of a name and any source, each source asked of the
    // file system once a set and only when something has the name.
    let folded: HashSet<Vec<String>> = sources.iter().map(|(s, _)| folded(s)).collect();
    let on_disk = std::cell::OnceCell::<HashSet<PathBuf>>::new();
    let a_source = |path: &Path| {
        folded.contains(&self::folded(path))
            || path.canonicalize().is_ok_and(|path| {
                let all = || sources.iter().filter_map(|(s, _)| s.canonicalize().ok());
                on_disk.get_or_init(|| all().collect()).contains(&path)
            })
    };
    // Under Increment a file already there is taken too, so a pair
    // sharing a name goes to the next two free ones (`X-1`, `X-2`)
    // rather than the second hunting past the first on its own.
    // Overwrite and Skip leave the name to the policy.
    let claimed =
        |path: &Path, taken: &HashSet<String>| taken.contains(&name_key(path)) || a_source(path);
    // A JPEG the camera's would be told from by nothing in it.
    let unmarked = settings.metadata == Metadata::None && settings.format == Format::Jpeg;
    let mut listed: HashMap<PathBuf, Rc<Others>> = HashMap::new();
    // Where the search for a number goes on for each name asked for: a
    // name the set or the disk has is not free again within the set, so
    // frames of one name each begin where the last left off. Apart for
    // the frames beside their own files, which mind more names.
    let mut numbers: HashMap<PathBuf, Numbers> = HashMap::new();
    let mut numbers_beside: HashMap<PathBuf, u32> = HashMap::new();
    // A folder chosen that is a frame's own is beside it all the same.
    // Asked once a folder of the set, not a frame, since the file system
    // is asked: keyed by the frame's folder and the one it goes into.
    let mut own_chosen: HashMap<(PathBuf, PathBuf), bool> = Default::default();
    let mut is_own = |own: PathBuf, into: &Path| {
        *own_chosen
            .entry((own, into.to_path_buf()))
            .or_insert_with_key(|(own, into)| same_file(into, own))
    };
    sources
        .iter()
        .enumerate()
        .map(|(position, (source, version))| {
            let raw_stem = stems.get(position).cloned().unwrap_or_else(|| {
                source
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "export".into())
            });
            let (rel_dirs, file_stem) = match raw_stem.rsplit_once('/') {
                Some((dirs, name)) => (dirs, name.to_string()),
                None => ("", raw_stem),
            };
            // Virtual copies part 4: a version's name joins the stem
            // here, before the infix and the numbering below.
            let frame_stem = file_stem.clone();
            let file_stem = match version {
                Some(name) => version_stem(&file_stem, name, position),
                None => file_stem,
            };
            let ext = settings.format.extension();
            let own = || folder_of(source).to_path_buf();
            let (mut folder, beside) = match (folder, sub) {
                (Some(f), None) => (f.to_path_buf(), is_own(own(), f)),
                // Inside the chosen folder, which may itself be where the
                // frames are.
                (Some(f), Some(sub)) => {
                    let into = f.join(sub);
                    let beside = is_own(own(), &into);
                    (into, beside)
                }
                (None, Some(sub)) => (own().join(sub), false),
                (None, None) => (own(), true),
            };
            // The pattern's folders go under the destination; where they
            // lead back into a frame's own folder (a library sorted as
            // the pattern sorts), the frame is beside its camera JPEG
            // all the same.
            let beside = if rel_dirs.is_empty() {
                beside
            } else {
                folder.extend(rel_dirs.split('/'));
                is_own(own(), &folder)
            };
            let mut base = folder.join(format!("{file_stem}.{ext}"));
            if !beside {
                let from = numbers.entry(base.clone()).or_default();
                let path = loop {
                    let path = match from.next {
                        0 => base.clone(),
                        n => greycard_core::output::numbered(&base, n),
                    };
                    let there = on_exists == OnExists::Increment && occupied(&path);
                    if !there && !claimed(&path, &taken) {
                        break path;
                    }
                    from.moved |= there;
                    from.next += 1;
                };
                let moved = from.moved;
                taken.insert(name_key(&path));
                return (path, moved.then_some(base));
            }
            let free = |base: &Path| !there(base) && !claimed(base, &taken);
            let said = if unmarked || !free(&base) {
                known(position)
            } else {
                None
            };
            let read = said.as_ref().is_some_and(|k| k.read);
            let said = said
                .as_ref()
                .map(|k| (k.sidecar.as_ref(), k.version.as_deref()));
            let mut others = || {
                listed
                    .entry(folder.clone())
                    .or_insert_with(|| Rc::new(Others::beside(&folder.join("x"), read)))
                    .clone()
            };
            let of_a_raw = |others: &mut dyn FnMut() -> Rc<Others>| {
                (greycard_core::decode::is_raw_path(source)
                    && source
                        .file_stem()
                        .is_some_and(|s| name_key(Path::new(s)) == name_key(Path::new(&file_stem))))
                    || others().has_raw(&file_stem)
            };
            if unmarked && of_a_raw(&mut others) {
                base = folder.join(format!("{file_stem}.greycard.{ext}"));
            }
            let (ours, ours_beside) = said.map_or((None, Vec::new()), |(sidecar, version)| {
                claims(sidecar, version, &base, None, on_exists)
            });
            let taken_there = there(&base);
            let path = if free(&base) || (ours.is_some() && !claimed(&base, &taken)) {
                base.clone()
            } else if let Some((again, _)) =
                ours_beside.into_iter().find(|(p, _)| !claimed(p, &taken))
            {
                again
            } else {
                let others = others();
                let version = said.and_then(|(_, v)| v);
                let own = said.map(|(s, _)| (s, frame_stem.as_str()));
                let gone = |p: &Path| claimed(p, &taken) || there(p);
                let from = numbers_beside.entry(base.clone()).or_insert(1);
                while *from <= greycard_core::output::LAST_NUMBER
                    && gone(&greycard_core::output::numbered(&base, *from))
                {
                    *from += 1;
                }
                greycard_core::output::free_name_from(&base, *from, |p| {
                    others.have(p, source, version, own) || gone(p)
                })
                .unwrap_or_else(|| base.clone())
            };
            let moved = taken_there && path != base;
            taken.insert(name_key(&path));
            (path, moved.then_some(base))
        })
        .collect()
}

/// Where a search for a name's free number stands ([`named_as`]).
#[derive(Default)]
struct Numbers {
    /// The first number not known taken, 0 for the name as it is.
    next: u32,
    /// Whether a file on the disk had one of those passed over.
    moved: bool,
}

/// Whether two paths name one file: the same path in any case and
/// with either separator Windows takes, or, when both are there, the
/// same file by the file system's own account.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(test)]
    LOOKED_UP.with_borrow_mut(|l| l.extend([a.to_path_buf(), b.to_path_buf()]));
    if folded(a) == folded(b) {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// `path`'s parts as [`same_file`] compares them, words alone.
fn folded(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

#[cfg(test)]
thread_local! {
    /// The paths [`same_file`] was given, for the test that none came out
    /// of a record.
    static LOOKED_UP: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// "1 frame", "3 frames".
pub fn frames(n: usize) -> String {
    format!("{n} frame{}", if n == 1 { "" } else { "s" })
}

/// The status line while frame `index` (from zero) is being written.
pub fn progress_line(index: usize, total: usize, name: &str) -> String {
    format!("exporting {} of {total}: {name}", index + 1)
}

/// Where a set's frames go, in words: "to FOLDER", "into SUB beside
/// their files" or "beside their files".
pub fn place(folder: Option<&Path>, sub: Option<&Path>) -> String {
    match (folder, sub) {
        (Some(f), Some(sub)) => format!("to {}", f.join(sub).display()),
        (Some(f), None) => format!("to {}", f.display()),
        (None, Some(sub)) => format!("into {} beside their files", sub.display()),
        (None, None) => "beside their files".into(),
    }
}

/// The status line once the set is done with: how many were written,
/// where (`place`), and what did not go: a lone failure with its
/// reason, more of them by their count.
pub fn finished_line(tally: &Tally, total: usize, place: &str, seconds: f64) -> String {
    let mut s = finished_counts(tally, total, place, seconds);
    match tally.failed.as_slice() {
        [] => {}
        [(name, why)] => s.push_str(&format!(" ({name}: {why})")),
        _ => s.push_str(" (see the log)"),
    }
    s
}

/// [`finished_line`] with the failures as a count alone, for a place
/// that lists each one under it.
pub fn finished_counts(tally: &Tally, total: usize, place: &str, seconds: f64) -> String {
    let mut s = if tally.canceled > 0 {
        format!("export stopped: {} of {total} exported", tally.exported)
    } else {
        format!("exported {}", frames(tally.exported))
    };
    if !place.is_empty() {
        s.push(' ');
        s.push_str(place);
    }
    s.push_str(&format!(" in {seconds:.1} s"));
    if tally.skipped > 0 {
        s.push_str(&format!(", {} skipped (there already)", tally.skipped));
    }
    s.push_str(&crate::ai::parts_words(true, tally.parts));
    if !tally.failed.is_empty() {
        s.push_str(&format!(", {} failed", tally.failed.len()));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frame `index` of `set` run through `work` unless the set has been
    /// canceled, what came of it recorded, and whether the set is done:
    /// what the worker does of a frame taken off the queue, with the
    /// engine behind `work` (`worker::writer`).
    fn step(set: &Set, index: usize, name: &str, work: impl FnOnce() -> Done) -> (Done, bool) {
        let done = if set.is_canceled() {
            Done::Canceled
        } else {
            work()
        };
        set.record(name, &done);
        (done, set.is_last(index))
    }

    fn set(total: usize) -> Set {
        Set::new(
            total,
            Some(PathBuf::from("out")),
            Settings::default(),
            OnExists::Increment,
        )
    }

    fn sources(n: usize) -> Vec<PathBuf> {
        (0..n)
            .map(|i| PathBuf::from(format!("shoot/IMG_{i:04}.CR3")))
            .collect()
    }

    /// Five frames, the cancel pressed while the third is in hand: the
    /// third is finished, the last two are passed over, the set is
    /// said to be done once, at the last, and the frames run in order.
    #[test]
    fn a_cancel_finishes_the_frame_in_hand_and_passes_over_the_rest() {
        let s = set(5);
        let files = sources(5);
        let mut ran = Vec::new();
        let mut finished = Vec::new();
        let mut results = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let (done, last) = step(&s, i, &file_name(f), || {
                ran.push(i);
                if i == 2 {
                    // Pressed while this one is being written.
                    s.cancel();
                }
                Done::Exported {
                    path: PathBuf::from(format!("out/{i}.jpg")),
                    seconds: 0.1,
                    note: None,
                    left_out: Vec::new(),
                    proof: Default::default(),
                }
            });
            results.push(done);
            if last {
                finished.push(i);
            }
        }
        assert_eq!(ran, vec![0, 1, 2]);
        assert_eq!(finished, vec![4]);
        assert!(matches!(results[2], Done::Exported { .. }));
        assert_eq!(results[3], Done::Canceled);
        assert_eq!(results[4], Done::Canceled);
        let t = s.tally();
        assert_eq!((t.exported, t.canceled, t.skipped), (3, 2, 0));
        assert!(t.failed.is_empty());
        let line = finished_line(&t, 5, &s.place(), 3.0);
        assert!(
            line.starts_with("export stopped: 3 of 5 exported"),
            "{line}"
        );
    }

    /// A frame that fails is counted and named, and the rest go.
    #[test]
    fn a_failure_is_counted_and_the_rest_are_exported() {
        let s = set(4);
        let files = sources(4);
        for (i, f) in files.iter().enumerate() {
            step(&s, i, &file_name(f), || {
                if i == 1 || i == 3 {
                    Done::Failed {
                        message: "not a raw".into(),
                    }
                } else {
                    Done::Exported {
                        path: PathBuf::from("x.jpg"),
                        seconds: 0.0,
                        note: None,
                        left_out: Vec::new(),
                        proof: Default::default(),
                    }
                }
            });
        }
        let t = s.tally();
        assert_eq!(t.exported, 2);
        assert_eq!(
            t.failed,
            vec![
                ("IMG_0001.CR3".to_string(), "not a raw".to_string()),
                ("IMG_0003.CR3".to_string(), "not a raw".to_string()),
            ]
        );
        let line = finished_line(&t, 4, &place(Some(Path::new("/tmp/out")), None), 2.5);
        assert_eq!(
            line,
            "exported 2 frames to /tmp/out in 2.5 s, 2 failed (see the log)"
        );
        assert_eq!(
            finished_counts(&t, 4, &place(Some(Path::new("/tmp/out")), None), 2.5),
            "exported 2 frames to /tmp/out in 2.5 s, 2 failed"
        );
        // One failure is said in full.
        let one = Tally {
            exported: 4,
            failed: vec![("IMG_0009.CR3".into(), "no such file".into())],
            ..Tally::default()
        };
        assert_eq!(
            finished_line(&one, 5, &place(None, None), 1.0),
            "exported 4 frames beside their files in 1.0 s, 1 failed (IMG_0009.CR3: no such file)"
        );
        assert_eq!(
            progress_line(2, 5, "5M0A3021.jpg"),
            "exporting 3 of 5: 5M0A3021.jpg"
        );
    }

    /// A stem given for each frame stands for its file's, and two the
    /// pattern names alike are numbered as a pair of one name is.
    #[test]
    fn a_stem_given_names_the_frame_and_a_collision_is_numbered() {
        let folder = Path::new("out");
        let sources: Vec<(PathBuf, Option<String>)> = vec![
            (PathBuf::from("a/IMG_1.CR3"), None),
            (PathBuf::from("a/IMG_2.CR3"), Some("Warm".into())),
            (PathBuf::from("a/IMG_3.CR3"), None),
            (PathBuf::from("a/IMG_4.CR3"), None),
        ];
        let stems = ["trip".to_string(), "trip".into(), "trip".into()];
        let got: Vec<PathBuf> = named_as(
            &sources,
            &stems,
            Some(folder),
            None,
            &Settings::default(),
            OnExists::Overwrite,
            &|_| None,
        )
        .into_iter()
        .map(|(p, _)| p)
        .collect();
        assert_eq!(
            got,
            vec![
                folder.join("trip.jpg"),
                folder.join("trip-Warm.jpg"),
                folder.join("trip-1.jpg"),
                // Past the stems given: the file's own.
                folder.join("IMG_4.jpg"),
            ]
        );
    }

    #[test]
    fn a_set_s_names_never_meet_each_other_or_their_sources() {
        let folder = Path::new("out");
        let files = vec![
            PathBuf::from("a/IMG_1.CR3"),
            PathBuf::from("a/IMG_1.jpg"),
            PathBuf::from("b/img_1.CR3"),
            PathBuf::from("a/IMG_2.CR3"),
        ];
        let got = names(
            &files,
            Some(folder),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(
            got,
            vec![
                folder.join("IMG_1.jpg"),
                folder.join("IMG_1-1.jpg"),
                folder.join("img_1-2.jpg"),
                folder.join("IMG_2.jpg"),
            ]
        );
        // A JPEG into its own folder as a JPEG is not written over.
        let a = Path::new("a");
        let own = names(
            &[a.join("IMG_3.JPG")],
            Some(a),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(own, vec![a.join("IMG_3-1.jpg")]);
        let tiff = names(
            &[a.join("IMG_3.JPG")],
            Some(a),
            None,
            Format::Tiff,
            OnExists::Increment,
        );
        assert_eq!(tiff, vec![a.join("IMG_3.tif")]);
        // A raw and the camera's JPEG beside it, both of the set.
        let pair = names(
            &[a.join("X.CR3"), a.join("X.jpg")],
            Some(a),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(pair, vec![a.join("X-1.jpg"), a.join("X-2.jpg")]);
        // The same in any case: one file on macOS and Windows.
        let upper = names(
            &[a.join("A.CR3"), a.join("A.JPG")],
            Some(a),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(upper, vec![a.join("A-1.jpg"), a.join("A-2.jpg")]);
        // Into another folder, the frame's own name.
        let other = names(
            &[a.join("X.CR3")],
            Some(Path::new("b")),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(other, vec![Path::new("b").join("X.jpg")]);
        // An export from before, with `.greycard` in its name, is a
        // source as any other.
        let beside = names(
            &[a.join("X.CR3"), a.join("X.greycard.jpg")],
            None,
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(beside, vec![a.join("X.jpg"), a.join("X.greycard-1.jpg")]);
        // No folder: each beside its own, a raw and its JPEG apart.
        let beside = names(
            &[a.join("IMG_4.CR3"), a.join("IMG_4.JPG")],
            None,
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(beside, vec![a.join("IMG_4-1.jpg"), a.join("IMG_4-2.jpg")]);
    }

    #[test]
    fn a_subfolder_takes_each_frame_s_own_name_under_its_own_folder() {
        let (a, b, sub) = (Path::new("a"), Path::new("b"), Path::new("export"));
        let got = names(
            &[
                a.join("IMG_1.CR3"),
                b.join("IMG_2.CR3"),
                a.join("IMG_1.JPG"),
            ],
            None,
            Some(sub),
            Format::Jpeg,
            OnExists::Increment,
        );
        // Two of one name in one subfolder are still told apart.
        assert_eq!(
            got,
            vec![
                a.join("export/IMG_1.jpg"),
                b.join("export/IMG_2.jpg"),
                a.join("export/IMG_1-1.jpg"),
            ]
        );
        // A camera's own `-0042` is a name, not a counter: three
        // frames of one such name become `-1` and `-2`, never `DSC-0043`.
        let cam = names(
            &[
                a.join("DSC-0042.CR3"),
                a.join("DSC-0042.JPG"),
                a.join("DSC-0042.DNG"),
            ],
            None,
            Some(sub),
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(
            cam,
            vec![
                a.join("export/DSC-0042.jpg"),
                a.join("export/DSC-0042-1.jpg"),
                a.join("export/DSC-0042-2.jpg"),
            ]
        );
        // With a chosen folder, the subfolder is inside it.
        let chosen = names(
            &[a.join("IMG_1.CR3")],
            Some(b),
            Some(sub),
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(chosen, vec![b.join("export/IMG_1.jpg")]);
        assert_eq!(place(None, Some(sub)), "into export beside their files");
        assert_eq!(
            place(Some(b), Some(sub)),
            format!("to {}", b.join("export").display())
        );
    }

    /// A High Res Shot's merge and its single frame into one folder:
    /// the second numbered under every policy, so neither is lost.
    #[test]
    fn a_high_res_shot_and_its_single_frame_export_to_two_names() {
        let (a, out) = (Path::new("a"), Path::new("out"));
        for policy in [OnExists::Increment, OnExists::Overwrite, OnExists::Skip] {
            let got = names(
                &[a.join("P1.ORF"), a.join("P1.ORI")],
                Some(out),
                None,
                Format::Jpeg,
                policy,
            );
            assert_eq!(got, vec![out.join("P1.jpg"), out.join("P1-1.jpg")]);
        }
    }

    #[test]
    fn a_pair_re_exported_goes_to_the_next_free_names_not_a_name_hunting_a_name() {
        let dir = std::env::temp_dir().join(format!("greycard-names-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let pair = [dir.join("X.CR3"), dir.join("X.jpg")];
        let touch = |p: PathBuf| std::fs::write(p, b"").unwrap();
        // An earlier export left `X.jpg` there: the pair takes the
        // next two free names.
        touch(out.join("X.jpg"));
        let first = names(&pair, Some(&out), None, Format::Jpeg, OnExists::Increment);
        assert_eq!(first, vec![out.join("X-1.jpg"), out.join("X-2.jpg")]);
        for p in first {
            touch(p);
        }
        // Again, with those on disk: the next two, never `X-1-1`.
        let again = names(&pair, Some(&out), None, Format::Jpeg, OnExists::Increment);
        assert_eq!(again, vec![out.join("X-3.jpg"), out.join("X-4.jpg")]);
        // Overwrite and Skip leave what is on disk to the policy.
        for policy in [OnExists::Overwrite, OnExists::Skip] {
            let got = names(&pair, Some(&out), None, Format::Jpeg, policy);
            assert_eq!(got, vec![out.join("X.jpg"), out.join("X-1.jpg")]);
        }
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_name_moved_off_a_file_on_disk_says_what_it_was_moved_from() {
        let dir = std::env::temp_dir().join(format!("greycard-moved-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("X.jpg"), b"").unwrap();
        let sources = [dir.join("X.CR3"), dir.join("Y.CR3"), dir.join("X.jpg")];
        let got = named(
            &sources,
            Some(&out),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(
            got,
            vec![
                (out.join("X-1.jpg"), Some(out.join("X.jpg"))),
                (out.join("Y.jpg"), None),
                // The camera's JPEG, a source: its name is X.jpg too.
                (out.join("X-2.jpg"), Some(out.join("X.jpg"))),
            ]
        );
        // With nothing on disk, nothing is said; the in-set `-1` is quiet.
        let quiet = named(
            &sources[..1],
            Some(&dir.join("none")),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(quiet[0].1, None);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_moved_name_is_told_as_a_name_taken() {
        let dir = std::env::temp_dir().join(format!("greycard-told-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let set = Set::new(
            1,
            Some(dir.to_path_buf()),
            Settings::default(),
            OnExists::Increment,
        );
        let frame = Frame {
            version: None,
            source: dir.join("X.CR3"),
            edit: Edit::default(),
            turn: 0,
            time_shift: 0,
            said: Default::default(),
            read_position: false,
            seed_blend: false,
            ours: None,
            ours_beside: Vec::new(),
            out: dir.join("X-1.jpg"),
            moved_from: Some(dir.join("X.jpg")),
        };
        let told = resolve(&set, &frame, "");
        assert_eq!(
            told.note().as_deref(),
            Some("X.jpg was there already: wrote X-1.jpg")
        );
        let plain = Frame {
            moved_from: None,
            ..frame
        };
        assert_eq!(resolve(&set, &plain, "").note(), None);
        crate::testing::remove_dir_retry(&dir);
    }

    // Virtual copies part 4. These say what the version's name does to
    // an export's name

    #[test]
    fn a_version_s_stem_is_the_file_s_stem_and_its_name_made_safe() {
        assert_eq!(version_stem("IMG_0001", "Warm", 1), "IMG_0001-Warm");
        assert_eq!(version_stem("IMG_0001", " Warm ", 1), "IMG_0001-Warm");
        assert_eq!(
            version_stem("IMG_0001", "B/W: print", 1),
            "IMG_0001-B_W_ print"
        );
        assert_eq!(
            version_stem("IMG_0001", "\"quoted\"", 1),
            "IMG_0001-_quoted_"
        );
        assert_eq!(
            version_stem("IMG_0001", "Version 2", 1),
            "IMG_0001-Version 2"
        );
        // Nothing left of the name: the position stands in.
        assert_eq!(version_stem("IMG_0001", "", 3), "IMG_0001-v3");
        assert_eq!(version_stem("IMG_0001", "...", 3), "IMG_0001-v3");
        // Refused characters become `_` and stand; only a name with
        // nothing left falls back.
        assert_eq!(version_stem("IMG_0001", "::", 3), "IMG_0001-__");
    }

    /// The file's stem and the version's name each fit a file name, and
    /// so must the two together: a short one is kept whole, and two long
    /// ones share the room, cut between characters.
    #[test]
    fn a_long_version_stem_still_fits_a_file_name() {
        let long = "x".repeat(LONGEST);
        let stem = version_stem(&long, "Warm", 1);
        assert_eq!(stem, format!("{}-Warm", "x".repeat(LONGEST - 5)));
        let stem = version_stem("IMG_0001", &long, 1);
        assert_eq!(stem, format!("IMG_0001-{}", "x".repeat(LONGEST - 9)));
        let stem = version_stem(&long, &"y".repeat(LONGEST), 1);
        assert_eq!(stem.len(), LONGEST);
        assert!(stem.contains("x-y"), "{stem}");
        for (stem, name) in [("å", "ö"), ("aå", "ö"), ("å", "oö"), ("aå", "oö")] {
            let made = version_stem(&stem.repeat(99), &name.repeat(99), 1);
            assert!(made.len() <= LONGEST, "{} bytes", made.len());
        }
        // One that fits to the byte is left alone.
        let fits = "x".repeat(LONGEST - 5);
        assert_eq!(version_stem(&fits, "Warm", 1), format!("{fits}-Warm"));
    }

    #[test]
    fn a_version_s_export_is_named_beside_the_original_s_as_the_file_s_own_would_be() {
        let folder = Path::new("out");
        let set = vec![
            (PathBuf::from("a/IMG_0001.CR3"), None),
            (PathBuf::from("a/IMG_0001.CR3"), Some("Warm".to_string())),
            (PathBuf::from("a/IMG_0001.CR3"), Some("Cool".to_string())),
            (PathBuf::from("a/IMG_0002.CR3"), Some("Warm".to_string())),
        ];
        let got: Vec<PathBuf> =
            named_of(&set, Some(folder), None, Format::Jpeg, OnExists::Increment)
                .into_iter()
                .map(|(p, _)| p)
                .collect();
        assert_eq!(
            got,
            vec![
                folder.join("IMG_0001.jpg"),
                folder.join("IMG_0001-Warm.jpg"),
                folder.join("IMG_0001-Cool.jpg"),
                folder.join("IMG_0002-Warm.jpg"),
            ]
        );
        // Beside the raw, the same.
        let beside: Vec<PathBuf> =
            named_of(&set[..2], None, None, Format::Jpeg, OnExists::Increment)
                .into_iter()
                .map(|(p, _)| p)
                .collect();
        assert_eq!(
            beside,
            vec![
                Path::new("a").join("IMG_0001.jpg"),
                Path::new("a").join("IMG_0001-Warm.jpg"),
            ]
        );
        // Two versions of one name are told apart as two files of one
        // name are, by the policy's number.
        let twins = vec![
            (PathBuf::from("a/IMG_0001.CR3"), Some("Warm".to_string())),
            (PathBuf::from("a/IMG_0001.CR3"), Some("Warm".to_string())),
        ];
        let got: Vec<PathBuf> = named_of(
            &twins,
            Some(folder),
            None,
            Format::Jpeg,
            OnExists::Increment,
        )
        .into_iter()
        .map(|(p, _)| p)
        .collect();
        assert_eq!(
            got,
            vec![
                folder.join("IMG_0001-Warm.jpg"),
                folder.join("IMG_0001-Warm-1.jpg")
            ]
        );
        // A version named "1" takes the very name Increment would give
        // the original; every name is taken before any is numbered, so
        // the original goes to -2.
        let one = vec![
            (PathBuf::from("a/IMG_0001.CR3"), Some("1".to_string())),
            (PathBuf::from("a/IMG_0001.CR3"), None),
            (PathBuf::from("a/IMG_0001.jpg"), None),
        ];
        let got: Vec<PathBuf> =
            named_of(&one, Some(folder), None, Format::Jpeg, OnExists::Increment)
                .into_iter()
                .map(|(p, _)| p)
                .collect();
        assert_eq!(
            got,
            vec![
                folder.join("IMG_0001-1.jpg"),
                folder.join("IMG_0001.jpg"),
                folder.join("IMG_0001-2.jpg"),
            ]
        );
    }

    /// A set's lines name a version's frame by the file's stem and the
    /// version's name, the file's own by its name.
    #[test]
    fn a_set_s_line_names_a_version_s_frame() {
        let source = PathBuf::from("/shoot/IMG_0001.CR3");
        assert_eq!(label_of(&source, None), "IMG_0001.CR3");
        let warm = Version {
            id: "ab".repeat(8),
            name: "Warm".into(),
        };
        assert_eq!(label_of(&source, Some(&warm)), "IMG_0001 (Warm)");
    }

    #[test]
    fn a_stem_with_subdirectories_places_each_frame_in_its_folder() {
        let dir = Path::new("/out");
        let sources = [
            (PathBuf::from("/shoot/IMG_0001.CR3"), None),
            (PathBuf::from("/shoot/IMG_0001.CR3"), Some("Warm".into())),
        ];
        let stems = [
            "2026/Canon EOS R5/IMG_0001".to_string(),
            "2026/Canon EOS R5/IMG_0001".to_string(),
        ];
        let got: Vec<PathBuf> = named_as(
            &sources,
            &stems,
            Some(dir),
            None,
            &Settings::default(),
            OnExists::Overwrite,
            &|_| None,
        )
        .into_iter()
        .map(|(p, _)| p)
        .collect();
        assert_eq!(
            got,
            vec![
                dir.join("2026").join("Canon EOS R5").join("IMG_0001.jpg"),
                dir.join("2026")
                    .join("Canon EOS R5")
                    .join("IMG_0001-Warm.jpg"),
            ]
        );
        // Exporting beside the source with a pattern subdirectory writes into
        // the subdirectory.
        let beside_got: Vec<PathBuf> = named_as(
            &sources[..1],
            &stems[..1],
            None,
            None,
            &Settings::default(),
            OnExists::Overwrite,
            &|_| None,
        )
        .into_iter()
        .map(|(p, _)| p)
        .collect();
        assert_eq!(
            beside_got,
            vec![
                Path::new("/shoot")
                    .join("2026")
                    .join("Canon EOS R5")
                    .join("IMG_0001.jpg")
            ]
        );
        // A pattern that leads back into the frame's own folder is
        // beside its camera JPEG: under Metadata None it says it is ours.
        let sorted = [(PathBuf::from("/out/2026/Canon EOS R5/IMG_0001.CR3"), None)];
        let into_own = named_as(
            &sorted,
            &stems[..1],
            Some(Path::new("/out")),
            None,
            &unmarked(Format::Jpeg),
            OnExists::Overwrite,
            &|_| None,
        );
        assert_eq!(
            into_own[0].0,
            Path::new("/out/2026/Canon EOS R5/IMG_0001.greycard.jpg")
        );
    }

    /// Settings whose files say nothing of greycard.
    fn unmarked(format: Format) -> Settings {
        Settings {
            metadata: Metadata::None,
            format,
            ..Settings::default()
        }
    }

    /// `raw`, or `version` of it, exported whole into its own folder as a
    /// set of one is: named, resolved, landed, and recorded in the
    /// sidecar on the disk. What came of it.
    fn export_own(
        raw: &Path,
        version: Option<&Version>,
        settings: &Settings,
        policy: OnExists,
        bytes: &[u8],
    ) -> Resolved {
        let mut sidecar = Sidecar::load_as_file(raw).unwrap().unwrap_or_default();
        let id = version.map(|v| v.id.clone());
        let (out, moved_from) = named_as(
            &[(raw.into(), version.map(|v| v.name.clone()))],
            &[],
            raw.parent(),
            None,
            settings,
            policy,
            &|_| {
                Some(Known {
                    sidecar: Cow::Borrowed(&sidecar),
                    version: id.clone(),
                    read: true,
                })
            },
        )
        .remove(0);
        let (ours, ours_beside) =
            claims(&sidecar, id.as_deref(), &out, moved_from.as_deref(), policy);
        let frame = Frame {
            version: version.cloned(),
            read_position: true,
            ours_beside,
            moved_from,
            ..changed_frame(raw, &out, ours)
        };
        let set = Set::new(1, raw.parent().map(Into::into), settings.clone(), policy);
        set.plan(std::slice::from_ref(&frame));
        let resolved = resolve(&set, &frame, "print");
        let done = put(&set, &frame, "print", resolved, bytes).unwrap();
        if let Some(path) = done.path() {
            let made = record(path, 1, "print");
            let mut line = sidecar.line_mut(id.as_deref()).unwrap();
            let edit = line.current().clone();
            assert!(line.record_export(&edit, made));
            sidecar.save(raw).unwrap();
        }
        done
    }

    /// A version of `raw` called `name`, in its sidecar on the disk.
    fn version_of(raw: &Path, name: &str) -> Version {
        let mut sidecar = Sidecar::load_as_file(raw).unwrap().unwrap_or_default();
        let id = sidecar.new_version(None, Some(name)).unwrap();
        sidecar.save(raw).unwrap();
        Version {
            id,
            name: name.into(),
        }
    }

    fn read(path: &Path) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }

    /// An export beside its raw has the raw's name, and the camera's JPEG
    /// there, however its name is cased, keeps its bytes under every
    /// policy and every Metadata: the export takes the next number, and
    /// a run again finds that one.
    #[test]
    fn beside_the_raw_the_camera_s_jpeg_stays_and_our_own_is_found_again() {
        use greycard_core::testing::exports::plain_jpeg;
        for camera in [
            "IMG_1.jpg",
            "IMG_1.JPG",
            "IMG_1.Jpg",
            "IMG_1.jpeg",
            "IMG_1.JPEG",
            "img_1.jpg",
        ] {
            for policy in OnExists::ALL {
                for settings in [Settings::default(), unmarked(Format::Jpeg)] {
                    let dir = crate::testing::scratch_dir("beside-camera");
                    let raw = dir.join("IMG_1.CR3");
                    std::fs::write(&raw, b"raw").unwrap();
                    std::fs::write(dir.join(camera), plain_jpeg()).unwrap();
                    let said = format!("{camera} {policy:?} {:?}", settings.metadata);
                    let run = |bytes: &[u8]| export_own(&raw, None, &settings, policy, bytes);
                    let first = run(b"first").path().expect(&said).to_path_buf();
                    if settings.metadata == Metadata::None {
                        assert_eq!(first, dir.join("IMG_1.greycard.jpg"), "{said}");
                    } else if ["IMG_1.jpg", "IMG_1.JPG"].contains(&camera) {
                        assert_eq!(first, dir.join("IMG_1-1.jpg"), "{said}");
                    }
                    let again = run(b"again");
                    match policy {
                        OnExists::Increment => assert_ne!(again.path().unwrap(), first, "{said}"),
                        OnExists::Overwrite => {
                            assert_eq!(again, Resolved::Replaced(first), "{said}")
                        }
                        _ => assert_eq!(again, Resolved::Skipped(first), "{said}"),
                    }
                    assert_eq!(read(&dir.join(camera)), plain_jpeg(), "{said}");
                    crate::testing::remove_dir_retry(&dir);
                }
            }
        }
    }

    /// An export another program saved over is no longer ours, though the
    /// mark in it is still there: it stays under every policy, its size
    /// the record's or not, and an answer to the overwrite question does
    /// not change that.
    #[test]
    fn a_retouched_export_is_never_written_over() {
        use greycard_core::testing::exports::marked_jpeg;
        let ours = marked_jpeg("IMG_1.CR3");
        let mut same_size = ours.clone();
        *same_size.last_mut().unwrap() ^= 1;
        let mut longer = ours.clone();
        longer.extend(b"more");
        for retouched in [same_size, longer] {
            for policy in OnExists::ALL {
                let dir = crate::testing::scratch_dir("beside-retouched");
                let raw = dir.join("IMG_1.CR3");
                let out = dir.join("IMG_1.jpg");
                std::fs::write(&raw, b"raw").unwrap();
                let settings = Settings::default();
                let run = |bytes: &[u8]| export_own(&raw, None, &settings, policy, bytes);
                assert_eq!(run(&ours), Resolved::Free(out.clone()));
                std::fs::write(&out, &retouched).unwrap();
                assert!(greycard_edit_io::ours::marked(&out), "the mark is kept");
                let next = run(b"new");
                assert_eq!(next.path(), Some(&*dir.join("IMG_1-1.jpg")), "{policy:?}");
                assert_eq!(read(&out), retouched, "{policy:?}");
                // Answered Overwrite for that very file.
                let sidecar = Sidecar::load_as_file(&raw).unwrap().unwrap();
                let frame = changed_frame(&raw, &out, super::ours(&sidecar, None, &out));
                let set = Set::new(1, None, settings.clone(), policy).with_over(vec![out.clone()]);
                assert_ne!(resolve(&set, &frame, "print").path(), Some(&*out));
                assert_ne!(
                    resolve(&set, &frame, "print"),
                    Resolved::Skipped(out.clone()),
                    "{policy:?}"
                );
                crate::testing::remove_dir_retry(&dir);
            }
        }
    }

    /// Two sets of one frame queued back to back, the second planned
    /// before the first was recorded: it finds the first's file by what
    /// this process wrote, and another version's or a retouched one is
    /// still not its own.
    #[test]
    fn a_set_planned_before_the_first_was_recorded_finds_its_file() {
        let dir = crate::testing::scratch_dir("beside-queued");
        let raw = dir.join("IMG_1.CR3");
        let out = dir.join("IMG_1.jpg");
        let set = |policy| Set::new(1, None, Settings::default(), policy);
        let frame = changed_frame(&raw, &out, None);
        let first = Resolved::Free(out.clone());
        put(&set(OnExists::Skip), &frame, "print", first, b"ours").unwrap();
        let again = |policy, frame: &Frame| resolve(&set(policy), frame, "print");
        assert_eq!(
            again(OnExists::Skip, &frame),
            Resolved::Skipped(out.clone())
        );
        for policy in [OnExists::Overwrite, OnExists::OverwriteIfChanged] {
            assert_eq!(again(policy, &frame), Resolved::Replaced(out.clone()));
        }
        let version = Frame {
            version: Some(Version {
                id: "another".into(),
                name: "Warm".into(),
            }),
            ..frame.clone()
        };
        let beside = Resolved::Renamed {
            path: dir.join("IMG_1-1.jpg"),
            asked: out.clone(),
        };
        assert_eq!(again(OnExists::Overwrite, &version), beside);
        std::fs::write(&out, b"mine").unwrap();
        for policy in OnExists::ALL {
            assert_eq!(again(policy, &frame), beside, "{policy:?}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// Two raws whose names meet at a number, each exported under every
    /// policy: `IMG_1-1.jpg` is kept for `IMG_1-1.CR3`, and where the
    /// other's export has it already, that one stays and the new one goes
    /// beside, neither passed over nor written over.
    #[test]
    fn a_numbered_name_is_never_another_raw_s() {
        let settings = Settings::default();
        for policy in OnExists::ALL {
            for second_is_there in [true, false] {
                let dir = crate::testing::scratch_dir("beside-shared");
                let (first, second) = (dir.join("IMG_1.CR3"), dir.join("IMG_1-1.CR3"));
                std::fs::write(&first, b"raw").unwrap();
                std::fs::write(dir.join("IMG_1.JPG"), b"camera").unwrap();
                if second_is_there {
                    std::fs::write(&second, b"raw").unwrap();
                }
                let one = export_own(&first, None, &settings, policy, b"one");
                std::fs::write(&second, b"raw").unwrap();
                let two = export_own(&second, None, &settings, policy, b"two");
                let (one, two) = (one.path().unwrap(), two.path().unwrap());
                let want = if second_is_there {
                    ["IMG_1-2.jpg", "IMG_1-1.jpg"]
                } else {
                    ["IMG_1-1.jpg", "IMG_1-1-1.jpg"]
                };
                assert_eq!([one, two], want.map(|n| dir.join(n)), "{policy:?}");
                assert_eq!((read(one), read(two)), (b"one".into(), b"two".into()));
                // And each finds its own again.
                if policy == OnExists::Overwrite {
                    let again = export_own(&first, None, &settings, policy, b"1");
                    assert_eq!(again, Resolved::Replaced(one.into()));
                    let again = export_own(&second, None, &settings, policy, b"2");
                    assert_eq!(again, Resolved::Replaced(two.into()));
                }
                assert_eq!(read(&dir.join("IMG_1.JPG")), b"camera");
                crate::testing::remove_dir_retry(&dir);
            }
        }
    }

    /// The record of an export to `file`, which need not be there.
    fn recorded_at(file: &Path, fingerprint: &str) -> greycard_edit::Exported {
        greycard_edit::Exported {
            file: file.to_string_lossy().into_owned(),
            bytes: Some(3),
            hash: Some("h".into()),
            fingerprint: Some(fingerprint.into()),
            ..Default::default()
        }
    }

    /// [`Others::have`] is what asking every line of every raw's sidecar
    /// in turn says, over sidecars, stems, and names that meet.
    #[test]
    fn a_name_spoken_for_is_one_a_line_says() {
        let mut seed = 0x9e37_79b9_u32;
        let mut pick = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % n
        };
        const STEMS: [&str; 5] = [
            "IMG",
            "img-1",
            "IMG-1-2",
            "\u{39f}\u{3a3}",
            "\u{39f}\u{3a3}-1",
        ];
        const CALLED: [&str; 6] = ["1", "2", "1-2", "Warm", " ", "\u{3a3}"];
        let dir = crate::testing::scratch_dir("beside-spoken");
        let mut raws: Vec<(PathBuf, Sidecar)> = Vec::new();
        for (i, stem) in STEMS.iter().enumerate() {
            let raw = dir.join(format!("{stem}.{}", ["CR3", "RAF"][i % 2]));
            std::fs::write(&raw, b"raw").unwrap();
            for name in CALLED.iter().take(pick(4)) {
                version_of(&raw, name);
            }
            let mut sidecar = Sidecar::load_as_file(&raw).unwrap().unwrap_or_default();
            let ids: Vec<_> = sidecar.versions.iter().map(|v| v.id.clone()).collect();
            for _ in 0..pick(5) {
                let id = ids.get(pick(ids.len() + 1)).cloned();
                let file = format!("/away/{}-{}.jpg", STEMS[pick(5)], pick(4));
                let mut line = sidecar.line_mut(id.as_deref()).unwrap();
                let edit = line.current().clone();
                line.record_export(&edit, recorded_at(Path::new(&file), &file));
            }
            sidecar.save(&raw).unwrap();
            raws.push((raw, sidecar));
        }

        let says = |sidecar: &Sidecar, stem: &str, path: &Path, skip: Option<Option<&str>>| {
            let key = name_key(Path::new(path.file_stem().unwrap()));
            let versions = sidecar.versions.iter();
            let versions = versions.map(|v| (Some(&*v.id), Some(&*v.name), &v.line));
            std::iter::once((None, None, &sidecar.line))
                .chain(versions)
                .filter(|(id, ..)| skip != Some(*id))
                .any(|(_, called, line)| {
                    called.is_some_and(|c| {
                        !safe(c).is_empty() && name_key(Path::new(&version_stem(stem, c, 0))) == key
                    }) || line
                        .exports_named(path.file_name().unwrap())
                        .next()
                        .is_some()
                })
        };
        let stem_of = |p: &Path| p.file_stem().unwrap().to_string_lossy().into_owned();
        let others = Others::beside(&dir.join("x"), true);
        let (mut yes, mut no) = (0, 0);
        for (source, own) in &raws {
            let mut lines = vec![None];
            lines.extend(own.versions.iter().map(|v| Some(&*v.id)));
            for version in lines {
                for stem in STEMS {
                    for tail in [
                        "", "-0", "-1", "-2", "-3", "-1-2", "-warm", "- ", "-\u{3c3}",
                    ] {
                        let path = dir.join(format!("{stem}{tail}.jpg"));
                        let key = name_key(Path::new(&stem_of(&path)));
                        let want = says(own, &stem_of(source), &path, Some(version))
                            || raws.iter().any(|(raw, sidecar)| {
                                let stem = name_key(Path::new(&stem_of(raw)));
                                raw != source
                                    && (stem == key
                                        || key.strip_prefix(&*stem).is_some_and(|r| {
                                            r.starts_with('-')
                                                && says(sidecar, &stem_of(raw), &path, None)
                                        }))
                            });
                        let given = Some((own, &*stem_of(source)));
                        assert_eq!(others.have(&path, source, version, given), want, "{path:?}");
                        assert_eq!(others.have(&path, source, version, None), want, "{path:?}");
                        *if want { &mut yes } else { &mut no } += 1;
                    }
                }
            }
        }
        assert!(yes > 50 && no > 50, "{yes} and {no}");
        crate::testing::remove_dir_retry(&dir);
    }

    /// The search for a free number goes through the records beside a
    /// frame once, not once a number: all the numbers but the last
    /// recorded by another version, and as many records over, by the
    /// frame's own sidecar or by another raw's.
    #[test]
    fn a_free_number_is_found_through_the_records_once() {
        let last = greycard_core::output::LAST_NUMBER;
        for of_its_own in [true, false] {
            let dir = crate::testing::scratch_dir("beside-many-records");
            let raw = dir.join("IMG_1.CR3");
            std::fs::write(&raw, b"raw").unwrap();
            std::fs::write(dir.join("IMG_1.jpg"), b"camera").unwrap();
            let holder = if of_its_own {
                raw.clone()
            } else {
                dir.join("IMG_1.RAF")
            };
            std::fs::write(&holder, b"raw").unwrap();
            let id = version_of(&holder, "Warm").id;
            let mut sidecar = Sidecar::load_as_file(&holder).unwrap().unwrap();
            {
                let mut line = sidecar.line_mut(Some(&id)).unwrap();
                let edit = line.current().clone();
                line.record_export(&edit, recorded_at(&dir.join("IMG_1-1.jpg"), "a"));
            }
            let mut value: serde_json::Value = serde_json::from_str(&sidecar.to_json()).unwrap();
            let exports = value["versions"][0]["line"]["exported"]
                .as_array_mut()
                .unwrap();
            let first = exports[0].clone();
            for i in 2..2 * last {
                let mut r = first.clone();
                r["fingerprint"] = format!("{i:064}").into();
                let n = if i < last { i } else { 1 };
                r["file"] = format!("/away/IMG_1-{n}.jpg").into();
                exports.push(r);
            }
            let current = sidecar.current().clone();
            let mut sidecar = Sidecar::from_json(&value.to_string(), &current).unwrap();
            let line = sidecar.line(Some(&id)).unwrap();
            assert!(line.all_exports().count() >= 2 * last as usize - 2);
            sidecar.save(&holder).unwrap();

            let own = Sidecar::load_as_file(&raw).unwrap().unwrap_or_default();
            let started = std::time::Instant::now();
            let got = named_as(
                &[(raw.clone(), None)],
                &[],
                None,
                None,
                &Settings::default(),
                OnExists::Increment,
                &|_| {
                    Some(Known {
                        sidecar: Cow::Borrowed(&own),
                        version: None,
                        read: true,
                    })
                },
            );
            let took = started.elapsed();
            assert_eq!(got[0].0, dir.join(format!("IMG_1-{last}.jpg")));
            eprintln!("a number among {} records in {took:.1?}", 2 * last);
            assert!(took.as_secs() < 10, "{took:?}");
            crate::testing::remove_dir_retry(&dir);
        }
    }

    /// Frames a pattern gives one name are numbered in turn, each from
    /// where the last left off, in a chosen folder and in their own;
    /// past the last number of their own folder they are all told so.
    #[test]
    fn frames_of_one_name_are_numbered_in_one_pass() {
        let last = greycard_core::output::LAST_NUMBER as usize;
        let many = last + 2001;
        let dir = crate::testing::scratch_dir("one-name");
        let sources: Vec<_> = (0..many)
            .map(|i| (dir.join(format!("IMG_{i}.CR3")), None))
            .collect();
        let stems = vec!["same".to_string(); many];
        let out = dir.join("out");
        let settings = Settings::default();
        let started = std::time::Instant::now();
        let named = |folder| {
            let policy = OnExists::Increment;
            named_as(&sources, &stems, folder, None, &settings, policy, &|_| None)
        };
        let (into, own) = (named(Some(&*out)), named(None));
        let took = started.elapsed();
        eprintln!("{many} frames of one name, twice, in {took:.1?}");
        assert!(took.as_secs() < 20, "{took:?}");
        let name = |dir: &Path, n: usize| match n {
            0 => dir.join("same.jpg"),
            n => dir.join(format!("same-{n}.jpg")),
        };
        for n in 0..many {
            assert_eq!(into[n].0, name(&out, n));
            assert_eq!(own[n].0, name(&dir, if n > last { 0 } else { n }));
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A recorded path is compared as words, never looked up: a number
    /// another version or raw recorded is passed over by its file name
    /// alone, the folder named being one that is not there, and what we
    /// ask the file system about never holds that folder.
    #[test]
    fn a_recorded_path_is_compared_as_words_and_never_looked_up() {
        let away = Path::new("/nowhere-recorded/share");
        for of_a_version in [true, false] {
            for policy in OnExists::ALL {
                let dir = crate::testing::scratch_dir("beside-recorded");
                let raw = dir.join("IMG_1.CR3");
                let other = dir.join("IMG_1.RAF");
                std::fs::write(&raw, b"raw").unwrap();
                std::fs::write(dir.join("IMG_1.JPG"), b"camera").unwrap();
                let made = |file: PathBuf| greycard_edit::Exported {
                    file: file.to_string_lossy().into_owned(),
                    bytes: Some(3),
                    hash: Some("h".into()),
                    ..Default::default()
                };
                let (holder, id) = if of_a_version {
                    (&raw, Some(version_of(&raw, "Warm").id))
                } else {
                    std::fs::write(&other, b"raw").unwrap();
                    (&other, None)
                };
                let mut sidecar = Sidecar::load_as_file(holder).unwrap().unwrap_or_default();
                {
                    let mut line = sidecar.line_mut(id.as_deref()).unwrap();
                    let edit = line.current().clone();
                    assert!(line.record_export(&edit, made(away.join("IMG_1-1.jpg"))));
                    assert!(line.record_export(&edit, made(away.join("IMG_1.jpg"))));
                }
                sidecar.save(holder).unwrap();
                LOOKED_UP.take();
                let done = export_own(&raw, None, &Settings::default(), policy, b"new");
                assert_eq!(done.path(), Some(&*dir.join("IMG_1-2.jpg")), "{policy:?}");
                let looked = LOOKED_UP.take();
                assert!(!looked.is_empty());
                assert!(!looked.iter().any(|p| p.starts_with(away)), "{looked:?}");
                crate::testing::remove_dir_retry(&dir);
            }
        }
    }

    /// Two raws of one stem: the second's export goes beside the first's.
    #[test]
    fn two_raws_of_one_stem_keep_an_export_each() {
        let settings = Settings::default();
        for policy in OnExists::ALL {
            let dir = crate::testing::scratch_dir("beside-stem");
            let (canon, fuji) = (dir.join("IMG_1.CR3"), dir.join("IMG_1.RAF"));
            std::fs::write(&canon, b"raw").unwrap();
            std::fs::write(&fuji, b"raw").unwrap();
            let one = export_own(&canon, None, &settings, policy, b"one");
            let two = export_own(&fuji, None, &settings, policy, b"two");
            assert_eq!(one.path(), Some(&*dir.join("IMG_1.jpg")));
            assert_eq!(two.path(), Some(&*dir.join("IMG_1-1.jpg")), "{policy:?}");
            assert_eq!(read(&dir.join("IMG_1.jpg")), b"one");
            // The first moved off, its own name free of the second's
            // record though the second's file is gone.
            std::fs::remove_file(dir.join("IMG_1-1.jpg")).unwrap();
            std::fs::write(dir.join("IMG_1.jpg"), b"theirs").unwrap();
            let one = export_own(&canon, None, &settings, policy, b"one");
            assert_eq!(one.path(), Some(&*dir.join("IMG_1-2.jpg")), "{policy:?}");
            crate::testing::remove_dir_retry(&dir);
        }
    }

    /// A version named "1" and the original beside a camera's JPEG: the
    /// number is the version's, whichever is exported first.
    #[test]
    fn a_version_named_1_and_the_original_keep_an_export_each() {
        let settings = Settings::default();
        for policy in OnExists::ALL {
            for made_after in [false, true] {
                let dir = crate::testing::scratch_dir("beside-version");
                let raw = dir.join("IMG_1.CR3");
                std::fs::write(&raw, b"raw").unwrap();
                std::fs::write(dir.join("IMG_1.JPG"), b"camera").unwrap();
                let early = (!made_after).then(|| version_of(&raw, "1"));
                let own = export_own(&raw, None, &settings, policy, b"own");
                let version = early.unwrap_or_else(|| version_of(&raw, "1"));
                let of_it = export_own(&raw, Some(&version), &settings, policy, b"version");
                let (own, of_it) = (own.path().unwrap(), of_it.path().unwrap());
                let want = if made_after {
                    ["IMG_1-1.jpg", "IMG_1-1-1.jpg"]
                } else {
                    ["IMG_1-2.jpg", "IMG_1-1.jpg"]
                };
                assert_eq!([own, of_it], want.map(|n| dir.join(n)), "{policy:?}");
                assert_eq!((read(own), read(of_it)), (b"own".into(), b"version".into()));
                crate::testing::remove_dir_retry(&dir);
            }
        }
    }

    /// A link at the name in the raw's own folder, even one that leads to
    /// our own export: left, and what it leads to with it.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_raw_s_name_is_left() {
        let settings = Settings::default();
        for policy in OnExists::ALL {
            let dir = crate::testing::scratch_dir("beside-link");
            let raw = dir.join("IMG_1.CR3");
            std::fs::write(&raw, b"raw").unwrap();
            let (out, away) = (dir.join("IMG_1.jpg"), dir.join("away.jpg"));
            export_own(&raw, None, &settings, policy, b"ours");
            std::fs::rename(&out, &away).unwrap();
            std::os::unix::fs::symlink(&away, &out).unwrap();
            let next = export_own(&raw, None, &settings, policy, b"next");
            assert_eq!(next.path(), Some(&*dir.join("IMG_1-1.jpg")), "{policy:?}");
            assert!(out.is_symlink());
            assert_eq!(read(&away), b"ours");
            crate::testing::remove_dir_retry(&dir);
        }
    }

    /// The record goes with the frame: its folder renamed, the export is
    /// still its own; the raw and its sidecar renamed, the export takes
    /// the new name, and a raw that has the old name since leaves the old
    /// export alone.
    #[test]
    fn a_record_follows_a_moved_and_a_renamed_frame() {
        let settings = Settings::default();
        let policy = OnExists::Overwrite;
        let dir = crate::testing::scratch_dir("beside-moved");
        let (before, after) = (dir.join("before"), dir.join("after"));
        std::fs::create_dir(&before).unwrap();
        std::fs::write(before.join("IMG_1.CR3"), b"raw").unwrap();
        export_own(&before.join("IMG_1.CR3"), None, &settings, policy, b"one");
        std::fs::rename(&before, &after).unwrap();
        let (raw, out) = (after.join("IMG_1.CR3"), after.join("IMG_1.jpg"));
        let again = export_own(&raw, None, &settings, policy, b"two");
        assert_eq!(again, Resolved::Replaced(out.clone()));
        let renamed = after.join("Trip_1.CR3");
        let gcd = Sidecar::find(&raw).unwrap();
        std::fs::rename(&raw, &renamed).unwrap();
        std::fs::rename(
            &gcd,
            Sidecar::path_in(&renamed, greycard_edit::Placement::Beside),
        )
        .unwrap();
        let new = export_own(&renamed, None, &settings, policy, b"three");
        assert_eq!(new, Resolved::Free(after.join("Trip_1.jpg")));
        std::fs::write(&raw, b"another").unwrap();
        let other = export_own(&raw, None, &settings, policy, b"four");
        assert_eq!(other.path(), Some(&*after.join("IMG_1-1.jpg")));
        assert_eq!(read(&out), b"two");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A record with no hash (made before 0.14, or passed through such a
    /// build) proves nothing, so its file stays; one in a sidecar a newer
    /// build wrote still proves its file.
    #[test]
    fn an_older_record_proves_nothing_and_a_newer_sidecar_s_still_does() {
        let settings = Settings::default();
        let policy = OnExists::Overwrite;
        let dir = crate::testing::scratch_dir("beside-levels");
        let raw = dir.join("IMG_1.CR3");
        let out = dir.join("IMG_1.jpg");
        std::fs::write(&raw, b"raw").unwrap();
        export_own(&raw, None, &settings, policy, b"ours");
        let gcd = Sidecar::find(&raw).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&read(&gcd)).unwrap();
        let mut newer = written.clone();
        newer["floors"] = serde_json::json!({"read": 1, "write": 999_999});
        newer["a_field_to_come"] = serde_json::json!({"x": 1});
        std::fs::write(&gcd, newer.to_string()).unwrap();
        let sidecar = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert!(sidecar.newer.is_some());
        let held = super::ours(&sidecar, None, &out);
        assert!(held.is_some_and(|o| o.holding(&out).is_some()));
        fn strip(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(o) => {
                    for key in ["hash", "bytes", "fingerprint"] {
                        o.remove(key);
                    }
                    o.values_mut().for_each(strip);
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let mut older = written;
        strip(&mut older);
        std::fs::write(&gcd, older.to_string()).unwrap();
        let next = export_own(&raw, None, &settings, policy, b"next");
        assert_eq!(next.path(), Some(&*dir.join("IMG_1-1.jpg")));
        assert_eq!(read(&out), b"ours");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Under Metadata None only a JPEG of a raw's very stem says in its
    /// name that it is ours, as it would be taken for the camera's.
    #[test]
    fn an_export_that_does_not_say_it_is_ours_has_the_plain_name_but_a_jpeg_of_the_raw_s_stem() {
        let dir = crate::testing::scratch_dir("beside-none");
        let raw = dir.join("IMG_1.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let warm = version_of(&raw, "Warm");
        for (format, version, want) in [
            (Format::Jpeg, None, "IMG_1.greycard.jpg"),
            (Format::Jpeg, Some(&warm), "IMG_1-Warm.jpg"),
            (Format::Tiff, None, "IMG_1.tif"),
            (Format::Png, None, "IMG_1.png"),
            (Format::WebP, None, "IMG_1.webp"),
        ] {
            let run = |bytes: &[u8]| {
                export_own(&raw, version, &unmarked(format), OnExists::Overwrite, bytes)
            };
            assert_eq!(run(b"one"), Resolved::Free(dir.join(want)));
            assert_eq!(run(b"two"), Resolved::Replaced(dir.join(want)));
            // Another program's since.
            std::fs::write(dir.join(want), b"theirs").unwrap();
            assert_ne!(run(b"three").path(), Some(&*dir.join(want)));
            assert_eq!(read(&dir.join(want)), b"theirs");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file that comes to the name after the set was named, before its
    /// frame was developed or while it was, stays, under every policy;
    /// so does the one a command line names in the raw's own folder.
    #[test]
    fn a_file_that_comes_late_beside_the_raw_is_not_written_over() {
        use greycard_core::testing::exports::plain_jpeg;
        let dir = crate::testing::scratch_dir("beside-late");
        let raw = dir.join("IMG_1.CR3");
        let out = dir.join("IMG_1.jpg");
        std::fs::write(&out, b"ours").unwrap();
        let mut sidecar = Sidecar::default();
        let edit = sidecar.current().clone();
        sidecar.record_export(&edit, record(&out, 1, "print"));
        let frame = changed_frame(&raw, &out, super::ours(&sidecar, None, &out));
        std::fs::write(&out, plain_jpeg()).unwrap();
        let aside = Resolved::Renamed {
            path: dir.join("IMG_1-1.jpg"),
            asked: out.clone(),
        };
        for policy in OnExists::ALL {
            for folder in [Some(dir.to_path_buf()), None] {
                let set = || Set::new(1, folder.clone(), Settings::default(), policy);
                assert_eq!(resolve(&set(), &frame, "print"), aside, "{policy:?}");
                // Resolved while the name was free, and while ours was there.
                for before in [Resolved::Free(out.clone()), Resolved::Replaced(out.clone())] {
                    let put = put(&set(), &frame, "print", before, b"new");
                    assert_eq!(put, Ok(aside.clone()), "{policy:?}");
                    assert_eq!(read(&out), plain_jpeg());
                    std::fs::remove_file(dir.join("IMG_1-1.jpg")).unwrap();
                }
            }
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// One folder spelled two ways is one folder: in another case, with a
    /// trailing separator, and on Windows with either separator.
    #[test]
    fn one_folder_spelled_two_ways_is_the_same() {
        assert!(same_file(Path::new("/Out/2026/"), Path::new("/out/2026")));
        assert!(!same_file(Path::new("/out/2026"), Path::new("/out/2027")));
        #[cfg(windows)]
        assert!(same_file(
            Path::new("/out\\2026\\Canon"),
            Path::new("/out/2026/Canon")
        ));
    }

    /// A frame of `source` to `out` under Overwrite if changed, with
    /// what its records say they wrote there.
    fn changed_frame(source: &Path, out: &Path, ours: Option<Ours>) -> Frame {
        Frame {
            source: source.to_path_buf(),
            edit: Edit::default(),
            version: None,
            turn: 0,
            time_shift: 0,
            said: Default::default(),
            read_position: false,
            seed_blend: false,
            ours,
            ours_beside: Vec::new(),
            out: out.to_path_buf(),
            moved_from: None,
        }
    }

    fn record(out: &Path, at: u64, fingerprint: &str) -> greycard_edit::Exported {
        let (bytes, hash) = hash_file(out).unwrap();
        Proof {
            fingerprint: Some(fingerprint.into()),
            bytes: Some(bytes),
            hash: Some(hash),
        }
        .record(out, None, at)
    }

    /// A link at the name is never ours, whatever it leads to: a set
    /// goes beside it or passes it over, and a dangling one is not taken
    /// for a free name when the names are planned.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_name_is_never_ours() {
        let dir = crate::testing::scratch_dir("link-at-the-name");
        let (out, away) = (dir.join("IMG_0001.jpg"), dir.join("away"));
        std::fs::write(&away, b"ours-ours!").unwrap();
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        let source = dir.join("elsewhere").join("IMG_0001.CR3");
        s.record_export(&edit, record(&away, 200, "current"));
        let mut kept = record(&away, 201, "current");
        kept.file = out.to_string_lossy().into_owned();
        s.record_export(&edit, kept);
        let held = super::ours(&s, None, &away);
        let set = |policy| Set::new(1, Some(dir.to_path_buf()), Settings::default(), policy);
        for target in [away.clone(), dir.join("nothing")] {
            std::os::unix::fs::symlink(&target, &out).unwrap();
            assert_eq!(super::ours(&s, None, &out), None);
            // Proved while a file was there, and a link in its place now.
            let frame = changed_frame(&source, &out, held.clone());
            for policy in [OnExists::OverwriteIfChanged, OnExists::Increment] {
                assert_eq!(
                    resolve(&set(policy), &frame, "current"),
                    Resolved::Renamed {
                        path: dir.join("IMG_0001-1.jpg"),
                        asked: out.clone()
                    }
                );
            }
            assert_eq!(
                resolve(&set(OnExists::Skip), &frame, "current"),
                Resolved::Skipped(out.clone())
            );
            let named = names(
                std::slice::from_ref(&dir.join("elsewhere").join("IMG_0001.CR3")),
                Some(&dir),
                None,
                Format::Jpeg,
                OnExists::Increment,
            );
            assert_eq!(named, [dir.join("IMG_0001-1.jpg")]);
            std::fs::remove_file(&out).unwrap();
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file is passed over only when its bytes hash as a record of the
    /// frame's says it wrote them and that record's fingerprint is this
    /// export's. Another file of the same size there is not ours:
    /// written beside, never passed over and never written over unasked.
    #[test]
    fn a_file_is_passed_over_only_when_its_bytes_are_the_record_s() {
        let dir = crate::testing::scratch_dir("if-changed-hash");
        let out = dir.join("IMG_0001.jpg");
        std::fs::write(&out, b"ours-ours!").unwrap();
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        s.record_export(&edit, record(&out, 200, "current"));
        // Each export a set of its own: a set holds the names it gave.
        let set = || {
            Set::new(
                1,
                Some(dir.to_path_buf()),
                Settings::default(),
                OnExists::OverwriteIfChanged,
            )
        };
        let ours = super::ours(&s, None, &out);
        assert!(ours.is_some(), "its size is the record's");
        let frame = changed_frame(&dir.join("IMG_0001.CR3"), &out, ours);
        assert_eq!(
            resolve(&set(), &frame, "current"),
            Resolved::Skipped(out.clone())
        );
        assert_eq!(
            resolve(&set(), &frame, "edited since"),
            Resolved::Replaced(out.clone())
        );
        std::fs::write(&out, b"theirs!!!!").unwrap();
        for print in ["current", "edited since"] {
            assert_eq!(
                resolve(&set(), &frame, print),
                Resolved::Renamed {
                    path: dir.join("IMG_0001-1.jpg"),
                    asked: out.clone()
                },
                "a stranger of the same size, {print}"
            );
        }
        std::fs::remove_file(&out).unwrap();
        assert_eq!(
            resolve(&set(), &frame, "current"),
            Resolved::Free(out.clone())
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A record proves the file only with a size and a hash, and only
    /// while the file is that size; a record names the file by its path,
    /// and every one of them is asked.
    #[test]
    fn ours_needs_a_record_s_size_and_hash() {
        let dir = crate::testing::scratch_dir("if-changed-ours");
        let out = dir.join("IMG_0001.jpg");
        let other = dir.join("web").join("IMG_0001.jpg");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&out, b"1234567890").unwrap();
        std::fs::write(&other, b"1234567890").unwrap();
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        // A record from before the hash, or from a build that dropped
        // it, proves nothing.
        let unproved = greycard_edit::Exported {
            hash: None,
            ..record(&out, 100, "f")
        };
        s.record_export(&edit, unproved);
        assert_eq!(super::ours(&s, None, &out), None);
        s.record_export(&edit, record(&out, 200, "f"));
        let ours = super::ours(&s, None, &out).expect("proved");
        assert_eq!(ours.written.len(), 1);
        assert_eq!(ours.written[0].fingerprint.as_deref(), Some("f"));
        assert_eq!(
            super::ours(&s, None, &other),
            Some(ours),
            "the name in another folder, its bytes the hash's to prove"
        );
        std::fs::write(&out, b"1234").unwrap();
        assert_eq!(super::ours(&s, None, &out), None, "cut short");
        crate::testing::remove_dir_retry(&dir);
    }

    /// Two machines whose clocks disagree: the record the later export
    /// left has the earlier time. The file is the one whose hash it is,
    /// whatever the times: passed over for its fingerprint, written over
    /// in place for the other, never beside.
    #[test]
    fn a_skewed_clock_takes_the_record_the_file_hashes_as() {
        let dir = crate::testing::scratch_dir("if-changed-clocks");
        let out = dir.join("IMG_0001.jpg");
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        // The desk, its clock ahead, exported first.
        std::fs::write(&out, b"desk-made!").unwrap();
        s.record_export(&edit, record(&out, 300, "desk"));
        // The laptop, its clock behind, wrote over it after.
        std::fs::write(&out, b"laptop-now").unwrap();
        s.record_export(&edit, record(&out, 200, "laptop"));
        let set = Set::new(
            1,
            Some(dir.to_path_buf()),
            Settings::default(),
            OnExists::OverwriteIfChanged,
        );
        let frame = changed_frame(&dir.join("IMG_0001.CR3"), &out, super::ours(&s, None, &out));
        assert_eq!(
            resolve(&set, &frame, "laptop"),
            Resolved::Skipped(out.clone())
        );
        assert_eq!(
            resolve(&set, &frame, "desk"),
            Resolved::Replaced(out.clone())
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// Keep both, answered for the file the sheet named: that file is
    /// written beside what is there, while the set's own current file
    /// is still passed over under its policy.
    #[test]
    fn keep_both_writes_beside_only_the_files_it_was_answered_for() {
        let dir = crate::testing::scratch_dir("if-changed-beside");
        let (mine, stranger) = (dir.join("IMG_0001.jpg"), dir.join("IMG_0002.jpg"));
        std::fs::write(&mine, b"ours-ours!").unwrap();
        std::fs::write(&stranger, b"theirs").unwrap();
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        s.record_export(&edit, record(&mine, 200, "current"));
        let set = Set::new(
            2,
            Some(dir.to_path_buf()),
            Settings::default(),
            OnExists::OverwriteIfChanged,
        )
        .with_beside(vec![stranger.clone()]);
        let source = dir.join("IMG_0001.CR3");
        let ours = changed_frame(&source, &mine, super::ours(&s, None, &mine));
        assert_eq!(
            resolve(&set, &ours, "current"),
            Resolved::Skipped(mine.clone())
        );
        let theirs = changed_frame(&source, &stranger, None);
        assert_eq!(
            resolve(&set, &theirs, "current"),
            Resolved::Renamed {
                path: dir.join("IMG_0002-1.jpg"),
                asked: stranger.clone()
            }
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// Our own export at the path, edited since, with a later record of
    /// another version's file there before it (two versions to one
    /// name): the file is the older record's, so it is written over in
    /// place, never doubled beside itself, and passed over while the
    /// edit is that record's.
    #[test]
    fn our_older_file_edited_since_is_written_over_in_place() {
        let dir = crate::testing::scratch_dir("if-changed-older");
        let out = dir.join("IMG_0001.jpg");
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        std::fs::write(&out, b"the other!").unwrap();
        let theirs = record(&out, 300, "the other version");
        std::fs::write(&out, b"ours, then").unwrap();
        s.record_export(&edit, record(&out, 100, "then"));
        s.record_export(&edit, theirs);
        let set = Set::new(
            1,
            Some(dir.to_path_buf()),
            Settings::default(),
            OnExists::OverwriteIfChanged,
        );
        let frame = changed_frame(&dir.join("IMG_0001.CR3"), &out, super::ours(&s, None, &out));
        assert_eq!(
            resolve(&set, &frame, "edited since"),
            Resolved::Replaced(out.clone())
        );
        assert_eq!(
            resolve(&set, &frame, "then"),
            Resolved::Skipped(out.clone())
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// Overwrite, answered for the file the sheet named: that one is
    /// written over; one that turned up since is not.
    #[test]
    fn overwrite_answered_writes_over_only_the_files_it_was_answered_for() {
        let dir = crate::testing::scratch_dir("if-changed-over");
        let (named, since) = (dir.join("IMG_0001.jpg"), dir.join("IMG_0002.jpg"));
        std::fs::write(&named, b"theirs").unwrap();
        std::fs::write(&since, b"theirs").unwrap();
        let set = Set::new(
            2,
            Some(dir.to_path_buf()),
            Settings::default(),
            OnExists::OverwriteIfChanged,
        )
        .with_over(vec![named.clone()]);
        let source = dir.join("elsewhere").join("IMG_0001.CR3");
        assert_eq!(
            resolve(&set, &changed_frame(&source, &named, None), "current"),
            Resolved::Replaced(named.clone())
        );
        assert_eq!(
            resolve(&set, &changed_frame(&source, &since, None), "current"),
            Resolved::Renamed {
                path: dir.join("IMG_0002-1.jpg"),
                asked: since.clone()
            }
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file there that no record of the frame's names, which nobody
    /// was asked about (a queue's run, the command line, or one put
    /// there since the sheet looked): written beside, never over.
    #[test]
    fn a_file_with_no_record_is_written_beside_when_nobody_was_asked() {
        let dir = crate::testing::scratch_dir("if-changed-no-record");
        let out = dir.join("IMG_0001.jpg");
        std::fs::write(&out, b"theirs").unwrap();
        let set = Set::new(
            1,
            Some(dir.to_path_buf()),
            Settings::default(),
            OnExists::OverwriteIfChanged,
        );
        let frame = changed_frame(&dir.join("IMG_0001.CR3"), &out, None);
        assert_eq!(
            resolve(&set, &frame, "current"),
            Resolved::Renamed {
                path: dir.join("IMG_0001-1.jpg"),
                asked: out.clone()
            }
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame's export records are looked through once, however many.
    #[test]
    fn many_export_records_are_looked_through_once() {
        const MANY: usize = 100_000;
        let dir = crate::testing::scratch_dir("many-records");
        let out = dir.join("IMG_0001.jpg");
        std::fs::write(&out, b"theirs").unwrap();
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        s.record_export(&edit, record(&out, 100, "a"));
        let mut value: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
        let exports = value["exported"].as_array_mut().unwrap();
        let first = exports[0].clone();
        for i in 1..MANY {
            let mut r = first.clone();
            r["fingerprint"] = format!("{i:064}").into();
            exports.push(r.clone());
            r["file"] = greycard_core::output::numbered(&out, i as u32)
                .to_string_lossy()
                .into();
            exports.push(r);
        }
        let s = greycard_edit::Sidecar::from_json(&value.to_string(), &edit).unwrap();
        let started = std::time::Instant::now();
        assert_eq!(super::ours(&s, None, &out).unwrap().written.len(), MANY);
        assert!(ours_beside(&s, None, &out).is_empty());
        let took = started.elapsed();
        eprintln!("{MANY} records of each kind in {took:.1?}");
        assert!(took.as_secs() < 20, "{took:?}");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A run again, the stranger's file still at the name: the frame's
    /// own file beside it is passed over while it is current, a later
    /// number before an earlier one gone stale; written over in place
    /// once the edit moved on; and never one with no proof, one another
    /// frame of the set has, or one the set is made from.
    #[test]
    fn a_run_again_finds_where_the_export_went_before() {
        let dir = crate::testing::scratch_dir("if-changed-again");
        let out = dir.join("IMG_0001.jpg");
        let beside = |n| greycard_core::output::numbered(&out, n);
        std::fs::write(&out, b"theirs").unwrap();
        std::fs::write(beside(1), b"theirs too").unwrap();
        std::fs::write(beside(2), b"ours, then").unwrap();
        std::fs::write(beside(4), b"ours, now!").unwrap();
        let mut s = greycard_edit::Sidecar::default();
        let edit = s.current().clone();
        s.record_export(&edit, record(&beside(2), 100, "then"));
        s.record_export(&edit, record(&beside(4), 200, "now"));
        // Recorded with no hash: no proof.
        s.record_export(
            &edit,
            greycard_edit::Exported {
                hash: None,
                ..record(&beside(1), 300, "now")
            },
        );
        let source = dir.join("IMG_0001.CR3");
        let frame = Frame {
            ours_beside: ours_beside(&s, None, &out),
            ..changed_frame(&source, &out, super::ours(&s, None, &out))
        };
        let held: Vec<_> = frame.ours_beside.iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(held, [beside(2), beside(4)]);
        let set = |others: &[Frame]| {
            let set = Set::new(
                1,
                Some(dir.to_path_buf()),
                Settings::default(),
                OnExists::OverwriteIfChanged,
            );
            set.plan(&[std::slice::from_ref(&frame), others].concat());
            set
        };
        let resolved = |set: &Set, print| resolve(set, &frame, print);
        assert_eq!(resolved(&set(&[]), "now"), Resolved::Skipped(beside(4)));
        assert_eq!(resolved(&set(&[]), "later"), Resolved::Replaced(beside(2)));
        let named = changed_frame(&dir.join("other.CR3"), &beside(2), None);
        assert_eq!(
            resolved(&set(&[named]), "later"),
            Resolved::Replaced(beside(4))
        );
        let made_from = changed_frame(&beside(2), &dir.join("other.jpg"), None);
        assert_eq!(
            resolved(&set(&[made_from]), "later"),
            Resolved::Replaced(beside(4))
        );
        // Another program's since, of the same size.
        std::fs::write(beside(2), b"not ours!!").unwrap();
        std::fs::write(beside(4), b"nor this!!").unwrap();
        assert_eq!(
            resolved(&set(&[]), "later"),
            Resolved::Renamed {
                path: beside(3),
                asked: out.clone()
            }
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A name planned for another frame of the set is taken whatever its
    /// case: the two are one file where the file system is case-blind.
    #[test]
    fn a_name_of_the_set_in_another_case_is_taken() {
        let dir = crate::testing::scratch_dir("set-names-case");
        let out = dir.join("IMG_0001.jpg");
        std::fs::write(&out, b"theirs").unwrap();
        for policy in [OnExists::Increment, OnExists::OverwriteIfChanged] {
            let set = Set::new(2, Some(dir.to_path_buf()), Settings::default(), policy);
            let frame = changed_frame(&dir.join("a.CR3"), &out, None);
            let other = changed_frame(&dir.join("b.CR3"), &dir.join("img_0001-1.JPG"), None);
            set.plan(&[frame.clone(), other]);
            assert_eq!(
                resolve(&set, &frame, "current"),
                Resolved::Renamed {
                    path: dir.join("IMG_0001-2.jpg"),
                    asked: out.clone()
                }
            );
        }
        crate::testing::remove_dir_retry(&dir);
    }
}
