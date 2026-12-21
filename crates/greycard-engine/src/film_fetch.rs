//! The film data's download, when the user asks for it: the packs this
//! build pins (`greycard_film::SPEKTRAFILM`, and the black and white
//! profiles `greycard_film::SPEKTRAFILM_BW`), every file from its
//! upstream repository's raw file at the pinned commit, through the
//! models' downloader (`greycard_ai::whole`): each file size-capped and
//! hashed before it is kept, each pack whole or not there, and a note
//! of each file's license and source kept beside it. To the user it is
//! one download. Nothing fetches it unasked: not at start, not in a
//! headless export, not the command line.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock};

use greycard_ai::registry::File;
use greycard_ai::store::{Error, Progress};
use greycard_film::{COUPLERS, NEGS, Pack, PackEntry, SPEKTRAFILM, SPEKTRAFILM_BW, Store};

/// What a file of the pack may be used under, for the window to say.
pub use greycard_film::{FileLicense, License};

/// The note's name beside the pack's files: what they are, where each
/// came from, and its license.
pub const NOTE: &str = "LICENSE.txt";

/// The pack the editor offers, by whose name the download goes.
pub const ENTRY: PackEntry = SPEKTRAFILM;

/// What the one download fetches, in order: the required base pack and
/// coupler presets, then the extra profile packs read into it.
pub const ENTRIES: [PackEntry; 4] = [SPEKTRAFILM, COUPLERS, SPEKTRAFILM_BW, NEGS];

/// [`ENTRIES`]' files as the downloader takes them, an entry a list;
/// none when an entry has nowhere to be fetched from.
static FILES: LazyLock<Option<Vec<Vec<File>>>> = LazyLock::new(|| {
    ENTRIES
        .iter()
        .map(|entry| {
            entry
                .files
                .iter()
                .map(|f| {
                    let url: &'static str = Box::leak(entry.url(f)?.into_boxed_str());
                    Some(file(f, url))
                })
                .collect()
        })
        .collect()
});

/// One file of a pack as the downloader takes it: its path in the pack
/// as its name, from `url`.
pub fn file(f: &greycard_film::PackFile, url: &'static str) -> File {
    File {
        name: f.path,
        url,
        bytes: f.bytes,
        sha256: f.sha256,
    }
}

/// Whether the download can be offered: every entry's licenses known
/// and a source to fetch it from.
pub fn offerable() -> bool {
    ENTRIES.iter().all(PackEntry::offerable)
}

/// The size of the whole download, for an offer.
pub fn bytes() -> u64 {
    ENTRIES.iter().map(PackEntry::bytes).sum()
}

/// The host the files come from, for an offer; none unless every file
/// comes from the one host.
pub fn host() -> Option<&'static str> {
    let files = FILES.as_ref()?;
    let host = |f: &File| f.url.split('/').nth(2);
    let first = host(files.first()?.first()?)?;
    files
        .iter()
        .flatten()
        .all(|f| host(f) == Some(first))
        .then_some(first)
}

/// The licenses for a listing, as [`PackEntry::licenses`] gives one
/// entry's: the profiles', then the other files', each none unless
/// every entry that has such files agrees.
pub fn licenses() -> (Option<FileLicense>, Option<FileLicense>) {
    let agreed = |of: Vec<Option<FileLicense>>| {
        let first = (*of.first()?)?;
        of.iter().all(|l| *l == Some(first)).then_some(first)
    };
    let has = |e: &PackEntry, profiles: bool| {
        e.files.iter().any(|f| {
            (f.path.starts_with("profiles/") || f.path.starts_with("presets/")) == profiles
                && f.path != greycard_film::pack::layout::LICENSE
        })
    };
    let profiles = ENTRIES
        .iter()
        .filter(|e| has(e, true))
        .map(|e| e.licenses().0)
        .collect();
    let rest = ENTRIES
        .iter()
        .filter(|e| has(e, false))
        .map(|e| e.licenses().1)
        .collect();
    (agreed(profiles), agreed(rest))
}

/// The bytes a download would fetch, for an offer: those of the
/// entries `pack`, as read, lacks; the whole when it lacks none (the
/// data here, shown at its size) or there is no pack. Decided from the
/// pack as read, never the disk, so the window may ask it.
pub fn bytes_wanted(pack: Option<&Pack>) -> u64 {
    let missing: u64 = ENTRIES
        .iter()
        .filter(|e| !pack.is_some_and(|p| e.is_in(p)))
        .map(PackEntry::bytes)
        .sum();
    if missing == 0 { bytes() } else { missing }
}

/// Whether `pack`, as read, holds every entry: the film data is all
/// here, and the download is not offered again. A pack read without
/// the black and white profiles is not.
pub fn complete(pack: Option<&Pack>) -> bool {
    pack.is_some_and(|p| ENTRIES.iter().all(|e| e.is_in(p)))
}

/// Fetch [`ENTRIES`] into the user's store, in order, and read the pack
/// again, so the develop and the panel have it from here on
/// (`film::reload`). An entry there whose pinned files all pass their
/// size and hash is neither fetched again nor removed, whatever else
/// is beside it; one with a file that fails is replaced whole, decided
/// under the fetch's lock (`greycard_ai::whole::fetch`). `progress`
/// hears of the whole download, an entry had counted as come. `stop`
/// ends it, leaving nothing of the entry under way.
///
/// The first entry failing ends it. A later one failing leaves the
/// first in place and read, and is the error: the download is offered
/// again for what is missing ([`complete`]).
pub fn fetch(stop: &Arc<AtomicBool>, mut progress: impl FnMut(Progress)) -> Result<(), String> {
    let store = Store::user().map_err(|e| e.to_string())?;
    let lists = FILES
        .as_deref()
        .ok_or("the film data has nowhere to be fetched from")?;
    let failed = match fetch_each(&store, &ENTRIES, lists, stop, &mut progress) {
        Ok(()) => None,
        Err((0 | 1, e)) => return Err(e.to_string()),
        Err((_, e)) => Some(e.to_string()),
    };
    let read = crate::film::reload();
    if let Some(why) = failed {
        return Err(why);
    }
    // One failure the window is told, the pack's own; why is the log's.
    let unread = "the film data came but does not read";
    match read {
        Some(p) if complete(Some(&p)) => Ok(()),
        Some(_) => {
            tracing::warn!("film: extra profiles came but do not read");
            Err(unread.into())
        }
        None => Err(unread.into()),
    }
}

/// Fetch `entries`, each with its `lists` (as [`file`] makes them), into
/// `store` in order, [`fetch_into`] each, `progress` hearing of them all
/// as one. Stops at the first that fails, which is said by its place:
/// those before it are in place.
pub fn fetch_each(
    store: &Store,
    entries: &[PackEntry],
    lists: &[Vec<File>],
    stop: &Arc<AtomicBool>,
    mut progress: impl FnMut(Progress),
) -> Result<(), (usize, Error)> {
    // Only what is to come counts: an entry already here whole (as
    // `whole::fetch` decides it) is neither fetched nor counted, so a
    // download of the rest goes from none to all of the rest.
    let here: Vec<bool> = entries
        .iter()
        .zip(lists)
        .map(|(entry, files)| greycard_ai::whole::whole(&store.dir(entry), files))
        .collect();
    let total = entries
        .iter()
        .zip(&here)
        .filter(|(_, here)| !**here)
        .map(|(e, _)| e.bytes())
        .sum();
    let mut before = 0;
    for (i, (entry, files)) in entries.iter().zip(lists).enumerate() {
        if here[i] {
            continue;
        }
        fetch_into(store, entry, files, stop, |p| {
            progress(Progress {
                file: p.file,
                done: before + p.done,
                total,
            })
        })
        .map_err(|e| {
            tracing::warn!("film: {} did not come: {e}", entry.id);
            (i, e)
        })?;
        before += entry.bytes();
    }
    Ok(())
}

/// Fetch `entry`'s `files` (as [`file`] makes them, in its order) into
/// `store`, whole or not at all, with the license note beside them.
/// Not for an entry that is not offerable (a license unstated).
pub fn fetch_into(
    store: &Store,
    entry: &PackEntry,
    files: &[File],
    stop: &Arc<AtomicBool>,
    progress: impl FnMut(Progress),
) -> Result<(), Error> {
    if !entry.offerable() {
        return Err(Error::Io(std::io::Error::other(format!(
            "{} is not offered: a file's license is unstated, or it has no source",
            entry.id
        ))));
    }
    if files.len() != entry.files.len()
        || files
            .iter()
            .zip(entry.files)
            .any(|(a, b)| a.name != b.path || a.bytes != b.bytes || a.sha256 != b.sha256)
    {
        return Err(Error::Io(std::io::Error::other(format!(
            "{}: the files asked for are not the entry's",
            entry.id
        ))));
    }
    let note = entry.license_note();
    greycard_ai::whole::fetch(
        &store.dir(entry),
        files,
        Some((NOTE, &note)),
        stop,
        progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_ai::whole::testing::{Answer, serve};
    use greycard_film::PackFile;
    use greycard_film::store::{CC_BY_SA_4, UNSTATED};

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-film-fetch-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        dir
    }

    /// The real entry's files are fetched from upstream's raw files at
    /// the pinned commit, in the entry's order, its offer's numbers its
    /// own; the editor fetches only when asked, so nothing here touches
    /// the network.
    #[test]
    fn the_pack_is_fetched_from_upstream_at_its_commit() {
        let lists = FILES.as_deref().unwrap();
        assert_eq!(lists.len(), 4);
        for (list, (entry, base)) in lists.iter().zip([
            (
                SPEKTRAFILM,
                "https://raw.githubusercontent.com/andreavolpato/spektrafilm/3bb2c2d2801ff68b92019cf1dbcbb133d60832bc/src/spektrafilm/data",
            ),
            (
                COUPLERS,
                "https://raw.githubusercontent.com/noahhaasis/negs/980849c9d5b6ddcde4f85db2f0877c46f1576857/data",
            ),
            (
                SPEKTRAFILM_BW,
                "https://raw.githubusercontent.com/darktable-org/darktable-spektrafilm/b15cfe18fb35ec15084f78c986b0ebc730338e6e/packs/0.3.3",
            ),
            (
                NEGS,
                "https://raw.githubusercontent.com/noahhaasis/negs/980849c9d5b6ddcde4f85db2f0877c46f1576857/data",
            ),
        ]) {
            assert_eq!(list.len(), entry.files.len());
            for (f, p) in list.iter().zip(entry.files) {
                assert_eq!(f.url, format!("{base}/{}", p.path));
                assert_eq!((f.name, f.bytes, f.sha256), (p.path, p.bytes, p.sha256));
            }
        }
        assert_eq!(host(), Some("raw.githubusercontent.com"));
        assert_eq!(
            bytes(),
            SPEKTRAFILM.bytes() + COUPLERS.bytes() + SPEKTRAFILM_BW.bytes() + NEGS.bytes()
        );
        assert!((14_000_000..15_000_000).contains(&bytes()));
        assert!(offerable());
        // One line of licenses for both: the profiles' CC BY-SA 4.0 in
        // each, the rest the spektrafilm repository's.
        assert_eq!(
            licenses(),
            (
                Some(greycard_film::store::CC_BY_SA_4),
                Some(greycard_film::store::SPEKTRAFILM_REPOSITORY)
            )
        );
    }

    /// The pack and an entry of profiles fetched as one: the second
    /// offline leaves the first landed and had, says which failed, and
    /// keeps nothing of the second; asked again, only the second is
    /// fetched, and progress counts the first as come.
    #[test]
    fn a_failed_second_entry_leaves_the_first() {
        let root = scratch("second");
        let store = Store::at(&root);
        let bodies: Vec<(String, Vec<u8>)> = vec![
            ("license/L.txt".into(), b"License: CC BY-SA 4.0\n".to_vec()),
            ("profiles/a.json".into(), b"{}".repeat(5000)),
            ("profiles/b.json".into(), b"[]".repeat(300)),
        ];
        let offline = Arc::new(AtomicBool::new(true));
        let gate = offline.clone();
        let served = serve(bodies.clone(), move |path, _| {
            if path.ends_with("b.json") && gate.load(std::sync::atomic::Ordering::Relaxed) {
                Answer::Status(404)
            } else {
                Answer::Whole
            }
        });
        let pin = |which: &[usize]| -> &'static [PackFile] {
            Box::leak(
                which
                    .iter()
                    .map(|&i| {
                        let (p, b) = &bodies[i];
                        PackFile {
                            path: Box::leak(p.clone().into_boxed_str()),
                            bytes: b.len() as u64,
                            sha256: Box::leak(greycard_film::pack::sha256_hex(b).into_boxed_str()),
                            license: CC_BY_SA_4,
                        }
                    })
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            )
        };
        let mirror: &'static str = Box::leak(served.base.clone().into_boxed_str());
        let first = PackEntry {
            id: "test-first",
            mirror: Some(mirror),
            files: pin(&[0, 1]),
            ..SPEKTRAFILM
        };
        let second = PackEntry {
            id: "test-second",
            mirror: Some(mirror),
            files: pin(&[2]),
            ..SPEKTRAFILM_BW
        };
        let entries = [first, second];
        let lists: Vec<Vec<File>> = entries
            .iter()
            .map(|e| {
                e.files
                    .iter()
                    .map(|f| file(f, Box::leak(e.url(f).unwrap().into_boxed_str())))
                    .collect()
            })
            .collect();
        let go = Arc::new(AtomicBool::new(false));
        let failed = fetch_each(&store, &entries, &lists, &go, |_| {});
        assert!(matches!(failed, Err((1, _))), "{failed:?}");
        assert!(store.have(&first), "the first landed");
        assert!(!store.have(&second));
        assert!(!store.dir(&second).exists(), "nothing of the second");

        offline.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut heard = Vec::new();
        fetch_each(&store, &entries, &lists, &go, |p| {
            heard.push((p.done, p.total))
        })
        .unwrap();
        assert!(store.have(&first) && store.have(&second));
        assert_eq!(
            served.asked_for("profiles/a.json"),
            1,
            "the first not again"
        );
        // The rest from none to all of it, the first not counted.
        assert_eq!(heard.first().unwrap().0, 0);
        assert!(heard.iter().all(|&(_, t)| t == second.bytes()));
        assert_eq!(heard.last().unwrap().0, second.bytes());

        // A fresh store hears of the whole, from none.
        let fresh = Store::at(root.join("fresh"));
        let mut heard = Vec::new();
        fetch_each(&fresh, &entries, &lists, &go, |p| {
            heard.push((p.done, p.total))
        })
        .unwrap();
        let total = first.bytes() + second.bytes();
        assert_eq!(heard.first().unwrap().0, 0);
        assert!(heard.iter().all(|&(_, t)| t == total));
        assert_eq!(heard.last().unwrap().0, total);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The film data is all here only when the pack as read holds every
    /// entry at its pinned hashes: the base alone, a black and white
    /// profile missing or at another hash, or no pack, is not.
    #[test]
    fn the_data_is_here_only_with_every_entry() {
        assert!(!complete(None));
        let mut pack = (*crate::film::made_pack()).clone();
        assert!(!complete(Some(&pack)));
        for entry in ENTRIES {
            for f in entry.files {
                pack.hashes.insert(f.path.into(), f.sha256.into());
            }
        }
        assert!(complete(Some(&pack)));
        let mut base_alone = pack.clone();
        for f in SPEKTRAFILM_BW.files.iter().chain(NEGS.files) {
            base_alone.hashes.remove(f.path);
        }
        assert!(SPEKTRAFILM.is_in(&base_alone));
        assert!(!complete(Some(&base_alone)));
        // Offered, the rest's size alone; with nothing or everything
        // read, the whole.
        assert_eq!(
            bytes_wanted(Some(&base_alone)),
            SPEKTRAFILM_BW.bytes() + NEGS.bytes()
        );
        assert_eq!(bytes_wanted(None), bytes());
        assert_eq!(bytes_wanted(Some(&pack)), bytes());
        let mut one_missing = pack.clone();
        one_missing.hashes.remove(SPEKTRAFILM_BW.files[2].path);
        assert!(!complete(Some(&one_missing)));
        let mut changed = pack;
        changed
            .hashes
            .insert(SPEKTRAFILM_BW.files[0].path.into(), "0".repeat(64));
        assert!(!complete(Some(&changed)));
    }

    /// Every pack this build knows can stand in one directory with its
    /// note on every OS: no name twice, none another's but for case (as
    /// Windows and macOS see them), none a file where another needs a
    /// folder. A pack that fails here would never land on some OS.
    #[test]
    fn every_packs_names_stand_together_with_the_note() {
        assert!(!greycard_film::PACKS.is_empty());
        for entry in greycard_film::PACKS {
            let files: Vec<File> = entry.files.iter().map(|f| file(f, "")).collect();
            assert_eq!(
                greycard_ai::whole::names_fit(&files, Some(NOTE)),
                Ok(()),
                "{}",
                entry.id
            );
        }
    }

    /// A made-up entry served from the loopback lands whole in the
    /// store, with its note, and is had; one with an unstated license
    /// is refused before anything is asked.
    #[test]
    fn an_entry_lands_whole_with_its_note() {
        let root = scratch("lands");
        let store = Store::at(&root);
        let bodies: Vec<(String, Vec<u8>)> = vec![
            ("license/L.txt".into(), b"License: CC BY-SA 4.0\n".to_vec()),
            ("profiles/a.json".into(), b"{}".repeat(5000)),
        ];
        let served = serve(bodies.clone(), |_, _| Answer::Whole);
        let pinned: Vec<PackFile> = bodies
            .iter()
            .map(|(p, b)| PackFile {
                path: Box::leak(p.clone().into_boxed_str()),
                bytes: b.len() as u64,
                sha256: Box::leak(greycard_film::pack::sha256_hex(b).into_boxed_str()),
                license: CC_BY_SA_4,
            })
            .collect();
        let entry = PackEntry {
            id: "test-pack",
            mirror: Some(Box::leak(served.base.clone().into_boxed_str())),
            files: Box::leak(pinned.into_boxed_slice()),
            ..SPEKTRAFILM
        };
        let files: Vec<File> = entry
            .files
            .iter()
            .map(|f| file(f, Box::leak(entry.url(f).unwrap().into_boxed_str())))
            .collect();
        let go = Arc::new(AtomicBool::new(false));
        fetch_into(&store, &entry, &files, &go, |_| {}).unwrap();
        assert!(store.have(&entry));
        let note = std::fs::read_to_string(store.dir(&entry).join(NOTE)).unwrap();
        assert_eq!(note, entry.license_note());
        assert_eq!(served.asked_for("profiles/a.json"), 1);

        let unstated: &'static [PackFile] = Box::leak(
            entry
                .files
                .iter()
                .map(|f| PackFile {
                    license: UNSTATED,
                    ..*f
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        let held = PackEntry {
            id: "held-pack",
            files: unstated,
            ..entry
        };
        let asked = served.asked.lock().unwrap().len();
        assert!(fetch_into(&store, &held, &files, &go, |_| {}).is_err());
        assert_eq!(served.asked.lock().unwrap().len(), asked);
        assert!(!store.dir(&held).exists());
        // Files that are not the entry's are refused too.
        assert!(fetch_into(&Store::at(root.join("b")), &entry, &files[..1], &go, |_| {}).is_err());
        greycard_core::testing::remove_dir_retry(&root);
    }
}
