//! The camera match's sheet: the Look section's "Fit this camera's
//! look". The scope is surveyed for its bodies and picture styles off
//! the window's thread, the sheet says what the fit will do with each,
//! and Fit runs [`greycard_engine::camera_match::run`] on a thread of
//! its own, its progress and each group's result coming back here, the
//! look list read again when it is done.
//!
//! Each body-and-style line has a box, every one checked at first; Fit
//! runs over the checked groups, and the choice is kept for the
//! scope's next run (`settings::match_unchecked`). A refit's sheet
//! lists only the look's own groups, all checked, and keeps nothing.
//!
//! The run develops under the open picture's display curve, which the
//! sheet says, and every table it writes is that curve's. Opened from
//! the Look section's refit, the sheet runs over the chosen look's own
//! group (and its donor, for a borrowed look) rather than the scope's
//! every group.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::tr;
use greycard_engine::camera_match::{self as fit, Group, Plan, Progress, Survey};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::panel::assets::looks_wanted;
use crate::panel::look_remove::store as look_store;
use crate::{App, MatchGroup, STATE, Shared, State};

/// How often the fit's held-out count is passed on to the window: it
/// finishes several a second across the threads.
const FIT_TICK: std::time::Duration = std::time::Duration::from_millis(100);

/// Lets the fit's counts through at most once a [`FIT_TICK`], and the
/// last of a group's always.
#[derive(Default)]
struct Throttle {
    last: Option<std::time::Instant>,
}

impl Throttle {
    fn pass(&mut self, now: std::time::Instant, last_of_group: bool) -> bool {
        let due = self
            .last
            .is_none_or(|t| now.saturating_duration_since(t) >= FIT_TICK);
        if due || last_of_group {
            self.last = Some(now);
        }
        due || last_of_group
    }
}

/// What the sheet shows of a run's progress: the bar's fill, where it
/// moves (the run's frames developed over its total; the fit's own
/// count says its words and leaves the bar where the frames left it;
/// the bar steps back only when a group short of usable frames draws
/// more, which raises the total), and the words, the count first so a
/// long group name is what the card cuts. Nothing once Stop has been
/// pressed: "stopping" stands until the run ends.
fn progress_view(stopped: bool, p: &Progress) -> Option<(Option<f32>, Option<String>)> {
    if stopped {
        return None;
    }
    match p {
        Progress::Frame {
            group,
            index,
            of,
            done,
            total,
        } => Some((
            Some((*done as f32 / (*total).max(1) as f32).clamp(0.0, 1.0)),
            Some(tr!(
                "{index} of {n} frame \u{b7} {group}"
                    | "{index} of {n} frames \u{b7} {group}" % *of,
                index = index,
                group = group
            )),
        )),
        Progress::Bar { done, total } => Some((
            Some((*done as f32 / (*total).max(1) as f32).clamp(0.0, 1.0)),
            None,
        )),
        Progress::Fit { group, done, of } => Some((
            None,
            Some(tr!(
                "{done} of {of} held out \u{b7} {group}",
                done = done,
                of = of,
                group = group
            )),
        )),
        Progress::Done(_) => None,
    }
}

/// What Stop says: a fit under way is not looked at until it is done.
fn stopping_words(fitting: bool) -> String {
    if fitting {
        tr!("stopping after this group...")
    } else {
        tr!("stopping after this frame...")
    }
}

/// The line under Fit once a run has gone to its end.
fn done_note() -> String {
    tr!("Done. Change a group, the scope, or Replace existing looks to fit again.")
}

/// The scopes, as the sheet names them.
pub(crate) const LIBRARY: &str = "Library";
pub(crate) const FOLDER: &str = "This folder";

/// The sheet's state between its callbacks.
#[derive(Default)]
pub(crate) struct Sheet {
    /// Counts the surveys and the runs asked for, so an answer to one
    /// the sheet has since moved on from is dropped.
    generation: u64,
    survey: Option<Survey>,
    /// While the scope is surveyed from its files: the raws read and of
    /// how many.
    reading: Option<(usize, usize)>,
    /// Why the scope's survey failed, when it did.
    failed: Option<String>,
    /// Stops the survey under way: the next one sets it, so a sheet
    /// opened again or a scope picked while the files are read does
    /// not leave the last survey reading the share beside it.
    surveying: Option<Arc<AtomicBool>>,
    /// The run under way, to stop it.
    cancel: Option<Arc<AtomicBool>>,
    results: Vec<String>,
    /// The run is in a group's fit, which Stop does not cut short.
    fitting: bool,
    /// A run over the sheet's choices went to its end. Fit stays off
    /// until a choice changes: the tables it wrote are a fit from as
    /// many frames, which the plan would let the same run write again.
    done: bool,
    /// The display curve the run develops under: the open picture's
    /// when the sheet was opened.
    curve: greycard_edit::DisplayCurve,
    /// The look a refit is for, when the sheet was opened for one, and
    /// its tables as the look list had them.
    refit: Option<(String, Vec<greycard_edit::look::Entry>)>,
    /// What the unchecked groups are remembered under: "library", or
    /// the folder's path.
    scope_key: String,
    /// What the survey was over: the library, or the one folder chosen.
    scope: fit::Scope,
    /// The groups left unchecked, by their look names. A group not
    /// here is checked, so one seen for the first time is.
    unchecked: std::collections::BTreeSet<String>,
    /// Optional custom look names typed for new (unfitted) recipe
    /// groups, keyed by canonical `Group::name()`.
    custom_names: HashMap<String, String>,
    /// The canonical `Group::name()` whose inline name field is open.
    editing_name: Option<String>,
    /// The name that field held when it was opened, put back by Esc:
    /// None when it held none.
    name_at_open: Option<String>,
    /// The looks in the look folder as the plan and the names go by
    /// them, from the listing the panel holds ([`take_existing`]), and
    /// that listing's generation.
    existing: Arc<HashMap<String, fit::Existing>>,
    existing_from: u64,
    /// The look folder has not been listed yet, so what the fit would do
    /// is not known.
    unlisted: bool,
}

impl Sheet {
    /// Whether a run is under way, writing looks.
    pub(crate) fn running(&self) -> bool {
        self.cancel.is_some()
    }

    /// The groups the run is over: the scope's, or for a refit the
    /// look's own and its donor's. A refit whose look no group in the
    /// scope makes runs over none, so Fit is off, and
    /// [`Sheet::curve_note`] says why: a run over every group is the
    /// sheet's own job, not the refit's.
    fn groups(&self) -> Option<Vec<Group>> {
        let survey = self.survey.as_ref()?;
        Some(match &self.refit {
            Some((name, tables)) => {
                let tables: Vec<&greycard_edit::look::Entry> = tables.iter().collect();
                fit::refit_groups(&survey.groups, name, &tables).unwrap_or_default()
            }
            None => survey.groups.clone(),
        })
    }

    /// One flag a group of [`Sheet::groups`]: whether it is checked.
    fn chosen(&self, groups: &[Group]) -> Vec<bool> {
        groups
            .iter()
            .map(|g| !self.unchecked.contains(&g.name()))
            .collect()
    }

    /// The box of group `i` pressed: the scope's groups now unchecked,
    /// to keep. None for a group the sheet does not list, and while a
    /// run is under way.
    fn toggle(&mut self, i: usize) -> Option<Vec<String>> {
        if self.cancel.is_some() {
            return None;
        }
        let name = self.groups()?.get(i)?.name();
        if !self.unchecked.remove(&name) {
            self.unchecked.insert(name);
        }
        self.done = false;
        Some(self.unchecked.iter().cloned().collect())
    }

    /// Toggle the inline custom-name field for the `i`-th group.
    fn toggle_editing_name(&mut self, i: usize) -> bool {
        let Some(groups) = self.groups() else {
            return false;
        };
        let Some(g) = groups.get(i) else {
            return false;
        };
        let key = g.name();
        if self.editing_name.as_deref() == Some(key.as_str()) {
            self.editing_name = None;
            self.name_at_open = None;
        } else {
            self.name_at_open = self.custom_names.get(&key).cloned();
            self.editing_name = Some(key);
        }
        true
    }

    /// Esc in the `i`-th group's name field: the name it held when it
    /// was opened put back, and the field closed. False for a group
    /// whose field is not open.
    fn cancel_editing_name(&mut self, i: usize) -> bool {
        let Some(key) = self.groups().and_then(|g| g.get(i).map(Group::name)) else {
            return false;
        };
        if self.editing_name.as_deref() != Some(key.as_str()) {
            return false;
        }
        match self.name_at_open.take() {
            Some(name) => self.custom_names.insert(key, name),
            None => self.custom_names.remove(&key),
        };
        self.editing_name = None;
        true
    }

    /// Update the typed custom look name for the `i`-th group.
    fn set_custom_name(&mut self, i: usize, text: String) -> bool {
        let Some(groups) = self.groups() else {
            return false;
        };
        let Some(g) = groups.get(i) else {
            return false;
        };
        let key = g.name();
        if text.is_empty() {
            self.custom_names.remove(&key);
        } else {
            self.custom_names.insert(key, text);
        }
        self.done = false;
        true
    }

    /// Whether group `g` can be given a custom look name on this sheet:
    /// only new (unfitted) camera recipe groups on a normal run (not a
    /// refit of an existing look).
    fn can_name(&self, g: &Group, existing: &HashMap<String, fit::Existing>) -> bool {
        self.refit.is_none() && g.recipe && !g.has_existing_fitted(existing)
    }

    /// Validate a typed custom name for group `key`, returning a user-
    /// facing refusal when invalid or colliding with an existing look
    /// in `fitted/`, another group's custom name in this run, or where
    /// another group's own name writes its table.
    fn name_error(
        &self,
        key: &str,
        raw: &str,
        existing: &HashMap<String, fit::Existing>,
    ) -> Option<String> {
        // The survey's groups, not cloned: only a sheet that is not a
        // refit names groups, and its groups are the survey's.
        let defaults: Vec<String> = self
            .survey
            .iter()
            .flat_map(|s| &s.groups)
            .filter(|g| g.name() != key)
            .map(|g| fit::stored_name(g, existing))
            .collect();
        custom_name_refusal(raw, key, existing, &self.custom_names, &defaults)
    }

    /// Apply any valid custom names to `groups` (setting `g.look` to
    /// `fitted/<name>`), returning `true` if any checked group has a
    /// validation error.
    fn apply_custom_names(
        &self,
        groups: &mut [Group],
        chosen: &[bool],
        existing: &HashMap<String, fit::Existing>,
    ) -> bool {
        let mut any_error = false;
        for (g, &checked) in groups.iter_mut().zip(chosen) {
            if !self.can_name(g, existing) {
                continue;
            }
            let key = g.name();
            let Some(raw) = self.custom_names.get(&key) else {
                continue;
            };
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if self.name_error(&key, raw, existing).is_some() {
                if checked {
                    any_error = true;
                }
                continue;
            }
            g.look = Some(format!(
                "{}/{}",
                greycard_edit::look::FITTED_FOLDER,
                trimmed
            ));
        }
        any_error
    }

    /// The line that says which curve the run develops under, and
    /// what a refit is for.
    fn curve_note(&self) -> String {
        let under = self.curve.phrase();
        let mut out = tr!(
            "Fits under {curve}; the look applies only there.",
            curve = under
        );
        if let Some((name, _)) = &self.refit {
            match (&self.survey, self.groups().is_some_and(|g| !g.is_empty())) {
                (Some(_), false) => {
                    out.push_str(&tr!(" Nothing here to refit {name} from.", name = name))
                }
                _ => out.push_str(&tr!(" Refitting {name}.", name = name)),
            }
        }
        out
    }
}

/// Where the library is and its roots, when one is indexed.
fn library_of(st: &State) -> Option<(PathBuf, Vec<PathBuf>)> {
    let path = st.views.index_path.clone()?;
    let roots = st.views.library.roots.list().to_vec();
    (!roots.is_empty()).then_some((path, roots))
}

/// The folder of the open frame, or of the browser's first.
fn folder_of(st: &State) -> Option<PathBuf> {
    let file = st
        .current
        .and_then(|i| st.path_at(i))
        .or(st.files.first())?;
    file.parent().map(Path::to_path_buf)
}

/// What a scope is surveyed from, read on the window's thread.
#[derive(Debug, Clone)]
struct Where {
    scope: String,
    library: Option<(PathBuf, Vec<PathBuf>)>,
    folder: Option<PathBuf>,
}

/// What a scope's choice is kept under: "library", or the folder as the
/// disk spells it.
fn scope_key(at: &Where) -> String {
    if at.scope == LIBRARY {
        return "library".to_string();
    }
    // The folder as the browser spells it: no call to the disk on the
    // window's thread, which a root that does not answer would hang.
    match &at.folder {
        Some(f) => f.display().to_string(),
        None => String::new(),
    }
}

/// Whether a tick is written to the settings file: not in a batch run,
/// which leaves the user's settings alone. (A test has no settings file
/// unless it sets one.) Reading is always done, so a capture shows the
/// choice the scope was left with.
fn persists(st: &State) -> bool {
    !st.window.batch
}

/// The groups the scope was left with unchecked.
fn remembered(key: &str) -> Vec<String> {
    if key.is_empty() {
        return Vec::new();
    }
    crate::settings::unchecked_for(&crate::settings::Settings::load().match_unchecked, key)
}

/// A scope's groups: the library's from the index; a folder's from
/// the index when the folder is under a root and the index has read
/// the tags of everything in it, else from the files themselves.
fn survey(
    at: &Where,
    progress: &(dyn Fn(usize, usize) + Sync),
    stop: &AtomicBool,
) -> Result<Survey, String> {
    if at.scope == LIBRARY {
        let (path, roots) = at
            .library
            .as_ref()
            .ok_or_else(|| tr!("no library is indexed"))?;
        let lib = greycard_library::Library::open_read_only(path).map_err(|e| e.to_string())?;
        return fit::survey_library(&lib, Some(roots)).map_err(|e| e.to_string());
    }
    let folder = at.folder.as_ref().ok_or_else(|| tr!("no folder is open"))?;
    if let Some((path, roots)) = &at.library
        && roots.iter().any(|r| folder.starts_with(r))
        && let Some(found) = from_index(path, folder, progress, stop)
    {
        return Ok(found);
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    Ok(fit::survey_files(&files, progress, stop))
}

/// A folder's groups from the index, its own frames only and not its
/// subfolders'; none when a raw in the folder has no row yet, when the
/// index has not read the tags of every raw under it, or when it will
/// not open. The raws with no fixed style are the folder's raws the
/// groups do not hold. The JPEGs beside its raws, which the index does
/// not keep a style of, are read from the files: `progress` and `stop`
/// are of that.
fn from_index(
    path: &Path,
    folder: &Path,
    progress: &(dyn Fn(usize, usize) + Sync),
    stop: &AtomicBool,
) -> Option<Survey> {
    let lib = greycard_library::Library::open_read_only(path).ok()?;
    let canonical = dunce::canonicalize(folder).ok()?;
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&canonical)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && !greycard_core::decode::is_hidden(p))
        .collect();
    entries.sort();
    let raws: Vec<PathBuf> = entries
        .iter()
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .cloned()
        .collect();
    if !indexed_whole(&lib.ids_of(&raws).ok()?) {
        return None;
    }
    let roots = [canonical.clone()];
    if fit::has_paired_jpeg(&entries) {
        if lib.styles_unread(Some(&roots)).ok()? > 0 {
            return None;
        }
        return fit::survey_indexed(&lib, &canonical, &entries, progress, stop).ok();
    }
    let mut survey = fit::survey_library(&lib, Some(&roots)).ok()?;
    if survey.unread > 0 {
        return None;
    }
    for g in &mut survey.groups {
        g.frames
            .retain(|f| f.path.parent() == Some(canonical.as_path()));
    }
    survey.groups.retain(|g| !g.frames.is_empty());
    let grouped: usize = survey.groups.iter().map(|g| g.frames.len()).sum();
    survey.no_style = raws.len().saturating_sub(grouped);
    Some(survey)
}

/// Whether the index has a row for every one of a folder's raws.
fn indexed_whole(ids: &[Option<i64>]) -> bool {
    ids.iter().all(Option::is_some)
}

/// One line for a group before the run: its frames and what the fit
/// will do with it.
#[cfg(test)]
pub(crate) fn group_line(g: &Group, plan: &Plan) -> String {
    group_line_as(g, &g.label(), plan)
}

/// [`group_line`], naming the group `name` (the look's own name when a
/// renamed look will be updated in place).
pub(crate) fn group_line_as(g: &Group, name: &str, plan: &Plan) -> String {
    let n = g.frames.len();
    let mut out = tr!(
        "{name}: {n} frame, {fixed} with the adaptive settings off"
            | "{name}: {n} frames, {fixed} with the adaptive settings off" % n,
        name = name,
        fixed = g.fixed()
    );
    match plan {
        Plan::Fit { replaces } => {
            out.push_str(&tr!(" — fits on {n} of them", n = g.candidates()));
            if g.left_out() > 0 {
                out.push_str(&tr!(
                    "; the {n} with an adaptive setting on are left out",
                    n = g.left_out()
                ));
            }
            if g.one_folder() {
                out.push_str(&tr!("; all from one folder, so the fit will be narrow"));
            }
            if let Some(warning) = replaces {
                out.push_str(&format!("; {warning}"));
            }
        }
        Plan::Borrow { from, replaces, .. } => {
            out.push_str(&tr!(
                " — too few; borrows the look fitted on {from}",
                from = from
            ));
            if let Some(warning) = replaces {
                out.push_str(&format!("; {warning}"));
            }
        }
        Plan::Donor => out.push_str(&tr!(" — read only, for a borrow")),
        Plan::Skip(why) if why == fit::NOT_CHOSEN => out.push_str(&tr!(" — not chosen")),
        Plan::Skip(why) => out.push_str(&tr!(" — skipped: {why}", why = why)),
    }
    out
}

/// What a chosen group that borrows must also say: that the group it
/// borrows from is not being fitted. Empty for anything else.
fn donor_note(plan: &Plan, chosen: &[bool]) -> String {
    match plan {
        Plan::Borrow { donor, .. } if !chosen.get(*donor).copied().unwrap_or(true) => {
            tr!("; its source is unchecked, so read only")
        }
        _ => String::new(),
    }
}

/// How many checked groups the run plans to fit or borrow for, by the
/// plan the run itself follows: one it fits or borrows for. A checked
/// group the plan skips (under [`fit::MIN_FRAMES`] with nothing to
/// borrow, all from one folder, or a table left alone) is not counted;
/// its line says why.
fn fitting(plans: &[Plan], chosen: &[bool]) -> usize {
    plans
        .iter()
        .zip(chosen)
        .filter(|(p, c)| **c && matches!(p, Plan::Fit { .. } | Plan::Borrow { .. }))
        .count()
}

/// The Fit button's words, and the line under it: the groups that will
/// be fitted are counted ([`fitting`]), the ones read only for a borrow
/// are said, and when none is checked the reason it is off. When groups
/// are checked and none of them will be fitted, the button is off as at
/// none, and the group lines say why. `donors` is how many groups not
/// checked are developed anyway because a checked one borrows from them.
pub(crate) fn fit_label(
    checked: usize,
    fitted: usize,
    have_groups: bool,
    donors: usize,
) -> (String, String) {
    match (fitted, checked, have_groups) {
        (0, 0, true) => (tr!("Fit"), tr!("No group is checked.")),
        (0, _, _) => (tr!("Fit"), String::new()),
        (n, _, _) => {
            let note = if donors > 0 {
                tr!("Also reads {n} unchecked group to borrow from."
                    | "Also reads {n} unchecked groups to borrow from." % donors)
            } else {
                String::new()
            };
            (tr!("Fit {n} group" | "Fit {n} groups" % n), note)
        }
    }
}

/// What the list says when it has no group in it.
pub(crate) fn no_group() -> String {
    tr!("No camera with a fixed picture style here.")
}
/// What the list says while the scope is surveyed.
pub(crate) fn reading() -> String {
    tr!("Reading the frames' picture styles...")
}

/// What the list says when it has no group, and the line under it:
/// while the survey runs, that it is reading and how far it has got;
/// when it failed, why, in the list; once it is in, that it found no
/// group, and what it left out.
fn survey_words(sheet: &Sheet) -> (String, String) {
    match (&sheet.survey, &sheet.failed) {
        (Some(_), _) if sheet.unlisted => (String::new(), String::new()),
        (Some(survey), _) => (no_group(), summary(survey)),
        (None, Some(why)) => (why.clone(), String::new()),
        (None, None) => (
            reading(),
            sheet
                .reading
                .map(|(done, of)| {
                    tr!(
                        "Reading picture styles: {done} of {of}",
                        done = done,
                        of = of
                    )
                })
                .unwrap_or_default(),
        ),
    }
}

/// The line under the groups: what the survey left out of them.
pub(crate) fn summary(survey: &Survey) -> String {
    let mut out = Vec::new();
    if survey.unread > 0 {
        out.push(tr!("{n} raw here has no picture style read yet."
            | "{n} raws here have no picture style read yet."
                % survey.unread));
    }
    if survey.no_style > 0 {
        out.push(tr!(
            "{n} raw has no fixed picture style and is not grouped."
                | "{n} raws have no fixed picture style and are not grouped." % survey.no_style
        ));
    }
    out.join(" ")
}

fn strings(lines: &[String]) -> ModelRc<slint::SharedString> {
    let v: Vec<slint::SharedString> = lines.iter().map(|s| s.as_str().into()).collect();
    ModelRc::new(VecModel::from(v))
}

/// Why a typed custom look name `raw` for group `key` cannot be used,
/// or `None` when empty or valid. `defaults` are where the run's other
/// groups write under their own names ([`fit::stored_name`]): a typed
/// name that lands on one is refused, as one typed twice is. Always
/// the typed name, never the other's own: that one has no field to
/// say it in, and it is counted whether or not the other group is
/// itself renamed, so the refusal does not come and go with another
/// group's field, and no order of typing lets two groups write one
/// file.
fn custom_name_refusal(
    raw: &str,
    key: &str,
    existing: &HashMap<String, fit::Existing>,
    others: &HashMap<String, String>,
    defaults: &[String],
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(why) = greycard_edit::look::name_refusal(trimmed) {
        return Some(why);
    }
    if let Some(why) = look_there(trimmed, existing) {
        return Some(why);
    }
    let lower = trimmed.to_lowercase();
    let folder = greycard_edit::look::FITTED_FOLDER;
    let target = format!("{folder}/{trimmed}").to_lowercase();
    let collides_other = others
        .iter()
        .any(|(other_key, other_raw)| other_key != key && other_raw.trim().to_lowercase() == lower)
        || defaults.iter().any(|d| d.to_lowercase() == target);
    if collides_other {
        return Some(tr!(
            "Another group is already named \"{new}\".",
            new = trimmed
        ));
    }
    None
}

/// The refusal of a look name typed that a look in the match's folder
/// has already, case aside.
fn look_there(name: &str, existing: &HashMap<String, fit::Existing>) -> Option<String> {
    let lower = name.to_lowercase();
    let folder = greycard_edit::look::FITTED_FOLDER;
    let there = existing.keys().any(|stem| {
        if greycard_edit::look::folder_part(stem) != Some(folder) {
            return false;
        }
        let file = greycard_edit::look::file_part(stem);
        let base = greycard_edit::DisplayCurve::ALL
            .into_iter()
            .filter(|&c| c != greycard_edit::DisplayCurve::Channels)
            .find_map(|c| file.strip_suffix(&format!(".{}", c.key())))
            .unwrap_or(file);
        base.to_lowercase() == lower
    });
    there.then(|| tr!("There is a look called \"{new}\" already.", new = name))
}

/// [`look_there`] for each of the names a run is about to write under,
/// against the look folder read now: one put there since the listing the
/// sheet went by is not fitted over. Not on the window's thread.
fn name_taken(named: &[String], store: &Path) -> Option<String> {
    if named.is_empty() {
        return None;
    }
    let existing = fit::existing_in(store);
    named.iter().find_map(|name| look_there(name, &existing))
}

/// Take the looks there are from the listing the panel holds, when it is
/// another than the sheet has. Never a walk: the sheet is shown again at
/// each box and each letter of a name.
fn take_existing(st: &mut State) {
    let from = st.develop.looks_kept.generation();
    st.camera_match.unlisted = from == 0 && look_store().is_some();
    if st.camera_match.existing_from != from {
        let found = fit::existing_of(&st.develop.looks, &st.develop.looks_kept.files);
        st.camera_match.existing = Arc::new(found);
        st.camera_match.existing_from = from;
    }
}

/// Another listing is on show: the sheet, when it is up, plans by it.
pub(crate) fn listed(st: &mut State, app: &App) {
    take_existing(st);
    if app.get_match_open() {
        show(st, app);
    }
}

/// Put what the sheet knows on it.
fn show(st: &State, app: &App) {
    let sheet = &st.camera_match;
    let running = sheet.cancel.is_some();
    app.set_match_running(running);
    app.set_match_done(sheet.done);
    app.set_match_results(strings(&sheet.results));
    app.set_match_curve_note(sheet.curve_note().into());
    let (list_note, summary_line) = survey_words(sheet);
    app.set_match_list_note(list_note.into());
    app.set_match_summary(summary_line.into());
    match (&sheet.survey, sheet.groups()) {
        // Nothing is said of the groups before the look folder is listed.
        (Some(_), Some(mut groups)) if !sheet.unlisted => {
            let existing = sheet.existing.clone();
            let chosen = sheet.chosen(&groups);
            let canonical_keys: Vec<String> = groups.iter().map(|g| g.name()).collect();
            let can_names: Vec<bool> = groups
                .iter()
                .map(|g| sheet.can_name(g, &existing))
                .collect();
            let any_name_error = sheet.apply_custom_names(&mut groups, &chosen, &existing);
            let plans = fit::plan_chosen(
                &groups,
                &existing,
                sheet.curve,
                app.get_match_replace(),
                &chosen,
                sheet.scope,
            );
            let rows: Vec<MatchGroup> = groups
                .iter()
                .zip(&plans)
                .zip(&chosen)
                .enumerate()
                .map(|(i, ((g, p), &checked))| {
                    let key = &canonical_keys[i];
                    let can_name = can_names[i];
                    let raw = sheet
                        .custom_names
                        .get(key)
                        .map(String::as_str)
                        .unwrap_or("");
                    let name_error = if can_name {
                        sheet.name_error(key, raw, &existing).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let editing_name =
                        can_name && sheet.editing_name.as_deref() == Some(key.as_str());
                    let label = g.label_in(&existing);
                    MatchGroup {
                        name: label.clone().into(),
                        text: format!("{}{}", group_line_as(g, &label, p), donor_note(p, &chosen))
                            .into(),
                        checked,
                        can_name,
                        custom_name: raw.into(),
                        name_error: name_error.into(),
                        editing_name,
                    }
                })
                .collect();
            let current = app.get_match_groups();
            match current.as_any().downcast_ref::<VecModel<MatchGroup>>() {
                Some(model) if model.row_count() == rows.len() => {
                    for (i, row) in rows.into_iter().enumerate() {
                        model.set_row_data(i, row);
                    }
                }
                _ => app.set_match_groups(ModelRc::new(VecModel::from(rows))),
            }
            // Only the checked groups the plan fits or borrows for: one
            // it skips is said on its line, not promised on the button.
            let checked = chosen.iter().filter(|c| **c).count();
            let n = fitting(&plans, &chosen);
            let donors = plans.iter().filter(|p| matches!(p, Plan::Donor)).count();
            let (label, note) = fit_label(checked, n, !groups.is_empty(), donors);
            app.set_match_fit_label(label.into());
            app.set_match_fit_note(if sheet.done {
                done_note().into()
            } else {
                note.into()
            });
            app.set_match_can_fit(n > 0 && !sheet.done && !any_name_error);
        }
        _ => {
            app.set_match_groups(ModelRc::new(VecModel::from(Vec::<MatchGroup>::new())));
            app.set_match_fit_label(tr!("Fit").into());
            app.set_match_fit_note("".into());
            app.set_match_can_fit(false);
        }
    }
}

/// Survey the sheet's scope on a thread and show the answer.
fn start_survey(st: &mut State, app: &App) {
    st.camera_match.generation += 1;
    st.camera_match.done = false;
    st.camera_match.survey = None;
    st.camera_match.reading = None;
    st.camera_match.failed = None;
    st.camera_match.custom_names.clear();
    st.camera_match.editing_name = None;
    st.camera_match.name_at_open = None;
    if let Some(last) = st.camera_match.surveying.take() {
        last.store(true, Ordering::Relaxed);
    }
    let stop = Arc::new(AtomicBool::new(false));
    st.camera_match.surveying = Some(stop.clone());
    let generation = st.camera_match.generation;
    let at = Where {
        scope: app.get_match_scope().to_string(),
        library: library_of(st),
        folder: folder_of(st),
    };
    st.camera_match.scope = if at.scope == LIBRARY {
        fit::Scope::Library
    } else {
        fit::Scope::Folder
    };
    // What the scope's last run left unchecked; a refit's sheet starts
    // with everything of its look's checked and keeps nothing.
    st.camera_match.scope_key = scope_key(&at);
    st.camera_match.unchecked = if st.camera_match.refit.is_some() {
        Default::default()
    } else {
        remembered(&st.camera_match.scope_key).into_iter().collect()
    };
    // The plan is by the looks there are: those held, and what a walk
    // finds changed when it comes ([`listed`]).
    looks_wanted(st, app);
    take_existing(st);
    show(st, app);
    let app_weak = app.as_weak();
    std::thread::spawn(move || {
        // The count, at most once a tick and the last always.
        let throttle = std::sync::Mutex::new(Throttle::default());
        let heard = |done: usize, of: usize| {
            let due = throttle
                .lock()
                .is_ok_and(|mut t| t.pass(std::time::Instant::now(), done == of));
            if !due {
                return;
            }
            let app_weak = app_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state)) =
                    (app_weak.upgrade(), STATE.with(|s| s.borrow().clone()))
                else {
                    return;
                };
                let mut st = state.borrow_mut();
                if st.camera_match.generation != generation || st.camera_match.survey.is_some() {
                    return;
                }
                // The threads report as they finish, so a count can
                // arrive behind a larger one.
                let was = st.camera_match.reading.map_or(0, |(d, _)| d);
                st.camera_match.reading = Some((done.max(was), of));
                show(&st, &app);
            });
        };
        let found = survey(&at, &heard, &stop);
        let _ = slint::invoke_from_event_loop(move || {
            let (Some(app), Some(state)) = (app_weak.upgrade(), STATE.with(|s| s.borrow().clone()))
            else {
                return;
            };
            let mut st = state.borrow_mut();
            if st.camera_match.generation != generation {
                return;
            }
            st.camera_match.reading = None;
            match found {
                Ok(survey) => st.camera_match.survey = Some(survey),
                Err(why) => st.camera_match.failed = Some(why),
            }
            show(&st, &app);
        });
    });
}

/// Open the sheet on the library when there is one, else the folder,
/// to fit under the open picture's display curve; for a refit of the
/// look named, over that look's group. A run under way keeps the sheet
/// as it is.
pub(crate) fn open(st: &mut State, app: &App, refit: Option<String>) {
    let library = library_of(st).is_some();
    let scopes: Vec<String> = if library {
        vec![LIBRARY.into(), FOLDER.into()]
    } else {
        vec![FOLDER.into()]
    };
    app.set_match_scopes(strings(&scopes));
    app.set_match_scope_note(
        if library {
            String::new()
        } else {
            tr!("No library yet: this folder only.")
        }
        .into(),
    );
    if st.camera_match.cancel.is_none() {
        // The LIGHT section's choice, which is the picture's even
        // before the edit has recorded a switch just made.
        st.camera_match.curve =
            greycard_edit::DisplayCurve::from_name(app.get_display_curve().as_str())
                .unwrap_or(st.develop.edit.display_curve);
        st.camera_match.refit = refit.map(|name| {
            let tables = greycard_edit::look::tables_of(&st.develop.looks, &name)
                .into_iter()
                .cloned()
                .collect();
            (name, tables)
        });
        app.set_match_scope(if library { LIBRARY } else { FOLDER }.into());
        st.camera_match.results.clear();
        app.set_match_progress("".into());
        app.set_match_fraction(-1.0);
        start_survey(st, app);
    } else {
        show(st, app);
    }
    app.set_match_open(true);
}

/// Run the fit over the surveyed groups on a thread of its own.
fn start_run(st: &mut State, app: &App) {
    let Some(mut groups) = st.camera_match.groups() else {
        return;
    };
    if st.camera_match.cancel.is_some() || groups.is_empty() {
        return;
    }
    let Some(store) = look_store() else {
        app.set_match_progress(tr!("There is no look folder on this machine.").into());
        app.set_match_fraction(-1.0);
        return;
    };
    let chosen = st.camera_match.chosen(&groups);
    if !chosen.iter().any(|c| *c) {
        return;
    }
    let existing = st.camera_match.existing.clone();
    if st
        .camera_match
        .apply_custom_names(&mut groups, &chosen, &existing)
    {
        show(st, app);
        return;
    }
    st.camera_match.editing_name = None;
    st.camera_match.name_at_open = None;
    // The names typed, to be asked of the folder as it is before the run.
    let named: Vec<String> = match st.camera_match.refit {
        Some(_) => Vec::new(),
        None => groups
            .iter()
            .zip(&chosen)
            .filter(|(_, chosen)| **chosen)
            .filter_map(|(g, _)| g.look.as_deref())
            .map(|look| greycard_edit::look::file_part(look).to_string())
            .collect(),
    };
    let curve = st.camera_match.curve;
    let scope = st.camera_match.scope;
    let replace = app.get_match_replace();
    let cancel = Arc::new(AtomicBool::new(false));
    st.camera_match.cancel = Some(cancel.clone());
    st.camera_match.results.clear();
    st.camera_match.fitting = false;
    st.camera_match.done = false;
    st.camera_match.generation += 1;
    let generation = st.camera_match.generation;
    show(st, app);
    app.set_match_progress(tr!("starting...").into());
    app.set_match_fraction(-1.0);
    // On the jobs list, by thousandths of the run.
    st.work.jobs.start_work(
        tr!("Fit this camera's look"),
        1000,
        crate::jobs::Kind::Match,
        true,
    );
    st.work.jobs.show(app);
    let app_weak = app.as_weak();
    // Each message is handled on the window's thread, in order.
    let post = move |message: Message| {
        let app_weak = app_weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let (Some(app), Some(state)) = (app_weak.upgrade(), STATE.with(|s| s.borrow().clone()))
            else {
                return;
            };
            let mut st = state.borrow_mut();
            heard(&mut st, &app, generation, message);
        });
    };
    let mut throttle = Throttle::default();
    std::thread::spawn(move || {
        if let Some(why) = name_taken(&named, &store) {
            tracing::info!("camera match: not begun: {why}");
            post(Message::Finished {
                end: why,
                complete: false,
            });
            return;
        }
        let lenses = greycard_lens::Store::user()
            .ok()
            .and_then(|s| s.load())
            .map(|(db, _)| db);
        let started = std::time::Instant::now();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fit::run(
                &groups,
                &store,
                fit::Choices {
                    curve,
                    replace,
                    chosen: &chosen,
                    scope,
                },
                lenses.as_ref(),
                &cancel,
                &mut |p| {
                    if let Progress::Fit { done, of, .. } = &p
                        && !throttle.pass(std::time::Instant::now(), done == of)
                    {
                        return;
                    }
                    post(Message::Progress(p));
                },
            )
        }));
        let stopped = cancel.load(Ordering::Relaxed);
        let (end, complete) = match ran {
            Ok(results) => {
                let written = results
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.outcome,
                            fit::Outcome::Fitted { .. } | fit::Outcome::Borrowed { .. }
                        )
                    })
                    .count();
                tracing::info!(
                    "camera match: {} groups, {written} looks written in {:.1} s{}",
                    results.len(),
                    started.elapsed().as_secs_f64(),
                    if stopped { ", stopped" } else { "" }
                );
                let words = match (stopped, written) {
                    (true, _) => tr!("Stopped. {n} written.", n = written),
                    (false, 0) => tr!("Done: no look written."),
                    (false, n) => tr!(
                        "Done: {n} look written to {folder}."
                            | "Done: {n} looks written to {folder}." % n,
                        folder = written_to(&results, &store).display()
                    ),
                };
                (words, !stopped)
            }
            Err(panic) => {
                let why = crate::worker::panic_message(&*panic);
                tracing::error!("camera match: {why}");
                (tr!("The fit stopped: {why}", why = why), false)
            }
        };
        post(Message::Finished { end, complete });
    });
}

/// The folder the run's last line names: the match's own when every
/// table it wrote is there, else the look folder.
fn written_to(results: &[fit::GroupResult], store: &Path) -> PathBuf {
    let mut written = results.iter().filter(|r| {
        matches!(
            r.outcome,
            fit::Outcome::Fitted { .. } | fit::Outcome::Borrowed { .. }
        )
    });
    if written.all(|r| r.in_fitted) {
        store.join(greycard_edit::look::FITTED_FOLDER)
    } else {
        store.to_path_buf()
    }
}

/// What the run says to the window.
enum Message {
    Progress(Progress),
    /// The run is over: the words to leave on the sheet, and whether
    /// it went to its end, neither stopped nor failed.
    Finished {
        end: String,
        complete: bool,
    },
}

fn heard(st: &mut State, app: &App, generation: u64, message: Message) {
    if st.camera_match.generation != generation {
        return;
    }
    match message {
        Message::Progress(Progress::Done(result)) => {
            st.camera_match.results.push(result.line());
            app.set_match_results(strings(&st.camera_match.results));
        }
        Message::Progress(p) => {
            match p {
                Progress::Fit { .. } => st.camera_match.fitting = true,
                Progress::Frame { .. } | Progress::Bar { .. } => st.camera_match.fitting = false,
                Progress::Done(_) => {}
            }
            let stopped = st
                .camera_match
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed));
            if let Some((fraction, words)) = progress_view(stopped, &p) {
                if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Match) {
                    let was = st
                        .work
                        .jobs
                        .get(id)
                        .map_or((0, String::new()), |j| (j.done, j.line.clone()));
                    let done =
                        fraction.map_or(was.0, |f| (f.clamp(0.0, 1.0) * 1000.0).round() as usize);
                    let line = words.clone().unwrap_or(was.1);
                    st.work.jobs.progress(id, done, line);
                    st.work.jobs.show(app);
                }
                if let Some(fraction) = fraction {
                    app.set_match_fraction(fraction);
                }
                if let Some(words) = words {
                    app.set_match_progress(words.into());
                }
            }
        }
        Message::Finished { end, complete } => {
            // Whatever is still on its way is of a run that is over.
            st.camera_match.generation += 1;
            let stopped = st
                .camera_match
                .cancel
                .take()
                .is_some_and(|c| c.load(Ordering::Relaxed));
            st.camera_match.done = complete;
            if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Match) {
                if !complete && !stopped {
                    st.work.jobs.mark_failed(id);
                }
                st.work.jobs.finish(id, stopped, end.clone());
                st.work.jobs.show(app);
            }
            app.set_match_fraction(-1.0);
            app.set_match_progress(end.into());
            show(st, app);
            // The look resolved again: a refit replaces the table in
            // place, and the picture that asked for it now takes it. The
            // new tables are in the picker when the walk asked here is
            // done, and on this sheet.
            st.develop.look_for = None;
            looks_wanted(st, app);
            // The frames not open that use a table it wrote show it
            // too, once the pool has made their pictures again.
            crate::edited::looks_moved(st);
            app.window().request_redraw();
        }
    }
}

/// Press Fit once the survey is read, as a snapshot's `--sheet
/// matched` asks: tried every 20 ms, `tries` times.
pub(crate) fn fit_when_read(app: &App, tries: u32) {
    let weak = app.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(20), move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if app.get_match_can_fit() {
            app.invoke_match_fit();
        } else if tries > 0 {
            fit_when_read(&app, tries - 1);
        } else {
            tracing::warn!("--sheet matched: the scope was never read");
        }
    });
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_asked(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if crate::panel::queue_view::refused(&state.borrow(), "the camera match") {
                return;
            }
            open(&mut state.borrow_mut(), &app, None);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_scope_picked(move |_| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            start_survey(&mut state.borrow_mut(), &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_replace_toggled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            st.camera_match.done = false;
            show(&st, &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_group_toggled(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(unchecked) = st.camera_match.toggle(i.max(0) as usize) else {
                return;
            };
            // Kept as it is ticked, for the scope's next run; a refit's
            // narrowed list is not the scope's choice.
            if persists(&st) && st.camera_match.refit.is_none() {
                let key = st.camera_match.scope_key.clone();
                if !key.is_empty() {
                    crate::settings::Settings::change(|s| {
                        crate::settings::remember_unchecked(&mut s.match_unchecked, &key, unchecked)
                    });
                }
            }
            show(&st, &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_group_name_toggle(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if st.camera_match.toggle_editing_name(i.max(0) as usize) {
                show(&st, &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_group_name_cancel(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if st.camera_match.cancel_editing_name(i.max(0) as usize) {
                show(&st, &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_group_name_edited(move |i, text| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if st
                .camera_match
                .set_custom_name(i.max(0) as usize, text.into())
            {
                show(&st, &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_fit(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            start_run(&mut state.borrow_mut(), &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_match_cancel(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if let Some(cancel) = &st.camera_match.cancel {
                cancel.store(true, Ordering::Relaxed);
                app.set_match_progress(stopping_words(st.camera_match.fitting).into());
                if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Match) {
                    st.work.jobs.stopping(id);
                    st.work.jobs.show(&app);
                }
            }
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_match_close(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.set_match_open(false);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_engine::camera_match::{Frame, MIN_FRAMES};
    use std::time::{Duration, Instant};

    /// A group's box on the sheet, keyed by the group's name.
    const GROUP_CHECK: &str = "MatchSheet::group-check";

    /// The last line names the match's folder when every table went
    /// there, else the look folder.
    #[test]
    fn the_last_line_names_the_folder_written_to() {
        let store = Path::new("looks");
        let result = |outcome, in_fitted| fit::GroupResult {
            camera: "Canon EOS R6m2".into(),
            maker: "Canon".into(),
            style: "Canon Faithful".into(),
            name: "Canon EOS R6m2 Faithful".into(),
            outcome,
            dropped: Vec::new(),
            left_out: 0,
            radial: Vec::new(),
            one_folder: false,
            replaced: None,
            in_fitted,
        };
        let fitted = || fit::Outcome::Fitted {
            frames: 22,
            fitted: 0.01,
            held_out: None,
        };
        let borrowed = || fit::Outcome::Borrowed {
            from: "Canon EOS R6m2".into(),
            measured: None,
        };
        let skipped = || fit::Outcome::Skipped("too few".into());
        let all_in = [
            result(fitted(), true),
            result(skipped(), false),
            result(borrowed(), true),
        ];
        assert_eq!(written_to(&all_in, store), store.join("fitted"));
        let mixed = [result(fitted(), true), result(fitted(), false)];
        assert_eq!(written_to(&mixed, store), store);
    }

    #[test]
    fn the_bar_fills_by_frames_across_the_groups() {
        let frame = |group: &str, index, of, done, total| Progress::Frame {
            group: group.into(),
            index,
            of,
            done,
            total,
        };
        let (fraction, words) =
            progress_view(false, &frame("Canon EOS R6m2 Faithful", 3, 24, 3, 29)).unwrap();
        assert!((fraction.unwrap() - 3.0 / 29.0).abs() < 1e-6);
        assert_eq!(
            words.as_deref(),
            Some("3 of 24 frames \u{b7} Canon EOS R6m2 Faithful")
        );
        // The second group carries on from where the first left off.
        let (fraction, words) =
            progress_view(false, &frame("Canon EOS R5 Faithful", 1, 5, 24, 29)).unwrap();
        assert!((fraction.unwrap() - 24.0 / 29.0).abs() < 1e-6);
        assert!(words.unwrap().starts_with("1 of 5 frames"));
        // The last frame fills the bar, and a total of nothing does not
        // divide by it.
        assert_eq!(
            progress_view(false, &frame("g", 5, 5, 29, 29)).unwrap().0,
            Some(1.0)
        );
        assert_eq!(
            progress_view(false, &frame("g", 0, 1, 0, 0)).unwrap().0,
            Some(0.0)
        );
        // The fit's count changes the words and leaves the bar alone.
        let fit = Progress::Fit {
            group: "g".into(),
            done: 6,
            of: 24,
        };
        let (fraction, words) = progress_view(false, &fit).unwrap();
        assert_eq!(fraction, None);
        assert_eq!(words.as_deref(), Some("6 of 24 held out \u{b7} g"));
        // The bar alone says no words.
        let bar = Progress::Bar {
            done: 53,
            total: 53,
        };
        assert_eq!(progress_view(false, &bar), Some((Some(1.0), None)));
    }

    #[test]
    fn nothing_heard_after_stop_changes_the_sheet() {
        let frame = Progress::Frame {
            group: "g".into(),
            index: 2,
            of: 5,
            done: 2,
            total: 5,
        };
        let fit = Progress::Fit {
            group: "g".into(),
            done: 2,
            of: 5,
        };
        assert!(progress_view(false, &frame).is_some());
        assert!(progress_view(true, &frame).is_none());
        assert!(progress_view(true, &fit).is_none());
        assert_eq!(stopping_words(false), "stopping after this frame...");
        assert_eq!(stopping_words(true), "stopping after this group...");
    }

    /// The sheet as `heard` leaves it through a run that is stopped in
    /// a fit: the words stand, the bar holds, the end text survives.
    #[test]
    fn a_stopped_run_keeps_its_words_through_late_messages() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut st = state.borrow_mut();
        let cancel = Arc::new(AtomicBool::new(false));
        st.camera_match.cancel = Some(cancel.clone());
        st.camera_match.generation = 7;
        let fit = |done| {
            Message::Progress(Progress::Fit {
                group: "g".into(),
                done,
                of: 25,
            })
        };
        let frame = Message::Progress(Progress::Frame {
            group: "g".into(),
            index: 25,
            of: 25,
            done: 25,
            total: 25,
        });
        heard(&mut st, &app, 7, frame);
        assert_eq!(app.get_match_fraction(), 1.0);
        heard(&mut st, &app, 7, fit(5));
        assert!(st.camera_match.fitting);
        assert_eq!(app.get_match_progress(), "5 of 25 held out \u{b7} g");
        // Stop, as its button does.
        cancel.store(true, Ordering::Relaxed);
        app.set_match_progress(stopping_words(st.camera_match.fitting).into());
        heard(&mut st, &app, 7, fit(6));
        assert_eq!(app.get_match_progress(), "stopping after this group...");
        assert_eq!(app.get_match_fraction(), 1.0, "the bar holds");
        heard(
            &mut st,
            &app,
            7,
            Message::Finished {
                end: "Stopped. 1 written.".into(),
                complete: false,
            },
        );
        assert_eq!(app.get_match_progress(), "Stopped. 1 written.");
        // A message of the run that is over changes nothing.
        heard(&mut st, &app, 7, fit(7));
        assert_eq!(app.get_match_progress(), "Stopped. 1 written.");
        assert!(st.camera_match.cancel.is_none());
    }

    /// A run is a row on the jobs list: it moves with the sheet's bar
    /// and words, its Stop is the sheet's, and it ends stopped, failed
    /// when it ended short without a stop, or done.
    #[test]
    fn a_run_is_a_row_on_the_jobs_list() {
        use slint::Model as _;
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let row = || app.get_jobs().row_data(0).expect("the run's row");
        for (complete, stop, phase) in [
            (true, false, "done"),
            (false, true, "stopped"),
            (false, false, "failed"),
        ] {
            let mut st = state.borrow_mut();
            st.work.jobs = Default::default();
            let cancel = Arc::new(AtomicBool::new(false));
            st.camera_match.cancel = Some(cancel.clone());
            st.camera_match.generation = 7;
            st.work.jobs.start_work(
                "Fit this camera's look".into(),
                1000,
                crate::jobs::Kind::Match,
                true,
            );
            heard(
                &mut st,
                &app,
                7,
                Message::Progress(Progress::Frame {
                    group: "g".into(),
                    index: 5,
                    of: 10,
                    done: 5,
                    total: 10,
                }),
            );
            assert_eq!(row().progress, 0.5);
            assert_eq!(row().line, app.get_match_progress());
            drop(st);
            if stop {
                app.invoke_match_cancel();
                assert_eq!(row().phase, "stopping");
            }
            heard(
                &mut state.borrow_mut(),
                &app,
                7,
                Message::Finished {
                    end: "the end".into(),
                    complete,
                },
            );
            assert_eq!(row().phase, phase);
            assert_eq!(row().line, "The end");
        }
    }

    /// A run that goes to its end leaves Fit off, Close the sheet's
    /// button, until a choice changes; a stopped one leaves Fit on.
    #[test]
    fn fit_is_off_after_a_run_to_its_end_until_a_choice_changes() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut st = state.borrow_mut();
        let finish = |st: &mut State, complete: bool| {
            st.camera_match.cancel = Some(Arc::new(AtomicBool::new(false)));
            st.camera_match.generation = 7;
            heard(
                st,
                &app,
                7,
                Message::Finished {
                    end: "Done: 1 look written.".into(),
                    complete,
                },
            );
        };
        st.camera_match = two_bodies_two_styles();
        show(&st, &app);
        assert!(app.get_match_can_fit());
        finish(&mut st, true);
        assert!(!app.get_match_can_fit());
        assert!(app.get_match_done());
        assert_eq!(app.get_match_fit_note(), done_note());
        // A box pressed is a new choice: Fit again.
        st.camera_match.toggle(1).unwrap();
        show(&st, &app);
        assert!(app.get_match_can_fit());
        assert!(!app.get_match_done());
        assert_ne!(app.get_match_fit_note(), done_note());
        // Stopped, or failed, the run is not over its choices: Fit stays.
        finish(&mut st, false);
        assert!(app.get_match_can_fit());
        assert!(!app.get_match_done());
    }

    /// Closing the sheet while a run is under way hides it without
    /// canceling the run; reopening returns to the in-flight run.
    #[test]
    fn closing_while_running_keeps_the_run_in_the_background() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut st = state.borrow_mut();
            st.camera_match = two_bodies_two_styles();
            st.camera_match.cancel = Some(cancel.clone());
            show(&st, &app);
            app.set_match_open(true);
            app.set_match_progress("3 of 40 frames".into());
        }
        assert!(app.get_match_open());
        assert!(app.get_match_running());

        app.invoke_match_close();
        assert!(!app.get_match_open());
        assert!(state.borrow().camera_match.running());
        assert!(!cancel.load(Ordering::Relaxed));

        open(&mut state.borrow_mut(), &app, None);
        assert!(app.get_match_open());
        assert!(app.get_match_running());
        assert_eq!(app.get_match_progress(), "3 of 40 frames");
    }

    #[test]
    fn the_fit_counts_are_let_through_once_a_tick() {
        let mut throttle = Throttle::default();
        let t0 = Instant::now();
        assert!(throttle.pass(t0, false), "the first goes through");
        assert!(!throttle.pass(t0 + FIT_TICK / 4, false));
        assert!(!throttle.pass(t0 + FIT_TICK / 2, false));
        assert!(throttle.pass(t0 + FIT_TICK, false));
        // The last of a group is never held back, and starts a tick.
        assert!(throttle.pass(t0 + FIT_TICK + Duration::from_millis(1), true));
        assert!(!throttle.pass(t0 + FIT_TICK * 3 / 2, false));
    }

    fn group(camera: &str, folders: &[&str], n: usize, fixed: usize) -> Group {
        Group {
            camera: camera.into(),
            make: "Canon".into(),
            model: camera.into(),
            maker: "Canon".into(),
            style: "Canon Faithful".into(),
            frames: (0..n)
                .map(|i| Frame {
                    path: PathBuf::from(format!("/s/{}/{i:03}.CR3", folders[i % folders.len()])),
                    taken: None,
                    lens: None,
                    fixed: i < fixed,
                    jpeg: None,
                    lift: None,
                })
                .collect(),
            look: None,
            recipe: false,
        }
    }

    #[test]
    fn custom_recipe_names_validate_and_apply_only_to_new_recipes() {
        let mut sheet = Sheet::default();
        let mut existing = std::collections::HashMap::new();
        existing.insert("fitted/Existing Look".to_string(), fit::Existing::Own);
        let mut others = std::collections::HashMap::new();
        others.insert("g2".into(), "Taken Twice".into());

        // Empty or whitespace is allowed (means default name).
        assert_eq!(custom_name_refusal("", "g1", &existing, &others, &[]), None);
        assert_eq!(
            custom_name_refusal("   ", "g1", &existing, &others, &[]),
            None
        );
        // Valid custom name passes.
        assert_eq!(
            custom_name_refusal("Reggie's Portra", "g1", &existing, &others, &[]),
            None
        );
        // Invalid filename characters are refused by `look::name_refusal`.
        assert!(custom_name_refusal("bad/name", "g1", &existing, &others, &[]).is_some());
        // Case-insensitive collision with an existing look in `fitted/`.
        assert!(custom_name_refusal("existing look", "g1", &existing, &others, &[]).is_some());
        // Duplicate custom name with another group in the same run.
        assert!(custom_name_refusal("taken twice", "g1", &existing, &others, &[]).is_some());

        // `can_name` and `apply_custom_names`: only new recipe groups take a custom name.
        let base = group("Fujifilm X-H2", &["a", "b"], 30, 30);
        let mut new_recipe = group("Fujifilm X-H2", &["a", "b"], 30, 30);
        new_recipe.style = "Astia, Color +2".into();
        new_recipe.recipe = true;
        let mut existing_recipe = group("Fujifilm X-H2", &["a", "b"], 30, 30);
        existing_recipe.style = "Astia, Color +3".into();
        existing_recipe.recipe = true;
        existing.insert(
            format!("fitted/{}", existing_recipe.name()),
            fit::Existing::Fitted {
                on: "Fujifilm X-H2".into(),
                frames: Some(30),
                made_for: greycard_edit::look::MadeFor::Curve(
                    greycard_edit::DisplayCurve::Channels,
                ),
                fit: 4,
                group: Some(("Fujifilm X-H2".into(), "Astia, Color +3".into())),
            },
        );
        assert!(!sheet.can_name(&base, &existing));
        assert!(sheet.can_name(&new_recipe, &existing));
        assert!(!sheet.can_name(&existing_recipe, &existing));

        sheet
            .custom_names
            .insert(new_recipe.name(), "  Reggie's Portra  ".into());
        let mut groups = vec![base, new_recipe, existing_recipe];
        let any_error = sheet.apply_custom_names(&mut groups, &[true, true, true], &existing);
        assert!(!any_error);
        assert_eq!(groups[0].look, None);
        assert_eq!(groups[1].look.as_deref(), Some("fitted/Reggie's Portra"));
        assert_eq!(groups[2].look, None);

        // Invalid custom name on a checked recipe blocks Fit (`any_error == true`).
        groups[1].look = None;
        sheet
            .custom_names
            .insert(groups[1].name(), "existing look".into());
        let any_error = sheet.apply_custom_names(&mut groups, &[true, true, true], &existing);
        assert!(any_error);
        assert_eq!(groups[1].look, None);
    }

    /// A new recipe group of `camera`, a style of its own: one the
    /// sheet lets the user name.
    fn recipe(camera: &str, style: &str) -> Group {
        let mut g = group(camera, &["a", "b"], 30, 30);
        g.style = style.into();
        g.recipe = true;
        g
    }

    /// A sheet over two new recipe groups and a base style of the same
    /// body.
    fn recipes_sheet() -> Sheet {
        Sheet {
            survey: Some(Survey {
                groups: vec![
                    recipe("Canon EOS R6m2", "Canon Faithful, Warm"),
                    recipe("Canon EOS R6m2", "Canon Faithful, Cool"),
                    group("Canon EOS R6m2", &["a", "b"], 30, 30),
                ],
                unread: 0,
                no_style: 0,
            }),
            curve: greycard_edit::DisplayCurve::Channels,
            ..Default::default()
        }
    }

    /// The sheet shown again at each box and letter, and at a run's end,
    /// goes by the listing held: nothing is walked or looked at on the
    /// window's thread, a look added is planned for once a walk has it,
    /// and before the folder is listed at all nothing is said of the
    /// groups.
    #[test]
    fn the_sheet_plans_by_the_listing_held() {
        use crate::testing::{LooksHere, state_for, window};
        let here = LooksHere::new("match-held");
        let app = window(1);
        let (state, _worker) = state_for(&app, crate::testing::folder(1));
        let touches = greycard_edit_io::disk::touches_here();
        let stall = greycard_edit_io::looks::stall::walks_of(&here.dir());
        let asked = std::time::Instant::now();
        {
            let mut st = state.borrow_mut();
            st.camera_match = recipes_sheet();
            app.set_match_open(true);
            looks_wanted(&mut st, &app);
            listed(&mut st, &app);
        }
        assert_eq!(app.get_match_groups().row_count(), 0);
        assert_eq!(app.get_match_list_note(), "");
        assert!(!app.get_match_can_fit());
        drop(stall);
        here.come(&state, &app, asked);
        assert_eq!(app.get_match_groups().row_count(), 3);
        assert!(app.get_match_can_fit());

        app.invoke_match_group_name_toggle(0);
        app.invoke_match_group_name_edited(0, "Mine".into());
        let error = || app.get_match_groups().row_data(0).unwrap().name_error;
        assert_eq!(error(), "");
        here.put("fitted/Mine");
        app.invoke_match_group_name_edited(0, "mine".into());
        assert_eq!(error(), "", "not known yet");
        let asked = std::time::Instant::now();
        // A run's end asks for the walk.
        {
            let mut st = state.borrow_mut();
            st.camera_match.cancel = Some(Arc::new(AtomicBool::new(false)));
            let generation = st.camera_match.generation;
            let end = "Stopped. 0 written.".to_string();
            let complete = false;
            heard(
                &mut st,
                &app,
                generation,
                Message::Finished { end, complete },
            );
        }
        here.come(&state, &app, asked);
        assert_eq!(error(), "There is a look called \"mine\" already.");
        assert!(!app.get_match_can_fit());
        assert_eq!(greycard_edit_io::disk::touches_here(), touches);
        // And the run asks the folder itself before it writes under a
        // name typed.
        let named = ["Other".to_string(), "MINE".to_string()];
        assert_eq!(
            name_taken(&named, &here.dir()).as_deref(),
            Some("There is a look called \"MINE\" already.")
        );
        assert_eq!(name_taken(&named[..1], &here.dir()), None);
    }

    /// A recipe group's pencil, keyed by the group's name, and the
    /// field it opens: one at a time.
    const NAME_BUTTON: &str = "MatchSheet::name-button";
    const NAME_FIELD: &str = "MatchSheet::name-field";

    /// The pencil is a stop for Tab after the group's box; Return on
    /// it opens the name's field with the keys in it, and so does
    /// Space.
    #[test]
    fn the_pencil_is_a_tab_stop_and_its_keys_open_the_field() {
        use crate::testing::{
            all_by_id, click_key, count_keyed, press, state_for, type_text, window,
        };
        let app = window(3);
        let (state, _worker) = state_for(&app, crate::testing::folder(3));
        state.borrow_mut().camera_match = recipes_sheet();
        app.set_match_open(true);
        show(&state.borrow(), &app);
        let key = state.borrow().camera_match.groups().unwrap()[0].name();
        let label = app.get_match_groups().row_data(0).unwrap().name.to_string();
        assert_eq!(count_keyed(&app, NAME_BUTTON, &label), 1);
        assert_eq!(all_by_id(&app, NAME_FIELD).len(), 0);
        // The box takes the keys at a click; Tab goes on to the pencil.
        click_key(&app, GROUP_CHECK, &label);
        press(&app, slint::platform::Key::Tab);
        press(&app, slint::platform::Key::Return);
        assert_eq!(
            state.borrow().camera_match.editing_name.as_deref(),
            Some(key.as_str())
        );
        assert_eq!(all_by_id(&app, NAME_FIELD).len(), 1);
        // The keys are the field's.
        type_text(&app, "Velvia");
        assert_eq!(
            state
                .borrow()
                .camera_match
                .custom_names
                .get(&key)
                .map(String::as_str),
            Some("Velvia")
        );
        // Return keeps it and closes the field; Tab back from the next
        // stop finds the pencil again, and Space opens the field.
        press(&app, slint::platform::Key::Return);
        assert_eq!(state.borrow().camera_match.editing_name, None);
        assert_eq!(all_by_id(&app, NAME_FIELD).len(), 0);
        // The row now goes by the name typed.
        click_key(&app, GROUP_CHECK, "Velvia");
        press(&app, slint::platform::Key::Tab);
        press(&app, " ");
        assert_eq!(
            state.borrow().camera_match.editing_name.as_deref(),
            Some(key.as_str())
        );
    }

    /// Esc in the name's field puts back what it held when opened,
    /// none or a name, and closes it; Return keeps what was typed.
    #[test]
    fn esc_in_the_name_field_puts_back_the_name_it_opened_with() {
        use crate::testing::{all_by_id, click_key, press, state_for, type_text, window};
        let app = window(3);
        let (state, _worker) = state_for(&app, crate::testing::folder(3));
        state.borrow_mut().camera_match = recipes_sheet();
        app.set_match_open(true);
        show(&state.borrow(), &app);
        let key = state.borrow().camera_match.groups().unwrap()[0].name();
        let named = |st: &Rc<Shared>| st.borrow().camera_match.custom_names.get(&key).cloned();
        // The field opened by a click on the pencil, keyed by the name
        // the row goes by.
        let open = || {
            let label = app.get_match_groups().row_data(0).unwrap().name;
            click_key(&app, NAME_BUTTON, &label);
            assert_eq!(all_by_id(&app, NAME_FIELD).len(), 1);
        };
        // Opened empty, typed in, Esc: empty again, and closed.
        open();
        type_text(&app, "Velvia");
        assert_eq!(named(&state).as_deref(), Some("Velvia"));
        press(&app, slint::platform::Key::Escape);
        assert_eq!(named(&state), None);
        assert_eq!(state.borrow().camera_match.editing_name, None);
        assert!(!app.get_match_groups().row_data(0).unwrap().editing_name);
        // Typed and kept with Return, then opened again and changed:
        // Esc puts back the kept name.
        open();
        type_text(&app, "Velvia");
        press(&app, slint::platform::Key::Return);
        assert_eq!(named(&state).as_deref(), Some("Velvia"));
        // Opened on a name, the name is chosen: typing replaces it.
        open();
        type_text(&app, "Provia");
        assert_eq!(named(&state).as_deref(), Some("Provia"));
        press(&app, slint::platform::Key::Escape);
        assert_eq!(named(&state).as_deref(), Some("Velvia"));
        assert_eq!(state.borrow().camera_match.editing_name, None);
        // Esc for a group whose field is not open does nothing.
        assert!(!state.borrow_mut().camera_match.cancel_editing_name(1));
        assert_eq!(named(&state).as_deref(), Some("Velvia"));
    }

    /// A name typed for one group that is where another group of the
    /// run writes under its own name, in any letter case, is refused
    /// with the words of a name typed twice, and Fit is off while the
    /// group is checked; whichever was typed first, the typed one is
    /// refused, never the other's own name.
    #[test]
    fn a_typed_name_is_refused_on_another_groups_own_name() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        state.borrow_mut().camera_match = recipes_sheet();
        let groups = state.borrow().camera_match.groups().unwrap();
        let (warm, cool, base) = (groups[0].name(), groups[1].name(), groups[2].name());
        show(&state.borrow(), &app);
        assert!(app.get_match_can_fit());
        let row = |i: usize| app.get_match_groups().row_data(i).unwrap();
        let taken = |name: &str| format!("Another group is already named \"{name}\".");
        // The cool recipe typed as the warm one's own name.
        let typed = file_part_of(&warm).to_uppercase();
        state
            .borrow_mut()
            .camera_match
            .set_custom_name(1, typed.clone());
        show(&state.borrow(), &app);
        assert_eq!(row(1).name_error, taken(&typed));
        assert_eq!(row(0).name_error, "");
        assert!(!app.get_match_can_fit());
        // Unchecked, it writes nothing, and Fit is back.
        state.borrow_mut().camera_match.toggle(1);
        show(&state.borrow(), &app);
        assert!(app.get_match_can_fit());
        state.borrow_mut().camera_match.toggle(1);
        // A base style's own name is as taken.
        let typed = file_part_of(&base).to_lowercase();
        state
            .borrow_mut()
            .camera_match
            .set_custom_name(1, typed.clone());
        show(&state.borrow(), &app);
        assert_eq!(row(1).name_error, taken(&typed));
        assert!(!app.get_match_can_fit());
        // The other order: the cool one typed first as the warm one's
        // own name while the warm one has a typed name of its own, then
        // the warm one's name emptied. The typed name is still the one
        // refused, and was from the start.
        let mut sheet = recipes_sheet();
        sheet.set_custom_name(0, "Golden".into());
        sheet.set_custom_name(1, file_part_of(&warm));
        let existing = std::collections::HashMap::new();
        assert!(
            sheet
                .name_error(&cool, &file_part_of(&warm), &existing)
                .is_some()
        );
        sheet.set_custom_name(0, String::new());
        assert!(
            sheet
                .name_error(&cool, &file_part_of(&warm), &existing)
                .is_some()
        );
        assert_eq!(sheet.name_error(&warm, "", &existing), None);
        // And the run is never given the two: Fit is off.
        state.borrow_mut().camera_match = sheet;
        show(&state.borrow(), &app);
        assert!(!app.get_match_can_fit());
        // A name of its own, clear of the others, is fine.
        state
            .borrow_mut()
            .camera_match
            .set_custom_name(1, "Blue Hour".into());
        show(&state.borrow(), &app);
        assert_eq!(row(1).name_error, "");
        assert!(app.get_match_can_fit());
    }

    /// The look's name without its folder.
    fn file_part_of(name: &str) -> String {
        greycard_edit::look::file_part(name).to_string()
    }

    #[test]
    fn a_group_line_says_what_the_fit_will_do() {
        let g = group("Canon EOS R6m2", &["a", "b"], 60, 30);
        let line = group_line(&g, &Plan::Fit { replaces: None });
        assert!(
            line.starts_with("Canon EOS R6m2 Faithful: 60 frames, 30 with"),
            "{line}"
        );
        assert!(line.contains("fits on 30"), "{line}");
        assert!(
            line.contains("30 with an adaptive setting on are left out"),
            "{line}"
        );
        assert!(!line.contains("narrow"), "{line}");
        let one = group("Canon EOS R6m2", &["a"], MIN_FRAMES + 2, MIN_FRAMES + 2);
        // A folder's run fits it and says so; the library's refuses it.
        let line = group_line(&one, &Plan::Fit { replaces: None });
        assert!(
            line.contains("; all from one folder, so the fit will be narrow"),
            "{line}"
        );
        let narrow = Plan::Skip(fit::ONE_FOLDER.to_string());
        assert!(
            group_line(&one, &narrow)
                .ends_with(" — skipped: all from one folder, so the fit would be narrow")
        );
        let warned = Plan::Fit {
            replaces: Some("replaces a table fitted on this body from 60 frames".into()),
        };
        assert!(group_line(&one, &warned).ends_with("from 60 frames"));
        let skipped = Plan::Skip("the table there was fitted on this body itself".into());
        assert!(group_line(&one, &skipped).contains("skipped: the table there"));
        let few = group("Canon EOS R5m2", &["a"], 5, 5);
        let line = group_line(
            &few,
            &Plan::Borrow {
                from: "Canon EOS R6m2".into(),
                donor: 0,
                replaces: None,
            },
        );
        assert!(
            line.contains("borrows the look fitted on Canon EOS R6m2"),
            "{line}"
        );
        assert!(!line.contains("narrow"), "{line}");
    }

    fn indexed(db: &Path, folder: &Path) -> Option<Survey> {
        from_index(db, folder, &|_, _| {}, &AtomicBool::new(false))
    }

    /// A folder the index holds whole is surveyed from it; a raw
    /// dropped in since the last pass sends the survey to the files.
    /// The raws here are not raws at all, which the index keeps as
    /// rows with no tags: enough to count them.
    #[test]
    fn a_folder_with_a_raw_the_index_has_not_seen_is_read_from_the_files() {
        assert!(indexed_whole(&[Some(1), Some(2)]));
        assert!(!indexed_whole(&[Some(1), None]));
        let dir = std::env::temp_dir().join(format!(
            "greycard-match-index-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        std::fs::write(shoot.join("a.CR3"), b"not a raw").unwrap();
        let db = dir.join("library.sqlite");
        let mut lib = greycard_library::Library::open(&db).unwrap();
        lib.index_folder(&shoot, &mut |_| {}).unwrap();
        let found = indexed(&db, &shoot).expect("the folder is indexed whole");
        assert!(found.groups.is_empty());
        assert_eq!(found.no_style, 1);
        std::fs::write(shoot.join("b.CR3"), b"not a raw either").unwrap();
        assert_eq!(indexed(&db, &shoot), None);
        drop(lib);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A JPEG beside a RAF leaves the folder to the index, which holds
    /// its raws; a RAF it has not seen does not.
    #[test]
    fn a_folder_with_a_jpeg_beside_its_raw_keeps_the_index() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-match-ext-index-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        std::fs::write(shoot.join("DSCH0001.RAF"), b"not a raw").unwrap();
        std::fs::write(shoot.join("OTHER.jpg"), b"unpaired").unwrap();
        let db = dir.join("library.sqlite");
        let mut lib = greycard_library::Library::open(&db).unwrap();
        lib.index_folder(&shoot, &mut |_| {}).unwrap();
        std::fs::write(shoot.join("DSCH0001(1).jpg"), b"paired").unwrap();
        let found = indexed(&db, &shoot).expect("the folder is indexed whole");
        assert_eq!((found.groups.len(), found.no_style), (0, 1));
        std::fs::write(shoot.join("DSCH0002.RAF"), b"not a raw either").unwrap();
        assert_eq!(indexed(&db, &shoot), None);
        drop(lib);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder holding a merge of ours counts it the same whether it
    /// is surveyed from the index or from the files: with the raws of
    /// no style, beside the camera's frame it was made from.
    #[test]
    fn a_merge_is_counted_alike_from_the_index_and_the_files() {
        use greycard_core::merge::testing::{write_dng, write_merged};
        let dir = std::env::temp_dir().join(format!(
            "greycard-match-merge-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let frame = shoot.join("IMG_0.dng");
        write_dng(&frame, vec![1000; 64 * 48], 64, 48, (1, 100), "Bracket");
        let merged = shoot.join("IMG_0-HDR.dng");
        write_merged(&frame, &merged);
        let db = dir.join("library.sqlite");
        let mut lib = greycard_library::Library::open(&db).unwrap();
        lib.index_folder(&shoot, &mut |_| {}).unwrap();
        let indexed = indexed(&db, &shoot).expect("the folder is indexed whole");
        let read = fit::survey_files(&[frame, merged], &|_, _| {}, &AtomicBool::new(false));
        assert_eq!((indexed.groups.len(), indexed.no_style), (0, 2));
        assert_eq!((read.groups.len(), read.no_style), (0, 2));
        drop(lib);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Opened for a refit, the sheet runs over the look's group and
    /// says so and under which curve; a look nothing here makes leaves
    /// the sheet with nothing to run, Fit off, and the line says why.
    #[test]
    fn a_refit_sheet_runs_over_the_looks_group_under_the_pictures_curve() {
        let sheet = |refit: Option<&str>| Sheet {
            survey: Some(Survey {
                groups: vec![
                    group("Canon EOS R6m2", &["a", "b"], 30, 30),
                    group("Canon EOS R5m2", &["a"], 30, 30),
                ],
                unread: 0,
                no_style: 0,
            }),
            curve: greycard_edit::DisplayCurve::Agx,
            refit: refit.map(|name| (name.to_string(), Vec::new())),
            ..Default::default()
        };
        let names = |s: &Sheet| {
            s.groups()
                .unwrap()
                .iter()
                .map(Group::name)
                .collect::<Vec<_>>()
        };
        let all = sheet(None);
        assert_eq!(names(&all).len(), 2);
        assert!(
            all.curve_note().starts_with("Fits under AgX"),
            "{}",
            all.curve_note()
        );
        let one = sheet(Some("Canon EOS R5m2 Faithful"));
        assert_eq!(names(&one), ["Canon EOS R5m2 Faithful"]);
        assert!(
            one.curve_note()
                .ends_with("Refitting Canon EOS R5m2 Faithful."),
            "{}",
            one.curve_note()
        );
        let gone = sheet(Some("Slide Warm"));
        assert!(names(&gone).is_empty());
        assert!(
            gone.curve_note()
                .contains("Nothing here to refit Slide Warm"),
            "{}",
            gone.curve_note()
        );
    }

    fn two_bodies_two_styles() -> Sheet {
        let mut other = group("Canon EOS R5m2", &["a"], 30, 30);
        other.style = "Canon Standard".into();
        Sheet {
            survey: Some(Survey {
                groups: vec![
                    group("Canon EOS R6m2", &["a", "b"], 30, 30),
                    other,
                    group("Canon EOS R5m2", &["a"], 5, 5),
                ],
                unread: 0,
                no_style: 0,
            }),
            curve: greycard_edit::DisplayCurve::Channels,
            ..Default::default()
        }
    }

    /// Every group is checked at first; a press flips one, and what is
    /// unchecked is what the next sheet on the scope starts without.
    #[test]
    fn every_group_is_checked_at_first_and_the_choice_is_what_is_kept() {
        let mut sheet = two_bodies_two_styles();
        let groups = sheet.groups().unwrap();
        assert_eq!(sheet.chosen(&groups), [true, true, true]);
        let kept = sheet.toggle(1).unwrap();
        assert_eq!(kept, ["Canon EOS R5m2 Standard"]);
        assert_eq!(sheet.chosen(&groups), [true, false, true]);
        // The scope's next sheet: the same choice read back, and a group
        // never seen before is checked.
        let mut list = Vec::new();
        crate::settings::remember_unchecked(&mut list, "library", kept);
        let mut next = two_bodies_two_styles();
        next.unchecked = crate::settings::unchecked_for(&list, "library")
            .into_iter()
            .collect();
        let mut more = group("Sony ILCE-7M4", &["a"], 30, 30);
        more.style = "Sony Standard".into();
        let mut all = next.groups().unwrap();
        all.push(more);
        assert_eq!(next.chosen(&all), [true, false, true, true]);
        // Pressed again it is checked, and nothing is kept for the scope.
        assert!(sheet.toggle(1).unwrap().is_empty());
        // A press past the list, or while a run is under way, is nothing.
        assert!(sheet.toggle(9).is_none());
        sheet.cancel = Some(Arc::new(AtomicBool::new(false)));
        assert!(sheet.toggle(0).is_none());
    }

    /// Tick, save, reopen: a box unchecked on a scope is unchecked when
    /// the sheet is opened on it again, and a group not seen before is
    /// checked. The settings file is a scratch one.
    #[test]
    fn a_tick_is_saved_and_the_next_sheet_on_the_scope_has_it() {
        use crate::testing::{by_key, click, state_for, window};
        let dir = std::env::temp_dir().join(format!(
            "greycard-match-keep-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::settings::use_file(Some(dir.join("settings.json")));
        let app = window(3);
        let (state, _worker) = state_for(&app, crate::testing::folder(3));
        let mut sheet = two_bodies_two_styles();
        sheet.scope_key = "/shoot/a".into();
        state.borrow_mut().camera_match = sheet;
        app.set_match_open(true);
        show(&state.borrow(), &app);
        let (at, size) = by_key(&app, GROUP_CHECK, "Canon EOS R5m2 Standard");
        click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        let kept = crate::settings::Settings::load().match_unchecked;
        assert_eq!(
            crate::settings::unchecked_for(&kept, "/shoot/a"),
            ["Canon EOS R5m2 Standard"]
        );
        // Reopened: the scope's choice is read back, another scope's is
        // not touched, and a group the file never saw is checked.
        assert_eq!(remembered("/shoot/a"), ["Canon EOS R5m2 Standard"]);
        assert!(remembered("/shoot/b").is_empty());
        let mut next = two_bodies_two_styles();
        next.unchecked = remembered("/shoot/a").into_iter().collect();
        let groups = next.groups().unwrap();
        assert_eq!(next.chosen(&groups), [true, false, true]);
        crate::settings::use_file(None);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_button_counts_the_groups_checked_and_says_why_it_is_off() {
        assert_eq!(fit_label(3, 3, true, 0).0, "Fit 3 groups");
        assert_eq!(fit_label(3, 3, true, 0).1, "");
        let (label, note) = fit_label(2, 2, true, 1);
        assert_eq!(label, "Fit 2 groups");
        assert!(note.starts_with("Also reads 1 unchecked group"), "{note}");
        assert_eq!(fit_label(1, 1, true, 0).0, "Fit 1 group");
        // Checked groups the run skips are not counted.
        assert_eq!(fit_label(3, 1, true, 0).0, "Fit 1 group");
        let (label, note) = fit_label(0, 0, true, 0);
        assert_eq!(label, "Fit");
        assert!(note.contains("No group is checked"), "{note}");
        assert_eq!(
            fit_label(0, 0, false, 0),
            ("Fit".to_string(), String::new())
        );
        // Checked, none to fit: off, and not "none checked".
        assert_eq!(fit_label(2, 0, true, 0), ("Fit".to_string(), String::new()));
    }

    /// A checked group under the frames a fit needs, with no body of
    /// its style to borrow from, is skipped by the run, so the button
    /// does not count it; with only such groups checked it is off.
    #[test]
    fn the_button_counts_only_the_groups_the_run_fits() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let small = |camera: &str, style: &str| {
            let mut g = group(camera, &["a", "b"], MIN_FRAMES - 1, MIN_FRAMES - 1);
            g.style = style.into();
            g
        };
        let sheet = |groups: Vec<Group>| Sheet {
            survey: Some(Survey {
                groups,
                unread: 0,
                no_style: 0,
            }),
            curve: greycard_edit::DisplayCurve::Channels,
            ..Default::default()
        };
        // One that fits, two too small with nobody of their style to
        // borrow from.
        state.borrow_mut().camera_match = sheet(vec![
            group("Canon EOS R6m2", &["a", "b"], 30, 30),
            small("Canon EOS R5m2", "Canon Standard"),
            small("Canon EOS R8", "Canon Neutral"),
        ]);
        show(&state.borrow(), &app);
        assert!(app.get_match_groups().iter().all(|g| g.checked));
        assert_eq!(app.get_match_fit_label(), "Fit 1 group");
        assert!(app.get_match_can_fit());
        // Only the small ones: nothing to fit, so off as at none.
        state.borrow_mut().camera_match = sheet(vec![
            small("Canon EOS R5m2", "Canon Standard"),
            small("Canon EOS R8", "Canon Neutral"),
        ]);
        show(&state.borrow(), &app);
        assert!(app.get_match_groups().iter().all(|g| g.checked));
        assert_eq!(app.get_match_fit_label(), "Fit");
        assert!(!app.get_match_can_fit());
        assert_eq!(app.get_match_fit_note(), "");
        let rows: Vec<_> = app.get_match_groups().iter().collect();
        assert!(rows[0].text.contains("skipped"), "{}", rows[0].text);
    }

    #[test]
    fn a_group_that_borrows_from_one_not_fitted_says_so() {
        let borrow = Plan::Borrow {
            from: "Canon EOS R6m2".into(),
            donor: 0,
            replaces: None,
        };
        assert!(donor_note(&borrow, &[false, true]).contains("read only"));
        assert_eq!(donor_note(&borrow, &[true, true]), "");
        let few = group("Canon EOS R5m2", &["a"], 5, 5);
        let line = group_line(&few, &Plan::Skip(fit::NOT_CHOSEN.into()));
        assert!(line.ends_with("not chosen"), "{line}");
        let donor = group_line(&few, &Plan::Donor);
        assert!(donor.contains("read only"), "{donor}");
    }

    /// The window: a box a group, found by its label and clicked inside
    /// its bounds; the Fit button counts the checked ones and goes off
    /// at none, with the reason under it.
    #[test]
    fn the_sheet_has_a_box_a_group_and_the_button_counts_them() {
        use crate::testing::{by_key, click, state_for, window};
        let app = window(3);
        let (state, _worker) = state_for(&app, crate::testing::folder(3));
        // The donor, and a body of the same style with too few frames
        // to fit on its own, which borrows from it.
        let mut sheet = two_bodies_two_styles();
        sheet.survey.as_mut().unwrap().groups = vec![
            group("Canon EOS R6m2", &["a", "b"], 30, 30),
            group("Canon EOS R5m2", &["a"], 5, 5),
        ];
        state.borrow_mut().camera_match = sheet;
        app.set_match_open(true);
        show(&state.borrow(), &app);
        assert_eq!(app.get_match_groups().row_count(), 2);
        assert!(app.get_match_groups().iter().all(|g| g.checked));
        assert_eq!(app.get_match_fit_label(), "Fit 2 groups");
        assert!(app.get_match_can_fit());
        // A group's box, by the group's name.
        let press = |name: &str| {
            let (at, size) = by_key(&app, GROUP_CHECK, name);
            click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        };
        // Unchecking the donor: the button counts one, its borrower says
        // the donor is not being fitted, and the donor's line says its
        // frames are read for the borrow and nothing of it is written.
        press("Canon EOS R6m2 Faithful");
        assert_eq!(app.get_match_fit_label(), "Fit 1 group");
        assert!(
            app.get_match_fit_note()
                .starts_with("Also reads 1 unchecked group"),
            "{}",
            app.get_match_fit_note()
        );
        let rows: Vec<_> = app.get_match_groups().iter().collect();
        assert!(!rows[0].checked && rows[1].checked);
        assert!(
            rows[1].text.contains("source is unchecked"),
            "{}",
            rows[1].text
        );
        assert!(
            rows[0].text.contains("read only, for a borrow"),
            "{}",
            rows[0].text
        );
        // Unchecking the borrower too: nothing to fit, the button off with
        // its reason, and the donor is simply skipped.
        press("Canon EOS R5m2 Faithful");
        assert_eq!(app.get_match_fit_label(), "Fit");
        assert!(!app.get_match_can_fit());
        assert!(app.get_match_fit_note().contains("No group is checked"));
        let rows: Vec<_> = app.get_match_groups().iter().collect();
        assert!(rows[0].text.ends_with("not chosen"), "{}", rows[0].text);
        // Fit does nothing at zero.
        app.invoke_match_fit();
        assert!(state.borrow().camera_match.cancel.is_none());
        // Checked again, one press back.
        press("Canon EOS R6m2 Faithful");
        assert_eq!(app.get_match_fit_label(), "Fit 1 group");
        assert!(app.get_match_can_fit());
    }

    /// The sheet while its survey reads, when it fails and once it is
    /// in with nothing: the list says it is reading and the line under
    /// it counts; the error takes the list's place; and only a survey
    /// that has finished says it found no camera.
    #[test]
    fn the_list_says_reading_failed_or_none_found() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut st = state.borrow_mut();
        app.set_match_open(true);

        st.camera_match = Sheet::default();
        show(&st, &app);
        assert_eq!(app.get_match_list_note(), reading());
        assert_eq!(app.get_match_summary(), "");
        st.camera_match.reading = Some((120, 800));
        show(&st, &app);
        assert_eq!(app.get_match_list_note(), reading());
        assert_eq!(
            app.get_match_summary(),
            "Reading picture styles: 120 of 800"
        );
        assert_eq!(app.get_match_groups().row_count(), 0);
        assert!(!app.get_match_can_fit());

        st.camera_match.reading = None;
        st.camera_match.failed = Some("/nas/shoot: Permission denied".into());
        show(&st, &app);
        assert_eq!(app.get_match_list_note(), "/nas/shoot: Permission denied");
        assert_eq!(app.get_match_summary(), "");

        st.camera_match.failed = None;
        st.camera_match.survey = Some(Survey {
            groups: Vec::new(),
            unread: 0,
            no_style: 3,
        });
        show(&st, &app);
        assert_eq!(app.get_match_list_note(), no_group());
        assert!(
            app.get_match_summary()
                .starts_with("3 raws have no fixed picture style"),
            "{}",
            app.get_match_summary()
        );
        assert!(!app.get_match_can_fit());
    }

    #[test]
    fn the_summary_names_what_was_not_grouped() {
        let s = Survey {
            groups: Vec::new(),
            unread: 1,
            no_style: 3,
        };
        let text = summary(&s);
        assert!(text.contains("1 raw here has no picture style"), "{text}");
        assert!(
            text.contains("3 raws have no fixed picture style"),
            "{text}"
        );
        assert!(summary(&Survey::default()).is_empty());
    }

    /// Twenty groups of a line each, as a library of several bodies
    /// lists them.
    fn twenty_groups() -> ModelRc<MatchGroup> {
        let groups: Vec<MatchGroup> = (0..20)
            .map(|i| MatchGroup {
                name: format!("Body {i} Standard").into(),
                text: format!("Body {i} Standard: 40 frames").into(),
                checked: true,
                can_name: false,
                custom_name: "".into(),
                name_error: "".into(),
                editing_name: false,
            })
            .collect();
        ModelRc::new(VecModel::from(groups))
    }

    /// The top and foot, in the window, of the sheet's element `id`;
    /// none while it is scrolled out of sight.
    fn span(app: &App, id: &str) -> Option<(f32, f32)> {
        crate::testing::settle(app);
        i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
            .next()
            .map(|e| crate::testing::bounds_of(&e))
            .map(|(at, size)| (at.y, at.y + size.height))
    }

    /// The list's box and the sheet's buttons.
    fn list_and_buttons(app: &App) -> ((f32, f32), (f32, f32)) {
        (
            span(app, "MatchSheet::groups-scroll").expect("the list"),
            span(app, "MatchSheet::button-row").expect("the buttons"),
        )
    }

    /// The list takes the height the window has to spare: in a tall
    /// window twenty groups are all in it with nothing to scroll, and
    /// in a shorter one it is shorter, with the buttons in the window
    /// both times.
    #[test]
    fn the_group_list_grows_with_the_window() {
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_match_groups(twenty_groups());
        app.set_match_open(true);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 1400.0));
        let (tall, buttons) = list_and_buttons(&app);
        let last = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Text")
            .find(|e| {
                e.accessible_label()
                    .is_some_and(|l| l.starts_with("Body 19 Standard: 40"))
            })
            .map(|e| crate::testing::bounds_of(&e))
            .expect("the last group, in sight");
        assert!(
            last.0.y >= tall.0 && last.0.y + last.1.height <= tall.1 + 0.5,
            "the last group at {last:?}, the list {tall:?}"
        );
        assert!(buttons.1 <= 1400.0, "the buttons {buttons:?}");
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 700.0));
        let (short, buttons) = list_and_buttons(&app);
        let (tall, short) = (tall.1 - tall.0, short.1 - short.0);
        assert!(
            short > 200.5 && short < tall,
            "the list {short} high in a window of 700, {tall} in one of 1400"
        );
        assert!(buttons.1 <= 700.0, "the buttons {buttons:?}");
    }

    /// **Close** and **Fit** stay in the window under the sheet's body,
    /// and the body's last line can be reached: in a small window, in
    /// the smallest the app allows, and in a tall one, with notes above
    /// the list that wrap, and both before a run and with a result line
    /// a group under the list.
    #[test]
    fn the_buttons_stay_in_view_and_the_last_line_in_reach() {
        use i_slint_backend_testing::ElementHandle;
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_match_groups(twenty_groups());
        let long = "a note that runs on past the sheet's width and wraps to a second \
                    line and a third, as the library's reason and the curve's do when \
                    they have a path or a look's name in them, which can be long";
        app.set_match_scope_note(long.into());
        app.set_match_curve_note(long.into());
        app.set_match_summary("The last line before a run".into());
        app.set_match_open(true);
        let least = app.get_least_height();
        let results: Vec<slint::SharedString> = (0..20)
            .map(|i| format!("Result {i}: fitted").into())
            .collect();
        // The words are data, given where the wheel is called, as the
        // scan of the tests' lookups asks.
        let before: &dyn Fn(&App) = &|app| {
            crate::testing::wheel_brings_in(app, "The last line before a run", "MatchSheet::body")
        };
        let after: &dyn Fn(&App) =
            &|app| crate::testing::wheel_brings_in(app, "Result 19: fitted", "MatchSheet::body");
        for (results, last, wheel) in [
            (Vec::new(), "The last line before a run", before),
            (results, "Result 19: fitted", after),
        ] {
            app.set_match_results(ModelRc::new(VecModel::from(results)));
            for high in [1400.0, 700.0, 400.0, least] {
                app.window().set_size(slint::LogicalSize::new(900.0, high));
                let buttons = span(&app, "MatchSheet::button-row").expect("the buttons");
                assert!(
                    buttons.0 >= 0.0 && buttons.1 <= high,
                    "in a window {high} high, the buttons {buttons:?}"
                );
                let body = span(&app, "MatchSheet::body").expect("the sheet's body");
                assert!(body.1 <= buttons.0 + 0.5, "the body {body:?}, {buttons:?}");
                let whole = ElementHandle::find_by_element_type_name(&app, "Text")
                    .find(|e| e.accessible_label().is_some_and(|l| l.starts_with(last)))
                    .map(|e| crate::testing::bounds_of(&e))
                    .is_some_and(|(at, size)| at.y >= body.0 && at.y + size.height <= body.1 + 0.5);
                if !whole {
                    wheel(&app);
                }
            }
        }
    }

    /// A group's line wraps to two or three, and the list scrolls in its
    /// box: the wheel over it reaches the last group whole. In a window
    /// with no height to spare, so the list is at its least.
    #[test]
    fn the_group_list_scrolls_to_its_last_wrapped_group() {
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 500.0));
        let groups: Vec<MatchGroup> = (0..10)
            .map(|i| MatchGroup {
                name: format!("Body {i} Standard").into(),
                text: format!(
                    "Body {i} Standard: 14 frames, under the 20 a fit needs, so it \
                     borrows the fit of the body's Neutral, the nearest style with \
                     enough frames of its own, and is replaced only when asked"
                )
                .into(),
                checked: true,
                can_name: false,
                custom_name: "".into(),
                name_error: "".into(),
                editing_name: false,
            })
            .collect();
        app.set_match_groups(ModelRc::new(VecModel::from(groups)));
        app.set_match_open(true);
        crate::testing::wheel_brings_in(&app, "Body 9 Standard: 14", "MatchSheet::groups-scroll");
    }

    /// The sheet's lines on real raws: every raw in `GREYCARD_SAMPLES`
    /// surveyed, each group's plan line as the sheet would show it, and
    /// the summary. Prints; the run itself is the engine's test of the
    /// same name. Ignored, since it wants the samples.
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
        let survey = fit::survey_files(&files, &|_, _| {}, &AtomicBool::new(false));
        let plans = fit::plan_chosen(
            &survey.groups,
            &std::collections::HashMap::new(),
            greycard_edit::DisplayCurve::Channels,
            false,
            &vec![true; survey.groups.len()],
            fit::Scope::Library,
        );
        for (g, p) in survey.groups.iter().zip(&plans) {
            eprintln!("plan: {}", group_line(g, p));
        }
        eprintln!("summary: {}", summary(&survey));
    }
}
