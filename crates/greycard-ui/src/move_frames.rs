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
pub(crate) enum LandedBy {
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
pub(crate) fn rollback_landed(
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
        let mut src = greycard_core::fs::open_regular(from)?;
        let meta = src.metadata()?;
        let modified = meta.modified().ok();
        let len = meta.len();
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
mod tests;
