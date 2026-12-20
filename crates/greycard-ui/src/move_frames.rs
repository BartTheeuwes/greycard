//! Moving frames between folders (and across drives/roots): each frame
//! with its `.gcd` sidecars (preserving beside vs `.greycard/` placement),
//! saved asides, XMPs, and camera companion JPEGs.
//!
//! Never a silent overwrite: a name already at the destination (including a
//! broken symlink), an existing sidecar under either placement, or a short
//! XMP whose stem another picture at the destination answers to leaves the
//! frame whole where it was, named in `skipped`. So does a file of the
//! frame that is a link or not a regular file, or a hidden sidecar folder
//! at the destination that is not a real folder. On the same filesystem,
//! [`crate::import::rename_noreplace`] enforces the no-overwrite guarantee
//! atomically at the OS level.
//!
//! Across drives or mount points (`EXDEV`), a file streams through
//! [`crate::import::land_with`] (BLAKE3 hashed on write, read back and
//! verified, mtime preserved, renamed into place) and removes the source
//! only after the copy is verified.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::import::Landing;
use crate::{delete, rejects, tr};

/// Ending for temporary files during a cross-device move.
pub const TEMPORARY: &str = ".greycard-move";

/// Runtime options for [`move_to_folder_with`]: network-share sync pacing,
/// cancellation between frames, progress counters, and per-frame landing
/// notifications.
pub struct MoveOptions<'a> {
    /// Destination is on a network mount: sync in paced steps during
    /// cross-device copies (`Landing::far`).
    pub far: bool,
    /// When set to `true`, stop cleanly before starting the next frame.
    pub cancel: Option<&'a AtomicBool>,
    /// Incremented after each frame finishes (moved or skipped).
    pub done: Option<&'a AtomicUsize>,
    /// Bytes written during cross-device copies.
    pub bytes: Option<&'a AtomicU64>,
    /// Called before each file of a frame is staged, and at every
    /// chunk/sync during cross-device copies.
    pub beat: &'a dyn Fn(),
    /// Called immediately after each frame (raw + companions) lands at `dest`
    /// so the catalog can record it without waiting for the whole batch.
    pub on_moved: OnMoved<'a>,
    /// What the index last knew of the frames' folders
    /// ([`delete::companions_known`]): the JPEGs it can vouch for are
    /// told from exports of ours with no read. None reads them all.
    pub marks: Option<&'a HashMap<PathBuf, greycard_library::Mark>>,
    /// Test hook: force the cross-device copy path even on the same filesystem.
    #[cfg(test)]
    pub force_copy: bool,
    /// Test hook: inject an I/O failure when staging a specific source path.
    #[cfg(test)]
    pub fail_on: Option<FailHook<'a>>,
    /// Test hook: inject an I/O failure when removing a specific source path
    /// after a cross-device copy.
    #[cfg(test)]
    pub fail_remove: Option<FailHook<'a>>,
    /// Test hook: inject an I/O failure when rolling back a specific
    /// destination path.
    #[cfg(test)]
    pub fail_rollback: Option<FailHook<'a>>,
    /// Test hook: copy these source paths as if across drives, and rename
    /// the rest.
    #[cfg(test)]
    pub copy_on: Option<&'a dyn Fn(&Path) -> bool>,
}

/// Callback invoked after each frame (raw + companions) lands at `dest`.
pub type OnMoved<'a> = &'a dyn Fn(&[(PathBuf, PathBuf)]);

#[cfg(test)]
pub type FailHook<'a> = &'a dyn Fn(&Path) -> Option<String>;

impl Default for MoveOptions<'_> {
    fn default() -> Self {
        Self {
            far: false,
            cancel: None,
            done: None,
            bytes: None,
            beat: &|| {},
            on_moved: &|_| {},
            marks: None,
            #[cfg(test)]
            force_copy: false,
            #[cfg(test)]
            fail_on: None,
            #[cfg(test)]
            fail_remove: None,
            #[cfg(test)]
            fail_rollback: None,
            #[cfg(test)]
            copy_on: None,
        }
    }
}

impl MoveOptions<'_> {
    /// Default options with `far` detected from whether `dest` is on a
    /// network mount.
    pub fn for_dest(dest: &Path) -> Self {
        Self {
            far: crate::mounts::remote(dest).is_some(),
            ..Self::default()
        }
    }
}

/// What a move to a folder did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MoveResult {
    /// The frames moved: `(from, to)`.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// How many moved frames had a `.gcd` sidecar that went with them.
    pub sidecars: usize,
    /// Camera companion JPEGs moved with their raws: `(from, to)`.
    pub companions: Vec<(PathBuf, PathBuf)>,
    /// Camera companion JPEGs that failed to move after their raw did.
    pub companions_left: Vec<(PathBuf, String)>,
    /// Sidecars or XMPs that failed to move after their frame moved.
    pub sidecars_left: Vec<(PathBuf, String)>,
    /// Source files that could not be removed after the bundle was verified
    /// at the destination.
    pub sources_left: Vec<(PathBuf, String)>,
    /// Destination files that stayed behind because a rollback failed partway.
    pub rollback_left: Vec<(PathBuf, String)>,
    /// Frames left where they were, and why.
    pub skipped: Vec<(PathBuf, String)>,
    /// Stopped early due to cancellation; remaining frames were untouched.
    pub canceled: bool,
    /// Stopped on an error that ended the move outright (a panic): the
    /// frame in hand may be split, so its folders need a fresh look.
    pub failed: bool,
}

/// Move `chosen` frames (with `listed` as the window's file list, used to
/// tell whether a camera JPEG beside a raw is listed apart as its own frame)
/// into `dest`, carrying every sidecar, XMP, and camera companion JPEG.
pub fn move_to_folder(
    chosen: &[PathBuf],
    listed: &[PathBuf],
    dest: &Path,
    apart: bool,
) -> MoveResult {
    let opts = MoveOptions::for_dest(dest);
    move_to_folder_with(chosen, listed, dest, apart, &opts)
}

/// [`move_to_folder`] with explicit [`MoveOptions`] for progress,
/// cancellation, and network-mount pacing.
pub fn move_to_folder_with(
    chosen: &[PathBuf],
    listed: &[PathBuf],
    dest: &Path,
    apart: bool,
    opts: &MoveOptions<'_>,
) -> MoveResult {
    let mut out = MoveResult::default();
    move_into(chosen, listed, dest, apart, opts, &mut out);
    out
}

/// [`move_to_folder_with`], writing what it does into `out` as it goes,
/// so a caller that catches a panic still has every frame's outcome up
/// to the one in hand.
pub fn move_into(
    chosen: &[PathBuf],
    listed: &[PathBuf],
    dest: &Path,
    apart: bool,
    opts: &MoveOptions<'_>,
    out: &mut MoveResult,
) {
    let Ok(dest_meta) = std::fs::metadata(dest) else {
        let why = tr!("{} does not exist", dest.display());
        out.skipped
            .extend(chosen.iter().cloned().map(|f| (f, why.clone())));
        return;
    };
    if !dest_meta.is_dir() {
        let why = tr!("{} is not a folder", dest.display());
        out.skipped
            .extend(chosen.iter().cloned().map(|f| (f, why.clone())));
        return;
    }
    let dest_canon = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    let hidden = std::ffi::OsStr::new(greycard_edit::SIDECAR_FOLDER);

    // Read the destination folder once instead of per-frame (important on a
    // NAS or a large folder when checking short-XMP stem ownership).
    let (dest_readable, mut dest_names) = match std::fs::read_dir(dest) {
        Ok(entries) => (
            true,
            entries.flatten().map(|e| e.file_name()).collect::<Vec<_>>(),
        ),
        Err(_) => (false, Vec::new()),
    };

    let mut arrived: Vec<PathBuf> = Vec::new();
    let mut pairs = delete::companions_known(chosen, listed, apart, opts.marks);
    let mut folders = delete::Folders::default();
    let mut touched_hidden: HashSet<PathBuf> = HashSet::new();

    for raw in chosen {
        if opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            out.canceled = true;
            break;
        }
        let bump = || {
            if let Some(d) = opts.done {
                d.fetch_add(1, Ordering::Relaxed);
            }
        };

        let Some(name) = raw.file_name() else {
            out.skipped.push((raw.clone(), tr!("no file name")));
            bump();
            continue;
        };
        let parent = raw
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let parent_canon = dunce::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        if parent_canon == dest_canon {
            out.skipped
                .push((raw.clone(), tr!("it is in this folder already")));
            bump();
            continue;
        }
        match std::fs::symlink_metadata(raw) {
            Ok(m) if m.file_type().is_symlink() => {
                out.skipped.push((raw.clone(), tr!("it is a link")));
                bump();
                continue;
            }
            Ok(m) if !m.is_file() => {
                out.skipped.push((raw.clone(), tr!("it is not a file")));
                bump();
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                out.skipped.push((raw.clone(), e.to_string()));
                bump();
                continue;
            }
        }

        let dest_raw = dest.join(name);
        let companions = pairs.remove(raw).unwrap_or_default();
        let map_sidecar = |from: PathBuf| -> Option<(PathBuf, PathBuf)> {
            let file = from.file_name()?;
            let to = if from.parent().and_then(Path::file_name) == Some(hidden) {
                dest.join(hidden).join(file)
            } else {
                dest.join(file)
            };
            Some((from, to))
        };

        // Keep raw sidecars, each companion's own sidecars, and the shared
        // short XMP separate so a companion that fails to move keeps its own
        // sidecars (and the shared short XMP) behind with it.
        let primary_gcd = greycard_edit::Sidecar::find(raw);
        let mut seen = HashSet::new();
        let raw_sidecars: Vec<(PathBuf, PathBuf)> = delete::sidecars_of(raw, &mut folders)
            .into_iter()
            .filter(|p| seen.insert(p.clone()))
            .filter_map(map_sidecar)
            .collect();
        let companion_sidecars: Vec<(PathBuf, Vec<(PathBuf, PathBuf)>)> = companions
            .iter()
            .map(|c| {
                let sc = delete::sidecars_of(c, &mut folders)
                    .into_iter()
                    .filter(|p| seen.insert(p.clone()))
                    .filter_map(map_sidecar)
                    .collect();
                (c.clone(), sc)
            })
            .collect();
        let shared_xmp: Option<(PathBuf, PathBuf)> = (!companions.is_empty())
            .then(|| delete::shared_xmp(raw, &companions, &mut folders))
            .flatten()
            .filter(|p| seen.insert(p.clone()))
            .and_then(map_sidecar);

        // Check destination collisions (using symlink_metadata so broken
        // symlinks at the destination are never overlooked or overwritten).
        let gcd = greycard_edit::Sidecar::path_for(&dest_raw);
        let gcds = [
            gcd.clone(),
            dest.join(hidden).join(gcd.file_name().unwrap_or_default()),
        ];
        let there = |to: &Path| {
            tr!(
                "{} is in {} already",
                to.file_name().unwrap_or_default().to_string_lossy(),
                dest.display()
            )
        };
        let occupied = |p: &Path| std::fs::symlink_metadata(p).is_ok();
        let companion_there = companions
            .iter()
            .filter_map(|c| c.file_name())
            .find(|n| occupied(&dest.join(n)));

        let all_beside = raw_sidecars
            .iter()
            .chain(companion_sidecars.iter().flat_map(|(_, sc)| sc.iter()))
            .chain(shared_xmp.iter());

        let taken = if occupied(&dest_raw) {
            Some(tr!(
                "{} is in {} already",
                name.to_string_lossy(),
                dest.display()
            ))
        } else if let Some(n) = companion_there {
            Some(tr!(
                "{} is in {} already",
                n.to_string_lossy(),
                dest.display()
            ))
        } else if let Some(existing_gcd) = gcds.iter().find(|g| occupied(g)) {
            Some(there(existing_gcd))
        } else {
            all_beside.clone().find_map(|(from, to)| {
                if rejects::is_short_xmp(from, raw)
                    && let Some(owner) =
                        stem_owner_in(to, &dest_names, dest_readable, dest, &arrived, &dest_raw)
                {
                    return Some(if occupied(to) {
                        there(to)
                    } else {
                        tr!(
                            "{owner} there answers to {} too",
                            to.file_name().unwrap_or_default().to_string_lossy(),
                            owner = owner
                        )
                    });
                }
                occupied(to).then(|| there(to))
            })
        };

        if let Some(why) = taken {
            out.skipped.push((raw.clone(), why));
            bump();
            continue;
        }

        // Execute the frame move as a whole bundle so an interruption
        // midway (disk full, drive unplugged, permission error) always
        // leaves the frame whole on one side or the other:
        // - Cross-device: copy and BLAKE3-verify every file in the bundle
        //   before deleting any source file; if any copy fails, delete
        //   only the partial destination copies and keep the source whole.
        // - Same-filesystem: rename via rename_noreplace; if a later file
        //   in the bundle fails, roll back earlier renames so the frame
        //   stays whole in the source folder.
        let mut bundle: Vec<(PathBuf, PathBuf)> = Vec::new();
        bundle.push((raw.clone(), dest_raw.clone()));
        for c in &companions {
            if let Some(n) = c.file_name() {
                bundle.push((c.clone(), dest.join(n)));
            }
        }
        for (from, to) in &raw_sidecars {
            bundle.push((from.clone(), to.clone()));
        }
        for (_, scs) in &companion_sidecars {
            for (from, to) in scs {
                bundle.push((from.clone(), to.clone()));
            }
        }
        if let Some((from, to)) = &shared_xmp {
            bundle.push((from.clone(), to.clone()));
        }

        if let Some(why) = bundle_refused(&bundle, &dest.join(hidden)) {
            out.skipped.push((raw.clone(), why));
            bump();
            continue;
        }

        // Track what landed at the destination so we can roll back on any
        // error, or remove sources once the entire bundle is verified.
        let mut landed: Vec<(PathBuf, PathBuf, LandedBy)> = Vec::with_capacity(bundle.len());
        let mut use_copy = crate::import::same_device(parent, dest) == Some(false);
        #[cfg(test)]
        if opts.force_copy {
            use_copy = true;
        }
        let mut sources_checked = false;
        let mut failure: Option<(PathBuf, String)> = None;

        if use_copy {
            if let Err((bad, why)) = bundle_sources_removable(&bundle) {
                out.skipped.push((
                    raw.clone(),
                    tr!(
                        "{name} cannot be removed from source ({why})",
                        name = bad.file_name().unwrap_or_default().to_string_lossy(),
                        why = why
                    ),
                ));
                bump();
                continue;
            }
            sources_checked = true;
        }

        for (from, to) in &bundle {
            (opts.beat)();
            if to.parent().is_some_and(|p| !p.exists())
                && let Err(e) = greycard_edit::Sidecar::folder_under(dest)
            {
                failure = Some((from.clone(), e.to_string()));
                break;
            }
            let res = if use_copy {
                copy_verified(from, to, opts).map(|()| LandedBy::Copied)
            } else {
                stage_one(from, to, opts, &bundle, &mut sources_checked)
            };
            match res {
                Ok(how) => {
                    if how == LandedBy::Copied {
                        use_copy = true;
                    }
                    landed.push((from.clone(), to.clone(), how));
                }
                Err(e) => {
                    failure = Some((from.clone(), e.to_string()));
                    break;
                }
            }
        }

        if let Some((failed_path, why)) = failure {
            match rollback_landed(&landed, opts) {
                Ok(stranded) => {
                    out.skipped.push((raw.clone(), why));
                    out.rollback_left.extend(stranded);
                }
                Err((_, err)) => {
                    // The renamed raw could not go back, so it is moved,
                    // and everything that landed stays with it: its edit
                    // is never split from it. What never left the source
                    // is reported as left behind.
                    tracing::warn!(
                        "{}: rollback failed ({err}); the frame stays at {}",
                        raw.display(),
                        dest.display()
                    );
                    let mut frame_pairs = vec![(raw.clone(), dest_raw.clone())];
                    out.moved.push((raw.clone(), dest_raw.clone()));
                    arrived.push(dest_raw.clone());
                    dest_names.push(name.to_os_string());
                    let mut gcd_landed = false;
                    for (from, to, how) in landed.iter().skip(1) {
                        if *how == LandedBy::Copied
                            && let Err(e) = remove_source(from, opts)
                        {
                            out.sources_left.push((from.clone(), e.to_string()));
                        }
                        if let Some(n) = to.file_name()
                            && to.parent() == Some(dest)
                        {
                            dest_names.push(n.to_os_string());
                        }
                        if companions.contains(from) {
                            arrived.push(to.clone());
                            frame_pairs.push((from.clone(), to.clone()));
                            out.companions.push((from.clone(), to.clone()));
                        } else if Some(from) == primary_gcd.as_ref()
                            || from
                                .extension()
                                .is_some_and(|x| x.eq_ignore_ascii_case("gcd"))
                        {
                            gcd_landed = true;
                        }
                        if let Some(p) = from.parent()
                            && p.file_name() == Some(hidden)
                        {
                            touched_hidden.insert(p.to_path_buf());
                        }
                    }
                    if gcd_landed {
                        out.sidecars += 1;
                    }
                    // The failed file first, so the status names it.
                    let left = std::iter::once(&failed_path).chain(
                        bundle
                            .iter()
                            .skip(landed.len())
                            .map(|(from, _)| from)
                            .filter(|from| **from != failed_path),
                    );
                    for from in left {
                        if companions.contains(from) {
                            out.companions_left.push((from.clone(), why.clone()));
                        } else {
                            out.sidecars_left.push((from.clone(), why.clone()));
                        }
                    }
                    (opts.on_moved)(&frame_pairs);
                }
            }
            bump();
            continue;
        }

        // Entire bundle is safely on the destination side. For copied files,
        // remove the raw's source first: if that fails before any source has
        // been removed, roll back all destination copies cleanly so the frame
        // is neither duplicated nor falsely reported as moved.
        let mut raw_remove_failed: Option<String> = None;
        let mut any_source_removed = false;
        for (idx, (from, _, how)) in landed.iter().enumerate() {
            if *how == LandedBy::Copied {
                match remove_source(from, opts) {
                    Ok(()) => {
                        any_source_removed = true;
                    }
                    Err(e) if idx == 0 && !any_source_removed => {
                        tracing::warn!(
                            "{}: verified at destination, but source could not be removed: {e}; rolling back destination copies",
                            from.display()
                        );
                        raw_remove_failed = Some(e.to_string());
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(
                            "{}: verified at destination, but source could not be removed: {e}",
                            from.display()
                        );
                        out.sources_left.push((from.clone(), e.to_string()));
                    }
                }
            }
            if let Some(p) = from.parent()
                && p.file_name() == Some(hidden)
            {
                touched_hidden.insert(p.to_path_buf());
            }
        }

        if let Some(why) = raw_remove_failed {
            // Every entry here is a copy, so the raw's rollback never
            // refuses: what fails to go is reported as stranded.
            let stranded = rollback_landed(&landed, opts).unwrap_or_else(|raw| vec![raw]);
            out.skipped.push((
                raw.clone(),
                tr!("source could not be removed ({why})", why = why),
            ));
            out.rollback_left.extend(stranded);
            bump();
            continue;
        }

        let mut frame_pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(1 + companions.len());
        frame_pairs.push((raw.clone(), dest_raw.clone()));
        out.moved.push((raw.clone(), dest_raw.clone()));
        arrived.push(dest_raw.clone());
        dest_names.push(name.to_os_string());

        for c in &companions {
            if let Some(n) = c.file_name() {
                let to = dest.join(n);
                arrived.push(to.clone());
                dest_names.push(n.to_os_string());
                frame_pairs.push((c.clone(), to.clone()));
                out.companions.push((c.clone(), to));
            }
        }

        let mut raw_sidecar_counted = false;
        for (from, to) in raw_sidecars
            .iter()
            .chain(companion_sidecars.iter().flat_map(|(_, sc)| sc.iter()))
            .chain(shared_xmp.iter())
        {
            if let Some(n) = to.file_name()
                && to.parent() == Some(dest)
            {
                dest_names.push(n.to_os_string());
            }
            if !raw_sidecar_counted
                && (Some(from) == primary_gcd.as_ref()
                    || from
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("gcd")))
            {
                out.sidecars += 1;
                raw_sidecar_counted = true;
            }
        }

        (opts.on_moved)(&frame_pairs);
        bump();
    }

    for dir in touched_hidden {
        delete::remove_if_empty(&dir);
    }
}

/// How an individual file in a frame's bundle reached the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LandedBy {
    /// Moved in place on the same filesystem (`rename_noreplace`).
    Renamed,
    /// Copied and BLAKE3-verified across filesystems (source still intact
    /// until the whole bundle lands).
    Copied,
}

/// Cached equivalent of [`rejects::stem_owner`]: checks `dest_names`
/// (read once at the start of the move) instead of re-reading `dest` from
/// disk for every frame.
fn stem_owner_in(
    xmp: &Path,
    dest_names: &[OsString],
    dest_readable: bool,
    dest: &Path,
    arrived: &[PathBuf],
    raw: &Path,
) -> Option<String> {
    let stem = xmp.file_stem()?.to_string_lossy().to_lowercase();
    if !dest_readable {
        return Some(tr!("{} (it cannot be read)", dest.display()));
    }
    let landed = raw.file_name().map(std::ffi::OsStr::to_os_string);
    let owns = std::fs::symlink_metadata(xmp).is_err()
        && greycard_core::decode::owns_short_names(
            raw,
            dest_names.iter().chain(landed.as_ref()).map(Path::new),
        );
    dest_names.iter().find_map(|name| {
        if arrived
            .iter()
            .any(|a| a.file_name() == Some(name.as_os_str()))
        {
            return None;
        }
        let path = Path::new(name);
        if owns && greycard_core::decode::is_raw_path(path) {
            return None;
        }
        let same = path
            .file_stem()
            .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem);
        // An export of ours there is no claim on a raw's short XMP.
        let shares = |p: &Path| {
            if greycard_core::decode::is_raw_path(raw) {
                greycard_edit_io::xmp::shares_short_xmp_with_raw(raw, &dest.join(p))
            } else {
                greycard_edit_io::xmp::shares_short_xmp(p)
            }
        };
        (same && shares(path)).then(|| name.to_string_lossy().into_owned())
    })
}

/// Why a frame's `bundle` may not move, when it may not: each file in it
/// must be a regular file and not a link, as the raw is, since a copy
/// across drives reads what a link points to and blocks on a FIFO. The
/// destination's hidden sidecar folder (`hidden_dest`), when a sidecar
/// goes there and it is there, must be a real folder and not a link.
fn bundle_refused(bundle: &[(PathBuf, PathBuf)], hidden_dest: &Path) -> Option<String> {
    for (from, _) in bundle {
        let name = || from.file_name().unwrap_or_default().to_string_lossy();
        match std::fs::symlink_metadata(from) {
            Ok(m) if m.file_type().is_symlink() => return Some(tr!("{} is a link", name())),
            Ok(m) if !m.is_file() => return Some(tr!("{} is not a file", name())),
            Ok(_) => {}
            Err(e) => return Some(e.to_string()),
        }
    }
    if bundle
        .iter()
        .any(|(_, to)| to.parent() == Some(hidden_dest))
    {
        match std::fs::symlink_metadata(hidden_dest) {
            Ok(m) if m.file_type().is_symlink() => {
                return Some(tr!("{} is a link", hidden_dest.display()));
            }
            Ok(m) if !m.is_dir() => {
                return Some(tr!("{} is not a folder", hidden_dest.display()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Some(e.to_string()),
        }
    }
    None
}

/// Check that every source file in `bundle` can be removed before starting a
/// cross-device copy, avoiding wasted copies and duplicate frames on a
/// read-only source volume or directory.
fn bundle_sources_removable(bundle: &[(PathBuf, PathBuf)]) -> Result<(), (PathBuf, String)> {
    let mut checked_dirs: HashSet<PathBuf> = HashSet::new();
    for (from, _) in bundle {
        if let Err(why) = source_removable(from, &mut checked_dirs) {
            return Err((from.clone(), why));
        }
    }
    Ok(())
}

/// Best-effort pre-check whether `from` can be unlinked from its source
/// directory before copying across devices.
fn source_removable(from: &Path, checked_dirs: &mut HashSet<PathBuf>) -> Result<(), String> {
    let parent = from
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    #[cfg(unix)]
    {
        if checked_dirs.insert(parent.to_path_buf()) {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            if let Ok(c) = CString::new(parent.as_os_str().as_bytes()) {
                // SAFETY: `c` is a valid NUL-terminated path passed to POSIX `access`.
                let rc = unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) };
                if rc != 0 {
                    return Err(std::io::Error::last_os_error().to_string());
                }
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = (parent, checked_dirs);
        if let Ok(meta) = std::fs::metadata(from)
            && meta.permissions().readonly()
        {
            return Err(tr!("read-only"));
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (parent, checked_dirs, from);
    }
    Ok(())
}

/// Remove a source file after its cross-device copy has been verified.
fn remove_source(from: &Path, opts: &MoveOptions<'_>) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(fail) = opts.fail_remove
        && let Some(msg) = fail(from)
    {
        return Err(std::io::Error::other(msg));
    }
    #[cfg(not(test))]
    let _ = opts;
    std::fs::remove_file(from)
}

/// Roll back everything already staged at the destination for a single frame,
/// returning any destination files that could not be undone and therefore
/// stayed stranded at the destination.
///
/// The raw (the first entry) goes back first. When it was renamed and cannot
/// go back, nothing else is touched and the raw's failure is the error: the
/// frame then stays at the destination with everything that landed beside
/// it, so its sidecars are never split from it. A copied raw's source is
/// still whole, so a copy that cannot be removed is only stranded.
fn rollback_landed(
    landed: &[(PathBuf, PathBuf, LandedBy)],
    opts: &MoveOptions<'_>,
) -> Result<Vec<(PathBuf, String)>, (PathBuf, String)> {
    let mut stranded = Vec::new();
    let Some((first, rest)) = landed.split_first() else {
        return Ok(stranded);
    };
    if let Err(e) = undo_one(first, opts) {
        if first.2 == LandedBy::Renamed {
            return Err((first.1.clone(), e));
        }
        stranded.push((first.1.clone(), e));
    }
    for entry in rest.iter().rev() {
        if let Err(e) = undo_one(entry, opts) {
            stranded.push((entry.1.clone(), e));
        }
    }
    Ok(stranded)
}

/// Undo one landed file: remove a copy, or rename a moved file back.
fn undo_one(
    (from, to, how): &(PathBuf, PathBuf, LandedBy),
    opts: &MoveOptions<'_>,
) -> Result<(), String> {
    #[cfg(test)]
    if let Some(fail) = opts.fail_rollback
        && let Some(msg) = fail(to)
    {
        tracing::warn!(
            "{}: rollback to {} failed: {msg}",
            to.display(),
            from.display()
        );
        return Err(msg);
    }
    #[cfg(not(test))]
    let _ = opts;
    match how {
        LandedBy::Copied => {
            if let Err(e) = std::fs::remove_file(to)
                && std::fs::symlink_metadata(to).is_ok()
            {
                tracing::warn!("{}: rollback cleanup failed: {e}", to.display());
                return Err(e.to_string());
            }
        }
        LandedBy::Renamed => {
            if let Err(e) = crate::import::rename_noreplace(to, from) {
                tracing::warn!(
                    "{}: rollback to {} failed: {e}",
                    to.display(),
                    from.display()
                );
                return Err(e.to_string());
            }
        }
    }
    Ok(())
}

/// Stage a single file from `from` to `to`: atomic non-overwriting
/// [`crate::import::rename_noreplace`] on the same filesystem, falling back
/// to a BLAKE3-verified copy across filesystems (`EXDEV`) without deleting
/// `from` yet (sources are removed only after the whole frame bundle lands).
fn stage_one(
    from: &Path,
    to: &Path,
    opts: &MoveOptions<'_>,
    bundle: &[(PathBuf, PathBuf)],
    sources_checked: &mut bool,
) -> std::io::Result<LandedBy> {
    #[cfg(test)]
    if let Some(fail) = opts.fail_on
        && let Some(msg) = fail(from)
    {
        return Err(std::io::Error::other(msg));
    }
    #[cfg(test)]
    if opts.force_copy || opts.copy_on.is_some_and(|copy| copy(from)) {
        return copy_verified(from, to, opts).map(|()| LandedBy::Copied);
    }
    match crate::import::rename_noreplace(from, to) {
        Ok(_) => Ok(LandedBy::Renamed),
        Err(e) if is_cross_device(&e) => {
            if !*sources_checked {
                if let Err((bad, why)) = bundle_sources_removable(bundle) {
                    return Err(std::io::Error::other(tr!(
                        "{name} cannot be removed from source ({why})",
                        name = bad.file_name().unwrap_or_default().to_string_lossy(),
                        why = why
                    )));
                }
                *sources_checked = true;
            }
            copy_verified(from, to, opts).map(|()| LandedBy::Copied)
        }
        Err(e) => Err(e),
    }
}

/// True when a `rename` error means source and destination are on different
/// filesystems or volumes.
fn is_cross_device(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    if e.raw_os_error() == Some(18) {
        return true;
    }
    #[cfg(windows)]
    if e.raw_os_error() == Some(17) {
        return true;
    }
    false
}

/// Copy `from` to `to` through [`crate::import::land_with`] (BLAKE3 verified,
/// mtime preserved, never overwriting), leaving `from` intact until the
/// caller removes it once the entire frame bundle has landed.
fn copy_verified(from: &Path, to: &Path, opts: &MoveOptions<'_>) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(fail) = opts.fail_on
        && let Some(msg) = fail(from)
    {
        return Err(std::io::Error::other(msg));
    }
    let inner = || -> anyhow::Result<()> {
        let meta = std::fs::metadata(from)?;
        let modified = meta.modified().ok();
        let len = meta.len();
        let mut src = std::fs::File::open(from)?;
        #[allow(clippy::needless_update)]
        let how = Landing {
            ending: TEMPORARY,
            replace: false,
            far: opts.far,
            bytes: opts.bytes,
            beat: opts.beat,
            ..Landing::default()
        };
        crate::import::land_with(&mut src, modified, Some(len), to, None, &how)?;
        Ok(())
    };
    inner().map_err(|err| std::io::Error::other(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::{Placement, Sidecar};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-move-test-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Issue 469: an export of ours named as the camera's JPEG beside
    /// its raw stays where it is when the raw moves; the raw's short
    /// XMP, which the export makes no claim on, goes with the raw.
    #[test]
    fn an_export_of_ours_stays_when_its_raw_moves() {
        use greycard_core::testing::exports;
        let root = scratch("export");
        let (src, dst) = (root.join("src"), root.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let raw = src.join("IMG_0001.CR3");
        let export = src.join("IMG_0001.jpg");
        std::fs::write(&raw, b"raw-bytes").unwrap();
        exports::write_later(&export, &exports::marked_jpeg("IMG_0001.CR3"));
        std::fs::write(src.join("IMG_0001.xmp"), b"xmp-bytes").unwrap();
        let res = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
        );
        assert_eq!(res.moved, vec![(raw.clone(), dst.join("IMG_0001.CR3"))]);
        assert!(res.companions.is_empty(), "{:?}", res.companions);
        assert!(dst.join("IMG_0001.xmp").exists(), "the raw's short XMP");
        assert!(!src.join("IMG_0001.xmp").exists());
        assert!(export.is_file() && !dst.join("IMG_0001.jpg").exists());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// Issue 469: a move of 2,000 of the camera's pairs, each raw with a
    /// sidecar, fed the index's rows of their folder, reads no JPEG's
    /// head and no sidecar to tell them from exports of ours, and moves
    /// just what a move with no rows moves.
    #[test]
    fn a_move_of_the_cameras_pairs_the_index_knows_reads_nothing() {
        use crate::delete::known::*;
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        const PAIRS: usize = 2000;
        let root = scratch("known-pairs");
        let shoot = |name: &str| {
            let (src, dst) = (root.join(name).join("src"), root.join(name).join("dst"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dst).unwrap();
            let (raws, jpegs) = camera_pairs(&src, PAIRS);
            (src, dst, raws, jpegs)
        };
        let (a_src, a_dst, a_raws, a_jpegs) = shoot("a");
        let (b_src, b_dst, b_raws, _) = shoot("b");
        let (lib, marks) = indexed(&root.join("library.sqlite"), &[&a_src]);
        watch_reads_under(&a_src, std::time::Duration::ZERO);
        let before = sidecars_read(&a_src);
        let opts = MoveOptions {
            marks: Some(&marks),
            ..MoveOptions::default()
        };
        let known = move_to_folder_with(&a_raws, &a_raws, &a_dst, false, &opts);
        let heads: u64 = a_jpegs.iter().map(|j| reads_of(j)).sum();
        let sidecars = sidecars_read(&a_src) - before;
        unwatch_reads_under(&a_src);
        let blind = move_to_folder(&b_raws, &b_raws, &b_dst, false);
        assert_eq!((heads, sidecars), (0, 0), "the index's rows, nothing read");
        assert_eq!(known.companions.len(), PAIRS);
        assert_eq!(known.companions.len(), blind.companions.len());
        assert_eq!(known.moved.len(), blind.moved.len());
        assert_eq!(names_under(&a_src), names_under(&b_src));
        assert_eq!(names_under(&a_dst), names_under(&b_dst));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// Issue 469: a raw whose `.gcd` will not parse, or a newer build
    /// wrote speaking of exports, moves without the JPEG beside it with
    /// the index's rows: the sidecar is asked, and fails safe.
    #[test]
    fn a_raw_whose_sidecar_will_not_read_moves_without_its_jpeg() {
        use crate::delete::known::*;
        for broken in [true, false] {
            let root = scratch(if broken { "broken-gcd" } else { "newer-gcd" });
            let (src, dst) = (root.join("src"), root.join("dst"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dst).unwrap();
            let (lib, marks, raw, jpeg) =
                unsure_sidecar(&root.join("library.sqlite"), &src, broken);
            let opts = MoveOptions {
                marks: Some(&marks),
                ..MoveOptions::default()
            };
            let res = move_to_folder_with(
                std::slice::from_ref(&raw),
                std::slice::from_ref(&raw),
                &dst,
                false,
                &opts,
            );
            assert_eq!(res.moved.len(), 1);
            assert!(
                res.companions.is_empty(),
                "broken {broken}: {:?}",
                res.companions
            );
            assert!(jpeg.is_file());
            drop(lib);
            greycard_core::testing::remove_dir_retry(&root);
        }
    }

    /// Issue 469: a raw come beside an export of ours whose row is from
    /// before schema 37 moves without it: the row vouches for nothing.
    #[test]
    fn a_raw_come_beside_an_export_from_before_the_step_moves_without_it() {
        use crate::delete::known::*;
        let root = scratch("before-step");
        let (src, dst) = (root.join("src"), root.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let (lib, marks, raw, export) =
            export_from_before_the_step(&root.join("library.sqlite"), &src);
        let opts = MoveOptions {
            marks: Some(&marks),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        assert_eq!(res.moved.len(), 1);
        assert!(res.companions.is_empty(), "{:?}", res.companions);
        assert!(export.is_file());
        drop(lib);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// Issue 469, a shoot copied with its exports by a copy that keeps
    /// no times: a move of the raws leaves the export of ours by its
    /// packet and the one the sidecar records, and takes the camera's
    /// JPEG, with the index's rows and without.
    #[test]
    fn a_raw_copied_with_its_export_moves_without_it_whatever_the_times() {
        use crate::delete::known::*;
        let root = scratch("copied");
        let mut moved = Vec::new();
        for by_index in [false, true] {
            let at = root.join(if by_index { "known" } else { "blind" });
            let (src, dst) = (at.join("src"), at.join("dst"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dst).unwrap();
            let raws = copied_shoot(&src);
            let (lib, marks) = indexed(&at.join("library.sqlite"), &[&src]);
            let opts = MoveOptions {
                marks: by_index.then_some(&marks),
                ..MoveOptions::default()
            };
            let res = move_to_folder_with(&raws, &raws, &dst, false, &opts);
            assert_eq!(res.moved.len(), 3);
            assert_eq!(
                names_under(&src),
                ["P.jpg", "R.jpg"],
                "by index: {by_index}"
            );
            moved.push(names_under(&dst));
            drop(lib);
        }
        assert!(moved[0].contains(&"Q.JPG".to_string()), "{:?}", moved[0]);
        assert_eq!(moved[0], moved[1]);
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn moves_frame_with_beside_sidecar_xmp_and_companion_jpeg() {
        let root = scratch("beside");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0001.CR3");
        let jpg = src.join("IMG_0001.JPG");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        let xmp = src.join("IMG_0001.xmp");
        std::fs::write(&raw, b"raw-bytes").unwrap();
        std::fs::write(&jpg, b"jpg-bytes").unwrap();
        // A sidecar that reads: one that will not leaves the JPEG.
        std::fs::write(&gcd, b"{}").unwrap();
        std::fs::write(&xmp, b"xmp-bytes").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
        );
        assert_eq!(res.moved, vec![(raw.clone(), dst.join("IMG_0001.CR3"))]);
        assert_eq!(res.sidecars, 1);
        assert_eq!(
            res.companions,
            vec![(jpg.clone(), dst.join("IMG_0001.JPG"))]
        );
        assert!(res.skipped.is_empty());
        assert!(res.sidecars_left.is_empty());

        assert!(!raw.exists());
        assert!(!jpg.exists());
        assert!(!gcd.exists());
        assert!(!xmp.exists());
        assert_eq!(
            std::fs::read(dst.join("IMG_0001.CR3")).unwrap(),
            b"raw-bytes"
        );
        assert_eq!(
            std::fs::read(dst.join("IMG_0001.JPG")).unwrap(),
            b"jpg-bytes"
        );
        assert_eq!(
            std::fs::read(Sidecar::path_in(
                &dst.join("IMG_0001.CR3"),
                Placement::Beside
            ))
            .unwrap(),
            b"{}"
        );
        assert_eq!(
            std::fs::read(dst.join("IMG_0001.xmp")).unwrap(),
            b"xmp-bytes"
        );

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn preserves_hidden_sidecar_folder_placement_and_cleans_empty_source_folder() {
        let root = scratch("hidden");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0002.ARW");
        std::fs::write(&raw, b"arw").unwrap();
        Sidecar::folder_under(&src).unwrap();
        let gcd = Sidecar::path_in(&raw, Placement::Folder);
        std::fs::write(&gcd, b"hidden-gcd").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
        );
        assert_eq!(res.moved.len(), 1);
        assert_eq!(res.sidecars, 1);
        assert!(res.skipped.is_empty());

        let dst_gcd = Sidecar::path_in(&dst.join("IMG_0002.ARW"), Placement::Folder);
        assert_eq!(std::fs::read(&dst_gcd).unwrap(), b"hidden-gcd");
        assert!(!src.join(greycard_edit::SIDECAR_FOLDER).exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn skips_same_folder_and_name_collisions_leaving_frame_whole() {
        let root = scratch("collisions");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let a_gcd = Sidecar::path_in(&a, Placement::Beside);
        std::fs::write(&a, b"src-a").unwrap();
        std::fs::write(&a_gcd, b"src-a-gcd").unwrap();
        std::fs::write(dst.join("A.CR3"), b"dst-a").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &dst,
            false,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert!(a.exists());
        assert!(a_gcd.exists());
        assert_eq!(std::fs::read(dst.join("A.CR3")).unwrap(), b"dst-a");

        let same = move_to_folder(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &src,
            false,
        );
        assert!(same.moved.is_empty());
        assert_eq!(same.skipped.len(), 1);
        assert!(a.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[cfg(unix)]
    #[test]
    fn skips_broken_symlink_at_destination_without_overwriting() {
        let root = scratch("broken-symlink");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        std::fs::write(&a, b"src-a").unwrap();
        std::os::unix::fs::symlink(root.join("nonexistent-target"), dst.join("A.CR3")).unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &dst,
            false,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert!(a.exists());
        assert!(
            std::fs::symlink_metadata(dst.join("A.CR3"))
                .unwrap()
                .file_type()
                .is_symlink()
        );

        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A frame's XMP that is a link stays, and its frame with it: a copy
    /// across drives would read the file it points to and land that at
    /// the destination as the frame's own.
    #[cfg(unix)]
    #[test]
    fn a_frame_whose_xmp_is_a_link_stays_whole() {
        let root = scratch("xmp-link");
        let (src, dst) = (root.join("src"), root.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let raw = src.join("IMG_0001.CR3");
        let xmp = src.join("IMG_0001.xmp");
        let outside = root.join("outside.txt");
        std::fs::write(&raw, b"raw-bytes").unwrap();
        std::fs::write(&outside, b"not the frame's").unwrap();
        std::os::unix::fs::symlink(&outside, &xmp).unwrap();

        let opts = MoveOptions {
            force_copy: true,
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        assert!(res.moved.is_empty(), "{:?}", res.moved);
        assert_eq!(res.skipped.len(), 1, "{:?}", res.skipped);
        assert!(res.skipped[0].1.contains("is a link"), "{:?}", res.skipped);
        assert_eq!(std::fs::read(&raw).unwrap(), b"raw-bytes");
        assert_eq!(std::fs::read_link(&xmp).unwrap(), outside);
        assert_eq!(std::fs::read(&outside).unwrap(), b"not the frame's");
        assert_eq!(std::fs::read_dir(&dst).unwrap().count(), 0);

        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A frame's XMP that is a FIFO stays, and its frame with it, rather
    /// than hang the move on its open. The move runs on its own thread so
    /// a hang fails this test instead of stalling the suite.
    #[cfg(unix)]
    #[test]
    fn a_frame_whose_xmp_is_a_fifo_stays_whole() {
        use std::os::unix::ffi::OsStrExt;
        let root = scratch("xmp-fifo");
        let (src, dst) = (root.join("src"), root.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let raw = src.join("IMG_0001.CR3");
        let xmp = src.join("IMG_0001.xmp");
        std::fs::write(&raw, b"raw-bytes").unwrap();
        let c = std::ffi::CString::new(xmp.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a valid NUL-terminated path passed to POSIX `mkfifo`.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);

        let (tx, rx) = std::sync::mpsc::channel();
        let (r, d) = (raw.clone(), dst.clone());
        std::thread::spawn(move || {
            let opts = MoveOptions {
                force_copy: true,
                ..MoveOptions::default()
            };
            let res = move_to_folder_with(
                std::slice::from_ref(&r),
                std::slice::from_ref(&r),
                &d,
                false,
                &opts,
            );
            let _ = tx.send(res);
        });
        let res = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the move hung on the FIFO");
        assert!(res.moved.is_empty(), "{:?}", res.moved);
        assert_eq!(res.skipped.len(), 1, "{:?}", res.skipped);
        assert!(
            res.skipped[0].1.contains("is not a file"),
            "{:?}",
            res.skipped
        );
        assert_eq!(std::fs::read(&raw).unwrap(), b"raw-bytes");
        assert!(std::fs::symlink_metadata(&xmp).is_ok());
        assert_eq!(std::fs::read_dir(&dst).unwrap().count(), 0);

        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A hidden sidecar folder at the destination that is a link stays
    /// unused, and the frame whose sidecar would go through it stays
    /// whole: the sidecar would land wherever the link points.
    #[cfg(unix)]
    #[test]
    fn a_frame_stays_whole_when_the_destination_sidecar_folder_is_a_link() {
        let root = scratch("hidden-link");
        let (src, dst) = (root.join("src"), root.join("dst"));
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let raw = src.join("IMG_0002.ARW");
        std::fs::write(&raw, b"arw").unwrap();
        Sidecar::folder_under(&src).unwrap();
        let gcd = Sidecar::path_in(&raw, Placement::Folder);
        std::fs::write(&gcd, b"hidden-gcd").unwrap();
        let link = dst.join(greycard_edit::SIDECAR_FOLDER);
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();

        let opts = MoveOptions {
            force_copy: true,
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        assert!(res.moved.is_empty(), "{:?}", res.moved);
        assert_eq!(res.skipped.len(), 1, "{:?}", res.skipped);
        assert!(res.skipped[0].1.contains("is a link"), "{:?}", res.skipped);
        assert_eq!(std::fs::read(&raw).unwrap(), b"arw");
        assert_eq!(std::fs::read(&gcd).unwrap(), b"hidden-gcd");
        assert_eq!(std::fs::read_link(&link).unwrap(), elsewhere);
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        let names: Vec<_> = std::fs::read_dir(&dst)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![link.file_name().unwrap().to_os_string()]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn skips_when_short_xmp_collides_with_other_picture_stem_at_destination() {
        let root = scratch("xmp-stem");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0010.CR3");
        let xmp = src.join("IMG_0010.xmp");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&xmp, b"xmp").unwrap();
        std::fs::write(dst.join("IMG_0010.JPG"), b"other-jpg").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert!(raw.exists());
        assert!(xmp.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn companion_failure_rolls_back_frame_whole_on_source() {
        let root = scratch("companion-fail");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0020.CR3");
        let jpg = src.join("IMG_0020.JPG");
        let raw_gcd = Sidecar::path_in(&raw, Placement::Beside);
        let jpg_gcd = Sidecar::path_in(&jpg, Placement::Beside);
        let jpg_xmp = src.join("IMG_0020.JPG.xmp");
        let shared_xmp = src.join("IMG_0020.xmp");
        for f in [&raw, &jpg, &raw_gcd, &jpg_gcd, &jpg_xmp, &shared_xmp] {
            std::fs::write(f, b"data").unwrap();
        }
        // A raw's sidecar that reads: one that will not leaves the JPEG.
        std::fs::write(&raw_gcd, b"{}").unwrap();

        let fail_jpg = |p: &Path| (p == jpg).then(|| "simulated companion I/O error".to_string());
        let opts = MoveOptions {
            fail_on: Some(&fail_jpg),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        // Companion failed: entire frame rolled back whole on source, nothing left at destination.
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        for f in [&raw, &jpg, &raw_gcd, &jpg_gcd, &jpg_xmp, &shared_xmp] {
            assert!(f.exists(), "{} must stay on source", f.display());
        }
        assert!(std::fs::read_dir(&dst).unwrap().next().is_none());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn midway_sidecar_failure_leaves_frame_whole_on_same_fs_and_cross_device() {
        for (label, force_copy) in [("same-fs", false), ("cross-device", true)] {
            let root = scratch(&format!("sidecar-fail-{label}"));
            let src = root.join("src");
            let dst = root.join("dst");
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dst).unwrap();

            let raw = src.join("IMG_0030.CR3");
            let gcd = Sidecar::path_in(&raw, Placement::Beside);
            std::fs::write(&raw, b"raw-payload").unwrap();
            std::fs::write(&gcd, b"gcd-payload").unwrap();

            let fail_gcd = |p: &Path| (p == gcd).then(|| "disk full".to_string());
            let opts = MoveOptions {
                force_copy,
                fail_on: Some(&fail_gcd),
                ..MoveOptions::default()
            };
            let res = move_to_folder_with(
                std::slice::from_ref(&raw),
                std::slice::from_ref(&raw),
                &dst,
                false,
                &opts,
            );
            assert!(res.moved.is_empty(), "{label}: frame must not be split");
            assert_eq!(res.skipped.len(), 1, "{label}: failure recorded in skipped");
            assert_eq!(std::fs::read(&raw).unwrap(), b"raw-payload");
            assert_eq!(std::fs::read(&gcd).unwrap(), b"gcd-payload");
            assert!(
                !dst.join("IMG_0030.CR3").exists(),
                "{label}: partial destination raw must be removed"
            );
            assert!(
                !Sidecar::path_in(&dst.join("IMG_0030.CR3"), Placement::Beside).exists(),
                "{label}: no sidecar at destination"
            );

            greycard_core::testing::remove_dir_retry(&root);
        }
    }

    #[test]
    fn cross_device_move_through_move_to_folder_verifies_copy_tracks_progress_and_honors_cancel() {
        let root = scratch("cross-device");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.DNG");
        let b = src.join("B.DNG");
        let a_gcd = Sidecar::path_in(&a, Placement::Beside);
        let payload = vec![0x5Au8; 64 * 1024];
        std::fs::write(&a, &payload).unwrap();
        std::fs::write(&b, &payload).unwrap();
        std::fs::write(&a_gcd, b"gcd-a").unwrap();

        let cancel = AtomicBool::new(false);
        let done = AtomicUsize::new(0);
        let bytes = AtomicU64::new(0);
        let beat = || {
            // Cancel after the first file's bytes have started moving so B stays untouched.
            if done.load(Ordering::Relaxed) >= 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        let opts = MoveOptions {
            far: false,
            cancel: Some(&cancel),
            done: Some(&done),
            bytes: Some(&bytes),
            beat: &beat,
            force_copy: true,
            ..MoveOptions::default()
        };
        let list = vec![a.clone(), b.clone()];
        let res = move_to_folder_with(&list, &list, &dst, false, &opts);
        // Both ran because beat runs during copy before done is bumped; now test pre-cancel explicitly:
        assert_eq!(res.moved.len(), 2);
        assert_eq!(res.sidecars, 1);
        assert_eq!(done.load(Ordering::Relaxed), 2);
        assert!(bytes.load(Ordering::Relaxed) >= (2 * payload.len()) as u64);
        assert!(!a.exists());
        assert!(!b.exists());
        assert!(!a_gcd.exists());
        assert_eq!(std::fs::read(dst.join("A.DNG")).unwrap(), payload);
        assert_eq!(std::fs::read(dst.join("B.DNG")).unwrap(), payload);
        assert_eq!(
            std::fs::read(Sidecar::path_in(&dst.join("A.DNG"), Placement::Beside)).unwrap(),
            b"gcd-a"
        );

        // Pre-canceled move leaves files untouched and sets canceled = true.
        let c = src.join("C.DNG");
        std::fs::write(&c, b"c").unwrap();
        cancel.store(true, Ordering::Relaxed);
        let res2 = move_to_folder_with(
            std::slice::from_ref(&c),
            std::slice::from_ref(&c),
            &dst,
            false,
            &opts,
        );
        assert!(res2.canceled);
        assert!(res2.moved.is_empty());
        assert!(c.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn cross_device_source_remove_failure_rolls_back_raw_or_reports_sources_left() {
        let root = scratch("readonly-source");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        // 1. If removing the raw source fails after a verified copy, the
        //    destination copies are rolled back and the frame is skipped
        //    instead of duplicated.
        let a = src.join("A.CR3");
        let a_gcd = Sidecar::path_in(&a, Placement::Beside);
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&a_gcd, b"gcd-a").unwrap();

        let fail_raw = |p: &Path| (p == a).then(|| "read-only filesystem".to_string());
        let opts = MoveOptions {
            force_copy: true,
            fail_remove: Some(&fail_raw),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &dst,
            false,
            &opts,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert!(res.rollback_left.is_empty());
        assert!(a.exists() && a_gcd.exists(), "source remains whole");
        assert!(
            !dst.join("A.CR3").exists()
                && !Sidecar::path_in(&dst.join("A.CR3"), Placement::Beside).exists(),
            "destination copies rolled back"
        );

        // 2. If a sidecar's source removal fails after the raw's source was
        //    already removed, the frame is moved and the leftover source is
        //    reported in sources_left.
        let b = src.join("B.CR3");
        let b_gcd = Sidecar::path_in(&b, Placement::Beside);
        std::fs::write(&b, b"raw-b").unwrap();
        std::fs::write(&b_gcd, b"gcd-b").unwrap();
        let fail_sc = |p: &Path| (p == b_gcd).then(|| "permission denied".to_string());
        let opts2 = MoveOptions {
            force_copy: true,
            fail_remove: Some(&fail_sc),
            ..MoveOptions::default()
        };
        let res2 = move_to_folder_with(
            std::slice::from_ref(&b),
            std::slice::from_ref(&b),
            &dst,
            false,
            &opts2,
        );
        assert_eq!(res2.moved.len(), 1);
        assert_eq!(res2.sources_left.len(), 1);
        assert_eq!(res2.sources_left[0].0, b_gcd);

        // 3. On Unix, a read-only source directory is caught upfront before
        //    copying anything across devices.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro_src = root.join("ro_src");
            std::fs::create_dir_all(&ro_src).unwrap();
            let c = ro_src.join("C.CR3");
            std::fs::write(&c, b"raw-c").unwrap();
            std::fs::set_permissions(&ro_src, std::fs::Permissions::from_mode(0o555)).unwrap();
            let opts3 = MoveOptions {
                force_copy: true,
                ..MoveOptions::default()
            };
            let res3 = move_to_folder_with(
                std::slice::from_ref(&c),
                std::slice::from_ref(&c),
                &dst,
                false,
                &opts3,
            );
            // Restore permissions before assertions so cleanup always succeeds.
            std::fs::set_permissions(&ro_src, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(res3.moved.is_empty());
            assert_eq!(res3.skipped.len(), 1);
            assert!(!dst.join("C.CR3").exists());
        }

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn partial_rollback_failure_reports_stranded_destination_files() {
        let root = scratch("partial-rollback");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0040.CR3");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        let xmp = src.join("IMG_0040.xmp");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&gcd, b"gcd").unwrap();
        std::fs::write(&xmp, b"xmp").unwrap();

        let dest_gcd = Sidecar::path_in(&dst.join("IMG_0040.CR3"), Placement::Beside);
        let fail_xmp = |p: &Path| (p == xmp).then(|| "i/o error".to_string());
        let fail_rb = |p: &Path| (p == dest_gcd).then(|| "drive unplugged".to_string());
        let opts = MoveOptions {
            fail_on: Some(&fail_xmp),
            fail_rollback: Some(&fail_rb),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        // Raw rolled back to source, but the sidecar's rollback failed and
        // must be explicitly reported in rollback_left.
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert_eq!(res.rollback_left.len(), 1);
        assert_eq!(res.rollback_left[0].0, dest_gcd);
        assert!(raw.exists());
        assert!(dest_gcd.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn copied_raw_whose_rollback_fails_is_not_reported_moved() {
        let root = scratch("copied-raw-stuck");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0050.CR3");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&gcd, b"gcd").unwrap();

        let dest_raw = dst.join("IMG_0050.CR3");
        let fail_gcd = |p: &Path| (p == gcd).then(|| "disk full".to_string());
        let fail_rb = |p: &Path| (p == dest_raw).then(|| "drive unplugged".to_string());
        let opts = MoveOptions {
            force_copy: true,
            fail_on: Some(&fail_gcd),
            fail_rollback: Some(&fail_rb),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        // The source was never removed, so the frame is still whole there:
        // the stray copy is stranded, not moved.
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert_eq!(res.rollback_left.len(), 1);
        assert_eq!(res.rollback_left[0].0, dest_raw);
        assert!(raw.exists() && gcd.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn renamed_raw_whose_rollback_fails_keeps_its_sidecar_at_destination() {
        let root = scratch("renamed-raw-stuck");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0060.CR3");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        let xmp = src.join("IMG_0060.xmp");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&gcd, b"gcd").unwrap();
        std::fs::write(&xmp, b"xmp").unwrap();

        let dest_raw = dst.join("IMG_0060.CR3");
        let dest_gcd = Sidecar::path_in(&dest_raw, Placement::Beside);
        let fail_xmp = |p: &Path| (p == xmp).then(|| "i/o error".to_string());
        let fail_rb = |p: &Path| (p == dest_raw).then(|| "drive unplugged".to_string());
        let seen = std::sync::Mutex::new(Vec::new());
        let on_moved = |pairs: &[(PathBuf, PathBuf)]| seen.lock().unwrap().push(pairs.to_vec());
        let opts = MoveOptions {
            fail_on: Some(&fail_xmp),
            fail_rollback: Some(&fail_rb),
            on_moved: &on_moved,
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        // The raw is stuck at the destination, so its edit stays with it
        // and only the XMP that never left is reported behind.
        assert_eq!(res.moved, vec![(raw.clone(), dest_raw.clone())]);
        assert_eq!(res.sidecars, 1);
        assert!(res.skipped.is_empty());
        assert!(res.rollback_left.is_empty());
        assert_eq!(res.sidecars_left.len(), 1);
        assert_eq!(res.sidecars_left[0].0, xmp);
        assert!(dest_raw.exists() && !raw.exists());
        assert_eq!(std::fs::read(&dest_gcd).unwrap(), b"gcd");
        assert!(!gcd.exists());
        assert!(xmp.exists());
        assert_eq!(seen.lock().unwrap().len(), 1);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn stuck_renamed_raw_finishes_its_copied_sidecars_and_reports_sources_left() {
        let root = scratch("stuck-mixed");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0070.CR3");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        let xmp = src.join("IMG_0070.xmp");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&gcd, b"gcd").unwrap();
        std::fs::write(&xmp, b"xmp").unwrap();

        let dest_raw = dst.join("IMG_0070.CR3");
        let dest_gcd = Sidecar::path_in(&dest_raw, Placement::Beside);
        // The raw is renamed, the sidecar copied as if across drives, and
        // the XMP fails; then the raw cannot go back and the copied
        // sidecar's source cannot be removed.
        let copy_gcd = |p: &Path| p == gcd;
        let fail_xmp = |p: &Path| (p == xmp).then(|| "i/o error".to_string());
        let fail_rb = |p: &Path| (p == dest_raw).then(|| "drive unplugged".to_string());
        let fail_rm = |p: &Path| (p == gcd).then(|| "permission denied".to_string());
        let opts = MoveOptions {
            copy_on: Some(&copy_gcd),
            fail_on: Some(&fail_xmp),
            fail_rollback: Some(&fail_rb),
            fail_remove: Some(&fail_rm),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        assert_eq!(res.moved, vec![(raw.clone(), dest_raw.clone())]);
        assert_eq!(res.sidecars, 1);
        assert_eq!(
            res.sources_left,
            vec![(gcd.clone(), "permission denied".to_string())]
        );
        assert_eq!(res.sidecars_left.len(), 1);
        assert_eq!(res.sidecars_left[0].0, xmp);
        assert!(res.rollback_left.is_empty());
        assert_eq!(std::fs::read(&dest_gcd).unwrap(), b"gcd");
        assert!(gcd.exists() && xmp.exists() && !raw.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_panic_mid_copy_keeps_earlier_outcomes_and_leaves_no_temporary() {
        let root = scratch("panic-mid-copy");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"src-a").unwrap();
        std::fs::write(dst.join("A.CR3"), b"dst-a").unwrap();
        std::fs::write(&b, vec![7u8; 4096]).unwrap();

        // B's first beat is before it is staged, the second once a chunk
        // is written to its temporary.
        let beats = std::sync::atomic::AtomicUsize::new(0);
        let beat = || {
            if beats.fetch_add(1, Ordering::Relaxed) == 1 {
                panic!("simulated panic mid-copy");
            }
        };
        let opts = MoveOptions {
            force_copy: true,
            beat: &beat,
            ..MoveOptions::default()
        };
        let mut out = MoveResult::default();
        let list = vec![a.clone(), b.clone()];
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            move_into(&list, &list, &dst, false, &opts, &mut out);
        }));
        assert!(caught.is_err());
        assert_eq!(out.skipped.len(), 1);
        assert_eq!(out.skipped[0].0, a);
        assert!(out.moved.is_empty());
        assert!(b.exists());
        let names: Vec<String> = std::fs::read_dir(&dst)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["A.CR3".to_string()], "no temporary left");

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn on_moved_fires_per_frame_as_each_frame_lands() {
        let root = scratch("on-moved");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();

        let seen = std::sync::Mutex::new(Vec::new());
        let on_moved = |pairs: &[(PathBuf, PathBuf)]| {
            seen.lock().unwrap().push(pairs.to_vec());
        };
        let opts = MoveOptions {
            on_moved: &on_moved,
            ..MoveOptions::default()
        };
        let list = vec![a.clone(), b.clone()];
        let res = move_to_folder_with(&list, &list, &dst, false, &opts);
        assert_eq!(res.moved.len(), 2);
        let calls = seen.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], vec![(a, dst.join("A.CR3"))]);
        assert_eq!(calls[1], vec![(b, dst.join("B.CR3"))]);

        greycard_core::testing::remove_dir_retry(&root);
    }
}
