//! A store's files moved to another folder, as the user changes where
//! the models are kept: only what the registry names (each model's
//! folder, each runtime's, and the records at the store's root), each
//! copied whole and checked by its size. Nothing is removed
//! unless every copy landed and the switch to the new folder is
//! confirmed, so a move across drives that fails partway loses nothing,
//! and a folder that held other things keeps them.

use std::path::{Path, PathBuf};

use crate::Store;

/// What a move did: the files copied, those the new folder held
/// already (kept, not copied), the old copies removed,
/// whether the store is the new folder now, and the files that failed,
/// each with why. When any failed, nothing was removed and the store
/// stays where it was.
#[derive(Debug, Default, PartialEq)]
pub struct Moved {
    pub copied: usize,
    pub kept: usize,
    pub removed: usize,
    pub switched: bool,
    pub failed: Vec<(PathBuf, String)>,
}

/// The suffix a file is copied under until it is whole: a store never
/// reads one as a model's file.
const COPYING: &str = "moving";

/// The records kept at a store's root, which go with it.
const RECORDS: &[&str] = &["off_card.json", "providers.json"];

/// Why `a` and `b` are not two folders a move can go between: the same
/// folder by another path (a link, a bind mount, a case-blind file
/// system), or one inside the other. None when they can. Both must be
/// there.
pub fn overlap(a: &Path, b: &Path) -> Option<String> {
    let (ca, cb) = match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => (ca, cb),
        (Err(e), _) => return Some(format!("{}: {e}", a.display())),
        (_, Err(e)) => return Some(format!("{}: {e}", b.display())),
    };
    let same = ca == cb || same_file::is_same_file(a, b).unwrap_or(false);
    if same {
        Some("the same folder".into())
    } else if ca.starts_with(&cb) || cb.starts_with(&ca) {
        Some("one folder is inside the other".into())
    } else {
        None
    }
}

/// Move the store at `from` into the folder `to`, which must be there
/// and must not be `from` by another path nor inside it, nor it inside
/// `to`. Every fetch lock of both is held throughout, so no download,
/// in this process or another, writes to either meanwhile; one under
/// way fails the move. The files are copied first; when every one
/// landed, `switched` is called (the store is the new folder from
/// there) and says whether the switch is confirmed; only then are the
/// old copies removed, each where the new folder holds it at its size
/// and is not the same file, with the model folders it emptied. When
/// any copy failed, the copies this move made are removed again, the
/// switch is not made, and nothing of `from` is touched. A file the new
/// folder holds already at its size is kept and not copied (a record at
/// the root only when it is the same byte for byte); one of another size
/// is set aside under its name and [`ASIDE`], put back if the move is
/// undone and removed once the switch is confirmed. Nothing is written
/// where a link in `to` leads out of it: such a file fails the move.
pub fn move_store(from: &Path, to: &Path, switched: impl FnOnce() -> bool) -> Moved {
    let mut out = Moved::default();
    if !to.is_dir() {
        out.failed
            .push((to.to_path_buf(), "the new folder is not there".into()));
        return out;
    }
    if let Some(why) = overlap(from, to) {
        log::warn!(
            "model store: not moved from {} to {}: {why}",
            from.display(),
            to.display()
        );
        out.failed.push((to.to_path_buf(), why));
        return out;
    }
    let (old, new) = (Store::at(from), Store::at(to));
    let held = match (old.hold_every_fetch(), new.hold_every_fetch()) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(why), _) | (_, Err(why)) => {
            log::warn!("model store: not moved: {why}");
            out.failed.push((from.to_path_buf(), why));
            return out;
        }
    };
    let (files, dirs) = listed(&old);
    // Where writes may go: nothing of the move's lands outside `to`,
    // whatever links its folders hold.
    let within = match to.canonicalize() {
        Ok(c) => c,
        Err(e) => {
            out.failed.push((to.to_path_buf(), e.to_string()));
            return out;
        }
    };
    // The copies, all of them before anything is removed.
    let mut landed = Vec::new();
    let mut made = Vec::new();
    let mut asides = Vec::new();
    for (rel, bytes) in files {
        let source = from.join(&rel);
        let dest = to.join(&rel);
        let record = rel.parent() == Some(Path::new(""));
        if inside(&within, &dest).is_ok() && already(&source, &dest, bytes, record) {
            log::info!(
                "model store: {} is in the new folder already, kept",
                dest.display()
            );
            out.kept += 1;
            landed.push((source, dest, bytes));
            continue;
        }
        let copied = set_aside(&within, &dest).and_then(|aside| {
            let done = copy(&source, &dest, bytes, &within);
            match (done, aside) {
                (Ok(()), aside) => {
                    asides.extend(aside);
                    Ok(())
                }
                (Err(e), Some(aside)) => {
                    put_back(&aside);
                    Err(e)
                }
                (Err(e), None) => Err(e),
            }
        });
        match copied {
            Ok(()) => {
                out.copied += 1;
                made.push(dest.clone());
                landed.push((source, dest, bytes));
            }
            Err(e) => {
                log::warn!("model store: {} not moved: {e}", source.display());
                out.failed.push((source, e.to_string()));
            }
        }
    }
    if !out.failed.is_empty() {
        undo(&made, &asides, to);
        log::warn!(
            "model store: {} files would not copy; the models stay in {}",
            out.failed.len(),
            from.display()
        );
        return out;
    }
    if !switched() {
        undo(&made, &asides, to);
        log::warn!(
            "model store: the switch to {} was not confirmed; {} is left as it was",
            to.display(),
            from.display()
        );
        out.failed
            .push((to.to_path_buf(), "the switch was not confirmed".into()));
        return out;
    }
    out.switched = true;
    // What the new folder held in the copies' places goes once the
    // switch is confirmed, and not before.
    for (_, aside) in &asides {
        if let Err(e) = std::fs::remove_file(aside) {
            log::warn!("model store: {}: not removed: {e}", aside.display());
        }
    }
    // Each old copy goes only once the new one is there at its size,
    // looked at again now, and is not the old one itself.
    for (source, dest, bytes) in landed {
        // A record the old folder's was written to while the copies
        // were made: its entries go into the new one first, or it stays.
        if source.parent() == Some(from) && !same_bytes(&source, &dest) {
            if !merge_record(from, to, &source) {
                log::warn!(
                    "model store: {} changed during the move and would not merge; kept",
                    source.display()
                );
                out.failed
                    .push((source, "changed during the move, not merged".into()));
                continue;
            }
            log::info!(
                "model store: {} changed during the move; merged",
                source.display()
            );
            if let Err(e) = std::fs::remove_file(&source) {
                out.failed.push((source, e.to_string()));
            } else {
                out.removed += 1;
            }
            continue;
        }
        if !std::fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() == bytes) {
            log::warn!(
                "model store: {} is not whole in the new folder; the old copy stays",
                dest.display()
            );
            out.failed
                .push((source, "not whole in the new folder".into()));
            continue;
        }
        if same_file::is_same_file(&source, &dest).unwrap_or(true) {
            log::warn!(
                "model store: {} is {} itself, or cannot be told apart; kept",
                dest.display(),
                source.display()
            );
            continue;
        }
        match std::fs::remove_file(&source) {
            Ok(()) => out.removed += 1,
            Err(e) => {
                log::warn!("model store: {} copied, not removed: {e}", source.display());
                out.failed.push((source, e.to_string()));
            }
        }
    }
    // The model folders emptied, deepest first; one with anything else
    // in it stays, and the store's own folder always does.
    remove_empty(dirs);
    drop(held);
    log::info!(
        "model store: moved {} to {}: {} copied, {} there already, {} removed, {} failed",
        from.display(),
        to.display(),
        out.copied,
        out.kept,
        out.removed,
        out.failed.len()
    );
    out
}

/// What a move of `store` carries: the files under each model's folder
/// and each runtime's ([`crate::registry::kept_runtimes`]), by their
/// path from the store's root and their size, and the records at its
/// root; and the folders under those, the model folders among them.
/// Nothing else of the root's. Links are not followed. On Windows a
/// runtime's library loaded in this process cannot be removed from the
/// old folder once its copy has landed; the window's move leaves it
/// there and says so in the log.
fn listed(store: &Store) -> (Vec<(PathBuf, u64)>, Vec<PathBuf>) {
    let root = store.root();
    let mut tops: Vec<PathBuf> = crate::registry::MODELS
        .iter()
        .map(|m| store.dir(m))
        .chain(crate::registry::kept_runtimes().map(|r| store.runtime_dir(r)))
        .collect();
    tops.sort();
    tops.dedup();
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for top in tops {
        if std::fs::symlink_metadata(&top).is_ok_and(|m| m.is_dir()) {
            dirs.push(top.clone());
            walk(root, &top, &mut files, &mut dirs);
        }
    }
    for name in RECORDS {
        if let Ok(m) = std::fs::symlink_metadata(root.join(name))
            && m.is_file()
        {
            files.push((PathBuf::from(name), m.len()));
        }
    }
    (files, dirs)
}

fn walk(root: &Path, dir: &Path, files: &mut Vec<(PathBuf, u64)>, dirs: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            dirs.push(path.clone());
            walk(root, &path, files, dirs);
        } else if kind.is_file()
            && let (Ok(rel), Ok(meta)) = (path.strip_prefix(root), entry.metadata())
        {
            files.push((rel.to_path_buf(), meta.len()));
        }
    }
}

/// The copies a failed move made, removed again, what they replaced
/// put back, and the folders they left empty under `to` (not `to`
/// itself).
fn undo(made: &[PathBuf], asides: &[(PathBuf, PathBuf)], to: &Path) {
    let mut dirs = Vec::new();
    for file in made {
        if let Err(e) = std::fs::remove_file(file) {
            log::warn!("model store: {}: not removed: {e}", file.display());
        }
    }
    for aside in asides {
        put_back(aside);
    }
    for file in made {
        let mut up = file.parent();
        while let Some(dir) = up.filter(|d| *d != to && d.starts_with(to)) {
            dirs.push(dir.to_path_buf());
            up = dir.parent();
        }
    }
    dirs.sort();
    dirs.dedup();
    remove_empty(dirs);
}

/// The suffix a file the new folder held is kept under while a copy
/// takes its place, until the switch is confirmed or the move undone.
const ASIDE: &str = "moving-old";

/// `path` under `suffix` added to its name.
fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

/// A file (or a link) the new folder holds where a copy is to go,
/// renamed aside ([`ASIDE`]) so the move can put it back: the file and
/// where it went. None when nothing is there.
fn set_aside(within: &Path, dest: &Path) -> std::io::Result<Option<(PathBuf, PathBuf)>> {
    match std::fs::symlink_metadata(dest) {
        Ok(m) if !m.is_dir() => {
            inside(within, dest)?;
            // Never over an aside an earlier move left: a free name.
            let aside = (0..1000)
                .map(|n| match n {
                    0 => suffixed(dest, ASIDE),
                    n => suffixed(dest, &format!("{ASIDE}.{n}")),
                })
                .find(|a| std::fs::symlink_metadata(a).is_err())
                .ok_or_else(|| std::io::Error::other("no free name to set it aside under"))?;
            std::fs::rename(dest, &aside)?;
            Ok(Some((dest.to_path_buf(), aside)))
        }
        _ => Ok(None),
    }
}

/// A file set aside put back where it was.
fn put_back((dest, aside): &(PathBuf, PathBuf)) {
    if let Err(e) = std::fs::rename(aside, dest) {
        log::warn!(
            "model store: {} not put back as {}: {e}",
            aside.display(),
            dest.display()
        );
    }
}

/// Whether the new folder holds `source` already at `dest`: a file of
/// its own (not a link) at its size, or for a record at the store's
/// root, which a stale one of the same size could pass, byte for byte.
fn already(source: &Path, dest: &Path, bytes: u64, record: bool) -> bool {
    std::fs::symlink_metadata(dest).is_ok_and(|m| m.is_file() && m.len() == bytes)
        && (!record || same_bytes(source, dest))
}

/// Whether both read, and alike byte for byte.
fn same_bytes(a: &Path, b: &Path) -> bool {
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// The record `source` at the old store's root merged into the new
/// one's, by the record's own rules; whether every entry landed.
fn merge_record(from: &Path, to: &Path, source: &Path) -> bool {
    let name = source.file_name().unwrap_or_default();
    if name == "providers.json" {
        crate::runtime::record::merge(from, to)
    } else if name == "off_card.json" {
        crate::runtime::on_card::merge(from, to)
    } else {
        false
    }
}

/// Refused unless `path`'s folder, or the nearest of its folders that
/// is there, is inside `within` (a canonical path) once its links are
/// followed: a model's folder in the new one that links elsewhere
/// takes no write.
fn inside(within: &Path, path: &Path) -> std::io::Result<()> {
    let mut up = path.parent();
    while let Some(dir) = up {
        if std::fs::symlink_metadata(dir).is_ok() {
            let real = dir.canonicalize()?;
            return if real.starts_with(within) {
                Ok(())
            } else {
                Err(std::io::Error::other(format!(
                    "{} leads out of the new folder, to {}",
                    dir.display(),
                    real.display()
                )))
            };
        }
        up = dir.parent();
    }
    Err(std::io::Error::other(format!(
        "{}: no folder of it is there",
        path.display()
    )))
}

/// Each of `dirs` that is empty removed, deepest first.
fn remove_empty(mut dirs: Vec<PathBuf>) {
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for dir in dirs {
        let _ = std::fs::remove_dir(&dir);
    }
}

/// Copy `source` to `dest` under a name of its own until it is whole,
/// written through to the disk and checked at `bytes`, the size it was
/// listed at, then put in place. `dest`'s folder must be inside
/// `within` (canonical) before it is made and after, so no link in the
/// new folder takes the copy elsewhere. Nothing is left under the
/// copying name when it fails.
fn copy(source: &Path, dest: &Path, bytes: u64, within: &Path) -> std::io::Result<()> {
    inside(within, dest)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    inside(within, dest)?;
    let part = suffixed(dest, COPYING);
    // One left from before, a link included, is removed (the link, not
    // what it leads to), and the part is made new: never written through.
    match std::fs::symlink_metadata(&part) {
        Ok(m) if m.is_dir() => {
            return Err(std::io::Error::other(format!(
                "{} is a folder",
                part.display()
            )));
        }
        Ok(_) => std::fs::remove_file(&part)?,
        Err(_) => {}
    }
    let done = (|| {
        let mut from = std::fs::File::open(source)?;
        let mut into = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)?;
        std::io::copy(&mut from, &mut into)?;
        greycard_core::fs::sync_file(&into, &part, true)?;
        let got = into.metadata()?.len();
        drop(into);
        if got != bytes {
            return Err(std::io::Error::other(format!(
                "copied {got} bytes of {bytes}"
            )));
        }
        std::fs::rename(&part, dest)?;
        if !std::fs::symlink_metadata(dest).is_ok_and(|m| m.is_file()) {
            return Err(std::io::Error::other(format!(
                "{} is not a file of its own once copied",
                dest.display()
            )));
        }
        Ok(())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
        if let Some(parent) = dest.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::registry::REMOVE;
    use crate::registry::{SAM, SKY};

    fn scratch(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("move-{name}-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A model's file, by its folder in the store at `root`.
    fn model(root: &Path, m: &crate::Model, name: &str) -> PathBuf {
        Store::at(root).dir(m).join(name)
    }

    /// Every model's folder and the records go over; nothing is removed
    /// before the switch, and the model folders are gone after; the
    /// locks and the store's own folder stay.
    #[test]
    fn a_store_moves_whole_and_is_removed_after_the_switch() {
        let dir = scratch("whole");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"model a");
        put(&model(&from, &SAM, "LICENSE.txt"), b"license");
        put(&model(&from, &SKY, "sub/b.onnx"), b"model b");
        put(&from.join("off_card.json"), b"{}");
        put(&from.join(crate::store::LOCKS).join("x.lock"), b"");
        std::fs::create_dir_all(&to).unwrap();
        let moved = move_store(&from, &to, || {
            assert!(model(&from, &SAM, "a.onnx").is_file(), "not removed before");
            assert_eq!(
                std::fs::read(model(&to, &SAM, "a.onnx")).unwrap(),
                b"model a"
            );
            true
        });
        assert_eq!(moved.copied, 4, "{moved:?}");
        assert_eq!(moved.removed, 4);
        assert!(moved.switched && moved.failed.is_empty(), "{moved:?}");
        assert_eq!(
            std::fs::read(model(&to, &SKY, "sub/b.onnx")).unwrap(),
            b"model b"
        );
        assert_eq!(std::fs::read(to.join("off_card.json")).unwrap(), b"{}");
        assert!(!Store::at(&from).dir(&SAM).exists());
        assert!(!Store::at(&from).dir(&SKY).exists());
        assert!(from.is_dir(), "the store's own folder stays");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Only what the registry names moves: a stranger's file at the
    /// root and one in a folder no model has stay, untouched, as does
    /// the folder that holds it.
    #[test]
    fn nothing_but_the_models_moves() {
        let dir = scratch("strangers");
        let (from, to) = (dir.join("Downloads"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"model a");
        put(&from.join("holiday.jpg"), b"a picture");
        put(&from.join("taxes/2026.pdf"), b"a form");
        std::fs::create_dir_all(from.join("empty")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let moved = move_store(&from, &to, || true);
        assert_eq!((moved.copied, moved.removed), (1, 1), "{moved:?}");
        assert_eq!(
            std::fs::read(from.join("holiday.jpg")).unwrap(),
            b"a picture"
        );
        assert_eq!(
            std::fs::read(from.join("taxes/2026.pdf")).unwrap(),
            b"a form"
        );
        assert!(from.join("empty").is_dir());
        assert!(!to.join("holiday.jpg").exists() && !to.join("taxes").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file the new folder holds already at its size is kept, not
    /// written over; one of another size is replaced.
    #[test]
    fn a_file_already_there_at_its_size_is_kept() {
        let dir = scratch("kept");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"AAAA");
        put(&model(&from, &SAM, "b.onnx"), b"BBBB");
        put(&model(&to, &SAM, "a.onnx"), b"aaaa");
        put(&model(&to, &SAM, "b.onnx"), b"b");
        let moved = move_store(&from, &to, || true);
        assert_eq!((moved.kept, moved.copied, moved.removed), (1, 1, 2));
        assert_eq!(std::fs::read(model(&to, &SAM, "a.onnx")).unwrap(), b"aaaa");
        assert_eq!(std::fs::read(model(&to, &SAM, "b.onnx")).unwrap(), b"BBBB");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A copy that is not whole when the old one would go leaves the old
    /// one where it was.
    #[test]
    fn the_source_stays_until_its_copy_is_whole() {
        let dir = scratch("verify");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"whole file");
        put(&model(&from, &SAM, "b.onnx"), b"other");
        std::fs::create_dir_all(&to).unwrap();
        let moved = move_store(&from, &to, || {
            std::fs::write(model(&to, &SAM, "a.onnx"), b"cut").unwrap();
            true
        });
        assert_eq!(moved.removed, 1);
        assert_eq!(moved.failed.len(), 1, "{moved:?}");
        assert_eq!(
            std::fs::read(model(&from, &SAM, "a.onnx")).unwrap(),
            b"whole file"
        );
        assert!(!model(&from, &SAM, "b.onnx").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A copy that does not come out at the size listed fails, leaves
    /// nothing under either name, and is not taken as moved.
    #[test]
    fn a_copy_short_of_its_size_fails() {
        let dir = scratch("short");
        let (source, dest) = (dir.join("a.onnx"), dir.join("out/a.onnx"));
        put(&source, b"seven b");
        let within = dir.canonicalize().unwrap();
        assert!(copy(&source, &dest, 8, &within).is_err());
        assert!(!dest.exists());
        assert!(!dir.join("out/a.onnx.moving").exists());
        copy(&source, &dest, 7, &within).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"seven b");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file that cannot be copied fails the move: no switch, nothing
    /// of the old folder removed, and the copies made meanwhile taken
    /// back out of the new one.
    #[cfg(unix)]
    #[test]
    fn a_file_that_will_not_copy_fails_the_whole_move() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("unreadable");
        let (from, to) = (dir.join("old"), dir.join("new"));
        let a = model(&from, &SAM, "a.onnx");
        put(&a, b"secret");
        put(&model(&from, &SKY, "b.onnx"), b"open");
        put(&model(&to, &REMOVE, "theirs.onnx"), b"already there");
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o000)).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let readable = std::fs::File::open(&a).is_ok();
        let mut switched = false;
        let moved = move_store(&from, &to, || {
            switched = true;
            true
        });
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o644)).unwrap();
        if !readable {
            assert_eq!(moved.failed.len(), 1, "{moved:?}");
            assert!(!switched && !moved.switched);
            assert_eq!(moved.removed, 0);
            assert!(a.is_file() && model(&from, &SKY, "b.onnx").is_file());
            assert!(!Store::at(&to).dir(&SAM).exists());
            assert!(!Store::at(&to).dir(&SKY).exists(), "the copy undone");
            assert!(model(&to, &REMOVE, "theirs.onnx").is_file());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A switch that was not confirmed leaves every old copy where it
    /// was and takes the new ones back out.
    #[test]
    fn nothing_is_removed_when_the_switch_is_not_confirmed() {
        let dir = scratch("unswitched");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"a");
        std::fs::create_dir_all(&to).unwrap();
        let moved = move_store(&from, &to, || false);
        assert_eq!((moved.copied, moved.removed), (1, 0));
        assert!(!moved.switched);
        assert!(model(&from, &SAM, "a.onnx").is_file());
        assert!(!model(&to, &SAM, "a.onnx").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder inside the other either way round, or one that is not
    /// there, is refused before anything is copied.
    #[test]
    fn folders_inside_each_other_or_not_there_are_refused() {
        let dir = scratch("inside");
        let from = dir.join("old");
        put(&model(&from, &SAM, "a.onnx"), b"a");
        let inner = from.join("sub");
        std::fs::create_dir_all(&inner).unwrap();
        let outer = dir.clone();
        for to in [&inner, &outer] {
            let moved = move_store(&from, to, || panic!("no switch"));
            assert_eq!(moved.failed.len(), 1, "{to:?}");
            assert_eq!(moved.copied, 0);
        }
        // The store inside the folder picked.
        let moved = move_store(&inner, &from, || panic!("no switch"));
        assert_eq!(moved.failed.len(), 1);
        assert!(model(&from, &SAM, "a.onnx").is_file());
        assert!(!Store::at(&inner).dir(&SAM).exists());

        let gone = dir.join("unplugged/models");
        let moved = move_store(&from, &gone, || panic!("no switch"));
        assert_eq!(moved.failed.len(), 1);
        assert!(model(&from, &SAM, "a.onnx").is_file());
        assert!(!dir.join("unplugged").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The same folder by another path (a link here; a bind mount or a
    /// case-blind file system the same way): refused, and every model
    /// is still there.
    #[cfg(unix)]
    #[test]
    fn the_same_folder_by_another_path_is_refused() {
        let dir = scratch("link");
        let from = dir.join("old");
        put(&model(&from, &SAM, "a.onnx"), b"a");
        let link = dir.join("link");
        std::os::unix::fs::symlink(&from, &link).unwrap();
        assert!(overlap(&from, &link).is_some());
        let moved = move_store(&from, &link, || panic!("no switch"));
        assert_eq!(moved.failed.len(), 1);
        assert_eq!(moved.removed, 0);
        assert_eq!(std::fs::read(model(&from, &SAM, "a.onnx")).unwrap(), b"a");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A download under way in either folder holds the move off: it
    /// fails before anything is copied.
    #[test]
    fn a_download_under_way_fails_the_move() {
        let dir = scratch("locked");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"a");
        std::fs::create_dir_all(&to).unwrap();
        let busy = Store::at(&to).hold_every_fetch().expect("free");
        let moved = move_store(&from, &to, || panic!("no switch"));
        assert_eq!(moved.failed.len(), 1, "{moved:?}");
        assert_eq!(moved.copied, 0);
        drop(busy);
        let moved = move_store(&from, &to, || true);
        assert!(moved.switched, "{moved:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A model's folder in the new one that links out of it, here to
    /// a folder beside it: nothing is written or replaced through it,
    /// a file there at its size is not taken as kept, and the move
    /// fails with the old folder as it was.
    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_new_folder_takes_no_write() {
        let dir = scratch("link-out");
        let (from, to, outside) = (dir.join("old"), dir.join("new"), dir.join("outside"));
        put(&model(&from, &SAM, "a.onnx"), b"model a");
        put(&model(&from, &SAM, "b.onnx"), b"model b");
        put(&outside.join("a.onnx"), b"theirs!");
        put(&outside.join("b.onnx"), b"other size");
        std::fs::create_dir_all(&to).unwrap();
        std::os::unix::fs::symlink(&outside, Store::at(&to).dir(&SAM)).unwrap();
        let moved = move_store(&from, &to, || panic!("no switch"));
        assert!(!moved.switched);
        assert_eq!((moved.kept, moved.copied, moved.removed), (0, 0, 0));
        assert_eq!(moved.failed.len(), 2, "{moved:?}");
        assert_eq!(std::fs::read(outside.join("a.onnx")).unwrap(), b"theirs!");
        assert_eq!(
            std::fs::read(outside.join("b.onnx")).unwrap(),
            b"other size"
        );
        let mut names: Vec<_> = std::fs::read_dir(&outside)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["a.onnx", "b.onnx"], "nothing written beside them");
        assert_eq!(
            std::fs::read(model(&from, &SAM, "a.onnx")).unwrap(),
            b"model a"
        );
        assert_eq!(
            std::fs::read(model(&from, &SAM, "b.onnx")).unwrap(),
            b"model b"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file the new folder held at another size is set aside while
    /// its copy takes its place: back, byte for byte, when the move
    /// fails; gone once a move's switch is confirmed.
    #[test]
    fn a_file_replaced_is_put_back_when_the_move_fails() {
        let dir = scratch("aside");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"the source");
        put(&model(&to, &SAM, "a.onnx"), b"theirs");
        let moved = move_store(&from, &to, || {
            assert_eq!(
                std::fs::read(model(&to, &SAM, "a.onnx")).unwrap(),
                b"the source"
            );
            false
        });
        assert!(!moved.switched);
        assert_eq!(
            std::fs::read(model(&to, &SAM, "a.onnx")).unwrap(),
            b"theirs"
        );
        assert!(!model(&to, &SAM, "a.onnx.moving-old").exists());
        assert!(model(&from, &SAM, "a.onnx").is_file());

        let moved = move_store(&from, &to, || true);
        assert!(moved.switched && moved.failed.is_empty(), "{moved:?}");
        assert_eq!(
            std::fs::read(model(&to, &SAM, "a.onnx")).unwrap(),
            b"the source"
        );
        assert!(!model(&to, &SAM, "a.onnx.moving-old").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The records at the store's root are kept only when the same byte
    /// for byte: one of the same size that differs is replaced by the
    /// source's.
    #[test]
    fn a_record_is_kept_only_when_the_same() {
        let dir = scratch("records");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&from.join("off_card.json"), b"{\"new\": 1}");
        put(&to.join("off_card.json"), b"{\"old\": 1}");
        put(&from.join("providers.json"), b"same");
        put(&to.join("providers.json"), b"same");
        let moved = move_store(&from, &to, || true);
        assert!(moved.switched, "{moved:?}");
        assert_eq!((moved.copied, moved.kept), (1, 1));
        assert_eq!(
            std::fs::read(to.join("off_card.json")).unwrap(),
            b"{\"new\": 1}"
        );
        assert_eq!(std::fs::read(to.join("providers.json")).unwrap(), b"same");
        assert!(!to.join("off_card.json.moving-old").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A part left in the new folder as a link to a file elsewhere is
    /// not written through: the link goes, the copy is a file of its
    /// own, and what it led to is untouched.
    #[cfg(unix)]
    #[test]
    fn a_part_left_as_a_link_is_not_written_through() {
        let dir = scratch("part-link");
        let (from, to) = (dir.join("old"), dir.join("new"));
        let victim = dir.join("victim.txt");
        put(&victim, b"keep me");
        put(&model(&from, &SAM, "a.onnx"), b"model a");
        std::fs::create_dir_all(Store::at(&to).dir(&SAM)).unwrap();
        std::os::unix::fs::symlink(&victim, model(&to, &SAM, "a.onnx.moving")).unwrap();
        let moved = move_store(&from, &to, || true);
        assert!(moved.switched && moved.failed.is_empty(), "{moved:?}");
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep me");
        let dest = model(&to, &SAM, "a.onnx");
        assert!(std::fs::symlink_metadata(&dest).unwrap().is_file());
        assert_eq!(std::fs::read(&dest).unwrap(), b"model a");
        assert!(std::fs::symlink_metadata(model(&to, &SAM, "a.onnx.moving")).is_err());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An aside an earlier move left is never replaced: this move's goes
    /// under a free name, and both are as they were once it is undone.
    #[test]
    fn an_earlier_aside_is_not_replaced() {
        let dir = scratch("aside-taken");
        let (from, to) = (dir.join("old"), dir.join("new"));
        put(&model(&from, &SAM, "a.onnx"), b"the source");
        put(&model(&to, &SAM, "a.onnx"), b"theirs");
        put(&model(&to, &SAM, "a.onnx.moving-old"), b"an earlier one");
        let moved = move_store(&from, &to, || {
            assert_eq!(
                std::fs::read(model(&to, &SAM, "a.onnx.moving-old.1")).unwrap(),
                b"theirs"
            );
            false
        });
        assert!(!moved.switched);
        assert_eq!(
            std::fs::read(model(&to, &SAM, "a.onnx")).unwrap(),
            b"theirs"
        );
        assert_eq!(
            std::fs::read(model(&to, &SAM, "a.onnx.moving-old")).unwrap(),
            b"an earlier one"
        );
        assert!(!model(&to, &SAM, "a.onnx.moving-old.1").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The records written in the old folder while the copies were made
    /// are merged into the new folder's before the old ones go.
    #[test]
    fn records_written_during_the_move_are_merged() {
        use crate::runtime::{Held, OnCard, Provider, record};
        let dir = scratch("records-late");
        let (from, to) = (dir.join("old"), dir.join("new"));
        let entry = |hash: &str| {
            record::test_entry(
                "sky",
                hash,
                Provider::Cpu,
                "a",
                "b",
                record::Outcome::Worked,
            )
        };
        record::write(&from, &[entry("first")]);
        Held::new().put_off(&[OnCard::new(&from, "sky", "h1", "a", "b")]);
        std::fs::create_dir_all(&to).unwrap();
        let moved = move_store(&from, &to, || {
            record::write(&from, &[entry("first"), entry("later")]);
            Held::new().put_off(&[OnCard::new(&from, "sam", "h2", "a", "b")]);
            true
        });
        assert!(moved.switched && moved.failed.is_empty(), "{moved:?}");
        assert_eq!(record::read(&to), vec![entry("first"), entry("later")]);
        let off = std::fs::read_to_string(to.join("off_card.json")).unwrap();
        assert!(off.contains("\"sky\"") && off.contains("\"sam\""), "{off}");
        assert!(!from.join("providers.json").exists());
        assert!(!from.join("off_card.json").exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }
}
