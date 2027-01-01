//! RAW+JPEG pairs: a camera set to shoot both writes `IMG_1234.CR3`
//! and `IMG_1234.JPG` for one press, and the JPEG is the raw's
//! companion, not a second frame.
//!
//! The rule, the one place it is written: a JPEG (`.jpg` or `.jpeg`,
//! any case) is a companion when a raw ([`greycard_core::decode::
//! is_raw_path`]) of the same stem is in the same folder, the stems
//! compared without regard to case as the import's scan and the move
//! of the rejects compare them. A JPEG with no raw beside it is a
//! frame of its own, and so is every raw: two raws of one stem (a
//! `.dng` made from the `.cr3` beside it) are two frames. A companion
//! has one raw, so a move of either raw does not take it from the
//! other: the camera's own format before a DNG, since a DNG beside a
//! camera's raw of the same name was made from it later and the JPEG
//! was written with the camera's at the press; then the order of
//! `RAW_EXTENSIONS`, then the name. A DNG alone with a JPEG (a camera
//! that writes DNG) is the raw. An `.ORI` takes no companion, beside
//! its `.ORF` or alone ([`stem_key`]).
//!
//! The index answers the same rule in SQL ([`COMPANION_SQL`]) through
//! `pairkey`, which is [`pair_key`] registered with SQLite, so the two
//! cannot disagree.
//!
//! An export of ours is never a companion, whatever its name: a picture
//! we made from the raw and named as the camera names its JPEG (renamed,
//! or moved in beside it) is a frame of its own, and a move or a delete
//! of the raw leaves it where it is. The index knows one by its row's
//! `made_from`, read from its packet with the words; a listing of the
//! disk reads the packet of a JPEG that has a raw of its stem beside it,
//! and nothing else (`greycard_edit_io::ours`). What a move or a delete
//! takes asks the raw's sidecar too ([`companions_carried`]), which
//! records an export with no packet, and one another program has written
//! over since; and the sidecar of every other raw of the stem beside it,
//! since the picture may be an export of the `.dng` and yet pair with the
//! `.cr3`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The kind [`crate::filter::kind_of`] gives a JPEG.
pub const JPEG: &str = "jpeg";

/// Whether `path` names a JPEG, by its extension.
pub fn is_jpeg(path: &Path) -> bool {
    crate::filter::kind_of(path) == Some(JPEG)
}

/// The stem a raw or a JPEG is paired by: the name up to its last
/// dot, case folded. `None` for any other file, which is never in a
/// pair, and for a raw that never takes its stem's companions, an
/// `.ORI` (`greycard_core::decode::always_yields`): the camera's JPEG
/// beside it is the `.ORF`'s, or a frame of its own.
pub fn stem_key(path: &Path) -> Option<String> {
    let raw =
        greycard_core::decode::is_raw_path(path) && !greycard_core::decode::always_yields(path);
    let pairs = raw || is_jpeg(path);
    pairs.then(|| folded_stem(path))?
}

/// The stem of a raw as [`stem_key`] gives it, and of a picture of any
/// kind: a TIFF, a PNG, or a HEIF is in no pair, and beside a raw of its
/// name it is still that raw's picture.
pub(crate) fn picture_stem(path: &Path) -> Option<String> {
    if greycard_core::decode::is_raw_path(path) {
        stem_key(path)
    } else {
        folded_stem(path)
    }
}

/// The name of `path` up to its last dot, case folded.
fn folded_stem(path: &Path) -> Option<String> {
    Some(path.file_stem()?.to_string_lossy().to_lowercase())
}

/// Where a raw stands among the raws of one stem for the JPEG beside
/// them, first lowest: the camera's own format before a DNG, then the
/// order the decoder lists the extensions in.
pub fn raw_rank(path: &Path) -> (bool, usize) {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let at = greycard_core::decode::RAW_EXTENSIONS
        .iter()
        .position(|e| *e == ext)
        .unwrap_or(usize::MAX);
    (ext == "dng", at)
}

/// The pairs among `paths`, as `(raw, companion)` indices into it:
/// each JPEG with a raw of its stem in its folder, given to the raw
/// [`raw_rank`] puts first, but an export of ours by its packet
/// ([`greycard_edit_io::ours::marked_beside`], read only for a JPEG with such
/// a raw). A path in no pair is in none of them. A raw may have more
/// than one (an `IMG.JPG` and an `IMG.jpeg`); a JPEG is in one pair at
/// most.
pub fn pairs_in(paths: &[PathBuf]) -> Vec<(usize, usize)> {
    pairs_where(paths, greycard_edit_io::ours::marked_beside)
}

/// [`pairs_in`] with `ours` saying which JPEG, beside which raw, is an
/// export of ours and so in no pair: asked only of a JPEG that has a raw
/// of its stem, after the names have said everything else.
pub fn pairs_where(paths: &[PathBuf], ours: impl Fn(&Path, &Path) -> bool) -> Vec<(usize, usize)> {
    let mut raws: HashMap<(&Path, String), usize> = HashMap::new();
    for (i, p) in paths.iter().enumerate() {
        if !greycard_core::decode::is_raw_path(p) {
            continue;
        }
        let Some(stem) = stem_key(p) else {
            continue;
        };
        let folder = p.parent().unwrap_or(Path::new(""));
        raws.entry((folder, stem))
            .and_modify(|best| {
                let (a, b) = (&paths[i], &paths[*best]);
                if (raw_rank(a), a.file_name()) < (raw_rank(b), b.file_name()) {
                    *best = i;
                }
            })
            .or_insert(i);
    }
    paths
        .iter()
        .enumerate()
        .filter(|(_, p)| is_jpeg(p))
        .filter_map(|(j, p)| {
            let folder = p.parent().unwrap_or(Path::new(""));
            let raw = raws.get(&(folder, stem_key(p)?))?;
            (!ours(&paths[*raw], p)).then_some((*raw, j))
        })
        .collect()
}

/// A listing with its pairs found: the frames, in the order given,
/// every path but a companion; and each raw that has companions with
/// them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Paired {
    pub frames: Vec<PathBuf>,
    pub companions: Vec<(PathBuf, Vec<PathBuf>)>,
}

/// `paths` with the pairs among them found ([`pairs_in`]); with
/// `apart`, as a camera's JPEG treated as a frame of its own, every
/// path is a frame and none is anyone's companion.
pub fn pair(paths: Vec<PathBuf>, apart: bool) -> Paired {
    pair_where(paths, apart, greycard_edit_io::ours::marked_beside)
}

/// [`pair`] with `ours` as [`pairs_where`] takes it: for rows the index
/// has told the exports of ours among already, none.
pub fn pair_where(paths: Vec<PathBuf>, apart: bool, ours: impl Fn(&Path, &Path) -> bool) -> Paired {
    if apart {
        return Paired {
            frames: paths,
            companions: Vec::new(),
        };
    }
    let mut taken = vec![false; paths.len()];
    let mut of_raw: BTreeMap<usize, Vec<PathBuf>> = BTreeMap::new();
    for (raw, jpeg) in pairs_where(&paths, ours) {
        taken[jpeg] = true;
        of_raw.entry(raw).or_default().push(paths[jpeg].clone());
    }
    let companions = of_raw
        .into_iter()
        .map(|(r, with)| (paths[r].clone(), with))
        .collect();
    let frames = paths
        .into_iter()
        .zip(taken)
        .filter_map(|(p, t)| (!t).then_some(p))
        .collect();
    Paired { frames, companions }
}

/// The companions of `raw` as its folder holds them now: the folder
/// read, its names of `raw`'s stem put through the rule. What a move
/// or a delete of the raw takes with it, asked at the moment it acts,
/// so a JPEG that arrived after the folder was listed goes too. None
/// for a file that is not a raw, or a folder that cannot be read.
pub fn companions_on_disk(raw: &Path) -> Vec<PathBuf> {
    companions_of(std::slice::from_ref(&raw.to_path_buf()))
        .into_iter()
        .flat_map(|(_, with)| with)
        .collect()
}

/// [`companions_on_disk`] for many files at once, each folder read
/// once: each raw among `files` that has companions, with them, in the
/// order given. Files that are not raws are passed over.
pub fn companions_of(files: &[PathBuf]) -> Vec<(PathBuf, Vec<PathBuf>)> {
    companions_where(files, |raws, jpeg| {
        greycard_edit_io::ours::marked_beside(raws[0], jpeg)
    })
}

/// [`companions_of`] for what a move or a delete of the raws takes with
/// them: an export of ours is left where it is by its packet or by the
/// record of it that the raw, or another raw of its stem beside it, has
/// ([`greycard_edit_io::ours::export_of`]), one under
/// Metadata None among them, whatever the files' times say: each
/// JPEG of a raw's stem has its head read, once and kept, and the raws'
/// sidecars are read for one with no packet of ours
/// ([`companions_carried_known`] spares both where the index knows).
pub fn companions_carried(files: &[PathBuf]) -> Vec<(PathBuf, Vec<PathBuf>)> {
    companions_where(files, export_of_any)
}

/// Whether `picture` is an export of ours made from one of `raws`, the
/// raws of its stem beside it, or may be
/// ([`greycard_edit_io::ours::export_of`]).
fn export_of_any(raws: &[&Path], picture: &Path) -> bool {
    raws.iter()
        .any(|raw| greycard_edit_io::ours::export_of(raw, picture))
}

/// Whether `picture`, found to be `raw`'s companion before, stays now
/// when the raw moves or goes, as [`companions_carried`] has it.
pub fn stays(raw: &Path, picture: &Path) -> bool {
    let dir = raw.parent().unwrap_or(Path::new(""));
    let near = near(dir, &folded_stem(raw).into_iter().collect());
    let others = near
        .iter()
        .map(PathBuf::as_path)
        .filter(|p| greycard_core::decode::is_raw_path(p) && *p != raw);
    let raws: Vec<&Path> = std::iter::once(raw).chain(others).collect();
    export_of_any(&raws, picture)
}

/// [`companions_carried`] with what the index last knew of the files
/// (`marks`, from [`crate::Library::marks_in`]), read only where the
/// index cannot vouch for a file as it is on disk now:
///
/// - A JPEG is told by its row's `made_from` when the row is of its
///   size and time now, its packet was read, and it was not written in
///   the last [`SETTLING`]; otherwise its head is read (replaced since
///   the pass, the same time but another size, just written, or not in
///   the index), and one whose head will not read is left as one that
///   may be ours ([`greycard_edit_io::ours::may_be_marked`]).
/// - The sidecar of each raw of the JPEG's stem is asked when its row
///   says it records an export (on the frame or a version) or that its
///   `.gcd` would not read whole or was a newer build's (where the read
///   fails safe), when its `.gcd` is not the one the index read (one now
///   where none was, none where one was, or another size or time), when
///   that `.gcd` was written in the last [`SETTLING`] (an export recorded
///   a moment ago, the index not caught up), or when the raw is not in
///   the index.
///
/// What is left to the rows is a file rewritten to the same size within
/// the same tick of a coarse clock before the pass that read it, as any
/// list kept by size and time leaves it.
///
/// A file gone since the pass is not among the folder's names, so it is
/// never asked about.
pub fn companions_carried_known(
    files: &[PathBuf],
    marks: &HashMap<PathBuf, crate::Mark>,
) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let keyed = std::cell::RefCell::new(HashMap::<PathBuf, PathBuf>::new());
    let known = |path: &Path| -> Option<&crate::Mark> {
        let (dir, name) = (path.parent()?, path.file_name()?);
        let folder = keyed
            .borrow_mut()
            .entry(dir.to_path_buf())
            .or_insert_with(|| crate::key_folder(dir))
            .clone();
        marks.get(&folder.join(name))
    };
    let ours = |raws: &[&Path], picture: &Path| {
        let now = std::fs::metadata(picture).ok();
        let vouched = |m: &crate::Mark| {
            now.as_ref().is_some_and(|now| {
                m.read && now.len() == m.size && crate::mtime_of(now) == m.mtime && !settling(now)
            })
        };
        let marked = match known(picture) {
            Some(m) if vouched(m) => m.made_from.is_some(),
            _ => greycard_edit_io::ours::may_be_marked(picture),
        };
        if marked {
            return true;
        }
        raws.iter().any(|raw| {
            let ask = known(raw)
                .is_none_or(|m| m.exported || m.sidecar_unsure || !sidecar_as_read(raw, m));
            ask && greycard_edit_io::ours::recorded_beside(raw, picture)
        })
    };
    companions_where(files, ours)
}

/// How long a file just written is not taken from the index's row: a
/// pass may not have caught up with it, and a coarse clock may give
/// the write the time the row has.
pub const SETTLING: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether the file of `meta` was written within [`SETTLING`] of now,
/// or in the future.
fn settling(meta: &std::fs::Metadata) -> bool {
    match meta.modified().map(|at| at.elapsed()) {
        Ok(Ok(since)) => since < SETTLING,
        // In the future, or no time at all: nothing to vouch by.
        _ => true,
    }
}

/// Whether `raw`'s `.gcd` is the one the index read (`mark`) and has
/// settled: none then and none now, or one of the same size and time
/// written longer than [`SETTLING`] ago.
fn sidecar_as_read(raw: &Path, mark: &crate::Mark) -> bool {
    use greycard_edit::{Placement, Sidecar};
    let now = [Placement::Beside, Placement::Folder]
        .into_iter()
        .find_map(|p| std::fs::metadata(Sidecar::path_in(raw, p)).ok());
    match (mark.sidecar, now) {
        (false, None) => true,
        (true, Some(now)) => {
            mark.sidecar_size == Some(now.len())
                && mark.sidecar_mtime == Some(crate::mtime_of(&now))
                && !settling(&now)
        }
        _ => false,
    }
}

/// [`companions_of`] with `ours` saying which JPEG is an export of ours,
/// told the raw it would pair with and then every other raw of its stem
/// beside it, an `.ORI` among them.
fn companions_where(
    files: &[PathBuf],
    ours: impl Fn(&[&Path], &Path) -> bool,
) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut by_folder: Vec<(&Path, Vec<&PathBuf>)> = Vec::new();
    for f in files
        .iter()
        .filter(|f| greycard_core::decode::is_raw_path(f))
    {
        let dir = f.parent().unwrap_or(Path::new(""));
        match by_folder.iter_mut().find(|(d, _)| *d == dir) {
            Some((_, raws)) => raws.push(f),
            None => by_folder.push((dir, vec![f])),
        }
    }
    let mut found: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for (dir, raws) in by_folder {
        let stems: HashSet<String> = raws.iter().filter_map(|r| stem_key(r)).collect();
        let near = near(dir, &stems);
        let mut of_stem: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for p in near
            .iter()
            .filter(|p| greycard_core::decode::is_raw_path(p))
        {
            if let Some(stem) = folded_stem(p) {
                of_stem.entry(stem).or_default().push(p.clone());
            }
        }
        let ours = |raw: &Path, jpeg: &Path| {
            let others = folded_stem(jpeg).and_then(|s| of_stem.get(&s));
            let others = others.into_iter().flatten().map(PathBuf::as_path);
            let raws: Vec<&Path> = std::iter::once(raw)
                .chain(others.filter(|p| *p != raw))
                .collect();
            ours(&raws, jpeg)
        };
        for (raw, with) in pair_where(near, false, ours).companions {
            found.insert(raw, with);
        }
    }
    files
        .iter()
        .filter_map(|f| Some((f.clone(), found.remove(f)?)))
        .collect()
}

/// The raw `jpeg` is the companion of, as its folder holds them now;
/// none for a JPEG with no raw of its stem beside it, or a file that
/// is not a JPEG.
pub fn raw_on_disk(jpeg: &Path) -> Option<PathBuf> {
    if !is_jpeg(jpeg) {
        return None;
    }
    let dir = jpeg.parent().unwrap_or(Path::new(""));
    raws_in(dir, std::iter::once(jpeg)).remove(jpeg)
}

/// Camera JPEGs and the raws they open, from one listing of `dir` for
/// all the requested stems. As with a single JPEG, match the name on
/// disk exactly, even though pairing itself ignores case.
pub(crate) fn raws_in<'a>(
    dir: &Path,
    jpegs: impl Iterator<Item = &'a Path>,
) -> HashMap<PathBuf, PathBuf> {
    let stems = jpegs.filter_map(stem_key).collect();
    let near = near(dir, &stems);
    pairs_in(&near)
        .into_iter()
        .map(|(r, j)| (near[j].clone(), near[r].clone()))
        .collect()
}

#[cfg(test)]
thread_local! {
    static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The raws and JPEGs in `dir` (spelled as given, "" for the working
/// folder) whose stem is one of `stems`, by name, an `.ORI` among them:
/// a link to a file counts, a folder does not.
fn near(dir: &Path, stems: &HashSet<String>) -> Vec<PathBuf> {
    let read = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    #[cfg(test)]
    LISTINGS.set(LISTINGS.get() + 1);
    let Ok(entries) = std::fs::read_dir(read) else {
        return Vec::new();
    };
    let mut near: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
        .map(|e| dir.join(e.file_name()))
        .filter(|p| crate::is_indexed_path(p))
        .filter(|p| greycard_core::decode::is_raw_path(p) || is_jpeg(p))
        .filter(|p| folded_stem(p).is_some_and(|s| stems.contains(&s)) && !p.is_dir())
        .collect();
    near.sort();
    near
}
/// The key a raw and its JPEG share in the index: the folder's bytes as
/// the index keeps them, a zero byte, and the stem ([`stem_key`]), for a
/// file whose kind ([`crate::filter::kind_of`]) is `kind`; `None` for a
/// file of another kind, or one with no stem to pair by.
pub fn pair_key(folder: &[u8], name: &Path, kind: &str) -> Option<Vec<u8>> {
    if crate::filter::kind_of(name) != Some(kind) {
        return None;
    }
    let stem = stem_key(name)?;
    let mut key = Vec::with_capacity(folder.len() + 1 + stem.len());
    key.extend_from_slice(folder);
    key.push(0);
    key.extend_from_slice(stem.as_bytes());
    Some(key)
}

/// [`pair_key`] for a file of any kind: its folder's bytes, a zero byte,
/// and its stem folded as [`stem_key`] folds it, so a TIFF or a PNG is
/// met with the raw of its stem beside it.
pub fn any_stem_key(folder: &[u8], name: &Path) -> Option<Vec<u8>> {
    let stem = name.file_stem()?.to_string_lossy().to_lowercase();
    let mut key = Vec::with_capacity(folder.len() + 1 + stem.len());
    key.extend_from_slice(folder);
    key.push(0);
    key.extend_from_slice(stem.as_bytes());
    Some(key)
}

/// "This row is a companion", over the `files` table: a JPEG that is no
/// export of ours (`made_from`) whose key is among the keys of the raws
/// the index last found where they are.
/// One key a row, so the raws' are gathered once into a list SQLite
/// looks each JPEG up in: a test of each JPEG against its folder's rows
/// would be the square of a folder's size. A `WHERE` term, `NOT`ed by a
/// listing that leaves companions out; it names the outer table `files`.
pub(crate) const COMPANION_SQL: &str = "coalesce(coalesce(files.made_from, '') = '' \
     AND pairkey(files.folder, files.name, 'jpeg') \
     IN (SELECT pairkey(pr.folder, pr.name, 'raw') FROM files AS pr \
     WHERE pr.missing_since IS NULL), 0)";

/// [`COMPANION_SQL`] for a listing of one folder, the folder bound as
/// the statement's first parameter (`?1`): the raws' keys gathered
/// from that folder's rows alone, through its index, rather than from
/// the whole table. Still one list a statement, never a test of each
/// JPEG against its folder.
pub(crate) const COMPANION_IN_FOLDER_SQL: &str = "coalesce(coalesce(files.made_from, '') = '' \
     AND pairkey(files.folder, files.name, 'jpeg') IN (SELECT pairkey(pr.folder, pr.name, 'raw') \
     FROM files AS pr WHERE pr.folder = ?1 AND pr.missing_since IS NULL), 0)";

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_jpeg_beside_a_raw_of_its_stem_is_the_raws_and_any_case_pairs() {
        let all = paths(&[
            "/s/IMG_1.CR3",
            "/s/IMG_1.JPG",
            "/s/img_2.nef",
            "/s/IMG_2.jpeg",
            "/s/IMG_3.JPG",
            "/s/IMG_4.CR3",
            "/s/IMG_4.png",
            "/t/IMG_1.jpg",
        ]);
        assert_eq!(pairs_in(&all), vec![(0, 1), (2, 3)]);
        let paired = pair(all.clone(), false);
        assert_eq!(
            paired.frames,
            paths(&[
                "/s/IMG_1.CR3",
                "/s/img_2.nef",
                "/s/IMG_3.JPG",
                "/s/IMG_4.CR3",
                "/s/IMG_4.png",
                "/t/IMG_1.jpg",
            ])
        );
        assert_eq!(
            paired.companions,
            vec![
                (all[0].clone(), vec![all[1].clone()]),
                (all[2].clone(), vec![all[3].clone()]),
            ]
        );
        // Apart, every file is a frame and nothing is paired.
        let apart = pair(all.clone(), true);
        assert_eq!(apart.frames, all);
        assert!(apart.companions.is_empty());
    }

    #[test]
    fn two_raws_of_one_stem_are_two_frames_and_the_jpeg_is_the_cameras() {
        // The DNG sorts first by name, and is passed over all the same.
        let all = paths(&["/s/DSCF1.DNG", "/s/DSCF1.JPG", "/s/DSCF1.RAF"]);
        let paired = pair(all, false);
        assert_eq!(paired.frames, paths(&["/s/DSCF1.DNG", "/s/DSCF1.RAF"]));
        assert_eq!(
            paired.companions,
            vec![(PathBuf::from("/s/DSCF1.RAF"), paths(&["/s/DSCF1.JPG"]))]
        );
        // A DNG with no camera's raw beside it is the raw.
        let alone = pair(paths(&["/s/L1.dng", "/s/L1.jpg"]), false);
        assert_eq!(alone.frames, paths(&["/s/L1.dng"]));
        // Two of the camera's own: the decoder's order.
        let two = pairs_in(&paths(&["/s/A.NEF", "/s/A.CR3", "/s/A.JPG"]));
        assert_eq!(two, vec![(1, 2)]);
        // Both spellings of the JPEG go with the one raw.
        let both = pair(paths(&["/s/B.CR3", "/s/B.JPG", "/s/B.jpeg"]), false);
        assert_eq!(both.frames, paths(&["/s/B.CR3"]));
        assert_eq!(both.companions[0].1.len(), 2);
    }

    /// A High Res Shot: the merge as `.ORF`, one of its frames as
    /// `.ORI`. The camera's JPEG is the merge's, whichever name sorts
    /// first and in either order given; the ORI is a frame alone.
    #[test]
    fn beside_a_high_res_shot_the_jpeg_is_the_orfs_and_the_ori_stands_alone() {
        for names in [
            ["/s/P1.ORF", "/s/P1.ORI", "/s/P1.JPG"],
            ["/s/P1.JPG", "/s/P1.ORI", "/s/P1.ORF"],
            ["/s/p1.ori", "/s/P1.jpg", "/s/p1.orf"],
        ] {
            let all = paths(&names);
            let of = |ext: &str| {
                let found = all
                    .iter()
                    .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)));
                found.unwrap().clone()
            };
            let (orf, ori, jpg) = (of("orf"), of("ori"), of("jpg"));
            let paired = pair(all.clone(), false);
            assert_eq!(paired.frames.len(), 2, "{names:?}");
            assert!(paired.frames.contains(&orf) && paired.frames.contains(&ori));
            assert_eq!(paired.companions, vec![(orf, vec![jpg])], "{names:?}");
        }
        // An ORI alone takes no JPEG either: the JPEG is a frame, and
        // the index's key says the same.
        let alone = pair(paths(&["/s/P2.ORI", "/s/P2.JPG"]), false);
        assert_eq!(alone.frames, paths(&["/s/P2.ORI", "/s/P2.JPG"]));
        assert!(alone.companions.is_empty());
        assert_eq!(pair_key(b"/s", Path::new("P2.ORI"), "raw"), None);
        assert!(pair_key(b"/s", Path::new("P2.ORF"), "raw").is_some());
    }

    /// A Pentax `.PEF` takes its camera's JPEG as any raw does, in
    /// either case and before a DNG of its stem, on disk as in a list.
    #[test]
    fn a_pef_takes_its_jpeg() {
        let paired = pair(paths(&["/s/IMGP1.JPG", "/s/IMGP1.PEF"]), false);
        assert_eq!(paired.frames, paths(&["/s/IMGP1.PEF"]));
        assert_eq!(
            paired.companions,
            vec![(PathBuf::from("/s/IMGP1.PEF"), paths(&["/s/IMGP1.JPG"]))]
        );
        let lower = pair(paths(&["/s/imgp2.jpg", "/s/imgp2.pef"]), false);
        assert_eq!(lower.frames, paths(&["/s/imgp2.pef"]));
        // A DNG made from it is passed over, as beside any camera raw.
        let dng = pairs_in(&paths(&["/s/K.DNG", "/s/K.JPG", "/s/K.PEF"]));
        assert_eq!(dng, vec![(2, 1)]);
        let key = pair_key(b"/s", Path::new("IMGP1.PEF"), "raw");
        assert_eq!(key.as_deref(), Some(&b"/s\0imgp1"[..]));
        assert_eq!(pair_key(b"/s", Path::new("imgp1.JPG"), "jpeg"), key);

        let dir = crate::index::tests::scratch("pairs-pef");
        for name in ["P.PEF", "P.JPG", "P.PEF.gcd", "P.xmp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert_eq!(
            companions_on_disk(&dir.join("P.PEF")),
            vec![dir.join("P.JPG")]
        );
        assert_eq!(raw_on_disk(&dir.join("P.JPG")), Some(dir.join("P.PEF")));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Hasselblad `.3FR` takes its camera's JPEG as any raw does, in
    /// either case and before a DNG of its stem, on disk as in a list.
    #[test]
    fn a_3fr_takes_its_jpeg() {
        let paired = pair(paths(&["/s/B1.JPG", "/s/B1.3FR"]), false);
        assert_eq!(paired.frames, paths(&["/s/B1.3FR"]));
        assert_eq!(
            paired.companions,
            vec![(PathBuf::from("/s/B1.3FR"), paths(&["/s/B1.JPG"]))]
        );
        let lower = pair(paths(&["/s/b2.jpg", "/s/b2.3fr"]), false);
        assert_eq!(lower.frames, paths(&["/s/b2.3fr"]));
        let dng = pairs_in(&paths(&["/s/K.DNG", "/s/K.JPG", "/s/K.3FR"]));
        assert_eq!(dng, vec![(2, 1)]);
        let key = pair_key(b"/s", Path::new("B1.3FR"), "raw");
        assert_eq!(key.as_deref(), Some(&b"/s\0b1"[..]));
        assert_eq!(pair_key(b"/s", Path::new("b1.JPG"), "jpeg"), key);

        let dir = crate::index::tests::scratch("pairs-3fr");
        for name in ["P.3FR", "P.JPG", "P.3FR.gcd", "P.xmp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert_eq!(
            companions_on_disk(&dir.join("P.3FR")),
            vec![dir.join("P.JPG")]
        );
        assert_eq!(raw_on_disk(&dir.join("P.JPG")), Some(dir.join("P.3FR")));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Canon `.CRW` takes a JPEG of its stem as any raw does, in
    /// either case and before a DNG of its stem, on disk as in a list;
    /// the camera's `.THM` beside it is neither.
    #[test]
    fn a_crw_takes_its_jpeg() {
        let paired = pair(paths(&["/s/C1.JPG", "/s/C1.CRW"]), false);
        assert_eq!(paired.frames, paths(&["/s/C1.CRW"]));
        assert_eq!(
            paired.companions,
            vec![(PathBuf::from("/s/C1.CRW"), paths(&["/s/C1.JPG"]))]
        );
        let lower = pair(paths(&["/s/c2.jpg", "/s/c2.crw"]), false);
        assert_eq!(lower.frames, paths(&["/s/c2.crw"]));
        let dng = pairs_in(&paths(&["/s/K.DNG", "/s/K.JPG", "/s/K.CRW"]));
        assert_eq!(dng, vec![(2, 1)]);
        let key = pair_key(b"/s", Path::new("C1.CRW"), "raw");
        assert_eq!(key.as_deref(), Some(&b"/s\0c1"[..]));
        assert_eq!(pair_key(b"/s", Path::new("c1.JPG"), "jpeg"), key);
        assert_eq!(stem_key(Path::new("/s/C1.THM")), None);

        let dir = crate::index::tests::scratch("pairs-crw");
        for name in ["P.CRW", "P.JPG", "P.THM", "P.CRW.gcd", "P.xmp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert_eq!(
            companions_on_disk(&dir.join("P.CRW")),
            vec![dir.join("P.JPG")]
        );
        assert_eq!(raw_on_disk(&dir.join("P.JPG")), Some(dir.join("P.CRW")));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Every root's count from one query is the count of a query a root,
    /// the JPEGs beside raws left out or listed apart: over pairs in
    /// each spelling, exports of ours, missing raws and JPEGs, a raw of
    /// the stem in another folder, folders under no root, a root whose
    /// name begins another's, roots one in another, one named twice, one
    /// with nothing, and the disk's own root.
    #[test]
    fn all_the_roots_counted_at_once_as_each_was_alone() {
        let mut lib = crate::Library::open_in_memory().unwrap();
        let names = [
            "a.CR3", "a.JPG", "b.cr3", "B.jpeg", "c.JPG", "d.CR3", "e.ORF", "e.ORI", "e.JPG",
            "f.tif", "f.jpg", "g.NEF", "g.jpg", "h.dng", "h.CR3", "h.JPG", "i.png",
        ];
        // Joined by name, so each lies under its parent on Windows too.
        let at = |names: &[&str]| names.iter().fold(PathBuf::from("/"), |p, n| p.join(n));
        let folders = [
            at(&["p", "one"]),
            at(&["p", "one", "2024"]),
            at(&["p", "one", "2024", "may"]),
            at(&["p", "one two"]),
            at(&["p", "one.old", "x"]),
            at(&["p", "o"]),
            at(&["p", "two"]),
            at(&["elsewhere"]),
            at(&[]),
        ];
        for (f, folder) in folders.iter().enumerate() {
            for (i, name) in names.iter().enumerate() {
                // Which files are there, missing, and exports of ours
                // differs from folder to folder.
                let mix = (i * 7 + f * 5) % 11;
                if mix == 0 {
                    continue;
                }
                lib.conn
                    .execute(
                        "INSERT INTO files (path, folder, folder_text, name, size, mtime, hash, \
                         missing_since, made_from) VALUES (?, ?, ?, ?, 0, 0, ?, ?, ?)",
                        rusqlite::params![
                            crate::path_bytes(&folder.join(name)),
                            crate::path_bytes(folder),
                            folder.to_string_lossy(),
                            name,
                            format!("{f}-{i}"),
                            (mix == 1).then_some(1),
                            match mix {
                                2 => Some("a.CR3"),
                                3 => Some(""),
                                _ => None,
                            },
                        ],
                    )
                    .unwrap();
            }
        }
        let roots = [
            at(&["p", "one"]),
            at(&["p", "two"]),
            at(&["p", "o"]),
            at(&["p", "one", "2024"]),
            at(&["p", "none"]),
            at(&["p", "two"]),
            at(&[]),
        ];
        let mut seen = Vec::new();
        for apart in [false, true] {
            lib.set_jpegs_apart(apart);
            let alone: Vec<usize> = roots
                .iter()
                .map(|r| lib.count_under_canonical(r).unwrap())
                .collect();
            assert_eq!(lib.counts_under_canonical(&roots).unwrap(), alone);
            assert_eq!(alone[4], 0);
            assert!(alone[0] > alone[3] && alone[3] > 0);
            seen.push(alone);
        }
        assert!(seen[0][0] < seen[1][0], "companions left out: {seen:?}");
        assert!(lib.counts_under_canonical(&[]).unwrap().is_empty());
    }

    /// The roots' counts over a synthetic library of 400,000 rows under
    /// 20 roots, a query a root against one for them all; run with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement over 400,000 rows; run by hand"]
    fn the_roots_counted_over_four_hundred_thousand_rows() {
        let dir = crate::index::tests::scratch("counts-400k");
        let db = dir.join("library.sqlite");
        let roots = crate::fixture::write_index(&db, &dir, 20, 400_000).unwrap();
        let mut lib = crate::Library::open_read_only(&db).unwrap();
        let time = |what: &dyn Fn() -> Vec<usize>| {
            let mut best = f64::INFINITY;
            let mut got = Vec::new();
            for _ in 0..3 {
                let t = std::time::Instant::now();
                got = what();
                best = best.min(t.elapsed().as_secs_f64());
            }
            (got, best)
        };
        for apart in [false, true] {
            lib.set_jpegs_apart(apart);
            let one = |r: &PathBuf| lib.count_under_canonical(r).unwrap();
            let (each, before) = time(&|| roots.iter().map(one).collect());
            let (_, single) = time(&|| vec![one(&roots[1])]);
            let (all, after) = time(&|| lib.counts_under_canonical(&roots).unwrap());
            assert_eq!(all, each);
            eprintln!(
                "apart {apart}: {:.3} s a query a root, {:.3} s of it the root of one \
                 file; {:.3} s one query",
                before, single, after
            );
        }
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn only_raws_and_jpegs_have_a_stem_to_pair_by() {
        assert_eq!(
            stem_key(Path::new("/s/IMG_1.CR3")).as_deref(),
            Some("img_1")
        );
        assert_eq!(
            stem_key(Path::new("/s/IMG_1.JpEg")).as_deref(),
            Some("img_1")
        );
        assert_eq!(stem_key(Path::new("/s/IMG_1.tif")), None);
        for name in ["IMG_1.CR3", "IMG_1.JpEg", "IMG_1.tif", "IMG_1.HIF"] {
            let stem = picture_stem(&Path::new("/s").join(name));
            assert_eq!(stem.as_deref(), Some("img_1"), "{name}");
        }
        assert_eq!(picture_stem(Path::new("/s/IMG_1.ORI")), None);
        assert_eq!(stem_key(Path::new("/s/IMG_1.CR3.gcd")), None);
        assert_eq!(stem_key(Path::new("/s/IMG_1.xmp")), None);
        // The index's key: the folder, then the stem, for the kind
        // asked only; a raw and its JPEG of one folder share it.
        let raw = pair_key(b"/s", Path::new("IMG_1.CR3"), "raw");
        assert_eq!(raw.as_deref(), Some(&b"/s\0img_1"[..]));
        assert_eq!(pair_key(b"/s", Path::new("img_1.JPG"), "jpeg"), raw);
        assert_eq!(pair_key(b"/s", Path::new("IMG_1.CR3"), "jpeg"), None);
        assert_eq!(pair_key(b"/s", Path::new("IMG_1.png"), "jpeg"), None);
        assert_ne!(pair_key(b"/t", Path::new("IMG_1.JPG"), "jpeg"), raw);
    }

    #[test]
    fn the_companions_on_disk_are_the_folders_as_it_is_now() {
        let dir = crate::index::tests::scratch("pairs");
        for name in ["A.CR3", "A.DNG", "B.ARW", "C.JPG", "A.CR3.gcd", "A.xmp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert!(companions_on_disk(&dir.join("A.CR3")).is_empty());
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        assert_eq!(
            companions_on_disk(&dir.join("A.CR3")),
            vec![dir.join("a.jpg")]
        );
        // The DNG made from it is no claim on the JPEG.
        assert!(companions_on_disk(&dir.join("A.DNG")).is_empty());
        assert!(companions_on_disk(&dir.join("B.ARW")).is_empty());
        // A JPEG has no companions of its own, and knows its raw.
        assert!(companions_on_disk(&dir.join("C.JPG")).is_empty());
        assert_eq!(raw_on_disk(&dir.join("a.jpg")), Some(dir.join("A.CR3")));
        assert_eq!(raw_on_disk(&dir.join("C.JPG")), None);
        assert_eq!(raw_on_disk(&dir.join("A.CR3")), None);
        // A High Res Shot's merge takes the JPEG; its single frame
        // takes nothing, so a move of either leaves the other whole.
        for name in ["H.ORI", "H.JPG", "H.ORF", "H.ORF.gcd", "H.ORI.gcd"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert_eq!(
            companions_on_disk(&dir.join("H.ORF")),
            vec![dir.join("H.JPG")]
        );
        assert!(companions_on_disk(&dir.join("H.ORI")).is_empty());
        assert_eq!(raw_on_disk(&dir.join("H.JPG")), Some(dir.join("H.ORF")));
        // Many at once, in the order given, the folder read once.
        std::fs::write(dir.join("B.jpeg"), b"x").unwrap();
        assert_eq!(
            companions_of(&[dir.join("B.ARW"), dir.join("C.JPG"), dir.join("A.CR3")]),
            [
                (dir.join("B.ARW"), vec![dir.join("B.jpeg")]),
                (dir.join("A.CR3"), vec![dir.join("a.jpg")]),
            ]
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Opening a selection needs the raw for each camera JPEG, not a
    /// fresh walk of its folder for every JPEG and every raw.
    #[test]
    fn a_selection_looks_for_raws_once_per_folder() {
        use crate::files::list_paths;
        use greycard_core::testing::exports;
        let dir = crate::index::tests::scratch("selection-pairs");
        let other = dir.join("other");
        std::fs::create_dir(&other).unwrap();
        for name in [
            "A.jpg",
            "a.CR3",
            "A.dng",
            "B.JPG",
            "B.NEF",
            "B.JPG.gcd",
            "C.CR3",
            "other/A.jpg",
            "other/A.ARW",
        ] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        exports::write_later(&dir.join("C.jpg"), &exports::marked_jpeg("C.CR3"));
        let selected = [
            "B.JPG.gcd",
            "other/A.jpg",
            "A.jpg",
            "B.NEF",
            "C.jpg",
            "A.jpg",
        ]
        .map(|n| dir.join(n));
        LISTINGS.set(0);
        let (files, refused) = list_paths(&selected, false);
        assert!(refused.is_empty());
        assert_eq!(
            files,
            ["B.NEF", "other/A.ARW", "a.CR3", "C.jpg"].map(|n| dir.join(n))
        );
        assert_eq!(LISTINGS.get(), 2);

        LISTINGS.set(0);
        let (files, refused) = list_paths(&selected, true);
        assert!(refused.is_empty());
        assert_eq!(
            files,
            ["B.JPG", "other/A.jpg", "A.jpg", "B.NEF", "C.jpg"].map(|n| dir.join(n))
        );
        let _ = list_paths(&[dir.join("B.NEF"), dir.join("a.CR3")], false);
        assert_eq!(LISTINGS.get(), 0);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Issue 469: an export of ours named as the camera's JPEG beside its
    /// raw is in no pair, by its packet, in a list of paths as on disk:
    /// a frame of its own, never its raw's. One with no packet (Metadata
    /// None) that the raw's sidecar records is left by what a move or a
    /// delete takes. The camera's JPEG beside a raw pairs as it did.
    #[test]
    fn an_export_of_ours_named_as_the_cameras_jpeg_is_no_companion() {
        use greycard_core::testing::exports;
        let dir = crate::index::tests::scratch("pairs-ours");
        for name in ["A.CR3", "B.CR3", "C.CR3"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        exports::write_later(&dir.join("A.jpg"), &exports::marked_jpeg("A.CR3"));
        std::fs::write(dir.join("B.JPG"), exports::plain_jpeg()).unwrap();
        let all: Vec<PathBuf> = ["A.CR3", "A.jpg", "B.CR3", "B.JPG"]
            .iter()
            .map(|n| dir.join(n))
            .collect();
        let paired = pair(all.clone(), false);
        assert_eq!(
            paired.frames,
            [&all[0], &all[1], &all[2]].map(PathBuf::clone)
        );
        assert_eq!(paired.companions, [(all[2].clone(), vec![all[3].clone()])]);
        assert_eq!(pairs_in(&all), [(2, 3)]);
        assert!(companions_on_disk(&all[0]).is_empty());
        assert_eq!(
            companions_of(&[all[0].clone(), all[2].clone()]),
            [(all[2].clone(), vec![all[3].clone()])]
        );
        assert_eq!(raw_on_disk(&all[1]), None);
        assert_eq!(raw_on_disk(&all[3]), Some(all[2].clone()));
        // Named by the rule the index's rows are already sorted by, the
        // names alone pair it.
        assert_eq!(pair_where(all, false, |_, _| false).companions.len(), 2);

        // Exported with no packet, and recorded beside the raw.
        let (raw, out) = (dir.join("C.CR3"), dir.join("C.jpg"));
        let bytes = exports::plain_jpeg();
        exports::write_later(&out, &bytes);
        let mut sidecar = greycard_edit::Sidecar::default();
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
        sidecar.save(&raw).unwrap();
        assert!(companions_carried(std::slice::from_ref(&raw)).is_empty());
        assert_eq!(
            companions_carried(&[dir.join("B.CR3")]),
            [(dir.join("B.CR3"), vec![dir.join("B.JPG")])]
        );
        // What lists it has no word of the record: a listing never reads
        // a raw's sidecar for its pairs.
        assert_eq!(
            companions_of(std::slice::from_ref(&raw)),
            [(raw, vec![out])]
        );
    }

    /// A JPEG pairs with one raw of its stem, but may be an export of
    /// another: the `.dng` beside the `.cr3`, or the `.ORI` beside the
    /// `.ORF`. Recorded by any of them it stays, whichever raws go; with
    /// no record it goes with the raw it pairs with.
    #[test]
    fn an_export_of_another_raw_of_the_stem_is_no_companion() {
        use greycard_core::testing::exports;
        let dir = crate::index::tests::scratch("pairs-two-raws");
        for name in ["A.CR3", "A.DNG", "B.ORF", "B.ORI", "C.CR3", "C.DNG"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        for (raw, out) in [("A.DNG", "A.jpg"), ("B.ORI", "B.jpg")] {
            let mut sidecar = greycard_edit::Sidecar::default();
            let edit = sidecar.current().clone();
            let record = greycard_edit::Exported {
                file: dir.join(out).to_string_lossy().into_owned(),
                at: 1,
                ..Default::default()
            };
            assert!(sidecar.record_export(&edit, record));
            sidecar.save(&dir.join(raw)).unwrap();
        }
        for name in ["A.jpg", "B.jpg", "C.JPG"] {
            std::fs::write(dir.join(name), exports::plain_jpeg()).unwrap();
        }
        let raws = |names: &[&str]| -> Vec<PathBuf> { names.iter().map(|n| dir.join(n)).collect() };
        let all = raws(&["A.CR3", "A.DNG", "B.ORF", "B.ORI", "C.CR3", "C.DNG"]);
        let camera = [(dir.join("C.CR3"), vec![dir.join("C.JPG")])];
        let none = HashMap::new();
        for files in [all.clone(), raws(&["A.CR3", "B.ORF", "C.CR3"])] {
            assert_eq!(companions_carried(&files), camera);
            assert_eq!(companions_carried_known(&files, &none), camera);
        }
        assert!(stays(&dir.join("A.CR3"), &dir.join("A.jpg")));
        assert!(stays(&dir.join("B.ORF"), &dir.join("B.jpg")));
        assert!(!stays(&dir.join("C.CR3"), &dir.join("C.JPG")));
        // The pairs a listing shows are by the names, as before.
        assert_eq!(companions_of(&all).len(), 3);
    }

    /// The one-folder listings over a synthetic library of 100,000
    /// rows, 1,000 folders of 100: half raws, four in ten their
    /// companions, one in ten a JPEG alone. Each answers for its folder
    /// alone and is timed; run in release with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn one_folders_listing_over_a_hundred_thousand_rows() {
        let mut lib = crate::Library::open_in_memory().unwrap();
        let folder_of = |f: u32| PathBuf::from(format!("/library/{:04}/shoot", f));
        {
            let tx = lib.conn.unchecked_transaction().unwrap();
            let mut stmt = tx
                .prepare(
                    "INSERT INTO files (path, folder, folder_text, name, size, mtime, hash) \
                     VALUES (?, ?, ?, ?, 0, 0, ?)",
                )
                .unwrap();
            for f in 0..1_000u32 {
                let folder = folder_of(f);
                for i in 0..100u32 {
                    let name = match i {
                        0..50 => format!("IMG_{i:04}.CR3"),
                        50..90 => format!("IMG_{:04}.JPG", i - 50),
                        _ => format!("LONE_{i:04}.JPG"),
                    };
                    let path = folder.join(&name);
                    stmt.execute(rusqlite::params![
                        crate::path_bytes(&path),
                        crate::path_bytes(&folder),
                        folder.to_string_lossy(),
                        name,
                        format!("{f}-{i}"),
                    ])
                    .unwrap();
                }
            }
            drop(stmt);
            tx.commit().unwrap();
        }
        lib.conn.execute_batch("ANALYZE").unwrap();
        let folder = folder_of(500);
        let best = |what: &dyn Fn() -> usize, n: usize| {
            assert_eq!(what(), n);
            (0..5)
                .map(|_| {
                    let t = std::time::Instant::now();
                    what();
                    t.elapsed().as_secs_f64() * 1e3
                })
                .fold(f64::INFINITY, f64::min)
        };
        for apart in [false, true] {
            lib.set_jpegs_apart(apart);
            let n = if apart { 100 } else { 60 };
            let rows = best(
                &|| {
                    lib.rows_in_canonical(&folder, crate::Order::NAME)
                        .unwrap()
                        .len()
                },
                n,
            );
            let count = best(&|| lib.count_in_canonical(&folder).unwrap(), n);
            let bursts = best(&|| lib.burst_rows(&folder).unwrap().len(), n);
            eprintln!(
                "apart {apart}: rows_in_canonical {rows:.2} ms, count_in_canonical \
                 {count:.2} ms, burst_rows {bursts:.2} ms"
            );
        }
    }
}
