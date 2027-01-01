//! The camera match's runner: the Look section's "Fit this camera's
//! look", driving `greycard-match` over the frames of each body and
//! picture style in a scope and writing one table per group into the
//! looks store.
//!
//! It lives in the engine and not beside the fit because the develop
//! it needs is the engine's: the export's own develop of a frame that
//! is not open ([`crate::worker::FrameDevelop`]), with the lens
//! corrections, the finish and the geometry exactly as an export has
//! them. `greycard-match` stays a crate of numbers with no develop in
//! it, and this module is the join: sample the frames, develop each at
//! the export's size, lay the camera's JPEG over it, take the block
//! pairs, solve the frame's exposure against the camera's and finish
//! it again until it sits there, then fit the shared model, hold each
//! frame out of it once for the error the sheet reports, and write it.
//!
//! A run develops under one display curve, the open picture's, and
//! every table it writes declares it in its header with the body it is
//! for, so the finish applies it only to a picture on that curve and
//! the look list can group it by body.
//!
//! A group with too few usable frames gets no table of its own. When
//! another body in the same run has the same maker and style with a
//! fit, the group borrows that table under its own name, the title
//! saying which body it was fitted on; otherwise it is skipped with
//! the reason.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_core::image::WorkingImage;
use greycard_edit::look::{Entry, FITTED_FOLDER, MadeFor, file_part, variant_stem};
use greycard_edit::{DisplayCurve, Edit};
use greycard_match::fit::{LutParams, leave_one_out};
use greycard_match::register::{NCC_MIN, register_through_grain};
use greycard_match::{FIT_VERSION, Model, Pairs, Picture};
use greycard_render::export;

#[cfg(test)]
mod cover;
#[cfg(test)]
mod sweep;

/// Frames a group is sampled down to.
pub const SAMPLE: usize = 40;
/// Usable frames a group needs for a table of its own; also the
/// number of fixed frames past which the frames with an adaptive
/// setting on are left out.
#[doc(hidden)]
pub const MIN_FRAMES: usize = 20;
/// Frames taken from every folder before the rest are spread through
/// the dates, so one long session does not fill the sample.
pub(crate) const PER_FOLDER: usize = 3;
/// The long edge each frame is developed at, the trial's.
pub(crate) const LONG_EDGE: u32 = 2048;
/// The exposure match stops when the pairs' median is this close to
/// the camera's, in stops, or after [`PASSES`] finishes.
pub(crate) const CONVERGED: f32 = 0.005;
pub(crate) const PASSES: usize = 8;
/// The exposure match's step: the local slope of the residual against
/// the offset is trusted between these (a curve from a quarter as
/// steep to four times as steep as a stop for a stop; the cameras'
/// measure about 1.5 to 1.9 against the develop), and no step is
/// longer than [`MAX_STEP`] stops.
pub(crate) const SLOPE_RANGE: (f32, f32) = (-4.0, -0.25);
pub(crate) const MAX_STEP: f32 = 1.0;

/// One frame of a group.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub path: PathBuf,
    /// `YYYY-MM-DD HH:MM:SS`, as the index keeps it.
    pub taken: Option<String>,
    pub lens: Option<String>,
    /// A fixed style with every adaptive setting off.
    pub fixed: bool,
    /// External JPEG beside `path` to match against instead of the
    /// raw's embedded JPEG (`None` for the embedded JPEG).
    pub jpeg: Option<PathBuf>,
    /// Capture lift from `jpeg`'s own maker notes (`None` for DR100 /
    /// 0 EV when `jpeg` is `Some`; ignored when `jpeg` is `None`,
    /// where the raw's own capture lift is used).
    pub lift: Option<f32>,
}

impl Frame {
    fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new(""))
    }
}

/// A body and a fixed picture style, and the frames of it in the scope.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// Make and model as the panel names them.
    pub camera: String,
    /// Make and model as the raw names them, which the table declares.
    pub make: String,
    pub model: String,
    /// The maker as the style reader names it.
    pub maker: String,
    /// The style's group key: the maker and the style.
    pub style: String,
    pub frames: Vec<Frame>,
    /// The look the group's table is written under, its folder
    /// included, when a refit named it: one the user renamed or moved,
    /// or one from before the names were the bodies' and the folder
    /// [`FITTED_FOLDER`]. None for a run of the match.
    pub look: Option<String>,
    /// True when this group was split out as a named camera recipe
    /// (e.g. Fujifilm DR100, DR200, or DR400 recipe with >= 20 frames),
    /// rather than a base picture style.
    pub recipe: bool,
}

impl Group {
    pub fn fixed(&self) -> usize {
        self.frames.iter().filter(|f| f.fixed).count()
    }

    /// The look the group makes: the one a refit named, its folder
    /// included, else the body and the style. Where it is kept is
    /// [`stored_name`].
    pub fn name(&self) -> String {
        self.look
            .clone()
            .unwrap_or_else(|| look_name(&self.camera, &self.maker, &self.style))
    }

    /// [`Group::name`] as the sheet and its lines say it, without a
    /// folder.
    pub fn label(&self) -> String {
        file_part(&self.name()).to_string()
    }

    /// The look's own name as the sheet and results say it, without a
    /// folder: the renamed look's name when [`stored_name`] resolves to
    /// one in `existing`, else [`Self::label`].
    pub fn label_in(&self, existing: &HashMap<String, Existing>) -> String {
        file_part(&stored_name(self, existing)).to_string()
    }

    /// Whether the store already holds a fitted table for this group
    /// (at its canonical path, at the top of the store, or under a
    /// unique renamed look matching its body and style).
    pub fn has_existing_fitted(&self, existing: &HashMap<String, Existing>) -> bool {
        let target = stored_name(self, existing);
        DisplayCurve::ALL.into_iter().any(|c| {
            matches!(
                existing.get(&variant_stem(&target, c)),
                Some(Existing::Fitted { .. })
            )
        })
    }

    /// Whether every frame the fit would develop is from one folder:
    /// one session, as a rule, whose light and lens are all the fit
    /// will see. A frame with a copy in another folder (a backup: the
    /// same file name, taken at the same time) counts in the first
    /// folder that holds it, so a shoot and its backup are one folder.
    pub fn one_folder(&self) -> bool {
        let mut first: HashMap<(&std::ffi::OsStr, &str), &Path> = HashMap::new();
        let mut frames: Vec<&Frame> = self.frames.iter().collect();
        frames.sort_by(|a, b| order(a, b));
        for f in &frames {
            if let (Some(name), Some(taken)) = (f.path.file_name(), f.taken.as_deref()) {
                first.entry((name, taken)).or_insert(f.folder());
            }
        }
        let sampled = sample(&self.frames, SAMPLE);
        let mut folders = sampled.iter().map(|f| {
            match (f.path.file_name(), f.taken.as_deref()) {
                (Some(name), Some(taken)) => first.get(&(name, taken)).copied(),
                _ => None,
            }
            .unwrap_or(f.folder())
        });
        match folders.next() {
            Some(one) => folders.all(|f| f == one),
            None => false,
        }
    }

    /// The frames left out of the sample for an adaptive setting:
    /// every one of them once the fixed frames are enough alone.
    pub fn left_out(&self) -> usize {
        if self.fixed() >= MIN_FRAMES {
            self.frames.len() - self.fixed()
        } else {
            0
        }
    }

    /// The frames the fit would develop.
    pub fn candidates(&self) -> usize {
        sample(&self.frames, SAMPLE).len()
    }
}

/// What the scope's groups and the index's state were found to be.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Survey {
    pub groups: Vec<Group>,
    /// Raws in the scope whose maker's tags the index has not read
    /// yet, which the next pass over their folders reads.
    pub unread: usize,
    /// Raws in the scope, read directly, with no fixed style: an
    /// adaptive style, a setting on that replaces the style or one not
    /// known, or a maker whose styles are not read.
    pub no_style: usize,
}

/// The groups the index holds under `roots`, or in the whole library.
pub fn survey_library(
    lib: &greycard_library::Library,
    roots: Option<&[PathBuf]>,
) -> greycard_library::Result<Survey> {
    let mut groups = Vec::new();
    for g in lib.style_groups(roots)? {
        let mut frames = Vec::new();
        let mut recipes = Vec::new();
        for f in lib.style_frames(&g, roots)? {
            recipes.push((f.recipe, f.lifted));
            frames.push(Frame {
                path: f.path,
                taken: f.taken,
                lens: f.lens,
                fixed: f.fixed,
                jpeg: None,
                lift: None,
            });
        }
        groups.push((
            Group {
                camera: g.camera,
                make: g.make,
                model: g.model,
                maker: g.maker,
                style: g.style,
                frames,
                look: None,
                recipe: false,
            },
            recipes,
        ));
    }
    Ok(Survey {
        groups: split_recipes(groups),
        unread: lib.styles_unread(roots)?,
        no_style: lib.styles_missing(roots)?,
    })
}

/// Raws a survey of the files reads at once. Over a share the latency
/// of each read, not the bandwidth, is what a survey waits on.
pub(crate) const SURVEY_THREADS: usize = 4;

/// What one raw's read gave the survey.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Surveyed {
    /// A fixed or adaptive style of a known maker, and the body.
    Styled {
        maker: String,
        /// The style's group key.
        key: String,
        exif: Box<greycard_library::Exif>,
        fixed: bool,
        recipe: Option<String>,
        /// True for a lifted Fujifilm frame (DR200/DR400): pools into
        /// its recipe group with `fixed = false` so DR100 frames are
        /// preferred when 20 or more exist.
        lifted: bool,
    },
    /// No style to group by, a merge of ours, or a file that would
    /// not read.
    NoStyle,
}

/// Whether `path` is a merge of ours, which the match never takes as
/// a pair: its brightness is no camera's, and its preview is our
/// rendering. Only a DNG is read, and only its first IFD; a merge
/// found is said in the log.
fn is_merge(path: &Path) -> bool {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dng"))
    {
        return false;
    }
    match greycard_core::decode::merge_tag_path(path) {
        Ok(Some(_)) => {
            tracing::info!(
                "{}: a merge, never a pair for the camera match",
                path.display()
            );
            true
        }
        Ok(None) => false,
        Err(e) => {
            tracing::warn!("{}: {e}", path.display());
            false
        }
    }
}

/// One raw's maker's tags and EXIF, the EXIF from the file's two ends;
/// a merge of ours refused before either and counted with the raws of
/// no style, as the index counts it (a merge's style is always bare).
fn read_raw(path: &Path) -> Surveyed {
    if is_merge(path) {
        return Surveyed::NoStyle;
    }
    let style = match greycard_core::decode::CameraStyle::read(path) {
        Ok(Some(style)) => style,
        Ok(None) => return Surveyed::NoStyle,
        Err(e) => {
            tracing::warn!("{}: the maker's tags: {e}", path.display());
            return Surveyed::NoStyle;
        }
    };
    let Some(key) = style.group_key() else {
        return Surveyed::NoStyle;
    };
    match greycard_core::decode::probe_ends_path(path) {
        Ok(probe) => Surveyed::Styled {
            maker: style.maker.name().to_string(),
            key,
            exif: Box::new(greycard_library::Exif::from_probe(&probe)),
            fixed: style.is_fixed(),
            recipe: style.recipe,
            lifted: probe.exposure_lift.is_some_and(|v| v != 0.0),
        },
        Err(e) => {
            tracing::warn!("{}: {e}", path.display());
            Surveyed::NoStyle
        }
    }
}

/// Whether `jpeg_path` is a non-hidden `.jpg`/`.jpeg` in the same
/// folder as a Fujifilm `.raf` at `raw_path` whose stem matches
/// `raw_path`'s stem directly (`DSCF0001.JPG`) or with a separator
/// suffix (`DSCF0001_CN.JPG`, `DSCF0001-1.JPG`, `DSCF0001 (1).JPG`,
/// `DSCF0001(1).JPG`), avoiding false prefix matches (`IMG_1` vs
/// `IMG_10`).
pub fn is_paired_jpeg(raw_path: &Path, jpeg_path: &Path) -> bool {
    if raw_path.parent() != jpeg_path.parent()
        || greycard_core::decode::is_hidden(raw_path)
        || greycard_core::decode::is_hidden(jpeg_path)
    {
        return false;
    }
    let is_raf = raw_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("raf"));
    let is_jpg = jpeg_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    if !is_raf || !is_jpg {
        return false;
    }
    let (Some(raw_stem), Some(jpg_stem)) = (
        raw_path.file_stem().and_then(|s| s.to_str()),
        jpeg_path.file_stem().and_then(|s| s.to_str()),
    ) else {
        return false;
    };
    if raw_stem.is_empty()
        || jpg_stem.len() < raw_stem.len()
        || !jpg_stem.is_char_boundary(raw_stem.len())
    {
        return false;
    }
    let (head, tail) = jpg_stem.split_at(raw_stem.len());
    head.eq_ignore_ascii_case(raw_stem)
        && (tail.is_empty() || matches!(tail.as_bytes()[0], b'_' | b'-' | b' ' | b'('))
}

/// Every candidate lowercase `.raf` stem that a lowercase JPEG stem
/// could pair with, the longest first: itself, then every non-empty
/// prefix immediately before an ASCII separator (`_`, `-`, `' '`,
/// `'('`).
fn paired_raw_stems(jpg_stem_lower: &str) -> impl Iterator<Item = &str> {
    let prefixes = jpg_stem_lower
        .bytes()
        .enumerate()
        .rev()
        .filter(|&(i, b)| i > 0 && matches!(b, b'_' | b'-' | b' ' | b'('))
        .map(|(i, _)| &jpg_stem_lower[..i]);
    std::iter::once(jpg_stem_lower).chain(prefixes)
}

fn is_jpg_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
}

fn is_raf_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("raf"))
}

/// Whether `entries` contains any non-hidden `.jpg`/`.jpeg` paired with
/// a non-hidden `.raf` in the same folder, in `O(N + M)` time.
pub fn has_paired_jpeg(entries: &[PathBuf]) -> bool {
    let mut raf_stems: HashSet<(Option<&Path>, String)> = HashSet::new();
    for p in entries {
        if !greycard_core::decode::is_hidden(p)
            && is_raf_path(p)
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            && !stem.is_empty()
        {
            raf_stems.insert((p.parent(), stem.to_ascii_lowercase()));
        }
    }
    if raf_stems.is_empty() {
        return false;
    }
    for p in entries {
        if !greycard_core::decode::is_hidden(p)
            && is_jpg_path(p)
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            && !stem.is_empty()
        {
            let lower = stem.to_ascii_lowercase();
            let parent = p.parent();
            if paired_raw_stems(&lower).any(|cand| raf_stems.contains(&(parent, cand.to_string())))
            {
                return true;
            }
        }
    }
    false
}

/// Group all sibling JPEGs paired with each Fujifilm `.raf` index in
/// `raws` in `O(N + M)` time, preserving `raws` and `jpegs` order. A
/// JPEG is of the raw with the longest stem that pairs with it, and of
/// no other: `trip_2.jpg` of `trip_2.RAF`, not of `trip.RAF` too. Where
/// that raw is not in `raw_meta`, it is of none.
fn paired_jpegs_by_raw<'a>(
    raws: &[&'a PathBuf],
    raw_meta: &HashMap<usize, greycard_library::Exif>,
    jpegs: &[&'a PathBuf],
) -> Vec<(usize, Vec<&'a PathBuf>)> {
    let mut raf_index: HashMap<(Option<&Path>, String), Vec<usize>> = HashMap::new();
    for (i, raw) in raws.iter().enumerate() {
        if !is_raf_path(raw) {
            continue;
        }
        if let Some(stem) = raw.file_stem().and_then(|s| s.to_str())
            && !stem.is_empty()
        {
            raf_index
                .entry((raw.parent(), stem.to_ascii_lowercase()))
                .or_default()
                .push(i);
        }
    }
    if raf_index.is_empty() {
        return Vec::new();
    }
    let mut by_raw: BTreeMap<usize, Vec<&'a PathBuf>> = BTreeMap::new();
    for &jpg in jpegs {
        let Some(stem) = jpg.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem.is_empty() {
            continue;
        }
        let lower = stem.to_ascii_lowercase();
        let parent = jpg.parent();
        let longest = paired_raw_stems(&lower)
            .find_map(|cand| raf_index.get(&(parent, cand.to_string())))
            .into_iter()
            .flatten();
        for &raw_i in longest.filter(|i| raw_meta.contains_key(i)) {
            by_raw.entry(raw_i).or_default().push(jpg);
        }
    }
    by_raw.into_iter().collect()
}

/// One external JPEG beside a Fujifilm raw, validated against the raw's
/// embedded JPEG.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExternalRead {
    pub(crate) key: String,
    pub(crate) fixed: bool,
    pub(crate) recipe: Option<String>,
    pub(crate) lift: Option<f32>,
}

fn read_external_jpegs_for_raw(raw_path: &Path, jpegs: &[&PathBuf]) -> Vec<Option<ExternalRead>> {
    let raw_ref = match greycard_core::decode::read_fujifilm_raw_ref(raw_path) {
        Ok(Some(r)) => r,
        Ok(None) => return vec![None; jpegs.len()],
        Err(e) => {
            tracing::warn!("{}: raw reference tags: {e}", raw_path.display());
            return vec![None; jpegs.len()];
        }
    };
    jpegs
        .iter()
        .map(|jpg| {
            match greycard_core::decode::read_fujifilm_external_jpeg_with_ref(&raw_ref, jpg) {
                Ok(Some(ext)) => {
                    let key = ext.style.group_key()?;
                    Some(ExternalRead {
                        key,
                        fixed: ext.style.is_fixed(),
                        recipe: ext.style.recipe,
                        lift: greycard_edit::baseline::lift(ext.lift),
                    })
                }
                Ok(None) => None,
                Err(e) => {
                    tracing::warn!("{}: external JPEG maker's tags: {e}", jpg.display());
                    None
                }
            }
        })
        .collect()
}

/// The groups of `files`, read from the files themselves: the maker's
/// tags and the EXIF of each raw, plus any valid maker-rendered
/// external JPEGs sitting beside Fujifilm raws in the same folder. For
/// a folder the index does not cover. `progress` hears the raws read
/// and of how many, then those with JPEGs beside them counted on from
/// there, from the survey's threads. Once `stop` is set no raw is begun,
/// and what was read is what comes back: a survey the sheet has moved
/// on from does not go on reading a share beside the one that replaced
/// it.
pub fn survey_files(
    files: &[PathBuf],
    progress: &(dyn Fn(usize, usize) + Sync),
    stop: &AtomicBool,
) -> Survey {
    survey_with_external_batch(
        files,
        &read_raw,
        &read_external_jpegs_for_raw,
        progress,
        stop,
    )
}

/// [`survey_files`] for the files of a `folder` whose raws the index
/// has all read: each raw's style and body are the index's, so the only
/// files opened are the raws with a JPEG beside them, and those JPEGs.
pub fn survey_indexed(
    lib: &greycard_library::Library,
    folder: &Path,
    files: &[PathBuf],
    progress: &(dyn Fn(usize, usize) + Sync),
    stop: &AtomicBool,
) -> greycard_library::Result<Survey> {
    let roots = [folder.to_path_buf()];
    let mut known = HashMap::new();
    for g in lib.style_groups(Some(&roots))? {
        for f in lib.style_frames(&g, Some(&roots))? {
            known.insert(f.path.clone(), indexed_raw(&g, f));
        }
    }
    Ok(survey_with_external_batch(
        files,
        &|p: &Path| known.get(p).cloned().unwrap_or(Surveyed::NoStyle),
        &read_external_jpegs_for_raw,
        progress,
        stop,
    ))
}

/// What [`read_raw`] would give of the index's frame `f`, of group `g`.
fn indexed_raw(g: &greycard_library::StyleGroup, f: greycard_library::StyleFrame) -> Surveyed {
    Surveyed::Styled {
        maker: g.maker.clone(),
        key: g.style.clone(),
        exif: Box::new(greycard_library::Exif {
            camera: g.camera.clone(),
            make: g.make.clone(),
            model: g.model.clone(),
            taken: f.taken,
            lens: f.lens,
            ..Default::default()
        }),
        fixed: f.fixed,
        recipe: f.recipe,
        lifted: f.lifted,
    }
}

/// [`survey_files`] with the read of a raw given (no external JPEGs).
#[cfg(test)]
pub(crate) fn survey_with(
    files: &[PathBuf],
    read: &(dyn Fn(&Path) -> Surveyed + Sync),
    progress: &(dyn Fn(usize, usize) + Sync),
    stop: &AtomicBool,
) -> Survey {
    survey_with_external_batch(
        files,
        read,
        &|_, jpegs| vec![None; jpegs.len()],
        progress,
        stop,
    )
}

/// [`survey_files`] with both raw and per-JPEG external readers given.
#[cfg(test)]
pub(crate) fn survey_with_external(
    files: &[PathBuf],
    read: &(dyn Fn(&Path) -> Surveyed + Sync),
    read_ext: &(dyn Fn(&Path, &Path) -> Option<ExternalRead> + Sync),
    progress: &(dyn Fn(usize, usize) + Sync),
    stop: &AtomicBool,
) -> Survey {
    survey_with_external_batch(
        files,
        read,
        &|raw, jpegs| jpegs.iter().map(|jpg| read_ext(raw, jpg)).collect(),
        progress,
        stop,
    )
}

type ExternalBatchReader<'a> = dyn Fn(&Path, &[&PathBuf]) -> Vec<Option<ExternalRead>> + Sync + 'a;

/// [`survey_files`] with both raw and per-raw external-JPEG batch
/// readers given: [`SURVEY_THREADS`] at a time on threads of the
/// survey's own, which end with it. No pool outlives a survey: tests
/// run them by the hundred, and a pool kept for each is what ran macOS
/// out of threads.
fn survey_with_external_batch(
    files: &[PathBuf],
    read: &(dyn Fn(&Path) -> Surveyed + Sync),
    read_ext_batch: &ExternalBatchReader<'_>,
    progress: &(dyn Fn(usize, usize) + Sync),
    stop: &AtomicBool,
) -> Survey {
    use std::sync::atomic::AtomicUsize;
    let raws: Vec<&PathBuf> = files
        .iter()
        .filter(|p| greycard_core::decode::is_raw_path(p) && !greycard_core::decode::is_hidden(p))
        .collect();
    let jpegs: Vec<&PathBuf> = files
        .iter()
        .filter(|p| !greycard_core::decode::is_hidden(p) && is_jpg_path(p))
        .collect();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let mut reads: Vec<(usize, Surveyed)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..SURVEY_THREADS.min(raws.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        if stop.load(Ordering::Relaxed) {
                            return out;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = raws.get(i) else {
                            return out;
                        };
                        out.push((i, read(path)));
                        progress(done.fetch_add(1, Ordering::Relaxed) + 1, raws.len());
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    // In the files' order, as one thread would have read them.
    reads.sort_by_key(|(i, _)| *i);
    let mut by_key: BTreeMap<(String, String), RecipeGroup> = BTreeMap::new();
    let mut no_style = 0;
    // Per-raw deduplication: one raw contributes at most once per
    // `(group_key, recipe)`, with the embedded JPEG winning ties.
    let mut seen_per_raw: HashSet<(PathBuf, String, Option<String>)> = HashSet::new();
    let mut raw_meta: HashMap<usize, greycard_library::Exif> = HashMap::new();
    for (i, r) in reads {
        let Surveyed::Styled {
            maker,
            key,
            exif,
            fixed,
            recipe,
            lifted,
        } = r
        else {
            no_style += 1;
            continue;
        };
        let exif = *exif;
        let raw_path = raws[i].clone();
        seen_per_raw.insert((raw_path.clone(), key.clone(), recipe.clone()));
        if !jpegs.is_empty() && maker == "Fujifilm" {
            raw_meta.insert(i, exif.clone());
        }
        let entry = by_key
            // Sony's JPEG says SONY where its raw says Sony (issue 225):
            // one body however its name is cased.
            .entry((exif.camera.to_lowercase(), key.clone()))
            .or_insert_with(|| {
                (
                    Group {
                        camera: exif.camera.clone(),
                        make: exif.make.clone(),
                        model: exif.model.clone(),
                        maker,
                        style: key,
                        frames: Vec::new(),
                        look: None,
                        recipe: false,
                    },
                    Vec::new(),
                )
            });
        entry.0.frames.push(Frame {
            path: raw_path,
            taken: exif.taken,
            lens: exif.lens,
            fixed,
            jpeg: None,
            lift: None,
        });
        entry.1.push((recipe, lifted));
    }
    // Pair external JPEGs beside Fujifilm raws in the same folder,
    // parsing each raw's reference header once across all its JPEGs.
    if !raw_meta.is_empty() && !stop.load(Ordering::Relaxed) {
        let grouped = paired_jpegs_by_raw(&raws, &raw_meta, &jpegs);
        let next_ext = AtomicUsize::new(0);
        let mut ext_batches: Vec<(usize, usize, Vec<Option<ExternalRead>>)> =
            std::thread::scope(|s| {
                let workers: Vec<_> = (0..SURVEY_THREADS.min(grouped.len()))
                    .map(|_| {
                        s.spawn(|| {
                            let mut out = Vec::new();
                            loop {
                                if stop.load(Ordering::Relaxed) {
                                    return out;
                                }
                                let idx = next_ext.fetch_add(1, Ordering::Relaxed);
                                let Some((raw_i, jpgs)) = grouped.get(idx) else {
                                    return out;
                                };
                                out.push((idx, *raw_i, read_ext_batch(raws[*raw_i], jpgs)));
                                progress(
                                    done.fetch_add(1, Ordering::Relaxed) + 1,
                                    raws.len() + grouped.len(),
                                );
                            }
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                    .collect()
            });
        ext_batches.sort_by_key(|(idx, _, _)| *idx);
        for (idx, raw_i, reads_for_raw) in ext_batches {
            let jpgs = &grouped[idx].1;
            for (jpg, ext) in jpgs.iter().zip(reads_for_raw) {
                let Some(ext) = ext else {
                    continue;
                };
                let raw_path = raws[raw_i].clone();
                if !seen_per_raw.insert((raw_path.clone(), ext.key.clone(), ext.recipe.clone())) {
                    continue;
                }
                let exif = &raw_meta[&raw_i];
                let entry = by_key
                    .entry((exif.camera.to_lowercase(), ext.key.clone()))
                    .or_insert_with(|| {
                        (
                            Group {
                                camera: exif.camera.clone(),
                                make: exif.make.clone(),
                                model: exif.model.clone(),
                                maker: "Fujifilm".into(),
                                style: ext.key.clone(),
                                frames: Vec::new(),
                                look: None,
                                recipe: false,
                            },
                            Vec::new(),
                        )
                    });
                let lifted = ext.lift.is_some_and(|v| v != 0.0);
                entry.0.frames.push(Frame {
                    path: raw_path,
                    taken: exif.taken.clone(),
                    lens: exif.lens.clone(),
                    fixed: ext.fixed,
                    jpeg: Some((*jpg).clone()),
                    lift: ext.lift,
                });
                entry.1.push((ext.recipe, lifted));
            }
        }
    }
    let mut groups = split_recipes(by_key.into_values().collect());
    for g in &mut groups {
        g.frames.sort_by(order);
    }
    Survey {
        groups,
        unread: 0,
        no_style,
    }
}

type RecipeGroup = (Group, Vec<(Option<String>, bool)>);

/// Split any deterministic recipe (DR100, or lifted DR200/DR400) that
/// has at least [`MIN_FRAMES`] frames out of its base group into its
/// own group, named `"{style}, {recipe}"`. Inside the recipe group,
/// DR100 frames are marked `fixed = true` and lifted DR200/DR400 frames
/// stay `fixed = false`, so [`sample`] prefers DR100 when at least
/// [`MIN_FRAMES`] exist and fills from lifted frames of that same
/// recipe otherwise. Neutral frames and recipes with fewer than
/// [`MIN_FRAMES`] frames stay in the base group (which is dropped if
/// nothing remains in it).
fn split_recipes(groups: Vec<RecipeGroup>) -> Vec<Group> {
    let mut out = Vec::new();
    for (mut base, recipes) in groups {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for (r, _) in &recipes {
            if let Some(r) = r {
                *counts.entry(r.clone()).or_insert(0) += 1;
            }
        }
        let mut by_recipe: BTreeMap<String, Vec<Frame>> = BTreeMap::new();
        let mut kept_tagged: Vec<(bool, bool, Frame)> = Vec::new();
        let frames = std::mem::take(&mut base.frames);
        for (mut frame, (recipe, lifted)) in frames.into_iter().zip(recipes) {
            if let Some(ref r) = recipe
                && counts.get(r.as_str()).copied().unwrap_or(0) >= MIN_FRAMES
            {
                frame.fixed = !lifted;
                by_recipe.entry(r.clone()).or_default().push(frame);
            } else {
                kept_tagged.push((frame.jpeg.is_some(), recipe.is_some(), frame));
            }
        }
        // One raw contributes at most once to the base group, even when
        // multiple `< MIN_FRAMES` external recipes remain unsplit. Prefer
        // embedded over external, and neutral over an unsplit recipe.
        kept_tagged.sort_by_key(|(is_ext, has_recipe, _)| (*is_ext, *has_recipe));
        let mut seen_base: HashSet<PathBuf> = HashSet::new();
        let kept: Vec<Frame> = kept_tagged
            .into_iter()
            .filter_map(|(_, _, f)| seen_base.insert(f.path.clone()).then_some(f))
            .collect();
        if !kept.is_empty() {
            out.push(Group {
                frames: kept,
                ..base.clone()
            });
        }
        for (r, mut frames) in by_recipe {
            frames.sort_by(order);
            out.push(Group {
                style: format!("{}, {r}", base.style),
                frames,
                recipe: true,
                ..base.clone()
            });
        }
    }
    out
}

/// By date taken, then path; a frame with no date first.
fn order(a: &Frame, b: &Frame) -> std::cmp::Ordering {
    (&a.taken, &a.path).cmp(&(&b.taken, &b.path))
}

/// `m` indices spread evenly through `0..n`, each in the middle of
/// its share; all of them when `m >= n`.
pub(crate) fn evenly(n: usize, m: usize) -> Vec<usize> {
    if m >= n {
        return (0..n).collect();
    }
    (0..m).map(|k| (2 * k + 1) * n / (2 * m)).collect()
}

/// About `want` of `frames`, spread across folders and dates: the
/// fixed frames alone when there are [`MIN_FRAMES`] of them, else
/// every fixed frame and the rest from the frames with an adaptive
/// setting on. By date taken.
pub(crate) fn sample(frames: &[Frame], want: usize) -> Vec<Frame> {
    let mut all: Vec<&Frame> = frames.iter().collect();
    all.sort_by(|a, b| order(a, b));
    let (fixed, adaptive): (Vec<&Frame>, Vec<&Frame>) = all.into_iter().partition(|f| f.fixed);
    let mut chosen = if fixed.len() >= MIN_FRAMES {
        spread(&fixed, want)
    } else {
        let mut chosen = spread(&fixed, want);
        chosen.extend(spread(&adaptive, want.saturating_sub(chosen.len())));
        chosen
    };
    chosen.sort_by(|a, b| order(a, b));
    chosen.into_iter().cloned().collect()
}

/// `want` more of a group's `frames` for a fit short of usable ones,
/// none of them `tried`: drawn from the frames the sample draws from
/// (the fixed ones alone when there are [`MIN_FRAMES`] of them) by the
/// sample's own rule, so the draws reach the folders and dates the
/// tried frames left.
pub(crate) fn draw_more(frames: &[Frame], tried: &[Frame], want: usize) -> Vec<Frame> {
    if want == 0 {
        return Vec::new();
    }
    let enough_fixed = frames.iter().filter(|f| f.fixed).count() >= MIN_FRAMES;
    let tried: BTreeSet<&Path> = tried.iter().map(|f| f.path.as_path()).collect();
    let rest: Vec<Frame> = frames
        .iter()
        .filter(|f| (f.fixed || !enough_fixed) && !tried.contains(f.path.as_path()))
        .cloned()
        .collect();
    sample(&rest, want)
}

/// Frames a group's fit develops at most: its sample, and the draws
/// that stand in for sampled frames that did not register.
pub(crate) const MAX_TRIED: usize = 2 * SAMPLE;

/// How many more frames a fit draws once the `tried` frames it has
/// developed gave `kept` usable ones: the shortfall from
/// [`MIN_FRAMES`], within [`MAX_TRIED`]; none when the share that
/// registered so far would not make up the shortfall in what the bound
/// leaves, so a group that does not register is not developed twice.
pub(crate) fn to_draw(tried: usize, kept: usize) -> usize {
    let room = MAX_TRIED.saturating_sub(tried);
    if kept >= MIN_FRAMES || kept + kept * room / tried.max(1) < MIN_FRAMES {
        return 0;
    }
    (MIN_FRAMES - kept).min(room)
}

/// `want` of `frames` (sorted by date): a few from every folder
/// first, as many as fit, then the rest evenly through the dates.
fn spread<'a>(frames: &[&'a Frame], want: usize) -> Vec<&'a Frame> {
    if frames.len() <= want {
        return frames.to_vec();
    }
    let mut folders: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for (i, f) in frames.iter().enumerate() {
        folders.entry(f.folder()).or_default().push(i);
    }
    let per = PER_FOLDER.min(want / folders.len().max(1));
    let mut chosen: BTreeSet<usize> = BTreeSet::new();
    for idx in folders.values() {
        chosen.extend(evenly(idx.len(), per).into_iter().map(|k| idx[k]));
    }
    let rest: Vec<usize> = (0..frames.len()).filter(|i| !chosen.contains(i)).collect();
    let left = want.saturating_sub(chosen.len());
    chosen.extend(evenly(rest.len(), left).into_iter().map(|k| rest[k]));
    chosen.into_iter().map(|i| frames[i]).collect()
}

/// A look's name for a body and a style: the camera as the panel names
/// it and the style without the maker said twice, "Canon EOS R6m2
/// Faithful", made safe as a file name in the store. A maker with one
/// rendering keys its group by its name alone, so its look is the
/// camera's name alone, "Hasselblad X2D 100C".
pub(crate) fn look_name(camera: &str, maker: &str, style: &str) -> String {
    let says_maker = camera.to_lowercase().starts_with(&maker.to_lowercase()) && !maker.is_empty();
    let bare = style
        .strip_prefix(maker)
        .map(str::trim_start)
        .filter(|_| says_maker);
    sanitize(&match bare {
        Some("") => camera.to_string(),
        Some(word) => format!("{camera} {word}"),
        None => format!("{camera} {style}"),
    })
}

/// A name as a file name the look store takes: no separator, nothing a
/// file system refuses, no `..`, spaces collapsed, never empty.
pub(crate) fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut out = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    while out.contains("..") {
        out = out.replace("..", ".");
    }
    let out = out.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    if out.is_empty() {
        "Camera look".to_string()
    } else {
        out
    }
}

/// What the run will do with each group, before it runs: fit one with
/// enough frames, borrow for one without from a body in the run with
/// the same maker and style that has them, skip the rest.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// With the warning when it replaces a table it would otherwise
    /// have left alone.
    Fit {
        replaces: Option<String>,
    },
    /// From the body named, the group at `donor` in the run.
    Borrow {
        from: String,
        donor: usize,
        replaces: Option<String>,
    },
    /// A group the user did not choose that a chosen group borrows
    /// from: its frames are developed and a table fitted in memory for
    /// the borrower, and nothing of its own is written.
    Donor,
    Skip(String),
}

impl Plan {
    pub(crate) fn is_fit(&self) -> bool {
        matches!(self, Plan::Fit { .. })
    }
}

/// Why a group the user unchecked is left alone.
pub const NOT_CHOSEN: &str = "not chosen";
/// Why a group whose frames are all from one folder gets no table in
/// the library.
#[doc(hidden)]
pub const ONE_FOLDER: &str = "all from one folder, so the fit would be narrow";

/// What a run is over. In the library a group whose sample is all
/// from one folder gets no table ([`ONE_FOLDER`]); a folder the user
/// chose is one folder on purpose, and fits with a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    Library,
    Folder,
}
/// Why a fitted table is not written: what it does to the greys
/// ([`greycard_match::grey`]).
pub(crate) const TINTS_GREYS: &str = "refused: the fit would tint greys it never saw";

/// A table already in the store under a group's name.
#[derive(Debug, Clone, PartialEq)]
pub enum Existing {
    /// Written by the camera match: the body it was fitted on, the
    /// frames the fit used where the table says, the display curve it
    /// was fitted under, and which fit wrote it
    /// ([`greycard_edit::look::fit_version`]; 1 before tables said).
    Fitted {
        on: String,
        frames: Option<usize>,
        made_for: MadeFor,
        fit: u32,
        /// The `(body, style)` the table declares it is for (with
        /// `body` as [`greycard_core::raw::camera_name`]), when present
        /// in the header.
        group: Option<(String, String)>,
    },
    /// Anything else: a table the user put there.
    Own,
}

/// The tables in the store and its subfolders by path without the
/// extension, as the match would find them: a look's per-channel table
/// under its name, another curve's under
/// [`greycard_edit::look::variant_stem`]. One that will not read is the
/// user's, and left alone as theirs is.
///
/// A table the match wrote carries its line, and says the body it was
/// fitted on and its frames in its header; one from before the header
/// said them says them in its title, which is read when the header
/// does not. A table without the line is the user's, whatever its
/// title says.
pub fn existing_in(store: &Path) -> HashMap<String, Existing> {
    let (entries, files) = greycard_edit_io::looks::walk_in(store);
    existing_of(&entries, &files)
}

/// [`existing_in`] from a walk of the store already made: nothing is
/// looked at on disk.
pub fn existing_of(
    entries: &[Entry],
    files: &[greycard_edit_io::looks::File],
) -> HashMap<String, Existing> {
    let by_path: HashMap<&Path, &Entry> = entries.iter().map(|e| (e.path.as_path(), e)).collect();
    files
        .iter()
        .map(|f| {
            let found = by_path
                .get(f.path.as_path())
                .map_or(Existing::Own, |e| existing(e.title.as_deref(), &e.comments));
            (f.name.clone(), found)
        })
        .collect()
}

fn existing(title: Option<&str>, comments: &[String]) -> Existing {
    use greycard_core::lut::declared;
    use greycard_edit::look::key;
    let from_title = title.and_then(greycard_edit::look::parse_fitted);
    let marked = greycard_edit::look::is_fitted(comments);
    let on = declared(comments, key::FITTED_ON)
        .filter(|_| marked)
        .or(from_title.map(|(on, _)| on));
    let frames = declared(comments, key::FRAMES)
        .filter(|_| marked)
        .and_then(|n| n.parse().ok())
        .or(from_title.and_then(|(_, n)| n));
    let make = declared(comments, key::MAKE).unwrap_or_default();
    let model = declared(comments, key::MODEL).unwrap_or_default();
    let group = (!(make.is_empty() && model.is_empty()))
        .then(|| greycard_core::raw::camera_name(make, model))
        .zip(declared(comments, key::STYLE).map(str::to_string));
    match on.filter(|_| marked) {
        Some(on) => Existing::Fitted {
            on: on.to_string(),
            frames,
            made_for: MadeFor::read(comments),
            fit: greycard_edit::look::fit_version(comments).unwrap_or(1),
            group,
        },
        None => Existing::Own,
    }
}

/// The look's base name from a store stem, stripping the curve suffix
/// (`.agx`, etc.) when the table declares a non-default display curve.
fn base_look_name<'a>(stem: &'a str, made_for: &MadeFor) -> &'a str {
    match made_for {
        MadeFor::Curve(c) if *c != DisplayCurve::Channels => {
            stem.strip_suffix(&format!(".{}", c.key())).unwrap_or(stem)
        }
        _ => stem,
    }
}

/// Where the look of `g` is kept, as the store names it: where a refit
/// asked; else in [`FITTED_FOLDER`], unless the match's tables for it
/// are at the top of the store (where it wrote every look before that
/// folder was) or the user renamed the look (found by its declared
/// `make`, `model`, and `style` header lines), and there are none at
/// the canonical path in the folder. Those are fitted again where they
/// are, so the edits that name them take the new fit and a custom name
/// survives refits.
pub fn stored_name(g: &Group, existing: &HashMap<String, Existing>) -> String {
    if let Some(look) = &g.look {
        return look.clone();
    }
    let bare = g.name();
    let in_folder = format!("{FITTED_FOLDER}/{bare}");
    let fitted = |name: &str| {
        DisplayCurve::ALL.into_iter().any(|c| {
            matches!(
                existing.get(&variant_stem(name, c)),
                Some(Existing::Fitted { .. })
            )
        })
    };
    if fitted(&bare) && !fitted(&in_folder) {
        return bare;
    }
    if !fitted(&in_folder) {
        let mut matches = std::collections::BTreeSet::new();
        for (stem, entry) in existing {
            if let Existing::Fitted {
                made_for,
                group: Some((body, style)),
                ..
            } = entry
                && body.eq_ignore_ascii_case(&g.camera)
                && style == &g.style
            {
                matches.insert(base_look_name(stem, made_for).to_string());
            }
        }
        // Only reuse when one distinct look matches; if two looks
        // declare the same body and style (e.g. a kept copy or a
        // half-finished rename), fall back to the group's own name.
        if matches.len() == 1
            && let Some(found) = matches.into_iter().next()
        {
            return found;
        }
    }
    in_folder
}

/// Whether a table for `camera`, fitted under `curve`, may be written
/// over what is in the store where it would go (its look's table for
/// that curve; another curve's is never where it would go): a fit of
/// this body's own replaces a fit of this body from no more frames, or
/// from any number when an earlier fit wrote it ([`FIT_VERSION`]),
/// and anything written by a borrow or on another body; a borrow never
/// replaces a fit of this body itself; nothing replaces a table the
/// match did not write, or one that declares another curve. With
/// `replace` each refusal is a replacement with a warning instead.
/// `Ok` carries that warning, `Err` the reason to leave the table
/// alone.
pub(crate) fn may_write(
    existing: Option<&Existing>,
    camera: &str,
    borrow: bool,
    frames: usize,
    curve: DisplayCurve,
    replace: bool,
) -> Result<Option<String>, String> {
    let refused = match existing {
        None => return Ok(None),
        Some(Existing::Fitted { made_for, .. }) if !made_for.applies(curve) => {
            let under = made_for.phrase().unwrap_or_default();
            (
                format!("the table there was fitted under {under}"),
                format!("replaces a table fitted under {under}"),
            )
        }
        Some(Existing::Own) => (
            "a table of that name that the camera match did not write is there".to_string(),
            "replaces a table of that name the camera match did not write".to_string(),
        ),
        Some(Existing::Fitted { on, .. }) if on == camera && borrow => (
            "the table there was fitted on this body itself, and a borrowed one does not \
             replace it"
                .to_string(),
            "replaces the table fitted on this body itself with a borrowed one".to_string(),
        ),
        Some(Existing::Fitted { fit, .. }) if *fit < FIT_VERSION => return Ok(None),
        Some(Existing::Fitted {
            on,
            frames: Some(m),
            ..
        }) if on == camera && frames < *m => (
            format!("the table there was fitted on this body from {m} frames, more than {frames}"),
            format!("replaces a table fitted on this body from {m} frames"),
        ),
        Some(Existing::Fitted { .. }) => return Ok(None),
    };
    if replace {
        Ok(Some(refused.1))
    } else {
        Err(format!("{}; left alone", refused.0))
    }
}

/// The plan for every group against the tables in the store, every
/// group chosen: [`plan_chosen`].
#[cfg(test)]
pub(crate) fn plan(
    groups: &[Group],
    existing: &HashMap<String, Existing>,
    curve: DisplayCurve,
    replace: bool,
) -> Vec<Plan> {
    plan_chosen(
        groups,
        existing,
        curve,
        replace,
        &vec![true; groups.len()],
        Scope::Library,
    )
}

/// The plan for every group against the tables in the store, `chosen`
/// saying which groups the user wants fitted (one flag a group; a
/// missing flag is a yes), over `scope`. The groups with enough frames fit; for each
/// style, the one of those with the most frames in the run (the
/// first, on a tie) is the donor a body without enough borrows from,
/// and the run uses the same one.
///
/// A group that is not chosen is skipped as a small one is: never
/// developed for itself, never written. The donor is chosen on merit
/// among every group that could fit, chosen or not, so unchecking a
/// body does not move a borrower to another donor; when a chosen group
/// borrows from one that is not chosen, that group is [`Plan::Donor`]:
/// its frames are read and a table fitted in memory for the borrower,
/// and its own table is not written.
pub fn plan_chosen(
    groups: &[Group],
    existing: &HashMap<String, Existing>,
    curve: DisplayCurve,
    replace: bool,
    chosen: &[bool],
    scope: Scope,
) -> Vec<Plan> {
    let is_chosen = |i: usize| chosen.get(i).copied().unwrap_or(true);
    let mut plans: Vec<Plan> = groups
        .iter()
        .map(|g| {
            let n = g.candidates();
            if n < MIN_FRAMES {
                return Plan::Skip(too_few(n));
            }
            if scope == Scope::Library && g.one_folder() {
                return Plan::Skip(ONE_FOLDER.to_string());
            }
            let at = existing.get(&variant_stem(&stored_name(g, existing), curve));
            match may_write(at, &g.camera, false, n, curve, replace) {
                Ok(replaces) => Plan::Fit { replaces },
                Err(why) => Plan::Skip(why),
            }
        })
        .collect();
    let mut donors: HashMap<&str, usize> = HashMap::new();
    for (i, g) in groups.iter().enumerate() {
        if !plans[i].is_fit() {
            continue;
        }
        let better = match donors.get(g.style.as_str()) {
            Some(&d) => g.frames.len() > groups[d].frames.len(),
            None => true,
        };
        if better {
            donors.insert(&g.style, i);
        }
    }
    let mut needed: Vec<usize> = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        if g.candidates() >= MIN_FRAMES || !is_chosen(i) {
            continue;
        }
        let Some(&donor) = donors.get(g.style.as_str()) else {
            continue;
        };
        if groups[donor].camera == g.camera {
            continue;
        }
        let at = existing.get(&variant_stem(&stored_name(g, existing), curve));
        plans[i] = match may_write(at, &g.camera, true, 0, curve, replace) {
            Ok(replaces) => {
                needed.push(donor);
                Plan::Borrow {
                    from: groups[donor].camera.clone(),
                    donor,
                    replaces,
                }
            }
            Err(why) => Plan::Skip(why),
        };
    }
    for (i, p) in plans.iter_mut().enumerate() {
        if is_chosen(i) {
            continue;
        }
        *p = if needed.contains(&i) {
            Plan::Donor
        } else {
            Plan::Skip(NOT_CHOSEN.to_string())
        };
    }
    plans
}

/// Whether `g` is the group that makes the look named `name`, whose
/// tables are `tables`: the group's own name is the look's, or the name
/// one of its tables' titles gives before "(fitted on", or a table
/// declares the group's body and style. So a renamed look is still
/// found by its header or its title, and a table whose body cannot be
/// read is found by nothing.
fn makes(g: &Group, name: &str, tables: &[&Entry]) -> bool {
    use greycard_core::lut::declared;
    use greycard_edit::look::key;
    let own = g.name();
    own == file_part(name)
        || tables.iter().any(|e| {
            let titled = e
                .title
                .as_deref()
                .and_then(|t| t.rsplit_once(" (fitted on "))
                .is_some_and(|(n, _)| n == own);
            let declared_body = e
                .declared_body()
                .is_some_and(|b| b.eq_ignore_ascii_case(&g.camera));
            let declared_style = declared(&e.comments, key::STYLE) == Some(g.style.as_str());
            e.is_fitted() && (titled || (declared_body && declared_style))
        })
}

/// The groups a refit of the look named `name` (its tables `tables`)
/// runs over: the group that makes it ([`makes`]) when it has the
/// frames for a fit of its own; else that group and the donor a borrow
/// would take, the body of the same style with the most frames that
/// has enough (the plan's rule), since a borrowed table is refit by
/// fitting its donor again. The look's group writes under the look's
/// own name, so a renamed look gets its table for the curve beside the
/// one it has. None when no group in the scope makes that look.
pub fn refit_groups(groups: &[Group], name: &str, tables: &[&Entry]) -> Option<Vec<Group>> {
    let target = groups.iter().position(|g| makes(g, name, tables))?;
    let mut g = groups[target].clone();
    g.look = Some(name.to_string());
    if g.candidates() >= MIN_FRAMES {
        return Some(vec![g]);
    }
    let mut donor: Option<usize> = None;
    for (i, d) in groups.iter().enumerate() {
        if i == target || d.style != g.style || d.camera == g.camera || d.candidates() < MIN_FRAMES
        {
            continue;
        }
        if donor.is_none_or(|k| d.frames.len() > groups[k].frames.len()) {
            donor = Some(i);
        }
    }
    Some(match donor {
        Some(d) => vec![groups[d].clone(), g],
        None => vec![g],
    })
}

/// Why a group of `n` frames is not fitted, before any is developed.
fn too_few(n: usize) -> String {
    format!(
        "{n} frame{}, under the {MIN_FRAMES} a fit needs",
        if n == 1 { "" } else { "s" }
    )
}

/// Why a group whose frames were developed is not fitted.
fn under(n: usize) -> String {
    format!(
        "{n} usable frame{}, under the {MIN_FRAMES} a fit needs",
        if n == 1 { "" } else { "s" }
    )
}

/// Where a run is, and each group's result as it lands.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// `index` of `of` frames of the group named developed, from none
    /// (the group's start) up to all.
    Frame {
        group: String,
        index: usize,
        of: usize,
        /// Frames developed so far across every group, of `total` the
        /// run will develop: the whole run's bar, full at its end.
        done: usize,
        total: usize,
    },
    /// The run's total came down (a borrower whose donor was not
    /// fitted is not developed): the bar alone, no words.
    Bar {
        done: usize,
        total: usize,
    },
    /// The fit of the group named, `done` of its `of` held-out fits
    /// finished (the fit proper reports nothing as it runs).
    Fit {
        group: String,
        done: usize,
        of: usize,
    },
    Done(GroupResult),
}

/// What became of one group.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupResult {
    pub camera: String,
    /// The maker as the style reader names it.
    pub maker: String,
    pub style: String,
    /// The look's name, without the folder it is kept in.
    pub name: String,
    pub outcome: Outcome,
    /// Frames developed and not used, and why.
    pub dropped: Vec<(PathBuf, String)>,
    /// Frames not sampled for an adaptive setting on.
    pub left_out: usize,
    /// The camera's vignetting against the lens profile's, per lens.
    pub radial: Vec<RadialLine>,
    /// Every frame from one folder: a folder's run fits it, with a note.
    pub one_folder: bool,
    /// The warning when the table written replaced one the match would
    /// otherwise have left alone.
    pub replaced: Option<String>,
    /// A fitted or borrowed look's table written in [`FITTED_FOLDER`].
    pub in_fitted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Fitted {
        frames: usize,
        /// Mean ΔE in Oklab over every kept block, fitted on all.
        fitted: f32,
        /// The mean over every frame, each held out of its own fit, of
        /// the frame's mean ΔE.
        held_out: Option<f32>,
    },
    Borrowed {
        from: String,
        /// The borrowed table's mean ΔE on this body's frames, where
        /// any were developed.
        measured: Option<f32>,
    },
    Skipped(String),
    /// Fitted and not written, and why ([`TINTS_GREYS`]).
    Refused(String),
    Failed(String),
    Canceled,
}

/// The lightness the look leaves, corner minus center, in Oklab, on
/// one lens: positive where the develop is lighter in the corners than
/// the camera's JPEG.
#[derive(Debug, Clone, PartialEq)]
pub struct RadialLine {
    pub lens: String,
    pub corner_minus_center: f32,
    pub frames: usize,
}

impl GroupResult {
    /// One line for the sheet.
    pub fn line(&self) -> String {
        let mut out = match &self.outcome {
            Outcome::Fitted {
                frames,
                fitted,
                held_out,
            } => match held_out {
                Some(h) => format!(
                    "{}: fitted on {frames} frames, ΔE {h:.3} held out over every frame \
                     ({fitted:.3} fitted)",
                    self.name
                ),
                None => format!("{}: fitted on {frames} frames, ΔE {fitted:.3}", self.name),
            },
            Outcome::Borrowed { from, measured } => match measured {
                Some(m) => format!(
                    "{}: borrowed, fitted on {from}; ΔE {m:.3} on this body's frames",
                    self.name
                ),
                None => format!("{}: borrowed, fitted on {from}", self.name),
            },
            Outcome::Skipped(why) => match style_word(self) {
                "" => format!("{}: skipped, {why}", self.camera),
                word => format!("{} {word}: skipped, {why}", self.camera),
            },
            Outcome::Refused(why) => format!("{}: {why}", self.name),
            Outcome::Failed(why) => format!("{}: not written, {why}", self.name),
            Outcome::Canceled => format!("{}: canceled", self.name),
        };
        if self.left_out > 0 {
            out.push_str(&format!(
                "; {} left out with an adaptive setting on",
                self.left_out
            ));
        }
        if !self.dropped.is_empty() {
            out.push_str(&format!("; {} frames did not register", self.dropped.len()));
        }
        if self.one_folder && matches!(self.outcome, Outcome::Fitted { .. }) {
            out.push_str("; all from one folder, so a narrow fit");
        }
        if let Some(warning) = &self.replaced {
            out.push_str(&format!("; {warning}"));
        }
        for r in &self.radial {
            out.push_str(&format!(
                "\n    {}: corner minus center {:+.3} over {} frames",
                r.lens, r.corner_minus_center, r.frames
            ));
        }
        out
    }
}

/// The style of a result's group without its maker: empty for a maker
/// with one rendering, whose key is its name alone.
fn style_word(r: &GroupResult) -> &str {
    r.style
        .strip_prefix(r.maker.as_str())
        .map_or(r.style.as_str(), str::trim_start)
}

/// One frame's block pairs, finished at the camera's exposure.
struct Kept {
    pairs: Pairs,
    lens: Option<String>,
}

/// The export settings a frame is developed under for the fit: a
/// 16-bit sRGB picture at [`LONG_EDGE`], no output sharpening, no
/// mark.
pub(crate) fn settings() -> export::Settings {
    export::Settings {
        format: export::Format::Tiff,
        long_edge: Some(LONG_EDGE),
        space: export::Space::Srgb.into(),
        sharpen: export::Sharpen::Off,
        metadata: export::Metadata::None,
        watermark: None,
        ..Default::default()
    }
}

/// A rendered picture as the fit reads one: encoded sRGB in floats.
pub(crate) fn picture_of(rendered: &export::Rendered) -> Picture {
    let (w, h) = (rendered.width as usize, rendered.height as usize);
    let data = match &rendered.pixels {
        export::Pixels::Sixteen(p) => p
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&c| c.map(|v| v as f32 / 65535.0))
            .collect(),
        export::Pixels::Eight(p) => p
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&c| c.map(|v| v as f32 / 255.0))
            .collect(),
    };
    Picture::new(w, h, data)
}

/// The camera's own JPEG in the raw, turned by its orientation as the
/// develop is.
pub(crate) fn camera_jpeg(path: &Path) -> Result<Picture, String> {
    let (rgb, orientation) = greycard_core::decode::preview_path(path)
        .map_err(|e| e.to_string())?
        .ok_or("the file carries no camera JPEG")?;
    orient_rgb(
        rgb.width() as usize,
        rgb.height() as usize,
        rgb.as_raw(),
        orientation,
    )
}

/// The target JPEG for `frame`: its external JPEG beside the raw when
/// set, else the camera's own JPEG embedded in the raw.
fn camera_jpeg_for(frame: &Frame) -> Result<Picture, String> {
    match &frame.jpeg {
        Some(path) => {
            let (rgb, orientation) =
                greycard_core::decode::jpeg_preview_path(path, Some(LONG_EDGE))
                    .map_err(|e| e.to_string())?;
            orient_rgb(
                rgb.width() as usize,
                rgb.height() as usize,
                rgb.as_raw(),
                orientation,
            )
        }
        None => camera_jpeg(&frame.path),
    }
}

fn orient_rgb(
    w: usize,
    h: usize,
    raw: &[u8],
    orientation: greycard_core::raw::Orientation,
) -> Result<Picture, String> {
    let data = raw.iter().map(|&v| v as f32 / 255.0).collect();
    let turned = greycard_core::develop::orient(
        WorkingImage {
            width: w,
            height: h,
            data,
        },
        orientation,
    );
    let data = turned.data.as_chunks::<3>().0.to_vec();
    Ok(Picture::new(turned.width, turned.height, data))
}

/// The edit a frame is developed under for the fit: the default, on
/// the run's display curve, with capture sharpening off (the fit
/// downscales to [`LONG_EDGE`] and averages flat blocks, where capture
/// sharpening adds CPU cost without changing the color table). Before
/// tables declared their curve this was the default edit alone, so
/// every table fitted then was fitted under per channel whatever the
/// open picture was on; before fit 3 (`greycard_match::FIT_VERSION`)
/// the finish clamped per channel where it now has the gamut op.
pub(crate) fn fit_edit(curve: DisplayCurve) -> Edit {
    Edit {
        display_curve: curve,
        sharpen: greycard_edit::Sharpen {
            enabled: false,
            ..greycard_edit::Sharpen::default()
        },
        ..Edit::default()
    }
}

/// A frame developed, its JPEG laid over it, and its pairs taken again
/// at the exposure the camera's JPEG sits at.
///
/// The frame is developed under [`fit_edit`] on `curve`: the table is
/// fitted on what that curve renders, so it is that curve's table and
/// is declared as such.
#[cfg(test)]
fn measure(
    frame: &Frame,
    curve: DisplayCurve,
    lenses: Option<&greycard_lens::Database>,
) -> Result<Kept, String> {
    let mut developed =
        crate::worker::FrameDevelop::develop(&frame.path, &fit_edit(curve), lenses)?;
    // Downscale once in linear light before the registration and
    // exposure-matching passes, instead of repeating the full-size
    // resize inside every finish().
    developed.fit_long_edge(LONG_EDGE);
    measure_developed(frame, &mut developed, curve)
}

fn measure_developed(
    frame: &Frame,
    developed: &mut crate::worker::FrameDevelop,
    curve: DisplayCurve,
) -> Result<Kept, String> {
    let jpeg = camera_jpeg_for(frame)?;
    let lift = if frame.jpeg.is_some() {
        frame.lift
    } else {
        developed.lift()
    };
    let laid = lay_with_lift(developed, &jpeg, curve, lift)?;
    let m = matched_with_lift(developed, &laid, curve, lift)?;
    let reg = laid.reg;
    let e = m.exposure;
    let ended = if e.lost {
        ", stopped where a step left no block"
    } else if e.residual.abs() > CONVERGED {
        ", stopped at the cap"
    } else {
        ""
    };
    let via = frame
        .jpeg
        .as_ref()
        .map(|p| format!(" (JPEG {})", p.display()))
        .unwrap_or_default();
    tracing::info!(
        "camera match {}{via}: scale {:.4}, shift ({:+.1}, {:+.1}), correlation {:.3}, \
         {} of {} blocks, {:+.2} stops ({:+.3} off after {} finishes{ended})",
        frame.path.display(),
        reg.scale,
        reg.dy,
        reg.dx,
        reg.ncc,
        m.pairs.pairs.len(),
        m.pairs.total,
        e.offset,
        e.residual,
        e.passes,
    );
    Ok(Kept {
        pairs: m.pairs,
        lens: frame.lens.clone(),
    })
}

/// The camera's JPEG laid over a frame finished under `curve` at the
/// fit's edit: the registration, the JPEG warped onto the render's
/// grid, which of its pixels the JPEG reaches, and the block pairs at
/// the develop's own exposure. The exposure moves no pixel, so the
/// registration holds for every finish of the same develop.
pub(crate) struct Laid {
    pub(crate) reg: greycard_match::Registration,
    laid: Picture,
    coverage: greycard_match::Plane,
    pub(crate) first: Pairs,
}

/// [`fit_edit`] carrying `lift`, so a lifted frame (such as Fujifilm
/// DR200/DR400 or D-Range Priority, or a lowered-DR external JPEG)
/// finishes against the same lifted baseline and display white that the
/// target JPEG was rendered with.
fn fit_edit_with_lift(curve: DisplayCurve, lift: Option<f32>) -> Edit {
    Edit {
        lift,
        ..fit_edit(curve)
    }
}

#[cfg(test)]
fn fit_edit_for(developed: &crate::worker::FrameDevelop, curve: DisplayCurve) -> Edit {
    fit_edit_with_lift(curve, developed.lift())
}

/// Lay `jpeg` over `developed` finished under `curve`; an error when
/// the two are not the same picture.
pub(crate) fn lay(
    developed: &mut crate::worker::FrameDevelop,
    jpeg: &Picture,
    curve: DisplayCurve,
) -> Result<Laid, String> {
    let lift = developed.lift();
    lay_with_lift(developed, jpeg, curve, lift)
}

fn lay_with_lift(
    developed: &mut crate::worker::FrameDevelop,
    jpeg: &Picture,
    curve: DisplayCurve,
    lift: Option<f32>,
) -> Result<Laid, String> {
    let edit = fit_edit_with_lift(curve, lift);
    let render = developed
        .finish(&edit, &settings())
        .map_err(|e| e.to_string())?;
    let render = picture_of(&render);
    let reg = register_through_grain(&render, jpeg);
    if reg.ncc < NCC_MIN {
        return Err(format!(
            "the camera's JPEG does not lay over the develop (correlation {:.2})",
            reg.ncc
        ));
    }
    let (w, h) = (render.width, render.height);
    let laid = jpeg.warp_to(w, h, reg.scale, reg.dy, reg.dx);
    let coverage = jpeg.coverage(w, h, reg.scale, reg.dy, reg.dx);
    let first = greycard_match::pairs::pairs(&render, &laid, &coverage);
    Ok(Laid {
        reg,
        laid,
        coverage,
        first,
    })
}

/// The block pairs of `developed` finished under `curve` with
/// `offset` stops on the Exposure slider, against the JPEG `laid`
/// holds.
#[cfg(test)]
fn pairs_at(
    developed: &mut crate::worker::FrameDevelop,
    laid: &Laid,
    curve: DisplayCurve,
    offset: f32,
) -> Pairs {
    let lift = developed.lift();
    pairs_at_with_lift(developed, laid, curve, lift, offset)
}

fn pairs_at_with_lift(
    developed: &mut crate::worker::FrameDevelop,
    laid: &Laid,
    curve: DisplayCurve,
    lift: Option<f32>,
    offset: f32,
) -> Pairs {
    let mut at = fit_edit_with_lift(curve, lift);
    at.light.exposure += offset;
    pairs_under(developed, laid, &at)
}

/// The block pairs of `developed` finished under `edit` against the
/// JPEG `laid` holds: [`pairs_at_with_lift`] for an edit other than the fit's,
/// such as one carrying a look. The registration holds for any edit
/// that moves no pixel. A finish refused leaves no block, as a step
/// that leaves none does.
pub(crate) fn pairs_under(
    developed: &mut crate::worker::FrameDevelop,
    laid: &Laid,
    edit: &Edit,
) -> Pairs {
    match developed.finish(edit, &settings()) {
        Ok(render) => {
            greycard_match::pairs::pairs(&picture_of(&render), &laid.laid, &laid.coverage)
        }
        Err(e) => {
            tracing::warn!("the camera match's finish: {e}");
            Pairs {
                pairs: Vec::new(),
                rows: 0,
                cols: 0,
                total: 0,
            }
        }
    }
}

/// A frame's exposure matched to the camera's: the first pass, and
/// where the iteration from it ended with the pairs the fit takes.
pub(crate) struct Matched {
    /// The offset solved once on the first pairs, in stops.
    pub(crate) once: f32,
    /// What that pass leaves: the pairs' median at `once`, in stops,
    /// positive where the camera is still brighter.
    pub(crate) once_residual: f32,
    /// The pairs at `once`.
    pub(crate) once_pairs: Pairs,
    /// Where the iteration ended ([`iterate`]).
    pub(crate) exposure: Iterated,
    /// The pairs at `exposure.offset`: what the fit takes.
    pub(crate) pairs: Pairs,
}

/// The frame's exposure against the camera's: solved once on the first
/// pairs, finished at it, then stepped ([`iterate`]) until the pairs'
/// median sits within [`CONVERGED`] stops of the camera's. An error
/// only when the first pass leaves no block; a step that leaves none
/// stops the iteration at the last offset that had some, and the cap
/// stops it where it is, so a frame that registered is always kept.
pub(crate) fn matched(
    developed: &mut crate::worker::FrameDevelop,
    laid: &Laid,
    curve: DisplayCurve,
) -> Result<Matched, String> {
    let lift = developed.lift();
    matched_with_lift(developed, laid, curve, lift)
}

fn matched_with_lift(
    developed: &mut crate::worker::FrameDevelop,
    laid: &Laid,
    curve: DisplayCurve,
    lift: Option<f32>,
) -> Result<Matched, String> {
    use greycard_match::exposure::offset_stops;
    let once = offset_stops(&laid.first).ok_or("no flat, unclipped blocks")?;
    let once_pairs = pairs_at_with_lift(developed, laid, curve, lift, once);
    let once_residual = offset_stops(&once_pairs).ok_or("no flat, unclipped blocks")?;
    let (exposure, pairs) = iterate(once, once_residual, once_pairs.clone(), &mut |o| {
        let p = pairs_at_with_lift(developed, laid, curve, lift, o);
        offset_stops(&p).map(|r| (r, p))
    });
    Ok(Matched {
        once,
        once_residual,
        once_pairs,
        exposure,
        pairs,
    })
}

/// Where the exposure match ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Iterated {
    pub(crate) offset: f32,
    /// The pairs' median at `offset`, in stops.
    pub(crate) residual: f32,
    /// Finishes at an offset, the first pass's own one included, and a
    /// step's that left no block.
    pub(crate) passes: usize,
    /// A step left no flat, unclipped block, so it stopped at the last
    /// offset that had some.
    pub(crate) lost: bool,
}

/// The exposure at which the pairs' median sits on the camera's,
/// from the match's two points: the residual `first` at no offset
/// (which is the first pass's offset) and `residual` at `first`. Each
/// step is a secant through the last two points, its slope held to
/// [`SLOPE_RANGE`] (else a plain step of the residual) and its length
/// to [`MAX_STEP`], so a curve steeper than a stop for a stop does not
/// make it overshoot and swing as a plain step does. At most
/// [`PASSES`] finishes. `at` finishes at an offset and gives the
/// residual there and its pairs, or `None` with no block left, where
/// the iteration stops at the last offset that had some.
pub(crate) fn iterate<P>(
    first: f32,
    residual: f32,
    pairs: P,
    at: &mut dyn FnMut(f32) -> Option<(f32, P)>,
) -> (Iterated, P) {
    let (mut o0, mut r0, mut o1, mut r1) = (0.0f32, first, first, residual);
    let (mut passes, mut lost, mut pairs) = (1, false, pairs);
    while r1.abs() > CONVERGED && passes < PASSES {
        let slope = if (o1 - o0).abs() > 1e-4 {
            (r1 - r0) / (o1 - o0)
        } else {
            -1.0
        };
        let slope = if (SLOPE_RANGE.0..=SLOPE_RANGE.1).contains(&slope) {
            slope
        } else {
            -1.0
        };
        let o2 = o1 + (-r1 / slope).clamp(-MAX_STEP, MAX_STEP);
        passes += 1;
        match at(o2) {
            Some((r2, p)) => {
                (o0, r0, o1, r1) = (o1, r1, o2, r2);
                pairs = p;
            }
            None => {
                lost = true;
                break;
            }
        }
    }
    (
        Iterated {
            offset: o1,
            residual: r1,
            passes,
            lost,
        },
        pairs,
    )
}

/// A group's table fitted on every kept block, and how well it does:
/// its mean ΔE on the blocks it was fitted on, and the mean over every
/// frame, each held out of its own fit, of the frame's mean ΔE.
pub(crate) struct GroupFit {
    pub(crate) model: Model,
    pub(crate) fitted: f32,
    pub(crate) held_out: Option<f32>,
}

/// Fit the blocks `x` (the render) to `y` (the camera's), `ids` each
/// block's frame, and hold every frame out once. The holds are a fit
/// each, run across the threads: measured on eight under `nice`, 0.9 to
/// 1.2 seconds for a group of 22 to 29 frames and 1.9 to 2.2 for 35,
/// so about two and a half for forty. They run on the global pool, so
/// the editor's other work queued there (a preview's decode) can wait
/// behind them that long, once a group.
pub(crate) fn fit_group(x: &[[f32; 3]], y: &[[f32; 3]], ids: &[usize]) -> GroupFit {
    fit_group_counted(x, y, ids, &|_| {})
}

/// [`fit_group`], calling `counted(of)` as each of the `of` held-out
/// fits finishes, from whichever thread finished it. The caller keeps
/// the count, so it can take it under its own lock and post in order.
pub(crate) fn fit_group_counted(
    x: &[[f32; 3]],
    y: &[[f32; 3]],
    ids: &[usize],
    counted: &(dyn Fn(usize) + Sync),
) -> GroupFit {
    use rayon::prelude::*;
    let params = LutParams::default();
    let model = Model::fit(x, y, params);
    let fitted = model.mean_delta_e(x, y);
    let mut frames = ids.to_vec();
    frames.sort_unstable();
    frames.dedup();
    let of = frames.len();
    let held: Vec<f32> = frames
        .par_iter()
        .map(|&f| {
            let d = leave_one_out(x, y, ids, &[f], params)[0];
            counted(of);
            d
        })
        .collect();
    let held_out = (!held.is_empty()).then(|| held.iter().sum::<f32>() / held.len() as f32);
    GroupFit {
        model,
        fitted,
        held_out,
    }
}

/// Say in the log how a group's set reads for the monochrome fit
/// ([`greycard_match::mono`]): a line when it is fitted as a grey, and
/// one at debug when either side is near its bound, so a misreading
/// can be told from the log.
fn log_monochrome(name: &str, x: &[[f32; 3]], y: &[[f32; 3]]) {
    let r = greycard_match::mono::Reading::of(x, y);
    let (camera, develop) = (r.camera.unwrap_or(0.0), r.develop.unwrap_or(0.0));
    if r.monochrome() {
        tracing::info!(
            "camera match {name}: fitted as monochrome; chroma at the 99th percentile {camera:.4} \
             on the camera's side (under {}), {develop:.4} on the develop's (over {})",
            greycard_match::mono::MONO_CHROMA,
            greycard_match::mono::DEVELOP_CHROMA
        );
    } else if r.near() {
        tracing::debug!(
            "camera match {name}: fitted as color, near the monochrome bounds; chroma at the 99th \
             percentile {camera:.4} on the camera's side (bound {}), {develop:.4} on the develop's \
             (bound {})",
            greycard_match::mono::MONO_CHROMA,
            greycard_match::mono::DEVELOP_CHROMA
        );
    }
}

/// Whether a fitted table may be written: its greys rendered
/// alike, one cast or none along the axis where its pairs `x` and `y`
/// (each pair's frame in `frames`) show no grey the fit follows, and its lightness rising
/// ([`greycard_match::grey`]). The log says the numbers either way.
fn greys_hold(name: &str, model: &Model, x: &[[f32; 3]], y: &[[f32; 3]], frames: &[usize]) -> bool {
    let axis = model.grey_axis_on(x, y, frames);
    let holds = axis.holds();
    tracing::info!(
        "camera match {name}: greys cast a {:+.4} b {:+.4} per unit of lightness, drifting by up \
         to {:.4}, {:.4} where the frames show no grey; lightness falls by up to {:.4} (at \
         {:.2}); {}",
        axis.cast[0],
        axis.cast[1],
        axis.drift,
        axis.unseen,
        axis.fall,
        axis.fall_at,
        if holds { "kept" } else { TINTS_GREYS }
    );
    holds
}

/// Every kept frame's pairs as the fit takes them: the render side,
/// the camera side, and each pair's frame.
fn stacked(kept: &[Kept]) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<usize>) {
    let (mut x, mut y, mut ids) = (vec![], vec![], vec![]);
    for (i, k) in kept.iter().enumerate() {
        for p in &k.pairs.pairs {
            x.push(p.render);
            y.push(p.jpeg);
            ids.push(i);
        }
    }
    (x, y, ids)
}

/// The radial term per lens over the kept frames, under `model`.
fn radial_lines(model: &Model, kept: &[Kept]) -> Vec<RadialLine> {
    let mut by_lens: BTreeMap<String, Vec<&Pairs>> = BTreeMap::new();
    for k in kept {
        let lens = k.lens.clone().unwrap_or_else(|| "an unnamed lens".into());
        by_lens.entry(lens).or_default().push(&k.pairs);
    }
    by_lens
        .into_iter()
        .filter_map(|(lens, sets)| {
            let r = greycard_match::radial::radial(model, &sets)?;
            Some(RadialLine {
                lens,
                corner_minus_center: r.corner_minus_center,
                frames: sets.len(),
            })
        })
        .collect()
}

/// Make [`FITTED_FOLDER`] in the look folder `dir`, and `dir` when it is
/// not there yet: the one folder the match makes of a name. A link
/// already there under that name is left as it is, for
/// [`greycard_edit_io::looks::folder_of`] to refuse; `dir` itself may be
/// a link, the user's, as Rename and Remove take it.
fn make_fitted_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    match std::fs::create_dir(dir.join(FITTED_FOLDER)) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

/// Why the folder the look `name` is kept in under `dir` is not one to
/// write in: `NotFound` when a folder on the way is not there and no
/// link comes before it, else `PermissionDenied`: a link to another
/// place, or a name that is not a look's.
fn missing_or_linked(name: &str, dir: &Path) -> std::io::ErrorKind {
    use std::io::ErrorKind::{NotFound, PermissionDenied};
    let Some(folder) = greycard_edit::look::folder_part(name) else {
        return NotFound;
    };
    if greycard_core::profile_folder::join(dir, folder).is_none() {
        return PermissionDenied;
    }
    if !dir.is_dir() {
        return NotFound;
    }
    let mut at = dir.to_path_buf();
    for part in folder.split('/') {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() || !m.is_dir() => return PermissionDenied,
            Ok(_) => {}
            Err(e) if e.kind() == NotFound => return NotFound,
            Err(_) => return PermissionDenied,
        }
    }
    PermissionDenied
}

/// Write `model` into `dir` as `<name>.cube` for the body of `group`,
/// `name` the look's as the store names it ([`stored_name`]), in the
/// folder it says: its title naming the body it was fitted on and the frames the fit
/// used, as before, and its header declaring the display curve the run
/// developed under, the body and style it is for, and again the body
/// and frames, so nothing has to be read back out of the title. Written
/// beside, flushed to the disk and renamed, so the picker never reads
/// half a table and a crash never leaves one.
///
/// `over` says a table was there when the run was planned, which it may
/// replace. Without it one there now came during the fit, and is left:
/// the error is `AlreadyExists`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_look(
    dir: &Path,
    name: &str,
    group: &Group,
    fitted_on: &str,
    frames: usize,
    curve: DisplayCurve,
    model: &Model,
    over: bool,
) -> std::io::Result<PathBuf> {
    let file_name = file_part(name);
    let title = greycard_edit::look::fitted_title(file_name, fitted_on, Some(frames));
    let declared = greycard_edit::look::fitted_declarations(
        curve,
        &group.make,
        &group.model,
        &group.style,
        fitted_on,
        frames,
        FIT_VERSION,
    );
    let declared: Vec<(&str, &str)> = declared.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // The look's table for this curve, beside any other curve's.
    let stem = variant_stem(file_name, curve);
    // The look's own folder, as Rename and Remove ask it: never through
    // a link to another place, and never a folder a name alone would
    // make, but for the match's own. The look folder itself is made
    // when it is not there yet.
    if greycard_edit::look::folder_part(name) == Some(FITTED_FOLDER) {
        make_fitted_folder(dir)?;
    }
    let Some(folder) = greycard_edit_io::looks::folder_of(name, dir) else {
        let kind = missing_or_linked(name, dir);
        tracing::warn!(
            "camera match: {name:?} not written: its folder is {} in {}",
            if kind == std::io::ErrorKind::NotFound {
                "not there"
            } else {
                "a link, or not a look's"
            },
            dir.display()
        );
        return Err(kind.into());
    };
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{stem}.cube"));
    let text = greycard_match::cube::cube_text(model, &title, &declared);
    let staged = greycard_edit::Staged::write(&path, text.as_bytes())?;
    if over {
        staged.commit()?;
    } else {
        staged.commit_new()?;
    }
    Ok(path)
}

/// Why [`write_look`] wrote nothing, in the plan's words when a table
/// has come under the name since the plan was made.
fn unwritten(
    e: std::io::Error,
    store: &Path,
    stored: &str,
    camera: &str,
    borrow: bool,
    frames: usize,
    curve: DisplayCurve,
) -> String {
    if e.kind() == std::io::ErrorKind::AlreadyExists {
        let now = existing_in(store);
        let there = now.get(&variant_stem(stored, curve));
        if let Err(why) = may_write(there, camera, borrow, frames, curve, false) {
            return why;
        }
    }
    e.to_string()
}

/// What a run is under: the display curve it develops and writes for,
/// whether it replaces what it would leave alone, and which groups the
/// user chose (one flag a group; a missing flag is a yes).
#[derive(Debug, Clone, Copy)]
pub struct Choices<'a> {
    pub curve: DisplayCurve,
    pub replace: bool,
    pub chosen: &'a [bool],
    pub scope: Scope,
}

/// The most shrunk (`LONG_EDGE`) develops kept across groups that share
/// raws during a single [`run`]: 33.5 MB each at `2048×1365`, 1.6 GB in
/// all.
const DEVELOP_CACHE_CAP: usize = 48;

/// What the develops kept may hold on a machine of `physical` bytes: an
/// eighth of them, under [`DEVELOP_CACHE_CAP`]. None where the memory is
/// not known, and each is made again.
fn develop_cache_budget(physical: Option<u64>) -> u64 {
    physical.unwrap_or(0) / 8
}

/// Reuses shrunk (`LONG_EDGE`) develops across groups in one [`run`]
/// that share the same raw files (such as multiple external-JPEG
/// recipes exported from one set of `.RAF`s), evicting each entry as
/// soon as its last active group finishes with it. Stays empty when no
/// raw appears in more than one active group.
struct DevelopCache<T = crate::worker::FrameDevelop> {
    remaining: HashMap<PathBuf, usize>,
    entries: HashMap<PathBuf, T>,
    /// The bytes `entries` may hold, what they do hold, and how one is
    /// counted.
    budget: u64,
    held: u64,
    bytes: fn(&T) -> u64,
}

impl<T> DevelopCache<T> {
    fn for_run(groups: &[Group], plans: &[Plan], budget: u64, bytes: fn(&T) -> u64) -> Self {
        let mut remaining: HashMap<PathBuf, usize> = HashMap::new();
        for (g, plan) in groups.iter().zip(plans) {
            if matches!(plan, Plan::Fit { .. } | Plan::Donor | Plan::Borrow { .. }) {
                for frame in sample(&g.frames, SAMPLE) {
                    *remaining.entry(frame.path).or_insert(0) += 1;
                }
            }
        }
        remaining.retain(|_, count| *count > 1);
        Self {
            remaining,
            entries: HashMap::new(),
            budget,
            held: 0,
            bytes,
        }
    }

    fn with_item<R>(
        &mut self,
        path: &Path,
        make: impl FnOnce() -> Result<T, String>,
        use_item: impl FnOnce(&mut T) -> Result<R, String>,
    ) -> Result<R, String> {
        let keep = match self.remaining.get_mut(path) {
            Some(rem) => {
                *rem = rem.saturating_sub(1);
                if *rem == 0 {
                    self.remaining.remove(path);
                    false
                } else {
                    true
                }
            }
            None => false,
        };
        let mut item = match self.entries.remove(path) {
            Some(cached) => {
                self.held -= (self.bytes)(&cached);
                cached
            }
            None => make()?,
        };
        let result = use_item(&mut item);
        let bytes = (self.bytes)(&item);
        if keep
            && self.entries.len() < DEVELOP_CACHE_CAP
            && self.held.saturating_add(bytes) <= self.budget
        {
            self.held += bytes;
            self.entries.insert(path.to_path_buf(), item);
        }
        result
    }
}

/// Run the camera match over `groups`, writing into the look store at
/// `store`: each group with enough frames developed, fitted and
/// written, then each without enough given a borrowed table or a
/// reason. `progress` hears every frame and every group's result;
/// `cancel` is looked at between frames, and a canceled run writes
/// nothing more.
pub fn run(
    groups: &[Group],
    store: &Path,
    choices: Choices,
    lenses: Option<&greycard_lens::Database>,
    cancel: &AtomicBool,
    progress: &mut (dyn FnMut(Progress) + Send),
) -> Vec<GroupResult> {
    let existing = existing_in(store);
    let plans = plan_chosen(
        groups,
        &existing,
        choices.curve,
        choices.replace,
        choices.chosen,
        choices.scope,
    );
    let mut cache: DevelopCache = DevelopCache::for_run(
        groups,
        &plans,
        develop_cache_budget(greycard_ai::ram::physical()),
        crate::worker::FrameDevelop::bytes,
    );
    run_with(groups, store, choices, cancel, progress, &mut |frame| {
        cache.with_item(
            &frame.path,
            || {
                let mut dev = crate::worker::FrameDevelop::develop(
                    &frame.path,
                    &fit_edit(choices.curve),
                    lenses,
                )?;
                dev.fit_long_edge(LONG_EDGE);
                Ok(dev)
            },
            |dev| measure_developed(frame, dev, choices.curve),
        )
    })
}

/// [`run`], each frame measured by `measure`: the develop and the
/// registration for a run, a synthetic picture's pairs for a test.
fn run_with(
    groups: &[Group],
    store: &Path,
    choices: Choices,
    cancel: &AtomicBool,
    progress: &mut (dyn FnMut(Progress) + Send),
    measure: &mut dyn FnMut(&Frame) -> Result<Kept, String>,
) -> Vec<GroupResult> {
    let Choices {
        curve,
        replace,
        chosen,
        scope,
    } = choices;
    let existing = existing_in(store);
    let plans = plan_chosen(groups, &existing, curve, replace, chosen, scope);
    // Whether the plan knew of a table where a look is written.
    let there = |stored: &str| existing.contains_key(&variant_stem(stored, curve));
    let mut results: Vec<Option<GroupResult>> = vec![None; groups.len()];
    // The models fitted and written, by group, with their frames.
    let mut fitted: HashMap<usize, (Model, usize)> = HashMap::new();
    let canceled = |g: &Group| GroupResult {
        camera: g.camera.clone(),
        maker: g.maker.clone(),
        style: g.style.clone(),
        name: g.label_in(&existing),
        outcome: Outcome::Canceled,
        dropped: Vec::new(),
        left_out: g.left_out(),
        radial: Vec::new(),
        one_folder: g.one_folder(),
        replaced: None,
        in_fitted: false,
    };
    // The groups a fit is planned for, first: a borrower needs them.
    let reads = |i: usize| matches!(plans[i], Plan::Fit { .. } | Plan::Donor);
    let order: Vec<usize> = (0..groups.len())
        .filter(|&i| reads(i))
        .chain((0..groups.len()).filter(|&i| !reads(i)))
        .collect();
    let mut kept_for: HashMap<usize, Vec<Kept>> = HashMap::new();
    // The tables written in this run, so no two groups write one file.
    let mut claimed: BTreeSet<String> = BTreeSet::new();
    // Frames to develop across the run, for the bar: every group not
    // skipped, less a borrower's when its donor turns out not to be
    // fitted.
    let mut total: usize = order
        .iter()
        .filter(|&&i| !matches!(plans[i], Plan::Skip(_)))
        .map(|&i| groups[i].candidates())
        .sum();
    let mut developed = 0;
    for &i in &order {
        let g = &groups[i];
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let name = g.label_in(&existing);
        let mut result = GroupResult {
            camera: g.camera.clone(),
            maker: g.maker.clone(),
            style: g.style.clone(),
            name: name.clone(),
            outcome: Outcome::Canceled,
            dropped: Vec::new(),
            left_out: g.left_out(),
            radial: Vec::new(),
            one_folder: g.one_folder(),
            replaced: None,
            in_fitted: false,
        };
        // A group to be skipped is not developed; a borrower is, when
        // its donor was fitted, to measure the borrowed table on its
        // own frames.
        let develop = match &plans[i] {
            Plan::Fit { .. } | Plan::Donor => true,
            Plan::Borrow { donor, .. } => fitted.contains_key(donor),
            Plan::Skip(_) => false,
        };
        if !develop && !matches!(plans[i], Plan::Skip(_)) {
            total -= g.candidates();
            progress(Progress::Bar {
                done: developed,
                total,
            });
        }
        let mut kept = Vec::new();
        if develop {
            // A fit short of usable frames draws more from the rest of
            // the group as the sample drew; a borrower's frames only
            // measure the borrowed table, and draw none.
            let tops_up = matches!(plans[i], Plan::Fit { .. } | Plan::Donor);
            let mut frames = sample(&g.frames, SAMPLE);
            let mut k = 0;
            let mut external_kept = 0usize;
            while k < frames.len() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if k == 0 {
                    progress(Progress::Frame {
                        group: name.clone(),
                        index: 0,
                        of: frames.len(),
                        done: developed,
                        total,
                    });
                }
                let frame = &frames[k];
                match measure(frame) {
                    Ok(m) => {
                        if frame.jpeg.is_some() {
                            external_kept += 1;
                        }
                        kept.push(m);
                    }
                    Err(why) => {
                        tracing::info!("camera match {}: {why}", frame.path.display());
                        result.dropped.push((frame.path.clone(), why));
                    }
                }
                k += 1;
                developed += 1;
                progress(Progress::Frame {
                    group: name.clone(),
                    index: k,
                    of: frames.len(),
                    done: developed,
                    total,
                });
                if tops_up && k == frames.len() {
                    let more = draw_more(&g.frames, &frames, to_draw(k, kept.len()));
                    if !more.is_empty() {
                        tracing::info!(
                            "camera match {name}: {} of {k} frames usable, {} more drawn",
                            kept.len(),
                            more.len()
                        );
                        total += more.len();
                        frames.extend(more);
                        progress(Progress::Frame {
                            group: name.clone(),
                            index: k,
                            of: frames.len(),
                            done: developed,
                            total,
                        });
                    }
                }
            }
            if cancel.load(Ordering::Relaxed) {
                results[i] = Some(canceled(g));
                break;
            }
            if external_kept > 0 {
                tracing::info!(
                    "camera match {name}: {external_kept} of {} usable frames from JPEGs beside the raws",
                    kept.len()
                );
            }
        }
        // A group that is not chosen, read for a borrower: its table
        // is fitted in memory and nothing of it is written.
        if matches!(plans[i], Plan::Donor) {
            if kept.len() >= MIN_FRAMES {
                let (x, y, ids) = stacked(&kept);
                log_monochrome(&name, &x, &y);
                let model = Model::fit(&x, &y, LutParams::default());
                if !greys_hold(&name, &model, &x, &y, &ids) {
                    result.outcome = Outcome::Refused(TINTS_GREYS.to_string());
                    results[i] = Some(result);
                    continue;
                }
                fitted.insert(i, (model, kept.len()));
                result.outcome = Outcome::Skipped(
                    "not chosen; its frames were read for the look a chosen body borrows, \
                     and no table of its own was written"
                        .to_string(),
                );
            } else {
                result.outcome = Outcome::Skipped(under(kept.len()));
            }
            results[i] = Some(result);
            continue;
        }
        let stored = stored_name(g, &existing);
        // The store is asked again with the frames the fit really has:
        // the plan counted the candidates, some of which may not have
        // registered.
        let allowed = plans[i].is_fit().then(|| {
            may_write(
                existing.get(&variant_stem(&stored, curve)),
                &g.camera,
                false,
                kept.len(),
                curve,
                replace,
            )
        });
        if let Some(Ok(replaces)) = allowed.clone()
            && kept.len() >= MIN_FRAMES
        {
            let (x, y, ids) = stacked(&kept);
            log_monochrome(&name, &x, &y);
            let GroupFit {
                model,
                fitted: fitted_de,
                held_out,
            } = {
                // The count is taken under the lock that posts it, so
                // the window hears 5 before 6.
                let shared = std::sync::Mutex::new((&mut *progress, 0));
                let of = ids.iter().collect::<BTreeSet<_>>().len();
                if let Ok(mut held) = shared.lock() {
                    (*held.0)(Progress::Fit {
                        group: name.clone(),
                        done: 0,
                        of,
                    });
                }
                fit_group_counted(&x, &y, &ids, &|of| {
                    if let Ok(mut held) = shared.lock() {
                        held.1 += 1;
                        let done = held.1;
                        (*held.0)(Progress::Fit {
                            group: name.clone(),
                            done,
                            of,
                        });
                    }
                })
            };
            if !greys_hold(&name, &model, &x, &y, &ids) {
                // Said with the groups that have no table, below.
                result.outcome = Outcome::Refused(TINTS_GREYS.to_string());
                results[i] = Some(result);
                continue;
            }
            result.radial = radial_lines(&model, &kept);
            result.replaced = replaces;
            let written = claim(&mut claimed, &stored, curve).and_then(|()| {
                let (n, over) = (kept.len(), there(&stored));
                write_look(store, &stored, g, &g.camera, n, curve, &model, over)
                    .map_err(|e| unwritten(e, store, &stored, &g.camera, false, n, curve))
            });
            result.outcome = match written {
                Ok(path) => {
                    let coupling = model.coupling();
                    tracing::info!(
                        "camera match: {} from {} frames, ΔE {fitted_de:.4}, \
                         lightness on chroma {:.2} (95th percentile {:.2})",
                        path.display(),
                        kept.len(),
                        coupling.mean,
                        coupling.p95
                    );
                    fitted.insert(i, (model, kept.len()));
                    result.in_fitted =
                        greycard_edit::look::folder_part(&stored) == Some(FITTED_FOLDER);
                    Outcome::Fitted {
                        frames: kept.len(),
                        fitted: fitted_de,
                        held_out,
                    }
                }
                Err(why) => Outcome::Failed(why),
            };
            log_unwritten(&result);
            progress(Progress::Done(result.clone()));
            results[i] = Some(result);
        } else {
            match allowed {
                Some(Err(why)) if kept.len() >= MIN_FRAMES => {
                    result.outcome = Outcome::Skipped(why);
                }
                Some(_) => result.outcome = Outcome::Skipped(under(kept.len())),
                None => {}
            }
            kept_for.insert(i, kept);
            results[i] = Some(result);
        }
    }
    // The groups with no table of their own: a borrowed one where a
    // body in this run has the style fitted, else the reason.
    for &i in &order {
        let g = &groups[i];
        let Some(result) = results[i].as_mut() else {
            continue;
        };
        if matches!(result.outcome, Outcome::Fitted { .. } | Outcome::Failed(_)) {
            continue;
        }
        let donor = match &plans[i] {
            Plan::Borrow {
                from,
                donor,
                replaces,
            } => fitted
                .get(donor)
                .map(|(model, frames)| (from, model, *frames, replaces)),
            _ => None,
        };
        if cancel.load(Ordering::Relaxed) && !matches!(result.outcome, Outcome::Refused(_)) {
            result.outcome = Outcome::Canceled;
        } else if let Some((from, model, frames, replaces)) = donor {
            let kept = kept_for.remove(&i).unwrap_or_default();
            let measured = (!kept.is_empty()).then(|| {
                let (x, y, _) = stacked(&kept);
                model.mean_delta_e(&x, &y)
            });
            result.radial = radial_lines(model, &kept);
            result.replaced = replaces.clone();
            let stored = stored_name(g, &existing);
            let written = claim(&mut claimed, &stored, curve).and_then(|()| {
                let over = there(&stored);
                write_look(store, &stored, g, from, frames, curve, model, over)
                    .map_err(|e| unwritten(e, store, &stored, &g.camera, true, frames, curve))
            });
            result.outcome = match written {
                Ok(_) => {
                    result.in_fitted =
                        greycard_edit::look::folder_part(&stored) == Some(FITTED_FOLDER);
                    Outcome::Borrowed {
                        from: from.clone(),
                        measured,
                    }
                }
                Err(why) => Outcome::Failed(why),
            };
        } else if let Outcome::Canceled = result.outcome {
            result.outcome = match &plans[i] {
                Plan::Skip(why) => Outcome::Skipped(why.clone()),
                Plan::Borrow { from, .. } => Outcome::Skipped(format!(
                    "{}, and the fit on {from} it would borrow was not written",
                    too_few(g.candidates()),
                )),
                Plan::Fit { .. } => Outcome::Skipped(too_few(g.candidates())),
                Plan::Donor => Outcome::Skipped(NOT_CHOSEN.to_string()),
            };
        }
        log_unwritten(result);
        progress(Progress::Done(result.clone()));
    }
    // A group the cancel kept the run from reaching.
    groups
        .iter()
        .zip(results)
        .map(|(g, r)| {
            r.unwrap_or_else(|| {
                let result = canceled(g);
                log_unwritten(&result);
                result
            })
        })
        .collect()
}

/// Takes the table `stored` writes under `curve` for one group of a
/// run, or says why not: another group of the run has it already. A
/// sheet that names groups refuses such a name before the run, but two
/// groups must never write one file, so the run holds to it too. The
/// names are compared in any letter case, as a Mac's or Windows' disk
/// compares them.
fn claim(claimed: &mut BTreeSet<String>, stored: &str, curve: DisplayCurve) -> Result<(), String> {
    let stem = variant_stem(stored, curve);
    if claimed.insert(stem.to_lowercase()) {
        Ok(())
    } else {
        Err(format!(
            "another group of this run writes {stem}.cube, which is left as it wrote it"
        ))
    }
}

/// Says in the log, in the sheet's words, why a group ends with no
/// look: once a group, as its result is posted. A refusal is left out,
/// as [`greys_hold`] has said it.
fn log_unwritten(result: &GroupResult) {
    match result.outcome {
        Outcome::Fitted { .. } | Outcome::Borrowed { .. } | Outcome::Refused(_) => {}
        Outcome::Failed(_) => tracing::warn!("camera match: {}", result.line()),
        Outcome::Skipped(_) | Outcome::Canceled => {
            tracing::info!("camera match: {}", result.line())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CH: DisplayCurve = DisplayCurve::Channels;

    /// A camera match fitted on a monochrome set and written as the
    /// editor writes one: a shoot of muted colors and skin, its camera
    /// side the camera's grey.
    fn monochrome_match() -> greycard_core::lut::Look {
        use greycard_match::color::{decode3, srgb_encode};
        let mut state = 0x6a09_e667_u32;
        let mut unit = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        let x: Vec<[f32; 3]> = (0..6000)
            .map(|i| {
                let c = [unit(), unit(), unit()].map(|v| 0.05 + 0.9 * v);
                let g = (c[0] + c[1] + c[2]) / 3.0;
                if i % 2 == 0 {
                    let t = 0.15 + 0.8 * c[0];
                    [t, t * (0.80 + 0.06 * c[1]), t * (0.68 + 0.08 * c[2])]
                } else {
                    c.map(|v| g + 0.2 * (v - g))
                }
            })
            .collect();
        let y: Vec<[f32; 3]> = x
            .iter()
            .map(|c| {
                let lin = decode3(*c);
                let e =
                    srgb_encode((0.45 * lin[0] + 0.45 * lin[1] + 0.10 * lin[2]).clamp(0.0, 1.0));
                [e - 0.3 * e * (1.0 - e) * (1.0 - 2.0 * e); 3]
            })
            .collect();
        let model = Model::fit(&x, &y, Default::default());
        assert!(model.monochrome);
        let text = greycard_match::cube::cube_text(&model, "Monochrome", &[]);
        let table = greycard_core::lut::Lut3d::from_cube(&text).expect("the fitted table");
        greycard_core::lut::Look::new(std::sync::Arc::new(table), 1.0).unwrap()
    }

    /// Issue 232: a look fitted for a monochrome style leaves no color
    /// on any input. A saturated blue past sRGB (a coat in daylight, in
    /// the working space) and lights past white, under every display
    /// curve, into sRGB, P3, and Rec.2020. Read at its cube
    /// (`gamut::look_kept`), the part of a color outside the table's
    /// gamut kept its chroma, and the blue came out blue.
    #[test]
    fn a_monochrome_match_leaves_no_color() {
        use greycard_render::finish::{Baked, Source, finish_pixel_with};
        let look = monochrome_match();
        let mut colors = vec![[0.03, 0.06, 0.5], [0.02, 0.02, 0.9], [8.0, 6.0, 12.0]];
        for i in 0..600 {
            let h = i as f32 * 0.618_034 * std::f32::consts::TAU;
            let level = 0.01 * 2f32.powf((i % 12) as f32);
            let s = 0.5 + 0.5 * ((i * 7) % 11) as f32 / 10.0;
            let c = [h, h - 2.094, h + 2.094].map(|a| 0.5 + 0.5 * s * a.cos());
            colors.push(c.map(|v| v * level));
        }
        let mut worst = (0.0f32, [0.0f32; 3], String::new());
        for curve in DisplayCurve::ALL {
            let edit = greycard_edit::Edit {
                display_curve: curve,
                ..Default::default()
            };
            let global = Baked::global(&edit, Source::SCENE);
            for space in [
                greycard_render::export::Space::Srgb,
                greycard_render::export::Space::DisplayP3,
                greycard_render::export::Space::Rec2020,
            ] {
                let m = space.matrix();
                for px in &colors {
                    let o = finish_pixel_with(
                        *px,
                        &global,
                        &[],
                        0.0,
                        None,
                        None,
                        None,
                        None,
                        Some(&look),
                        &m,
                    );
                    let spread = o.iter().fold(f32::MIN, |a, v| a.max(*v))
                        - o.iter().fold(f32::MAX, |a, v| a.min(*v));
                    if spread > worst.0 {
                        worst = (spread, *px, format!("{curve:?} {space:?} {o:?}"));
                    }
                }
            }
        }
        eprintln!("a monochrome match's most color: {worst:?}");
        assert!(worst.0 * 255.0 < 0.25, "{worst:?}");
    }

    fn frame(folder: &str, day: usize, fixed: bool) -> Frame {
        Frame {
            path: PathBuf::from(format!("/shots/{folder}/{day:03}.CR3")),
            taken: Some(format!("2026-01-01 00:{:02}:{:02}", day / 60, day % 60)),
            lens: Some("RF50mm F1.2 L USM".into()),
            fixed,
            jpeg: None,
            lift: None,
        }
    }

    fn folders_of(frames: &[Frame]) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for f in frames {
            *out.entry(f.folder().display().to_string()).or_default() += 1;
        }
        out
    }

    #[test]
    fn a_small_group_is_taken_whole() {
        let frames: Vec<Frame> = (0..12).map(|i| frame("a", i, i % 3 != 0)).collect();
        let s = sample(&frames, SAMPLE);
        assert_eq!(s.len(), 12);
        // By date.
        assert!(s.windows(2).all(|w| w[0].taken <= w[1].taken));
    }

    /// A survey's read of a file named `NNN.CR3`, as the fake reads
    /// have it: every third frame a Canon EOS R6m2 in Faithful, every
    /// third a Canon EOS R5m2 in Standard with an adaptive setting on,
    /// the rest with no style; the later the number the earlier the
    /// date, so a group's order is the dates' and not the files'.
    fn surveyed(path: &Path) -> Surveyed {
        let n: usize = path.file_stem().unwrap().to_string_lossy().parse().unwrap();
        let (model, style) = match n % 3 {
            0 => ("EOS R6m2", "Canon Faithful"),
            1 => ("EOS R5m2", "Canon Standard"),
            _ => return Surveyed::NoStyle,
        };
        Surveyed::Styled {
            maker: "Canon".into(),
            key: style.into(),
            exif: Box::new(greycard_library::Exif {
                camera: format!("Canon {model}"),
                make: "Canon".into(),
                model: model.into(),
                taken: Some(format!("2026-01-01 00:{:02}:00", 59 - n)),
                ..Default::default()
            }),
            fixed: n.is_multiple_of(3),
            recipe: None,
            lifted: false,
        }
    }

    #[test]
    fn recipes_with_twenty_or_more_frames_split_into_their_own_fixed_groups() {
        let files: Vec<PathBuf> = (0..38)
            .map(|i| PathBuf::from(format!("/s/{}/{i:03}.RAF", ["a", "b"][i % 2])))
            .collect();
        let read = |path: &Path| {
            let n: usize = path.file_stem().unwrap().to_string_lossy().parse().unwrap();
            // 20 frames of recipe A, 10 of recipe B (< 20, stays in base),
            // 5 neutral fixed, 3 neutral DR200 (no recipe).
            let (fixed, recipe, lifted) = if n < 20 {
                (
                    false,
                    Some("Color +2, Chrome Weak, Highlight -0.5, Shadow -0.5".into()),
                    false,
                )
            } else if n < 30 {
                (
                    false,
                    Some("Color +3, Highlight -1, Shadow -1".into()),
                    false,
                )
            } else if n < 35 {
                (true, None, false)
            } else {
                (false, None, true)
            };
            Surveyed::Styled {
                maker: "Fujifilm".into(),
                key: "Fujifilm Astia".into(),
                exif: Box::new(greycard_library::Exif {
                    camera: "Fujifilm X-H2".into(),
                    make: "FUJIFILM".into(),
                    model: "X-H2".into(),
                    taken: Some(format!("2026-01-01 00:{n:02}:00")),
                    ..Default::default()
                }),
                fixed,
                recipe,
                lifted,
            }
        };
        let survey = survey_with(&files, &read, &|_, _| {}, &AtomicBool::new(false));
        assert_eq!(survey.groups.len(), 2);
        // Base group keeps the 5 neutral + 10 sub-20 recipe + 3 neutral DR200 frames.
        let base = &survey.groups[0];
        assert_eq!(base.style, "Fujifilm Astia");
        assert_eq!(base.frames.len(), 18);
        assert_eq!(base.fixed(), 5);
        // The 20-frame recipe gets its own fixed group and look name.
        let rec = &survey.groups[1];
        assert_eq!(
            rec.style,
            "Fujifilm Astia, Color +2, Chrome Weak, Highlight -0.5, Shadow -0.5"
        );
        assert_eq!(
            rec.label(),
            "Fujifilm X-H2 Astia, Color +2, Chrome Weak, Highlight -0.5, Shadow -0.5"
        );
        assert_eq!(rec.frames.len(), 20);
        assert_eq!(rec.fixed(), 20);
    }

    #[test]
    fn lifted_dr_recipes_pool_into_same_group_preferring_dr100() {
        // 24 pure-DR400 recipe A, 20 DR100 + 15 DR400 recipe B,
        // 8 DR100 + 16 DR200 recipe C, 10 DR100 + 5 DR400 recipe D (< 20),
        // 4 neutral DR400 frames.
        let total = 24 + 35 + 24 + 15 + 4;
        let files: Vec<PathBuf> = (0..total)
            .map(|i| PathBuf::from(format!("/s/{}/{i:03}.RAF", ["a", "b"][i % 2])))
            .collect();
        let read = |path: &Path| {
            let n: usize = path.file_stem().unwrap().to_string_lossy().parse().unwrap();
            let (recipe, lifted) = if n < 24 {
                (Some("Color +2, Highlight -2, Shadow +2".into()), true)
            } else if n < 44 {
                (Some("Color +3, Highlight -1".into()), false)
            } else if n < 59 {
                (Some("Color +3, Highlight -1".into()), true)
            } else if n < 67 {
                (Some("Chrome Strong, Highlight -1".into()), false)
            } else if n < 83 {
                (Some("Chrome Strong, Highlight -1".into()), true)
            } else if n < 93 {
                (Some("Shadow +1".into()), false)
            } else if n < 98 {
                (Some("Shadow +1".into()), true)
            } else {
                (None, true)
            };
            Surveyed::Styled {
                maker: "Fujifilm".into(),
                key: "Fujifilm Classic Neg.".into(),
                exif: Box::new(greycard_library::Exif {
                    camera: "Fujifilm GFX 50R".into(),
                    make: "FUJIFILM".into(),
                    model: "GFX 50R".into(),
                    taken: Some(format!("2026-01-01 {:02}:{:02}:00", n / 60, n % 60)),
                    ..Default::default()
                }),
                fixed: false,
                recipe,
                lifted,
            }
        };
        let survey = survey_with(&files, &read, &|_, _| {}, &AtomicBool::new(false));
        assert_eq!(survey.groups.len(), 4);

        // Base group keeps only the 15 sub-20 recipe D + 4 neutral DR400 frames.
        let base = &survey.groups[0];
        assert_eq!(base.style, "Fujifilm Classic Neg.");
        assert_eq!(base.frames.len(), 19);
        assert_eq!(base.fixed(), 0);

        // Mixed recipe C (8 DR100 + 16 DR200): pools all 24 into sample.
        let rec_c = survey
            .groups
            .iter()
            .find(|g| g.style == "Fujifilm Classic Neg., Chrome Strong, Highlight -1")
            .unwrap();
        assert!(rec_c.recipe);
        assert_eq!(rec_c.frames.len(), 24);
        assert_eq!(rec_c.fixed(), 8);
        assert_eq!(rec_c.left_out(), 0);
        assert_eq!(rec_c.candidates(), 24);

        // Pure DR400 recipe A (0 DR100 + 24 DR400): splits out and plans a Fit.
        let rec_a = survey
            .groups
            .iter()
            .find(|g| g.style == "Fujifilm Classic Neg., Color +2, Highlight -2, Shadow +2")
            .unwrap();
        assert!(rec_a.recipe);
        assert_eq!(rec_a.frames.len(), 24);
        assert_eq!(rec_a.fixed(), 0);
        assert_eq!(rec_a.candidates(), 24);
        assert!(matches!(
            plan(
                std::slice::from_ref(rec_a),
                &HashMap::new(),
                DisplayCurve::Channels,
                false
            )[0],
            Plan::Fit { .. }
        ));

        // Mixed recipe B (20 DR100 + 15 DR400): DR100 wins exclusively.
        let rec_b = survey
            .groups
            .iter()
            .find(|g| g.style == "Fujifilm Classic Neg., Color +3, Highlight -1")
            .unwrap();
        assert!(rec_b.recipe);
        assert_eq!(rec_b.frames.len(), 35);
        assert_eq!(rec_b.fixed(), 20);
        assert_eq!(rec_b.left_out(), 15);
        let sampled_b = sample(&rec_b.frames, SAMPLE);
        assert_eq!(sampled_b.len(), 20);
        assert!(sampled_b.iter().all(|f| f.fixed));
    }

    /// Four raws at a time, finishing in whatever order the reads take,
    /// and the survey is what one thread reading them in turn would
    /// make: the groups by body and style, each one's frames by date,
    /// the raws with no style counted. The count is heard once a raw,
    /// up to all of them.
    #[test]
    fn the_survey_reads_four_at_a_time_and_keeps_its_order() {
        use std::sync::Mutex;
        use std::sync::atomic::AtomicUsize;
        let files: Vec<PathBuf> = (0..30)
            .map(|i| PathBuf::from(format!("/s/{}/{i:03}.CR3", ["a", "b"][i % 2])))
            .collect();
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let read = |path: &Path| {
            let at = now.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(at, Ordering::SeqCst);
            // The early files are the slow ones, so the reads end out
            // of their order.
            let n = files.iter().position(|f| f == path).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1 + (30 - n as u64) % 7));
            now.fetch_sub(1, Ordering::SeqCst);
            surveyed(path)
        };
        let heard = Mutex::new(Vec::new());
        let survey = survey_with(
            &files,
            &read,
            &|done, of| heard.lock().unwrap().push((done, of)),
            &AtomicBool::new(false),
        );

        let one_by_one: Vec<(usize, Surveyed)> = files
            .iter()
            .enumerate()
            .map(|(i, f)| (i, surveyed(f)))
            .collect();
        let frames_of = |model: &str| -> Vec<PathBuf> {
            let mut frames: Vec<(String, PathBuf)> = one_by_one
                .iter()
                .filter_map(|(i, r)| match r {
                    Surveyed::Styled { exif, .. } if exif.model == model => {
                        Some((exif.taken.clone().unwrap(), files[*i].clone()))
                    }
                    _ => None,
                })
                .collect();
            frames.sort();
            frames.into_iter().map(|(_, p)| p).collect()
        };
        let names: Vec<(String, String)> = survey
            .groups
            .iter()
            .map(|g| (g.camera.clone(), g.style.clone()))
            .collect();
        assert_eq!(
            names,
            [
                ("Canon EOS R5m2".to_string(), "Canon Standard".to_string()),
                ("Canon EOS R6m2".to_string(), "Canon Faithful".to_string()),
            ]
        );
        for (g, model) in survey.groups.iter().zip(["EOS R5m2", "EOS R6m2"]) {
            let paths: Vec<PathBuf> = g.frames.iter().map(|f| f.path.clone()).collect();
            assert_eq!(paths, frames_of(model), "{model}");
            assert!(g.frames.iter().all(|f| f.fixed == (model == "EOS R6m2")));
        }
        assert_eq!(survey.no_style, 10);
        assert_eq!(survey.unread, 0);

        let most = most.load(Ordering::SeqCst);
        assert!(most <= SURVEY_THREADS, "{most} at once");
        assert!(most > 1, "one at a time");
        let mut heard = heard.into_inner().unwrap();
        heard.sort();
        assert_eq!(heard, (1..=30).map(|d| (d, 30)).collect::<Vec<_>>());

        // Nothing to read is no survey and no thread.
        let none = survey_with(
            &[],
            &|_| unreachable!(),
            &|_, _| unreachable!(),
            &AtomicBool::new(false),
        );
        assert_eq!(none, Survey::default());
    }

    /// A survey told to stop, as the next one tells it when the sheet
    /// is opened again or its scope picked, begins no raw after that:
    /// the reads under way finish and the rest of the folder is left.
    #[test]
    fn a_superseded_survey_stops_reading() {
        let files: Vec<PathBuf> = (0..200)
            .map(|i| PathBuf::from(format!("/nas/shoot/{i:03}.CR3")))
            .collect();
        let stop = AtomicBool::new(false);
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let read = |path: &Path| {
            // The next survey starts while the tenth raw is read.
            if reads.fetch_add(1, Ordering::SeqCst) + 1 == 10 {
                stop.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            surveyed(path)
        };
        let survey = survey_with(&files, &read, &|_, _| {}, &stop);
        let read = reads.load(Ordering::SeqCst);
        // The tenth and the others under way beside it, no more.
        assert!(read < 10 + SURVEY_THREADS, "{read} raws read");
        let grouped: usize = survey.groups.iter().map(|g| g.frames.len()).sum();
        assert_eq!(grouped + survey.no_style, read);
        // Stopped before it began, it reads nothing.
        let none = survey_with(&files, &|_| unreachable!(), &|_, _| {}, &stop);
        assert_eq!(none, Survey::default());
    }

    /// A `._` file beside a raw, on an exFAT or SMB volume, has a raw's
    /// extension and is not read, nor counted.
    #[test]
    fn the_survey_skips_macos_companion_files() {
        let files: Vec<PathBuf> = ["._000.CR3", "000.CR3", "._001.CR3", "001.CR3", "notes.txt"]
            .iter()
            .map(|n| PathBuf::from("/nas/shoot").join(n))
            .collect();
        let read = |p: &Path| {
            assert!(!greycard_core::decode::is_hidden(p), "{} read", p.display());
            surveyed(p)
        };
        let heard = std::sync::Mutex::new(Vec::new());
        let survey = survey_with(
            &files,
            &read,
            &|d, of| heard.lock().unwrap().push((d, of)),
            &AtomicBool::new(false),
        );
        assert_eq!(survey.groups.len(), 2);
        assert_eq!(survey.no_style, 0);
        let mut heard = heard.into_inner().unwrap();
        heard.sort();
        assert_eq!(heard, [(1, 2), (2, 2)]);
    }

    /// A merge of ours is refused where the files are surveyed and
    /// counted with the raws of no style; a camera's DNG beside it is
    /// read as before.
    #[test]
    fn the_survey_refuses_a_merge() {
        use greycard_core::merge::testing::{write_dng, write_merged};
        let dir = crate::testing::scratch_dir("match-merge");
        let frame = dir.join("IMG_0.dng");
        write_dng(&frame, vec![1000; 64 * 48], 64, 48, (1, 100), "Bracket");
        let merged = dir.join("IMG_0-HDR.dng");
        write_merged(&frame, &merged);
        assert!(is_merge(&merged) && !is_merge(&frame));
        assert_eq!(read_raw(&merged), Surveyed::NoStyle);
        assert_eq!(read_raw(&frame), Surveyed::NoStyle);
        let survey = survey_files(&[frame, merged], &|_, _| {}, &AtomicBool::new(false));
        assert!(survey.groups.is_empty());
        assert_eq!(survey.no_style, 2);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_sample_reaches_every_folder_and_spreads_through_the_dates() {
        // One long session and four short ones.
        let mut frames: Vec<Frame> = (0..200).map(|i| frame("long", i, true)).collect();
        for (k, f) in ["b", "c", "d", "e"].iter().enumerate() {
            frames.extend((0..5).map(|i| frame(f, 300 + 10 * k + i, true)));
        }
        let s = sample(&frames, SAMPLE);
        assert_eq!(s.len(), SAMPLE);
        let per = folders_of(&s);
        assert_eq!(per.len(), 5, "{per:?}");
        for (folder, n) in &per {
            assert!(*n >= PER_FOLDER, "{folder}: {n}");
        }
        // The long session is spread over, not its first forty.
        let long: Vec<&Frame> = s
            .iter()
            .filter(|f| f.path.starts_with("/shots/long"))
            .collect();
        assert!(long.last().unwrap().taken > frames[150].taken, "{long:?}");
        // No frame twice.
        let unique: BTreeSet<&PathBuf> = s.iter().map(|f| &f.path).collect();
        assert_eq!(unique.len(), s.len());
    }

    #[test]
    fn with_enough_fixed_frames_the_adaptive_ones_are_left_out() {
        let frames: Vec<Frame> = (0..60).map(|i| frame("a", i, i % 2 == 0)).collect();
        let s = sample(&frames, SAMPLE);
        assert_eq!(s.len(), 30, "the thirty fixed frames, and no more");
        assert!(s.iter().all(|f| f.fixed));
        let g = Group {
            camera: "Canon EOS R6m2".into(),
            make: "Canon".into(),
            model: "Canon EOS R6m2".into(),
            maker: "Canon".into(),
            style: "Canon Faithful".into(),
            frames,
            look: None,
            recipe: false,
        };
        assert_eq!(g.left_out(), 30);
        assert!(g.one_folder());
    }

    fn group_of(frames: Vec<Frame>) -> Group {
        Group {
            camera: "Canon EOS R6m2".into(),
            make: "Canon".into(),
            model: "Canon EOS R6m2".into(),
            maker: "Canon".into(),
            style: "Canon Faithful".into(),
            frames,
            look: None,
            recipe: false,
        }
    }

    /// One folder is the sample's, not the group's: a second folder of
    /// adaptive frames the sample leaves out does not count, a backup
    /// of the shoot does not count, and one frame of another folder
    /// among forty does, since the sample takes from every folder.
    #[test]
    fn one_folder_is_counted_on_the_sample_with_a_backup_once() {
        let shoot: Vec<Frame> = (0..40).map(|i| frame("shoot", i, true)).collect();
        assert!(group_of(shoot.clone()).one_folder());
        let mut with_adaptive = shoot.clone();
        with_adaptive.extend((40..60).map(|i| frame("other", i, false)));
        assert!(group_of(with_adaptive).one_folder());
        let mut backed_up = shoot.clone();
        backed_up.extend(shoot.iter().map(|f| Frame {
            path: Path::new("/backup").join(f.path.strip_prefix("/").unwrap()),
            ..f.clone()
        }));
        assert!(group_of(backed_up.clone()).one_folder());
        let mut two = shoot.clone();
        two.push(frame("other", 99, true));
        let g = group_of(two);
        assert!(!g.one_folder());
        assert!(
            sample(&g.frames, SAMPLE)
                .iter()
                .any(|f| f.path.starts_with("/shots/other"))
        );
        // A backup of a two-folder group is still two folders.
        let mut two_backed = backed_up;
        two_backed.push(frame("other", 99, true));
        assert!(!group_of(two_backed).one_folder());
    }

    /// A group with the frames for a fit, all from one folder: in the
    /// library it is refused before anything is developed, in the
    /// sheet's words; in a folder's run, where one folder is the
    /// point, it fits, and its result line says it is narrow.
    #[test]
    fn a_group_from_one_folder_gets_no_table_in_the_library_and_fits_in_its_folder() {
        let store = scratch_store("one-folder");
        let g = group_of((0..40).map(|i| frame("shoot", i, true)).collect());
        let groups = std::slice::from_ref(&g);
        assert_eq!(
            plan(groups, &HashMap::new(), CH, false),
            [Plan::Skip(ONE_FOLDER.to_string())]
        );
        let (results, heard) = run_synthetic(groups, &store, false, &[]);
        assert_eq!(results[0].outcome, Outcome::Skipped(ONE_FOLDER.to_string()));
        assert!(
            results[0].line().ends_with(ONE_FOLDER),
            "{}",
            results[0].line()
        );
        assert!(!heard.iter().any(|p| matches!(p, Progress::Frame { .. })));
        assert!(written(&store).is_empty());

        assert_eq!(
            plan_chosen(groups, &HashMap::new(), CH, false, &[], Scope::Folder),
            [Plan::Fit { replaces: None }]
        );
        let mut seed = 0;
        let results = run_with(
            groups,
            &store,
            Choices {
                curve: CH,
                replace: false,
                chosen: &[],
                scope: Scope::Folder,
            },
            &AtomicBool::new(false),
            &mut |_| {},
            &mut |_| {
                seed += 1;
                Ok(Kept {
                    pairs: synthetic_pairs(seed),
                    lens: None,
                })
            },
        );
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { .. }),
            "{:?}",
            results[0]
        );
        assert!(
            results[0]
                .line()
                .contains("; all from one folder, so a narrow fit"),
            "{}",
            results[0].line()
        );
        assert_eq!(written(&store), [at("Canon EOS R6m2 Faithful")]);
        crate::testing::remove_dir_retry(&store);
    }

    /// A camera that casts its greys, as the synthetic one does (red
    /// up and blue down, the same at every grey), keeps that cast in
    /// its table: the hold takes it from the greys the frames show, so
    /// the fit passes the grey check and every grey carries the
    /// camera's cast.
    #[test]
    fn the_camera_s_own_cast_on_its_greys_is_kept() {
        use greycard_match::color::{decode3, oklab};
        let kept: Vec<Kept> = (1..=24)
            .map(|seed| Kept {
                pairs: synthetic_pairs(seed),
                lens: None,
            })
            .collect();
        let (x, y, _) = stacked(&kept);
        let model = Model::fit(&x, &y, LutParams::default());
        let axis = model.grey_axis();
        assert!(axis.holds(), "{axis:?}");
        let camera = greycard_match::grey::grey_axis(camera_of);
        assert!(camera.cast[1] > 0.01, "{camera:?}");
        for k in 0..2 {
            assert!(
                (axis.cast[k] - camera.cast[k]).abs() < 0.003,
                "{axis:?} against {camera:?}"
            );
        }
        for step in 4..=28 {
            let g = [step as f32 / 32.0; 3];
            let (ours, theirs) = (oklab(decode3(model.apply(g))), oklab(decode3(camera_of(g))));
            for c in 1..3 {
                assert!(
                    (ours[c] - theirs[c]).abs() < 0.004,
                    "grey {}: {ours:?} against the camera's {theirs:?}",
                    g[0]
                );
            }
        }
    }

    /// The grey check's wiring: a fit whose greys' cast changes along
    /// the axis is not written, and its line says why. The hold keeps
    /// greys no pair reached at the cast the data shows, so the case is
    /// made here with greys the data does contain, the camera's green
    /// falling a fifth from the darks to the lights, which no camera
    /// style does; it stands for whatever gets past the hold.
    #[test]
    fn the_grey_check_refuses_a_tinted_table_and_writes_nothing() {
        let store = scratch_store("tints-greys");
        let g = synthetic_group("Canon EOS R6m2", "Canon Faithful", 24);
        let mut seed = 0;
        let mut heard = Vec::new();
        let results = run_with(
            std::slice::from_ref(&g),
            &store,
            Choices {
                curve: CH,
                replace: false,
                chosen: &[],
                scope: Scope::Library,
            },
            &AtomicBool::new(false),
            &mut |p| heard.push(p),
            &mut |_| {
                seed += 1;
                let mut pairs = synthetic_pairs(seed);
                for p in &mut pairs.pairs {
                    let t = ((p.render[1] - 0.3) / 0.4).clamp(0.0, 1.0);
                    p.jpeg = [p.render[0], p.render[1] * (1.0 - 0.2 * t), p.render[2]];
                }
                Ok(Kept { pairs, lens: None })
            },
        );
        assert_eq!(
            results[0].outcome,
            Outcome::Refused(TINTS_GREYS.to_string())
        );
        assert_eq!(
            results[0].line(),
            format!("Canon EOS R6m2 Faithful: {TINTS_GREYS}")
        );
        assert_eq!(heard.last(), Some(&Progress::Done(results[0].clone())));
        assert!(written(&store).is_empty());
        crate::testing::remove_dir_retry(&store);
    }

    #[test]
    fn under_twenty_fixed_frames_every_fixed_one_and_the_rest_adaptive() {
        let frames: Vec<Frame> = (0..80).map(|i| frame("a", i, i % 8 == 0)).collect();
        let s = sample(&frames, SAMPLE);
        assert_eq!(s.len(), SAMPLE);
        assert_eq!(s.iter().filter(|f| f.fixed).count(), 10);
    }

    #[test]
    fn a_look_is_named_for_the_body_and_the_style_once() {
        assert_eq!(
            look_name("Canon EOS R6m2", "Canon", "Canon Faithful"),
            "Canon EOS R6m2 Faithful"
        );
        assert_eq!(
            look_name("Fujifilm GFX100S II", "Fujifilm", "Fujifilm Reala Ace"),
            "Fujifilm GFX100S II Reala Ace"
        );
        // A body not spelled with the maker keeps the whole key.
        assert_eq!(
            look_name("ILCE-7M4", "Sony", "Sony Standard"),
            "ILCE-7M4 Sony Standard"
        );
        // Nothing a file name cannot hold, and nothing that climbs.
        assert_eq!(
            look_name("Odd/Cam: 2", "Canon", "Canon User Def. 1"),
            "Odd Cam 2 Canon User Def. 1"
        );
        // A maker with one rendering: the body's name alone.
        assert_eq!(
            look_name("Hasselblad X2D 100C", "Hasselblad", "Hasselblad"),
            "Hasselblad X2D 100C"
        );
        assert_eq!(
            look_name("X2D 100C", "Hasselblad", "Hasselblad"),
            "X2D 100C Hasselblad"
        );
        assert_eq!(sanitize("../..//x"), "x");
        assert_eq!(sanitize("  "), "Camera look");
        assert_eq!(sanitize("a..b"), "a.b");
        let name = look_name("Canon EOS R5", "Canon", "Canon Unknown (0x87)");
        assert!(greycard_edit_io::looks::path_for(&name).is_some(), "{name}");
    }

    /// A skipped group's line names the body and the style once, and a
    /// maker with one rendering by the body alone.
    #[test]
    fn a_skipped_line_names_the_style_without_its_maker() {
        let skipped = |camera: &str, maker: &str, style: &str| {
            GroupResult {
                camera: camera.into(),
                maker: maker.into(),
                style: style.into(),
                name: look_name(camera, maker, style),
                outcome: Outcome::Skipped("too few".into()),
                dropped: Vec::new(),
                left_out: 0,
                radial: Vec::new(),
                one_folder: false,
                replaced: None,
                in_fitted: false,
            }
            .line()
        };
        assert_eq!(
            skipped("Canon EOS R5", "Canon", "Canon Faithful"),
            "Canon EOS R5 Faithful: skipped, too few"
        );
        assert_eq!(
            skipped(
                "OM System OM-1",
                "OM Digital Solutions",
                "OM Digital Solutions Natural"
            ),
            "OM System OM-1 Natural: skipped, too few"
        );
        assert_eq!(
            skipped("Hasselblad X2D 100C", "Hasselblad", "Hasselblad"),
            "Hasselblad X2D 100C: skipped, too few"
        );
    }

    #[test]
    fn the_plan_fits_borrows_and_skips() {
        let group = |camera: &str, style: &str, n: usize| Group {
            camera: camera.into(),
            make: "Canon".into(),
            model: camera.into(),
            maker: "Canon".into(),
            style: style.into(),
            frames: (0..n)
                .map(|i| frame(&format!("{camera}/{}", i % 2), i, true))
                .collect(),
            look: None,
            recipe: false,
        };
        let groups = vec![
            group("Canon EOS R6m2", "Canon Faithful", 50),
            group("Canon EOS R5m2", "Canon Faithful", 8),
            group("Canon EOS R5m2", "Canon Standard", 8),
        ];
        let p = plan(&groups, &HashMap::new(), DisplayCurve::Channels, false);
        assert_eq!(p[0], Plan::Fit { replaces: None });
        assert_eq!(
            p[1],
            Plan::Borrow {
                from: "Canon EOS R6m2".into(),
                donor: 0,
                replaces: None,
            }
        );
        assert!(matches!(&p[2], Plan::Skip(why) if why.contains("8 frames")));
    }

    /// A run over groups that are all under the minimum develops
    /// nothing, writes nothing, and says why for each.
    #[test]
    fn a_run_with_too_few_frames_skips_and_says_so() {
        let dir = std::env::temp_dir().join(format!("greycard-match-run-{}", std::process::id()));
        let groups = vec![Group {
            camera: "Canon EOS R6m2".into(),
            make: "Canon".into(),
            model: "Canon EOS R6m2".into(),
            maker: "Canon".into(),
            style: "Canon Faithful".into(),
            frames: (0..3).map(|i| frame("a", i, true)).collect(),
            look: None,
            recipe: false,
        }];
        let mut heard = Vec::new();
        let results = run(
            &groups,
            &dir,
            Choices {
                curve: DisplayCurve::Channels,
                replace: false,
                chosen: &[],
                scope: Scope::Library,
            },
            None,
            &AtomicBool::new(false),
            &mut |p| heard.push(p),
        );
        assert_eq!(results.len(), 1);
        assert!(
            matches!(&results[0].outcome, Outcome::Skipped(why) if why.contains("3 frames")),
            "{:?}",
            results[0]
        );
        assert_eq!(heard, [Progress::Done(results[0].clone())]);
        assert!(!dir.exists());
        assert!(
            results[0].line().contains("skipped"),
            "{}",
            results[0].line()
        );
    }

    /// The synthetic camera: the develop through a fixed rendering, a
    /// gentle curve and a warm cast, which it puts on its greys too.
    fn camera_of(x: [f32; 3]) -> [f32; 3] {
        use greycard_match::color::{decode3, encode3};
        let lin = decode3(x);
        let warm = [lin[0] * 1.06, lin[1], lin[2] * 0.92];
        encode3(warm.map(|v| v.clamp(0.0, 1.0).powf(0.95)))
    }

    /// A style that tints its shadows and highlights apart (Fujifilm's
    /// Classic Neg.), over frames that show greys from dark to light:
    /// the fit follows the greys it saw, so its table is written, though
    /// its cast drifts past what the check allows on greys never seen.
    #[test]
    fn a_split_tone_on_greys_the_frames_show_is_kept() {
        use greycard_match::color::{decode3, encode3, from_oklab, oklab};
        let split = |x: [f32; 3]| {
            let mut lab = oklab(decode3(camera_of(x)));
            let t = ((lab[0] - 0.6) / 0.3).clamp(-1.0, 1.0);
            let fade = (1.0 - lab[1].hypot(lab[2]) / 0.15).clamp(0.0, 1.0);
            lab[1] += 0.003 * t * fade;
            lab[2] += 0.01 * t * fade;
            encode3(from_oklab(lab)).map(|v| v.clamp(0.0, 1.0))
        };
        let (mut x, mut y, mut ids) = (vec![], vec![], vec![]);
        for seed in 1..=24 {
            for p in synthetic_pairs(seed).pairs {
                x.push(p.render);
                y.push(split(p.render));
                ids.push(seed);
            }
        }
        // Greys from dark to light, spread over four of the frames.
        for k in 0..=1200 {
            let g = 0.05 + 0.9 * k as f32 / 1200.0;
            for d in [-0.004f32, 0.0, 0.004] {
                let r = [g + d, g, g - d];
                x.push(r);
                y.push(split(r));
                ids.push(1 + k % 4);
            }
        }
        let model = Model::fit(&x, &y, LutParams::default());
        let unseen = model.grey_axis();
        assert!(!unseen.holds(), "{unseen:?}");
        assert!(
            greys_hold("split", &model, &x, &y, &ids),
            "{:?}",
            model.grey_axis_on(&x, &y, &ids)
        );
        // The same greys, all from one frame, are no camera's grey.
        let one: Vec<usize> = ids.iter().map(|_| 1).collect();
        assert!(!greys_hold("split", &model, &x, &y, &one));
    }

    /// One synthetic frame's block pairs over a grid, spread through
    /// the cube by `seed`.
    fn synthetic_pairs(seed: usize) -> Pairs {
        let (rows, cols) = (8usize, 12usize);
        let mut pairs = Vec::new();
        for row in 0..rows {
            for col in 0..cols {
                let i = (seed * 97 + row * cols + col) as f32;
                let render = [
                    0.08 + 0.8 * (i * 0.618_034).fract(),
                    0.08 + 0.8 * (i * 0.414_214).fract(),
                    0.08 + 0.8 * (i * 0.267_949).fract(),
                ];
                pairs.push(greycard_match::Pair {
                    render,
                    jpeg: camera_of(render),
                    row,
                    col,
                });
            }
        }
        Pairs {
            pairs,
            rows,
            cols,
            total: rows * cols,
        }
    }

    fn synthetic_group(camera: &str, style: &str, n: usize) -> Group {
        Group {
            camera: camera.into(),
            make: "Canon".into(),
            model: camera.into(),
            maker: "Canon".into(),
            style: style.into(),
            frames: (0..n)
                .map(|i| Frame {
                    lens: Some("RF50mm F1.2 L USM".into()),
                    ..frame(if i % 2 == 0 { "a" } else { "b" }, i, true)
                })
                .collect(),
            look: None,
            recipe: false,
        }
    }

    fn scratch_store(what: &str) -> crate::testing::Scratch {
        crate::testing::scratch_dir(&format!("match-{what}"))
    }

    /// A run over `groups` whose every frame measures as a synthetic
    /// frame, except the ones `fails` names by index in the run.
    fn run_synthetic(
        groups: &[Group],
        store: &Path,
        replace: bool,
        fails: &[usize],
    ) -> (Vec<GroupResult>, Vec<Progress>) {
        run_synthetic_under(groups, store, DisplayCurve::Channels, replace, fails)
    }

    /// [`run_synthetic`] under a display curve.
    fn run_synthetic_under(
        groups: &[Group],
        store: &Path,
        curve: DisplayCurve,
        replace: bool,
        fails: &[usize],
    ) -> (Vec<GroupResult>, Vec<Progress>) {
        run_synthetic_chosen(groups, store, curve, replace, &[], fails)
    }

    /// [`run_synthetic_under`], with the groups the user chose.
    fn run_synthetic_chosen(
        groups: &[Group],
        store: &Path,
        curve: DisplayCurve,
        replace: bool,
        chosen: &[bool],
        fails: &[usize],
    ) -> (Vec<GroupResult>, Vec<Progress>) {
        let mut heard = Vec::new();
        let mut seed = 0;
        let results = run_with(
            groups,
            store,
            Choices {
                curve,
                replace,
                chosen,
                scope: Scope::Library,
            },
            &AtomicBool::new(false),
            &mut |p| heard.push(p),
            &mut |_| {
                seed += 1;
                if fails.contains(&seed) {
                    return Err("did not register".into());
                }
                Ok(Kept {
                    pairs: synthetic_pairs(seed),
                    lens: Some("RF50mm F1.2 L USM".into()),
                })
            },
        );
        (results, heard)
    }

    /// A table in `store` as a user would put one there, or as an
    /// earlier run would have written one.
    fn put_table(store: &Path, name: &str, title: &str) {
        let path = store.join(format!("{name}.cube"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut text = format!("TITLE \"{title}\"\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{r} {g} {b}\n"));
                }
            }
        }
        std::fs::write(path, text).unwrap();
    }

    /// A table as an earlier run of this fit wrote one: its line, the
    /// fit, and a title in its shape.
    fn put_fitted(store: &Path, name: &str, title: &str) {
        put_fitted_by(store, name, title, Some(FIT_VERSION));
    }

    /// A table the match wrote, declaring `fit`, or nothing as tables
    /// before the key did.
    fn put_fitted_by(store: &Path, name: &str, title: &str, fit: Option<u32>) {
        put_table(store, name, title);
        let path = store.join(format!("{name}.cube"));
        let fit = fit.map_or(String::new(), |f| format!("# fit: {f}\n"));
        let text = std::fs::read_to_string(&path).unwrap().replacen(
            "LUT_3D_SIZE",
            &format!("# {}\n{fit}LUT_3D_SIZE", greycard_edit::look::FITTED),
            1,
        );
        std::fs::write(path, text).unwrap();
    }

    /// A look's name in the folder the match writes in.
    fn at(name: &str) -> String {
        format!("{FITTED_FOLDER}/{name}")
    }

    /// The table files in the store, by path without the extension.
    fn written(store: &Path) -> Vec<String> {
        let mut names: Vec<String> = greycard_edit_io::looks::files_in(store)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        names.sort();
        names
    }

    fn title_in(store: &Path, name: &str) -> Option<String> {
        greycard_core::lut::Lut3d::load(&store.join(format!("{name}.cube")))
            .unwrap()
            .title
    }

    /// Two groups of one run that resolve to one file, here one named
    /// for the other's own name in another letter case as a sheet that
    /// did not check would let it: the first writes, the second fails
    /// with the reason in its line, and the first's table is left as it
    /// wrote it.
    #[test]
    fn two_groups_of_a_run_never_write_one_file() {
        let first = synthetic_group("Canon EOS R6m2", "Canon Faithful", 24);
        let mut second = synthetic_group("Canon EOS R6m2", "Canon Standard", 24);
        second.look = Some(format!("{FITTED_FOLDER}/{}", first.name().to_uppercase()));
        let groups = vec![first.clone(), second];
        let store = scratch_store("one-file");
        let (results, _) = run_synthetic(&groups, &store, false, &[]);
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { .. }),
            "{:?}",
            results[0]
        );
        let Outcome::Failed(why) = &results[1].outcome else {
            panic!("{:?}", results[1]);
        };
        assert!(why.contains("another group of this run"), "{why}");
        assert!(
            results[1].line().contains("not written"),
            "{}",
            results[1].line()
        );
        let name = format!("{FITTED_FOLDER}/{}", first.name());
        assert_eq!(written(&store), std::slice::from_ref(&name));
        let text = std::fs::read_to_string(store.join(format!("{name}.cube"))).unwrap();
        assert!(text.contains("Canon Faithful"), "{text}");
        assert!(!text.contains("Canon Standard"), "{text}");
    }

    /// Twenty-four synthetic frames of one body fit and write a table
    /// that reproduces the rendering; five of another body in the same
    /// style borrow it under their own name, the title saying where it
    /// was fitted; a third style with five frames is skipped.
    #[test]
    fn a_run_fits_borrows_and_skips_on_synthetic_frames() {
        let groups = vec![
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 24),
            synthetic_group("Canon EOS R6m2", "Canon Standard", 5),
        ];
        let store = scratch_store("store");
        let (results, heard) = run_synthetic(&groups, &store, false, &[]);
        // The fit, on its own body, reproducing the rendering.
        let Outcome::Fitted {
            frames,
            fitted,
            held_out,
        } = results[1].outcome
        else {
            panic!("{:?}", results[1]);
        };
        assert_eq!(frames, 24);
        assert!(fitted < 0.004, "fitted ΔE {fitted}");
        assert!(held_out.unwrap() < 0.006, "held out {held_out:?}");
        assert!(
            results[1].line().contains("held out over every frame"),
            "{}",
            results[1].line()
        );
        assert_eq!(results[1].radial.len(), 1);
        assert_eq!(results[1].radial[0].lens, "RF50mm F1.2 L USM");
        // The borrower, measured on its own frames.
        let Outcome::Borrowed { from, measured } = &results[0].outcome else {
            panic!("{:?}", results[0]);
        };
        assert_eq!(from, "Canon EOS R6m2");
        assert!(measured.unwrap() < 0.006, "{measured:?}");
        assert!(
            matches!(&results[2].outcome, Outcome::Skipped(_)),
            "{:?}",
            results[2]
        );
        // Every group was heard from, and the frames of the two that
        // were developed.
        let done = heard
            .iter()
            .filter(|p| matches!(p, Progress::Done(_)))
            .count();
        assert_eq!(done, 3);
        let frames_heard = heard
            .iter()
            .filter(|p| matches!(p, Progress::Frame { index, .. } if *index > 0))
            .count();
        assert_eq!(frames_heard, 24 + 5);
        // The bar counts across the groups: every frame's place from
        // nothing up, over the one total the run set out with.
        let counted: Vec<(usize, usize)> = heard
            .iter()
            .filter_map(|p| match p {
                Progress::Frame { done, total, .. } => Some((*done, *total)),
                _ => None,
            })
            .collect();
        // Each group says where it starts, then each frame once it is
        // developed; the bar ends full.
        assert_eq!(counted.len(), 24 + 5 + 2);
        assert!(counted.iter().all(|&(_, total)| total == 29));
        assert!(counted.windows(2).all(|w| w[0].0 <= w[1].0));
        assert_eq!(counted.first(), Some(&(0, 29)));
        assert_eq!(counted.last(), Some(&(29, 29)));
        // The fitted group's held-out fits are counted, nought to all.
        let held: Vec<usize> = heard
            .iter()
            .filter_map(|p| match p {
                Progress::Fit { done, of, .. } => {
                    assert_eq!(*of, 24);
                    Some(*done)
                }
                _ => None,
            })
            .collect();
        assert_eq!(held, (0..=24).collect::<Vec<_>>(), "in order, none lost");
        // The store holds two tables, each titled with where it was
        // fitted and from how many frames, and the fitted one renders
        // as the camera does.
        let titles: Vec<(String, Option<String>)> = greycard_edit_io::looks::list_in(&store)
            .into_iter()
            .map(|e| (e.name, e.title))
            .collect();
        assert_eq!(
            titles,
            [
                (
                    at("Canon EOS R5m2 Faithful"),
                    Some(
                        "Canon EOS R5m2 Faithful (fitted on Canon EOS R6m2, 24 frames)".to_string()
                    )
                ),
                (
                    at("Canon EOS R6m2 Faithful"),
                    Some(
                        "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 24 frames)".to_string()
                    )
                ),
            ]
        );
        let table =
            greycard_core::lut::Lut3d::load(&store.join("fitted/Canon EOS R6m2 Faithful.cube"))
                .unwrap();
        assert_eq!(table.size, greycard_match::LUT_SIZE);
        // The table does to a color what the camera does: a node
        // inside the data, red fastest.
        let n = table.size;
        let (r, g, b) = (16usize, 13, 10);
        let input = [r, g, b].map(|v| v as f32 / (n - 1) as f32);
        let want = camera_of(input);
        let got = table.data[(b * n + g) * n + r];
        for c in 0..3 {
            assert!((got[c] - want[c]).abs() < 0.01, "{got:?} against {want:?}");
        }
        crate::testing::remove_dir_retry(&store);
    }

    /// An unchecked group is skipped as a small one is: not developed,
    /// not written, and said. A checked group that borrows from an
    /// unchecked donor still borrows, the donor read and fitted in
    /// memory and its own table not written.
    #[test]
    fn an_unchecked_group_is_neither_fitted_nor_written() {
        let groups = vec![
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 24),
            synthetic_group("Canon EOS R6m2", "Canon Standard", 30),
        ];
        let none = HashMap::new();
        let ch = DisplayCurve::Channels;
        // Everything checked: as before.
        let p = plan_chosen(
            &groups,
            &none,
            ch,
            false,
            &[true, true, true],
            Scope::Library,
        );
        assert!(matches!(p[0], Plan::Borrow { donor: 1, .. }));
        assert!(p[1].is_fit() && p[2].is_fit());
        // The Standard group unchecked is skipped; nothing else moves.
        let p = plan_chosen(
            &groups,
            &none,
            ch,
            false,
            &[true, true, false],
            Scope::Library,
        );
        assert!(matches!(&p[2], Plan::Skip(why) if why == NOT_CHOSEN));
        assert!(p[1].is_fit());
        // The donor unchecked: the borrower still borrows from it, and
        // the donor is read only.
        let p = plan_chosen(
            &groups,
            &none,
            ch,
            false,
            &[true, false, true],
            Scope::Library,
        );
        assert!(matches!(p[0], Plan::Borrow { donor: 1, .. }), "{p:?}");
        assert_eq!(p[1], Plan::Donor);
        // Nobody borrows from it: it is skipped, not read.
        let p = plan_chosen(
            &groups,
            &none,
            ch,
            false,
            &[false, false, true],
            Scope::Library,
        );
        assert!(matches!(&p[0], Plan::Skip(w) if w == NOT_CHOSEN));
        assert!(matches!(&p[1], Plan::Skip(w) if w == NOT_CHOSEN));
        // A borrower unchecked borrows nothing.
        let p = plan_chosen(
            &groups,
            &none,
            ch,
            false,
            &[false, true, true],
            Scope::Library,
        );
        assert!(matches!(&p[0], Plan::Skip(w) if w == NOT_CHOSEN));

        // Run it: only the checked group's table is written, the frames
        // of the skipped ones are never developed.
        let store = scratch_store("chosen");
        let (results, heard) =
            run_synthetic_chosen(&groups, &store, ch, false, &[false, true, false], &[]);
        assert!(matches!(results[1].outcome, Outcome::Fitted { .. }));
        assert!(matches!(&results[0].outcome, Outcome::Skipped(w) if w == NOT_CHOSEN));
        assert!(matches!(&results[2].outcome, Outcome::Skipped(w) if w == NOT_CHOSEN));
        let developed = heard
            .iter()
            .filter(|p| matches!(p, Progress::Frame { index, .. } if *index > 0))
            .count();
        assert_eq!(developed, 24);
        assert_eq!(written(&store), [at("Canon EOS R6m2 Faithful")]);
        crate::testing::remove_dir_retry(&store);

        // The donor unchecked, its borrower checked: the borrower's
        // table is written, from the donor's frames, and the donor's
        // is not.
        let store = scratch_store("donor");
        let (results, heard) =
            run_synthetic_chosen(&groups, &store, ch, false, &[true, false, false], &[]);
        assert!(
            matches!(&results[0].outcome, Outcome::Borrowed { from, .. } if from == "Canon EOS R6m2"),
            "{:?}",
            results[0]
        );
        assert!(matches!(&results[1].outcome, Outcome::Skipped(w) if w.contains("not chosen")));
        let developed = heard
            .iter()
            .filter(|p| matches!(p, Progress::Frame { index, .. } if *index > 0))
            .count();
        assert_eq!(developed, 24 + 5);
        assert_eq!(written(&store), [at("Canon EOS R5m2 Faithful")]);
        crate::testing::remove_dir_retry(&store);
    }

    /// A borrower whose donor's frames all failed to register is not
    /// developed, and the run's total comes down by its frames, so the
    /// bar still ends full.
    #[test]
    fn the_total_comes_down_for_a_borrower_with_no_donor() {
        let groups = vec![
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 24),
            synthetic_group("Canon EOS R7", "Canon Standard", 5),
            synthetic_group("Canon EOS R6m2", "Canon Standard", 24),
        ];
        let store = scratch_store("no-donor");
        // The run develops the fitting groups first: the Faithful
        // donor's frames are the first 24 measured, and all fail.
        let fails: Vec<usize> = (1..=24).collect();
        let (results, heard) = run_synthetic(&groups, &store, false, &fails);
        assert!(matches!(results[1].outcome, Outcome::Skipped(_)));
        assert!(matches!(results[0].outcome, Outcome::Skipped(_)));
        assert!(matches!(results[2].outcome, Outcome::Borrowed { .. }));
        let counted: Vec<(usize, usize)> = heard
            .iter()
            .filter_map(|p| match p {
                Progress::Frame { done, total, .. } => Some((*done, *total)),
                _ => None,
            })
            .collect();
        assert_eq!(counted.first(), Some(&(0, 58)));
        // Once the first borrower is passed over, the second's frames
        // are counted over what is left.
        assert_eq!(counted.last(), Some(&(53, 53)));
        assert!(counted.windows(2).all(|w| w[0].0 <= w[1].0));
        crate::testing::remove_dir_retry(&store);
    }

    /// The donorless borrower last: the total comes down after every
    /// frame is developed, and the bar is still told, so it ends full.
    #[test]
    fn the_bar_ends_full_when_the_last_group_is_passed_over() {
        let groups = vec![
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 24),
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
            synthetic_group("Canon EOS R6m2", "Canon Standard", 24),
            synthetic_group("Canon EOS R7", "Canon Standard", 5),
        ];
        let store = scratch_store("last-passed-over");
        // The Standard donor's frames are the 25th to 48th measured.
        let fails: Vec<usize> = (25..=48).collect();
        let (results, heard) = run_synthetic(&groups, &store, false, &fails);
        assert!(matches!(results[3].outcome, Outcome::Skipped(_)));
        let last = heard
            .iter()
            .rev()
            .find_map(|p| match p {
                Progress::Frame { done, total, .. } | Progress::Bar { done, total } => {
                    Some((*done, *total))
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(last, (53, 53));
        assert!(matches!(heard.last(), Some(Progress::Done(_))));
        crate::testing::remove_dir_retry(&store);
    }

    /// Stop pressed while frames are being developed ends the run
    /// there, writing nothing; pressed during a fit, the fit finishes
    /// and writes its look, as the sheet's words say it will.
    #[test]
    fn stop_during_frames_writes_nothing_and_during_a_fit_waits_for_it() {
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 24)];
        let run = |stop_in_fit: bool| {
            let store = scratch_store(if stop_in_fit {
                "stop-fit"
            } else {
                "stop-frames"
            });
            let cancel = AtomicBool::new(false);
            let mut seed = 0;
            let mut heard = Vec::new();
            let results = run_with(
                &groups,
                &store,
                Choices {
                    curve: DisplayCurve::Channels,
                    replace: false,
                    chosen: &[],
                    scope: Scope::Library,
                },
                &cancel,
                &mut |p| {
                    if stop_in_fit && matches!(p, Progress::Fit { .. }) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    heard.push(p);
                },
                &mut |_| {
                    seed += 1;
                    if !stop_in_fit && seed == 3 {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    Ok(Kept {
                        pairs: synthetic_pairs(seed),
                        lens: Some("RF50mm F1.2 L USM".into()),
                    })
                },
            );
            let written = written(&store).len();
            crate::testing::remove_dir_retry(&store);
            (results, heard, written)
        };
        let (results, heard, written) = run(false);
        assert!(matches!(results[0].outcome, Outcome::Canceled));
        assert_eq!(written, 0);
        assert!(!heard.iter().any(|p| matches!(p, Progress::Fit { .. })));
        let (results, heard, written) = run(true);
        assert!(matches!(results[0].outcome, Outcome::Fitted { .. }));
        assert_eq!(written, 1);
        let held = heard
            .iter()
            .filter(|p| matches!(p, Progress::Fit { .. }))
            .count();
        assert_eq!(held, 25, "every held-out fit is still counted");
    }

    /// The store's rules, one case each: what is there, and whether a
    /// fit or a borrow for this body may write over it.
    #[test]
    fn the_store_decides_what_a_run_may_replace() {
        let own_fit = |frames| Existing::Fitted {
            on: "Canon EOS R6m2".into(),
            frames: Some(frames),
            made_for: MadeFor::Curve(CH),
            fit: FIT_VERSION,
            group: None,
        };
        let r6 = "Canon EOS R6m2";
        // (a) A fit of this body replaces a fit of this body from no
        // more frames, and is refused over one from more.
        assert_eq!(
            may_write(Some(&own_fit(30)), r6, false, 30, CH, false),
            Ok(None)
        );
        assert_eq!(
            may_write(Some(&own_fit(30)), r6, false, 40, CH, false),
            Ok(None)
        );
        let refused = may_write(Some(&own_fit(30)), r6, false, 24, CH, false).unwrap_err();
        assert!(
            refused.contains("from 30 frames, more than 24"),
            "{refused}"
        );
        // A title from before the count is replaced by any fit.
        let untold = Existing::Fitted {
            on: r6.into(),
            frames: None,
            made_for: MadeFor::Curve(CH),
            fit: FIT_VERSION,
            group: None,
        };
        assert_eq!(may_write(Some(&untold), r6, false, 20, CH, false), Ok(None));
        // An earlier fit's table is replaced by this fit from fewer
        // frames; a borrow still does not replace it.
        let earlier = Existing::Fitted {
            on: r6.into(),
            frames: Some(40),
            made_for: MadeFor::Curve(CH),
            fit: FIT_VERSION - 1,
            group: None,
        };
        assert_eq!(
            may_write(Some(&earlier), r6, false, 24, CH, false),
            Ok(None)
        );
        assert!(may_write(Some(&earlier), r6, true, 0, CH, false).is_err());
        // Fit 3 measured a lifted frame without its lift; fit 4's
        // table from fewer frames replaces it.
        let fit3 = Existing::Fitted {
            on: r6.into(),
            frames: Some(40),
            made_for: MadeFor::Curve(CH),
            fit: 3,
            group: None,
        };
        assert_eq!(may_write(Some(&fit3), r6, false, 24, CH, false), Ok(None));
        // A table borrowed from another body is replaced by a fit and
        // by another borrow.
        let borrowed = Existing::Fitted {
            on: "Canon EOS R5m2".into(),
            frames: Some(60),
            made_for: MadeFor::Curve(CH),
            fit: FIT_VERSION,
            group: None,
        };
        assert_eq!(
            may_write(Some(&borrowed), r6, false, 20, CH, false),
            Ok(None)
        );
        assert_eq!(may_write(Some(&borrowed), r6, true, 0, CH, false), Ok(None));
        // (b) A borrow never replaces this body's own fit.
        let refused = may_write(Some(&own_fit(20)), r6, true, 0, CH, false).unwrap_err();
        assert!(refused.contains("fitted on this body itself"), "{refused}");
        // (c) Nothing replaces a table the match did not write.
        let refused = may_write(Some(&Existing::Own), r6, false, 40, CH, false).unwrap_err();
        assert!(refused.contains("did not write"), "{refused}");
        assert!(may_write(Some(&Existing::Own), r6, true, 0, CH, false).is_err());
        // With "Replace existing looks" on, each refusal is a
        // replacement with its warning.
        for (existing, borrow, frames) in [
            (own_fit(30), false, 24),
            (own_fit(20), true, 0),
            (Existing::Own, false, 40),
        ] {
            let warned = may_write(Some(&existing), r6, borrow, frames, CH, true).unwrap();
            assert!(warned.unwrap().starts_with("replaces"));
        }
        // Nothing there: write.
        assert_eq!(may_write(None, r6, true, 0, CH, false), Ok(None));
        // (d) A table that declares another curve where this curve's
        // would go (one tagged by hand) is left alone, as a user's own
        // is; a run never writes over another curve's table.
        let agx = DisplayCurve::Agx;
        for (borrow, frames) in [(false, 40), (true, 0)] {
            let refused =
                may_write(Some(&own_fit(30)), r6, borrow, frames, agx, false).unwrap_err();
            assert!(
                refused.starts_with("the table there was fitted under per channel"),
                "{refused}"
            );
        }
        assert!(may_write(Some(&Existing::Own), r6, false, 40, agx, false).is_err());
    }

    /// A run under a display curve develops every frame under it and
    /// writes it into the table's header with the body the table is
    /// for, its style, and the body and frames it was fitted on; the
    /// finish then applies the table only under that curve. A borrow
    /// says the body it is for and the body it was fitted on apart.
    #[test]
    fn a_table_declares_the_curve_and_the_body_it_was_fitted_for() {
        use greycard_core::lut::declared;
        use greycard_edit::look::key;
        let groups = vec![
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 22),
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
        ];
        let store = scratch_store("declared");
        let (results, _) = run_synthetic_under(&groups, &store, DisplayCurve::Agx, false, &[]);
        assert!(matches!(results[0].outcome, Outcome::Fitted { .. }));
        let read = |name: &str| {
            greycard_core::lut::Lut3d::load(&store.join(format!("{}.cube", at(name))))
                .unwrap()
                .comments
        };
        // Under AgX each look's table goes beside its own file, as its
        // AgX variant.
        let own = read("Canon EOS R6m2 Faithful.agx");
        assert!(!written(&store).contains(&at("Canon EOS R6m2 Faithful")));
        assert!(greycard_edit::look::is_fitted(&own));
        assert_eq!(declared(&own, key::DISPLAY_CURVE), Some("agx"));
        assert_eq!(declared(&own, key::MAKE), Some("Canon"));
        assert_eq!(declared(&own, key::MODEL), Some("Canon EOS R6m2"));
        assert_eq!(declared(&own, key::STYLE), Some("Canon Faithful"));
        assert_eq!(declared(&own, key::FITTED_ON), Some("Canon EOS R6m2"));
        assert_eq!(declared(&own, key::FRAMES), Some("22"));
        assert_eq!(greycard_edit::look::fit_version(&own), Some(FIT_VERSION));
        assert_eq!(MadeFor::read(&own), MadeFor::Curve(DisplayCurve::Agx));
        let borrowed = read("Canon EOS R5m2 Faithful.agx");
        assert_eq!(declared(&borrowed, key::MODEL), Some("Canon EOS R5m2"));
        assert_eq!(declared(&borrowed, key::FITTED_ON), Some("Canon EOS R6m2"));
        assert_eq!(declared(&borrowed, key::DISPLAY_CURVE), Some("agx"));
        // The store reads the header back, not the title.
        let existing = existing_in(&store);
        assert_eq!(
            existing.get(&at("Canon EOS R5m2 Faithful.agx")),
            Some(&Existing::Fitted {
                on: "Canon EOS R6m2".into(),
                frames: Some(22),
                made_for: MadeFor::Curve(DisplayCurve::Agx),
                fit: FIT_VERSION,
                group: Some(("Canon EOS R5m2".into(), "Canon Faithful".into())),
            })
        );
        // A run under per channel writes each look's own file beside
        // its AgX table, and the AgX tables are as they were: one look
        // name, a table per curve.
        let p = plan(&groups, &existing, CH, false);
        assert_eq!(p[0], Plan::Fit { replaces: None });
        let before = std::fs::read(store.join("fitted/Canon EOS R6m2 Faithful.agx.cube")).unwrap();
        let (results, _) = run_synthetic(&groups, &store, false, &[]);
        assert!(matches!(results[0].outcome, Outcome::Fitted { .. }));
        assert!(matches!(results[1].outcome, Outcome::Borrowed { .. }));
        assert_eq!(
            std::fs::read(store.join("fitted/Canon EOS R6m2 Faithful.agx.cube")).unwrap(),
            before
        );
        assert_eq!(
            written(&store),
            [
                at("Canon EOS R5m2 Faithful"),
                at("Canon EOS R5m2 Faithful.agx"),
                at("Canon EOS R6m2 Faithful"),
                at("Canon EOS R6m2 Faithful.agx"),
            ]
        );
        assert_eq!(
            MadeFor::read(&read("Canon EOS R6m2 Faithful")),
            MadeFor::Curve(CH)
        );
        // And the look list reads them as two looks of two tables.
        let entries = greycard_edit_io::looks::list_in(&store);
        assert_eq!(
            greycard_edit::look::curves_of(&entries, &at("Canon EOS R6m2 Faithful")),
            [CH, DisplayCurve::Agx]
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// The match writes the line that tells a fitted table apart, and
    /// the edit crate, which cannot depend on the match, reads the
    /// same text.
    #[test]
    fn the_fitted_line_is_the_same_text_on_both_sides() {
        assert_eq!(greycard_match::cube::FITTED, greycard_edit::look::FITTED);
    }

    /// A table as the look list has it, from its title and header.
    fn table(name: &str, title: &str, header: &[&str]) -> Entry {
        greycard_edit::look::entry_of(
            name,
            PathBuf::new(),
            greycard_core::lut::Info {
                title: Some(title.into()),
                size: 33,
                encoding: Default::default(),
                primaries: Default::default(),
                kind: greycard_core::lut::Kind::Cube3d,
                comments: std::iter::once(greycard_edit::look::FITTED)
                    .chain(header.iter().copied())
                    .map(str::to_string)
                    .collect(),
            },
        )
    }

    /// A refit runs over the look's own group when it has the frames,
    /// else over it and the donor it borrows from. The group is found
    /// by the look's name, by the name in its title, or by the body and
    /// style its header declares, and a look found by anything but its
    /// name is written under its own name. A look nothing in the scope
    /// makes has no refit there.
    #[test]
    fn a_refit_runs_over_the_looks_group_and_its_donor() {
        let groups = vec![
            synthetic_group("Canon EOS R5", "Canon Faithful", 21),
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 23),
            synthetic_group("Canon EOS R6m2", "Canon Standard", 30),
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
            synthetic_group("Canon EOS R7", "Canon Standard", 5),
        ];
        let names =
            |gs: Option<Vec<Group>>| gs.map(|gs| gs.iter().map(Group::name).collect::<Vec<_>>());
        let old = |name: &str, camera: &str| {
            table(
                name,
                &format!("{name} (fitted on {camera}, 40 frames)"),
                &[],
            )
        };
        let refit = |name: &str, tables: &[Entry]| {
            let tables: Vec<&Entry> = tables.iter().collect();
            names(refit_groups(&groups, name, &tables))
        };
        assert_eq!(
            refit(
                "Canon EOS R6m2 Faithful",
                &[old("Canon EOS R6m2 Faithful", "Canon EOS R6m2")]
            ),
            Some(vec!["Canon EOS R6m2 Faithful".to_string()])
        );
        assert_eq!(
            refit(
                "Canon EOS R5m2 Faithful",
                &[old("Canon EOS R5m2 Faithful", "Canon EOS R6m2")]
            ),
            Some(vec![
                "Canon EOS R6m2 Faithful".to_string(),
                "Canon EOS R5m2 Faithful".to_string()
            ])
        );
        assert_eq!(
            refit("Canon EOS R7 Standard", &[]),
            Some(vec![
                "Canon EOS R6m2 Standard".to_string(),
                "Canon EOS R7 Standard".to_string()
            ])
        );
        // Renamed: found by the name its title still gives, written
        // under the name the user gave it.
        let mut renamed = old("Canon EOS R6m2 Faithful", "Canon EOS R6m2");
        renamed.name = "My R6".into();
        assert_eq!(refit("My R6", &[renamed]), Some(vec!["My R6".to_string()]));
        // Renamed and retitled: found by its header.
        let declared = table(
            "Warm R6",
            "Warm R6",
            &[
                "make: Canon",
                "model: Canon EOS R6m2",
                "style: Canon Standard",
            ],
        );
        assert_eq!(
            refit("Warm R6", &[declared]),
            Some(vec!["Warm R6".to_string()])
        );
        // An early trial's table: fitted, but its title names a body
        // no group here has, and it declares nothing.
        let trial = table("r6ii-faithful", "Canon EOS R6 Mark II Faithful", &[]);
        assert_eq!(refit("r6ii-faithful", &[trial]), None);
        assert_eq!(refit("Slide Warm", &[]), None);
        // The pair plans as the donor's fit and the borrow.
        let pair = refit_groups(&groups, "Canon EOS R5m2 Faithful", &[]).unwrap();
        let p = plan(&pair, &HashMap::new(), DisplayCurve::Agx, false);
        assert!(p[0].is_fit());
        assert!(matches!(&p[1], Plan::Borrow { from, .. } if from == "Canon EOS R6m2"));
    }

    /// A refit over a look that a full disk cuts short leaves the table
    /// that was there; one whose name was taken since is left too, and
    /// neither leaves a part file, nor is one a killed fit left listed.
    #[test]
    fn a_failed_write_leaves_the_table_that_was_there() {
        let store = scratch_store("write-fails");
        let x: Vec<[f32; 3]> = (0..2000u32)
            .map(|i| [i % 13, i % 11, i % 7].map(|v| 0.05 + v as f32 / 14.0))
            .collect();
        let model = Model::fit(&x, &x, LutParams::default());
        let g = group_of(Vec::new());
        let write = |over| {
            let agx = DisplayCurve::Agx;
            write_look(&store, "My R6", &g, &g.camera, 22, agx, &model, over)
        };
        let path = write(false).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(!before.is_empty());
        greycard_edit::fail_next_write(true);
        let e = write(true).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::StorageFull);
        let e = write(false).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read_dir(&store).unwrap().count(), 1);
        std::fs::write(store.join(".~My R6.agx.cube.4242-0.tmp"), &before).unwrap();
        assert_eq!(greycard_edit_io::looks::list_in(&store).len(), 1);
        write(true).unwrap();
        crate::testing::remove_dir_retry(&store);
    }

    /// A refit of a renamed look under AgX writes the AgX table under
    /// the look's own name, beside the table it had.
    #[test]
    fn a_refit_of_a_renamed_look_writes_beside_it() {
        let store = scratch_store("renamed");
        put_fitted(
            &store,
            "My R6",
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 22 frames)",
        );
        let tables = greycard_edit_io::looks::list_in(&store);
        let tables: Vec<&Entry> = tables.iter().collect();
        let all = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        let groups = refit_groups(&all, "My R6", &tables).unwrap();
        let (results, _) = run_synthetic_under(&groups, &store, DisplayCurve::Agx, false, &[]);
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { .. }),
            "{results:?}"
        );
        assert!(store.join("My R6.agx.cube").is_file());
        assert!(!store.join("Canon EOS R6m2 Faithful.agx.cube").exists());
        assert_eq!(
            title_in(&store, "My R6").as_deref(),
            Some("Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 22 frames)")
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// The same for a look in a folder of the store: its tables there
    /// are read by the plan, the new one is written beside them titled
    /// without the folder, and a table there the match did not write is
    /// left alone.
    #[test]
    fn a_refit_of_a_look_in_a_folder_writes_in_it() {
        let store = scratch_store("in-folder");
        std::fs::create_dir_all(store.join("Mine")).unwrap();
        put_fitted(
            &store,
            "Mine/My R6",
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 22 frames)",
        );
        let tables = greycard_edit_io::looks::list_in(&store);
        let tables: Vec<&Entry> = tables.iter().collect();
        assert_eq!(tables[0].name, "Mine/My R6");
        let all = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        let groups = refit_groups(&all, "Mine/My R6", &tables).unwrap();
        let agx = DisplayCurve::Agx;
        let (results, _) = run_synthetic_under(&groups, &store, agx, false, &[]);
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { .. }),
            "{results:?}"
        );
        assert!(store.join("Mine").join("My R6.agx.cube").is_file());
        assert_eq!(
            title_in(&store, "Mine/My R6.agx").as_deref(),
            Some("My R6 (fitted on Canon EOS R6m2, 22 frames)")
        );
        // The user's own table where it would go, then one that will
        // not read.
        put_table(&store, "Mine/My R6.agx", "Mine");
        for text in [None, Some("not a table")] {
            let path = store.join("Mine").join("My R6.agx.cube");
            if let Some(text) = text {
                std::fs::write(&path, text).unwrap();
            }
            let before = std::fs::read(&path).unwrap();
            let (results, _) = run_synthetic_under(&groups, &store, agx, false, &[]);
            assert!(
                matches!(&results[0].outcome, Outcome::Skipped(why) if why.contains("left alone")),
                "{results:?}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        crate::testing::remove_dir_retry(&store);
    }

    /// A look whose name's folder is not there (a sidecar's name) makes
    /// no folder in the store, and the line says the folder is not
    /// found.
    #[test]
    fn a_refit_into_a_missing_folder_makes_none() {
        let store = scratch_store("missing");
        let mut g = synthetic_group("Canon EOS R6m2", "Canon Faithful", 22);
        g.look = Some("Made/Up/My R6".into());
        let (results, _) = run_synthetic(&[g], &store, false, &[]);
        let not_found = std::io::Error::from(std::io::ErrorKind::NotFound).to_string();
        assert_eq!(
            results[0].outcome,
            Outcome::Failed(not_found),
            "{results:?}"
        );
        assert!(!results[0].in_fitted);
        assert!(!store.join("Made").exists());
        crate::testing::remove_dir_retry(&store);
    }

    /// The first fit makes the match's folder, and the look folder
    /// itself when it is not there yet, and writes in it.
    #[test]
    fn the_first_fit_makes_its_folder() {
        let scratch = scratch_store("first");
        let store = scratch.join("looks");
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        let (results, _) = run_synthetic(&groups, &store, false, &[]);
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { .. }),
            "{results:?}"
        );
        assert_eq!(written(&store), [at("Canon EOS R6m2 Faithful")]);
        assert!(results[0].in_fitted);
        crate::testing::remove_dir_retry(&scratch);
    }

    /// The match's folder a link to another place is not written
    /// through, as Rename and Remove act on nothing behind it; the look
    /// folder itself a link is the user's, and written in.
    #[cfg(unix)]
    #[test]
    fn a_linked_fitted_folder_is_not_written_through() {
        let scratch = scratch_store("linked-fitted");
        let store = scratch.join("looks");
        let elsewhere = scratch.join("elsewhere");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, store.join(FITTED_FOLDER)).unwrap();
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        let (results, _) = run_synthetic(&groups, &store, false, &[]);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string();
        assert_eq!(results[0].outcome, Outcome::Failed(denied), "{results:?}");
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        // A dangling link is not made into a folder either.
        std::fs::remove_dir(&elsewhere).unwrap();
        let (results, _) = run_synthetic(&groups, &store, false, &[]);
        assert!(
            matches!(results[0].outcome, Outcome::Failed(_)),
            "{results:?}"
        );
        assert!(!elsewhere.exists());
        // The look folder a link: the fit lands in the folder it names.
        let real = scratch.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = scratch.join("looks-link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (results, _) = run_synthetic(&groups, &link, false, &[]);
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { .. }),
            "{results:?}"
        );
        assert_eq!(written(&real), [at("Canon EOS R6m2 Faithful")]);
        crate::testing::remove_dir_retry(&scratch);
    }

    /// A refit of a look behind a folder linked into the store writes
    /// nothing, there or where the link points, as Rename and Remove
    /// act on nothing there.
    #[cfg(unix)]
    #[test]
    fn a_refit_behind_a_linked_folder_writes_nothing() {
        let store = scratch_store("linked");
        let elsewhere = scratch_store("linked-target");
        put_fitted(
            &elsewhere,
            "My R6",
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 22 frames)",
        );
        std::os::unix::fs::symlink(&elsewhere, store.join("Linked")).unwrap();
        let tables = greycard_edit_io::looks::list_in(&store);
        let tables: Vec<&Entry> = tables.iter().collect();
        assert_eq!(tables[0].name, "Linked/My R6");
        let all = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        let groups = refit_groups(&all, "Linked/My R6", &tables).unwrap();
        let agx = DisplayCurve::Agx;
        let (results, _) = run_synthetic_under(&groups, &store, agx, false, &[]);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string();
        assert_eq!(results[0].outcome, Outcome::Failed(denied), "{results:?}");
        assert!(!elsewhere.join("My R6.agx.cube").exists());
        crate::testing::remove_dir_retry(&store);
        crate::testing::remove_dir_retry(&elsewhere);
    }

    /// The plan reads the store: a user's own table under a group's
    /// name keeps the group from being written, on the plan's line,
    /// and a run leaves the table as it was; with replace on, the run
    /// writes over it and says so.
    #[test]
    fn a_users_own_table_is_left_alone_unless_replace_is_on() {
        let store = scratch_store("own");
        // A title in the match's shape without the match's line is the
        // user's too: only the line says the match wrote a table.
        put_table(
            &store,
            &at("Canon EOS R6m2 Faithful"),
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 10 frames)",
        );
        assert_eq!(
            existing_in(&store).get(&at("Canon EOS R6m2 Faithful")),
            Some(&Existing::Own)
        );
        put_table(&store, &at("Canon EOS R6m2 Faithful"), "My Faithful");
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        let p = plan(&groups, &existing_in(&store), CH, false);
        assert!(
            matches!(&p[0], Plan::Skip(why) if why.contains("did not write")),
            "{p:?}"
        );
        let (results, heard) = run_synthetic(&groups, &store, false, &[]);
        assert!(matches!(&results[0].outcome, Outcome::Skipped(_)));
        assert!(!heard.iter().any(|p| matches!(p, Progress::Frame { .. })));
        assert_eq!(
            title_in(&store, &at("Canon EOS R6m2 Faithful")).as_deref(),
            Some("My Faithful")
        );
        let p = plan(&groups, &existing_in(&store), CH, true);
        assert!(matches!(&p[0], Plan::Fit { replaces: Some(_) }), "{p:?}");
        let (results, _) = run_synthetic(&groups, &store, true, &[]);
        assert!(matches!(results[0].outcome, Outcome::Fitted { .. }));
        assert!(
            results[0].line().contains("replaces a table of that name"),
            "{}",
            results[0].line()
        );
        assert_eq!(
            title_in(&store, &at("Canon EOS R6m2 Faithful")).as_deref(),
            Some("Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 22 frames)")
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// A table put under a look's name while its fit is out, by hand or
    /// by another copy of the app, is not written over, with replace on
    /// too: the user was not told of it. The line says why, and nothing
    /// is left beside it.
    #[test]
    fn a_table_come_during_the_fit_is_left() {
        let store = scratch_store("come-during");
        let name = at("Canon EOS R6m2 Faithful");
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        // The match's own is one a plan that knew of it would replace.
        let ours = "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 10 frames)";
        for (replace, fitted) in [(false, false), (true, false), (false, true)] {
            let title = if fitted { ours } else { "Theirs" };
            let _ = std::fs::remove_file(store.join(format!("{name}.cube")));
            let mut seed = 0;
            let results = run_with(
                &groups,
                &store,
                Choices {
                    curve: CH,
                    replace,
                    chosen: &[],
                    scope: Scope::Library,
                },
                &AtomicBool::new(false),
                &mut |_| {},
                &mut |_| {
                    seed += 1;
                    if seed == 1 && fitted {
                        put_fitted(&store, &name, title);
                    } else if seed == 1 {
                        put_table(&store, &name, title);
                    }
                    Ok(Kept {
                        pairs: synthetic_pairs(seed),
                        lens: None,
                    })
                },
            );
            let Outcome::Failed(why) = &results[0].outcome else {
                panic!("{results:?}");
            };
            assert_eq!(why.contains("left alone"), !fitted, "{why}");
            assert_eq!(title_in(&store, &name).as_deref(), Some(title));
            let folder = std::fs::read_dir(store.join(FITTED_FOLDER)).unwrap();
            assert_eq!(folder.count(), 1);
        }
        crate::testing::remove_dir_retry(&store);
    }

    /// A table of the user's own at the top of the store, under the name
    /// a body's look has, is not where the match writes and is left as it
    /// is, with replace on too; the fitted one goes in its folder.
    #[test]
    fn a_users_own_table_at_the_top_is_not_in_the_way() {
        let store = scratch_store("own-top");
        put_table(&store, "Canon EOS R6m2 Faithful", "My Faithful");
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        for replace in [false, true] {
            let (results, _) = run_synthetic(&groups, &store, replace, &[]);
            assert!(
                matches!(results[0].outcome, Outcome::Fitted { .. }),
                "{results:?}"
            );
            assert_eq!(results[0].replaced, None);
            assert_eq!(
                title_in(&store, "Canon EOS R6m2 Faithful").as_deref(),
                Some("My Faithful")
            );
        }
        assert_eq!(
            written(&store),
            [
                "Canon EOS R6m2 Faithful".to_string(),
                at("Canon EOS R6m2 Faithful")
            ]
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// Where a group's look is kept: in the match's folder; at the top
    /// when the match's tables for it are there and not in the folder,
    /// whichever curve they are for; where a refit asked, whatever is
    /// where. The group's label says no folder.
    #[test]
    fn a_look_is_kept_in_the_folder_unless_it_is_at_the_top_already() {
        let mut g = synthetic_group("Canon EOS R6m2", "Canon Faithful", 1);
        let bare = "Canon EOS R6m2 Faithful";
        let fitted = |made_for| Existing::Fitted {
            on: "Canon EOS R6m2".into(),
            frames: Some(22),
            made_for,
            fit: FIT_VERSION,
            group: None,
        };
        let agx = || fitted(MadeFor::Curve(DisplayCurve::Agx));
        let in_store = |files: &[(&str, Existing)]| -> HashMap<String, Existing> {
            files
                .iter()
                .map(|(n, e)| (n.to_string(), e.clone()))
                .collect()
        };
        assert_eq!(stored_name(&g, &in_store(&[])), at(bare));
        let top = in_store(&[("Canon EOS R6m2 Faithful.agx", agx())]);
        assert_eq!(stored_name(&g, &top), bare);
        let own = in_store(&[(bare, Existing::Own)]);
        assert_eq!(stored_name(&g, &own), at(bare));
        let both = in_store(&[
            (bare, fitted(MadeFor::Curve(CH))),
            ("fitted/Canon EOS R6m2 Faithful.agx", agx()),
        ]);
        assert_eq!(stored_name(&g, &both), at(bare));
        g.look = Some(bare.to_string());
        assert_eq!(stored_name(&g, &both), bare);
        g.look = Some("Mine/My R6".into());
        assert_eq!(stored_name(&g, &both), "Mine/My R6");
        assert_eq!((g.name(), g.label()), ("Mine/My R6".into(), "My R6".into()));
    }

    /// A fitted look that the user renamed keeps its custom name on
    /// refit: `stored_name` matches it by its declared `(body, style)`
    /// header lines (ignoring case on the body, as `makes()` does),
    /// across display curve variants and folders, without touching
    /// another body's or style's look — and skips reuse when two
    /// distinct looks declare the same body and style.
    #[test]
    fn a_renamed_fitted_look_keeps_its_name_on_refit() {
        let mut g = synthetic_group("Fujifilm X-H2", "Astia, Color +2", 1);
        g.make = "Fujifilm".into();
        g.model = "X-H2".into();
        let entry = |body: &str, style: &str, curve: DisplayCurve| Existing::Fitted {
            on: body.into(),
            frames: Some(40),
            made_for: MadeFor::Curve(curve),
            fit: FIT_VERSION,
            group: Some((body.into(), style.into())),
        };
        let in_store = |files: &[(&str, Existing)]| -> HashMap<String, Existing> {
            files
                .iter()
                .map(|(n, e)| (n.to_string(), e.clone()))
                .collect()
        };
        // Renamed inside `fitted/`, under per-channel, AgX, or both
        // curves of the same look.
        let renamed = in_store(&[(
            "fitted/Reggie's Portra",
            entry("Fujifilm X-H2", "Astia, Color +2", CH),
        )]);
        assert_eq!(stored_name(&g, &renamed), "fitted/Reggie's Portra");
        assert_eq!(g.label_in(&renamed), "Reggie's Portra");
        let renamed_both_curves = in_store(&[
            (
                "fitted/Reggie's Portra",
                entry("Fujifilm X-H2", "Astia, Color +2", CH),
            ),
            (
                "fitted/Reggie's Portra.agx",
                entry("Fujifilm X-H2", "Astia, Color +2", DisplayCurve::Agx),
            ),
        ]);
        assert_eq!(
            stored_name(&g, &renamed_both_curves),
            "fitted/Reggie's Portra"
        );
        // Body match ignores ASCII case, matching `makes()`.
        let different_case = in_store(&[(
            "fitted/Reggie's Portra",
            entry("FUJIFILM X-H2", "Astia, Color +2", CH),
        )]);
        assert_eq!(stored_name(&g, &different_case), "fitted/Reggie's Portra");
        // Renamed at top level (outside `fitted/`) is also found when unique.
        let top = in_store(&[(
            "Reggie's Portra",
            entry("Fujifilm X-H2", "Astia, Color +2", CH),
        )]);
        assert_eq!(stored_name(&g, &top), "Reggie's Portra");
        // Two distinct looks declaring the same body and style: skip
        // reuse and write the group's own canonical name instead.
        let ambiguous = in_store(&[
            (
                "Reggie's Portra",
                entry("Fujifilm X-H2", "Astia, Color +2", CH),
            ),
            (
                "fitted/Everyday Astia",
                entry("Fujifilm X-H2", "Astia, Color +2", CH),
            ),
        ]);
        assert_eq!(stored_name(&g, &ambiguous), at(&g.name()));
        assert_eq!(g.label_in(&ambiguous), g.label());
        // Different body, different style, or user's own table is never matched.
        let other = in_store(&[
            (
                "fitted/Other Body",
                entry("Fujifilm X-Pro2", "Astia, Color +2", CH),
            ),
            ("fitted/Other Style", entry("Fujifilm X-H2", "Astia", CH)),
            ("fitted/Reggie's Portra", Existing::Own),
        ]);
        assert_eq!(stored_name(&g, &other), at(&g.name()));
    }

    /// A whole run on a store with a renamed look updates that look in
    /// place across display curves, writes no duplicate under the
    /// canonical name, and reports the renamed look's own name.
    #[test]
    fn a_whole_run_updates_a_renamed_look_in_place() {
        let store = scratch_store("renamed-run");
        let mut g = synthetic_group("Canon EOS R6m2", "Canon Faithful", 22);
        g.make = "Canon".into();
        g.model = "EOS R6m2".into();
        let groups = vec![g];
        // First run writes the canonical table under `fitted/`.
        let (first, _) = run_synthetic_under(&groups, &store, CH, false, &[]);
        assert!(matches!(first[0].outcome, Outcome::Fitted { .. }));
        assert_eq!(written(&store), [at("Canon EOS R6m2 Faithful")]);
        // User renames the file to a custom name.
        std::fs::rename(
            store.join("fitted/Canon EOS R6m2 Faithful.cube"),
            store.join("fitted/My Faithful.cube"),
        )
        .unwrap();
        // The list shows it by its new name before any refit, and
        // after each.
        let label = || {
            let looks = greycard_edit_io::looks::list_in(&store);
            greycard_edit::look::tables_of(&looks, &at("My Faithful"))
                .iter()
                .map(|e| e.label().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(label(), ["My Faithful"]);
        // Subsequent runs (same curve and AgX) update `fitted/My Faithful`
        // in place and never recreate `fitted/Canon EOS R6m2 Faithful`.
        for curve in [CH, DisplayCurve::Agx] {
            let (results, _) = run_synthetic_under(&groups, &store, curve, false, &[]);
            assert!(
                matches!(results[0].outcome, Outcome::Fitted { .. }),
                "{results:?}"
            );
            assert_eq!(results[0].name, "My Faithful");
            assert!(label().iter().all(|l| l == "My Faithful"), "{:?}", label());
        }
        assert_eq!(written(&store), [at("My Faithful"), at("My Faithful.agx")]);
        assert_eq!(
            title_in(&store, "fitted/My Faithful").as_deref(),
            Some("My Faithful (fitted on Canon EOS R6m2, 22 frames)")
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// A look an earlier greycard wrote at the top is fitted again in
    /// place, a table for another curve beside it, and nothing of it is
    /// written in the folder: the edits that name it take the new fit.
    #[test]
    fn a_look_at_the_top_is_fitted_again_in_place() {
        let store = scratch_store("top");
        put_fitted_by(
            &store,
            "Canon EOS R6m2 Faithful",
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 10 frames)",
            None,
        );
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        for curve in [CH, DisplayCurve::Agx] {
            let (results, _) = run_synthetic_under(&groups, &store, curve, false, &[]);
            assert!(
                matches!(results[0].outcome, Outcome::Fitted { .. }),
                "{results:?}"
            );
        }
        assert_eq!(
            written(&store),
            ["Canon EOS R6m2 Faithful", "Canon EOS R6m2 Faithful.agx"]
        );
        assert_eq!(
            title_in(&store, "Canon EOS R6m2 Faithful").as_deref(),
            Some("Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 22 frames)")
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// An edit naming a look a run makes now names it in the match's
    /// folder, and its sidecar holds level 14 (§791); one naming a look
    /// an earlier run wrote at the top still finds it there, refitted,
    /// and holds nothing new.
    #[test]
    fn a_fitted_look_in_the_folder_holds_level_14() {
        use greycard_edit::levels::write_floor;
        use greycard_edit::look::LutChoice;
        let named = |name: &str| {
            let mut edit = Edit::default();
            edit.look_lut.lut = LutChoice::Named(name.into());
            edit
        };
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        let store = scratch_store("level-new");
        run_synthetic(&groups, &store, false, &[]);
        let names: Vec<String> = greycard_edit_io::looks::list_in(&store)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, [at("Canon EOS R6m2 Faithful")]);
        assert_eq!(write_floor([&named(&names[0])]), 14);
        crate::testing::remove_dir_retry(&store);

        let store = scratch_store("level-top");
        let old = "Canon EOS R6m2 Faithful";
        put_fitted_by(
            &store,
            old,
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 10 frames)",
            None,
        );
        run_synthetic(&groups, &store, false, &[]);
        assert_eq!(written(&store), [old]);
        assert_eq!(
            title_in(&store, old).as_deref(),
            Some("Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 22 frames)")
        );
        assert_eq!(
            write_floor([&named(old)]),
            greycard_edit::VERSION,
            "an old fit's edit keeps its floor"
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// A refit of a look in the match's folder writes there, its line
    /// naming the look without the folder.
    #[test]
    fn a_refit_of_a_look_in_the_folder_stays_in_it() {
        let store = scratch_store("refit-folder");
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        run_synthetic(&groups, &store, false, &[]);
        let name = at("Canon EOS R6m2 Faithful");
        let tables = greycard_edit_io::looks::list_in(&store);
        let tables: Vec<&Entry> = tables.iter().collect();
        let refit = refit_groups(&groups, &name, &tables).unwrap();
        let (results, _) = run_synthetic_under(&refit, &store, DisplayCurve::Agx, false, &[]);
        assert_eq!(results[0].name, "Canon EOS R6m2 Faithful");
        assert_eq!(written(&store), [name.clone(), format!("{name}.agx")]);
        assert_eq!(tables[0].label(), "Canon EOS R6m2 Faithful");
        crate::testing::remove_dir_retry(&store);
    }

    /// A body's own fit is not replaced by a borrow, nor by a fit that
    /// ends up with fewer frames than it had once the frames that did
    /// not register are out.
    #[test]
    fn a_fit_from_more_frames_and_a_bodys_own_fit_stay() {
        let store = scratch_store("more");
        put_fitted(
            &store,
            "Canon EOS R6m2 Faithful",
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 24 frames)",
        );
        put_fitted(
            &store,
            "Canon EOS R5m2 Faithful",
            "Canon EOS R5m2 Faithful (fitted on Canon EOS R5m2, 30 frames)",
        );
        // 26 candidates plan as a fit over 24; four fail to register,
        // and 22 is fewer than the table there was fitted on.
        let groups = vec![
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 26),
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
        ];
        let p = plan(&groups, &existing_in(&store), CH, false);
        assert_eq!(p[0], Plan::Fit { replaces: None });
        assert!(
            matches!(&p[1], Plan::Skip(why) if why.contains("fitted on this body itself")),
            "{p:?}"
        );
        let (results, _) = run_synthetic(&groups, &store, false, &[1, 2, 3, 4]);
        assert!(
            matches!(&results[0].outcome, Outcome::Skipped(why)
                if why.contains("from 24 frames, more than 22")),
            "{:?}",
            results[0]
        );
        assert!(matches!(&results[1].outcome, Outcome::Skipped(_)));
        assert_eq!(
            title_in(&store, "Canon EOS R6m2 Faithful").as_deref(),
            Some("Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 24 frames)")
        );
        assert_eq!(
            title_in(&store, "Canon EOS R5m2 Faithful").as_deref(),
            Some("Canon EOS R5m2 Faithful (fitted on Canon EOS R5m2, 30 frames)")
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// The frames heard developed, in order: the last count each
    /// group's frames reached, never past the frames it said it had.
    fn frames_heard(heard: &[Progress]) -> Vec<(usize, usize, usize, usize)> {
        heard
            .iter()
            .filter_map(|p| match p {
                Progress::Frame {
                    index,
                    of,
                    done,
                    total,
                    ..
                } => Some((*index, *of, *done, *total)),
                _ => None,
            })
            .collect()
    }

    /// A sample that half fails to register draws more frames from the
    /// rest of the group until it has the frames a fit needs: 26 of
    /// the 40 fail, six more are drawn, none of them sampled before,
    /// and the look is fitted on twenty. The count heard says the
    /// frames drawn, and the bar ends full.
    #[test]
    fn a_short_sample_draws_from_the_rest_of_the_group() {
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 122)];
        let store = scratch_store("top-up");
        let fails: Vec<usize> = (1..=26).collect();
        let (results, heard) = run_synthetic(&groups, &store, false, &fails);
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { frames: 20, .. }),
            "{:?}",
            results[0]
        );
        assert_eq!(results[0].dropped.len(), 26);
        let line = results[0].line();
        assert!(
            line.starts_with("Canon EOS R6m2 Faithful: fitted on 20 frames")
                && line.contains("; 26 frames did not register"),
            "{line}"
        );
        let counts = frames_heard(&heard);
        assert!(
            counts
                .iter()
                .all(|&(index, of, done, total)| index <= of && done <= total)
        );
        assert!(counts.windows(2).all(|w| w[1].1 >= w[0].1), "{counts:?}");
        assert_eq!(counts.last(), Some(&(46, 46, 46, 46)));
        assert_eq!(written(&store), [at("Canon EOS R6m2 Faithful")]);
        crate::testing::remove_dir_retry(&store);
    }

    /// A group none of whose frames register stops at its sample with
    /// the words it always had; one whose draws stop registering stops
    /// within the bound, every frame it tried counted once.
    #[test]
    fn a_group_that_does_not_register_stops_within_the_bound() {
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 122)];
        let store = scratch_store("no-top-up");
        let fails: Vec<usize> = (1..=200).collect();
        let (results, heard) = run_synthetic(&groups, &store, false, &fails);
        assert_eq!(
            results[0].line(),
            "Canon EOS R6m2 Faithful: skipped, 0 usable frames, under the 20 a fit needs; \
             40 frames did not register"
        );
        assert_eq!(frames_heard(&heard).last(), Some(&(40, 40, 40, 40)));

        // Nineteen of the sample register and nothing after.
        let fails: Vec<usize> = (1..=21).chain(41..=200).collect();
        let (results, heard) = run_synthetic(&groups, &store, false, &fails);
        let tried = results[0].dropped.len() + 19;
        assert!(tried > SAMPLE && tried <= MAX_TRIED, "{tried}");
        let paths: BTreeSet<&PathBuf> = results[0].dropped.iter().map(|(p, _)| p).collect();
        assert_eq!(paths.len(), results[0].dropped.len(), "a frame tried twice");
        assert_eq!(
            results[0].line(),
            format!(
                "Canon EOS R6m2 Faithful: skipped, 19 usable frames, under the 20 a fit needs; \
                 {} frames did not register",
                tried - 19
            )
        );
        assert_eq!(
            frames_heard(&heard).last(),
            Some(&(tried, tried, tried, tried))
        );
        assert!(written(&store).is_empty());
        crate::testing::remove_dir_retry(&store);
    }

    /// The draws keep the sample's rules: with enough fixed frames only
    /// fixed ones, none tried before, through folders the tried frames
    /// missed; with too few fixed ones, the adaptive frames; nothing
    /// once the group is spent.
    #[test]
    fn the_draws_keep_the_samples_rules() {
        let mut frames: Vec<Frame> = (0..60).map(|i| frame("a", i, i % 2 == 0)).collect();
        frames.extend((0..10).map(|i| frame("late", 100 + i, true)));
        let tried: Vec<Frame> = frames
            .iter()
            .filter(|f| f.fixed)
            .take(25)
            .cloned()
            .collect();
        let more = draw_more(&frames, &tried, 8);
        assert_eq!(more.len(), 8);
        assert!(
            more.iter().all(|f| f.fixed && !tried.contains(f)),
            "{more:?}"
        );
        assert!(more.iter().any(|f| f.path.starts_with("/shots/late")));
        assert!(more.windows(2).all(|w| w[0].taken <= w[1].taken));

        let few: Vec<Frame> = (0..60).map(|i| frame("a", i, i < 10)).collect();
        let tried = sample(&few, SAMPLE);
        let more = draw_more(&few, &tried, 5);
        assert_eq!(more.len(), 5);
        assert!(more.iter().all(|f| !f.fixed && !tried.contains(f)));

        assert!(draw_more(&few, &few, 5).is_empty());
        assert_eq!(to_draw(40, 14), 6);
        assert_eq!(to_draw(40, 0), 0);
        assert_eq!(to_draw(40, 20), 0);
        assert_eq!(to_draw(79, 19), 0);
    }

    /// A table an earlier fit wrote is refitted from fewer frames than
    /// it was fitted on, since what it does to a picture is the old
    /// fit's (notes §260); a borrow still does not replace it.
    #[test]
    fn an_earlier_fits_table_is_refitted_from_fewer_frames() {
        let store = scratch_store("earlier");
        put_fitted_by(
            &store,
            "Canon EOS R6m2 Faithful",
            "Canon EOS R6m2 Faithful (fitted on Canon EOS R6m2, 40 frames)",
            None,
        );
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 22)];
        assert_eq!(
            plan(&groups, &existing_in(&store), CH, false)[0],
            Plan::Fit { replaces: None }
        );
        let (results, _) = run_synthetic(&groups, &store, false, &[]);
        assert!(
            matches!(results[0].outcome, Outcome::Fitted { frames: 22, .. }),
            "{:?}",
            results[0]
        );
        let comments = greycard_core::lut::Lut3d::load(&store.join("Canon EOS R6m2 Faithful.cube"))
            .unwrap()
            .comments;
        assert_eq!(
            greycard_edit::look::fit_version(&comments),
            Some(FIT_VERSION)
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// The donor is chosen once, on merit: of the bodies that fit the
    /// style, the one with the most frames, the first on a tie; the
    /// plan names it and the run borrows from it.
    #[test]
    fn a_borrow_takes_the_donor_with_the_most_frames() {
        let groups = vec![
            synthetic_group("Canon EOS R5", "Canon Faithful", 21),
            synthetic_group("Canon EOS R6m2", "Canon Faithful", 23),
            synthetic_group("Canon EOS R7", "Canon Faithful", 23),
            synthetic_group("Canon EOS R5m2", "Canon Faithful", 5),
        ];
        let p = plan(&groups, &HashMap::new(), CH, false);
        assert_eq!(
            p[3],
            Plan::Borrow {
                from: "Canon EOS R6m2".into(),
                donor: 1,
                replaces: None,
            }
        );
        let store = scratch_store("donor");
        let (results, _) = run_synthetic(&groups, &store, false, &[]);
        assert!(
            matches!(&results[3].outcome, Outcome::Borrowed { from, .. } if from == "Canon EOS R6m2"),
            "{:?}",
            results[3]
        );
        assert_eq!(
            title_in(&store, &at("Canon EOS R5m2 Faithful")).as_deref(),
            Some("Canon EOS R5m2 Faithful (fitted on Canon EOS R6m2, 23 frames)")
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// The exposure the match solves goes in through the finish: a
    /// mid-grey frame finished a stop up comes out with twice the
    /// linear luminance, as the camera's brighter JPEG is matched.
    #[test]
    fn a_stop_up_in_the_finish_doubles_the_light() {
        let (w, h) = (64usize, 48usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.09; w * h * 3],
        };
        let mut developed = crate::worker::FrameDevelop::of_image(image);
        let edit = Edit::default();
        let mut up = edit.clone();
        up.light.exposure += 1.0;
        let mean = |p: &Picture| {
            p.data
                .iter()
                .map(|&c| greycard_match::color::luminance(greycard_match::color::decode3(c)))
                .sum::<f32>()
                / p.data.len() as f32
        };
        let at = mean(&picture_of(&developed.finish(&edit, &settings()).unwrap()));
        let above = mean(&picture_of(&developed.finish(&up, &settings()).unwrap()));
        let ratio = above / at;
        eprintln!("mid grey {at:.4}, a stop up {above:.4}, ratio {ratio:.3}");
        assert!(
            (ratio - 2.0).abs() < 0.1,
            "a stop up is {ratio:.3} times the light"
        );
    }

    /// The fit develops under the run's curve: the edit carries it,
    /// and the finish the export runs renders it, so a frame finished
    /// under AgX is not the frame finished under per channel.
    #[test]
    fn the_fit_develops_under_the_runs_curve() {
        let (w, h) = (32usize, 24usize);
        let data = (0..w * h)
            .flat_map(|i| {
                let t = i as f32 / (w * h) as f32;
                [0.02 + 1.5 * t, 0.3 * t, 0.9 * (1.0 - t)]
            })
            .collect();
        let mut developed = crate::worker::FrameDevelop::of_image(WorkingImage {
            width: w,
            height: h,
            data,
        });
        let mut pictures = Vec::new();
        for curve in DisplayCurve::ALL {
            let edit = fit_edit(curve);
            assert_eq!(edit.display_curve, curve);
            assert!(edit.look_lut.is_off(), "the fit develops with no look");
            pictures.push(picture_of(&developed.finish(&edit, &settings()).unwrap()));
        }
        let moved = pictures[0]
            .data
            .iter()
            .zip(&pictures[1].data)
            .map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f32>() / 3.0)
            .sum::<f32>()
            / pictures[0].data.len() as f32;
        eprintln!(
            "per channel against AgX: {:.1} levels on average",
            moved * 255.0
        );
        assert!(moved * 255.0 > 2.0, "{moved}");
    }

    /// A frame of flat patches, linear from `lo` to `hi` in the working
    /// space, each patch two blocks square so every block is flat and
    /// the edges between them give the registration something to hold.
    fn patches(lo: f32, hi: f32) -> crate::worker::FrameDevelop {
        let (side, cols, rows) = (2 * greycard_match::BLOCK, 10usize, 7usize);
        let (w, h) = (side * cols, side * rows);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let k = ((y / side) * cols + x / side) as f32;
                data.extend([0.618_034f32, 0.414_214, 0.267_949].map(|g| {
                    let t = (k * g + 0.3).fract();
                    lo + (hi - lo) * t
                }));
            }
        }
        crate::worker::FrameDevelop::of_image(WorkingImage {
            width: w,
            height: h,
            data,
        })
    }

    /// The camera's JPEG as the develop finished `stops` brighter
    /// under `curve`: the frame's exposure is all that separates them,
    /// and the match should find it.
    fn brighter(
        developed: &mut crate::worker::FrameDevelop,
        curve: DisplayCurve,
        stops: f32,
    ) -> Picture {
        let mut at = fit_edit(curve);
        at.light.exposure += stops;
        picture_of(&developed.finish(&at, &settings()).unwrap())
    }

    /// A lifted frame (such as Fujifilm D-Range Priority Strong or DR400,
    /// +2 stops) finishes in [`lay`] and [`pairs_at`] with its `Edit::lift`
    /// set, so the exposure match converges near 0 stops and highlights
    /// land on the lifted display white rather than clipping early. A
    /// frame without a lift finishes under [`fit_edit`] as before.
    #[test]
    fn a_lifted_frame_measures_with_its_capture_lift() {
        for curve in DisplayCurve::ALL {
            assert_eq!(fit_edit_for(&patches(0.01, 0.45), curve), fit_edit(curve));
            assert_eq!(
                fit_edit_for(&patches(0.01, 0.45).with_lift(Some(2.0)), curve),
                Edit {
                    lift: Some(2.0),
                    ..fit_edit(curve)
                }
            );
            let mut developed = patches(0.01, 0.45).with_lift(Some(2.0));
            let lifted_edit = Edit {
                lift: Some(2.0),
                ..fit_edit(curve)
            };
            let jpeg = picture_of(&developed.finish(&lifted_edit, &settings()).unwrap());
            let laid = lay(&mut developed, &jpeg, curve).unwrap();
            let m = matched(&mut developed, &laid, curve).unwrap();
            assert!(
                m.exposure.offset.abs() < 0.01,
                "{curve:?}: expected ~0 offset with lift, got {:+.4}",
                m.exposure.offset
            );
            assert!(
                !m.pairs.pairs.is_empty(),
                "{curve:?}: expected matched block pairs"
            );
            let max_diff = m
                .pairs
                .pairs
                .iter()
                .flat_map(|p| (0..3).map(move |c| (p.render[c] - p.jpeg[c]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 0.005,
                "{curve:?}: expected lifted pairs to match target across highlights, max_diff={max_diff:.4}"
            );
        }
    }

    /// A DR200 raw paired with a DR100 external JPEG overrides the raw's
    /// capture lift to `None` so it finishes against the DR100 target.
    #[test]
    fn a_lowered_dr_external_frame_measures_at_its_target_lift() {
        for curve in DisplayCurve::ALL {
            assert_eq!(fit_edit_with_lift(curve, None), fit_edit(curve));
            let mut developed = patches(0.01, 0.45).with_lift(Some(1.0));
            let target = picture_of(&developed.finish(&fit_edit(curve), &settings()).unwrap());
            let laid = lay_with_lift(&mut developed, &target, curve, None).unwrap();
            let m = matched_with_lift(&mut developed, &laid, curve, None).unwrap();
            assert!(
                m.exposure.offset.abs() < 0.01,
                "{curve:?}: expected ~0 offset at lowered DR100 lift, got {:+.4}",
                m.exposure.offset
            );
        }
    }

    /// A frame with a JPEG beside its raw is measured against that JPEG,
    /// turned by its own orientation, at that JPEG's lift: here of a raw
    /// with a stop of lift and no embedded JPEG to fall back on.
    #[test]
    fn a_frame_is_measured_against_the_jpeg_beside_it() {
        let curve = DisplayCurve::ALL[0];
        let dir = crate::testing::scratch_dir("match-beside");
        let mut developed = patches(0.01, 0.45).with_lift(Some(1.0));
        let shown = picture_of(&developed.finish(&fit_edit(curve), &settings()).unwrap());
        // As a camera held upright writes it: a quarter turn back, and
        // the tag that turns it again (Orientation 6).
        let samples = shown
            .data
            .iter()
            .flatten()
            .map(|v| (v * 255.0).round() as u8);
        let upright =
            image::RgbImage::from_raw(shown.width as u32, shown.height as u32, samples.collect())
                .unwrap();
        let mut coded = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut coded, 98)
            .encode_image(&image::imageops::rotate270(&upright))
            .unwrap();
        let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
        exif.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
        let mut file = coded[..2].to_vec();
        file.extend([0xff, 0xe1]);
        file.extend((exif.len() as u16 + 2).to_be_bytes());
        file.extend(exif);
        file.extend(&coded[2..]);
        let beside = dir.join("a_CN.jpg");
        std::fs::write(&beside, file).unwrap();

        let mut frame = Frame {
            path: dir.join("a.RAF"),
            taken: None,
            lens: None,
            fixed: true,
            jpeg: Some(beside),
            lift: None,
        };
        let jpeg = camera_jpeg_for(&frame).unwrap();
        assert_eq!((jpeg.width, jpeg.height), (shown.width, shown.height));
        let mut at = |lift| {
            let laid = lay_with_lift(&mut developed, &jpeg, curve, lift).unwrap();
            matched_with_lift(&mut developed, &laid, curve, lift).unwrap()
        };
        let (own, raws) = (at(None), at(Some(1.0)));
        assert!(
            own.exposure.offset.abs() < 0.02,
            "{:+.3}",
            own.exposure.offset
        );
        assert_ne!(own.pairs, raws.pairs);
        let measured = |frame: &Frame, developed: &mut _| {
            measure_developed(frame, developed, curve).unwrap().pairs
        };
        assert_eq!(measured(&frame, &mut developed), own.pairs);
        frame.lift = Some(1.0);
        assert_eq!(measured(&frame, &mut developed), raws.pairs);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn paired_jpeg_matches_expected_stems_and_rejects_others() {
        let raw = Path::new("/shoot/DSCH2175.RAF");
        for ok in [
            "/shoot/DSCH2175.jpg",
            "/shoot/DSCH2175.JPEG",
            "/shoot/DSCH2175(1).jpg",
            "/shoot/DSCH2175_CN.jpg",
            "/shoot/DSCH2175-CN.jpg",
            "/shoot/DSCH2175 CN.jpg",
            "/shoot/dsch2175(2).jpg",
        ] {
            assert!(is_paired_jpeg(raw, Path::new(ok)), "{ok} should pair");
        }
        for no in [
            "/shoot/DSCH21750.jpg",
            "/other/DSCH2175.jpg",
            "/shoot/._DSCH2175.jpg",
            "/shoot/DSCH2175.png",
        ] {
            assert!(!is_paired_jpeg(raw, Path::new(no)), "{no} should not pair");
        }
        assert!(!is_paired_jpeg(
            Path::new("/shoot/IMG_1.CR3"),
            Path::new("/shoot/IMG_1.jpg")
        ));
    }

    #[test]
    fn has_paired_jpeg_matches_is_paired_jpeg_across_stems() {
        for (raw, jpg, expected) in [
            ("/s/DSCH2175.RAF", "/s/DSCH2175.jpg", true),
            ("/s/_DSF2922.RAF", "/s/_DSF2922(1).jpg", true),
            ("/s/DSCH2175.RAF", "/s/DSCH2175_CN(1).jpg", true),
            ("/s/café.RAF", "/s/café_CN.jpg", true),
            ("/s/IMG_1.RAF", "/s/IMG_10.jpg", false),
            ("/s/DSCH2175.RAF", "/other/DSCH2175.jpg", false),
            ("/s/DSCH2175.RAF", "/s/._DSCH2175.jpg", false),
        ] {
            let entries = vec![PathBuf::from(raw), PathBuf::from(jpg)];
            assert_eq!(has_paired_jpeg(&entries), expected, "raw={raw} jpg={jpg}");
            assert_eq!(
                is_paired_jpeg(Path::new(raw), Path::new(jpg)),
                expected,
                "raw={raw} jpg={jpg}"
            );
        }
    }

    /// A JPEG is of one raw, the one whose name it holds the most of,
    /// even where that raw has no style to group by.
    #[test]
    fn a_jpeg_pairs_with_the_longest_stem_alone() {
        let raws = ["trip", "trip_2", "TRIP_2_b"].map(|s| PathBuf::from(format!("/s/{s}.RAF")));
        let raws: Vec<&PathBuf> = raws.iter().collect();
        let jpegs = [
            "trip",
            "trip_2",
            "trip_2(1)",
            "trip_2_b CN",
            "trip_3",
            "trip_20",
        ]
        .map(|s| PathBuf::from(format!("/s/{s}.jpg")));
        let jpegs: Vec<&PathBuf> = jpegs.iter().collect();
        let names = |styled: &[usize]| -> Vec<(usize, Vec<String>)> {
            let meta = styled.iter().map(|&i| (i, Default::default())).collect();
            paired_jpegs_by_raw(&raws, &meta, &jpegs)
                .into_iter()
                .map(|(i, j)| {
                    let stem = |p: &&PathBuf| p.file_stem().unwrap().to_str().unwrap().to_string();
                    (i, j.iter().map(stem).collect())
                })
                .collect()
        };
        let own = |i: usize, stems: &[&str]| (i, stems.iter().map(|s| s.to_string()).collect());
        assert_eq!(
            names(&[0, 1, 2]),
            [
                own(0, &["trip", "trip_3", "trip_20"]),
                own(1, &["trip_2", "trip_2(1)"]),
                own(2, &["trip_2_b CN"]),
            ]
        );
        assert_eq!(names(&[0]), [own(0, &["trip", "trip_3", "trip_20"])]);
    }

    #[test]
    fn develop_cache_reuses_shared_raws_and_evicts_after_last_use() {
        let mk_group = |style: &str, n: usize| Group {
            camera: "Fujifilm X-H2".into(),
            make: "FUJIFILM".into(),
            model: "X-H2".into(),
            maker: "Fujifilm".into(),
            style: style.into(),
            frames: (0..n)
                .map(|i| Frame {
                    path: PathBuf::from(format!("/s/DSCH{i:04}.RAF")),
                    taken: None,
                    lens: None,
                    fixed: true,
                    jpeg: None,
                    lift: None,
                })
                .collect(),
            look: None,
            recipe: false,
        };
        let fit_plan = Plan::Fit { replaces: None };

        // Single group: cache tracks nothing and stays empty.
        let one = vec![mk_group("Astia", 20)];
        let mut cache1: DevelopCache<usize> =
            DevelopCache::for_run(&one, std::slice::from_ref(&fit_plan), u64::MAX, |_| 1);
        assert!(cache1.remaining.is_empty());
        let mut built = 0;
        cache1
            .with_item(
                Path::new("/s/DSCH0000.RAF"),
                || {
                    built += 1;
                    Ok(built)
                },
                |v| Ok(*v),
            )
            .unwrap();
        assert_eq!(built, 1);
        assert!(cache1.entries.is_empty());

        // Two groups sharing the same 20 raws: built once, reused on 2nd use, evicted immediately.
        let two = vec![mk_group("Astia", 20), mk_group("Classic Neg", 20)];
        let mut cache2: DevelopCache<usize> =
            DevelopCache::for_run(&two, &[fit_plan.clone(), fit_plan], u64::MAX, |_| 1);
        assert_eq!(cache2.remaining.len(), 20);
        let p = Path::new("/s/DSCH0000.RAF");
        let mut builds = 0;
        let first = cache2
            .with_item(
                p,
                || {
                    builds += 1;
                    Ok(42)
                },
                |v| Ok(*v),
            )
            .unwrap();
        assert_eq!((first, builds, cache2.entries.len()), (42, 1, 1));
        let second = cache2
            .with_item(
                p,
                || {
                    builds += 1;
                    Ok(99)
                },
                |v| Ok(*v),
            )
            .unwrap();
        assert_eq!((second, builds, cache2.entries.len()), (42, 1, 0));
    }

    /// The develops kept hold an eighth of the machine's memory at the
    /// most, and no more than [`DEVELOP_CACHE_CAP`] of them; one used up
    /// leaves its room to the next.
    #[test]
    fn develop_cache_keeps_to_a_share_of_the_memory() {
        const GB: u64 = 1 << 30;
        assert_eq!(develop_cache_budget(Some(8 * GB)), GB);
        assert_eq!(develop_cache_budget(None), 0);
        assert_eq!(patches(0.1, 0.4).bytes(), {
            let side = 2 * greycard_match::BLOCK as u64;
            side * side * 70 * 12
        });
        let path = |i: usize| PathBuf::from(format!("/s/{i:03}.RAF"));
        let cache = |budget: u64| DevelopCache::<u64> {
            remaining: (0..100).map(|i| (path(i), 2)).collect(),
            entries: HashMap::new(),
            budget,
            held: 0,
            bytes: |&v| v,
        };
        let develop = 2048 * 1365 * 12;
        let through = |cache: &mut DevelopCache<u64>, i: usize| {
            cache
                .with_item(&path(i), || Ok(develop), |_| Ok(()))
                .unwrap()
        };
        for (ram, kept) in [(8 * GB, 32), (64 * GB, DEVELOP_CACHE_CAP)] {
            let mut cache = cache(develop_cache_budget(Some(ram)));
            for i in 0..100 {
                through(&mut cache, i);
            }
            assert_eq!(cache.entries.len(), kept);
            assert_eq!(cache.held, kept as u64 * develop);
            // The first again, which is its last use, frees its room.
            through(&mut cache, 0);
            assert_eq!(cache.held, (kept as u64 - 1) * develop);
        }
        let mut none = cache(develop_cache_budget(None));
        through(&mut none, 0);
        assert!(none.entries.is_empty());
    }

    /// The raws with a JPEG beside them are counted on from the raws
    /// read, so the count goes on while those JPEGs are.
    #[test]
    fn the_survey_counts_the_jpegs_beside_the_raws() {
        let files = ["a.RAF", "a_CN.jpg", "a_VV.jpg", "b.RAF", "c.RAF", "c.jpg"]
            .map(|n| PathBuf::from("/s").join(n));
        let read = |_: &Path| Surveyed::Styled {
            maker: "Fujifilm".into(),
            key: "Fujifilm Astia".into(),
            exif: Default::default(),
            fixed: true,
            recipe: None,
            lifted: false,
        };
        let heard = std::sync::Mutex::new(Vec::new());
        survey_with_external(
            &files,
            &read,
            &|_, _| None,
            &|done, of| heard.lock().unwrap().push((done, of)),
            &AtomicBool::new(false),
        );
        let mut heard = heard.into_inner().unwrap();
        heard.sort();
        assert_eq!(heard, [(1, 3), (2, 3), (3, 3), (4, 5), (5, 5)]);
    }

    /// A raw taken from the index says what reading it would: the body,
    /// the style, the recipe, and the lift, by which it is grouped with
    /// the JPEGs beside it.
    #[test]
    fn an_indexed_raw_is_surveyed_as_its_file_is() {
        let group = greycard_library::StyleGroup {
            camera: "Fujifilm X-H2".into(),
            make: "FUJIFILM".into(),
            model: "X-H2".into(),
            maker: "Fujifilm".into(),
            style: "Fujifilm Astia".into(),
            fixed: 0,
            unfixed: 1,
        };
        let frame = greycard_library::StyleFrame {
            path: "/s/a.RAF".into(),
            taken: Some("2026-03-01 12:00:00".into()),
            lens: Some("XF33mmF1.4 R LM WR".into()),
            fixed: false,
            peripheral: None,
            recipe: Some("Chrome Weak".into()),
            lifted: true,
        };
        assert_eq!(
            indexed_raw(&group, frame),
            Surveyed::Styled {
                maker: "Fujifilm".into(),
                key: "Fujifilm Astia".into(),
                exif: Box::new(greycard_library::Exif {
                    camera: "Fujifilm X-H2".into(),
                    make: "FUJIFILM".into(),
                    model: "X-H2".into(),
                    taken: Some("2026-03-01 12:00:00".into()),
                    lens: Some("XF33mmF1.4 R LM WR".into()),
                    ..Default::default()
                }),
                fixed: false,
                recipe: Some("Chrome Weak".into()),
                lifted: true,
            }
        );
    }

    #[test]
    fn survey_with_external_deduplicates_and_splits_recipes() {
        // 22 raws shot in Astia + external JPEGs:
        // - `*_same.jpg`: identical to embedded Astia -> dropped (embedded wins ties)
        // - `*_cn_a.jpg` and `*_cn_b.jpg`: identical Classic Neg. Chrome Weak copies -> collapsed to 1
        // - `*_cn_dr200.jpg`: Classic Neg. Chrome Strong (lifted DR200) -> own recipe group, fixed = false
        let mut files = Vec::new();
        for i in 0..22 {
            files.push(PathBuf::from(format!("/shoot/DSCH{i:04}.RAF")));
            files.push(PathBuf::from(format!("/shoot/DSCH{i:04}_same.jpg")));
            files.push(PathBuf::from(format!("/shoot/DSCH{i:04}_cn_a.jpg")));
            files.push(PathBuf::from(format!("/shoot/DSCH{i:04}_cn_b.jpg")));
            files.push(PathBuf::from(format!("/shoot/DSCH{i:04}_cn_dr200.jpg")));
        }
        let read_raw = |p: &Path| {
            let name = p.file_name().unwrap().to_str().unwrap();
            Surveyed::Styled {
                maker: "Fujifilm".into(),
                key: "Fujifilm Astia".into(),
                exif: Box::new(greycard_library::Exif {
                    camera: "Fujifilm X-H2".into(),
                    make: "FUJIFILM".into(),
                    model: "X-H2".into(),
                    taken: Some(format!("2026-03-01 12:00:{name}")),
                    lens: None,
                    ..Default::default()
                }),
                fixed: true,
                recipe: None,
                lifted: false,
            }
        };
        let read_ext = |_raw: &Path, jpg: &Path| {
            let name = jpg.file_name().unwrap().to_str().unwrap();
            if name.ends_with("_same.jpg") {
                Some(ExternalRead {
                    key: "Fujifilm Astia".into(),
                    fixed: true,
                    recipe: None,
                    lift: None,
                })
            } else if name.ends_with("_cn_a.jpg") || name.ends_with("_cn_b.jpg") {
                Some(ExternalRead {
                    key: "Fujifilm Classic Neg.".into(),
                    fixed: false,
                    recipe: Some("Chrome Weak".into()),
                    lift: None,
                })
            } else if name.ends_with("_cn_dr200.jpg") {
                Some(ExternalRead {
                    key: "Fujifilm Classic Neg.".into(),
                    fixed: false,
                    recipe: Some("Chrome Strong".into()),
                    lift: Some(1.0),
                })
            } else {
                None
            }
        };
        let s = survey_with_external(
            &files,
            &read_raw,
            &read_ext,
            &|_, _| {},
            &AtomicBool::new(false),
        );
        let summary: Vec<(&str, usize, usize, usize)> = s
            .groups
            .iter()
            .map(|g| {
                let ext = g.frames.iter().filter(|f| f.jpeg.is_some()).count();
                let fixed = g.frames.iter().filter(|f| f.fixed).count();
                (g.style.as_str(), g.frames.len(), ext, fixed)
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("Fujifilm Astia", 22, 0, 22),
                ("Fujifilm Classic Neg., Chrome Strong", 22, 22, 0),
                ("Fujifilm Classic Neg., Chrome Weak", 22, 22, 22),
            ]
        );

        // Two unsplit (< MIN_FRAMES) external recipes on 10 raws must NOT
        // inflate the base group to 20 frames.
        let mut small = Vec::new();
        for i in 0..10 {
            small.push(PathBuf::from(format!("/small/DSCH{i:04}.RAF")));
            small.push(PathBuf::from(format!("/small/DSCH{i:04}_cn_a.jpg")));
            small.push(PathBuf::from(format!("/small/DSCH{i:04}_cn_dr200.jpg")));
        }
        let s2 = survey_with_external(
            &small,
            &read_raw,
            &read_ext,
            &|_, _| {},
            &AtomicBool::new(false),
        );
        let cn = s2
            .groups
            .iter()
            .find(|g| g.style == "Fujifilm Classic Neg.")
            .expect("base Classic Neg. group");
        assert_eq!(cn.frames.len(), 10);
    }

    /// Reducing the linear working image once with `fit_long_edge`
    /// produces the exact same finished pixels at every exposure as
    /// finishing from full size on each pass.
    #[test]
    fn fit_long_edge_matches_finishing_from_full_size() {
        let (w, h) = (160, 100);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let fx = x as f32 / (w - 1) as f32;
                let fy = y as f32 / (h - 1) as f32;
                data.extend_from_slice(&[
                    0.02 + 0.6 * fx,
                    0.02 + 0.5 * fy,
                    0.02 + 0.4 * (1.0 - fx),
                ]);
            }
        }
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let mut full = crate::worker::FrameDevelop::of_image(image.clone());
        let mut reduced = crate::worker::FrameDevelop::of_image(image);
        reduced.fit_long_edge(64);
        assert_eq!(reduced.image().width, 64);

        let opts = export::Settings {
            long_edge: Some(64),
            ..settings()
        };
        for curve in DisplayCurve::ALL {
            for exposure in [-0.6f32, 0.0, 0.45] {
                let mut edit = fit_edit(curve);
                edit.light.exposure = exposure;
                let a = picture_of(&full.finish(&edit, &opts).unwrap());
                let b = picture_of(&reduced.finish(&edit, &opts).unwrap());
                assert_eq!(a.width, b.width);
                assert_eq!(a.height, b.height);
                assert_eq!(a.data, b.data);
            }
        }
    }

    /// The match's exposure match on a real finish. One pass reads the
    /// camera's distance in stops off the develop's own exposure and
    /// takes a stop on the slider to move the finish a stop; the
    /// display curve does not: it moves the mid-tones by less (one
    /// pass falls short) and the toe by more (one pass overshoots). So
    /// one pass leaves the frame well off the camera's, and the
    /// iteration lands it within [`CONVERGED`] of the exposure the
    /// camera's JPEG was made at, under both curves, the pairs the fit
    /// takes being the converged finish's.
    #[test]
    fn the_exposure_match_converges_where_one_pass_does_not() {
        let target = 1.2f32;
        for ((lo, hi), curve) in [(0.03, 0.2), (0.002, 0.012)]
            .into_iter()
            .flat_map(|tones| DisplayCurve::ALL.map(|c| (tones, c)))
        {
            let mut developed = patches(lo, hi);
            let jpeg = brighter(&mut developed, curve, target);
            let laid = lay(&mut developed, &jpeg, curve).unwrap();
            let r = laid.reg;
            assert!(
                (r.scale - 1.0).abs() < 0.01 && r.dy.abs() < 1.0 && r.dx.abs() < 1.0,
                "{curve:?} {lo}-{hi}: {r:?}"
            );
            let m = matched(&mut developed, &laid, curve).unwrap();
            let e = m.exposure;
            eprintln!(
                "{curve:?} {lo}-{hi}: one pass {:+.3} leaves {:+.3}; converged {:+.4} leaves {:+.4} \
                 after {} finishes",
                m.once, m.once_residual, e.offset, e.residual, e.passes
            );
            assert!(
                m.once_residual.abs() > 0.05,
                "{curve:?} {lo}-{hi}: one pass already lands, {:+.3}",
                m.once_residual
            );
            assert!(
                e.residual.abs() <= CONVERGED && !e.lost,
                "{curve:?} {lo}-{hi}: {e:?}"
            );
            assert!(e.passes <= PASSES, "{curve:?} {lo}-{hi}: {e:?}");
            assert!(
                (e.offset - target).abs() < 0.03,
                "{curve:?} {lo}-{hi}: {e:?}"
            );
            // The pairs it hands on are the converged finish's.
            let again = pairs_at(&mut developed, &laid, curve, e.offset);
            assert_eq!(m.pairs, again, "{curve:?} {lo}-{hi}");
            assert_ne!(m.pairs, m.once_pairs, "{curve:?} {lo}-{hi}");
        }
    }

    /// A residual 1.8 times as steep as a stop for a stop, and bending:
    /// the plain step of the residual overshoots and swings; the
    /// secant lands within a few finishes.
    #[test]
    fn the_iteration_converges_on_a_steep_curve() {
        let target = -1.2f32;
        let residual = |o: f32| 1.8 * (target - o) + 0.3 * (target - o) * (target - o).abs();
        let first = residual(0.0);
        let (it, ()) = iterate(first, residual(first), (), &mut |o| Some((residual(o), ())));
        assert!(it.residual.abs() <= CONVERGED, "{it:?}");
        assert!((it.offset - target).abs() < 0.01, "{it:?}");
        assert!(it.passes <= 5 && !it.lost, "{it:?}");
        // The plain step, for the record: it does not settle in the
        // same number of finishes.
        let (mut o, mut r) = (first, residual(first));
        for _ in 1..it.passes {
            o += r;
            r = residual(o);
        }
        assert!(r.abs() > CONVERGED, "{r}");
    }

    /// A step that leaves no block stops the iteration where the last
    /// blocks were, and says so; a residual that never settles stops
    /// at the cap, where it is.
    #[test]
    fn a_step_with_no_block_or_the_cap_stops_the_iteration() {
        let (it, last) = iterate(-1.0, 0.3, 7u32, &mut |_| None);
        assert!(
            it.lost && last == 7 && it.offset == -1.0 && it.residual == 0.3,
            "{it:?}"
        );
        assert_eq!(it.passes, 2);
        // A residual that ignores the offset: every step is a plain
        // one, a stop at most, and the cap ends it.
        let mut asked = 0;
        let (it, last) = iterate(0.5, 2.0, 0u32, &mut |_| {
            asked += 1;
            Some((2.0, asked))
        });
        assert_eq!(it.passes, PASSES, "{it:?}");
        assert_eq!(asked as usize, PASSES - 1);
        assert_eq!(last, asked, "the last finish's pairs");
        assert!(!it.lost && it.residual == 2.0, "{it:?}");
        assert!((it.offset - (0.5 + (PASSES - 1) as f32 * MAX_STEP)).abs() < 1e-4);
    }

    /// The error the sheet reports holds every frame out once, not a
    /// few: on a set where two frames disagree with the rest and
    /// neither is among the four the sheet used to hold out, the four
    /// would not see them; every frame does, and the run reports
    /// exactly the mean of every frame's held-out error.
    #[test]
    fn the_held_out_error_is_over_every_frame() {
        let groups = vec![synthetic_group("Canon EOS R6m2", "Canon Faithful", 24)];
        // Frames 0 and 12 of the run (seeds 1 and 13): the camera's
        // JPEG a third of a stop darker than the rest's.
        let odd = [1usize, 13];
        let pairs_of = |seed: usize| {
            let mut p = synthetic_pairs(seed);
            if odd.contains(&seed) {
                for pair in &mut p.pairs {
                    use greycard_match::color::{decode3, encode3};
                    pair.jpeg = encode3(decode3(pair.jpeg).map(|v| v * 0.8));
                }
            }
            p
        };
        let store = scratch_store("held");
        let mut seed = 0;
        let results = run_with(
            &groups,
            &store,
            Choices {
                curve: CH,
                replace: false,
                chosen: &[],
                scope: Scope::Library,
            },
            &AtomicBool::new(false),
            &mut |_| {},
            &mut |_| {
                seed += 1;
                Ok(Kept {
                    pairs: pairs_of(seed),
                    lens: None,
                })
            },
        );
        let Outcome::Fitted {
            held_out, fitted, ..
        } = results[0].outcome
        else {
            panic!("{:?}", results[0]);
        };
        let kept: Vec<Kept> = (1..=24)
            .map(|s| Kept {
                pairs: pairs_of(s),
                lens: None,
            })
            .collect();
        let (x, y, ids) = stacked(&kept);
        let every: Vec<usize> = (0..24).collect();
        let held = leave_one_out(&x, &y, &ids, &every, LutParams::default());
        let mean = held.iter().sum::<f32>() / held.len() as f32;
        let four = evenly(24, 4);
        assert!(!four.contains(&0) && !four.contains(&12), "{four:?}");
        let held4 = leave_one_out(&x, &y, &ids, &four, LutParams::default());
        let mean4 = held4.iter().sum::<f32>() / 4.0;
        eprintln!("held out over every frame {mean:.4}, over four {mean4:.4}, fitted {fitted:.4}");
        assert_eq!(held_out, Some(mean));
        assert!(
            (fit_group(&x, &y, &ids).held_out.unwrap() - mean).abs() < 1e-7,
            "the run reports what fit_group gives"
        );
        // The two frames that disagree are what every frame sees and
        // the four never did.
        assert!(held[0] > 0.03 && held[12] > 0.03, "{held:?}");
        assert!(held4.iter().all(|&h| h < 0.02), "{held4:?}");
        assert!(
            results[0].line().contains("held out over every frame"),
            "{}",
            results[0].line()
        );
        crate::testing::remove_dir_retry(&store);
    }

    /// The develop, the JPEG and the registration on real raws: every
    /// raw in `GREYCARD_SAMPLES` whose maker's tags read, measured as
    /// a fit would measure it. Prints and asserts only that a frame
    /// that registers has blocks; ignored, since it wants the samples
    /// and a release build to be quick.
    #[test]
    #[ignore]
    fn the_samples_measure() {
        let Some(dir) = std::env::var_os("GREYCARD_SAMPLES").map(PathBuf::from) else {
            eprintln!("set GREYCARD_SAMPLES to a folder of raws");
            return;
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        files.sort();
        let survey = survey_files(&files, &|_, _| {}, &AtomicBool::new(false));
        eprintln!(
            "{} groups, {} raws with no fixed style",
            survey.groups.len(),
            survey.no_style
        );
        let lenses = greycard_lens::Store::user()
            .ok()
            .and_then(|s| s.load())
            .map(|(db, _)| db);
        for g in &survey.groups {
            let frame = &g.frames[0];
            match measure(frame, DisplayCurve::Channels, lenses.as_ref()) {
                Ok(kept) => {
                    eprintln!(
                        "{} ({} frames): {} blocks of {} on {}",
                        g.name(),
                        g.frames.len(),
                        kept.pairs.pairs.len(),
                        kept.pairs.total,
                        frame.path.display()
                    );
                    assert!(!kept.pairs.pairs.is_empty());
                }
                Err(why) => eprintln!("{}: {why} on {}", g.name(), frame.path.display()),
            }
        }
    }

    /// The run on real raws: every raw in `GREYCARD_SAMPLES` surveyed,
    /// each group's plan (the sheet's lines are the window's test of
    /// the same name), the run into a scratch store and its result
    /// lines; then every sampled frame of each group developed and
    /// registered, and the group fitted and held out whatever its size,
    /// which the run itself does only from twenty frames. Prints; asserts
    /// only that the run wrote nothing it did not report. Ignored, since
    /// it wants the samples and a release build.
    #[test]
    #[ignore]
    fn the_samples_run() {
        let Some(dir) = std::env::var_os("GREYCARD_SAMPLES").map(PathBuf::from) else {
            eprintln!("set GREYCARD_SAMPLES to a folder of raws");
            return;
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        files.sort();
        let survey = survey_files(&files, &|_, _| {}, &AtomicBool::new(false));
        let curve = DisplayCurve::Channels;
        let plans = plan(&survey.groups, &HashMap::new(), curve, false);
        for (g, p) in survey.groups.iter().zip(&plans) {
            eprintln!("plan: {}: {p:?}", g.name());
        }
        let lenses = greycard_lens::Store::user()
            .ok()
            .and_then(|s| s.load())
            .map(|(db, _)| db);
        eprintln!("lens database: {}", lenses.is_some());

        let store = scratch_store("samples-run");
        let results = run(
            &survey.groups,
            &store,
            Choices {
                curve,
                replace: false,
                chosen: &[],
                scope: Scope::Library,
            },
            lenses.as_ref(),
            &AtomicBool::new(false),
            &mut |_| {},
        );
        for r in &results {
            eprintln!("result: {}", r.line());
        }
        let written = std::fs::read_dir(&store).map_or(0, |d| d.count());
        let fitted = results
            .iter()
            .filter(|r| matches!(r.outcome, Outcome::Fitted { .. } | Outcome::Borrowed { .. }))
            .count();
        assert!(written <= fitted, "{written} tables for {fitted} fits");
        crate::testing::remove_dir_retry(&store);

        for g in &survey.groups {
            let mut kept = Vec::new();
            for frame in sample(&g.frames, SAMPLE) {
                let name = frame.path.file_name().unwrap().to_string_lossy();
                match measure(&frame, curve, lenses.as_ref()) {
                    Ok(k) => {
                        eprintln!(
                            "  {}: {name} ({}): {} blocks of {}",
                            g.name(),
                            if frame.fixed { "fixed" } else { "adaptive" },
                            k.pairs.pairs.len(),
                            k.pairs.total
                        );
                        kept.push(k);
                    }
                    Err(why) => eprintln!("  {}: {name}: {why}", g.name()),
                }
            }
            if kept.len() < 2 {
                eprintln!("measured: {}: {} frames kept, no fit", g.name(), kept.len());
                continue;
            }
            let (x, y, ids) = stacked(&kept);
            let fit = fit_group(&x, &y, &ids);
            eprintln!(
                "measured: {}: {} frames kept of {}, ΔE {:.4} fitted, {} held out",
                g.name(),
                kept.len(),
                g.frames.len(),
                fit.fitted,
                fit.held_out.map_or("none".into(), |h| format!("{h:.4}")),
            );
        }
    }
}
