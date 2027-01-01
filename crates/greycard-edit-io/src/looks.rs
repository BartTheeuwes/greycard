//! The look directory: where it is, what it holds, and the tables
//! read from it and kept. What a look is, how the list groups, and
//! what the panel says are `greycard_edit::look`'s.
//!
//! The directory is read with its subfolders, as the profile directory
//! is (`greycard_core::profile_folder`, within the same bounds), and a
//! look is named by its path under it: a file at the top by its bare
//! file name, as before there were subfolders.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use greycard_core::lut::{self, Info, Lut3d};
use greycard_core::profile_folder::{self, BOUNDS, Bounds};
use greycard_edit::DisplayCurve;
use greycard_edit::look::{
    Entry, LookLut, LutChoice, MadeFor, Place, beside, entry_of, folder_part, gate, is_a_name,
};

use crate::disk::touched;
use crate::kept::Files;

/// Where the look tables live: `$XDG_DATA_HOME/greycard/looks` when
/// that is set, else `greycard/looks` under the platform's data
/// directory — `~/.local/share` on Linux, `~/Library/Application
/// Support` on macOS, `%APPDATA%` on Windows (notes §106). The same
/// logic the profile directory uses, one name along.
pub fn store_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::data_dir)?;
    Some(base.join("greycard").join("looks"))
}

/// Where a table of this name is kept. A name that is a path, or tries
/// to climb out of the directory, is refused.
///
/// Two extensions are read, so the one that is there wins; with
/// neither there the `.cube` path comes back, to be named in the
/// warning that follows.
pub fn path_for(name: &str) -> Option<PathBuf> {
    if !is_a_name(name) {
        log::warn!("look {name:?} is not a name in the look directory");
        return None;
    }
    Some(path_in(&store_dir()?, name))
}

/// The folder the look `name` is kept in, the look folder's own: `dir`,
/// or the folder under it its name says. None when that folder is not
/// there, or a link is on the way, so what is there is another place's:
/// Rename, Remove, and Refit write nothing through it, and nothing
/// makes a new folder of a name. `dir` itself may be a link.
pub fn folder_of(name: &str, dir: &Path) -> Option<PathBuf> {
    let Some(folder) = greycard_edit::look::folder_part(name) else {
        return Some(dir.to_path_buf());
    };
    let inside = profile_folder::join(dir, folder)?;
    touched();
    let real = std::fs::canonicalize(&inside).ok()?;
    let plain = profile_folder::join(&std::fs::canonicalize(dir).ok()?, folder)?;
    (real == plain).then_some(inside)
}

/// Where a look's variant for `curve` would be in `dir`:
/// `<name>.<curve>.cube`, whichever curve, so a per-channel variant
/// written by hand is read too.
fn variant_in(dir: &Path, name: &str, curve: DisplayCurve) -> PathBuf {
    file_in(dir, name, &format!(".{}.cube", curve.key()))
}

/// The file `<name><ending>` under `dir`, the name's folders joined as
/// the system joins them. The name is the caller's to have checked
/// ([`is_a_name`]): this only builds the path.
fn file_in(dir: &Path, name: &str, ending: &str) -> PathBuf {
    let mut path = dir.to_path_buf();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_some() {
            path.push(part);
        } else {
            path.push(format!("{part}{ending}"));
        }
    }
    path
}

/// Every table of the look `name` in `dir` that a picture under
/// `curve` may be finished through: the look's own file, whichever
/// extension is there, and its variant for that curve. For the develop
/// key, which takes their contents.
pub(crate) fn tables_in(dir: &Path, name: &str, curve: DisplayCurve) -> Vec<PathBuf> {
    if !is_a_name(name) {
        return Vec::new();
    }
    vec![path_in(dir, name), variant_in(dir, name, curve)]
}

/// [`path_for`] in the directory `dir`, the name already checked.
fn path_in(dir: &Path, name: &str) -> PathBuf {
    touched();
    let mut first = None;
    for extension in lut::EXTENSIONS {
        let path = file_in(dir, name, &format!(".{extension}"));
        if path.is_file() {
            return path;
        }
        first.get_or_insert(path);
    }
    first.expect("at least one extension")
}

/// The look `look` names as a picture under `curve` finishes through
/// it, from the look directory `dir`: [`LookLut::look_under`] with the
/// look directory there.
pub fn look_under_in(dir: &Path, look: &LookLut, curve: DisplayCurve) -> Option<lut::Look> {
    let name = look.acting()?;
    under_in(dir, name, look.strength, curve)
}

/// The look `name` at `strength` under `curve` in `dir`: its variant
/// for the curve when one there declares it, else its own file through
/// [`gate`].
pub(crate) fn under_in(
    dir: &Path,
    name: &str,
    strength: f32,
    curve: DisplayCurve,
) -> Option<lut::Look> {
    if !is_a_name(name) {
        return None;
    }
    let came_to =
        |path: Option<PathBuf>| TABLES.named((dir.to_path_buf(), name.to_string(), curve), path);
    let with = |path: &Path, table: Arc<Lut3d>| match lut::Look::new(table, strength) {
        Ok(look) => Some(look),
        Err(e) => {
            log::warn!("look {}: {e}", path.display());
            None
        }
    };
    let variant = variant_in(dir, name, curve);
    if variant.is_file()
        && let Some(table) = load(&variant)
        && MadeFor::read(&table.comments) == MadeFor::Curve(curve)
    {
        let look = with(&variant, table);
        came_to(look.is_some().then_some(variant));
        return look;
    }
    let own = path_in(dir, name);
    let look = gate(load(&own).and_then(|t| with(&own, t)), curve);
    came_to(look.is_some().then_some(own));
    look
}

/// Whether the look directory has any table of this look's name,
/// its own file or a variant for a curve: what tells a look that
/// is missing from one that is off for a picture's curve.
///
/// A variant counts only when its header declares its curve, the
/// test the listing ([`entry_of`]) and [`LookLut::look_under`]
/// apply: `Ghost.agx.cube` declaring per channel is not a table of
/// "Ghost", so a picture naming "Ghost" with no `Ghost.cube` is a
/// look that is not there.
pub fn is_there(look: &LookLut) -> bool {
    store_dir().is_some_and(|dir| is_there_in(&dir, look))
}

/// [`is_there`] in the look directory `dir`.
pub fn is_there_in(dir: &Path, look: &LookLut) -> bool {
    let LutChoice::Named(name) = &look.lut else {
        return false;
    };
    if !is_a_name(name) {
        return false;
    }
    path_in(dir, name).is_file()
        || DisplayCurve::ALL.into_iter().any(|c| {
            let path = variant_in(dir, name, c);
            path.is_file()
                && Lut3d::info(&path).is_ok_and(|i| MadeFor::read(&i.comments) == MadeFor::Curve(c))
        })
}

/// Every look table in the directory and its subfolders, by name, in
/// the order of their names, case aside.
///
/// Only each file's header is read — its size and what it says it is —
/// not its table: a directory of film stocks at 64 nodes an axis is
/// megabytes of floats nobody has asked for yet. A header is read once
/// and kept while the file's length and clock stand, so a listing after
/// the first is the walk and a look at each file's clock. The table that
/// is chosen is read in full by [`load`], once. A file that will not
/// read is passed over with a word in the log, said once until it
/// changes.
///
/// A walk made now, for a caller that may wait for it: the window shows
/// [`held_in`] and asks [`refresh_in`] on a thread of its own.
pub fn list() -> Vec<Entry> {
    // Nothing is forgotten here. [`load`] reads a file again when its
    // size or its clock moved, so a table replaced in place is picked
    // up anyway, and dropping the cache on every listing would re-read
    // the open picture's table and re-upload it to the GPU each time
    // the section is opened.
    let Some(dir) = store_dir() else {
        return Vec::new();
    };
    list_in(&dir)
}

/// [`list`] in the look directory `dir`.
pub fn list_in(dir: &Path) -> Vec<Entry> {
    walk_in(dir).0
}

/// A table file as a walk found it, one that will not read included.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// Its path under the look directory without the extension, so a
    /// variant's with its curve.
    pub name: String,
    pub path: PathBuf,
    len: u64,
    clock: Option<SystemTime>,
}

/// The looks of [`list_in`], and every table file they were read from.
/// Nothing is held or waited for: a rename or a fit on a thread of its
/// own reads the directory as it is now with it.
pub fn walk_in(dir: &Path) -> (Vec<Entry>, Vec<File>) {
    let found = files_in(dir);
    let mut out: Vec<Entry> = Vec::new();
    let mut files = Vec::new();
    // Whether each folder met is the look directory's own ([`folder_of`]).
    let mut own: HashMap<Option<&str>, bool> = HashMap::new();
    for (name, path) in &found {
        let link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
        let Some((len, clock, info)) = header(path) else {
            continue;
        };
        files.push(File {
            name: name.clone(),
            path: path.clone(),
            len,
            clock,
        });
        let own = *own
            .entry(folder_part(name))
            .or_insert_with(|| folder_of(name, dir).is_some());
        let place = match (own, link) {
            (false, _) => Place::Elsewhere,
            (true, true) => Place::Link,
            (true, false) => Place::Own,
        };
        out.extend(info.map(|info| Entry {
            place,
            ..entry_of(name, path.clone(), info)
        }));
    }
    // The headers of files that have gone are let go, so what is kept
    // is never more than one listing's worth.
    if let Ok(mut headers) = HEADERS.lock() {
        let listed: HashSet<&Path> = found.iter().map(|(_, path)| path.as_path()).collect();
        headers.retain(|path, _| !path.starts_with(dir) || listed.contains(path.as_path()));
    }
    in_order(&mut out, &mut files);
    (out, files)
}

/// The looks by name, case aside, a look's tables by their files' names;
/// and the files by their paths.
fn in_order(entries: &mut [Entry], files: &mut [File]) {
    entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.path.clone()));
    files.sort_by(|a, b| a.path.cmp(&b.path));
}

/// The directory's looks as last walked, kept for the window to show
/// without walking it again, as the profiles' are
/// ([`crate::profiles::Listing`]).
#[derive(Clone, Debug)]
pub struct Listing {
    /// Changes when, and only when, a walk finds a different list or a
    /// table of another length or clock: the window compares it to know
    /// whether to show the list, and read the chosen table, again.
    pub generation: u64,
    pub entries: Arc<Vec<Entry>>,
    pub files: Arc<Vec<File>>,
}

/// What is held of a directory.
#[derive(Default)]
struct Held {
    /// `None` until the first walk of it is done.
    listing: Option<Listing>,
    /// When the walk that ended last began.
    walked: Option<Instant>,
    /// How many changes of ours it has had ([`changed_in`]): a walk that
    /// began before one is made again.
    changes: u64,
}

/// The listing of each directory walked: in the editor, the one
/// directory.
static HELD: LazyLock<Mutex<HashMap<PathBuf, Held>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// One walk at a time, so the listing held is the last one begun.
static WALKING: Mutex<()> = Mutex::new(());
static GENERATION: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The walks made on this thread, for a test to count.
    static WALKS: Cell<usize> = const { Cell::new(0) };
}

/// How many times a look directory has been walked on this thread, for a
/// listing or for what the keys are made under: a test's count of what a
/// step costs, not a clock.
pub fn walks_here() -> usize {
    WALKS.with(Cell::get)
}

/// The listing held for the directory `dir`, never a walk: `None` until
/// the first [`refresh_in`] of it is done.
pub fn held_in(dir: &Path) -> Option<Listing> {
    let held = HELD.lock().ok()?;
    held.get(dir)?.listing.clone()
}

/// Whether a walk of `dir` begun after `asked` is done, so what is held
/// says what was there then. Never a walk.
pub fn walked_since(dir: &Path, asked: Instant) -> bool {
    HELD.lock().is_ok_and(|held| {
        held.get(dir)
            .and_then(|h| h.walked)
            .is_some_and(|began| began >= asked)
    })
}

/// The editor has itself changed `dir`: each file of `made` is there
/// under its second name too, and those of `gone` are not there. The
/// listing held says so at once, with nothing read, and a walk out
/// since before cannot bring back what is gone: it is made again before
/// it is held.
pub fn changed_in(dir: &Path, made: &[(PathBuf, PathBuf)], gone: &[PathBuf]) {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let held = held.entry(dir.to_path_buf()).or_default();
    held.changes += 1;
    let Some(listing) = &mut held.listing else {
        return;
    };
    let mut entries = listing.entries.to_vec();
    let mut files = listing.files.to_vec();
    for (from, to) in made {
        let Some(stem) = to.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if files.iter().any(|f| f.path == *to) {
            continue;
        }
        if let Some(f) = files.iter().find(|f| f.path == *from).cloned() {
            files.push(File {
                name: beside(&f.name, stem),
                path: to.clone(),
                ..f
            });
        }
        if let Some(e) = entries.iter().find(|e| e.path == *from).cloned() {
            let bare = e
                .variant
                .and_then(|c| stem.strip_suffix(&format!(".{}", c.key())))
                .unwrap_or(stem);
            entries.push(Entry {
                name: beside(&e.name, bare),
                path: to.clone(),
                ..e
            });
        }
    }
    entries.retain(|e| !gone.contains(&e.path));
    files.retain(|f| !gone.contains(&f.path));
    in_order(&mut entries, &mut files);
    *listing = Listing {
        generation: next_generation(),
        entries: Arc::new(entries),
        files: Arc::new(files),
    };
}

fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed) + 1
}

/// The directory `dir` walked and its listing held. One that finds
/// nothing changed keeps the listing and its generation. It can take a
/// while: for a thread, not the window's.
///
/// Always the whole walk, where the profiles look at their folders'
/// clocks first: every look is on show, not one camera's, so every
/// file would be looked at anyway, and with its header kept that look
/// is all a file costs.
pub fn refresh_in(dir: &Path) -> Listing {
    #[cfg(any(test, feature = "testing"))]
    stall::never_here(dir);
    let _turn = WALKING.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let started = Instant::now();
        let changes = held_mut(|held| held.get(dir).map_or(0, |h| h.changes));
        #[cfg(any(test, feature = "testing"))]
        stall::wait(dir);
        // Walked with the held listing let go of, so [`held_in`] never
        // waits on a disk.
        let (entries, files) = walk_in(dir);
        let kept = held_mut(|held| {
            let held = held.entry(dir.to_path_buf()).or_default();
            // Changed by the editor since the walk began: what it found
            // may be from before.
            if held.changes != changes {
                return None;
            }
            held.walked = Some(started);
            if let Some(l) = &held.listing
                && *l.files == files
                && *l.entries == entries
            {
                return Some(l.clone());
            }
            log::info!("looks: {} read in {:.0?}", entries.len(), started.elapsed());
            let listing = Listing {
                generation: next_generation(),
                entries: Arc::new(entries),
                files: Arc::new(files),
            };
            held.listing = Some(listing.clone());
            Some(listing)
        });
        if let Some(listing) = kept {
            return listing;
        }
    }
}

fn held_mut<T>(with: impl FnOnce(&mut HashMap<PathBuf, Held>) -> T) -> T {
    with(&mut HELD.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A walk that does not return, for a test: a share that hangs.
#[cfg(any(test, feature = "testing"))]
pub mod stall {
    use super::*;
    use std::sync::Condvar;
    use std::thread::ThreadId;

    /// The directories whose walks wait, and the thread that has them
    /// wait: the test's window.
    static STALLED: Mutex<Vec<(PathBuf, ThreadId)>> = Mutex::new(Vec::new());
    static MOVED: Condvar = Condvar::new();

    /// While it is held, a walk of the directory waits after it has
    /// begun, and one asked of this thread panics.
    pub struct Stall(PathBuf);

    pub fn walks_of(dir: &Path) -> Stall {
        lock().push((dir.to_path_buf(), std::thread::current().id()));
        Stall(dir.to_path_buf())
    }

    impl Drop for Stall {
        fn drop(&mut self) {
            lock().retain(|(dir, _)| *dir != self.0);
            MOVED.notify_all();
        }
    }

    fn lock() -> std::sync::MutexGuard<'static, Vec<(PathBuf, ThreadId)>> {
        STALLED.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn never_here(dir: &Path) {
        let here = std::thread::current().id();
        let asked = lock().iter().any(|(d, t)| d == dir && *t == here);
        assert!(!asked, "a walk that hangs, on the window's thread");
    }

    pub(super) fn wait(dir: &Path) {
        let mut stalled = lock();
        while stalled.iter().any(|(d, _)| d == dir) {
            stalled = MOVED.wait(stalled).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Every look file under `dir`, those that will not read included, by
/// its path under it without the extension (so a variant's with its
/// curve): `profile_folder::walk`, within its bounds. A file whose path
/// no edit may name ([`is_a_name`]) is passed over with a word in the
/// log.
pub fn files_in(dir: &Path) -> Vec<(String, PathBuf)> {
    files_within(dir, BOUNDS)
}

fn files_within(dir: &Path, bounds: Bounds) -> Vec<(String, PathBuf)> {
    WALKS.with(|w| w.set(w.get() + 1));
    touched();
    let kind = profile_folder::Kind {
        extensions: &lut::EXTENSIONS,
        what: "looks",
        named_with_extension: false,
    };
    let mut found = profile_folder::walk(dir, kind, bounds, &mut |_| {});
    found.retain(|(name, path)| {
        let fine = is_a_name(name);
        if !fine {
            log::warn!("look {}: an edit cannot name it", path.display());
        }
        fine
    });
    found
}

/// A look file's header as last read, with the length and the clock it
/// was read at.
struct Header {
    len: u64,
    stamp: Option<SystemTime>,
    /// `None` for a file that would not read, said once in the log.
    info: Option<Info>,
}

static HEADERS: LazyLock<Mutex<HashMap<PathBuf, Header>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// How old a file's clock must be for its header to be taken as kept: a
/// refit of the same length landing within one tick of the file
/// system's time would otherwise keep the old one, as the develop key's
/// hash has it.
const SETTLED: Duration = Duration::from_secs(2);

/// What the look file at `path` says it is: the header kept while the
/// file's length and clock are those it was read at, else read again.
/// `None` for a file that will not read, and for what is no file.
pub fn info(path: &Path) -> Option<Info> {
    header(path)?.2
}

/// [`info`] with the length and the clock the file has now; `None` for
/// what is no file.
fn header(path: &Path) -> Option<(u64, Option<SystemTime>, Option<Info>)> {
    touched();
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let (len, stamp) = (meta.len(), meta.modified().ok());
    let settled = stamp
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age >= SETTLED);
    if settled
        && let Ok(headers) = HEADERS.lock()
        && let Some(h) = headers.get(path)
        && (h.len, h.stamp) == (len, stamp)
    {
        return Some((len, stamp, h.info.clone()));
    }
    let info = match Lut3d::info(path) {
        Ok(info) => Some(info),
        Err(e) => {
            log::warn!("look {}: {e}", path.display());
            None
        }
    };
    if let Ok(mut headers) = HEADERS.lock() {
        headers.insert(
            path.to_path_buf(),
            Header {
                len,
                stamp,
                info: info.clone(),
            },
        );
    }
    Some((len, stamp, info))
}

/// How much of the tables read is kept, in bytes: a table of 64 nodes an
/// axis, about 7 MB as a `.cube`, is 3 MB of it, so a pointer going down
/// a list finds the last twenty read already. The newest is kept
/// whatever its size.
const ROOM: usize = 64 * 1024 * 1024;

/// A look as one is asked for: the directory, the name, the curve.
type Asked = (PathBuf, String, DisplayCurve);

static TABLES: LazyLock<Files<Asked, Lut3d>> = LazyLock::new(|| {
    Files::new("look", ROOM, |t: &Lut3d| {
        std::mem::size_of_val(t.data.as_slice())
    })
});

/// The table in a file, read once and kept until the file changes.
///
/// A file that is missing, or that will not read, is remembered as
/// such, so the warning is said once rather than on every develop.
pub fn load(path: &Path) -> Option<Arc<Lut3d>> {
    TABLES.load(path, Lut3d::load)
}

/// The look [`look_under_in`] last came to for this name and curve in
/// `dir`, at the strength asked, with nothing looked at on disk: for the
/// window's thread. The outer `None` when it has not been read, or is no
/// longer kept; what is kept may be from before the file changed, so the
/// caller asks [`look_under_in`] on a thread as well.
pub fn kept_under_in(dir: &Path, look: &LookLut, curve: DisplayCurve) -> Option<Option<lut::Look>> {
    let Some(name) = look.acting() else {
        return Some(None);
    };
    let table = TABLES.peek(&(dir.to_path_buf(), name.to_string(), curve))?;
    Some(table.and_then(|t| lut::Look::new(t, look.strength).ok()))
}

/// Forget what has been read, so the next develop reads it again.
pub fn forget() {
    TABLES.forget();
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::look::{FITTED, table_for};

    /// A `.cube`'s text: a table that takes everything to one color,
    /// so a strength is easy to read off.
    fn flat_cube(to: [f32; 3]) -> String {
        let mut text = String::from("TITLE \"Flat\"\nLUT_3D_SIZE 2\n");
        for _ in 0..8 {
            text.push_str(&format!("{} {} {}\n", to[0], to[1], to[2]));
        }
        text
    }

    #[test]
    fn a_name_that_climbs_out_is_refused() {
        for bad in [
            "../../etc/passwd",
            "/etc/passwd",
            "",
            "sub/../../x",
            "sub//x",
            "sub/./x",
            "sub\\x",
        ] {
            assert!(path_for(bad).is_none(), "{bad}");
            assert!(tables_in(Path::new("/looks"), bad, DisplayCurve::Agx).is_empty());
        }
        // A folder under the directory is part of a name.
        let dir = Path::new("/looks");
        assert_eq!(
            tables_in(dir, "Film/Kodak/Portra", DisplayCurve::Agx),
            [
                dir.join("Film").join("Kodak").join("Portra.cube"),
                dir.join("Film").join("Kodak").join("Portra.agx.cube"),
            ]
        );
    }

    /// The directory read with its subfolders: a look in a folder named
    /// by its path, its variant beside it, a hidden folder and a file
    /// that is no table passed over; the look resolves from its folder.
    #[test]
    fn the_directory_is_read_with_its_subfolders() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("tree");
        let put = |file: &str, text: String| {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put("Top.cube", flat_cube([0.5; 3]));
        put("Film/Kodak/Portra.cube", flat_cube([1.0, 0.0, 0.0]));
        put(
            "Film/Kodak/Portra.agx.cube",
            flat_cube([0.0, 1.0, 0.0]).replacen(
                "LUT_3D_SIZE",
                "# display_curve: agx\nLUT_3D_SIZE",
                1,
            ),
        );
        put(".trash/Old.cube", flat_cube([0.0; 3]));
        put("Film/notes.txt", "not a look".into());
        let mut listed: Vec<(String, Option<DisplayCurve>)> = list_in(&dir)
            .into_iter()
            .map(|e| (e.name, e.variant))
            .collect();
        listed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.is_some().cmp(&b.1.is_some())));
        assert_eq!(
            listed,
            [
                ("Film/Kodak/Portra".to_string(), None),
                ("Film/Kodak/Portra".to_string(), Some(DisplayCurve::Agx)),
                ("Top".to_string(), None),
            ]
        );
        let under = |curve| {
            let look = LookLut {
                enabled: true,
                lut: LutChoice::Named("Film/Kodak/Portra".into()),
                strength: 1.0,
            };
            look_under_in(&dir, &look, curve).map(|l| l.lut.data[0])
        };
        assert_eq!(under(DisplayCurve::Channels), Some([1.0, 0.0, 0.0]));
        assert_eq!(under(DisplayCurve::Agx), Some([0.0, 1.0, 0.0]));
        let look = LookLut {
            enabled: true,
            lut: LutChoice::Named("Film/Kodak/Portra".into()),
            strength: 1.0,
        };
        assert!(is_there_in(&dir, &look));
        // Switched off, there and not applied.
        let off = LookLut {
            enabled: false,
            ..look
        };
        assert!(is_there_in(&dir, &off));
        assert!(look_under_in(&dir, &off, DisplayCurve::Channels).is_none());
    }

    /// A header is read once and kept while the file stands; a file
    /// rewritten is read again, and one taken away is let go.
    #[test]
    fn a_listing_reads_a_header_again_only_when_its_file_moved() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("headers");
        let path = dir.join("Sub").join("Look.cube");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Written with a clock `ago` seconds back.
        let write = |text: &str, ago: u64| {
            std::fs::write(&path, text).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - ago))
                .unwrap();
        };
        let title = || list_in(&dir).first().and_then(|e| e.title.clone());
        write(&flat_cube([0.5; 3]), 10);
        assert_eq!(title().as_deref(), Some("Flat"));
        // The same length and clock: the kept header is taken, so the
        // other title is not seen.
        write(&flat_cube([0.5; 3]).replace("Flat", "Fort"), 10);
        assert_eq!(title().as_deref(), Some("Flat"));
        // Another clock, then another length.
        write(&flat_cube([0.5; 3]).replace("Flat", "Fort"), 9);
        assert_eq!(title().as_deref(), Some("Fort"));
        write(&flat_cube([0.5; 3]).replace("Flat", "Flatter"), 9);
        assert_eq!(title().as_deref(), Some("Flatter"));
        // A file written just now is read, under its own clock; the two
        // differ in length, so a stall between these lines cannot pass
        // for a kept header.
        std::fs::write(&path, flat_cube([0.5; 3])).unwrap();
        let now = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(title().as_deref(), Some("Flat"));
        std::fs::write(&path, flat_cube([0.5; 3]).replace("Flat", "Fortress")).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(now).unwrap();
        drop(file);
        assert_eq!(title().as_deref(), Some("Fortress"));
        // A clock not yet passed is not settled either: the same length
        // and clock as kept, and read again.
        let ahead = SystemTime::now() + Duration::from_secs(3600);
        for word in ["Dune", "Dust"] {
            std::fs::write(&path, flat_cube([0.5; 3]).replace("Flat", word)).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(ahead).unwrap();
            drop(file);
            assert_eq!(title().as_deref(), Some(word));
        }
        std::fs::remove_file(&path).unwrap();
        assert!(list_in(&dir).is_empty());
        assert!(!HEADERS.lock().unwrap().contains_key(&path));
    }

    /// The walk's bounds hold for looks: no deeper, and no more kept.
    #[test]
    fn the_listing_keeps_to_the_bounds() {
        let dir = scratch("bounds");
        for file in ["A.cube", "B.cube", "One/C.cube", "One/Two/D.cube"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, flat_cube([0.5; 3])).unwrap();
        }
        let names = |bounds| -> Vec<String> {
            let found = files_within(&dir, bounds);
            found.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(BOUNDS), ["A", "B", "One/C", "One/Two/D"]);
        assert_eq!(names(Bounds { depth: 1, ..BOUNDS }), ["A", "B", "One/C"]);
        assert_eq!(names(Bounds { kept: 1, ..BOUNDS }), ["A"]);
        assert!(
            names(Bounds {
                examined: 2,
                ..BOUNDS
            })
            .is_empty()
        );
    }

    /// A name no edit may hold is not listed, at the top or in a folder.
    #[test]
    fn a_file_no_edit_may_name_is_passed_over() {
        let dir = scratch("unnamable");
        for file in ["a..b.cube", "v1..2/C.cube", "v1.2/D.cube"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, flat_cube([0.5; 3])).unwrap();
        }
        let names: Vec<String> = list_in(&dir).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["v1.2/D"]);
    }

    /// A pipe named like a table is never opened: reading one would
    /// wait for a writer that never comes.
    #[cfg(unix)]
    #[test]
    fn a_pipe_named_like_a_table_is_passed_over() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("pipe");
        std::fs::write(dir.join("Real.cube"), flat_cube([0.5; 3])).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(dir.join("Pipe.cube"))
            .status()
            .is_ok_and(|s| s.success());
        if made {
            let names: Vec<String> = list_in(&dir).into_iter().map(|e| e.name).collect();
            assert_eq!(names, ["Real"]);
            // Nor when an edit names it.
            assert!(load(&dir.join("Pipe.cube")).is_none());
            assert!(info(&dir.join("Pipe.cube")).is_none());
        }
    }

    /// The cache is one static for the whole process, and these tests
    /// say what is in it, so they take their turn rather than run
    /// alongside each other.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn scratch(what: &str) -> greycard_core::testing::Scratch {
        greycard_core::testing::Scratch::new(&format!("look-{what}"))
    }

    #[test]
    fn a_table_file_reads_once_and_is_kept() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("ok");
        let path = dir.join("Flat.cube");
        std::fs::write(&path, flat_cube([1.0, 0.0, 0.0])).unwrap();
        let table = load(&path).expect("it reads");
        assert_eq!(table.title.as_deref(), Some("Flat"));
        assert!(Arc::ptr_eq(&table, &load(&path).unwrap()));
        // Rewritten, it is read afresh: the length alone says so.
        std::fs::write(&path, flat_cube([0.125, 0.0, 0.0])).unwrap();
        let again = load(&path).expect("the new one reads");
        assert!(!Arc::ptr_eq(&table, &again));
        forget();
        assert!(!Arc::ptr_eq(&again, &load(&path).unwrap()));
    }

    #[test]
    fn a_file_that_is_not_a_table_resolves_to_nothing() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("junk");
        let path = dir.join("not-a-lut.cube");
        std::fs::write(&path, b"this is not a lookup table").unwrap();
        assert!(load(&path).is_none());
        // Twice: the second answer comes from the cache.
        assert!(load(&path).is_none());
    }

    #[test]
    fn a_missing_table_is_remembered_as_missing() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("missing");
        let path = dir.join("Not Here Yet.cube");
        assert!(load(&path).is_none());
        assert_eq!(TABLES.has(&path), Some(false));
        assert!(load(&path).is_none());
        std::fs::write(&path, flat_cube([0.5, 0.5, 0.5])).unwrap();
        assert!(load(&path).is_some());
    }

    /// On disk: a look's own file and its AgX variant beside it, each
    /// taking everything to one color. A picture on each curve takes
    /// its own table; a look with only a per-channel table is no look
    /// under AgX; a film preset applies under both; a stray `.agx`
    /// file that does not declare AgX is not taken as the variant.
    #[test]
    fn a_look_resolves_to_its_table_for_the_pictures_curve() {
        let _turn = ONE_AT_A_TIME.lock();
        use DisplayCurve::*;
        let dir = scratch("curves");
        let table = |file: &str, header: &str, to: [f32; 3]| {
            let text = flat_cube(to).replacen("LUT_3D_SIZE", &format!("{header}LUT_3D_SIZE"), 1);
            std::fs::write(dir.join(file), text).unwrap();
        };
        let fit = format!("# {FITTED}\n");
        table("R6.cube", &fit, [1.0, 0.0, 0.0]);
        table(
            "R6.agx.cube",
            &format!("{fit}# display_curve: agx\n"),
            [0.0, 1.0, 0.0],
        );
        table("R5.cube", &fit, [0.0, 0.0, 1.0]);
        table("R5.agx.cube", "# made by hand\n", [0.5, 0.5, 0.5]);
        table("Film.cube", "", [0.25, 0.25, 0.25]);
        table(
            "Ghost.agx.cube",
            &format!("{fit}# display_curve: channels\n"),
            [0.1; 3],
        );
        let under = |name: &str, curve| {
            let look = LookLut {
                enabled: true,
                lut: LutChoice::Named(name.into()),
                strength: 1.0,
            };
            look_under_in(&dir, &look, curve).map(|l| l.lut.data[0])
        };
        assert_eq!(under("R6", Channels), Some([1.0, 0.0, 0.0]));
        assert_eq!(under("R6", Agx), Some([0.0, 1.0, 0.0]));
        assert_eq!(under("R5", Channels), Some([0.0, 0.0, 1.0]));
        assert_eq!(under("R5", Agx), None);
        assert_eq!(under("Film", Agx), Some([0.25; 3]));
        assert_eq!(under("Film", Channels), Some([0.25; 3]));
        assert_eq!(under("Gone", Agx), None);
        // Whether a look is there at all agrees with the listing: a
        // variant counts only when it declares its curve.
        let named = |name: &str| LookLut {
            enabled: true,
            lut: LutChoice::Named(name.into()),
            strength: 1.0,
        };
        assert!(is_there_in(&dir, &named("R6")));
        assert!(is_there_in(&dir, &named("Film")));
        assert!(!is_there_in(&dir, &named("Ghost")));
        assert!(!is_there_in(&dir, &named("Gone")));
        assert_eq!(under("Ghost", Agx), None);
        assert_eq!(under("Ghost", Channels), None);
        // And the listing reads the same directory the same way.
        let entries = list_in(&dir);
        assert_eq!(table_for(&entries, "R6", Agx).unwrap().variant, Some(Agx));
        assert!(table_for(&entries, "R5", Agx).is_none());
        assert!(entries.iter().any(|e| e.name == "R5.agx"));
    }

    /// The directory the panel lists, and what a header read gives it.
    #[test]
    fn the_directory_lists_what_it_holds() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("list");
        std::fs::write(dir.join("Flat.cube"), flat_cube([1.0, 0.0, 0.0])).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a look").unwrap();
        let listed = list_in(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Flat");
        assert_eq!(listed[0].size, 2);
        // A header read keeps nothing: the table is only built for the
        // one that is chosen.
        assert!(TABLES.has(&listed[0].path).is_none());
    }

    /// The listing held: none before the first walk, the same one while
    /// nothing changes, and another when a table is added in a folder
    /// below, rewritten in place (its header the same), or taken away,
    /// and when the whole directory goes and comes back.
    #[test]
    fn the_listing_is_held_until_the_directory_changes() {
        let _turn = ONE_AT_A_TIME.lock();
        let scratch = scratch("held");
        let dir = scratch.join("looks");
        let put = |file: &str, to: [f32; 3]| {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, flat_cube(to)).unwrap();
        };
        let names =
            |l: &Listing| -> Vec<String> { l.entries.iter().map(|e| e.name.clone()).collect() };
        put("One.cube", [0.5; 3]);
        assert!(held_in(&dir).is_none(), "nothing walked yet");
        let first = refresh_in(&dir);
        assert_eq!(names(&first), ["One"]);
        let walks = walks_here();
        let held = held_in(&dir).unwrap();
        assert!(Arc::ptr_eq(&held.entries, &first.entries));
        assert_eq!(walks_here(), walks, "held, not walked");
        assert_eq!(refresh_in(&dir).generation, first.generation);

        put("Film/Two.cube", [0.5; 3]);
        assert_eq!(names(&held_in(&dir).unwrap()), ["One"], "until walked");
        let second = refresh_in(&dir);
        assert_eq!(names(&second), ["Film/Two", "One"]);
        assert_ne!(second.generation, first.generation);

        // Another table under the same header: the list reads the same,
        // and the chosen table is still to be read again.
        put("One.cube", [0.125; 3]);
        let third = refresh_in(&dir);
        assert_eq!(third.entries, second.entries);
        assert_ne!(third.generation, second.generation);

        std::fs::remove_file(dir.join("One.cube")).unwrap();
        assert_eq!(names(&refresh_in(&dir)), ["Film/Two"]);

        // The directory gone, as a share unmounted, and back.
        let away = scratch.join("away");
        std::fs::rename(&dir, &away).unwrap();
        let gone = refresh_in(&dir);
        assert!(gone.entries.is_empty());
        assert_eq!(refresh_in(&dir).generation, gone.generation);
        std::fs::rename(&away, &dir).unwrap();
        assert_eq!(names(&refresh_in(&dir)), ["Film/Two"]);
    }

    /// A rename or a removal of ours is in the listing held at once, by
    /// its names and nothing read; the walk after it agrees, and one that
    /// was out since before does not bring the old name back.
    #[test]
    fn a_change_of_ours_is_held_at_once_and_an_older_walk_does_not_undo_it() {
        let scratch = greycard_core::testing::Scratch::new("looks-changed");
        let dir = scratch.join("looks");
        let film = dir.join("Film");
        std::fs::create_dir_all(&film).unwrap();
        let cube = |file: &str, comment: &str| {
            let path = film.join(file);
            std::fs::write(&path, format!("{comment}{}", flat_cube([0.5; 3]))).unwrap();
            path
        };
        let own = cube("Neon.cube", "");
        let agx = cube("Neon.agx.cube", "# display_curve: agx\n");
        cube("Mono.cube", "");
        cube("Broken.cube", "LUT_3D_SIZE none\n");
        let names = |l: &Listing| -> Vec<(String, bool)> {
            l.entries
                .iter()
                .map(|e| (e.name.clone(), e.variant.is_some()))
                .collect()
        };
        let first = refresh_in(&dir);
        assert_eq!(first.files.len(), 4, "the one that will not read too");

        // Out since before the rename.
        let stalled = stall::walks_of(&dir);
        let walk = std::thread::spawn({
            let dir = dir.clone();
            move || refresh_in(&dir)
        });
        let made = [
            (own.clone(), film.join("Glow.cube")),
            (agx.clone(), film.join("Glow.agx.cube")),
        ];
        for (from, to) in &made {
            greycard_core::testing::rename_retry(from, to);
        }
        let touches = crate::disk::touches_here();
        changed_in(&dir, &made, &[own, agx]);
        let held = held_in(&dir).unwrap();
        assert_eq!(crate::disk::touches_here(), touches);
        assert_ne!(held.generation, first.generation);
        let want = [
            ("Film/Glow".to_string(), true),
            ("Film/Glow".to_string(), false),
            ("Film/Mono".to_string(), false),
        ];
        let mut got = names(&held);
        got.sort_by_key(|(name, variant)| (name.clone(), !variant));
        assert_eq!(got, want);
        assert!(held.files.iter().any(|f| f.name == "Film/Glow.agx"));
        drop(stalled);
        let walked = walk.join().unwrap();
        assert_eq!(*walked.entries, *held.entries);
        // A hard link or a rename keeps the file's length and clock, so
        // the walk finds nothing newer to show.
        assert_eq!(walked.generation, held.generation);
        assert_eq!(held_in(&dir).unwrap().generation, held.generation);
    }
}
