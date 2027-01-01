//! An export with no window: the frames named, each under its
//! sidecar's edit with the overrides laid on top, sent to a worker of
//! its own as a set, and the caller waiting on the set's outcome. The
//! command line's `greycard export` and the editor's `--export` both
//! run it.
//!
//! The export never needed the window: its part was only to read the
//! sidecar, lay the overrides on it, fill the sheet, and wait, and all
//! of that is here. What it lent was its device, and the export runs
//! there every stage with a device version, as the viewport does. The
//! engine makes no device: the caller lends the run one ([`Lent`]), the
//! command line's own made by `Context::for_export` where the machine
//! has a GPU, and the run lends it to its worker as the window lends
//! its own, so the editor's export and this one are one picture on one
//! machine. Without one, every stage runs on the CPU.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use greycard_edit::{DisplayCurve, Edit, WhiteBalance, preset};
use greycard_render::export;

use crate::ai::{parts_left_out, parts_words};
use crate::preset_fit::preset_at_start;
use crate::settings::Shared;
use crate::worker::{Job, Outcome, Worker};
use crate::{export_name, queue, sheet};

/// What an export is asked for, as the command line names it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    /// The frames: one file; one folder, whose frame opened is the one
    /// the settings remember in it, else its first, as the window opens
    /// it; or several files, each a frame of the set (with `all`, a
    /// folder among them brings its every frame). None for the folder
    /// of the last file the settings remember.
    pub paths: Vec<PathBuf>,
    /// The file the frame goes to, or the folder the set goes into (one
    /// that is there, or a path ending in a separator).
    pub target: PathBuf,
    /// Rows of the folder opened (from 0) in the set beside the frame
    /// opened.
    pub also: Vec<usize>,
    /// Every frame of the folder opened.
    pub all: bool,
    /// A develop preset laid over the frame opened's edit, as a step
    /// in its history.
    pub preset: Option<String>,
    /// The export preset the sheet is filled from.
    pub export_preset: Option<String>,
    /// The long edge over the sheet's size.
    pub long_edge: Option<u32>,
    /// What a file there already gets, over the sheet's choice.
    pub on_exists: Option<export::OnExists>,
    /// The version of each frame exported, by its name.
    pub version_name: Option<String>,
    /// The filter a frame must pass to be in the set, written as in
    /// the filter bar; only the terms a frame's sidecar answers
    /// (`Term::is_meta`), since an export filters on no index: it asks the
    /// library only whether an edit is still to follow its moved frame.
    pub filter: Option<String>,
    /// What is laid over the frame opened's edit for this run alone.
    pub overrides: Overrides,
    /// Neither read nor write sidecars.
    pub no_sidecars: bool,
    /// Write sidecars under the frame folder's `.greycard`, over the
    /// settings' choice.
    pub sidecar_folder: bool,
    /// Write the `.xmp` with each sidecar, over the settings' choice.
    pub xmp_sidecars: bool,
    /// The author each file names, over the frame's own and the settings'
    /// (and so over the camera's); blank for none this run, the camera's
    /// standing.
    pub author: Option<String>,
    /// The copyright each file carries, as `author`.
    pub copyright: Option<String>,
}

impl Request {
    /// The author and copyright this run writes: each flag's over the
    /// settings' own.
    pub fn rights(&self, remembered: &Shared) -> export::Rights {
        let kept = remembered.rights();
        let given = export::Rights::new(
            self.author.as_deref().unwrap_or_default(),
            self.copyright.as_deref().unwrap_or_default(),
        );
        export::Rights {
            author: match &self.author {
                Some(_) => given.author,
                None => kept.author,
            },
            copyright: match &self.copyright {
                Some(_) => given.copyright,
                None => kept.copyright,
            },
            ..export::Rights::default()
        }
    }

    /// What a frame's meta says for its exports ([`export::said_of`]),
    /// but an author or a copyright the run gives a flag for, blank or
    /// not: typed for the run, it wins over the frame's own.
    fn said_of(&self, meta: &greycard_edit::Meta) -> export::Rights {
        let said = export::said_of(meta);
        export::Rights {
            author: said.author.filter(|_| self.author.is_none()),
            copyright: said.copyright.filter(|_| self.copyright.is_none()),
            ..said
        }
    }
}

/// What an export run writes: each frame under its edit, and the
/// sheet the set is written under.
pub struct Plan {
    pub frames: Vec<queue::Frame>,
    /// `--export DIR`: the folder the frames go into. None for
    /// `--export FILE`, one frame to the path given.
    pub folder: Option<PathBuf>,
    pub settings: export::Settings,
    pub on_exists: export::OnExists,
    /// The export preset the sheet is as saved, for each frame's
    /// history; none when it is not one.
    pub preset: Option<String>,
    /// Where each frame's sidecar is written with the export noted in
    /// its history; none with sidecars off.
    pub placement: Option<greycard_edit::Placement>,
    /// Whether that write writes the frame's `.xmp` too, as the
    /// window's every sidecar write does (`--xmp-sidecars`, or the
    /// Settings sheet's choice).
    pub xmp: bool,
    /// The user's library index, when the run may note in it the
    /// archive copies its sidecar writes leave waiting (§233): the
    /// editor's own, never one named on the command line, and None
    /// in a test. It is opened only if it is there and at this
    /// build's schema; a run never makes, migrates or rebuilds it.
    pub index: Option<PathBuf>,
    /// The frames left out before the run, each by its path, with why:
    /// its sidecar will not read or cannot be looked for, or what is
    /// placed on it waits on a shape nothing can measure (§724). Each is
    /// a frame that failed, as one that will not decode is.
    pub unready: Vec<(PathBuf, &'static str)>,
    /// The frames `--all` brought in that have no version of the name
    /// `--version-name` gave, left out of the set. Not a failure: the
    /// set is the frames that have it.
    pub no_version: Vec<PathBuf>,
    /// The frames left out of the set by `--filter`. Not a failure
    /// either: leaving frames out is what the filter is for.
    pub filtered: Vec<PathBuf>,
    /// What a raw with no edit started from by the settings, for the
    /// record of one exported so.
    pub fresh: greycard_edit_io::on_disk::Fresh,
}

/// What came of a run.
pub struct Finished {
    pub tally: queue::Tally,
    /// The frames written without something their edit names: a
    /// camera profile not in the profile directory or that would not
    /// read, a look not in the look directory, a learned model not
    /// downloaded or failing.
    pub left_out: usize,
    /// The frames `--all` brought in and left out of the set for want
    /// of the version `--version-name` names ([`Plan::no_version`]).
    pub no_version: usize,
    /// The line the run ends on, for whoever ran it.
    pub line: String,
}

/// The exit codes: every frame written as its edit asks (or left, as
/// `--on-exists skip` asks); a frame not written, or a run that could
/// not begin; every frame written, but some without something their
/// edit names that this machine has not got (a camera profile, a look,
/// a learned model) or could not read or run, or some of a folder's
/// frames left out without the version `--version-name` names.
pub const WRITTEN: u8 = 0;
pub const FAILED: u8 = 1;
pub const LEFT_OUT: u8 = 2;

/// What a frame counted toward [`LEFT_OUT`] went without, in the run's
/// last line.
const MISSING: &str = "something its edit names that this machine has not got";

impl Finished {
    /// Whether every frame went: one that failed, or a set that never
    /// finished, is a failure a script can see. A file there already
    /// and left alone, as `--on-exists skip` asks, is not.
    pub fn succeeded(&self) -> bool {
        self.tally.failed.is_empty() && self.tally.canceled == 0
    }

    /// The process's exit code for the run.
    pub fn code(&self) -> u8 {
        if !self.succeeded() {
            FAILED
        } else if self.left_out > 0 || self.no_version > 0 {
            LEFT_OUT
        } else {
            WRITTEN
        }
    }
}

/// What `req` asks to be written, with `remembered` the settings
/// file's sheet and presets and `presets` the store a `--preset` is
/// looked up in. An error for anything the request names that cannot
/// be done, before a frame is begun.
pub fn plan(
    req: &Request,
    remembered: &Shared,
    presets: Option<&preset::Store>,
    index: Option<PathBuf>,
) -> Result<Plan> {
    check_all(req)?;
    let filter = req.filter.as_deref().map(sidecar_filter).transpose()?;
    if filter.is_some() {
        // The filter reads each frame's sidecar: with none read, every
        // frame would fail it, and the run would blame the filter.
        anyhow::ensure!(
            !req.no_sidecars,
            "--filter reads each frame's sidecar, and --no-sidecars reads none: drop one of them"
        );
        // A folder without `--all` opens one frame of it, so the
        // filter would test that frame alone and not the folder.
        anyhow::ensure!(
            req.all || (!req.paths.is_empty() && req.paths.iter().all(|p| !p.is_dir())),
            "--filter on a folder tests every frame of it: add --all"
        );
    }
    // A version lives in the frame's sidecar: with none read, no frame
    // would have it, and the run would blame the frames.
    anyhow::ensure!(
        req.version_name.is_none() || !req.no_sidecars,
        "--version-name reads each frame's sidecar, and --no-sidecars reads none: drop one of them"
    );
    let target = req.target.as_path();
    // The files, and which of them is the one opened: as the window
    // opens them, the file named, or a folder's last file when the
    // settings remember one in it, else its first; several named are
    // each a frame of the set.
    let last_file = (!remembered.last_file.is_empty())
        // Up to 0.15 the window wrote it with Windows' `\\?\` prefix.
        .then(|| dunce::simplified(Path::new(&remembered.last_file)).to_path_buf())
        .filter(|p| p.is_file());
    let several = req.paths.len() > 1;
    let (files, first) = match req.paths.as_slice() {
        [path] => {
            let files = greycard_library::files::list_files(path, remembered.jpegs_apart)?;
            anyhow::ensure!(!files.is_empty(), "no RAW files at {}", path.display());
            let first = if path.is_dir() {
                position_of(&files, last_file.as_deref())
            } else {
                0
            };
            (files, first)
        }
        [] => {
            let dir = last_file.as_deref().and_then(Path::parent).context(
                "an export wants a file or a folder to export from, and no last file is remembered",
            )?;
            let files = greycard_library::files::list_files(dir, remembered.jpegs_apart)?;
            anyhow::ensure!(!files.is_empty(), "no RAW files at {}", dir.display());
            let first = position_of(&files, last_file.as_deref());
            (files, first)
        }
        paths => (named(paths, req.all, remembered.jpegs_apart)?, 0),
    };
    let into_folder = export_folder(target, !req.also.is_empty() || req.all || several);
    check_also(req, into_folder, files.len())?;
    anyhow::ensure!(
        !(req.all || several) || into_folder,
        "{} names a set, and {} is one frame's file: give a folder (one that is there, or a path ending in a separator)",
        if req.all {
            "--all"
        } else {
            "more than one frame"
        },
        target.display()
    );
    if !into_folder {
        check_file_target(target, &files)?;
    }

    let write_sidecars = !req.no_sidecars;
    let placement = if req.sidecar_folder || remembered.sidecars_in_folder {
        greycard_edit::Placement::Folder
    } else {
        greycard_edit::Placement::Beside
    };
    let preset = match &req.preset {
        Some(name) => Some(
            presets
                .and_then(|s| {
                    // The shipped presets, as the window's first run
                    // puts them there.
                    s.seed();
                    s.find(name)
                })
                .with_context(|| format!("no preset called {name}"))?
                .preset,
        ),
        None => None,
    };

    // The sheet as the window would open with it, and the preset it
    // still is as saved.
    let (sheet, chosen) =
        remembered.opening_sheet(req.export_preset.as_deref(), req.long_edge, req.on_exists)?;
    let sheet_settings = sheet.settings();
    // A profile file the sheet names that does not serve stops the run
    // before any frame is read, rather than fail each.
    sheet_settings.space.check()?;
    // Metadata None writes nothing, the author and copyright included:
    // the choice wins over the flags, and the run says so.
    let rights = if sheet_settings.metadata == export::Metadata::None {
        let flagged = export::Rights::new(
            req.author.as_deref().unwrap_or_default(),
            req.copyright.as_deref().unwrap_or_default(),
        );
        if !flagged.is_empty() {
            tracing::warn!(
                "--author and --copyright are not written: the export's metadata is None"
            );
        }
        export::Rights::default()
    } else {
        req.rights(remembered)
    };
    let sheet_settings = export::Settings {
        rights,
        ..sheet_settings
    };
    let preset_name = chosen
        .filter(|n| !sheet::reserved(n))
        .and_then(|n| sheet::find(&remembered.export_presets, &n))
        .filter(|p| p.sheet.same(&sheet))
        .map(|p| p.name.clone());

    // The set: the frame opened and the `--also` rows, in file order;
    // with `--all`, every row the folder's listing has.
    let mut rows: Vec<usize> = if req.all || several {
        (0..files.len()).collect()
    } else {
        std::iter::once(first)
            .chain(if into_folder {
                req.also.clone()
            } else {
                Vec::new()
            })
            .collect()
    };
    rows.sort_unstable();
    rows.dedup();

    let mut frames = Vec::with_capacity(rows.len());
    let mut sidecars = Vec::with_capacity(rows.len());
    let mut unready = Vec::new();
    let mut no_version = Vec::new();
    let mut filtered = Vec::new();
    // The frames of the paths named that are files, not folders: with
    // `--all`, each is asked for by name, as without it. Taken through
    // the same listing as the set, so a sidecar named stands for its
    // frame, and compared as the disk has them, so `./shoot/b.dng`
    // and `shoot/b.dng` are one file.
    let mut named_alone = Vec::new();
    for path in req.paths.iter().filter(|p| !p.is_dir()) {
        for file in greycard_library::files::list_files(path, remembered.jpegs_apart)? {
            named_alone.push(canonical(&file));
        }
    }
    // The library, only to ask it whether a sidecar is still to follow its
    // moved frame; one there that will not open says nothing.
    let library = index
        .as_deref()
        .filter(|p| write_sidecars && p.is_file())
        .and_then(|p| {
            greycard_library::Library::open_read_only(p)
                .inspect_err(|e| tracing::warn!("the library not asked for moved edits: {e}"))
                .ok()
        });
    // Once a run: it reads the default preset's file.
    let fresh = remembered.fresh(presets);
    for &i in &rows {
        let source = files[i].clone();
        // Looked for first: the read takes a look that failed (the hidden
        // folder shut, say) for a frame with no sidecar.
        let looked = if write_sidecars {
            greycard_edit::Sidecar::look(&source).map(|found| found.is_some())
        } else {
            Ok(false)
        };
        // An edit still where the frame was moved from is the frame's: not
        // read as none, which would take a Lightroom develop beside it and
        // write a sidecar where that edit is to go.
        let left = match (&looked, &library) {
            (Ok(false), Some(library)) => library.owed_from(&source).unwrap_or_else(|e| {
                tracing::warn!("{}: {e}", source.display());
                None
            }),
            _ => None,
        };
        let (mut sidecar, unread) = match looked {
            Err(e) => (greycard_edit::Sidecar::default(), Some(e.to_string())),
            Ok(_) if let Some(from) = left => (
                greycard_edit::Sidecar::default(),
                Some(format!("it is still to follow from {}", from.display())),
            ),
            Ok(found) => {
                let held = greycard_library::held::from_disk(
                    &source,
                    write_sidecars.then_some(placement),
                    &fresh,
                    greycard_edit_io::on_disk::frame_shape,
                    greycard_edit_io::on_disk::Lift::Read,
                );
                (held.sidecar, unread_of(found, held.trouble))
            }
        };
        // `--filter` first, on the file's meta, which its versions
        // share: a frame it leaves out is not asked about its version.
        // A file named on its own is left out too, as the filter bar
        // would hide it; only the count says so, since most of a
        // shoot is usually left out.
        // A sidecar that would not read has the meta of none, which is
        // not the frame's: under a filter it would fail `flag:pick` and
        // pass `flag!=reject` for the wrong reason, so it stops the run
        // whichever way the filter would go, as for `--version-name`.
        if filter.is_some() {
            anyhow::ensure!(
                unread.is_none(),
                "{}: its sidecar can't be read, so it can't be filtered",
                source.display()
            );
        }
        if let Some(filter) = &filter
            && !passes(filter, &source, &sidecar.meta)
        {
            tracing::info!(
                "{}: left out by the filter",
                greycard_edit_io::on_disk::file_name(&source)
            );
            filtered.push(source);
            continue;
        }
        // The version `--version-name` named, first by position when two
        // share the name; the file's own line without it. Found before
        // the preset goes on, so the preset lands on the line exported.
        let frame_version = match &req.version_name {
            None => None,
            Some(name) => {
                let matching: Vec<_> = sidecar
                    .versions
                    .iter()
                    .filter(|v| v.name == *name)
                    .collect();
                if matching.is_empty() {
                    // A sidecar that would not read has no versions to
                    // look in, which is not a frame without the
                    // version: it stops the run, `--all` or not, rather
                    // than leave out a frame that may well have it.
                    anyhow::ensure!(
                        unread.is_none(),
                        "{}: its sidecar can't be read, so its version {name} can't be looked for",
                        source.display()
                    );
                    // A frame `--all` brought in from a folder is left
                    // out: the set is the frames that have the version.
                    // A file named on its own was asked for, and stops
                    // the run.
                    if req.all && !named_alone.contains(&canonical(&source)) {
                        eprintln!(
                            "{}: no version named {name}, left out",
                            greycard_edit_io::on_disk::file_name(&source)
                        );
                        no_version.push(source);
                        continue;
                    }
                    anyhow::bail!("{} has no version named {name}", source.display());
                }
                if matching.len() > 1 {
                    tracing::warn!(
                        "{} has {} versions named {name}; the first is exported",
                        source.display(),
                        matching.len()
                    );
                }
                Some(queue::Version {
                    id: matching[0].id.clone(),
                    name: matching[0].name.clone(),
                })
            }
        };
        // Its edit is not known, and what stands in for it is not the
        // picture: not exported, over the last good one least of all,
        // and the run fails for it while the rest go.
        if let Some(e) = unread {
            tracing::error!(
                "{}: not exported, sidecar unreadable: {e}",
                source.display()
            );
            unready.push((source, "sidecar unreadable"));
            continue;
        }
        let version = frame_version.as_ref().map(|v| v.id.as_str());
        if i == first
            && let Some(preset) = &preset
        {
            // Onto the line exported and written, as the window lays it.
            let placement = write_sidecars.then_some(placement);
            preset_at_start(&mut sidecar, version, &source, preset, placement);
        }
        greycard_edit_io::on_disk::migrate_from_file(
            &mut sidecar,
            &source,
            greycard_edit_io::on_disk::frame_shape,
        );
        let line = sidecar
            .line(version)
            .expect("the version was found in this sidecar above");
        // Its masks are where they were placed under another turn, and
        // nothing can measure the frame to turn them (§724): not the
        // picture, so not exported, and the run fails as it does for a
        // frame that will not decode.
        let Some(edit) = line.ready() else {
            tracing::error!(
                "{}: nothing can measure the frame, so it was not exported",
                source.display()
            );
            unready.push((
                source,
                "its masks cannot be placed until its raw is reachable",
            ));
            continue;
        };
        let mut edit = edit.clone();
        // The line's own wait for its ISO.
        let raw = !greycard_core::picture::is_picture_path(&source);
        // Which render the frame's edit asks for, on stderr so a run
        // with no log shows it.
        if raw {
            eprintln!(
                "{}: {}{}",
                greycard_edit_io::on_disk::file_name(&source),
                if edit.wants_own_render() {
                    "own render"
                } else {
                    "ordinary develop"
                },
                if edit.negative.converts() {
                    ", negative converted"
                } else {
                    ""
                }
            );
        }
        let seed = raw && greycard_edit_io::on_disk::line_never_developed(line);

        // The command line's temperature, exposure and curve, over the
        // edit of the frame opened (every frame's, with `--all` or
        // several named) and never onto its sidecar.
        if i == first || req.all || several {
            req.overrides.apply(&mut edit);
        }
        frames.push(queue::Frame {
            source,
            edit,
            // The version `--version-name` named, none without it.
            version: frame_version,
            turn: sidecar.turn,
            time_shift: sidecar.meta.time_shift,
            said: Box::new(req.said_of(&sidecar.meta)),
            // The position a geotagger put in the XMP, read by the
            // worker as the sidecars are, or not at all.
            read_position: write_sidecars,
            seed_blend: seed,
            ours: None,
            ours_beside: Vec::new(),
            out: PathBuf::new(),
            moved_from: None,
        });
        sidecars.push(sidecar);
    }
    // Every frame left out, by the filter or for want of the version:
    // nothing to export, and a script should see it, as when no file
    // is there at all. A misspelled name or term lands here.
    let left = filtered.len() + no_version.len();
    if frames.is_empty() && unready.is_empty() && left > 0 {
        let by_filter = req.filter.as_deref().filter(|_| !filtered.is_empty());
        let by_version = req
            .version_name
            .as_deref()
            .filter(|_| !no_version.is_empty());
        let what = match (by_filter, by_version) {
            (Some(f), Some(n)) => {
                format!("passes the filter '{f}' and has a version named {n}")
            }
            (Some(f), None) => format!("passes the filter '{f}'"),
            (None, Some(n)) => format!("has a version named {n}"),
            (None, None) => unreachable!("a frame was left out for one of the two"),
        };
        anyhow::bail!("none of the {} {what}", queue::frames(left));
    }

    let (folder, settings, preset_name) = if into_folder {
        let sources = queue::sources_of(&frames);
        // Each file named by the sheet's Name, as the window names it;
        // no window here, so a shot is read from each file.
        let shots = export_name::wants_shot(&sheet.name);
        let titles = export_name::wants_title(&sheet.name);
        let roots = export_name::wants_folder(&sheet.name)
            .then(|| library_roots(index.as_deref()))
            .transpose()?;
        // The disk asked once a folder, not a frame.
        let mut folders: HashMap<&Path, String> = HashMap::new();
        let named: Vec<_> = frames
            .iter()
            .zip(&sidecars)
            .map(|(f, sidecar)| export_name::Frame {
                source: f.source.clone(),
                shot: shots.then(|| export_name::read_shot(&f.source)),
                shift: f.time_shift,
                title: if titles {
                    sidecar.meta.title.clone()
                } else {
                    String::new()
                },
                folder: roots.as_ref().map_or_else(String::new, |roots| {
                    let dir = f
                        .source
                        .parent()
                        .filter(|d| !d.as_os_str().is_empty())
                        .unwrap_or(Path::new("."));
                    folders
                        .entry(dir)
                        .or_insert_with(|| {
                            export_name::folder_of(roots, &greycard_library::key_folder(dir))
                        })
                        .clone()
                }),
            })
            .collect();
        let (stems, problem) = export_name::stems(&sheet.name, &named);
        if let Some(problem) = problem {
            tracing::warn!("{problem}");
        }
        let versions: Vec<_> = frames
            .iter()
            .map(|f| f.version.as_ref().map(|v| v.id.clone()))
            .collect();
        for (frame, (out, moved_from)) in frames.iter_mut().zip(queue::named_as(
            &sources,
            &stems,
            Some(target),
            None,
            &sheet_settings,
            sheet.on_exists(),
            &|i| {
                Some(queue::Known {
                    sidecar: std::borrow::Cow::Borrowed(&sidecars[i]),
                    version: versions[i].clone(),
                    read: write_sidecars,
                })
            },
        )) {
            frame.out = out;
            frame.moved_from = moved_from;
        }
        (Some(target.to_path_buf()), sheet_settings, preset_name)
    } else {
        // One frame to the path given, in the format its extension
        // names; a format the path changed is not the preset's file.
        let settings = batch_settings(target, sheet_settings.clone());
        let preset_name = preset_name.filter(|_| settings == sheet_settings);
        if let Some(frame) = frames.first_mut() {
            frame.out = target.to_path_buf();
        }
        (None, settings, preset_name)
    };
    let on_exists = sheet.on_exists();
    for (frame, sidecar) in frames.iter_mut().zip(&sidecars) {
        (frame.ours, frame.ours_beside) = queue::claims(
            sidecar,
            frame.version.as_ref().map(|v| v.id.as_str()),
            &frame.out,
            frame.moved_from.as_deref(),
            on_exists,
        );
    }
    Ok(Plan {
        frames,
        folder,
        settings,
        on_exists,
        preset: preset_name,
        placement: write_sidecars.then_some(placement),
        xmp: req.xmp_sidecars || remembered.xmp_sidecars,
        index,
        unready,
        no_version,
        filtered,
        fresh,
    })
}

/// The library's roots, which an export's `{folder}` is read under: none
/// with no library. A roots file that is there and will not read stops
/// the run, which would otherwise make another tree than the window's.
fn library_roots(index: Option<&Path>) -> Result<greycard_library::Roots> {
    let Some(index) = index else {
        return Ok(greycard_library::Roots::default());
    };
    let path = greycard_library::Roots::path_beside(index);
    greycard_library::Roots::look(&path)
        .with_context(|| format!("the library's roots, for {{folder}}: {}", path.display()))?
        .with_context(|| {
            format!(
                "{}: not a roots file, and {{folder}} needs it",
                path.display()
            )
        })
}

/// Why a frame's sidecar was not read, none when it was or there is
/// none: `found` is whether a look just before the read found one, which
/// a read that then finds none has not read.
fn unread_of(found: bool, trouble: Option<greycard_edit_io::on_disk::Trouble>) -> Option<String> {
    use greycard_edit_io::on_disk::Trouble;
    match trouble {
        Some(Trouble::Unreadable(e)) => Some(e),
        Some(Trouble::Missing) if found => Some("found, then out of reach".into()),
        Some(Trouble::Missing) | None => None,
    }
}

/// `--filter`'s text as the filter bar reads it, every term one a
/// frame's sidecar answers: one only the index can (`camera:`, `iso`,
/// `date`, ...) is refused by name rather than passing every frame or
/// none, since an export filters on no index.
fn sidecar_filter(text: &str) -> Result<greycard_library::Filter> {
    let filter = greycard_library::Filter::parse(text)?;
    for (term, token) in filter
        .terms
        .iter()
        .zip(greycard_library::filter::tokens(text))
    {
        // `missing` is about the index's rows, and a frame an export
        // lists is there: `on_meta` answers it, but it means nothing.
        let missing = matches!(term, greycard_library::filter::Term::Missing(_));
        anyhow::ensure!(
            term.is_meta() && !missing,
            "--filter: {token} needs the library's index, which an export does not read; an export filters on rating, flag, label, name, keyword, kind, and plain words"
        );
    }
    Ok(filter)
}

/// Whether the frame at `path`, with the sidecar meta `meta`, passes
/// every term of `filter` (each one `sidecar_filter` let through).
fn passes(
    filter: &greycard_library::Filter,
    path: &Path,
    meta: &greycard_edit::meta::Meta,
) -> bool {
    filter
        .terms
        .iter()
        .all(|t| t.on_meta(path, meta) == Some(true))
}

/// The context a run's device stages run on, made by the
/// caller on a device of its own; or why there is none, in the
/// caller's words (`--cpu`, or [`greycard_gpu::Declined`]'s), for the
/// run's first line.
pub type Lent = std::result::Result<greycard_gpu::Context, String>;

/// The run's first line: where it develops.
pub fn lent_line(lent: &Lent) -> String {
    match lent {
        Ok(ctx) => format!("export: on {}", ctx.name()),
        Err(why) => format!("export: on the CPU ({why})"),
    }
}

/// The frames of [`Plan::unready`] as a tally names those that failed.
fn failed_of(unready: Vec<(PathBuf, &str)>) -> Vec<(String, String)> {
    unready
        .into_iter()
        .map(|(source, why)| (source.display().to_string(), why.to_string()))
        .collect()
}

/// Write `plan` on a worker of its own and wait for the set: each
/// frame's export noted in its sidecar's history as it lands, as the
/// window notes it. The worker's ops run on `lent` where it is a
/// context.
///
/// A worker still in a job once asked to stop is left in it, so the
/// caller ends the process by `greycard_ai::runtime::end`.
pub fn run(plan: Plan, lent: Lent) -> Finished {
    if plan.frames.is_empty() {
        // Every frame was left out before the run.
        let line = match plan.unready.first() {
            Some((source, why)) if plan.folder.is_none() => format!(
                "export failed: {}: {why}",
                greycard_edit_io::on_disk::file_name(source)
            ),
            _ => format!("export: {} not exported", queue::frames(plan.unready.len())),
        };
        tracing::info!("{line}");
        return Finished {
            tally: queue::Tally {
                failed: failed_of(plan.unready),
                ..Default::default()
            },
            left_out: 0,
            no_version: plan.no_version.len(),
            line,
        };
    }
    if let Some(dir) = &plan.folder
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        let line = format!("export: {}: {e}", dir.display());
        tracing::info!("{line}");
        return Finished {
            tally: queue::Tally {
                failed: vec![(dir.display().to_string(), e.to_string())],
                ..Default::default()
            },
            left_out: 0,
            no_version: plan.no_version.len(),
            line,
        };
    }
    run_on(plan, lent)
}

/// [`run`], its folder there.
fn run_on(plan: Plan, lent: Lent) -> Finished {
    let Plan {
        frames,
        folder,
        settings,
        on_exists,
        preset,
        placement,
        xmp,
        index,
        unready,
        no_version,
        filtered,
        fresh,
    } = plan;
    tracing::info!("{}", lent_line(&lent));
    // The version every frame of the set goes out under, for the last
    // line's count of those left out without it.
    let version = frames
        .first()
        .and_then(|f| f.version.as_ref())
        .map(|v| v.name.clone());
    let total = frames.len();
    let single = folder.is_none().then(|| frames[0].out.clone());
    let set = Arc::new(queue::Set::new(total, folder, settings, on_exists).with_preset(preset));
    tracing::info!(
        "exporting {} with no window: {}",
        match &single {
            Some(path) => format!("to {}", path.display()),
            None => format!(
                "{} to {}",
                queue::frames(total),
                set.folder.as_deref().unwrap_or(Path::new("")).display()
            ),
        },
        set.settings.describe()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = Worker::headless(move |outcome| {
        let _ = tx.send(outcome);
    });
    // The context watches its own device: a loss marks it lost, and
    // the worker's ops go to the CPU from the next frame. A frame whose
    // op met the loss as an error goes on on the CPU; one whose wait
    // panicked on it fails, and the run says so with exit code 1.
    if let Ok(ctx) = lent {
        worker.set_context(ctx);
    }
    #[cfg(test)]
    if let Some(store) = MODELS_BY_TEST.with(|m| m.borrow().clone()) {
        worker.models_by_test(store);
    }
    worker.send(Job::ExportSet {
        set: set.clone(),
        frames,
    });
    let mut written = Vec::new();
    // The file last passed over: the one asked for, or the frame's own
    // beside it.
    let mut skipped = None;
    let mut left_out = 0;
    // Of those, the frames without something other than a People mask
    // written empty, which the line words apart.
    let mut missing_other = 0;
    let mut tally = None;
    // The index and the roots kept beside it, when both are there and
    // an archive is among the roots: an export's record on a sidecar
    // is a save, and its archive copy is owed a write. The library is
    // opened only as it is (`open_current`): a run never brings it up.
    let archive_roots = index.filter(|p| p.is_file()).and_then(|index| {
        let roots =
            greycard_library::Roots::load(&greycard_library::Roots::path_beside(&index)).ok()?;
        (!roots.archives().is_empty()).then_some((index, roots))
    });
    loop {
        let outcome = match rx.recv_timeout(std::time::Duration::from_secs(1)) {
            Ok(outcome) => outcome,
            // A frame takes as long as it takes; only a worker that is
            // gone ends the wait.
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if worker.running() => continue,
            Err(_) => break,
        };
        match outcome {
            Outcome::SetFrameStarted { index, name, .. } => {
                tracing::info!("{}", queue::progress_line(index, total, &name));
            }
            Outcome::SetFrameDone {
                index,
                source,
                edit,
                version,
                done,
                ..
            } => {
                let at = format!("{} of {total}", index + 1);
                match done {
                    queue::Done::Exported {
                        path,
                        seconds,
                        note,
                        left_out: missing,
                        proof,
                    } => {
                        tracing::info!("exported {at}: {} in {seconds:.2} s", path.display());
                        if let Some(note) = note {
                            tracing::warn!("exported {}: {note}", path.display());
                        }
                        // On the terminal: the file is out, and not
                        // as its edit asked.
                        for item in &missing {
                            tracing::warn!("{}: {item}", source.display());
                        }
                        if !missing.is_empty() {
                            left_out += 1;
                        }
                        let (asks, nobody) = parts_left_out(&missing);
                        if missing.len() > asks + nobody {
                            missing_other += 1;
                        }
                        if let Some(placement) = placement {
                            let exported = proof.record(&path, set.preset.clone(), now());
                            if greycard_library::export_record::record_export_on_disk(
                                &source,
                                &edit,
                                version.as_deref(),
                                exported,
                                placement,
                                xmp,
                                greycard_edit_io::on_disk::frame_shape,
                                std::slice::from_ref(&fresh),
                            ) && let Some((index, roots)) = archive_roots.as_ref()
                            {
                                // The copy on the archive is not
                                // written here: noted as waiting, for
                                // the next window's catch-up (§233).
                                greycard_library::sync_note::note_disk_save(index, roots, &source);
                            }
                        }
                        written.push(path);
                    }
                    queue::Done::Skipped { path } => {
                        tracing::warn!("skipped {at}: {} is there already", path.display());
                        skipped = Some(path);
                    }
                    queue::Done::Failed { message } => {
                        tracing::error!("export {at} failed: {}: {message}", source.display());
                    }
                    queue::Done::Canceled => {}
                }
            }
            Outcome::SetDone { tally: t, .. } => {
                tally = Some(t);
                break;
            }
            // A develop's own words (a fill at work, a model fetched)
            // are the window's; nothing else is asked of this worker.
            _ => {}
        }
    }
    if !worker.stop() {
        // Its thread may be in the GPU's driver, which the C library's
        // exit would take down under it.
        tracing::debug!("export: the worker is left in its job, for the end to cut off");
    }
    let seconds = set.started.elapsed().as_secs_f64();
    let Some(tally) = tally else {
        let line = "export: the worker stopped before the set was done".to_string();
        tracing::info!("{line}");
        return Finished {
            tally: queue::Tally {
                canceled: total,
                failed: failed_of(unready),
                ..Default::default()
            },
            left_out,
            no_version: no_version.len(),
            line,
        };
    };
    // The frames left out before the run failed as much as any.
    let mut tally = tally;
    tally.failed.extend(failed_of(unready));
    let mut line = match (&single, written.as_slice()) {
        // One frame: the file it went to, as the window's status said.
        (Some(_), [path]) => format!("exported {} in {seconds:.2} s", path.display()),
        (Some(path), _) if tally.skipped > 0 => {
            let there = skipped.as_ref().unwrap_or(path);
            format!("{} is there already: nothing exported", there.display())
        }
        (Some(path), _) => match tally.failed.first() {
            Some((_, why)) => format!("export to {} failed: {why}", path.display()),
            None => format!("export to {} did not happen", path.display()),
        },
        (None, _) => queue::finished_line(&tally, total, &set.place(), seconds),
    };
    match (missing_other, &single) {
        (0, _) => {}
        (_, Some(_)) => line.push_str(&format!(", without {MISSING} (see above)")),
        (n, None) => line.push_str(&format!(", {n} without {MISSING} (see above)")),
    }
    if !filtered.is_empty() {
        line.push_str(&format!(
            ", {} left out by the filter",
            queue::frames(filtered.len())
        ));
    }
    if let (false, Some(name)) = (no_version.is_empty(), &version) {
        line.push_str(&format!(
            ", {} left out with no version named {name}",
            queue::frames(no_version.len())
        ));
    }
    // A set's line has its Parts written empty already
    // (`queue::finished_line`); a frame's says them here.
    if single.is_some() {
        line.push_str(&parts_words(false, tally.parts));
    }
    // Into the log at info whichever way it went: `export` says it on
    // stderr itself, and a warning here would say it there twice. The
    // frames that failed or went without something were warned above.
    tracing::info!("{line}");
    Finished {
        tally,
        left_out,
        no_version: no_version.len(),
        line,
    }
}

#[cfg(test)]
thread_local! {
    /// The store a test's run on this thread gives its worker, in place
    /// of the user's.
    static MODELS_BY_TEST: std::cell::RefCell<Option<greycard_ai::Store>> =
        const { std::cell::RefCell::new(None) };
}

/// One frame's file: refused, before anything is read or written, when
/// its extension names no format an export writes (a second raw named
/// last, which would be written over in another format) or when it is
/// one of the frames.
fn check_file_target(target: &Path, files: &[PathBuf]) -> Result<()> {
    anyhow::ensure!(
        export::Format::from_path(target).is_some(),
        "{} names no format an export writes: end it in .jpg, .png, .tif, .webp, or .jxl, or give a folder (one that is there, or a path ending in a separator)",
        target.display()
    );
    let same = |f: &PathBuf| match (f.canonicalize(), target.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => f == target,
    };
    anyhow::ensure!(
        !files.iter().any(same),
        "{} is one of the frames: give the file the export writes last",
        target.display()
    );
    Ok(())
}

/// `path` as the disk has it, for telling whether two paths are one
/// file however each was spelled; as given when it cannot be read.
fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// `--all` names a folder's every frame: an error, not a quiet export
/// of one, when no folder is given or the one path named is one file;
/// and an error with `--preset`, which would write a step into the
/// history of the frame opened alone, as it would with several frames
/// named. An export to one file is refused once the target is known.
fn check_all(req: &Request) -> Result<()> {
    let several = req.paths.len() > 1;
    if req.all {
        let [path] = req.paths.as_slice() else {
            anyhow::ensure!(several, "--all exports a folder: give its path");
            return check_preset(req, "--all");
        };
        // A path that is not there is the listing's to refuse.
        if path.exists() && !path.is_dir() {
            anyhow::bail!(
                "--all exports every frame of a folder, and {} is one file: open the folder, not a file, to export a set",
                path.display()
            );
        }
        return check_preset(req, "--all");
    }
    if several {
        anyhow::ensure!(
            req.also.is_empty(),
            "--also names rows of one folder's frames, and {} paths are named",
            req.paths.len()
        );
        return check_preset(req, "more than one frame");
    }
    Ok(())
}

/// `--preset` refused for a set of `what`, with the batch apply named.
fn check_preset(req: &Request, what: &str) -> Result<()> {
    anyhow::ensure!(
        req.preset.is_none(),
        "--preset with {what} would write a step into one frame's history; `greycard presets --apply NAME <files>` lays it over every file, then export with --all"
    );
    Ok(())
}

/// The frames of several `paths`, in the order named and each once: a
/// file is itself, a folder its every frame with `all` and refused
/// without.
fn named(paths: &[PathBuf], all: bool, apart: bool) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = Vec::new();
    for path in paths {
        anyhow::ensure!(
            all || !path.is_dir(),
            "{} is a folder: name its frames, or add --all for every frame in it",
            path.display()
        );
        for f in greycard_library::files::list_files(path, apart)? {
            if !files.contains(&f) {
                files.push(f);
            }
        }
    }
    anyhow::ensure!(!files.is_empty(), "no RAW files at the paths named");
    Ok(files)
}

/// Whether the target names a folder for the set rather than a file
/// for one frame: a folder that is there, or a path that ends in a
/// separator, which asks for one. For a set (`--also`, `--all`, or
/// several frames named), a path that is not there and names no
/// picture format is a folder too: a set has no one file to go to.
pub fn export_folder(path: &Path, set: bool) -> bool {
    path.is_dir()
        || path
            .as_os_str()
            .to_string_lossy()
            .ends_with(std::path::is_separator)
        || (set && !path.exists() && export::Format::from_path(path).is_none())
}

/// `--also` names a set: an error, not a quiet export of one frame,
/// when the export is to one file or a row is not in the folder (rows
/// from 0, as the browser has them).
fn check_also(req: &Request, into_folder: bool, files: usize) -> Result<()> {
    if req.also.is_empty() {
        return Ok(());
    }
    if !into_folder {
        anyhow::bail!(
            "--also names a set, and {} is one frame's file: give a folder (one that is there, or a path ending in a separator)",
            req.target.display()
        );
    }
    if let Some(row) = req.also.iter().find(|r| **r >= files) {
        anyhow::bail!(
            "--also {row}: there {} {files} frame{} to export (rows from 0); open the folder, not a file, to export a set",
            if files == 1 { "is" } else { "are" },
            if files == 1 { "" } else { "s" }
        );
    }
    Ok(())
}

/// `--develop-temperature`, `--exposure`, and `--agx`: what the command
/// line lays over the frame opened's edit for this run, never onto
/// its sidecar, so a run that exports or takes a picture of the frame
/// at another exposure leaves the frame's edit and its history as it
/// found them, and an export record names only a look the frame really
/// had. The window never records the overridden edit as a state of its
/// own: while the panel shows it unmoved, a save, an undo, a click in
/// the history, a snapshot or a preset records nothing of the panel's
/// (`panel::edit::panel_state`). Once the user moves anything, what the
/// panel then holds is recorded like any edit, with whatever of the
/// override's values it still carries.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Overrides {
    pub temperature: Option<f32>,
    pub exposure: Option<f32>,
    pub display_curve: Option<DisplayCurve>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `edit` with these laid over it.
    pub fn apply(&self, edit: &mut Edit) {
        if let Some(t) = self.temperature {
            edit.white_balance = WhiteBalance::Custom {
                temperature: t as f64,
                tint: 0.0,
            };
        }
        if let Some(ev) = self.exposure {
            edit.light.exposure = ev;
        }
        if let Some(curve) = self.display_curve {
            edit.display_curve = curve;
        }
    }
}

/// Where `last` is among `files`, by the file system's own account of
/// the path; the first file when it is none of them.
fn position_of(files: &[PathBuf], last: Option<&Path>) -> usize {
    let Some(want) = last.and_then(|l| l.canonicalize().ok()) else {
        return 0;
    };
    files
        .iter()
        .position(|f| f.canonicalize().is_ok_and(|f| f == want))
        .unwrap_or(0)
}

/// A batch export's settings: the sheet's, as remembered or as the
/// preset named on the command line fills it, in the format the
/// path's extension names, or the sheet's when it names none or the
/// sheet's shares it (an 8-bit TIFF to a `.tif`).
pub fn batch_settings(path: &Path, sheet: export::Settings) -> export::Settings {
    export::Settings {
        format: sheet.format.over_path(path),
        ..sheet
    }
}

/// Now, in seconds since the epoch, for an export's record.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::Sheet;
    use crate::testing::remove_dir_retry;
    use crate::worker::Developed;
    use greycard_core::raw::{Orientation, RawFrame};
    use greycard_edit::{Preset, Sidecar};
    use std::sync::mpsc;
    use std::time::Duration;

    /// The context the command line lends a run on this machine, a
    /// software adapter taken under `GREYCARD_REQUIRE_GPU`, whose
    /// machines run the GPU tests on lavapipe.
    fn lent() -> Lent {
        let required = std::env::var_os("GREYCARD_REQUIRE_GPU").is_some_and(|v| !v.is_empty());
        let asked = greycard_gpu::asked_by_hand(|n| std::env::var_os(n));
        greycard_gpu::Context::for_export(asked || required).map_err(|d| d.to_string())
    }

    /// A folder of the test's own under the workspace's target, gone
    /// when the test is, however it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/test-scratch")
                .join(format!("headless-{name}-{}", std::process::id()));
            remove_dir_retry(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// The scratch's `name` as a folder to export into, its path
        /// ending in a separator.
        fn folder(&self, name: &str) -> PathBuf {
            let mut folder = self.0.join(name).into_os_string();
            folder.push(std::path::MAIN_SEPARATOR_STR);
            PathBuf::from(folder)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            remove_dir_retry(&self.0);
        }
    }

    /// An export of `paths` to `target`, nothing else asked.
    fn to(paths: &[&Path], target: &Path) -> Request {
        Request {
            paths: paths.iter().map(|p| p.to_path_buf()).collect(),
            target: target.to_path_buf(),
            ..Request::default()
        }
    }

    /// `plan`'s refusal of `req`, as said.
    fn refused(req: &Request, remembered: &Shared) -> String {
        plan(req, remembered, None, None)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    }

    /// Files with a raw's name and nothing in them: enough for a plan,
    /// which lists them and reads their sidecars but decodes nothing.
    fn names(dir: &Path, n: usize) -> Vec<PathBuf> {
        (0..n)
            .map(|i| {
                let p = dir.join(format!("IMG_{i:04}.CR3"));
                std::fs::write(&p, b"").unwrap();
                p
            })
            .collect()
    }

    /// A linear DNG of our own writing, a textured scene of `width` by
    /// `height`: a raw the engine opens, which no sample raw in the
    /// repository may stand in for.
    fn dng(path: &Path, width: usize, height: usize) {
        use greycard_core::raw::{
            Calibration, CfaPattern, LevelPattern, Levels, Samples, SensorLayout,
        };
        let m = greycard_core::color::WORKING_SPACE
            .from_xyz_matrix()
            .expect("the working space has a matrix");
        let frame = RawFrame {
            make: "Test".into(),
            model: "Cam".into(),
            other_names: Vec::new(),
            width,
            height,
            channels: 1,
            layout: SensorLayout::Cfa(CfaPattern::rggb()),
            samples: Samples::U16(Vec::new()),
            levels: Levels {
                black: LevelPattern::uniform(0.0, 1),
                white: LevelPattern::uniform(65535.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some([2.0, 1.0, 1.6]),
            calibrations: vec![Calibration {
                illuminant: 21,
                color_matrix: m.rows.iter().flatten().map(|v| *v as f32).collect(),
                forward_matrix: None,
            }],
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        };
        let mut data = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let (fx, fy) = (x as f32, y as f32);
                let v = 0.5
                    + 0.2 * (fx * 0.13).sin() * (fy * 0.09).cos()
                    + 0.1 * ((fx + fy) * 0.031).sin();
                // A ramp across for the curve's whole range, the
                // channels apart for some color.
                let ramp = 0.02 + 0.9 * fx / width as f32;
                data.extend_from_slice(&[ramp * v * 0.5, ramp * v, ramp * v * 0.6]);
            }
        }
        let image = greycard_core::CameraImage::from_data(width, height, data).unwrap();
        let mut file = std::fs::File::create(path).unwrap();
        greycard_core::dng::write_linear_dng(
            &mut file,
            &frame,
            &image,
            [2.0, 1.0, 1.6],
            &Default::default(),
        )
        .unwrap();
    }

    /// What the window does for an export of the frame it has open,
    /// job for job: the device lent to the worker, the
    /// frame opened under `edit` and developed on it, the blend the
    /// open seeds taken into the edit, then the open frame written
    /// under that edit.
    fn window_export(frame: &queue::Frame, settings: export::Settings) -> Option<PathBuf> {
        let (tx, rx) = mpsc::channel();
        let worker = Worker::new(move |o| {
            let _ = tx.send(o);
        });
        // The device the command line takes on this machine, lent as
        // the window lends its own.
        let lent = lent();
        println!("the window's: {}", lent_line(&lent));
        if let Ok(ctx) = &lent {
            worker.set_gpu(ctx.device(), ctx.queue());
        }
        worker.send(Job::Open {
            path: frame.source.clone(),
            version: frame.version.as_ref().map(|v| v.id.as_str().into()),
            edit: frame.edit.clone(),
            generation: 1,
            seed_blend: frame.seed_blend,
            turn: frame.turn,
            stance_known: false,
            learned: Vec::new(),
        });
        let mut edit = frame.edit.clone();
        let wait = Duration::from_secs(300);
        loop {
            match rx.recv_timeout(wait).expect("the develop lands") {
                Outcome::Opened { blend: Some(b), .. } => edit.noise.learned_strength = b,
                Outcome::Developed { image, .. } => {
                    println!(
                        "the window's develop: {}",
                        match image {
                            Developed::Texture(_) | Developed::Reduced { .. } => "on the GPU",
                            Developed::Halves(_) => "on the CPU",
                        }
                    );
                    break;
                }
                Outcome::Failed { message, .. } => panic!("the develop failed: {message}"),
                _ => {}
            }
        }
        // The edit carries the blend the open seeded: it is not seeded twice.
        let set = Arc::new(queue::Set::new(
            1,
            None,
            settings,
            export::OnExists::Overwrite,
        ));
        worker.send(Job::ExportSet {
            set,
            frames: vec![queue::Frame {
                edit,
                seed_blend: false,
                ..frame.clone()
            }],
        });
        let written = loop {
            if let Outcome::SetFrameDone { done, .. } =
                rx.recv_timeout(wait).expect("the export lands")
            {
                match done {
                    queue::Done::Exported { path, .. } => break Some(path),
                    queue::Done::Failed { message } => panic!("the export failed: {message}"),
                    _ => break None,
                }
            }
        };
        worker.stop();
        written
    }

    /// Whether every byte where `a` and `b` differ lies in a date and
    /// time `a` writes, EXIF's `2026:10:03 18:00:00`, XMP's
    /// `2026-10-03T18:00:00` or the embedded profile's header's six
    /// numbers after its `RGB XYZ `: the moment each file was written.
    fn differ_only_in_dates(a: &[u8], b: &[u8]) -> bool {
        const ICC: &[u8] = b"RGB XYZ ";
        let in_profile_date = |i: usize| {
            (i.saturating_sub(ICC.len() + 11)..i.saturating_sub(ICC.len() - 1))
                .any(|s| a.get(s..s + ICC.len()) == Some(ICC) && i < s + ICC.len() + 12)
        };
        let date = |s: &[u8]| {
            s.len() == 19
                && s.iter().enumerate().all(|(i, &c)| match i {
                    4 | 7 => c == b':' || c == b'-',
                    10 => c == b' ' || c == b'T',
                    13 | 16 => c == b':',
                    _ => c.is_ascii_digit(),
                })
        };
        a.len() == b.len()
            && (0..a.len()).filter(|&i| a[i] != b[i]).all(|i| {
                (i.saturating_sub(18)..=i).any(|s| s + 19 <= a.len() && date(&a[s..s + 19]))
                    || in_profile_date(i)
            })
    }

    /// The comparison lets the moment of writing differ and nothing
    /// else.
    #[test]
    fn only_the_moment_of_writing_may_differ() {
        let a =
            b"x 2026:10:04 01:20:26 y RGB XYZ \x07\xea\x00\x0a\x00\x04\x00\x01\x00\x14\x00\x1a z";
        let mut b = a.to_vec();
        b[20] = b'7';
        b[24 + 8 + 11] = 0x1b;
        assert!(differ_only_in_dates(a, &b));
        b[0] = b'w';
        assert!(!differ_only_in_dates(a, &b));
        let mut c = a.to_vec();
        c[a.len() - 1] = b'q';
        assert!(!differ_only_in_dates(a, &c));
    }

    /// The point of the run with no window: the file it writes is the
    /// one the window wrote, pixel for pixel and byte for byte but for
    /// the moment it was written, under a sidecar's edit with the
    /// command line's display curve, exposure and temperature laid on
    /// it and a size from the command line. The window's half is the
    /// jobs it sent its worker, on a device of its own as the window's
    /// was, so its develop runs the GPU's sharpen where there is one.
    #[test]
    fn an_export_with_no_window_writes_the_window_s_pixels() {
        let scratch = Scratch::new("parity");
        let source = scratch.0.join("frame.dng");
        dng(&source, 480, 320);
        let mut sidecar = Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 0.4;
            sidecar.record(e);
        }
        {
            let mut e = sidecar.current().clone();
            e.light.tone.contrast = 1.2;
            sidecar.record(e);
        }
        {
            let mut e = sidecar.current().clone();
            e.light.tone.highlights = -0.5;
            sidecar.record(e);
        }
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("headless.jpg");
        let req = Request {
            overrides: Overrides {
                temperature: Some(4800.0),
                exposure: Some(0.7),
                display_curve: Some(DisplayCurve::Agx),
            },
            long_edge: Some(300),
            ..to(&[&source], &out)
        };
        let remembered = Shared::default();
        let plan = plan(&req, &remembered, None, None).unwrap();

        // The window's edit: the sidecar's, the overrides over it; its
        // sheet: the remembered one with the flags over it, in the
        // path's format.
        let mut edit = Sidecar::load_as_file(&source)
            .unwrap()
            .unwrap()
            .line
            .current()
            .clone();
        req.overrides.apply(&mut edit);
        assert_eq!(plan.frames.len(), 1);
        assert_eq!(plan.frames[0].edit, edit);
        assert_eq!(edit.display_curve, DisplayCurve::Agx);
        assert_eq!(edit.light.exposure, 0.7);
        let (sheet, _) = remembered.opening_sheet(None, Some(300), None).unwrap();
        let settings = batch_settings(&out, sheet.settings());
        assert_eq!(plan.settings, settings);

        let window = queue::Frame {
            out: scratch.0.join("window.jpg"),
            ..plan.frames[0].clone()
        };
        let windowed = window_export(&window, settings).expect("the window wrote it");
        let finished = run(plan, lent());
        assert!(finished.succeeded(), "{}", finished.line);

        let (a, b) = (
            std::fs::read(&windowed).unwrap(),
            std::fs::read(&out).unwrap(),
        );
        let (pa, pb) = (
            image::load_from_memory(&a).unwrap().to_rgb8(),
            image::load_from_memory(&b).unwrap().to_rgb8(),
        );
        assert_eq!(pa.dimensions(), (300, 200));
        assert_eq!(pa.dimensions(), pb.dimensions());
        let differing = pa.pixels().zip(pb.pixels()).filter(|(x, y)| x != y).count();
        assert_eq!(differing, 0, "pixels differ");
        assert!(
            differ_only_in_dates(&a, &b),
            "bytes differ outside the dates"
        );
        // The overrides' edit is no state of the frame's history, so
        // the export is not noted in it, as the window did not note it.
        let kept = Sidecar::load_as_file(&source).unwrap().unwrap();
        assert!(kept.current_exports.is_empty());
    }

    /// `.jxl` names the JPEG XL export, and the file opens as a picture.
    #[test]
    fn a_jxl_path_writes_a_jpeg_xl() {
        let scratch = Scratch::new("jxl");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let out = scratch.0.join("out.JXL");
        let req = Request {
            no_sidecars: true,
            ..to(&[&source], &out)
        };
        let planned = plan(&req, &Shared::default(), None, None).unwrap();
        assert_eq!(planned.settings.format, export::Format::JpegXl);
        assert!(run(planned, lent()).succeeded());
        let back = greycard_core::picture::decode_picture_path(&out).unwrap();
        assert_eq!((back.image.width, back.image.height), (96, 64));
        assert_eq!(back.bits, 16);
    }

    /// `.webp` names the WebP export, as `.png` names the PNG; into a
    /// folder, a sheet set to WebP names its files `.webp`.
    #[test]
    fn a_webp_path_writes_a_webp() {
        let scratch = Scratch::new("webp");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let remembered = Shared::default();
        let out = scratch.0.join("out.WEBP");
        let req = Request {
            no_sidecars: true,
            ..to(&[&source], &out)
        };
        let planned = plan(&req, &remembered, None, None).unwrap();
        assert_eq!(planned.settings.format, export::Format::WebP);
        assert!(run(planned, lent()).succeeded());
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP");
        let sheet = export::Settings {
            format: export::Format::WebP,
            ..export::Settings::default()
        };
        let into = scratch.0.join("set");
        let settings = batch_settings(&into, sheet.clone());
        assert_eq!(settings.format, export::Format::WebP);
        assert_eq!(
            batch_settings(&scratch.0.join("a.png"), sheet).format,
            export::Format::Png
        );
    }

    /// A sheet remembered as the 8-bit TIFF writes a `.tif` named on
    /// the command line in 8 bits; one set to anything else writes the
    /// 16-bit TIFF there, as before.
    #[test]
    fn a_tif_path_under_an_8_bit_sheet_writes_8_bits() {
        let scratch = Scratch::new("tiff8");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        for (sheet, bits) in [(export::Format::Tiff8, 8), (export::Format::Jpeg, 16)] {
            let mut remembered = Shared::default();
            remembered.export.format = sheet.name().into();
            let out = scratch.0.join(format!("out-{bits}.tif"));
            let req = Request {
                no_sidecars: true,
                ..to(&[&source], &out)
            };
            let planned = plan(&req, &remembered, None, None).unwrap();
            assert!(run(planned, lent()).succeeded());
            let back = image::open(&out).unwrap();
            assert_eq!(back.color().bits_per_pixel(), 3 * bits, "{sheet:?}");
        }
    }

    /// A position a geotagger put in the frame's XMP reaches the
    /// export's EXIF; with sidecars off it is not read, and under
    /// Metadata None it stays behind with the rest.
    #[test]
    fn a_geotagged_sidecar_s_position_is_in_the_export() {
        let scratch = Scratch::new("geotagged");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        std::fs::write(
            greycard_edit_io::xmp::long_path(&source),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/"
   exif:GPSLatitude="60,23.478N" exif:GPSLongitude="5,19,19.56W"
   exif:GPSAltitude="1234/10" exif:GPSAltitudeRef="0"/>
 </rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let gps_of = |path: &Path| {
            greycard_core::picture::decode_picture_path(path)
                .unwrap()
                .metadata
                .exif
                .gps
        };
        // Degrees from EXIF's three rationals, each made a number first.
        let degrees = |dms: [f64; 3]| dms[0] + dms[1] / 60.0 + dms[2] / 3600.0;
        let remembered = Shared::default();
        let out = scratch.0.join("out.jpg");
        let planned = plan(&to(&[&source], &out), &remembered, None, None).unwrap();
        // The plan asks the worker to read it, and reads nothing itself.
        assert!(planned.frames[0].read_position);
        assert_eq!(planned.frames[0].said.position, None);
        assert!(run(planned, lent()).succeeded());
        let gps = gps_of(&out).expect("a GPS directory");
        assert_eq!(gps.gps_latitude_ref.as_deref(), Some("N"));
        assert_eq!(gps.gps_longitude_ref.as_deref(), Some("W"));
        let [lat, lon] = [gps.gps_latitude, gps.gps_longitude]
            .map(|c| degrees(c.unwrap().map(|r| f64::from(r.n) / f64::from(r.d))));
        assert!((lat - (60.0 + 23.478 / 60.0)).abs() < 1e-6, "{lat}");
        assert!(
            (lon - (5.0 + 19.0 / 60.0 + 19.56 / 3600.0)).abs() < 1e-6,
            "{lon}"
        );
        let alt = gps.gps_altitude.map(|r| f64::from(r.n) / f64::from(r.d));
        assert_eq!((alt, gps.gps_altitude_ref), (Some(123.4), Some(0)));

        let off = scratch.0.join("off.jpg");
        let req = Request {
            no_sidecars: true,
            ..to(&[&source], &off)
        };
        assert!(run(plan(&req, &remembered, None, None).unwrap(), lent()).succeeded());
        assert_eq!(gps_of(&off), None, "sidecars off");

        let mut none = remembered.clone();
        none.export.metadata = "None".into();
        let bare = scratch.0.join("bare.jpg");
        assert!(
            run(
                plan(&to(&[&source], &bare), &none, None, None).unwrap(),
                lent()
            )
            .succeeded()
        );
        assert_eq!(gps_of(&bare), None, "Metadata None");
        let bytes = std::fs::read(&bare).unwrap();
        assert!(!bytes.windows(4).any(|w| w == b"Exif"), "no EXIF at all");
    }

    /// `{title}` is each frame's own sidecar's: the plan pairs them by
    /// place. With sidecars off no frame has a title.
    #[test]
    fn a_title_in_the_name_is_the_frame_s_own_sidecar_s() {
        let scratch = Scratch::new("title");
        let sources = ["a.dng", "b.dng", "c.dng"].map(|f| scratch.0.join(f));
        for source in &sources {
            dng(source, 96, 64);
        }
        for (source, title) in [(&sources[0], "Dawn"), (&sources[2], "Dusk")] {
            let mut sidecar = Sidecar::default();
            sidecar.meta.title = title.into();
            sidecar
                .save_unchecked(source, greycard_edit::Placement::Beside)
                .unwrap();
        }
        let out = scratch.0.join("out");
        std::fs::create_dir(&out).unwrap();
        let mut remembered = Shared::default();
        remembered.export.name = "{title}".into();
        let mut req = to(&[&sources[0], &sources[1], &sources[2]], &out);
        let named = |req: &Request| -> Vec<PathBuf> {
            let planned = plan(req, &remembered, None, None).unwrap();
            planned.frames.into_iter().map(|f| f.out).collect()
        };
        let at = |names: [&str; 3]| names.map(|n| out.join(n));
        assert_eq!(named(&req), at(["Dawn.jpg", "b.jpg", "Dusk.jpg"]));
        req.no_sidecars = true;
        assert_eq!(named(&req), at(["a.jpg", "b.jpg", "c.jpg"]));
    }

    /// `{folder}` is read under the library's roots, by the folder's
    /// canonical path however the frame was named, and by the folder's
    /// own name with no library. A roots file that will not read stops
    /// the run.
    #[test]
    fn a_folder_in_the_name_is_the_frame_s_place_under_its_root() {
        let scratch = Scratch::new("folder");
        let shoot = scratch.0.join("photos/2026/Budapest");
        std::fs::create_dir_all(&shoot).unwrap();
        let deep = names(&shoot, 1).remove(0);
        let top = names(&scratch.0.join("photos"), 1).remove(0);
        let out = scratch.0.join("out");
        std::fs::create_dir(&out).unwrap();
        let index = scratch.0.join("library.sqlite");
        let file = greycard_library::Roots::path_beside(&index);
        let mut roots = greycard_library::Roots::default();
        roots.add(&scratch.0.join("photos")).unwrap();
        roots.save(&file).unwrap();

        let mut remembered = Shared::default();
        remembered.export.name = "{folder}/{name}".into();
        // The scratch's own path has a `..` in it, so neither frame is
        // named by the path the root is kept under.
        let req = to(&[&deep, &top], &out);
        let outs = |index: Option<PathBuf>| -> Vec<PathBuf> {
            let planned = plan(&req, &remembered, None, index).unwrap();
            planned.frames.into_iter().map(|f| f.out).collect()
        };
        let mut got = outs(Some(index.clone()));
        got.sort();
        assert_eq!(
            got,
            ["2026/Budapest/IMG_0000.jpg", "IMG_0000.jpg"].map(|n| out.join(n))
        );
        let mut got = outs(None);
        got.sort();
        assert_eq!(
            got,
            ["Budapest/IMG_0000.jpg", "photos/IMG_0000.jpg"].map(|n| out.join(n))
        );

        std::fs::write(&file, "not a roots file").unwrap();
        let said = plan(&req, &remembered, None, Some(index.clone()))
            .err()
            .expect("refused")
            .to_string();
        assert!(said.contains("{folder}"), "{said}");
        assert!(file.is_file(), "left where it is");
        remembered.export.name = "{name}".into();
        assert!(plan(&req, &remembered, None, Some(index)).is_ok());
    }

    /// Under the sidecar's own edit the export is noted in the
    /// frame's history, as the window notes it; with sidecars off
    /// nothing is read or written beside the frame.
    #[test]
    fn an_export_is_noted_in_the_frame_s_history_unless_sidecars_are_off() {
        let scratch = Scratch::new("history");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let mut sidecar = Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = -0.3;
            sidecar.record(e);
        }
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("out.png");
        let remembered = Shared::default();
        let planned = plan(&to(&[&source], &out), &remembered, None, None).unwrap();
        assert_eq!(planned.settings.format, export::Format::Png);
        assert_eq!(planned.frames[0].edit.light.exposure, -0.3);
        assert!(run(planned, lent()).succeeded());
        let kept = Sidecar::load_as_file(&source).unwrap().unwrap();
        assert_eq!(kept.current_exports.len(), 1);
        assert_eq!(
            kept.current_exports[0].file,
            out.to_string_lossy().into_owned()
        );

        let off = scratch.0.join("off.png");
        let req = Request {
            no_sidecars: true,
            ..to(&[&source], &off)
        };
        let planned = plan(&req, &remembered, None, None).unwrap();
        // The default edit, not the sidecar's.
        assert_eq!(planned.frames[0].edit, Edit::default());
        assert_eq!(planned.placement, None);
        assert!(run(planned, lent()).succeeded());
        assert!(off.is_file());
        assert_eq!(
            Sidecar::load_as_file(&source)
                .unwrap()
                .unwrap()
                .current_exports
                .len(),
            1
        );
    }

    /// With `--no-sidecars` nothing is recorded, so nothing is proved:
    /// each run under Overwrite if changed adds a copy, and no file there
    /// is written over, the runs' own included.
    #[test]
    fn overwrite_if_changed_with_no_sidecars_writes_over_nothing() {
        let scratch = Scratch::new("if-changed-unrecorded");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let out = scratch.0.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("frame.jpg"), b"someone's own").unwrap();
        let req = Request {
            on_exists: Some(export::OnExists::OverwriteIfChanged),
            no_sidecars: true,
            ..to(&[&source], &scratch.folder("out"))
        };
        let mut before = std::collections::BTreeMap::<PathBuf, Vec<u8>>::new();
        for runs in 0..3 {
            if runs > 0 {
                let planned = plan(&req, &Shared::default(), None, None).unwrap();
                assert_eq!(run(planned, lent()).tally.exported, 1);
            }
            let there: std::collections::BTreeMap<_, _> = std::fs::read_dir(&out)
                .unwrap()
                .map(|e| e.unwrap().path())
                .map(|p| (p.clone(), std::fs::read(p).unwrap()))
                .collect();
            assert_eq!(there.len(), runs + 1, "{:?}", there.keys());
            for (path, bytes) in &before {
                assert!(there.get(path) == Some(bytes), "{}", path.display());
            }
            before = there;
        }
        assert!(Sidecar::find(&source).is_none(), "nothing recorded");
    }

    /// Overwrite if changed with no window to ask, for a file target and
    /// for a folder: a file at the name that no record of the frame's
    /// wrote is left as it was and the export goes beside it. With that
    /// file still there, a run again passes the export over and names
    /// it; after an edit it writes over it in place; and in a folder
    /// renamed since it knows it still. Never a second copy.
    #[test]
    fn overwrite_if_changed_run_again_beside_a_file_with_no_record_adds_no_copy() {
        for into_folder in [false, true] {
            let scratch = Scratch::new("if-changed");
            let source = scratch.0.join("frame.dng");
            dng(&source, 96, 64);
            let export = |folder: &str| {
                let folder = scratch.folder(folder);
                let target = if into_folder {
                    folder
                } else {
                    folder.join("frame.jpg")
                };
                let req = Request {
                    on_exists: Some(export::OnExists::OverwriteIfChanged),
                    ..to(&[&source], &target)
                };
                run(plan(&req, &Shared::default(), None, None).unwrap(), lent())
            };
            let out = scratch.0.join("out");
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join("frame.jpg"), b"someone's own").unwrap();
            let files = |dir: &str| {
                let mut names: Vec<String> = std::fs::read_dir(scratch.0.join(dir))
                    .unwrap()
                    .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                names
            };
            let both = ["frame-1.jpg", "frame.jpg"];

            let first = export("out");
            assert_eq!(first.tally.exported, 1, "{}", first.line);
            assert_eq!(files("out"), both);
            let made = std::fs::read(out.join("frame-1.jpg")).unwrap();

            let again = export("out");
            assert_eq!(again.tally.skipped, 1, "{}", again.line);
            assert!(again.succeeded());
            assert_eq!(files("out"), both);
            if !into_folder {
                assert!(again.line.contains("frame-1.jpg"), "{}", again.line);
            }

            let mut sidecar = Sidecar::load_as_file(&source).unwrap().unwrap();
            let mut edit = sidecar.current().clone();
            edit.light.exposure += 1.0;
            sidecar.record(edit);
            sidecar
                .save_unchecked(&source, greycard_edit::Placement::Beside)
                .unwrap();
            let edited = export("out");
            assert_eq!(edited.tally.exported, 1, "{}", edited.line);
            assert_eq!(files("out"), both);
            assert_ne!(std::fs::read(out.join("frame-1.jpg")).unwrap(), made);

            std::fs::rename(&out, scratch.0.join("moved")).unwrap();
            let moved = export("moved");
            assert_eq!(moved.tally.skipped, 1, "{}", moved.line);
            assert_eq!(files("moved"), both);
            assert_eq!(
                std::fs::read(scratch.0.join("moved/frame.jpg")).unwrap(),
                b"someone's own"
            );
        }
    }

    /// The export of a frame nobody has developed is at its body's
    /// baseline: a GFX 100S II frame comes out, under the shoulder, as
    /// the same pixels from a body with the default baseline at the
    /// difference on the slider (over it the display white is the
    /// body's own). A sidecar written before the bodies had baselines of
    /// their own comes out as it did: on the GFX frame at +0.3, the
    /// default body's at +0.3.
    #[test]
    fn an_unedited_frame_exports_at_its_body_s_baseline_and_an_older_sidecar_as_it_was() {
        let scratch = Scratch::new("baseline");
        let gfx = scratch.0.join("gfx.dng");
        let other = scratch.0.join("other.dng");
        let (make, model) = crate::testing::GFX;
        crate::testing::linear_dng(&gfx, 96, 64, make, model);
        crate::testing::linear_dng(&other, 96, 64, "Test", "Cam");
        let b = greycard_edit::baseline::for_body(Some("Fujifilm GFX 100S II"));
        let remembered = Shared::default();
        let export = |source: &Path, name: &str| {
            let out = scratch.0.join(name);
            let planned = plan(&to(&[source], &out), &remembered, None, None).unwrap();
            assert!(run(planned, lent()).succeeded());
            image::open(&out).unwrap().to_rgb16()
        };
        let save = |source: &Path, exposure: f32| {
            let mut sidecar = Sidecar::default();
            {
                let mut e = sidecar.current().clone();
                e.light.exposure = exposure;
                sidecar.record(e);
            }
            sidecar
                .save_unchecked(source, greycard_edit::Placement::Beside)
                .unwrap();
        };
        let unedited = export(&gfx, "gfx.tif");
        save(&other, b - greycard_render::finish::BASELINE_EXPOSURE);
        let moved = export(&other, "other.tif");
        assert_eq!(unedited.dimensions(), moved.dimensions());
        // Under the shoulder, where the display white (the body's) has
        // no say: every channel under half of white on both sides,
        // which is under mid grey in the scene.
        let under: Vec<(u16, u16)> = unedited
            .pixels()
            .zip(moved.pixels())
            .filter(|(p, q)| p.0.iter().chain(q.0.iter()).all(|v| *v < 32768))
            .flat_map(|(p, q)| (0..3).map(move |k| (p[k], q[k])))
            .collect();
        assert!(under.len() > 3 * 1000, "{} channels under", under.len());
        let worst = under.iter().map(|(p, q)| p.abs_diff(*q)).max().unwrap();
        assert!(worst <= 1, "{worst} levels apart");
        // And not the default body's picture as it is.
        std::fs::remove_file(Sidecar::path_for(&other)).unwrap();
        assert_ne!(export(&other, "plain.tif"), unedited);

        // A sidecar as a build before wrote it, at +0.3, beside each.
        for source in [&gfx, &other] {
            save(source, 0.3);
            let path = Sidecar::path_for(source);
            let text = std::fs::read_to_string(&path).unwrap();
            let now = format!("\"version\": {}", greycard_edit::VERSION);
            assert!(text.contains(&now));
            std::fs::write(&path, text.replace(&now, "\"version\": 5")).unwrap();
        }
        assert_eq!(
            export(&gfx, "gfx-before.tif"),
            export(&other, "other-before.tif")
        );
    }

    /// `--version-name NAME`: the frame goes out under that version's
    /// edit, with the name in the file's, and the export is recorded on
    /// the version's line and not the file's own; a name the sidecar
    /// has not got stops the run with the file in the reason.
    #[test]
    fn a_version_named_is_exported_under_its_edit_and_its_name() {
        let scratch = Scratch::new("version");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let mut sidecar = Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = -0.3;
            sidecar.record(e);
        }
        let id = sidecar.new_version(None, Some("Warm")).unwrap();
        sidecar.line_mut(Some(&id)).unwrap().record(Edit {
            light: greycard_edit::Light {
                exposure: 0.7,
                ..Default::default()
            },
            ..Edit::default()
        });
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let remembered = Shared::default();
        let named = |name: &str| Request {
            version_name: Some(name.into()),
            ..to(&[&source], &out)
        };
        let planned = plan(&named("Warm"), &remembered, None, None).unwrap();
        assert_eq!(planned.frames[0].edit.light.exposure, 0.7);
        assert_eq!(
            planned.frames[0].version.as_ref().map(|v| v.name.as_str()),
            Some("Warm")
        );
        assert_eq!(planned.frames[0].out, out.join("frame-Warm.jpg"));
        assert!(run(planned, lent()).succeeded());
        assert!(out.join("frame-Warm.jpg").is_file());
        let kept = Sidecar::load_as_file(&source).unwrap().unwrap();
        assert_eq!(kept.current_exports.len(), 0, "not on the file's own line");
        let line = kept.line(Some(&id)).unwrap();
        assert_eq!(line.current_exports.len(), 1);
        assert!(line.current_exports[0].file.ends_with("frame-Warm.jpg"));

        let message = format!(
            "{:#}",
            plan(&named("Cool"), &remembered, None, None)
                .err()
                .expect("no such version")
        );
        assert!(
            message.contains("frame.dng") && message.contains("Cool"),
            "{message}"
        );
    }

    /// A long file name and a long version name, each fine by itself,
    /// make one the file system takes.
    #[test]
    fn a_long_version_name_on_a_long_file_name_is_exported() {
        let scratch = Scratch::new("version-long");
        let source = scratch.0.join(format!("{}.dng", "f".repeat(150)));
        dng(&source, 96, 64);
        let version = "v".repeat(150);
        let mut sidecar = Sidecar::default();
        sidecar.new_version(None, Some(&version)).unwrap();
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let named = Request {
            version_name: Some(version),
            ..to(&[&source], &out)
        };
        let planned = plan(&named, &Shared::default(), None, None).unwrap();
        let path = planned.frames[0].out.clone();
        let finished = run(planned, lent());
        assert!(finished.succeeded(), "{}", finished.line);
        assert!(path.is_file());
    }

    /// `--all --version-name NAME`: the set is the folder's frames that
    /// have the version, the rest left out and counted on the last
    /// line, and the run exits 2; a file named on its own beside the
    /// folder without it still stops the run, however its path is
    /// spelled and by its sidecar too; so does a frame whose sidecar
    /// can't be read, and a folder none of whose frames has it.
    #[test]
    fn all_with_a_version_named_leaves_out_the_frames_without_it() {
        let scratch = Scratch::new("version-all");
        let shoot = scratch.0.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let with = shoot.join("a.dng");
        let without = shoot.join("b.dng");
        dng(&with, 96, 64);
        dng(&without, 96, 64);
        let mut sidecar = Sidecar::default();
        sidecar.new_version(None, Some("IG")).unwrap();
        sidecar
            .save_unchecked(&with, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let remembered = Shared::default();
        let all = |paths: &[&Path], name: &str| Request {
            all: true,
            version_name: Some(name.into()),
            ..to(paths, &out)
        };

        let planned = plan(&all(&[&shoot], "IG"), &remembered, None, None).unwrap();
        assert_eq!(planned.frames.len(), 1);
        assert_eq!(planned.frames[0].source, with);
        assert_eq!(planned.no_version, vec![without.clone()]);
        let finished = run(planned, lent());
        assert_eq!(finished.code(), LEFT_OUT, "{}", finished.line);
        assert!(
            finished
                .line
                .contains("1 frame left out with no version named IG"),
            "{}",
            finished.line
        );
        assert!(out.join("a-IG.jpg").is_file());
        assert!(!out.join("b-IG.jpg").exists());

        // Named on its own beside the folder, the file was asked for:
        // as listed, by a path through `..`, and by its sidecar.
        let roundabout = shoot.join("..").join("shoot").join("b.dng");
        let by_sidecar = shoot.join("b.dng.gcd");
        Sidecar::default()
            .save_unchecked(&without, greycard_edit::Placement::Beside)
            .unwrap();
        assert!(by_sidecar.is_file());
        for named in [&without, &roundabout, &by_sidecar] {
            let message = refused(&all(&[&shoot, named], "IG"), &remembered);
            assert!(
                message.contains("b.dng") && message.contains("no version named IG"),
                "{}: {message}",
                named.display()
            );
        }
        std::fs::remove_file(&by_sidecar).unwrap();

        // A sidecar that won't read is no frame without the version.
        let broken = scratch.0.join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        let truncated = broken.join("c.dng");
        dng(&truncated, 96, 64);
        dng(&broken.join("d.dng"), 96, 64);
        sidecar
            .save_unchecked(&broken.join("d.dng"), greycard_edit::Placement::Beside)
            .unwrap();
        std::fs::write(broken.join("c.dng.gcd"), "{\"current\": {").unwrap();
        let message = refused(&all(&[&broken], "IG"), &remembered);
        assert!(
            message.contains("c.dng") && message.contains("can't be read"),
            "{message}"
        );

        let message = refused(&all(&[&shoot], "Cool"), &remembered);
        assert!(
            message.contains("none of the 2 frames") && message.contains("Cool"),
            "{message}"
        );
    }

    /// `--filter`: the set is the frames whose sidecar meta passes it,
    /// the rest left out and counted, a file named on its own among
    /// them; with `--version-name` the filter goes first and the
    /// version is asked of what it keeps; a term only the index
    /// answers is refused by name, and a filter nothing passes stops
    /// the run.
    #[test]
    fn a_filter_keeps_the_frames_whose_meta_passes_it() {
        use greycard_edit::meta::Flag;
        let scratch = Scratch::new("filter");
        let shoot = scratch.0.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let frame = |name: &str, flag: Flag, rating: u8, ig: bool| {
            let path = shoot.join(name);
            dng(&path, 96, 64);
            let mut sidecar = Sidecar::default();
            sidecar.meta.flag = flag;
            sidecar.meta.rating = rating;
            if ig {
                sidecar.new_version(None, Some("IG")).unwrap();
            }
            sidecar
                .save_unchecked(&path, greycard_edit::Placement::Beside)
                .unwrap();
            path
        };
        let pick_ig = frame("a.dng", Flag::Pick, 4, true);
        let pick = frame("b.dng", Flag::Pick, 2, false);
        let plain_ig = frame("c.dng", Flag::None, 5, true);
        let out = scratch.0.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let remembered = Shared::default();
        let filtered = |paths: &[&Path], all: bool, filter: &str, version: Option<&str>| Request {
            all,
            filter: Some(filter.into()),
            version_name: version.map(Into::into),
            ..to(paths, &out)
        };
        let sources = |p: &Plan| {
            p.frames
                .iter()
                .map(|f| f.source.clone())
                .collect::<Vec<_>>()
        };

        let planned = plan(
            &filtered(&[&shoot], true, "flag:pick", None),
            &remembered,
            None,
            None,
        )
        .unwrap();
        assert_eq!(sources(&planned), vec![pick_ig.clone(), pick.clone()]);
        assert_eq!(planned.filtered, vec![plain_ig.clone()]);
        let finished = run(planned, lent());
        assert_eq!(finished.code(), WRITTEN, "{}", finished.line);
        assert!(
            finished.line.contains("1 frame left out by the filter"),
            "{}",
            finished.line
        );

        // Two terms, both to pass, as in the filter bar.
        let planned = plan(
            &filtered(&[&shoot], true, "flag:pick rating>=3", None),
            &remembered,
            None,
            None,
        )
        .unwrap();
        assert_eq!(sources(&planned), vec![pick_ig.clone()]);

        // The filter first: c.dng has IG but is no pick, so it is the
        // filter's; b.dng is a pick without IG, so it is the version's.
        let planned = plan(
            &filtered(&[&shoot], true, "flag:pick", Some("IG")),
            &remembered,
            None,
            None,
        )
        .unwrap();
        assert_eq!(sources(&planned), vec![pick_ig.clone()]);
        assert_eq!(planned.filtered, vec![plain_ig.clone()]);
        assert_eq!(planned.no_version, vec![pick.clone()]);

        // A file named on its own that the filter leaves out is left
        // out, not a stop.
        let planned = plan(
            &filtered(&[&pick_ig, &plain_ig], false, "flag:pick", None),
            &remembered,
            None,
            None,
        )
        .unwrap();
        assert_eq!(sources(&planned), vec![pick_ig.clone()]);

        let message = refused(
            &filtered(&[&shoot], true, "flag:pick camera:X100", None),
            &remembered,
        );
        assert!(
            message.contains("camera:X100") && message.contains("index"),
            "{message}"
        );
        // A sidecar that won't read has no flag to test: it stops the
        // run rather than drop what may be a pick.
        let broken = scratch.0.join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        dng(&broken.join("d.dng"), 96, 64);
        std::fs::write(broken.join("d.dng.gcd"), "{\"current\": {").unwrap();
        // Whichever way the filter would go: a negative filter would
        // pass it for the wrong reason.
        for terms in ["flag:pick", "flag!=reject", "rating<3", "label:none"] {
            let message = refused(&filtered(&[&broken], true, terms, None), &remembered);
            assert!(
                message.contains("d.dng") && message.contains("can't be read"),
                "{terms}: {message}"
            );
        }

        // What the filter can't answer here is refused before a frame
        // is read: `missing`, sidecars not read, and a folder opened on
        // one frame.
        for terms in ["missing:yes", "missing:no"] {
            let message = refused(&filtered(&[&shoot], true, terms, None), &remembered);
            assert!(
                message.contains(terms) && message.contains("index"),
                "{message}"
            );
        }
        let unread = Request {
            no_sidecars: true,
            ..filtered(&[&shoot], true, "flag:pick", None)
        };
        let message = refused(&unread, &remembered);
        assert!(message.contains("--no-sidecars"), "{message}");
        let message = refused(&filtered(&[&shoot], false, "flag:pick", None), &remembered);
        assert!(message.contains("add --all"), "{message}");

        let message = refused(&filtered(&[&shoot], true, "rating=1", None), &remembered);
        assert!(
            message.contains("none of the 3 frames passes the filter 'rating=1'"),
            "{message}"
        );
    }

    /// The author and copyright a run writes: the settings', each
    /// flag's over its own, a blank flag none for the run, and with
    /// `--all` as without.
    #[test]
    fn a_run_writes_the_settings_rights_with_the_flags_over_them() {
        let scratch = Scratch::new("rights");
        names(&scratch.0, 2);
        let target = scratch.folder("out");
        let remembered = Shared {
            author: "Jo Doe".into(),
            copyright: "© Jo Doe".into(),
            ..Default::default()
        };
        let all = Request {
            all: true,
            no_sidecars: true,
            ..to(&[&scratch.0], &target)
        };
        let planned = plan(&all, &remembered, None, None).unwrap();
        assert_eq!(planned.frames.len(), 2);
        assert_eq!(planned.settings.rights, remembered.rights());
        assert_eq!(planned.settings.rights.author.as_deref(), Some("Jo Doe"));

        let flagged = Request {
            author: Some(" Zoë Ångström ".into()),
            copyright: Some(String::new()),
            ..all.clone()
        };
        let rights = plan(&flagged, &remembered, None, None)
            .unwrap()
            .settings
            .rights;
        assert_eq!(rights.author.as_deref(), Some("Zoë Ångström"));
        assert_eq!(rights.copyright, None, "a blank flag is none this run");

        let rights = plan(&flagged, &Shared::default(), None, None)
            .unwrap()
            .settings
            .rights;
        assert_eq!(rights.author.as_deref(), Some("Zoë Ångström"));
        assert!(
            plan(&all, &Shared::default(), None, None)
                .unwrap()
                .settings
                .rights
                .is_empty()
        );

        // Metadata None: neither the settings' nor the flags'.
        let mut none = remembered.clone();
        none.export.metadata = "None".into();
        for req in [&all, &flagged] {
            let planned = plan(req, &none, None, None).unwrap();
            assert_eq!(planned.settings.metadata, export::Metadata::None);
            assert!(planned.settings.rights.is_empty());
        }
        // The other choices keep them.
        for choice in ["All", "No edit"] {
            let mut kept = remembered.clone();
            kept.export.metadata = choice.into();
            let rights = plan(&flagged, &kept, None, None).unwrap().settings.rights;
            assert_eq!(rights.author.as_deref(), Some("Zoë Ångström"), "{choice}");
        }
    }

    /// A frame's own creator and copyright go over the settings', and a
    /// flag typed for the run over them, each on its own; a blank flag
    /// takes the frame's out too. Its usage terms stand throughout.
    #[test]
    fn a_flag_goes_over_the_frames_own_creator_and_copyright() {
        let scratch = Scratch::new("rights-frame");
        let files = names(&scratch.0, 1);
        let mut sidecar = greycard_edit::Sidecar::default();
        sidecar.meta.credit = greycard_edit::meta::Credit {
            creator: vec!["Frame".into()],
            copyright: "© Frame".into(),
            usage_terms: "No resale".into(),
            ..Default::default()
        };
        sidecar.save(&files[0]).unwrap();
        let target = scratch.folder("out");
        let remembered = Shared {
            author: "Settings".into(),
            copyright: "© Settings".into(),
            ..Default::default()
        };
        let written = |author: Option<&str>, copyright: Option<&str>| {
            let req = Request {
                all: true,
                author: author.map(Into::into),
                copyright: copyright.map(Into::into),
                ..to(&[&scratch.0], &target)
            };
            let planned = plan(&req, &remembered, None, None).unwrap();
            let r = (*planned.frames[0].said)
                .clone()
                .over(&planned.settings.rights);
            assert_eq!(r.usage_terms.as_deref(), Some("No resale"));
            (r.author, r.copyright)
        };
        let of = |a: &str, c: &str| (Some(a.to_string()), Some(c.to_string()));
        assert_eq!(written(None, None), of("Frame", "© Frame"));
        assert_eq!(written(Some("Typed"), None), of("Typed", "© Frame"));
        assert_eq!(written(None, Some("© Typed")), of("Frame", "© Typed"));
        assert_eq!(written(Some(""), Some(" ")), (None, None));
    }

    /// `--also ROWS` into a folder: the frame opened and the rows, in
    /// file order, each under its own name in the folder; the
    /// overrides on the frame opened alone.
    #[test]
    fn a_set_is_the_frame_opened_and_the_rows_each_under_its_own_name() {
        let scratch = Scratch::new("set");
        let files = names(&scratch.0, 4);
        let target = scratch.folder("out");
        // The folder opened, its last file remembered: that one is
        // the frame opened, as the window opens it.
        let remembered = Shared {
            last_file: files[2].to_string_lossy().into_owned(),
            ..Default::default()
        };
        let req = Request {
            also: vec![3, 0],
            overrides: Overrides {
                exposure: Some(1.0),
                ..Overrides::default()
            },
            no_sidecars: true,
            ..to(&[&scratch.0], &target)
        };
        let planned = plan(&req, &remembered, None, None).unwrap();
        let sources: Vec<&Path> = planned.frames.iter().map(|f| f.source.as_path()).collect();
        assert_eq!(sources, [&files[0], &files[2], &files[3]]);
        let outs: Vec<String> = planned
            .frames
            .iter()
            .map(|f| f.out.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(outs, ["IMG_0000.jpg", "IMG_0002.jpg", "IMG_0003.jpg"]);
        let exposures: Vec<f32> = planned
            .frames
            .iter()
            .map(|f| f.edit.light.exposure)
            .collect();
        assert_eq!(exposures, [0.0, 1.0, 0.0]);
        assert_eq!(planned.folder.as_deref(), Some(target.as_path()));

        // The sheet's Name, as the window would open with it, names
        // each file.
        let named = Shared {
            export: Sheet {
                name: "set-{seq}".into(),
                ..Default::default()
            },
            ..remembered
        };
        let req = Request {
            overrides: Overrides::default(),
            ..req
        };
        let planned = plan(&req, &named, None, None).unwrap();
        let outs: Vec<String> = planned
            .frames
            .iter()
            .map(|f| f.out.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(outs, ["set-1.jpg", "set-2.jpg", "set-3.jpg"]);
    }

    /// `--all` into a folder: every frame of the folder, in its order,
    /// the same files `--also` naming the rest of the rows writes, and
    /// the same files the frames named one by one write.
    #[test]
    fn all_exports_every_frame_as_also_naming_each_row_does() {
        let scratch = Scratch::new("all");
        let shoot = scratch.0.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let frames: Vec<PathBuf> = (0..3)
            .map(|i| shoot.join(format!("IMG_{i:04}.dng")))
            .collect();
        for frame in &frames {
            dng(frame, 48, 32);
        }
        let remembered = Shared::default();
        let written = |name: &str, how: Request| {
            let target = scratch.folder(name);
            let req = Request {
                target: target.clone(),
                no_sidecars: true,
                ..how
            };
            let planned = plan(&req, &remembered, None, None).unwrap();
            let finished = run(planned, lent());
            assert!(finished.succeeded(), "{}", finished.line);
            let mut names: Vec<String> = std::fs::read_dir(&target)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let folder = to(&[&shoot], Path::new(""));
        let all = written(
            "all",
            Request {
                all: true,
                ..folder.clone()
            },
        );
        assert_eq!(all, ["IMG_0000.jpg", "IMG_0001.jpg", "IMG_0002.jpg"]);
        let also = Request {
            also: vec![1, 2],
            ..folder
        };
        assert_eq!(all, written("also", also));
        let each: Vec<&Path> = frames.iter().map(PathBuf::as_path).collect();
        assert_eq!(all, written("each", to(&each, Path::new(""))));
    }

    /// Several frames named are a set: into a folder, each under its own
    /// edit with the overrides on every one; a folder among them only
    /// with `--all`, and never `--also` or `--preset`.
    #[test]
    fn several_frames_named_are_a_set_with_the_overrides_on_each() {
        let scratch = Scratch::new("several");
        let files = names(&scratch.0, 3);
        let into = scratch.folder("out");
        let remembered = Shared::default();
        let req = Request {
            overrides: Overrides {
                exposure: Some(0.5),
                ..Overrides::default()
            },
            no_sidecars: true,
            ..to(&[&files[2], &files[0], &files[2]], &into)
        };
        let planned = plan(&req, &remembered, None, None).unwrap();
        let sources: Vec<&Path> = planned.frames.iter().map(|f| f.source.as_path()).collect();
        assert_eq!(sources, [&files[2], &files[0]], "in the order named, once");
        assert!(planned.frames.iter().all(|f| f.edit.light.exposure == 0.5));

        // A set has no one file to go to.
        let one = scratch.0.join("one.jpg");
        let e = refused(&to(&[&files[0], &files[1]], &one), &remembered);
        assert!(e.contains("more than one frame names a set"), "{e}");
        // A folder among them, without --all.
        let sub = scratch.0.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let e = refused(&to(&[&files[0], &sub], &into), &remembered);
        assert!(e.contains("is a folder") && e.contains("--all"), "{e}");
        names(&sub, 1);
        let all = Request {
            all: true,
            no_sidecars: true,
            ..to(&[&files[0], &sub], &into)
        };
        assert_eq!(plan(&all, &remembered, None, None).unwrap().frames.len(), 2);
        let e = refused(
            &Request {
                also: vec![1],
                ..to(&[&files[0], &files[1]], &into)
            },
            &remembered,
        );
        assert!(e.contains("--also"), "{e}");
        let e = refused(
            &Request {
                preset: Some("Warm".into()),
                ..to(&[&files[0], &files[1]], &into)
            },
            &remembered,
        );
        assert!(e.starts_with("--preset with more than one frame"), "{e}");
    }

    /// `--all` with one file to open, one file to write, or no path at
    /// all is refused with the reason rather than exporting a set of
    /// one or a folder the command line did not name.
    #[test]
    fn all_with_one_file_is_refused_with_the_reason() {
        let scratch = Scratch::new("all-one");
        let files = names(&scratch.0, 2);
        let remembered = Shared::default();
        let into = scratch.folder("out");
        let all = |paths: &[&Path], target: &Path| Request {
            all: true,
            ..to(paths, target)
        };
        let e = refused(&all(&[&files[0]], &into), &remembered);
        assert!(
            e.starts_with("--all exports every frame of a folder") && e.contains("IMG_0000.CR3"),
            "{e}"
        );
        let one = scratch.0.join("one.jpg");
        let e = refused(&all(&[&scratch.0], &one), &remembered);
        assert!(e.contains("--all names a set"), "{e}");
        // No path: not the remembered folder, though one is remembered.
        let last = Shared {
            last_file: files[1].to_string_lossy().into_owned(),
            ..Default::default()
        };
        assert_eq!(
            refused(&all(&[], &into), &last),
            "--all exports a folder: give its path"
        );
    }

    /// `--preset` writes a step into the history of the frame opened
    /// alone, so with `--all` it is refused and the batch apply named;
    /// the overrides that touch no sidecar go on every frame of the
    /// set, not only the frame opened (the folder's last file here).
    #[test]
    fn all_takes_the_overrides_on_every_frame_and_refuses_a_preset() {
        let scratch = Scratch::new("all-overrides");
        let files = names(&scratch.0, 3);
        let remembered = Shared {
            last_file: files[1].to_string_lossy().into_owned(),
            ..Default::default()
        };
        let into = scratch.folder("out");
        let all = Request {
            all: true,
            ..to(&[&scratch.0], &into)
        };
        let e = refused(
            &Request {
                preset: Some("Warm".into()),
                ..all.clone()
            },
            &remembered,
        );
        assert!(
            e.starts_with("--preset with --all would write a step into one frame's history")
                && e.contains("greycard presets --apply NAME <files>"),
            "{e}"
        );
        let req = Request {
            overrides: Overrides {
                exposure: Some(1.0),
                display_curve: Some(DisplayCurve::Agx),
                ..Overrides::default()
            },
            no_sidecars: true,
            ..all
        };
        let planned = plan(&req, &remembered, None, None).unwrap();
        let sources: Vec<&Path> = planned.frames.iter().map(|f| f.source.as_path()).collect();
        assert_eq!(sources, [&files[0], &files[1], &files[2]]);
        let exposures: Vec<f32> = planned
            .frames
            .iter()
            .map(|f| f.edit.light.exposure)
            .collect();
        assert_eq!(exposures, [1.0, 1.0, 1.0]);
        assert!(
            planned
                .frames
                .iter()
                .all(|f| f.edit.display_curve == DisplayCurve::Agx)
        );
    }

    /// What the request names and the run cannot do is refused before
    /// a frame is begun, with the reason.
    #[test]
    fn what_names_nothing_is_refused_with_the_reason() {
        let scratch = Scratch::new("refused");
        let files = names(&scratch.0, 2);
        let remembered = Shared::default();
        let out = scratch.0.join("one.jpg");
        let e = refused(
            &Request {
                preset: Some("No such preset".into()),
                ..to(&[&files[0]], &out)
            },
            &remembered,
        );
        assert!(e.contains("no preset called No such preset"), "{e}");
        // `--also` with one file's target, as the window refused it.
        let e = refused(
            &Request {
                also: vec![1],
                ..to(&[&scratch.0], &out)
            },
            &remembered,
        );
        assert!(e.contains("--also names a set"), "{e}");
        let e = refused(&to(&[&scratch.0.join("missing.CR3")], &out), &remembered);
        assert!(e.contains("there is no"), "{e}");
        // An export preset naming a profile file that is gone: refused
        // with the file, never written in sRGB instead.
        let gone = scratch.0.join("paper.icc");
        let remembered = Shared {
            export_presets: vec![crate::sheet::ExportPreset {
                name: "Print".into(),
                sheet: crate::sheet::Sheet {
                    space: gone.to_string_lossy().into_owned(),
                    ..Default::default()
                },
            }],
            ..Shared::default()
        };
        let e = refused(
            &Request {
                export_preset: Some("Print".into()),
                ..to(&[&files[0]], &out)
            },
            &remembered,
        );
        assert!(
            e.contains("paper.icc") && e.contains("cannot be exported to"),
            "{e}"
        );
    }

    /// One frame's file must name a format an export writes and must
    /// not be a frame: `greycard export a.CR3 b.CR3` would otherwise
    /// write a JPEG over the second raw.
    #[test]
    fn a_file_target_that_is_no_export_format_or_a_frame_is_refused() {
        let scratch = Scratch::new("file-target");
        let files = names(&scratch.0, 2);
        let remembered = Shared::default();
        let e = refused(&to(&[&files[0]], &files[1]), &remembered);
        assert!(
            e.contains("IMG_0001.CR3") && e.contains("names no format an export writes"),
            "{e}"
        );
        // No extension at all, and not a folder: the same.
        let e = refused(&to(&[&files[0]], &scratch.0.join("out")), &remembered);
        assert!(e.contains("names no format"), "{e}");
        // A picture exported over itself, whatever its extension.
        let tif = scratch.0.join("frame.tif");
        greycard_library::fixture::write_frame(&tif, &greycard_library::fixture::R5, 1);
        let e = refused(&to(&[&tif], &tif), &remembered);
        assert!(e.contains("is one of the frames"), "{e}");
        let spelled = scratch.0.join(".").join("frame.tif");
        let e = refused(&to(&[&tif], &spelled), &remembered);
        assert!(e.contains("is one of the frames"), "{e}");
        // Nothing was written beside the raws.
        assert_eq!(std::fs::read(&files[1]).unwrap(), b"");
        assert!(!scratch.0.join("IMG_0001-1.CR3").exists());
    }

    /// `--also` is a set: into a folder, or an error, never a quiet
    /// export of one frame.
    #[test]
    fn also_names_a_set_or_says_why_not() {
        let also = |rows: &[usize], target: &str| Request {
            also: rows.to_vec(),
            ..to(&[], Path::new(target))
        };
        // A file to write: one frame, so --also is an error.
        assert!(!export_folder(Path::new("out.jpg"), true));
        let e = check_also(&also(&[1], "out.jpg"), false, 3)
            .unwrap_err()
            .to_string();
        assert!(e.contains("one frame's file"), "{e}");
        // A path that is not there and names no format: a folder with
        // --also, and the file it always was without.
        let new = std::env::temp_dir().join("greycard-no-such-folder-for-also");
        assert!(export_folder(&new, true));
        assert!(!export_folder(&new, false));
        // A row the folder has not got: an error naming it.
        let rows = also(&[0, 1, 2], "out/");
        let e = check_also(&rows, true, 1).unwrap_err().to_string();
        assert!(e.starts_with("--also 1: there is 1 frame"), "{e}");
        assert!(check_also(&rows, true, 3).is_ok());
        assert!(check_also(&also(&[], "out.jpg"), false, 1).is_ok());
    }

    /// A frame that cannot be decoded is a failure the exit code says,
    /// with the reason on the line the run ends on.
    #[test]
    fn a_frame_that_will_not_decode_fails_the_run_and_says_why() {
        let scratch = Scratch::new("fails");
        let files = names(&scratch.0, 1);
        let out = scratch.0.join("out.jpg");
        let req = Request {
            no_sidecars: true,
            ..to(&[&files[0]], &out)
        };
        let planned = plan(&req, &Shared::default(), None, None).unwrap();
        let finished = run(planned, lent());
        assert!(!finished.succeeded());
        assert_eq!(finished.tally.failed.len(), 1);
        assert!(
            finished.line.starts_with("export to ") && finished.line.contains("failed"),
            "{}",
            finished.line
        );
        assert!(!out.exists());
    }

    /// A version 3 sidecar whose crop keeps the frame's Original shape
    /// is brought up to date from the file before the export, and the
    /// export is noted on the state it was made from: the record reads
    /// the sidecar again, and brings it up to date the same way before
    /// it compares the two. The states keep what they were written with
    /// (§724), and the file the shape its frame's header said.
    #[test]
    fn an_older_build_s_original_crop_has_its_export_noted() {
        let scratch = Scratch::new("v3");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let gcd = source.with_file_name("frame.dng.gcd");
        let v3 = r#"{"version":3,"light":{"exposure":0.25},"geometry":{"portrait":true,"aspect":{"kind":"original"}}}"#;
        std::fs::write(&gcd, format!(r#"{{"current":{v3},"history":[{v3}]}}"#)).unwrap();
        // Read as a reader off the window's thread reads it, the frame's
        // header says the shape.
        let (beside, _) = greycard_edit_io::on_disk::read_sidecar_said(
            &source,
            greycard_edit_io::on_disk::Lift::Read,
        );
        assert!(!beside.needs_frame());
        let read = Sidecar::from_json(
            &std::fs::read_to_string(&gcd).unwrap(),
            &greycard_edit::Edit::default(),
        )
        .unwrap();
        assert!(read.needs_frame(), "with no frame to say it, it waits");
        let out = scratch.0.join("out.png");
        let planned = plan(&to(&[&source], &out), &Shared::default(), None, None).unwrap();
        assert!(!planned.frames[0].edit.needs_frame());
        let planned_edit = planned.frames[0].edit.clone();
        let finished = run(planned, lent());
        assert_eq!(finished.code(), WRITTEN, "{}", finished.line);
        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&gcd).unwrap()).unwrap();
        assert_eq!(written["current"]["version"], 10);
        assert_eq!(
            written["current"]["frame_pending"], true,
            "the step is the shown copies'"
        );
        assert!(written.get("shape").is_some());
        let kept =
            Sidecar::from_json(&written.to_string(), &greycard_edit::Edit::default()).unwrap();
        assert!(!kept.needs_frame(), "shown by the shape the file keeps");
        assert_eq!(*kept.current(), planned_edit);
        assert_eq!(kept.current().light.exposure, 0.25);
        assert_eq!(kept.current_exports.len(), 1, "the export is noted");
    }

    /// A frame turned with a crop and a mask on it exports the same
    /// pixels from a sidecar a build before §724 wrote, every state
    /// turned in place, as from the one this build writes, every state
    /// as placed and the turn the file's alone.
    #[test]
    fn a_turned_frame_with_a_crop_and_a_mask_exports_alike_from_either_schema() {
        use greycard_edit::mask::{Component, Mask, Shape, Turned};
        let scratch = Scratch::new("turned");
        let placed = {
            let mut e = greycard_edit::Edit::default();
            e.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.1, 0.15, 0.6, 0.7]));
            e.adjustments.push(greycard_edit::Adjustment {
                id: 1,
                mask: Mask {
                    components: vec![Component {
                        shape: Shape::Radial {
                            center: [0.3, 0.25],
                            radius: [0.2, 0.12],
                            angle: 15.0,
                            feather: 0.5,
                        },
                        ..Component::default()
                    }],
                    ..Mask::default()
                },
                look: greycard_edit::Look {
                    light: greycard_edit::Light {
                        exposure: 1.5,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                ..Default::default()
            });
            e
        };
        let (w, h) = (96usize, 64usize);
        let mut outs = Vec::new();
        // 11 is 10 with the shape taken out of the file, as a copy turned
        // by a build before version 10 and joined here leaves it: the
        // frame's own header says it.
        for schema in [9, 10, 11] {
            let source = scratch.0.join(format!("frame{schema}.dng"));
            dng(&source, w, h);
            let json = if schema == 9 {
                // Turned in place, a quarter at a time with the
                // picture's aspect, as that build's turn did.
                let mut e = placed.clone();
                e.turn(1, Some(Turned::new(1, w as f32 / h as f32)));
                let mut v = serde_json::to_value(&e).unwrap();
                v["version"] = 9.into();
                format!(r#"{{"current":{v},"turn":1}}"#)
            } else {
                // Placed under no turn, the turn the file's alone, made
                // by the picture's shape, which the file keeps.
                let mut s = Sidecar::default();
                s.record(placed.clone());
                assert!(s.turn_by(1, Some(w as f32 / h as f32)).is_some());
                assert_eq!(*s.current_written(), placed);
                let mut v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
                assert!(v.get("shape").is_some());
                if schema == 11 {
                    v.as_object_mut().unwrap().remove("shape");
                }
                v.to_string()
            };
            std::fs::write(
                source.with_file_name(format!("frame{schema}.dng.gcd")),
                json,
            )
            .unwrap();
            let out = scratch.0.join(format!("out{schema}.png"));
            let planned = plan(&to(&[&source], &out), &Shared::default(), None, None).unwrap();
            let finished = run(planned, lent());
            assert_eq!(finished.code(), WRITTEN, "{}", finished.line);
            outs.push(image::open(&out).unwrap().to_rgb8());
        }
        for (k, out) in outs.iter().enumerate().skip(1) {
            assert_eq!(outs[0].dimensions(), out.dimensions());
            let differing = outs[0]
                .pixels()
                .zip(out.pixels())
                .filter(|(x, y)| x != y)
                .count();
            assert_eq!(differing, 0, "pixels differ, {k}");
        }
    }

    /// A frame whose masks wait on a shape nothing can measure (§724) is
    /// not exported: alone, the run fails and says why; in a set, the rest
    /// go and the run fails for it, as for a frame that will not decode.
    /// Its sidecar is left as it was.
    #[test]
    fn a_frame_whose_masks_wait_on_its_shape_is_not_exported_and_fails_the_run() {
        use greycard_edit::mask::{Component, Mask, Shape};
        let scratch = Scratch::new("waiting");
        let waiting = scratch.0.join("frame0.CR3");
        std::fs::write(&waiting, b"").unwrap();
        let readable = scratch.0.join("frame1.dng");
        dng(&readable, 96, 64);
        let mut s = Sidecar::default();
        let mut e = Edit::default();
        e.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Radial {
                        center: [0.3, 0.25],
                        radius: [0.2, 0.12],
                        angle: 15.0,
                        feather: 0.5,
                    },
                    ..Component::default()
                }],
                ..Mask::default()
            },
            ..Default::default()
        });
        s.record(e);
        assert!(s.turn_by(1, Some(1.5)).is_some());
        let mut v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
        v.as_object_mut().unwrap().remove("shape");
        let gcd = waiting.with_file_name("frame0.CR3.gcd");
        std::fs::write(&gcd, v.to_string()).unwrap();
        let before = std::fs::read(&gcd).unwrap();
        // Alone.
        let out = scratch.0.join("out.jpg");
        let planned = plan(&to(&[&waiting], &out), &Shared::default(), None, None).unwrap();
        assert!(planned.frames.is_empty());
        let finished = run(planned, lent());
        assert_eq!(finished.code(), FAILED, "{}", finished.line);
        assert_eq!(
            finished.line,
            "export failed: frame0.CR3: its masks cannot be placed until its raw is reachable"
        );
        assert!(!out.exists());
        // In a set: the rest go.
        let into = scratch.folder("out");
        let planned = plan(
            &to(&[&waiting, &readable], &into),
            &Shared::default(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(planned.frames.len(), 1);
        let finished = run(planned, lent());
        assert_eq!(finished.code(), FAILED, "{}", finished.line);
        assert_eq!(finished.tally.exported, 1, "{}", finished.line);
        assert_eq!(finished.tally.failed.len(), 1);
        assert_eq!(std::fs::read(&gcd).unwrap(), before, "not written");
    }

    /// A frame whose sidecar carries a capture time shift exports with
    /// the moved time in its EXIF, read back by the engine's own
    /// reader, and the `.xmp` beside it says the moved time too; the
    /// frame's own file is never rewritten.
    #[test]
    fn a_shifted_frame_exports_its_corrected_capture_time() {
        use greycard_library::fixture::{R5, write_frame};
        let scratch = Scratch::new("shifted");
        let source = scratch.0.join("frame.tif");
        // Taken 2024:08:24 15:32:39 by its clock, five minutes slow.
        write_frame(&source, &R5, 1);
        let before = std::fs::read(&source).unwrap();
        let mut sidecar = Sidecar {
            line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
            ..Sidecar::default()
        };
        sidecar.meta.set_time_shift(300);
        sidecar
            .meta
            .set_text(greycard_edit::meta::Text::City, "Bergen");
        sidecar.meta.set_keywords(vec!["harbor".into()]);
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("out.jpg");
        let req = Request {
            xmp_sidecars: true,
            ..to(&[&source], &out)
        };
        let planned = plan(&req, &Shared::default(), None, None).unwrap();
        assert_eq!(planned.frames[0].time_shift, 300);
        // The frame's words ride with it, as its shift does.
        assert_eq!(planned.frames[0].said.city.as_deref(), Some("Bergen"));
        assert_eq!(planned.frames[0].said.keywords, ["harbor"]);
        assert!(run(planned, lent()).succeeded());
        let written = std::fs::read(&out).unwrap();
        let li = b"<rdf:li>harbor</rdf:li>";
        assert!(written.windows(li.len()).any(|w| w == li), "the keyword");
        let taken = |path: &Path| greycard_core::picture::probe_path(path).unwrap().taken;
        assert_eq!(taken(&out).as_deref(), Some("2024:08:24 15:37:39"));
        assert_eq!(taken(&source).as_deref(), Some("2024:08:24 15:32:39"));
        assert_eq!(std::fs::read(&source).unwrap(), before, "never rewritten");
        let xmp = std::fs::read_to_string(scratch.0.join("frame.xmp")).expect("the .xmp");
        assert!(
            xmp.contains("<exif:DateTimeOriginal>2024-08-24T15:37:39</exif:DateTimeOriginal>"),
            "{xmp}"
        );
        assert!(
            xmp.contains("<greycard:TimeShift>300</greycard:TimeShift>"),
            "{xmp}"
        );
    }

    /// A frame with no `.gcd` and an XMP another program wrote beside
    /// it exports with the XMP's keywords as `dc:subject` and
    /// `XPKeywords`, as an open of it shows them: the run reads the
    /// sidecar as the window does (`held::from_disk`).
    #[test]
    fn a_frame_exports_the_keywords_of_the_xmp_beside_it() {
        use greycard_library::fixture::{R5, write_frame};
        let scratch = Scratch::new("their-xmp");
        let source = scratch.0.join("frame.tif");
        write_frame(&source, &R5, 1);
        std::fs::write(
            scratch.0.join("frame.xmp"),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
   <dc:subject><rdf:Bag><rdf:li>sea</rdf:li><rdf:li>rocks</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#,
        )
        .unwrap();
        let out = scratch.0.join("out.jpg");
        let planned = plan(&to(&[&source], &out), &Shared::default(), None, None).unwrap();
        assert_eq!(planned.frames[0].said.keywords, ["sea", "rocks"]);
        assert!(run(planned, lent()).succeeded());
        let written = std::fs::read(&out).unwrap();
        for li in [&b"<rdf:li>sea</rdf:li>"[..], b"<rdf:li>rocks</rdf:li>"] {
            assert!(written.windows(li.len()).any(|w| w == li), "the keyword");
        }
        let xp: Vec<u8> = "sea;rocks\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(written.windows(xp.len()).any(|w| w == xp), "XPKeywords");
    }

    /// A frame's position goes into its export's GPS directory over the
    /// camera's; with none set, the position another tool's XMP beside
    /// it gives; with neither, the camera's own stands; withheld, none.
    #[test]
    fn a_placed_frame_exports_its_position_over_the_cameras() {
        use greycard_edit::meta::{Place, Position};
        use greycard_library::fixture::{R5, write_frame_at};
        let scratch = Scratch::new("placed");
        let camera = greycard_core::exif::Position::new(10.0, 20.0, None).unwrap();
        let gps_of = |path: &Path| greycard_core::picture::probe_path(path).unwrap().gps;
        let near = |a: Option<greycard_core::exif::Position>, b: Option<Position>| match (a, b) {
            (Some(a), Some(b)) => {
                (a.latitude() - b.lat()).abs() < 2e-7 && (a.longitude() - b.lon()).abs() < 2e-7
            }
            _ => false,
        };
        let export = |name: &str, set: Option<Place>, xmp: Option<&str>| {
            let source = scratch.0.join(format!("{name}.tif"));
            write_frame_at(&source, &R5, 1, camera);
            if let Some(xmp) = xmp {
                std::fs::write(scratch.0.join(format!("{name}.xmp")), xmp).unwrap();
            }
            let mut sidecar = Sidecar {
                line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
                ..Sidecar::default()
            };
            sidecar.meta.position = set;
            sidecar
                .save_unchecked(&source, greycard_edit::Placement::Beside)
                .unwrap();
            let out = scratch.0.join(format!("{name}-out.jpg"));
            let planned = plan(&to(&[&source], &out), &Shared::default(), None, None).unwrap();
            assert!(run(planned, lent()).succeeded());
            gps_of(&out)
        };
        let ours = Position::new(50.829612, -0.857104, Some(3.2));
        assert!(near(export("ours", ours.map(Place::At), None), ours));
        let theirs = greycard_edit_io::xmp::fresh(
            &greycard_edit::Meta {
                position: Position::new(-33.5, 151.25, None).map(Place::At),
                ..Default::default()
            },
            None,
        )
        // Another tool's: the GPS tags without greycard's own.
        .replace("<greycard:Position>-33.5,151.25</greycard:Position>", "");
        assert!(near(
            export("theirs", None, Some(&theirs)),
            Position::new(-33.5, 151.25, None)
        ));
        assert!(near(export("camera", None, None), Some(camera.into())));
        // Set here, over another tool's XMP: the worker leaves it be.
        assert!(near(
            export("ours-over-theirs", ours.map(Place::At), Some(&theirs)),
            ours
        ));
        // Withheld: neither the XMP's nor the camera's.
        assert_eq!(
            export("withheld", Some(Place::Withheld), Some(&theirs)),
            None
        );
    }

    /// `--xmp-sidecars`: the frame's `.xmp` is written with the sidecar
    /// that notes the export, as every sidecar write of the window's
    /// writes it; without it, none.
    #[test]
    fn the_xmp_follows_the_sidecar_as_the_window_writes_it() {
        let scratch = Scratch::new("xmp");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let mut sidecar = Sidecar::default();
        sidecar.meta.rating = 4;
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 0.1;
            sidecar.record(e);
        }
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let xmp = scratch.0.join("frame.xmp");
        let export = |xmp_sidecars: bool, out: &Path| {
            let req = Request {
                xmp_sidecars,
                ..to(&[&source], out)
            };
            run(plan(&req, &Shared::default(), None, None).unwrap(), lent()).code()
        };
        assert_eq!(export(false, &scratch.0.join("a.png")), WRITTEN);
        assert!(!xmp.exists(), "no .xmp unless asked");
        assert_eq!(export(true, &scratch.0.join("b.png")), WRITTEN);
        let written = std::fs::read_to_string(&xmp).expect("the .xmp is written");
        assert!(written.contains("Rating"), "{written}");
        assert!(
            Sidecar::load_as_file(&source)
                .unwrap()
                .unwrap()
                .xmp
                .is_some()
        );
    }

    /// A set's files, each written while the next frame develops, are
    /// the files each frame exported alone writes, to the byte but the
    /// moment of writing: in every format, the frames of other sizes and
    /// edits, the run counting all of them written.
    #[test]
    fn a_set_written_beside_its_develops_writes_each_frame_s_own_file() {
        let scratch = Scratch::new("overlap");
        let sizes = [(160, 120), (200, 132), (120, 90), (176, 120)];
        let sources: Vec<PathBuf> = sizes
            .iter()
            .enumerate()
            .map(|(i, &(w, h))| {
                let source = scratch.0.join(format!("frame{i}.dng"));
                dng(&source, w, h);
                source
            })
            .collect();
        let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
        // With the metadata the moment of writing is in every file; a
        // PNG's chunks carry it in their checksums too, so its files are
        // compared without any, to the byte.
        let formats = [
            export::Format::Jpeg,
            export::Format::Tiff,
            export::Format::Tiff8,
            export::Format::Png,
            export::Format::WebP,
            export::Format::JpegXl,
        ];
        for (format, metadata) in formats.into_iter().map(|f| (f, "None")).chain(
            formats
                .into_iter()
                .filter(|f| *f != export::Format::Png)
                .map(|f| (f, "All")),
        ) {
            let mut remembered = Shared::default();
            remembered.export.format = format.name().into();
            remembered.export.metadata = metadata.into();
            let into = scratch.folder(&format!("set-{format:?}-{metadata}"));
            let req = Request {
                overrides: Overrides {
                    exposure: Some(0.3),
                    ..Overrides::default()
                },
                no_sidecars: true,
                ..to(&refs, &into)
            };
            let planned = plan(&req, &remembered, None, None).unwrap();
            assert_eq!(planned.settings.format, format);
            let outs: Vec<PathBuf> = planned.frames.iter().map(|f| f.out.clone()).collect();
            let finished = run(planned, lent());
            assert!(finished.succeeded(), "{}", finished.line);
            assert_eq!(finished.tally.exported, sources.len(), "{format:?}");
            for (i, (source, set_file)) in sources.iter().zip(&outs).enumerate() {
                let alone = scratch.0.join(format!(
                    "alone{i}-{format:?}-{metadata}.{}",
                    format.extension()
                ));
                let one = Request {
                    overrides: req.overrides,
                    no_sidecars: true,
                    ..to(&[source], &alone)
                };
                let planned = plan(&one, &remembered, None, None).unwrap();
                assert!(run(planned, lent()).succeeded());
                let (a, b) = (
                    std::fs::read(&alone).unwrap(),
                    std::fs::read(set_file).unwrap(),
                );
                if metadata == "None" {
                    assert!(a == b, "{format:?} frame {i}: bytes differ");
                } else {
                    assert!(
                        differ_only_in_dates(&a, &b),
                        "{format:?} frame {i}: bytes differ outside the dates"
                    );
                }
            }
        }
    }

    /// The exit code: 0 when every frame went as its edit asked, 2 when
    /// every frame went but some without something their edit asked
    /// for, 1 when one did not go.
    #[test]
    fn the_exit_code_tells_written_from_left_out_from_failed() {
        let finished = |failed: usize, left_out: usize| Finished {
            tally: queue::Tally {
                exported: 2,
                failed: vec![("a".into(), "why".into()); failed],
                ..Default::default()
            },
            left_out,
            no_version: 0,
            line: String::new(),
        };
        assert_eq!(finished(0, 0).code(), 0);
        assert_eq!(finished(0, 1).code(), 2);
        // A folder's frames left out without the version.
        let without = Finished {
            no_version: 1,
            ..finished(0, 0)
        };
        assert_eq!(without.code(), 2);
        assert_eq!(finished(1, 1).code(), 1);
        assert_eq!(finished(1, 0).code(), 1);
    }

    /// An `.xmp` another tool changed since the sidecar last took its
    /// word (a rating, a turn) is read as an open reads it before the
    /// export is noted, so the `.xmp` written with the note says what
    /// the other tool said and not the `.gcd`'s stale word, and the
    /// `.gcd` takes it.
    #[test]
    fn an_xmp_another_tool_changed_is_taken_and_not_written_over() {
        let scratch = Scratch::new("xmp-changed");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let mut sidecar = Sidecar::default();
        sidecar.meta.rating = 2;
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 0.1;
            sidecar.record(e);
        }
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let xmp = scratch.0.join("frame.xmp");
        let export = |out: &Path| {
            let req = Request {
                xmp_sidecars: true,
                ..to(&[&source], out)
            };
            run(plan(&req, &Shared::default(), None, None).unwrap(), lent()).code()
        };
        assert_eq!(export(&scratch.0.join("a.png")), WRITTEN);
        let written = std::fs::read_to_string(&xmp).unwrap();
        // Another tool's edit: five stars, and the frame turned a
        // quarter clockwise (EXIF 6 over the file's own 1).
        let edited = written
            .replace(r#"xmp:Rating="2""#, r#"xmp:Rating="5""#)
            .replace("<xmp:Rating>2</xmp:Rating>", "<xmp:Rating>5</xmp:Rating>")
            .replace(r#"tiff:Orientation="1""#, r#"tiff:Orientation="6""#)
            .replace(
                "<tiff:Orientation>1</tiff:Orientation>",
                "<tiff:Orientation>6</tiff:Orientation>",
            );
        assert!(edited.contains("5") && edited.contains("6"), "{written}");
        assert_ne!(edited, written, "{written}");
        std::fs::write(&xmp, &edited).unwrap();

        assert_eq!(export(&scratch.0.join("b.png")), WRITTEN);
        let after = std::fs::read_to_string(&xmp).unwrap();
        let rating = |text: &str| {
            text.contains(r#"xmp:Rating="5""#) || text.contains("<xmp:Rating>5</xmp:Rating>")
        };
        let turned = |text: &str| {
            text.contains(r#"tiff:Orientation="6""#)
                || text.contains("<tiff:Orientation>6</tiff:Orientation>")
        };
        assert!(rating(&after), "the other tool's rating stands:\n{after}");
        assert!(turned(&after), "the other tool's turn stands:\n{after}");
        let kept = Sidecar::load_as_file(&source).unwrap().unwrap();
        assert_eq!(kept.meta.rating, 5, "the .gcd takes it");
        assert_eq!(kept.turn, 1, "and the turn");
        assert_eq!(kept.current_exports.len(), 2, "both exports noted");
    }

    /// A look the edit names that the look directory has not got is
    /// left out of the file as a missing model is, and counts the
    /// same: exit 2, so a parity run can trust 0. At no strength it
    /// changes nothing, and is not counted.
    #[test]
    fn a_look_this_machine_has_not_got_counts_as_left_out() {
        let scratch = Scratch::new("look");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let export = |strength: f32, out: &str| {
            let mut sidecar = Sidecar::default();
            {
                let mut e = sidecar.current().clone();
                {
                    e.look_lut.lut =
                        greycard_edit::look::LutChoice::Named("No such look anywhere".into())
                }
                sidecar.record(e);
            }
            {
                let mut e = sidecar.current().clone();
                e.look_lut.strength = strength;
                sidecar.record(e);
            }
            sidecar
                .save_unchecked(&source, greycard_edit::Placement::Beside)
                .unwrap();
            let out = scratch.0.join(out);
            let finished = run(
                plan(&to(&[&source], &out), &Shared::default(), None, None).unwrap(),
                lent(),
            );
            assert!(out.is_file());
            finished
        };
        let finished = export(1.0, "a.png");
        assert_eq!(finished.code(), LEFT_OUT, "{}", finished.line);
        assert!(finished.line.contains(MISSING), "{}", finished.line);
        assert_eq!(export(0.0, "b.png").code(), WRITTEN);
    }

    /// A stage that reads the frame's depth, on a machine without the
    /// Depth model: the command line warns and carries on, the file
    /// written without it and counted as left out, and nothing fetched.
    #[test]
    fn without_the_depth_model_the_command_line_writes_without_it() {
        let scratch = Scratch::new("depth");
        // A store of the test's own, empty: never the user's.
        let models = scratch.0.join("models");
        MODELS_BY_TEST.with(|m| *m.borrow_mut() = Some(greycard_ai::Store::at(&models)));
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let mut sidecar = Sidecar::default();
        let mut e = sidecar.current().clone();
        e.adjustments.push(greycard_edit::Adjustment {
            id: 9,
            name: crate::stages::DEPTH_PROBE.into(),
            ..Default::default()
        });
        sidecar.record(e);
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("out.png");
        let finished = run(
            plan(&to(&[&source], &out), &Shared::default(), None, None).unwrap(),
            lent(),
        );
        MODELS_BY_TEST.with(|m| *m.borrow_mut() = None);
        assert!(out.is_file());
        assert_eq!(finished.code(), LEFT_OUT, "{}", finished.line);
        assert!(finished.line.contains(MISSING), "{}", finished.line);
        assert!(!models.exists(), "nothing fetched");
    }

    /// `--preset` with `--version-name`: the preset goes on the version
    /// named, is exported under it, and version 0 gains no step.
    #[test]
    fn a_preset_at_start_lays_on_the_version_named() {
        let scratch = Scratch::new("version-preset");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let mut sidecar = Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = -0.3;
            sidecar.record(e);
        }
        let steps = sidecar.history.len();
        let id = sidecar.new_version(None, Some("Warm")).unwrap();
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let mut bright = Edit::default();
        bright.light.exposure = 1.1;
        let store = greycard_edit::preset::Store::at(scratch.0.join("presets"));
        store
            .save(&Preset::from_edit(
                "Bright",
                &bright,
                &[greycard_edit::Section::Light],
            ))
            .unwrap();
        let out = scratch.0.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let req = Request {
            version_name: Some("Warm".into()),
            preset: Some("Bright".into()),
            ..to(&[&source], &out)
        };
        let planned = plan(&req, &Shared::default(), Some(&store), None).unwrap();
        assert_eq!(
            planned.frames[0].edit.light.exposure, 1.1,
            "the preset, on the version"
        );
        let back = Sidecar::load_as_file(&source).unwrap().unwrap();
        assert_eq!(back.current().light.exposure, -0.3, "version 0 as it was");
        assert_eq!(back.history.len(), steps, "no step on version 0");
        let line = back.line(Some(&id)).unwrap();
        assert_eq!(line.current().light.exposure, 1.1);
        assert_eq!(line.current_label(), Some("Preset: Bright"));
    }

    /// The start of a raw with no edit is the settings', the default
    /// preset in it, as the window opens it: with sidecars or without,
    /// under a `--preset`'s step, and not over a recorded edit or a
    /// picture. The export of one leaves it unedited.
    #[test]
    fn an_unedited_raw_exports_from_the_default_preset() {
        use greycard_edit_io::on_disk::{Lift, fresh_sidecar_lifted};
        let scratch = Scratch::new("default-preset");
        let source = scratch.0.join("frame.dng");
        dng(&source, 96, 64);
        let store = greycard_edit::preset::Store::at(scratch.0.join("presets"));
        let mut soft = Edit {
            display_curve: DisplayCurve::Agx,
            ..Edit::default()
        };
        soft.light.tone.contrast = 1.3;
        let sections = [
            greycard_edit::Section::Light,
            greycard_edit::Section::DisplayCurve,
        ];
        let path = store
            .save(&Preset::from_edit("Soft", &soft, &sections))
            .unwrap();
        let mut warm = Edit::default();
        warm.grain.amount = 0.4;
        store
            .save(&Preset::from_edit(
                "Warm",
                &warm,
                &[greycard_edit::Section::Grain],
            ))
            .unwrap();
        let remembered = Shared {
            default_preset: store.key_of(&path).unwrap(),
            ..Shared::default()
        };
        // What the window's open holds for the frame.
        let fresh = remembered.fresh(Some(&store));
        let mut opens = fresh_sidecar_lifted(&source, &fresh, Lift::Read)
            .current()
            .clone();
        assert_eq!(opens.display_curve, DisplayCurve::Agx);
        let out = scratch.0.join("out");
        std::fs::create_dir_all(&out).unwrap();
        for no_sidecars in [true, false] {
            let req = Request {
                no_sidecars,
                ..to(&[&source], &out)
            };
            let planned = plan(&req, &remembered, Some(&store), None).unwrap();
            let mut edit = planned.frames[0].edit.clone();
            edit.noise.learned_strength = opens.noise.learned_strength;
            assert_eq!(edit, opens, "no sidecars: {no_sidecars}");
            let finished = run(planned, lent());
            assert!(finished.succeeded(), "{}", finished.line);
            assert_eq!(Sidecar::find(&source).is_some(), !no_sidecars);
        }
        // The export is noted, and nothing of the start is recorded.
        let kept = Sidecar::load_as_file(&source).unwrap().unwrap();
        assert!(kept.line.last_export.is_some() && !kept.line.recorded());
        assert!(!greycard_library::develop_marks(&kept, &source, None).0);
        greycard_core::testing::remove_dir_retry(&out);
        std::fs::remove_file(Sidecar::find(&source).unwrap()).unwrap();

        // `--preset` is a step over it.
        std::fs::create_dir_all(&out).unwrap();
        let req = Request {
            preset: Some("Warm".into()),
            ..to(&[&source], &out)
        };
        let planned = plan(&req, &remembered, Some(&store), None).unwrap();
        opens.grain = warm.grain;
        let mut edit = planned.frames[0].edit.clone();
        edit.noise.learned_strength = opens.noise.learned_strength;
        assert_eq!(edit, opens);

        // Edited, it is the frame's own whatever the settings say.
        let mut own = Sidecar::default();
        let mut brighter = Edit::default();
        brighter.light.exposure = 0.5;
        own.record(brighter.clone());
        own.save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let planned = plan(&to(&[&source], &out), &remembered, Some(&store), None).unwrap();
        assert_eq!(planned.frames[0].edit, brighter);
        // And a picture starts from its own.
        let picture = scratch.0.join("scan.png");
        image::RgbImage::new(16, 16).save(&picture).unwrap();
        let planned = plan(&to(&[&picture], &out), &remembered, Some(&store), None).unwrap();
        assert_eq!(planned.frames[0].edit, Edit::for_picture());
    }

    /// A Bayer frame on disk, `width` by `height`, with a lateral
    /// chromatic aberration for the CA to correct.
    fn mosaic(path: &Path, width: usize, height: usize) {
        use greycard_core::merge::{Noise, testing};
        let samples = testing::mosaic_of(width, height, 0.6, Noise::ASSUMED, 7, |x, y, c| {
            let (cx, cy) = (width as f32 / 2.0, height as f32 / 2.0);
            let scale = [1.004, 1.0, 0.996][c];
            let (sx, sy) = (cx + (x as f32 - cx) / scale, cy + (y as f32 - cy) / scale);
            testing::scene(sx as usize, sy as usize, c, width, height) * 0.3
                + 0.1 * ((sx * 0.21).sin() * (sy * 0.17).cos() + 1.0)
        });
        testing::write_dng(path, samples, width, height, (1, 100), "Mosaic");
    }

    /// The point of a device for the command line: on one machine, a
    /// mosaic exported with no window is the file the window writes
    /// of the frame it has open (its viewport's base reused, its CA
    /// and demosaic on the window's device), pixel for pixel; with no
    /// device lent (`--cpu`) the run says so, and its file is the CPU's,
    /// within the bound the GPU's demosaic is held to against it.
    #[test]
    fn a_mosaic_exports_alike_from_the_window_and_the_command_line() {
        exports_alike("mosaic", |_| {});
    }

    /// The same with the Detail section, the dehaze, and the sharpen
    /// on, which an export lent a device runs there too and reads back
    /// in full floats: the window's file is still the command line's,
    /// and both are the CPU's within the same bound.
    #[test]
    fn a_mosaic_with_detail_dehaze_and_sharpen_exports_alike() {
        exports_alike("mosaic-detail", |edit| {
            edit.detail.texture = 0.3;
            edit.detail.clarity = 0.4;
            edit.detail.structure = 0.2;
            edit.detail.dehaze = 0.25;
            edit.sharpen.iterations = 30;
        });
    }

    /// A mask over the whole frame whose Detail has a Sharpen, which
    /// reads the sharpen's delta, with the global sharpen on (the
    /// delta beside the sharpened picture) or off (the delta alone, the
    /// picture read back unsharpened): the window's file is still the
    /// command line's, and another file than the frame's without the
    /// mask, so the mask's Sharpen took.
    #[test]
    fn a_mask_s_sharpen_exports_alike_with_the_global_sharpen_on_and_off() {
        for global in [true, false] {
            let plain = exports_alike(
                if global {
                    "mask-sharpen-plain-on"
                } else {
                    "mask-sharpen-plain-off"
                },
                |edit| edit.sharpen.enabled = global,
            );
            let masked = exports_alike(
                if global {
                    "mask-sharpen-on"
                } else {
                    "mask-sharpen-off"
                },
                |edit| {
                    edit.sharpen.enabled = global;
                    let mut a = greycard_edit::Adjustment {
                        id: 1,
                        ..Default::default()
                    };
                    a.mask.components.push(greycard_edit::mask::Component {
                        shape: greycard_edit::mask::Shape::Linear {
                            from: [0.5, 10.0],
                            to: [0.5, 11.0],
                            curvature: 0.0,
                        },
                        ..Default::default()
                    });
                    a.look.detail.sharpen = 0.8;
                    edit.adjustments.push(a);
                },
            );
            assert!(
                masked != plain,
                "the mask's Sharpen changed nothing (global sharpen {global})"
            );
        }
    }

    /// A merged panorama's DNG, its transparency mask leaving filler at
    /// its lower corners and along its bottom, exports framed to the
    /// stitched area when no edit of ours crops it, nothing recorded for
    /// it; an edit with a crop of its own keeps it, here the whole
    /// frame, filler and all.
    #[test]
    fn a_panorama_with_a_mask_exports_its_stitched_area() {
        use greycard_core::testing::panorama::{Panorama, panorama_dng};
        let scratch = Scratch::new("pano-frame");
        let source = scratch.0.join("PANO.dng");
        std::fs::write(&source, panorama_dng(&Panorama::default())).unwrap();
        let export = |name: &str, crop: Option<greycard_edit::geometry::Crop>| {
            let out = scratch.0.join(name);
            let req = Request {
                no_sidecars: true,
                ..to(&[&source], &out)
            };
            let mut plan = plan(&req, &Shared::default(), None, None).unwrap();
            plan.frames
                .iter_mut()
                .for_each(|f| f.edit.geometry.crop = crop);
            let finished = run(plan, Err("--cpu".into()));
            assert!(finished.succeeded(), "{}", finished.line);
            image::open(&out).unwrap().to_rgb16().dimensions()
        };
        // The mask is opaque over 4..60 by 0..34 of the 64 by 40.
        assert_eq!(export("framed.tif", None), (56, 34));
        let whole = greycard_edit::geometry::Crop {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        assert_eq!(export("whole.tif", Some(whole)), (64, 40));
        assert!(Sidecar::find(&source).is_none(), "nothing written for it");
    }

    /// [`a_mosaic_exports_alike_from_the_window_and_the_command_line`]'s
    /// check, on the edit `with` makes of the frame's: the file's
    /// pixels, which both exports wrote.
    fn exports_alike(name: &str, with: impl Fn(&mut Edit)) -> Rgb16 {
        let on_device = match lent() {
            Ok(ctx) => {
                println!("{}", lent_line(&Ok(ctx)));
                true
            }
            Err(why) => {
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "no device for the export ({why}) and GREYCARD_REQUIRE_GPU is set"
                );
                false
            }
        };
        let scratch = Scratch::new(name);
        let source = scratch.0.join("frame.dng");
        mosaic(&source, 480, 320);
        let out = scratch.0.join("headless.tif");
        let req = Request {
            no_sidecars: true,
            ..to(&[&source], &out)
        };
        let remembered = Shared::default();
        let mut plan = plan(&req, &remembered, None, None).unwrap();
        plan.frames.iter_mut().for_each(|f| with(&mut f.edit));
        let window = queue::Frame {
            out: scratch.0.join("window.tif"),
            ..plan.frames[0].clone()
        };
        let settings = plan.settings.clone();
        let windowed = window_export(&window, settings).expect("the window wrote it");
        let finished = run(plan, lent());
        assert!(finished.succeeded(), "{}", finished.line);
        let pixels = |p: &Path| image::open(p).unwrap().to_rgb16();
        let (a, b) = (pixels(&windowed), pixels(&out));
        assert_eq!(a.dimensions(), b.dimensions());
        assert!(a == b, "the window's export and the command line's differ");

        let cpu_out = scratch.0.join("cpu.tif");
        let mut cpu_plan = super::plan(&to(&[&source], &cpu_out), &remembered, None, None).unwrap();
        cpu_plan.frames.iter_mut().for_each(|f| with(&mut f.edit));
        let none: Lent = Err("--cpu".into());
        assert_eq!(lent_line(&none), "export: on the CPU (--cpu)");
        let finished = run(cpu_plan, none);
        assert!(finished.succeeded(), "{}", finished.line);
        let c = pixels(&cpu_out);
        assert_eq!(a.dimensions(), c.dimensions());
        if !on_device {
            assert!(a == c);
            return a;
        }
        // The device ran: its demosaic is not the CPU's to the bit.
        assert!(a != c, "the device's export is the CPU's: did the GPU run?");
        // The GPU's demosaic against the CPU's, as the demosaic's own
        // real-frame test bounds it: no sample past a tenth of the
        // frame's largest value, and at most one in ten thousand past a
        // thousandth of it.
        let apart = Apart::of(&a, &c);
        println!("the device's export against the CPU's: {apart}");
        assert!(apart.most <= apart.largest / 10, "{apart}");
        assert!(apart.past * 10_000 <= apart.samples, "{apart}");
        a
    }

    type Rgb16 = image::ImageBuffer<image::Rgb<u16>, Vec<u16>>;

    /// How far a device's 16-bit file is from the CPU's: its largest
    /// difference, the CPU's largest value, and how many of its samples
    /// are past a thousandth of that.
    struct Apart {
        most: u16,
        largest: u16,
        past: usize,
        samples: usize,
    }

    impl Apart {
        fn of(device: &Rgb16, cpu: &Rgb16) -> Self {
            let largest = *cpu.as_raw().iter().max().unwrap();
            let mut most = 0;
            let mut past = 0;
            for (x, y) in device.as_raw().iter().zip(cpu.as_raw()) {
                let d = x.abs_diff(*y);
                most = most.max(d);
                past += usize::from(f64::from(d) > f64::from(largest) / 1000.0);
            }
            Self {
                most,
                largest,
                past,
                samples: cpu.as_raw().len(),
            }
        }
    }

    impl std::fmt::Display for Apart {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(
                f,
                "at most {} of {}, {} of {} past a thousandth",
                self.most, self.largest, self.past, self.samples
            )
        }
    }

    /// The device's export against the CPU's on every raw in the folder
    /// `GREYCARD_SAMPLES` names, with the sharpen off, with the frame's
    /// default edit (its sharpen on), and with the Detail section, the
    /// dehaze, and the sharpen on, in the
    /// measure and bound [`exports_alike`] holds a mosaic to. Nothing is
    /// read or written beside the raws.
    #[test]
    #[ignore = "reads the folder named by GREYCARD_SAMPLES"]
    fn the_device_s_export_against_the_cpu_s_on_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_SAMPLES").map(PathBuf::from) else {
            eprintln!("set GREYCARD_SAMPLES to a folder of raws");
            return;
        };
        let raw = greycard_core::decode::is_raw_path;
        let mut frames: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("read GREYCARD_SAMPLES")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && raw(p))
            .collect();
        frames.sort();
        assert!(!frames.is_empty(), "no raw in GREYCARD_SAMPLES");
        let scratch = Scratch::new("samples");
        let detail = |edit: &mut Edit| {
            edit.detail.texture = 0.3;
            edit.detail.clarity = 0.4;
            edit.detail.structure = 0.2;
            edit.detail.dehaze = 0.25;
            edit.sharpen.iterations = 30;
        };
        // The sharpen off: the CA, the demosaic, and the lens alone on
        // the device, as an export had them before the Detail section
        // and the sharpen joined them.
        let bare = |edit: &mut Edit| edit.sharpen.enabled = false;
        let plain = |_: &mut Edit| {};
        type With<'a> = &'a dyn Fn(&mut Edit);
        let edits: [(&str, With); 3] = [
            ("sharpen off", &bare),
            ("default", &plain),
            ("detail", &detail),
        ];
        for frame in &frames {
            let name = frame.file_name().unwrap().to_string_lossy().into_owned();
            for (what, with) in edits {
                let export = |lent: Lent, out: &Path| {
                    let req = Request {
                        no_sidecars: true,
                        ..to(&[frame.as_path()], out)
                    };
                    let mut plan = plan(&req, &Shared::default(), None, None).unwrap();
                    plan.frames.iter_mut().for_each(|f| with(&mut f.edit));
                    let started = std::time::Instant::now();
                    let finished = run(plan, lent);
                    assert!(finished.succeeded(), "{}", finished.line);
                    // A 45 MP file is past the reader's default limits.
                    let mut reader = image::ImageReader::open(out).unwrap();
                    reader.no_limits();
                    let pixels = reader.decode().unwrap().to_rgb16();
                    std::fs::remove_file(out).unwrap();
                    (pixels, started.elapsed().as_secs_f64())
                };
                let (device, on) = export(lent(), &scratch.0.join("device.tif"));
                let (cpu, off) = export(Err("--cpu".into()), &scratch.0.join("cpu.tif"));
                let apart = Apart::of(&device, &cpu);
                println!("{name} {what}: {apart} (device {on:.1} s, CPU {off:.1} s)");
                // The mosaic's bound, which the demosaic's own
                // real-frame test sets.
                assert!(apart.most <= apart.largest / 10, "{name} {what}: {apart}");
                assert!(
                    apart.past * 10_000 <= apart.samples,
                    "{name} {what}: {apart}"
                );
            }
        }
    }

    /// A sixteen-bit PNG, sRGB with no profile, of a soft gradient and a
    /// grey patch: a picture that is not a raw.
    fn png(path: &Path, width: u32, height: u32) {
        let px = image::ImageBuffer::from_fn(width, height, |x, y| {
            if x < width / 4 && y < height / 4 {
                image::Rgb([30000u16, 30000, 30000])
            } else {
                image::Rgb([
                    (x * 65535 / width) as u16,
                    (y * 65535 / height) as u16,
                    ((x + y) * 65535 / (width + height)) as u16,
                ])
            }
        });
        image::DynamicImage::ImageRgb16(px).save(path).unwrap();
    }

    /// A set of two frames at a small size under the sheet's Sharpen:
    /// the frame whose edit has an Output sharpen goes without the
    /// sheet's, to the bit of the set exported with the sheet's off,
    /// and the frame with none gets the sheet's, as before; the files'
    /// words say which each got.
    #[test]
    fn a_set_mixes_the_sheets_sharpen_by_each_frames_output_sharpen() {
        let scratch = Scratch::new("sheet-sharpen");
        let (a, b) = (scratch.0.join("a.png"), scratch.0.join("b.png"));
        for path in [&a, &b] {
            let px = image::ImageBuffer::from_fn(240, 160, |x, y| {
                let v = if (x / 7 + y / 11) % 2 == 0 {
                    14000
                } else {
                    42000
                };
                image::Rgb([v, v - 2000, v + 3000u16])
            });
            image::DynamicImage::ImageRgb16(px).save(path).unwrap();
        }
        let export_with = |sheet: export::Sharpen, out: &str| {
            let req = to(&[&a, &b], &scratch.folder(out));
            let mut plan = plan(&req, &Shared::default(), None, None).unwrap();
            plan.settings.long_edge = Some(96);
            plan.settings.sharpen = sheet;
            plan.frames[0].edit.output_sharpen.amount = 0.8;
            assert!(plan.frames[0].edit.output_sharpens());
            assert!(!plan.frames[1].edit.output_sharpens());
            let outs: Vec<PathBuf> = plan.frames.iter().map(|f| f.out.clone()).collect();
            let finished = run(plan, lent());
            assert!(finished.succeeded(), "{}", finished.line);
            outs
        };
        let standard = export_with(export::Sharpen::Standard, "standard");
        let off = export_with(export::Sharpen::Off, "off");
        let pixels = |p: &Path| image::open(p).unwrap().to_rgb16();
        assert!(
            pixels(&standard[0]) == pixels(&off[0]),
            "the frame with an Output sharpen goes without the sheet's"
        );
        assert!(
            pixels(&standard[1]) != pixels(&off[1]),
            "the frame with none gets the sheet's"
        );
        let says = |p: &Path, words: &[u8]| {
            std::fs::read(p)
                .unwrap()
                .windows(words.len())
                .any(|w| w == words)
        };
        assert!(!says(&standard[0], b"output sharpening Standard"));
        assert!(says(&standard[1], b"output sharpening Standard"));
    }

    /// The identity on a picture with a white balance offset: the
    /// window's export and the command line's are one file but for the
    /// moment of writing, and the offset reached both, the grey patch
    /// warmer than the picture at As shot makes it.
    #[test]
    fn a_pictures_offset_exports_alike_from_the_window_and_the_command_line() {
        let scratch = Scratch::new("picture-white");
        let source = scratch.0.join("frame.png");
        png(&source, 240, 160);
        let mut sidecar = Sidecar {
            line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
            ..Sidecar::default()
        };
        {
            let mut e = sidecar.current().clone();
            {
                e.white_balance = WhiteBalance::Offset {
                    mired: 40.0,
                    tint: 0.002,
                }
            }
            sidecar.record(e);
        }
        sidecar
            .save_unchecked(&source, greycard_edit::Placement::Beside)
            .unwrap();
        let out = scratch.0.join("headless.tif");
        let req = to(&[&source], &out);
        let remembered = Shared::default();
        let plan = plan(&req, &remembered, None, None).unwrap();
        assert_eq!(
            plan.frames[0].edit.white_balance,
            sidecar.current().white_balance
        );
        let window = queue::Frame {
            out: scratch.0.join("window.tif"),
            ..plan.frames[0].clone()
        };
        let settings = plan.settings.clone();
        let windowed = window_export(&window, settings.clone()).expect("the window wrote it");
        let finished = run(plan, lent());
        assert!(finished.succeeded(), "{}", finished.line);
        let (a, b) = (
            std::fs::read(&windowed).unwrap(),
            std::fs::read(&out).unwrap(),
        );
        let pixels = |p: &Path| image::open(p).unwrap().to_rgb16();
        assert!(pixels(&windowed) == pixels(&out), "the pixels differ");
        assert!(
            differ_only_in_dates(&a, &b),
            "bytes differ outside the dates"
        );

        // The same picture at As shot: the patch is grey there and warm
        // under the offset.
        let shot = queue::Frame {
            out: scratch.0.join("shot.tif"),
            edit: Edit::for_picture(),
            ..window.clone()
        };
        let shot = window_export(&shot, settings).expect("written");
        let at = |p: &Path| *pixels(p).get_pixel(10, 10);
        let (g, w) = (at(&shot), at(&out));
        assert!(g[0].abs_diff(g[2]) < 300, "{g:?}");
        assert!(w[0] > g[0] && w[2] < g[2], "{w:?} against {g:?}");
    }

    /// A frame whose sidecar will not read is not exported as if it had
    /// no edit: it fails by name, the run says so in its exit code, and
    /// the last good export under its name stays.
    #[test]
    fn a_frame_whose_sidecar_will_not_read_is_not_exported_undeveloped() {
        let scratch = Scratch::new("damaged-sidecar");
        let raw = scratch.0.join("a.dng");
        dng(&raw, 96, 64);
        std::fs::write(Sidecar::path_for(&raw), b"{\"current\": {").unwrap();
        let out = scratch.0.join("a.jpg");
        std::fs::write(&out, b"the last good export").unwrap();
        let req = Request {
            on_exists: Some(export::OnExists::Overwrite),
            ..to(&[&raw], &out)
        };
        let finished = run(plan(&req, &Shared::default(), None, None).unwrap(), lent());
        assert_eq!(finished.code(), FAILED, "{}", finished.line);
        assert_eq!(finished.line, "export failed: a.dng: sidecar unreadable");
        assert_eq!(std::fs::read(&out).unwrap(), b"the last good export");
        // In a set, the rest go, and the damaged one is the failure.
        let good = scratch.0.join("b.dng");
        dng(&good, 96, 64);
        let into = scratch.folder("out");
        std::fs::create_dir_all(&into).unwrap();
        let kept = into.join("a.jpg");
        std::fs::write(&kept, b"the last good export").unwrap();
        let req = Request {
            on_exists: Some(export::OnExists::Overwrite),
            ..to(&[&raw, &good], &into)
        };
        let finished = run(plan(&req, &Shared::default(), None, None).unwrap(), lent());
        assert_eq!(finished.code(), FAILED, "{}", finished.line);
        assert_eq!(finished.tally.exported, 1, "{}", finished.line);
        assert_eq!(finished.tally.failed.len(), 1, "{}", finished.line);
        // Named once, by its path.
        let said = format!("({}: sidecar unreadable)", raw.display());
        assert!(finished.line.contains(&said), "{}", finished.line);
        assert_eq!(finished.line.matches("a.dng").count(), 1);
        assert_eq!(std::fs::read(&kept).unwrap(), b"the last good export");
        assert!(into.join("b.jpg").is_file());
        // The damaged file is left for the user to mend.
        let gcd = std::fs::read(Sidecar::path_for(&raw)).unwrap();
        assert_eq!(gcd, b"{\"current\": {");
        // With sidecars off there is none to read, and it goes.
        let req = Request {
            no_sidecars: true,
            on_exists: Some(export::OnExists::Overwrite),
            ..to(&[&raw], &out)
        };
        let finished = run(plan(&req, &Shared::default(), None, None).unwrap(), lent());
        assert_eq!(finished.code(), WRITTEN, "{}", finished.line);
    }

    /// A frame moved while its sidecar could not follow, a Lightroom
    /// develop beside it: not exported as that develop, and no sidecar is
    /// written where its own edit is to go, which a later pass then brings.
    #[cfg(unix)]
    #[test]
    fn a_frame_whose_edit_is_still_to_follow_it_is_not_exported_without() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("owed-sidecar");
        let (from, into) = (scratch.folder("from"), scratch.folder("into"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&into).unwrap();
        let (old, raw) = (from.join("a.dng"), into.join("a.dng"));
        dng(&old, 96, 64);
        dng(&from.join("b.dng"), 80, 64);
        dng(&into.join("c.dng"), 64, 96);
        let mut sidecar = Sidecar::default();
        sidecar.meta.rating = 3;
        sidecar
            .save_unchecked(&old, greycard_edit::Placement::Folder)
            .unwrap();
        let hidden = into.join(greycard_edit::SIDECAR_FOLDER);
        std::fs::create_dir(&hidden).unwrap();
        let mode = |m| {
            std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(m)).unwrap();
        };
        let db = scratch.0.join("library.db");
        let mut library = greycard_library::Library::open(&db).unwrap();
        for folder in [&from, &into] {
            library.index_folder(folder, &mut |_| {}).unwrap();
        }
        std::fs::rename(&old, &raw).unwrap();
        mode(0o555);
        let refuses = std::fs::write(hidden.join("probe"), "").is_err();
        library.index_folder(&into, &mut |_| {}).unwrap();
        mode(0o755);
        // Run as root, the mode stops nothing, and there is nothing to test.
        if !refuses {
            return;
        }
        let develop = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
            xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description
            rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
            crs:Exposure2012="+1.00" crs:HasSettings="True"/></rdf:RDF></x:xmpmeta>"#;
        std::fs::write(into.join("a.xmp"), develop).unwrap();
        let export = |out: &str| {
            let req = to(&[&raw], &scratch.0.join(out));
            run(
                plan(&req, &Shared::default(), None, Some(db.clone())).unwrap(),
                lent(),
            )
        };
        let finished = export("a.jpg");
        assert_eq!(finished.code(), FAILED, "{}", finished.line);
        assert_eq!(finished.line, "export failed: a.dng: sidecar unreadable");
        assert!(Sidecar::find(&raw).is_none(), "written in its edit's place");
        // Its old folder there and the edit's own shut: it may be there.
        let old_hidden = from.join(greycard_edit::SIDECAR_FOLDER);
        let shut = |m| {
            std::fs::set_permissions(&old_hidden, std::fs::Permissions::from_mode(m)).unwrap();
        };
        shut(0o000);
        let finished = export("shut.jpg");
        shut(0o755);
        assert_eq!(finished.code(), FAILED, "{}", finished.line);
        // The old folder gone, or there and empty: nothing to wait for, and
        // a filter does not stop the run for it.
        let aside = scratch.0.join("aside");
        std::fs::rename(&from, &aside).unwrap();
        for out in ["gone.jpg", "empty.jpg"] {
            let req = Request {
                filter: Some("flag!=reject".into()),
                ..to(&[&raw], &scratch.0.join(out))
            };
            let planned = plan(&req, &Shared::default(), None, Some(db.clone())).unwrap();
            let finished = run(planned, lent());
            assert_eq!(finished.code(), WRITTEN, "{}", finished.line);
            std::fs::remove_file(Sidecar::find(&raw).unwrap()).unwrap();
            if out == "gone.jpg" {
                std::fs::create_dir(&from).unwrap();
            }
        }
        std::fs::remove_dir(&from).unwrap();
        std::fs::rename(&aside, &from).unwrap();
        // Its edit there, it goes.
        library.index_folder(&into, &mut |_| {}).unwrap();
        assert_eq!(Sidecar::load_as_file(&raw).unwrap().unwrap().meta.rating, 3);
        let finished = export("b.jpg");
        assert_eq!(finished.code(), WRITTEN, "{}", finished.line);
    }

    /// A frame whose sidecar cannot be looked for, its edit in a hidden
    /// folder that is shut, is not taken for one with none: it fails too,
    /// and its last good export stays. One that truly has none exports.
    #[cfg(unix)]
    #[test]
    fn a_frame_whose_sidecar_cannot_be_looked_for_is_not_exported_undeveloped() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("shut-sidecars");
        let raw = scratch.0.join("a.dng");
        dng(&raw, 96, 64);
        let mut sidecar = Sidecar::default();
        sidecar.meta.rating = 3;
        sidecar
            .save_unchecked(&raw, greycard_edit::Placement::Folder)
            .unwrap();
        let hidden = scratch.0.join(greycard_edit::SIDECAR_FOLDER);
        let mode = |m| {
            std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(m)).unwrap();
        };
        let out = scratch.0.join("a.jpg");
        std::fs::write(&out, b"the last good export").unwrap();
        let req = Request {
            on_exists: Some(export::OnExists::Overwrite),
            ..to(&[&raw], &out)
        };
        mode(0o000);
        let shut = std::fs::metadata(Sidecar::path_in(&raw, greycard_edit::Placement::Folder));
        let planned = plan(&req, &Shared::default(), None, None);
        mode(0o755);
        // Run as root, the mode stops nothing, and there is nothing to test.
        if shut.is_err() {
            let finished = run(planned.unwrap(), lent());
            assert_eq!(finished.code(), FAILED, "{}", finished.line);
            assert_eq!(finished.line, "export failed: a.dng: sidecar unreadable");
            assert_eq!(std::fs::read(&out).unwrap(), b"the last good export");
        }
        let bare = scratch.0.join("b.dng");
        dng(&bare, 96, 64);
        let planned = plan(
            &to(&[&bare], &scratch.0.join("b.jpg")),
            &Shared::default(),
            None,
            None,
        );
        let finished = run(planned.unwrap(), lent());
        assert_eq!(finished.code(), WRITTEN, "{}", finished.line);
    }

    /// A sidecar the look found and the read then did not is unread, not
    /// a frame with none.
    #[test]
    fn a_sidecar_found_and_then_missing_is_unread() {
        use greycard_edit_io::on_disk::Trouble;
        assert!(unread_of(true, Some(Trouble::Missing)).is_some());
        assert!(unread_of(false, Some(Trouble::Missing)).is_none());
        assert!(unread_of(true, None).is_none());
        assert!(unread_of(true, Some(Trouble::Unreadable("e".into()))).is_some());
    }
}
