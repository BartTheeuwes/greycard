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

use crate::naming::safe;
use greycard_core::output::Resolved;
use greycard_core::stop::Stop;
use greycard_edit::Edit;
use greycard_render::export::{Format, OnExists, Settings};
use std::path::{Path, PathBuf};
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
    /// window up.
    pub read_position: bool,
    /// A raw with no sidecar yet: its learned-denoiser blend is seeded
    /// from its ISO, as its first open would.
    pub seed_blend: bool,
    /// Under [`OnExists::OverwriteIfChanged`], what the frame's newest
    /// record for `out` says it wrote there, when the file there is
    /// that size ([`ours`]): the worker hashes the file before it passes
    /// it over or writes over it unasked. None for a file nobody
    /// recorded, which the window asked about.
    pub ours: Option<Ours>,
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
    /// With no folder, the subfolder of each frame's own folder it goes
    /// into, made when it is not there; none for beside the file.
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

    /// The set, each frame into `sub` under its own folder when it has
    /// no folder of its own.
    pub fn with_sub(self, sub: Option<PathBuf>) -> Self {
        Self { sub, ..self }
    }

    /// The set, the files `beside` names written beside what is there
    /// ([`Set::beside`]).
    pub fn with_beside(self, beside: Vec<PathBuf>) -> Self {
        Self { beside, ..self }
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
#[derive(Debug, Clone, PartialEq, Eq)]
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

fn sized(path: &Path, bytes: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == bytes)
}

/// [`Ours`] of `sidecar`'s `version` (none for the file's own line) for
/// the file `out`: its records there with a size and a hash, those of
/// the size the file is now, any of them, whatever its time. Only the
/// size is looked at here, for the window's thread; [`resolve`] hashes
/// the file on the worker's. The window asks before writing over any
/// file this is none for, and a set sends it on each frame, so the two
/// take one answer.
pub fn ours(sidecar: &greycard_edit::Sidecar, version: Option<&str>, out: &Path) -> Option<Ours> {
    let bytes = std::fs::metadata(out).ok().filter(|m| m.is_file())?.len();
    // The line's last export is also its state's: one record, once.
    let mut written: Vec<Written> = Vec::new();
    for r in sidecar.exports_for(version, out) {
        if let (Some(b), Some(hash)) = (r.bytes, &r.hash)
            && b == bytes
        {
            let w = Written {
                hash: hash.clone(),
                fingerprint: r.fingerprint.clone(),
            };
            if !written.contains(&w) {
                written.push(w);
            }
        }
    }
    (!written.is_empty()).then_some(Ours { bytes, written })
}

/// What an export's record knows its file by: the fingerprint of what
/// made it, none when it went without something the edit names; and
/// the size and BLAKE3 of the bytes written, hashed as they went to
/// the disk (`export::write_seen`).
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
/// is another's put there since, which nobody was asked about: written
/// beside, as Increment writes, never over and never passed over.
pub fn resolve(set: &Set, frame: &Frame, fingerprint: &str) -> Resolved {
    // Keep both, answered for this file.
    let policy = if set.beside.contains(&frame.out) {
        OnExists::Increment
    } else {
        set.on_exists
    };
    let resolved = match (policy, &frame.ours) {
        (OnExists::OverwriteIfChanged, Some(ours)) if frame.out.exists() => {
            if let Some(held) = ours.holding(&frame.out) {
                let current = held
                    .iter()
                    .any(|w| w.fingerprint.as_deref() == Some(fingerprint));
                policy.resolve_for(&frame.out, current)
            } else {
                tracing::info!(
                    "{}: not the file its record wrote; written beside it",
                    frame.out.display()
                );
                OnExists::Increment.resolve(&frame.out)
            }
        }
        (policy, _) => policy.resolve(&frame.out),
    };
    match (resolved, &frame.moved_from) {
        (Resolved::Free(path), Some(asked)) => Resolved::Renamed {
            path,
            asked: asked.clone(),
        },
        (resolved, _) => resolved,
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Where each frame of a set goes in `folder`: its own name with the
/// format's extension. Without a folder, each goes into `sub` under its
/// own file's folder by that name, or with no `sub` either (no chooser
/// to ask) beside its own file under the `.greycard` name the editor
/// writes there, which no camera does. Two frames of one name (a raw and its camera
/// JPEG) are told apart as the policy would tell them, `-1` on the
/// second (`-2` on a third), so neither writes over the other whatever the policy says;
/// the names are compared as a case-blind file system compares them.
/// A name that would be the source itself (a JPEG exported as a JPEG
/// into its own folder) takes the `.greycard` name the editor writes
/// beside a file when it has no chooser to ask.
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
/// Virtual copies part 4: to build. The tests below say what it does.
pub fn version_stem(stem: &str, name: &str, position: usize) -> String {
    let safe_postfix = safe(name);

    let tail = if safe_postfix.is_empty() {
        format!("v{position}")
    } else {
        safe_postfix
    };

    format!("{stem}-{tail}")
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
/// extension, the infix and the numbering, so `IMG_0001-Warm.jpg`,
/// `IMG_0001-Warm.greycard.jpg` beside the raw, and `IMG_0001-Warm-1.jpg`
/// under Increment, exactly as the file's own export would. Every
/// name of the set is taken before any is numbered, so a version
/// named "1" and the original's Increment sort themselves out.
pub fn named_of(
    sources: &[(PathBuf, Option<String>)],
    folder: Option<&Path>,
    sub: Option<&Path>,
    format: Format,
    on_exists: OnExists,
) -> Vec<(PathBuf, Option<PathBuf>)> {
    named_as(sources, &[], folder, sub, format, on_exists)
}

/// [`named_of`] with each frame's stem given, as the sheet's Name
/// pattern fills it, in place of its file's; a frame `stems` does not
/// reach takes its file's. The version, the infix, and the numbering
/// go on it as on the file's own, so two frames the pattern names
/// alike are told apart as a raw and its camera JPEG are.
pub fn named_as(
    sources: &[(PathBuf, Option<String>)],
    stems: &[String],
    folder: Option<&Path>,
    sub: Option<&Path>,
    format: Format,
    on_exists: OnExists,
) -> Vec<(PathBuf, Option<PathBuf>)> {
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    // Every source of the set is taken before any name is given: a
    // frame's export must never land on another frame's file (a raw's
    // `X.jpg` on the camera's `X.JPG`, which a case-blind file system
    // holds as one), or that frame would be read back from the export.
    let mut taken: Vec<String> = sources.iter().map(|(s, _)| key(s)).collect();
    // Under Increment a file already there is taken too, so a pair
    // sharing a name goes to the next two free ones (`X-1`, `X-2`)
    // rather than the second hunting past the first on its own.
    // Overwrite and Skip leave the name to the policy.
    let clashes = |path: &Path, taken: &[String]| {
        taken.contains(&key(path))
            || sources.iter().any(|(s, _)| same_file(path, s))
            || (on_exists == OnExists::Increment && path.exists())
    };
    // A folder chosen that is a frame's own is beside it all the same:
    // the camera's `X.JPG` there is never offered to be written over by
    // the raw's `X.jpg`. Asked once a folder of the set, not a frame,
    // since the file system is asked: keyed by the frame's folder and
    // the one it goes into.
    let mut own_chosen: std::collections::HashMap<(PathBuf, PathBuf), bool> = Default::default();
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
            let file_stem = match version {
                Some(name) => version_stem(&file_stem, name, position),
                None => file_stem,
            };
            let ext = format.extension();
            let own = || source.parent().map(Path::to_path_buf).unwrap_or_default();
            let (mut folder, beside) = match (folder, sub) {
                (Some(f), _) => (f.to_path_buf(), is_own(own(), f)),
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
            let mut path = folder.join(format!("{file_stem}.{ext}"));
            if beside || same_file(&path, source) {
                path = folder.join(format!("{file_stem}.greycard.{ext}"));
            }
            let base = path.clone();
            let mut n = 1;
            let mut moved = false;
            while clashes(&path, &taken) {
                moved |= on_exists == OnExists::Increment && path.exists();
                path = greycard_core::output::numbered(&base, n);
                n += 1;
            }
            taken.push(key(&path));
            (path, moved.then_some(base))
        })
        .collect()
}

/// Whether two paths name one file: the same path in any case and
/// with either separator Windows takes, or, when both are there, the
/// same file by the file system's own account.
fn same_file(a: &Path, b: &Path) -> bool {
    let folded = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    if folded(a) == folded(b) {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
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
        (Some(f), _) => format!("to {}", f.display()),
        (None, Some(sub)) => format!("into {} beside their files", sub.display()),
        (None, None) => "beside their files".into(),
    }
}

/// The status line once the set is done with: how many were written,
/// where (`place`), and what did not go.
pub fn finished_line(tally: &Tally, total: usize, place: &str, seconds: f64) -> String {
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
        if let [(name, why)] = tally.failed.as_slice() {
            s.push_str(&format!(" ({name}: {why})"));
        } else {
            s.push_str(" (see the log)");
        }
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
            Format::Jpeg,
            OnExists::Overwrite,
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
        assert_eq!(own, vec![a.join("IMG_3.greycard.jpg")]);
        let tiff = names(
            &[a.join("IMG_3.JPG")],
            Some(a),
            None,
            Format::Tiff,
            OnExists::Increment,
        );
        // The frame's own folder chosen is beside it: `.greycard` in any
        // format, as with no folder.
        assert_eq!(tiff, vec![a.join("IMG_3.greycard.tif")]);
        // A raw alone into its own folder never names the camera's
        // JPEG beside it, under any policy: Overwrite would offer to
        // write over the camera's original.
        for on_exists in [OnExists::Increment, OnExists::Overwrite, OnExists::Skip] {
            let alone = names(&[a.join("X.CR3")], Some(a), None, Format::Jpeg, on_exists);
            assert_eq!(alone, vec![a.join("X.greycard.jpg")], "{on_exists:?}");
        }
        // A raw and the camera's JPEG beside it, both of the set.
        let pair = names(
            &[a.join("X.CR3"), a.join("X.jpg")],
            Some(a),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(
            pair,
            vec![a.join("X.greycard.jpg"), a.join("X.greycard-1.jpg")]
        );
        // The same in any case: one file on macOS and Windows.
        let upper = names(
            &[a.join("A.CR3"), a.join("A.JPG")],
            Some(a),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(
            upper,
            vec![a.join("A.greycard.jpg"), a.join("A.greycard-1.jpg")]
        );
        // Into another folder, the frame's own name.
        let other = names(
            &[a.join("X.CR3")],
            Some(Path::new("b")),
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(other, vec![Path::new("b").join("X.jpg")]);
        // Beside the files, a source already named `.greycard` is not
        // written over by another frame's export.
        let beside = names(
            &[a.join("X.CR3"), a.join("X.greycard.jpg")],
            None,
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(
            beside,
            vec![
                a.join("X.greycard-1.jpg"),
                a.join("X.greycard.greycard.jpg")
            ]
        );
        // No folder: each beside its own, a raw and its JPEG apart.
        let beside = names(
            &[a.join("IMG_4.CR3"), a.join("IMG_4.JPG")],
            None,
            None,
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(
            beside,
            vec![a.join("IMG_4.greycard.jpg"), a.join("IMG_4.greycard-1.jpg")]
        );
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
        // No `.greycard`: the subfolder is not where the camera writes.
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
        // A chosen folder wins over the subfolder.
        let chosen = names(
            &[a.join("IMG_1.CR3")],
            Some(b),
            Some(sub),
            Format::Jpeg,
            OnExists::Increment,
        );
        assert_eq!(chosen, vec![b.join("IMG_1.jpg")]);
        assert_eq!(place(None, Some(sub)), "into export beside their files");
        assert_eq!(place(Some(b), Some(sub)), "to b");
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
        // Beside the raw, the infix goes after the name.
        let beside: Vec<PathBuf> =
            named_of(&set[..2], None, None, Format::Jpeg, OnExists::Increment)
                .into_iter()
                .map(|(p, _)| p)
                .collect();
        assert_eq!(
            beside,
            vec![
                Path::new("a").join("IMG_0001.greycard.jpg"),
                Path::new("a").join("IMG_0001-Warm.greycard.jpg"),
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
            Format::Jpeg,
            OnExists::Overwrite,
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
        // the subdirectory without adding `.greycard.`.
        let beside_got: Vec<PathBuf> = named_as(
            &sources[..1],
            &stems[..1],
            None,
            None,
            Format::Jpeg,
            OnExists::Overwrite,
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
        // beside its camera JPEG, which the raw's export never takes.
        let sorted = [(PathBuf::from("/out/2026/Canon EOS R5/IMG_0001.CR3"), None)];
        let into_own = named_as(
            &sorted,
            &stems[..1],
            Some(Path::new("/out")),
            None,
            Format::Jpeg,
            OnExists::Overwrite,
        );
        assert_eq!(
            into_own[0].0,
            Path::new("/out/2026/Canon EOS R5/IMG_0001.greycard.jpg")
        );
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
        let set = Set::new(
            1,
            Some(dir.to_path_buf()),
            Settings::default(),
            OnExists::OverwriteIfChanged,
        );
        let ours = super::ours(&s, None, &out);
        assert!(ours.is_some(), "its size is the record's");
        let frame = changed_frame(&dir.join("IMG_0001.CR3"), &out, ours);
        assert_eq!(
            resolve(&set, &frame, "current"),
            Resolved::Skipped(out.clone())
        );
        assert_eq!(
            resolve(&set, &frame, "edited since"),
            Resolved::Replaced(out.clone())
        );
        std::fs::write(&out, b"theirs!!!!").unwrap();
        for print in ["current", "edited since"] {
            assert_eq!(
                resolve(&set, &frame, print),
                Resolved::Renamed {
                    path: dir.join("IMG_0001-1.jpg"),
                    asked: out.clone()
                },
                "a stranger of the same size, {print}"
            );
        }
        std::fs::remove_file(&out).unwrap();
        assert_eq!(
            resolve(&set, &frame, "current"),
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
        assert_eq!(super::ours(&s, None, &other), None, "another path");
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
}
