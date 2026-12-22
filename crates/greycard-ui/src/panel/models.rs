//! Every model at once: the Settings sheet's Models category, a line a
//! model with its license, its size, and where it stands; Fetch all,
//! which fetches those this machine runs one after another through the
//! fetch the model sheet starts, and skips the rest with why; and the
//! same offered once, unprompted, as a question on the model sheet.
//! Nothing is fetched until it is asked for.
//!
//! What runs here is the engine's to say (`ai::Here`), in the words
//! its own refusals use, probed on a thread of its own: the WebGPU
//! adapter's probe can take a slow driver's time, which the window
//! never waits on. Where the AI features are off for want of the
//! CPU-only runtime, that comes first, and the models after it; where
//! the learned denoiser would be offered an NPU, Intel's provider for
//! it comes first so, and nothing waits on it. A
//! fetch that fails is said on its line and the rest go on. There is
//! no stopping a fetch once it has started, here as on the model
//! sheet: what waits is fetched in turn.
//!
//! Where the models are kept is chosen here too: a folder picked, or
//! the cache's again. Never while anything is coming. When the old
//! folder holds anything of the models', the move is offered; a move
//! copies every file, names the new folder in the settings, and only
//! then removes the old copies (`greycard_ai::moving`). Declined, the
//! store is the new folder and the old one is left as it is.

use std::collections::VecDeque;
use std::path::PathBuf;

use greycard_ai::{Kind, MODELS, Model, Runtime};
#[cfg(not(test))]
use slint::ComponentHandle;
use slint::{ModelRc, VecModel};

use crate::ai::{Here, NeverHere};
use crate::{App, Fetch, ModelLine, State, settings, tr};

/// The fetch of every model, as it stands.
#[derive(Debug, Default)]
pub(crate) struct FetchAll {
    /// The models still to fetch, in turn.
    pub(crate) waiting: VecDeque<&'static Model>,
    /// The runtime to fetch before them, the CPU-only runtime or
    /// Intel's provider for the NPU, the one coming, and how far it is,
    /// in percent.
    pub(crate) runtime: Option<&'static Runtime>,
    pub(crate) runtime_coming: Option<&'static Runtime>,
    pub(crate) runtime_pct: u8,
    /// The model coming, and how far it is, in percent.
    pub(crate) coming: Option<(&'static Model, u8)>,
    /// A model the model sheet's Download is fetching meanwhile, and
    /// how far, so its line says so.
    pub(crate) sheet: Option<(&'static Model, u8)>,
    /// The models whose fetch failed, and Intel's provider for the NPU
    /// where its did, by id, with the error in brief.
    pub(crate) failed: Vec<(&'static str, String)>,
    /// What this machine runs, once its probe is back; a test sets its
    /// own. Whether the probe is out.
    pub(crate) here: Option<Here>,
    pub(crate) probing: bool,
    /// Counts the probes asked for, so an older answer, out when what
    /// runs here was asked again, is dropped.
    pub(crate) probe_generation: u64,
    /// Whether the offer was ever answered (`settings.models_asked`),
    /// and whether it has been made this launch.
    pub(crate) asked: bool,
    pub(crate) asked_now: bool,
    /// The folder just picked for the models, waiting on the answer to
    /// the move's offer: `Some(None)` for the cache's.
    pub(crate) move_offer: Option<Option<PathBuf>>,
    /// A move of the models under way.
    pub(crate) moving: bool,
    /// What a test's fetches would have sent the worker, in turn.
    #[cfg(test)]
    pub(crate) sent: Vec<&'static str>,
}

/// Where a model stands for a fetch of every one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stands {
    Have,
    Fetch,
    /// To fetch once the CPU-only runtime has come.
    AfterRuntime,
    /// It would never run here, and why.
    Skip(NeverHere),
}

/// Every registered model and where it stands: in the store, to be
/// fetched (after the CPU-only runtime, where `runtime_ok` and that is
/// what this machine lacks), or skipped with the engine's reason. One
/// in the store is had whatever this machine runs.
pub(crate) fn plan(
    here: &Here,
    runtime_ok: bool,
    have: impl Fn(&Model) -> bool,
) -> Vec<(&'static Model, Stands)> {
    let after = here.off.is_some() && here.runtime.is_some() && runtime_ok;
    let cpu = here.with_runtime();
    MODELS
        .iter()
        .map(|m| {
            let stands = if have(m) {
                Stands::Have
            } else if after {
                cpu.why_not(m).map_or(Stands::AfterRuntime, Stands::Skip)
            } else {
                here.why_not(m).map_or(Stands::Fetch, Stands::Skip)
            };
            (m, stands)
        })
        .collect()
}

/// The plan for this machine, or None while its probe is out.
fn plan_of(st: &mut State) -> Option<Vec<(&'static Model, Stands)>> {
    let here = st.sheets.models.here.clone()?;
    // A runtime whose fetch failed this session is not offered again.
    let runtime_ok = here
        .runtime
        .is_some_and(|r| !st.sheets.fetch_failed.contains(&r.id));
    let store = st.develop.store.clone();
    Some(plan(&here, runtime_ok, |m| {
        store.as_ref().is_some_and(|s| s.have(m))
    }))
}

/// Ask what this machine runs, on a thread of its own, unless it is
/// known or asked already; the lines say so meanwhile, and the answer
/// shows them again and makes the offer, if a picture is up. Never in
/// a test, which sets its own.
pub(crate) fn probe(st: &mut State, app: &App) {
    let all = &mut st.sheets.models;
    if all.here.is_some() || all.probing {
        return;
    }
    all.probing = true;
    all.probe_generation += 1;
    #[cfg(not(test))]
    {
        let generation = all.probe_generation;
        let weak = app.as_weak();
        let store = st.develop.store.as_ref().map(|s| s.root().to_path_buf());
        let spawned = std::thread::Builder::new()
            .name("models probe".into())
            .spawn(move || {
                let here = Here::now();
                // Whether the learned denoiser lost this card on an
                // earlier run, for this driver and build: its tiers rest
                // (the read logs it, with the record's path).
                if let Some(root) = store {
                    greycard_ai::runtime::read_denoisers_off_card(&root, crate::ai::providers);
                }
                let _ = weak.upgrade_in_event_loop(move |app| probed(&app, here, generation));
            });
        if let Err(e) = spawned {
            tracing::warn!("models: no thread to probe the machine on: {e}");
            st.sheets.models.probing = false;
        }
    }
    #[cfg(test)]
    let _ = app;
}

/// The probe's answer: kept, shown, and the offer made if it waited.
/// One from before what runs here was asked again is dropped.
#[cfg(not(test))]
fn probed(app: &App, here: Here, generation: u64) {
    let Some(state) = crate::STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    let mut st = state.borrow_mut();
    if generation != st.sheets.models.probe_generation {
        return;
    }
    tracing::info!(
        "models: this machine {}, WebGPU {}, card {}",
        here.off
            .as_deref()
            .map_or("runs them".to_string(), |w| format!("is off ({w})")),
        if here.webgpu {
            "on".to_string()
        } else if greycard_ai::runtime::models_on_cpu() {
            format!("off, by {}", greycard_ai::runtime::MODELS_CPU)
        } else {
            "off".to_string()
        },
        here.card
            .as_ref()
            .map_or("unknown".to_string(), |(b, n)| format!(
                "{n}, {:.1} GiB",
                *b as f64 / (1u64 << 30) as f64
            )),
    );
    st.sheets.models.probing = false;
    st.sheets.models.here = Some(here);
    show(&mut st, app);
    // The card is known now: the Fill's choices greyed where it can
    // never hold the remove.
    crate::panel::retouch::show_patches(&st, &st.develop.edit, app);
    // And the record read: the learned tiers rest on a card the
    // denoiser lost.
    crate::panel::deliver::show_learned_unavailable(app);
    if st.current.is_some() {
        offer_once(&mut st, app);
    }
}

/// What this machine runs may have changed: the CPU-only runtime came,
/// or would not load. Asked again.
fn forget_here(st: &mut State, app: &App) {
    st.sheets.models.here = None;
    st.sheets.models.probing = false;
    probe(st, app);
}

/// A model's bytes as a fetch of every model brings them: on a Mac, a
/// denoiser tier's fp16 file for Core ML with it.
fn bytes(model: &Model) -> u64 {
    let core_ml = if cfg!(target_os = "macos") && !greycard_ai::denoise::fp32_refused() {
        greycard_ai::registry::core_ml_file(model).map_or(0, |f| f.bytes)
    } else {
        0
    };
    model.bytes() + core_ml
}

/// A size in MB under a GB, in GB to a tenth from there.
pub(crate) fn size_words(bytes: u64) -> String {
    if bytes < 999_500_000 {
        format!("{} MB", (bytes + 500_000) / 1_000_000)
    } else {
        format!("{:.1} GB", bytes as f64 / 1e9)
    }
}

/// The name a line shows: the registry's, up to its first comma, as
/// the status line names a model.
fn short(name: &'static str) -> &'static str {
    short_of(name)
}

/// [`short`] of a name borrowed.
fn short_of(name: &str) -> &str {
    name.split(',').next().unwrap_or(name)
}

/// The heading over the lines of a kind of model, the registry's
/// [`Kind`]: a kind added there is a heading to add here, or the
/// build fails.
fn section(kind: Kind) -> String {
    match kind {
        Kind::Mask => tr!("Masks"),
        Kind::Remove => tr!("Remove"),
        Kind::Denoise => tr!("Denoise"),
    }
}

/// The registry's models in the order the sheet lists them: each by
/// its place in `MODELS`, a kind together in `Kind`'s order, the
/// registry's order kept within it.
fn listed() -> Vec<(usize, &'static Model)> {
    let mut all: Vec<_> = MODELS.iter().enumerate().collect();
    all.sort_by_key(|(_, m)| m.kind);
    all
}

/// `s` with its first letter a capital.
fn capital(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A fetch's error in brief, for a line of two at the most: past the
/// last colon (the URL and the file go), and cut at 28 characters.
pub(crate) fn brief(message: &str) -> String {
    let tail = message.rsplit(": ").next().unwrap_or(message).trim();
    if tail.chars().count() > 28 {
        let cut: String = tail.chars().take(27).collect();
        format!("{}…", cut.trim_end())
    } else {
        tail.to_string()
    }
}

/// The line's words while the CPU-only runtime comes first.
pub(crate) fn after_runtime() -> String {
    // Models list: a model's state
    tr!("after the runtime")
}

/// A line's words for a model to fetch, or any with no store.
pub(crate) fn not_fetched() -> String {
    // Models list: a model's state
    tr!("not downloaded")
}

/// The lines' words while the machine is probed.
pub(crate) fn checking() -> String {
    // Models list: a model's state
    tr!("checking this machine...")
}

/// What a line says of where its model stands.
fn status(all: &FetchAll, model: &Model, stands: &Stands) -> String {
    for (m, pct) in all.coming.iter().chain(&all.sheet) {
        if m.id == model.id {
            // Models list: a model's state
            return tr!("downloading {pct}%", pct = pct);
        }
    }
    if all.waiting.iter().any(|m| m.id == model.id) {
        // After the CPU-only runtime, which the models wait on; behind
        // Intel's provider for the NPU, which none waits on, queued.
        let runtime = all.runtime.or(all.runtime_coming);
        return if runtime.is_some_and(|r| greycard_ai::registry::runtime(r.id).is_some()) {
            after_runtime()
        } else {
            // Models list: a model's state
            tr!("queued")
        };
    }
    // A failure is said first: a model whose runtime failed under it
    // is skipped now, and the line says what happened.
    if *stands != Stands::Have
        && let Some((_, why)) = all.failed.iter().find(|(id, _)| *id == model.id)
    {
        // Models list: a model's state
        return tr!("failed: {why}", why = why);
    }
    match stands {
        // Models list: a model's state
        Stands::Have => tr!("in the store"),
        // Models list: a model's state
        Stands::Skip(why) => tr!("skipped: {}", why.short()),
        Stands::AfterRuntime => after_runtime(),
        Stands::Fetch => not_fetched(),
    }
}

/// The CPU-only runtime the plan fetches first, if any.
fn runtime_first(here: &Here, plan: &[(&'static Model, Stands)]) -> Option<&'static Runtime> {
    here.runtime
        .filter(|_| plan.iter().any(|(_, s)| *s == Stands::AfterRuntime))
}

/// Intel's provider for the NPU, where the learned denoiser would be
/// offered it here (`Here::npu`), the store lacks a file of it at its
/// size, and its fetch has not failed this session: a fetch of every
/// model takes it first, as it takes the CPU-only runtime where that is
/// what this machine lacks (the two are never both wanted: the NPU is
/// offered only where the models run off the CPU), and the model sheet
/// offers it after a develop the denoiser answered
/// (`assets::offer_npu_once`).
pub(crate) fn npu_provider(st: &State) -> Option<&'static Runtime> {
    let npu = st.sheets.models.here.as_ref()?.npu?;
    let store = st.develop.store.as_ref()?;
    (!st.sheets.fetch_failed.contains(&npu.id) && !store.have_runtime_sized(npu)).then_some(npu)
}

/// Intel's provider for the NPU as a line under Denoise, as `greycard
/// models` lists it: where the denoiser would be offered the NPU here
/// (`Here::npu`), or the store has it. Its size is its download's, as
/// the button counts it, and it stands as a model's line does: coming,
/// queued, in the store, failed this session, or not downloaded.
fn npu_line(st: &State) -> Option<ModelLine> {
    let store = st.develop.store.as_ref()?;
    let all = &st.sheets.models;
    let npu = all
        .here
        .as_ref()
        .and_then(|h| h.npu)
        .or_else(|| greycard_ai::openvino_npu().filter(|p| store.have_runtime_sized(p)))?;
    let had = store.have_runtime_sized(npu);
    let status = if all.runtime_coming.is_some_and(|r| r.id == npu.id) {
        // Models list: a model's state
        tr!("downloading {pct}%", pct = all.runtime_pct)
    } else if all.runtime.is_some_and(|r| r.id == npu.id) {
        // Models list: a model's state
        tr!("queued")
    } else if had {
        // Models list: a model's state
        tr!("in the store")
    } else if let Some((_, why)) = all.failed.iter().find(|(id, _)| *id == npu.id) {
        // Models list: a model's state
        tr!("failed: {why}", why = why)
    } else {
        not_fetched()
    };
    Some(ModelLine {
        section: section(Kind::Denoise).into(),
        name: short(npu.name).into(),
        purpose: capital(npu.purpose).into(),
        license: npu.license.name.into(),
        size: size_words(npu.archive.bytes).into(),
        status: status.into(),
    })
}

/// The bytes still to fetch of what this machine runs, the runtime's
/// download among them where it comes first, and Intel's provider for
/// the NPU's where it is taken (`npu`).
fn left(here: &Here, plan: &[(&'static Model, Stands)], npu: Option<&'static Runtime>) -> u64 {
    let models: u64 = plan
        .iter()
        .filter(|(_, s)| matches!(s, Stands::Fetch | Stands::AfterRuntime))
        .map(|(m, _)| bytes(m))
        .sum();
    models
        + runtime_first(here, plan).map_or(0, |r| r.archive.bytes)
        + npu.map_or(0, |r| r.archive.bytes)
}

/// The note under the Fetch all button.
pub(crate) fn note() -> String {
    tr!("Each under its own license, kept beside it in the store.")
}

/// The note with no store to fetch into.
pub(crate) fn no_store() -> String {
    tr!("No cache folder, so nothing can be downloaded.")
}

/// The Models category as it stands: a line a model, and Fetch all
/// with what is left to fetch beside it, pressed once while a fetch of
/// them is under way, and not while anything else is coming.
pub(crate) fn show(st: &mut State, app: &App) {
    if st.sheets.models.here.is_none() && st.develop.store.is_some() {
        probe(st, app);
    }
    let plan = plan_of(st);
    let npu = npu_provider(st);
    let all = &st.sheets.models;
    let mut lines: Vec<ModelLine> = listed()
        .into_iter()
        .map(|(i, m)| ModelLine {
            section: section(m.kind).into(),
            name: short(m.name).into(),
            purpose: capital(m.purpose).into(),
            license: m.license.name.into(),
            size: size_words(bytes(m)).into(),
            status: match &plan {
                Some(plan) => status(all, m, &plan[i].1),
                // With no store nothing is probed, and nothing fetched.
                None if st.develop.store.is_none() => not_fetched(),
                None => checking(),
            }
            .into(),
        })
        .collect();
    if let Some(line) = npu_line(st) {
        let denoise = section(Kind::Denoise);
        let at = lines
            .iter()
            .rposition(|l| l.section.as_str() == denoise)
            .map_or(lines.len(), |i| i + 1);
        lines.insert(at, line);
    }
    app.set_models_lines(ModelRc::new(VecModel::from(lines)));
    let left = match (&plan, &all.here) {
        (Some(plan), Some(here)) => left(here, plan, npu),
        _ => 0,
    };
    let running = all.coming.is_some()
        || all.runtime_coming.is_some()
        || all.runtime.is_some()
        || !all.waiting.is_empty();
    app.set_models_fetch_label(
        if left > 0 {
            tr!("Download all ({})", size_words(left))
        } else {
            tr!("Download all")
        }
        .into(),
    );
    let store = st.develop.store.is_some();
    let found = st.develop.store.as_ref().is_some_and(|s| s.found());
    app.set_models_fetch_enabled(found && left > 0 && !running && !st.sheets.fetching);
    app.set_models_note(if store { note() } else { no_store() }.into());
    app.set_models_folder(folder_line(st).into());
    app.set_models_folder_chosen(st.develop.store.as_ref().is_some_and(|s| s.chosen()));
    app.set_models_folder_free(folder_free(st));
    app.set_models_move_offer(st.sheets.models.move_offer.is_some());
    crate::panel::film_data::show(st, app);
}

#[cfg(test)]
thread_local! {
    /// What a test's folder chooser answers for the models' folder:
    /// `Some(folder)`, or none (and when nothing is set) a cancel.
    pub(crate) static FOLDER_CHOSEN_IN_TEST: std::cell::RefCell<Option<Option<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// The folder's line: where the models are kept, that a chosen folder
/// cannot be found, or that they are on their way to another.
pub(crate) fn folder_line(st: &State) -> String {
    if st.sheets.models.moving {
        // Settings, Models: the folder's line while a move runs
        return tr!("Moving the models...");
    }
    match &st.develop.store {
        // Settings, Models: the folder's line when a chosen folder is
        // not there (a drive unplugged)
        Some(s) if !s.found() => tr!("Cannot find {}", s.root().display()),
        Some(s) => s.root().display().to_string(),
        None => String::new(),
    }
}

/// Whether the models' folder can be changed now: nothing coming or
/// waiting, the model sheet's own download included, and no move.
pub(crate) fn folder_free(st: &State) -> bool {
    let all = &st.sheets.models;
    !st.sheets.fetching
        && all.coming.is_none()
        && all.sheet.is_none()
        && all.runtime.is_none()
        && all.runtime_coming.is_none()
        && all.waiting.is_empty()
        && !all.moving
}

/// Choose…: the desktop's folder chooser, on the folder the models are
/// in where it is there; what is picked is taken (`folder_picked`), a
/// cancel leaves all as it was. Not while a download or a move runs.
pub(crate) fn folder_choose(st: &mut State, app: &App) {
    if !folder_free(st) {
        tracing::info!("models folder: not changed while a download or a move runs");
        show(st, app);
        return;
    }
    #[cfg(test)]
    {
        let answer = FOLDER_CHOSEN_IN_TEST
            .with(|c| c.borrow_mut().take())
            .flatten();
        if let Some(dir) = answer {
            folder_picked(st, app, Some(dir));
        }
    }
    #[cfg(not(test))]
    {
        let start = st
            .develop
            .store
            .as_ref()
            .filter(|s| s.found())
            .map(|s| s.root().to_path_buf())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        let weak = app.as_weak();
        crate::chooser::choose_folder(tr!("Folder"), start, move |chosen| {
            let _ = weak.upgrade_in_event_loop(move |app| {
                let Some(state) = crate::STATE.with(|s| s.borrow().clone()) else {
                    return;
                };
                match chosen {
                    Ok(Some(dir)) => folder_picked(&mut state.borrow_mut(), &app, Some(dir)),
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!("file chooser: {e:#}");
                        app.set_status(crate::chooser::chooser_failed(&e).into());
                    }
                }
            });
        });
    }
}

/// Use default: the cache's folder again.
pub(crate) fn folder_default(st: &mut State, app: &App) {
    folder_picked(st, app, None);
}

/// A folder picked for the models, `None` for the cache's: the move
/// offered where the folder they are in now holds anything of theirs,
/// else taken at once. The folder they are in already, or a change
/// while a download or a move runs, is nothing. Refused, and said in
/// the log: a path that is not Unicode (the settings could not name it
/// whole), and the folder they are in by another path (a link, a bind
/// mount, a case-blind file system) or one inside the other, either
/// way round.
pub(crate) fn folder_picked(st: &mut State, app: &App, to: Option<PathBuf>) {
    if !folder_free(st) {
        tracing::info!("models folder: not changed while a download or a move runs");
        show(st, app);
        return;
    }
    if let Some(dir) = to.as_ref().filter(|d| d.to_str().is_none()) {
        tracing::warn!(
            "models folder: {} is not a Unicode path, so the settings cannot keep it; unchanged",
            dir.display()
        );
        return;
    }
    let Ok(next) = greycard_ai::Store::user_in(to.clone()) else {
        tracing::warn!("models folder: no cache directory to go back to");
        return;
    };
    let now = st.develop.store.clone();
    if let Some(now) = now.as_ref().filter(|s| s.root() == next.root()) {
        // Only the choice changes: the cache's folder picked by hand;
        // or the folder chosen, not found for want of its mark (the
        // settings edited by hand, a sync that dropped the file),
        // picked again: marked, it is found.
        if now.chosen() != next.chosen() || (!now.found() && next.root().is_dir()) {
            switch(st, app, to);
        }
        return;
    }
    if let Some(now) = &now
        && now.root().exists()
        && next.root().exists()
        && let Some(why) = greycard_ai::moving::overlap(now.root(), next.root())
    {
        tracing::warn!(
            "models folder: {} not taken for {}: {why}; unchanged",
            next.root().display(),
            now.root().display()
        );
        return;
    }
    if now.as_ref().is_some_and(|s| s.found() && s.holds_any()) {
        tracing::info!(
            "models folder: {} picked; the move offered",
            next.root().display()
        );
        st.sheets.models.move_offer = Some(to);
        show(st, app);
    } else {
        switch(st, app, to);
    }
}

/// The move's offer answered: Move copies every model's file to the
/// folder picked and, once every one landed and the settings name it,
/// removes the old copies; Leave them takes the folder and leaves the
/// old one as it is. A download begun meanwhile holds the offer up
/// until it is over.
pub(crate) fn move_answered(st: &mut State, app: &App, yes: bool) {
    let Some(to) = st.sheets.models.move_offer.clone() else {
        return;
    };
    if !folder_free(st) {
        tracing::info!("models folder: not changed while a download runs");
        show(st, app);
        return;
    }
    st.sheets.models.move_offer = None;
    let (Some(from), Ok(next)) = (
        st.develop.store.as_ref().map(|s| s.root().to_path_buf()),
        greycard_ai::Store::user_in(to.clone()),
    ) else {
        return;
    };
    if !yes {
        tracing::info!("models folder: the models left in {}", from.display());
        switch(st, app, to);
        return;
    }
    // The cache's folder is made as it is wanted; a chosen one is there.
    if !next.chosen()
        && let Err(e) = std::fs::create_dir_all(next.root())
    {
        tracing::warn!("models folder: {}: {e}", next.root().display());
    }
    tracing::info!(
        "models folder: moving the models from {} to {}",
        from.display(),
        next.root().display()
    );
    // Fewer of the old copies held open as they go.
    drop_model_sessions();
    // Downloads wait while it runs, as for another download.
    st.sheets.models.moving = true;
    st.sheets.fetching = true;
    show(st, app);
    run_move(st, app, from, to, next.root().to_path_buf());
}

/// The worker's model sessions dropped ([`Worker::drop_model_sessions`]).
///
/// [`Worker::drop_model_sessions`]: crate::worker::Worker::drop_model_sessions
#[cfg(not(test))]
fn drop_model_sessions() {
    crate::WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.drop_model_sessions();
        }
    });
}

#[cfg(test)]
fn drop_model_sessions() {}

/// Calls its closure with what the move did once the move's thread
/// ends, however it ends: a panic in the move is a move that failed,
/// switched or not as `switched` last said, so the sheet is never left
/// moving and the downloads never left waiting.
struct MoveEnds<F: FnOnce(greycard_ai::moving::Moved)> {
    then: Option<F>,
    moved: Option<greycard_ai::moving::Moved>,
    switched: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl<F: FnOnce(greycard_ai::moving::Moved)> MoveEnds<F> {
    fn new(then: F) -> Self {
        Self {
            then: Some(then),
            moved: None,
            switched: Default::default(),
        }
    }
}

impl<F: FnOnce(greycard_ai::moving::Moved)> Drop for MoveEnds<F> {
    fn drop(&mut self) {
        let moved = self.moved.take().unwrap_or_else(|| {
            tracing::warn!("models folder: the move stopped short");
            greycard_ai::moving::Moved {
                switched: self.switched.load(std::sync::atomic::Ordering::SeqCst),
                failed: vec![(PathBuf::new(), "the move stopped short".into())],
                ..Default::default()
            }
        });
        if let Some(then) = self.then.take() {
            then(moved);
        }
    }
}

/// The move, on a thread of its own: the switch made on the window's
/// thread and waited for, so the old copies go only once the settings
/// are read back naming the new folder; nothing goes when the window is
/// gone first.
#[cfg(not(test))]
fn run_move(st: &mut State, app: &App, from: PathBuf, to: Option<PathBuf>, root: PathBuf) {
    let weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("models move".into())
        .spawn(move || {
            let switch_weak = weak.clone();
            let mut ends = MoveEnds::new(move |moved| {
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if let Some(state) = crate::STATE.with(|s| s.borrow().clone()) {
                        moved_all(&mut state.borrow_mut(), &app, &moved);
                    }
                });
            });
            let switched = ends.switched.clone();
            ends.moved = Some(greycard_ai::moving::move_store(&from, &root, move || {
                let (done, wait) = std::sync::mpsc::channel();
                let asked = switch_weak.upgrade_in_event_loop(move |app| {
                    if let Some(state) = crate::STATE.with(|s| s.borrow().clone()) {
                        let _ = done.send(switch(&mut state.borrow_mut(), &app, to));
                    }
                });
                let yes = asked.is_ok() && wait.recv().unwrap_or(false);
                switched.store(yes, std::sync::atomic::Ordering::SeqCst);
                yes
            }));
        });
    if let Err(e) = spawned {
        tracing::warn!("models folder: no thread to move the models on: {e}");
        st.sheets.models.moving = false;
        st.sheets.fetching = false;
        show(st, app);
    }
}

/// A test's move, in hand, in the same order.
#[cfg(test)]
fn run_move(st: &mut State, app: &App, from: PathBuf, to: Option<PathBuf>, root: PathBuf) {
    let moved = greycard_ai::moving::move_store(&from, &root, || switch(st, app, to));
    moved_all(st, app, &moved);
}

/// The move over: downloads go on. One that did not switch left the
/// models where they were, the store with them; that is said in brief
/// on the status line, and each file with why in the log. One that
/// switched and left old copies behind (a file held open, on Windows
/// a library loaded) says so in the log only: the models are in the
/// new folder.
fn moved_all(st: &mut State, app: &App, moved: &greycard_ai::moving::Moved) {
    st.sheets.models.moving = false;
    st.sheets.fetching = false;
    if !moved.switched {
        // Status line: a move of the models' folder left some behind
        app.set_status(tr!("some models could not be moved").into());
    } else {
        for (file, why) in &moved.failed {
            tracing::warn!(
                "models folder: {} left in the old folder: {why}",
                file.display()
            );
        }
    }
    pump(st, app);
}

/// The store is the folder `to` from here, the cache's for None: a
/// chosen folder marked as the one (`Store::mark`), kept in the
/// settings (the command line reads it there), the engine's store and
/// the runtime's search too, and the lines shown again from it. Whether
/// the settings file read back names it: when it does not, the store
/// stays where it was, for this session and the engine alike, so no
/// download goes to a folder the settings do not name.
fn switch(st: &mut State, app: &App, to: Option<PathBuf>) -> bool {
    let words = to
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Not from a batch run, which leaves the user's settings alone.
    let kept = !st.window.batch && {
        settings::Settings::change(|s| s.shared.models_folder = words.clone());
        settings::Settings::load().shared.models_folder == words
    };
    if !kept {
        tracing::warn!(
            "models folder: the settings do not name {words:?}; the models stay where they are"
        );
        show(st, app);
        return false;
    }
    if let Some(dir) = &to
        && let Err(e) = greycard_ai::Store::at(dir).mark()
    {
        tracing::warn!("models folder: {} not marked: {e}", dir.display());
    }
    // A test's process is shared by others, which read the user's store.
    if !cfg!(test) {
        greycard_ai::store::choose_user_folder(to.clone());
        // A CPU-only runtime looked for where the store is now.
        let _ = greycard_ai::runtime::status();
    }
    // Sessions opened while a move copied hold the old folder's files.
    drop_model_sessions();
    st.develop.store = greycard_ai::Store::user_in(to).ok();
    crate::panel::mask::show_missing(st, app);
    let store = st.develop.store.as_ref();
    tracing::info!(
        "models folder: {}",
        store.map_or("none".to_string(), |s| s.root().display().to_string())
    );
    st.develop.depth_in_store = store.is_some_and(|s| s.have(&greycard_ai::DEPTH));
    app.set_depth_offered(greycard_engine::ai::depth_offered(store));
    show(st, app);
    crate::panel::retouch::show_patches(st, &st.develop.edit, app);
    kept
}

/// Fetch every model this machine runs that the store lacks, one at a
/// time, the CPU-only runtime first where that is what it lacks, and
/// log each skipped with why. A model whose fetch failed is tried
/// again. Nothing while the machine is probed.
pub(crate) fn fetch_all(st: &mut State, app: &App) {
    if !st.develop.store.as_ref().is_some_and(|s| s.found()) {
        return;
    }
    let (Some(plan), Some(here)) = (plan_of(st), st.sheets.models.here.clone()) else {
        return;
    };
    let npu = npu_provider(st);
    let all = &mut st.sheets.models;
    if all.runtime_coming.is_none()
        && let Some(runtime) = runtime_first(&here, &plan).or(npu)
    {
        tracing::info!("models: {} first, the models after it", runtime.name);
        all.runtime = Some(runtime);
    }
    let store = st.develop.store.clone();
    let has = |m: &Model| store.as_ref().is_some_and(|s| s.have(m));
    for (m, stands) in plan {
        let all = &mut st.sheets.models;
        match stands {
            Stands::Skip(why) => tracing::info!("models: {} skipped: {}", m.name, why.words()),
            Stands::Fetch | Stands::AfterRuntime => {
                let held = all.waiting.iter().any(|w| w.id == m.id)
                    || all.coming.is_some_and(|(c, _)| c.id == m.id);
                if !held {
                    all.failed.retain(|(id, _)| *id != m.id);
                    all.waiting.push_back(m);
                    tracing::info!("models: {} queued, {}", m.name, size_words(bytes(m)));
                    // The other Subject file in the store gives way to
                    // this one once it lands (`subject::pick`).
                    let other = [&greycard_ai::SUBJECT, &greycard_ai::SUBJECT_WEBGPU]
                        .into_iter()
                        .find(|o| o.id != m.id && m.id.starts_with("birefnet") && has(o));
                    if let Some(other) = other {
                        tracing::info!(
                            "models: once {} lands, the Subject mask uses it, not {}",
                            m.name,
                            other.name
                        );
                    }
                }
            }
            Stands::Have => {}
        }
    }
    pump(st, app);
}

/// Start what is next, the runtime and then the models waiting, unless
/// something is coming already, ours or another's, or the model sheet
/// is up: one fetch at a time, so a Download pressed meanwhile never
/// fetches a model twice. Asked again as each fetch of any kind lands
/// and as the sheet is answered.
pub(crate) fn pump(st: &mut State, app: &App) {
    // A press of the LENS panel's Download that found the sheet busy:
    // its offer comes first, before the next of the queue, and the
    // queue goes on once it is answered.
    if st.sheets.lenses_wanted
        && !st.window.batch
        && st.sheets.fetch.is_none()
        && !st.sheets.fetching
    {
        if app.invoke_sheet_open() {
            // Not over another sheet. Nothing here is told when it
            // shuts, so we look again shortly, until it has. The queue
            // holds meanwhile, or it would run on and keep the offer
            // waiting through every download left.
            let weak = slint::ComponentHandle::as_weak(app);
            st.sheets.lenses_retry.start(
                slint::TimerMode::SingleShot,
                std::time::Duration::from_secs(1),
                move || {
                    let state = crate::STATE.with(|s| s.borrow().clone());
                    if let (Some(app), Some(state)) = (weak.upgrade(), state) {
                        pump(&mut state.borrow_mut(), &app);
                    }
                },
            );
            show(st, app);
            return;
        } else {
            st.sheets.lenses_wanted = false;
            crate::panel::assets::offer_lenses(st, app, false);
        }
    }
    let all = &st.sheets.models;
    let free = all.coming.is_none()
        && all.runtime_coming.is_none()
        && !st.sheets.fetching
        && st.sheets.fetch.is_none();
    if free {
        if let Some(runtime) = st.sheets.models.runtime.take() {
            st.sheets.models.runtime_coming = Some(runtime);
            st.sheets.models.runtime_pct = 0;
            st.sheets.fetching = true;
            // Nothing is offered after the CPU-only runtime comes; and
            // Intel's provider is no runtime anything waits on.
            if greycard_ai::registry::runtime(runtime.id).is_some() {
                st.sheets.runtime_next = Some(crate::panel::assets::AfterRuntime::Nothing);
            }
            app.set_status(tr!("downloading {}", short(runtime.name)).into());
            job_start(st, app, runtime.name);
            send_runtime(st, runtime);
        } else {
            while let Some(m) = st.sheets.models.waiting.pop_front() {
                if st.develop.store.as_ref().is_some_and(|s| s.have(m)) {
                    tracing::info!("models: {} is in the store already", m.name);
                    continue;
                }
                st.sheets.models.coming = Some((m, 0));
                st.sheets.fetching = true;
                job_start(st, app, m.name);
                send(st, m, true);
                break;
            }
        }
    }
    show(st, app);
}

/// The model sheet's Download: the model fetched as it always was, and
/// its line says so while it comes.
pub(crate) fn sheet_fetch(st: &mut State, app: &App, model: &'static Model) {
    st.sheets.fetching = true;
    st.sheets.models.sheet = Some((model, 0));
    job_start(st, app, model.name);
    send(st, model, false);
}

/// The model sheet's Download of Intel's provider for the NPU: fetched
/// as a fetch of every model takes it, so its line says how far it is
/// and the jobs list has it. Nothing waits on it.
pub(crate) fn npu_fetch(st: &mut State, app: &App, plugin: &'static Runtime) {
    let all = &mut st.sheets.models;
    if all.runtime_coming.is_some_and(|r| r.id == plugin.id) {
        return;
    }
    if all.runtime.is_some_and(|r| r.id == plugin.id) {
        all.runtime = None;
    }
    all.runtime_coming = Some(plugin);
    all.runtime_pct = 0;
    all.failed.retain(|(id, _)| *id != plugin.id);
    st.sheets.fetching = true;
    app.set_status(tr!("downloading {}", short(plugin.name)).into());
    job_start(st, app, plugin.name);
    send_runtime(st, plugin);
    show(st, app);
}

/// A download's row on the jobs list, shown as soon as it is asked
/// for: turning with no share until its first bytes come, by percent
/// after. It runs to its end.
fn job_start(st: &mut State, app: &App, name: &'static str) {
    st.work.jobs.start_keyed(
        crate::jobs::Kind::Models,
        name,
        // Jobs list: a model or runtime's download, by its name
        tr!("Download {}", short(name)),
        0,
    );
    st.work.jobs.show(app);
}

/// The download in hand's row ended, `failed` with its error or not.
fn job_end(st: &mut State, app: &App, name: &str, failed: Option<&str>) {
    if let Some(id) = st.work.jobs.running_key(crate::jobs::Kind::Models, name) {
        let line = match failed {
            Some(message) => {
                st.work.jobs.mark_failed(id);
                // Jobs list: a download that failed: the model's name, and why
                tr!("{} did not download: {}", short_of(name), brief(message))
            }
            // Jobs list: a download that is done, by the model's name
            None => tr!("{} downloaded", short_of(name)),
        };
        st.work.jobs.finish(id, false, line);
        st.work.jobs.show(app);
    }
}

#[cfg(not(test))]
fn send(_st: &mut State, model: &'static Model, warm: bool) {
    crate::WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(crate::worker::Job::Fetch { model, warm });
        }
    });
}

#[cfg(not(test))]
fn send_runtime(_st: &mut State, runtime: &'static Runtime) {
    crate::WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(crate::worker::Job::FetchRuntime { runtime });
        }
    });
}

/// A test has no business with the network: the fetch is noted.
#[cfg(test)]
fn send(st: &mut State, model: &'static Model, _warm: bool) {
    st.sheets.models.sent.push(model.id);
}

#[cfg(test)]
fn send_runtime(st: &mut State, runtime: &'static Runtime) {
    st.sheets.models.sent.push(runtime.id);
}

/// A file of the model `name` coming: its line ticks, by the whole
/// model's bytes, the files before this one counted as here.
pub(crate) fn progress(st: &mut State, app: &App, name: &str, file: &str, done: u64, total: u64) {
    let all = &mut st.sheets.models;
    // A runtime comes as one download: Intel's provider's line ticks,
    // and the runtime's row on the jobs list.
    if all.runtime_coming.is_some_and(|r| r.name == name) {
        let whole = total.max(1);
        let pct = ((done.min(whole) * 100 + whole / 2) / whole).min(99) as u8;
        if pct != all.runtime_pct {
            all.runtime_pct = pct;
            if let Some(id) = st.work.jobs.running_key(crate::jobs::Kind::Models, name) {
                st.work
                    .jobs
                    .progress_of(id, pct as usize, 100, format!("{pct}%"));
                st.work.jobs.show(app);
            }
            show(st, app);
        }
        return;
    }
    let mut moved = false;
    for slot in [&mut all.coming, &mut all.sheet] {
        let Some((m, was)) = *slot else {
            continue;
        };
        if m.name != name {
            continue;
        }
        let before: u64 = m
            .files
            .iter()
            .take_while(|f| f.name != file)
            .map(|f| f.bytes)
            .sum();
        let this = m
            .files
            .iter()
            .find(|f| f.name == file)
            .map_or(total, |f| f.bytes);
        let whole = m.bytes().max(1);
        let pct = (((before + done.min(this)) * 100 + whole / 2) / whole).min(99) as u8;
        if pct != was {
            *slot = Some((m, pct));
            moved = true;
            if let Some(id) = st.work.jobs.running_key(crate::jobs::Kind::Models, name) {
                st.work
                    .jobs
                    .progress_of(id, pct as usize, 100, format!("{pct}%"));
                st.work.jobs.show(app);
            }
        }
        break;
    }
    if moved {
        show(st, app);
    }
}

/// A model's fetch landed, `failed` with its error or not: when it was
/// ours its line says so, and the next waiting starts whatever came of
/// it.
pub(crate) fn landed(st: &mut State, app: &App, id: &str, failed: Option<&str>) {
    let all = &st.sheets.models;
    let name = [all.coming, all.sheet]
        .into_iter()
        .flatten()
        .find(|(m, _)| m.id == id)
        .map_or(id, |(m, _)| m.name);
    job_end(st, app, name, failed);
    let all = &mut st.sheets.models;
    if all.sheet.is_some_and(|(m, _)| m.id == id) {
        all.sheet = None;
    }
    if let Some((m, _)) = all.coming
        && m.id == id
    {
        all.coming = None;
        match failed {
            Some(message) => {
                tracing::warn!("models: {} failed, the rest go on: {message}", m.name);
                all.failed.push((m.id, brief(message)));
            }
            None => tracing::info!("models: {} fetched", m.name),
        }
        if all.waiting.is_empty() {
            tracing::info!("models: the fetch of every model is over");
        }
    }
    pump(st, app);
}

/// A runtime's fetch landed, loaded (`failed` None) or not, whoever
/// asked for it: what this machine runs is asked again. When ours was
/// the CPU-only runtime and failed, the models that waited on it cannot
/// run, and each line says so; Intel's provider for the NPU holds no
/// model up, and failing, the models come without it.
pub(crate) fn runtime_landed(st: &mut State, app: &App, id: &str, failed: Option<&str>) {
    if st.sheets.models.runtime_coming.is_some_and(|r| r.id == id) {
        let name = st.sheets.models.runtime_coming.map_or("", |r| r.name);
        job_end(st, app, name, failed);
    }
    let all = &mut st.sheets.models;
    if let Some(runtime) = all.runtime_coming.filter(|r| r.id == id) {
        all.runtime_coming = None;
        all.failed.retain(|(f, _)| *f != runtime.id);
        match failed {
            // Intel's provider for the NPU: the denoiser runs where it
            // ran before, and its line says why.
            Some(message) if greycard_ai::registry::runtime(id).is_none() => {
                tracing::warn!("models: {id} did not come; the models come without it: {message}");
                all.failed.push((runtime.id, brief(message)));
            }
            Some(message) => {
                tracing::warn!(
                    "models: the runtime did not come, so neither do the models: {message}"
                );
                let why = brief(message);
                while let Some(m) = all.waiting.pop_front() {
                    all.failed.push((m.id, why.clone()));
                }
            }
            None => {}
        }
    }
    forget_here(st, app);
    pump(st, app);
}

/// The offer's title.
pub(crate) fn offer_title() -> String {
    tr!("Download every model now?")
}

/// The offer's words: how many and how much, that they also come one
/// by one as wanted, the runtime first where it comes first (the
/// CPU-only runtime, or Intel's provider for the NPU, `npu`), and what
/// this machine skips, a sentence a reason. The Subject file this
/// machine does not use is neither counted nor said: the one it does
/// use is fetched in its place.
pub(crate) fn offer_text(
    here: &Here,
    plan: &[(&'static Model, Stands)],
    npu: Option<&'static Runtime>,
) -> String {
    let fetched: Vec<&Model> = plan
        .iter()
        .filter(|(_, s)| matches!(s, Stands::Fetch | Stands::AfterRuntime))
        .map(|(m, _)| *m)
        .collect();
    let host = fetched
        .first()
        .and_then(|m| m.files[0].url.split('/').nth(2))
        .map_or_else(|| tr!("the model host"), str::to_string);
    let mut text = tr!(
        "{n} model, {size} from {host}. Or each comes as needed, the first time it is used."
            | "{n} models, {size} from {host}. Or each comes as needed, the first time it is used."
                % fetched.len(),
        size = size_words(left(here, plan, npu)),
        host = host
    );
    if let Some(runtime) = runtime_first(here, plan).or(npu) {
        text.push_str(&tr!(" {} comes first.", short(runtime.name)));
    }
    let mut reasons: Vec<(String, usize)> = Vec::new();
    for (_, stands) in plan {
        if let Stands::Skip(why) = stands
            && !matches!(why, NeverHere::OtherSubject(_))
        {
            let why = why.short();
            match reasons.iter_mut().find(|(r, _)| *r == why) {
                Some((_, n)) => *n += 1,
                None => reasons.push((why, 1)),
            }
        }
    }
    for (why, n) in reasons {
        text.push_str(&tr!("\n\n{n} skipped here: {why}.", n = n, why = why));
    }
    text
}

/// The offer's note: the licenses of what it fetches, by name, and
/// that it is asked once.
pub(crate) fn offer_note(
    here: &Here,
    plan: &[(&'static Model, Stands)],
    npu: Option<&'static Runtime>,
) -> String {
    let mut names: Vec<&str> = runtime_first(here, plan)
        .or(npu)
        .map(|r| r.license.name)
        .into_iter()
        .collect();
    for (m, stands) in plan {
        if matches!(stands, Stands::Fetch | Stands::AfterRuntime)
            && !names.contains(&m.license.name)
        {
            names.push(m.license.name);
        }
    }
    tr!(
        "Licenses: {}; each full text sits beside its model in the store. Asked once; Download all \
         is also in Settings, Models.",
        names.join(", ")
    )
}

/// The status line once the offer is answered As needed.
pub(crate) fn as_needed() -> String {
    tr!("each model comes the first time it is used")
}

/// Offer every model at once, unprompted, the first time a picture is
/// up: once, ever, answered either way; never in a batch run or one
/// the command line scripts, nor with a sheet up or a download on its
/// way (the offer waits for a later picture), nor with nothing left
/// this machine runs. While the machine is probed it waits for the
/// answer, which makes it. Made before the lens profiles' offer, which
/// then waits its turn. Whether it opened.
pub(crate) fn offer_once(st: &mut State, app: &App) -> bool {
    let all = &st.sheets.models;
    if all.asked
        || all.asked_now
        || st.window.batch
        || st.launch.scripted
        || st.develop.store.is_none()
    {
        return false;
    }
    if st.sheets.fetch.is_some() || st.sheets.fetching || app.invoke_sheet_open() {
        return false;
    }
    if all.coming.is_some() || all.runtime_coming.is_some() || !all.waiting.is_empty() {
        return false;
    }
    let (Some(plan), Some(here)) = (plan_of(st), st.sheets.models.here.clone()) else {
        probe(st, app);
        return false;
    };
    // Made for the models: Intel's provider alone, which the model
    // sheet offers after a develop that runs the denoiser, is no
    // reason to ask.
    if left(&here, &plan, None) == 0 {
        return false;
    }
    let npu = npu_provider(st);
    let left = left(&here, &plan, npu);
    st.sheets.models.asked_now = true;
    tracing::info!("offering every model at once, {}", size_words(left));
    st.sheets.fetch = Some(Fetch::Every);
    app.set_fetch_title(offer_title().into());
    app.set_fetch_text(offer_text(&here, &plan, npu).into());
    app.set_fetch_note(offer_note(&here, &plan, npu).into());
    // The fetch-every-model ask's two buttons
    app.set_fetch_yes(tr!("Now").into());
    // The fetch-every-model ask's two buttons
    app.set_fetch_no(tr!("As needed").into());
    app.set_fetch_link("".into());
    app.set_fetch_no_default(true);
    app.set_fetch_open(true);
    true
}

/// The offer answered, Now (`yes`) or As needed: the sheet's buttons
/// back to their own words for the next offer, the answer kept so it
/// is not asked again, and on Now the fetch of every model.
pub(crate) fn answered(st: &mut State, app: &App, yes: bool) {
    app.set_fetch_yes(tr!("Download").into());
    app.set_fetch_no(tr!("Not now").into());
    app.set_fetch_no_default(false);
    st.sheets.models.asked = true;
    // Not from a batch run, which leaves the user's settings alone, nor
    // from a test.
    if !st.window.batch && !cfg!(test) {
        settings::Settings::change(|s| s.models_asked = true);
    }
    if yes {
        tracing::info!("every model asked for at the offer");
        fetch_all(st, app);
    } else {
        tracing::info!("every model as needed, at the offer");
        app.set_status(as_needed().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::deliver::deliver;
    use crate::worker::Outcome;
    use greycard_ai::registry::ONNXRUNTIME_CPU_LINUX_X64;
    use greycard_ai::{REMOVE, REMOVE_FAST, SAM, SKY, SUBJECT, SUBJECT_WEBGPU, Store};
    use slint::ComponentHandle as _;
    use slint::Model as _;

    fn gpu() -> Here {
        Here {
            webgpu: true,
            f16: Some((true, "a card".into())),
            card: Some((16 << 30, "a card".into())),
            ..Here::default()
        }
    }

    fn cpu() -> Here {
        Here::default()
    }

    fn off_again() -> Here {
        Here {
            off: Some("this processor has no AVX2".into()),
            runtime: Some(&ONNXRUNTIME_CPU_LINUX_X64),
            ..cpu()
        }
    }

    /// A store in a scratch folder of its own, with `had` in it: each
    /// file at its published size, sparse, which is all `have` asks.
    fn store(name: &str, had: &[&Model]) -> Store {
        let dir = std::env::temp_dir().join(format!(
            "greycard-models-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = Store::at(&dir);
        for m in had {
            put(&store, m);
        }
        store
    }

    fn put(store: &Store, m: &Model) {
        std::fs::create_dir_all(store.dir(m)).unwrap();
        for f in m.files {
            let file = std::fs::File::create(store.path(m, f)).unwrap();
            file.set_len(f.bytes).unwrap();
        }
    }

    fn window(here: Here, store: &Store) -> (App, std::rc::Rc<crate::Shared>) {
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        {
            let mut st = state.borrow_mut();
            st.develop.store = Some(store.clone());
            st.sheets.models.here = Some(here);
        }
        (app, state)
    }

    fn lines(app: &App) -> Vec<ModelLine> {
        app.get_models_lines().iter().collect()
    }

    fn line(app: &App, model: &Model) -> ModelLine {
        lines(app)
            .into_iter()
            .zip(listed())
            .find(|(_, (_, m))| m.id == model.id)
            .map(|(l, _)| l)
            .unwrap()
    }

    /// What is coming and waiting, in turn.
    fn queued(state: &crate::Shared) -> Vec<&'static str> {
        let st = state.borrow();
        let all = &st.sheets.models;
        all.coming
            .iter()
            .map(|(m, _)| m.id)
            .chain(all.waiting.iter().map(|m| m.id))
            .collect()
    }

    fn sent(state: &crate::Shared) -> Vec<&'static str> {
        state.borrow().sheets.models.sent.clone()
    }

    /// What runs on a machine without WebGPU, in the registry's order.
    fn runnable_on_cpu() -> Vec<&'static str> {
        MODELS
            .iter()
            .filter(|m| ![REMOVE.id, REMOVE_FAST.id, SUBJECT_WEBGPU.id].contains(&m.id))
            .map(|m| m.id)
            .collect()
    }

    #[test]
    fn sizes_are_in_megabytes_then_gigabytes() {
        assert_eq!(size_words(113_778_088), "114 MB");
        assert_eq!(size_words(4_932_834), "5 MB");
        assert_eq!(size_words(1_039_142_186), "1.0 GB");
        assert_eq!(size_words(5_475_314_762), "5.5 GB");
    }

    #[test]
    fn an_error_is_said_in_brief() {
        assert_eq!(
            brief("fetching https://huggingface.co/x/y.onnx: connection refused"),
            "connection refused"
        );
        let long = brief("x: a very long reason that goes on and on past any line's room");
        assert!(long.chars().count() <= 28 && long.ends_with('…'), "{long}");
    }

    /// Every model the registry knows is listed under the heading of
    /// the kind the registry gives it, never one told from its words.
    /// Each kind's lines come together, in `Kind`'s order, and each
    /// kind has a heading.
    #[test]
    fn every_model_is_listed_under_its_kind() {
        let store = store("kinds", &[]);
        let (app, _state) = window(cpu(), &store);
        app.set_settings_category("Models".into());
        app.invoke_settings_asked();
        let shown = lines(&app);
        assert_eq!(shown.len(), MODELS.len());
        for m in MODELS {
            assert_eq!(line(&app, m).section.as_str(), section(m.kind), "{}", m.id);
        }
        let mut headings: Vec<String> = Vec::new();
        for l in &shown {
            if headings.last().map(String::as_str) != Some(l.section.as_str()) {
                headings.push(l.section.to_string());
            }
        }
        let kinds = [Kind::Mask, Kind::Remove, Kind::Denoise];
        assert_eq!(headings, kinds.map(section));
        assert!(kinds.iter().all(|k| !section(*k).is_empty()));
        assert_eq!(line(&app, &greycard_ai::FILL).section, "Remove");
    }

    /// The category lists every model the registry knows, by its name,
    /// what it is for, its license, its size, and where it stands.
    #[test]
    fn the_section_lists_every_model_with_its_size_and_status() {
        let store = store("lists", &[&SKY]);
        let (app, state) = window(cpu(), &store);
        app.set_settings_category("Models".into());
        app.invoke_settings_asked();
        let shown = lines(&app);
        assert_eq!(shown.len(), MODELS.len());
        for (l, (_, m)) in shown.iter().zip(listed()) {
            assert_eq!(l.name, short(m.name));
            assert_eq!(l.size, size_words(bytes(m)));
            assert_eq!(l.license, m.license.name);
            assert!(!l.purpose.is_empty());
        }
        assert_eq!(
            crate::testing::count_id(&app, "SettingsSheet::models-heading"),
            1
        );
        assert_eq!(line(&app, &SKY).status, "in the store");
        assert_eq!(line(&app, &SAM).status, "not downloaded");
        assert_eq!(
            line(&app, &REMOVE).status,
            "skipped: needs a GPU with WebGPU"
        );
        assert_eq!(
            line(&app, &SUBJECT_WEBGPU).status,
            "skipped: the original runs here"
        );
        assert_eq!(line(&app, &SUBJECT).status, "not downloaded");
        // The total is what is left of what runs here.
        let left: u64 = MODELS
            .iter()
            .filter(|m| runnable_on_cpu().contains(&m.id) && m.id != SKY.id)
            .map(bytes)
            .sum();
        let label = format!("Download all ({})", size_words(left));
        assert_eq!(app.get_models_fetch_label(), label.as_str());
        assert!(app.get_models_fetch_enabled());
        // The button above the list, in reach unscrolled in a common
        // laptop's window; the note at the foot in reach too, wrapped
        // lines and all.
        app.window()
            .set_size(slint::LogicalSize::new(1366.0, 768.0));
        crate::testing::settle(&app);
        let button = "SettingsSheet::models-fetch-button";
        assert_eq!(crate::testing::label_of(&app, button), label);
        let (at, size) = crate::testing::by_id(&app, button);
        assert!(
            at.y >= 0.0 && at.y + size.height <= 768.0,
            "{at:?} {size:?}"
        );
        crate::testing::keeps_its_last_line(
            &app,
            &crate::tr!("Each under its own license, kept beside it in the store."),
            "SettingsSheet::pane",
            2400.0,
        );
        // While the machine is probed, the lines say so and the button
        // waits.
        state.borrow_mut().sheets.models.here = None;
        show(&mut state.borrow_mut(), &app);
        assert!(
            lines(&app)
                .iter()
                .all(|l| l.status == "checking this machine...")
        );
        assert!(!app.get_models_fetch_enabled());
        crate::testing::remove_scratch(state, store.root());
    }

    /// Fetch all queues exactly what runs here, one model sent at a
    /// time, and skips the rest with the engine's reasons; a second
    /// press adds nothing.
    #[test]
    fn fetch_all_enqueues_the_runnable_set_and_skips_the_rest() {
        let store = store("runnable", &[]);
        let (app, state) = window(cpu(), &store);
        app.invoke_models_fetch_all();
        assert_eq!(queued(&state), runnable_on_cpu());
        assert_eq!(sent(&state), vec![runnable_on_cpu()[0]], "one at a time");
        assert!(state.borrow().sheets.fetching);
        assert!(!app.get_models_fetch_enabled(), "pressed once");
        assert_eq!(line(&app, &SUBJECT).status, "downloading 0%");
        assert_eq!(line(&app, &SAM).status, "queued");
        // Pressed again (the button greyed, the callback all the same):
        // nothing twice.
        app.invoke_models_fetch_all();
        assert_eq!(queued(&state), runnable_on_cpu());
        assert_eq!(sent(&state).len(), 1);

        // On a GPU the WebGPU Subject file comes in the original's
        // place, and the remove with it.
        let gpu_plan = plan(&gpu(), false, |_| false);
        let stands = |id: &str| gpu_plan.iter().find(|(m, _)| m.id == id).unwrap().1.clone();
        assert_eq!(stands(SUBJECT_WEBGPU.id), Stands::Fetch);
        assert_eq!(stands(REMOVE.id), Stands::Fetch);
        assert_eq!(stands(REMOVE_FAST.id), Stands::Fetch);
        assert_eq!(
            stands(SUBJECT.id),
            Stands::Skip(NeverHere::OtherSubject(true))
        );
        // A small card is refused the remove as `room` refuses it.
        let small = Here {
            card: Some((4 << 30, "a small card".into())),
            ..gpu()
        };
        let small_plan = plan(&small, false, |_| false);
        assert!(matches!(
            small_plan
                .iter()
                .find(|(m, _)| m.id == REMOVE.id)
                .unwrap()
                .1,
            Stands::Skip(NeverHere::ShortCard(..))
        ));
        // With ONNX Runtime off and nothing to fetch for it, nothing
        // runs, and each says why.
        let off = Here {
            off: Some("this processor has no AVX2".into()),
            ..cpu()
        };
        assert!(
            plan(&off, true, |_| false)
                .iter()
                .all(|(_, s)| matches!(s, Stands::Skip(NeverHere::Off(_))))
        );
        crate::testing::remove_scratch(state, store.root());
    }

    /// Each line ticks as its model comes and lands, and a failure is
    /// said on its line while the rest go on.
    #[test]
    fn a_failed_fetch_leaves_the_others_going() {
        let store = store("failed", &[]);
        let (app, state) = window(cpu(), &store);
        app.invoke_models_fetch_all();
        let first = state.borrow().sheets.models.coming.unwrap().0;
        assert_eq!(first.id, SUBJECT.id);
        deliver(
            &app,
            Outcome::Fetching {
                name: first.name,
                file: first.files[0].name,
                done: first.bytes() / 2,
                total: first.bytes(),
            },
        );
        assert_eq!(line(&app, first).status, "downloading 50%");
        deliver(
            &app,
            Outcome::FetchFailed {
                id: first.id,
                name: first.name,
                message: "fetching https://huggingface.co/x: connection refused".into(),
            },
        );
        assert_eq!(line(&app, first).status, "failed: connection refused");
        assert_eq!(sent(&state).len(), 2, "the next one sent");
        let second = state.borrow().sheets.models.coming.unwrap().0;
        assert_eq!(second.id, SAM.id);
        // The second lands: in the store, and the third is sent.
        put(&store, second);
        deliver(&app, Outcome::Fetched { model: second });
        assert_eq!(line(&app, second).status, "in the store");
        assert_eq!(sent(&state).len(), 3);
        assert_eq!(line(&app, first).status, "failed: connection refused");
        crate::testing::remove_scratch(state, store.root());
    }

    /// A model sheet up holds the queue; a Download from it fetches its
    /// model, said on its line, and the queue goes on once that lands,
    /// past the model now in the store. Not now resumes it as well.
    #[test]
    fn the_sheet_holds_the_queue_and_its_download_is_said() {
        let store = store("sheet", &[]);
        let (app, state) = window(cpu(), &store);
        app.invoke_models_fetch_all();
        let first = state.borrow().sheets.models.coming.unwrap().0;
        // A mask offers SAM meanwhile; then the first lands.
        state.borrow_mut().sheets.fetch = Some(Fetch::Model(&SAM));
        app.set_fetch_open(true);
        put(&store, first);
        deliver(&app, Outcome::Fetched { model: first });
        assert_eq!(sent(&state).len(), 1, "held while the sheet is up");
        assert_eq!(line(&app, &SAM).status, "queued");
        // Download: the sheet's fetch, said on its line.
        app.invoke_fetch_answered(true);
        assert_eq!(sent(&state), vec![first.id, SAM.id]);
        assert_eq!(line(&app, &SAM).status, "downloading 0%");
        deliver(
            &app,
            Outcome::Fetching {
                name: SAM.name,
                file: SAM.files[0].name,
                done: 0,
                total: 1,
            },
        );
        assert!(state.borrow().sheets.models.coming.is_none());
        assert_eq!(sent(&state).len(), 2, "one fetch at a time");
        put(&store, &SAM);
        deliver(&app, Outcome::Fetched { model: &SAM });
        assert_eq!(line(&app, &SAM).status, "in the store");
        let third = runnable_on_cpu()[2];
        assert_eq!(sent(&state), vec![first.id, SAM.id, third], "SAM not twice");

        // Not now resumes the queue too.
        state.borrow_mut().sheets.fetch = Some(Fetch::Model(&SKY));
        app.set_fetch_open(true);
        let coming = state.borrow().sheets.models.coming.unwrap().0;
        put(&store, coming);
        deliver(&app, Outcome::Fetched { model: coming });
        assert_eq!(sent(&state).len(), 3);
        app.invoke_fetch_answered(false);
        assert_eq!(sent(&state).len(), 4, "on again once answered");
        crate::testing::remove_scratch(state, store.root());
    }

    /// A Fetch all queued behind a lens download starts when that
    /// lands, failed or not, and the button waits meanwhile.
    #[test]
    fn a_lens_download_holds_the_queue_only_until_it_lands() {
        let store = store("lenses", &[]);
        for landing in [
            Outcome::LensesFetched,
            Outcome::LensesFetchFailed {
                message: "offline".into(),
            },
        ] {
            let (app, state) = window(cpu(), &store);
            state.borrow_mut().sheets.fetching = true;
            show(&mut state.borrow_mut(), &app);
            assert!(!app.get_models_fetch_enabled());
            fetch_all(&mut state.borrow_mut(), &app);
            assert!(sent(&state).is_empty());
            assert_eq!(line(&app, &SUBJECT).status, "queued");
            deliver(&app, landing);
            assert_eq!(sent(&state), vec![SUBJECT.id]);
            assert_eq!(line(&app, &SUBJECT).status, "downloading 0%");
            drop(app);
            drop(state);
        }
        crate::testing::remove_dir_retry(store.root());
    }

    /// Where the CPU-only runtime is what the machine lacks, it comes
    /// first and the models after; once it is here, what runs is asked
    /// again rather than kept from before. Failing, the models it held
    /// say so.
    #[test]
    fn the_runtime_comes_first_and_here_is_asked_again() {
        let store = store("runtime", &[]);
        let runtime = &ONNXRUNTIME_CPU_LINUX_X64;
        let off = Here {
            off: Some("this processor has no AVX2".into()),
            runtime: Some(runtime),
            ..cpu()
        };
        let (app, state) = window(off.clone(), &store);
        show(&mut state.borrow_mut(), &app);
        assert_eq!(line(&app, &SAM).status, "after the runtime");
        assert_eq!(
            line(&app, &REMOVE).status,
            "skipped: needs a GPU with WebGPU"
        );
        app.invoke_models_fetch_all();
        assert_eq!(sent(&state), vec![runtime.id]);
        assert_eq!(queued(&state), runnable_on_cpu());
        assert_eq!(line(&app, &SUBJECT).status, "after the runtime");
        deliver(&app, Outcome::RuntimeFetched { runtime });
        {
            let st = state.borrow();
            assert!(st.sheets.models.here.is_none(), "asked again");
            assert!(st.sheets.models.probing);
        }
        assert_eq!(sent(&state), vec![runtime.id, SUBJECT.id]);
        state.borrow_mut().sheets.models.here = Some(cpu());
        show(&mut state.borrow_mut(), &app);
        assert_eq!(line(&app, &SUBJECT).status, "downloading 0%");
        assert_eq!(line(&app, &SAM).status, "queued");

        // The runtime would not load: its models say so, and none is
        // sent.
        let (app, state) = window(off, &store);
        app.invoke_models_fetch_all();
        deliver(
            &app,
            Outcome::RuntimeUnusable {
                id: runtime.id,
                message: "the library would not load: GLIBC_2.27 not found".into(),
            },
        );
        assert_eq!(sent(&state), vec![runtime.id]);
        assert!(state.borrow().sheets.models.here.is_none());
        let failed = state.borrow().sheets.models.failed.clone();
        assert_eq!(failed.len(), runnable_on_cpu().len());
        // Its lines say what happened, not only that nothing runs.
        state.borrow_mut().sheets.fetch_failed.push(runtime.id);
        state.borrow_mut().sheets.models.here = Some(off_again());
        show(&mut state.borrow_mut(), &app);
        assert_eq!(line(&app, &SAM).status, "failed: GLIBC_2.27 not found");
        assert_eq!(line(&app, &REMOVE).status, "skipped: no ONNX Runtime here");
        crate::testing::remove_scratch(state, store.root());
    }

    /// Where the learned denoiser would be offered the NPU and the store
    /// lacks Intel's provider for it, Download all takes it first, its
    /// download in the button's size, its name in the offer and its
    /// license in the note. Nothing waits on it: arrived, what runs here
    /// is asked again and the models come; failing, they come all the
    /// same, and it is not taken again this session. Where the store
    /// has its files at their sizes, it is not taken, and it alone is
    /// no reason to make the offer.
    #[test]
    fn intels_provider_comes_first_where_the_npu_is_offered() {
        let npu = &greycard_ai::registry::OPENVINO_NPU_WINDOWS_X64;
        let store = store("npu", &[]);
        let with = Here {
            npu: Some(npu),
            ..gpu()
        };
        let (app, state) = window(with.clone(), &store);
        show(&mut state.borrow_mut(), &app);
        assert_eq!(npu_provider(&state.borrow()), Some(npu));
        let plan = plan_of(&mut state.borrow_mut()).unwrap();
        let all = left(&with, &plan, Some(npu));
        assert_eq!(all, left(&with, &plan, None) + npu.archive.bytes);
        assert_eq!(
            app.get_models_fetch_label(),
            format!("Download all ({})", size_words(all))
        );
        let text = offer_text(&with, &plan, Some(npu));
        assert!(
            text.contains(" OpenVINO Execution Provider 1.9.0 by Intel comes first."),
            "{text}"
        );
        let note = offer_note(&with, &plan, Some(npu));
        assert!(note.starts_with("Licenses: MIT, "), "{note}");
        app.invoke_models_fetch_all();
        assert_eq!(sent(&state), vec![npu.id]);
        assert!(!queued(&state).is_empty(), "the models after it");
        {
            // Queued behind it, not waiting on it as on the CPU-only
            // runtime.
            let st = state.borrow();
            let all = &st.sheets.models;
            let next = all.waiting[0];
            assert_eq!(status(all, next, &Stands::Fetch), "queued");
        }
        deliver(&app, Outcome::RuntimeFetched { runtime: npu });
        {
            let st = state.borrow();
            assert!(st.sheets.models.here.is_none(), "asked again");
            assert!(st.sheets.models.failed.is_empty());
            assert!(st.sheets.runtime_next.is_none(), "nothing waited on it");
        }
        let toasts = state.borrow().window.toasts.texts();
        assert_eq!(
            toasts.last().map(String::as_str),
            Some("OpenVINO Execution Provider 1.9.0 by Intel is ready")
        );
        assert_eq!(sent(&state).len(), 2, "the first model after it");

        // Failing, the models come all the same.
        let (app, state) = window(with.clone(), &store);
        app.invoke_models_fetch_all();
        deliver(
            &app,
            Outcome::FetchFailed {
                id: npu.id,
                name: npu.name,
                message: "the connection was reset".into(),
            },
        );
        {
            let st = state.borrow();
            let failed: Vec<&str> = st.sheets.models.failed.iter().map(|(id, _)| *id).collect();
            assert_eq!(
                failed,
                vec![npu.id],
                "the models come; its own line says why"
            );
            assert!(st.sheets.models.runtime_coming.is_none());
        }
        assert_eq!(sent(&state).len(), 2, "the first model after it");
        state.borrow_mut().sheets.models.here = Some(with.clone());
        assert_eq!(
            npu_provider(&state.borrow()),
            None,
            "not again this session"
        );

        // In the store at its sizes: not taken, and alone no reason to
        // offer every model.
        let dir = store.runtime_dir(npu);
        std::fs::create_dir_all(&dir).unwrap();
        for m in npu.members() {
            let file = std::fs::File::create(dir.join(m.name)).unwrap();
            file.set_len(m.bytes).unwrap();
        }
        let (app, state) = window(with.clone(), &store);
        assert_eq!(npu_provider(&state.borrow()), None);
        app.invoke_models_fetch_all();
        assert!(!sent(&state).contains(&npu.id));
        let every: Vec<&Model> = MODELS.iter().collect();
        let full = self::store("npu-full", &every);
        let (app, state2) = window(with, &full);
        assert_eq!(npu_provider(&state2.borrow()), Some(npu));
        assert!(!offer_once(&mut state2.borrow_mut(), &app));
        crate::testing::remove_scratch(state, store.root());
        crate::testing::remove_scratch(state2, full.root());
    }

    /// Where the denoiser would be offered the NPU, Intel's provider has
    /// a line of its own, the last under Denoise, as `greycard models`
    /// lists it: its download's size, its license, and where it stands,
    /// ticking while Download all brings it, failed with why, in the
    /// store once its files are. Where it would not be offered, it has
    /// a line only while the store holds it.
    #[test]
    fn intels_provider_has_a_line_under_denoise() {
        let npu = &greycard_ai::registry::OPENVINO_NPU_WINDOWS_X64;
        let find = |app: &App| {
            lines(app)
                .iter()
                .position(|l| l.name.as_str() == "OpenVINO Execution Provider 1.9.0 by Intel")
        };
        let status = |app: &App| lines(app)[find(app).unwrap()].status.to_string();
        let store = store("npu-line", &[]);
        let with = Here {
            npu: Some(npu),
            ..gpu()
        };
        let (app, state) = window(with.clone(), &store);
        show(&mut state.borrow_mut(), &app);
        let shown = lines(&app);
        assert_eq!(shown.len(), MODELS.len() + 1);
        let at = find(&app).expect("a line of its own");
        let denoise = section(Kind::Denoise);
        assert_eq!(shown[at].section.as_str(), denoise);
        assert_eq!(
            shown[at - 1].section.as_str(),
            denoise,
            "after the denoisers"
        );
        assert!(
            shown
                .get(at + 1)
                .is_none_or(|l| l.section.as_str() != denoise),
            "the last of them"
        );
        assert_eq!(shown[at].purpose.as_str(), "The denoiser on an Intel NPU");
        assert_eq!(shown[at].license.as_str(), "MIT");
        assert_eq!(shown[at].size.as_str(), "78 MB");
        assert_eq!(status(&app), "not downloaded");

        // Download all brings it first, and its line ticks.
        app.invoke_models_fetch_all();
        assert_eq!(status(&app), "downloading 0%");
        deliver(
            &app,
            Outcome::Fetching {
                name: npu.name,
                file: npu.archive.name,
                done: npu.archive.bytes / 2,
                total: npu.archive.bytes,
            },
        );
        assert_eq!(status(&app), "downloading 50%");

        // Failing, it says why once what runs here is known again.
        deliver(
            &app,
            Outcome::FetchFailed {
                id: npu.id,
                name: npu.name,
                message: "fetching https://pypi.org/x.whl: the connection was reset".into(),
            },
        );
        state.borrow_mut().sheets.models.here = Some(with.clone());
        show(&mut state.borrow_mut(), &app);
        assert_eq!(status(&app), "failed: the connection was reset");

        // In the store at its sizes, it says so; and where the NPU would
        // not be offered, it is listed only then, and only where Intel
        // publishes it for the platform.
        let dir = store.runtime_dir(npu);
        std::fs::create_dir_all(&dir).unwrap();
        for m in npu.members() {
            let file = std::fs::File::create(dir.join(m.name)).unwrap();
            file.set_len(m.bytes).unwrap();
        }
        show(&mut state.borrow_mut(), &app);
        assert_eq!(status(&app), "in the store");
        state.borrow_mut().sheets.models.here = Some(gpu());
        show(&mut state.borrow_mut(), &app);
        assert_eq!(find(&app).is_some(), greycard_ai::openvino_npu().is_some());
        crate::testing::remove_dir_retry(&dir);
        show(&mut state.borrow_mut(), &app);
        assert!(find(&app).is_none(), "neither offered nor had");
        crate::testing::remove_scratch(state, store.root());
    }

    /// After a develop the learned denoiser answered (ran, read back, or
    /// kept from the develop before), where the NPU would run it and the
    /// store lacks Intel's provider, the model sheet offers the provider
    /// with its license, and nothing comes before the answer; an offer
    /// another sheet held off comes at the next such develop. Download
    /// fetches it as Download all does, its line and its job ticking;
    /// Not now keeps the offer away for the session. No offer where the
    /// NPU would not run it, after a develop without the denoiser, over
    /// another sheet, or in a batch.
    #[test]
    fn intels_provider_is_offered_with_its_license_after_the_denoiser_answered() {
        use crate::testing::land_develop;
        use crate::worker::{FillReport, LearnedReport};
        let npu = &greycard_ai::registry::OPENVINO_NPU_WINDOWS_X64;
        let ran = || LearnedReport::Ran {
            version: "balanced".into(),
            provider: "WebGPU",
            seconds: 9.8,
        };
        let store = store("npu-offer", &[]);
        let with = Here {
            npu: Some(npu),
            ..gpu()
        };
        let offered = |state: &crate::Shared| state.borrow().sheets.fetch == Some(Fetch::Npu(npu));

        // Where the NPU would not run it, nothing.
        let (app, state) = window(gpu(), &store);
        land_develop(&app, &state, ran(), FillReport::default());
        assert!(state.borrow().sheets.fetch.is_none());
        drop(state);

        // However the denoiser answered: ran, read back, or kept.
        for learned in [
            ran(),
            LearnedReport::Cached { seconds: 0.4 },
            LearnedReport::Kept,
        ] {
            let (app, state) = window(with.clone(), &store);
            land_develop(&app, &state, learned, FillReport::default());
            assert!(offered(&state));
        }

        // Not after a develop without the denoiser, nor in a batch run,
        // nor over another sheet.
        let (app, state) = window(with.clone(), &store);
        land_develop(&app, &state, LearnedReport::Off, FillReport::default());
        assert!(state.borrow().sheets.fetch.is_none());
        state.borrow_mut().window.batch = true;
        land_develop(&app, &state, ran(), FillReport::default());
        assert!(state.borrow().sheets.fetch.is_none());
        state.borrow_mut().window.batch = false;
        state.borrow_mut().sheets.fetch = Some(Fetch::Lenses);
        land_develop(&app, &state, ran(), FillReport::default());
        assert_eq!(state.borrow().sheets.fetch, Some(Fetch::Lenses));
        state.borrow_mut().sheets.fetch = None;

        // That sheet answered, the next develop offers it, though the
        // denoiser's answer was kept from the one before: its size,
        // host, and license first, and nothing sent.
        land_develop(&app, &state, LearnedReport::Kept, FillReport::default());
        assert!(offered(&state));
        assert!(app.get_fetch_open());
        assert_eq!(app.get_fetch_title(), "Download OpenVINO for the NPU?");
        assert_eq!(app.get_fetch_no(), "Not now");
        let text = app.get_fetch_text().to_string();
        assert!(
            text.starts_with("The learned denoiser can run on this machine's NPU"),
            "{text}"
        );
        assert!(
            text.contains(
                "OpenVINO Execution Provider 1.9.0 by Intel runs it there: 78 MB from \
                 files.pythonhosted.org, 34 MB kept.\nLicense: MIT \
                 (https://pypi.org/project/onnxruntime-ep-openvino/1.9.0/)."
            ),
            "{text}"
        );
        assert!(sent(&state).is_empty(), "nothing before the answer");

        // Download: fetched as Download all fetches it.
        app.invoke_fetch_answered(true);
        assert_eq!(sent(&state), vec![npu.id]);
        assert!(state.borrow().sheets.fetching);
        assert_eq!(
            app.get_status(),
            "downloading OpenVINO Execution Provider 1.9.0 by Intel"
        );
        show(&mut state.borrow_mut(), &app);
        let status = |app: &App| {
            lines(app)
                .into_iter()
                .find(|l| l.name.as_str() == "OpenVINO Execution Provider 1.9.0 by Intel")
                .map(|l| l.status.to_string())
        };
        assert_eq!(status(&app).as_deref(), Some("downloading 0%"));
        deliver(
            &app,
            Outcome::Fetching {
                name: npu.name,
                file: npu.archive.name,
                done: npu.archive.bytes / 4,
                total: npu.archive.bytes,
            },
        );
        assert_eq!(status(&app).as_deref(), Some("downloading 25%"));
        // Not offered again while it comes.
        land_develop(&app, &state, ran(), FillReport::default());
        assert!(state.borrow().sheets.fetch.is_none());
        deliver(&app, Outcome::RuntimeFetched { runtime: npu });
        assert!(!state.borrow().sheets.fetching);
        let toasts = state.borrow().window.toasts.texts();
        assert_eq!(
            toasts.last().map(String::as_str),
            Some("OpenVINO Execution Provider 1.9.0 by Intel is ready")
        );
        drop(state);

        // Not now: the denoiser stays where it ran, said, and the offer
        // is not made again this session.
        let (app, state) = window(with, &store);
        land_develop(&app, &state, ran(), FillReport::default());
        assert!(offered(&state));
        app.invoke_fetch_answered(false);
        assert!(sent(&state).is_empty());
        assert_eq!(
            app.get_status(),
            "without OpenVINO the learned denoiser stays on the GPU"
        );
        land_develop(&app, &state, ran(), FillReport::default());
        assert!(state.borrow().sheets.fetch.is_none(), "once a session");
        crate::testing::remove_scratch(state, store.root());
    }

    /// The offer is made once, As needed its default; answered, it is
    /// not made again. Now fetches what Fetch all does.
    #[test]
    fn the_first_launch_offer_is_made_once_and_now_fetches_the_set() {
        let store = store("offer", &[]);
        let (app, state) = window(cpu(), &store);
        assert!(offer_once(&mut state.borrow_mut(), &app));
        assert!(app.get_fetch_open());
        assert_eq!(app.get_fetch_title(), "Download every model now?");
        assert_eq!(app.get_fetch_yes(), "Now");
        assert_eq!(app.get_fetch_no(), "As needed");
        assert!(app.get_fetch_no_default(), "As needed is the default");
        let text = app.get_fetch_text().to_string();
        assert!(
            text.contains("2 skipped here: needs a GPU with WebGPU."),
            "{text}"
        );
        assert!(text.contains("huggingface.co"), "{text}");
        let note = app.get_fetch_note().to_string();
        assert!(
            note.starts_with("Licenses: MIT, Apache-2.0, SAM License"),
            "{note}"
        );
        assert!(!note.contains("RAIL"), "no remove on this machine: {note}");
        // Not twice in a launch.
        app.set_fetch_open(false);
        state.borrow_mut().sheets.fetch = None;
        assert!(!offer_once(&mut state.borrow_mut(), &app));

        // Escape is As needed: nothing fetched, and never asked again.
        let (app, state) = window(cpu(), &store);
        assert!(offer_once(&mut state.borrow_mut(), &app));
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(!app.get_fetch_open());
        {
            let st = state.borrow();
            assert!(st.sheets.models.asked);
            assert!(st.sheets.models.sent.is_empty());
            assert!(!st.sheets.fetching);
        }
        assert_eq!(
            app.get_status(),
            "each model comes the first time it is used"
        );
        assert_eq!(
            app.get_fetch_yes(),
            "Download",
            "the sheet's own words back"
        );
        state.borrow_mut().sheets.models.asked_now = false;
        assert!(!offer_once(&mut state.borrow_mut(), &app));

        // Now fetches the same set as Fetch all.
        let (app, state) = window(cpu(), &store);
        assert!(offer_once(&mut state.borrow_mut(), &app));
        app.invoke_fetch_answered(true);
        let now = queued(&state);
        let (app2, state2) = window(cpu(), &store);
        app2.invoke_models_fetch_all();
        assert_eq!(now, queued(&state2));
        assert!(!now.is_empty());
        drop((app, app2, state2));
        crate::testing::remove_scratch(state, store.root());
    }

    /// Never in a batch run or a scripted one, never with nothing left
    /// that runs here, never with another sheet up, and never before
    /// the machine is known.
    #[test]
    fn the_offer_waits_and_is_not_made_for_nothing() {
        let everything: Vec<&Model> = MODELS.iter().collect();
        let full = store("full", &everything);
        let (app, state) = window(cpu(), &full);
        assert!(!offer_once(&mut state.borrow_mut(), &app));
        assert!(!state.borrow().sheets.models.asked_now);
        let empty = store("busy", &[]);
        let (app, state2) = window(cpu(), &empty);
        let attempt = |st: &crate::Shared| offer_once(&mut st.borrow_mut(), &app);
        state2.borrow_mut().sheets.fetching = true;
        assert!(!attempt(&state2));
        state2.borrow_mut().sheets.fetching = false;
        state2.borrow_mut().launch.scripted = true;
        assert!(!attempt(&state2));
        state2.borrow_mut().launch.scripted = false;
        state2.borrow_mut().window.batch = true;
        assert!(!attempt(&state2));
        state2.borrow_mut().window.batch = false;
        state2.borrow_mut().sheets.models.here = None;
        assert!(!attempt(&state2));
        assert!(state2.borrow().sheets.models.probing, "the probe asked for");
        state2.borrow_mut().sheets.models.here = Some(cpu());
        assert!(attempt(&state2));
        crate::testing::remove_scratch(state, full.root());
        crate::testing::remove_scratch(state2, empty.root());
    }

    /// With no store, nothing is probed and the lines do not wait on
    /// it: not fetched, and the note says why.
    #[test]
    fn with_no_store_the_lines_say_not_fetched() {
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        show(&mut state.borrow_mut(), &app);
        assert!(!state.borrow().sheets.models.probing);
        assert!(lines(&app).iter().all(|l| l.status == "not downloaded"));
        assert_eq!(
            app.get_models_note(),
            "No cache folder, so nothing can be downloaded."
        );
        assert!(!app.get_models_fetch_enabled());
    }

    /// A model's download is a row on the jobs list: it moves by
    /// percent, has no Stop, and ends with its line, failed red.
    #[test]
    fn a_download_is_a_row_on_the_jobs_list() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut st = state.borrow_mut();
        sheet_fetch(&mut st, &app, &SKY);
        let row = |app: &App| app.get_jobs().row_data(0).expect("a row");
        assert_eq!(row(&app).phase, "running");
        assert!(!row(&app).can_stop);
        // On the list as soon as it is asked for, turning until its
        // first bytes.
        assert_eq!(row(&app).progress, -1.0);
        assert_eq!(app.get_jobs_share(), -1.0);
        let file = SKY.files[0].name;
        progress(
            &mut st,
            &app,
            SKY.name,
            file,
            SKY.files[0].bytes / 2,
            SKY.files[0].bytes,
        );
        assert!(row(&app).progress > 0.0, "{}", row(&app).progress);
        assert!(row(&app).line.ends_with('%'), "{}", row(&app).line);
        landed(&mut st, &app, SKY.id, Some("no network"));
        assert_eq!(row(&app).phase, "failed");
        assert!(app.get_jobs_failed());
        assert!(row(&app).line.contains("no network"), "{}", row(&app).line);
    }

    /// A download that fails before its first bytes ends failed on the
    /// list all the same, with why.
    #[test]
    fn a_download_failed_before_any_bytes_ends_failed() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut st = state.borrow_mut();
        sheet_fetch(&mut st, &app, &SKY);
        landed(&mut st, &app, SKY.id, Some("no network"));
        let row = app.get_jobs().row_data(0).expect("a row");
        assert_eq!(row.phase, "failed");
        assert!(row.can_dismiss);
        assert!(row.line.contains("no network"), "{}", row.line);
        assert_eq!(app.get_jobs_running(), 0);
    }

    fn lens_offer_is_up(state: &crate::Shared, app: &App) -> bool {
        app.get_fetch_open() && state.borrow().sheets.fetch == Some(Fetch::Lenses)
    }

    /// The LENS panel's Download with the sheet free opens the offer
    /// at once, as it always did, and leaves nothing waiting.
    #[test]
    fn the_lens_button_with_the_sheet_free_opens_the_offer() {
        let store = store("lens-free", &[]);
        let (app, state) = window(cpu(), &store);
        app.invoke_fetch_lenses();
        assert!(lens_offer_is_up(&state, &app));
        assert!(!state.borrow().sheets.lenses_wanted);
        crate::testing::remove_scratch(state, store.root());
    }

    /// Pressed while a model download is in hand, the button opens
    /// nothing then; the offer opens when that download lands, or
    /// fails, before the queue's next fetch, which goes on after it.
    #[test]
    fn the_lens_button_during_a_download_opens_its_offer_when_it_ends() {
        let store = store("lens-busy", &[]);
        for fails in [false, true] {
            let (app, state) = window(cpu(), &store);
            app.invoke_models_fetch_all();
            let first = state.borrow().sheets.models.coming.unwrap().0;
            assert_eq!(sent(&state).len(), 1);
            app.invoke_fetch_lenses();
            assert!(!app.get_fetch_open(), "nothing opens meanwhile");
            assert!(state.borrow().sheets.fetch.is_none());
            if fails {
                deliver(
                    &app,
                    Outcome::FetchFailed {
                        id: first.id,
                        name: first.name,
                        message: "offline".into(),
                    },
                );
            } else {
                put(&store, first);
                deliver(&app, Outcome::Fetched { model: first });
            }
            assert!(lens_offer_is_up(&state, &app), "fails: {fails}");
            assert_eq!(sent(&state).len(), 1, "the queue waits for the answer");
            // Not now: the queue goes on, and the offer stays gone.
            app.invoke_fetch_answered(false);
            assert_eq!(sent(&state).len(), 2);
            assert!(!app.get_fetch_open());
            assert!(!state.borrow().sheets.lenses_wanted);
        }
        crate::testing::remove_dir_retry(store.root());
    }

    /// Pressed while another offer's question is up, the offer opens
    /// once that question is answered or dismissed, or, answered
    /// Download, when that download lands.
    #[test]
    fn the_lens_button_under_a_question_opens_its_offer_after_it() {
        let store = store("lens-question", &[]);
        let ask = |app: &App, state: &crate::Shared| {
            state.borrow_mut().sheets.fetch = Some(Fetch::Model(&SKY));
            app.set_fetch_open(true);
            app.invoke_fetch_lenses();
            assert_eq!(state.borrow().sheets.fetch, Some(Fetch::Model(&SKY)));
            assert!(state.borrow().sheets.lenses_wanted);
        };
        // Answered Not now.
        let (app, state) = window(cpu(), &store);
        ask(&app, &state);
        app.invoke_fetch_answered(false);
        assert!(lens_offer_is_up(&state, &app));
        // Dismissed with Escape.
        let (app, state) = window(cpu(), &store);
        ask(&app, &state);
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(lens_offer_is_up(&state, &app));
        // Answered Download: the offer waits for that download to land.
        let (app, state) = window(cpu(), &store);
        ask(&app, &state);
        app.invoke_fetch_answered(true);
        assert!(state.borrow().sheets.fetching);
        assert!(!lens_offer_is_up(&state, &app));
        put(&store, &SKY);
        deliver(&app, Outcome::Fetched { model: &SKY });
        assert!(lens_offer_is_up(&state, &app));
        crate::testing::remove_dir_retry(store.root());
    }

    /// Two presses while busy make one offer, and once it is declined
    /// it does not come back by itself; nor does a press made while
    /// the offer is up, or one in a batch run, ever open one.
    #[test]
    fn two_presses_make_one_offer_and_a_declined_one_stays_gone() {
        let store = store("lens-twice", &[]);
        let (app, state) = window(cpu(), &store);
        state.borrow_mut().sheets.fetching = true;
        app.invoke_fetch_lenses();
        app.invoke_fetch_lenses();
        deliver(&app, Outcome::LensesFetched);
        assert!(lens_offer_is_up(&state, &app));
        // Pressed with its own offer up: no second one is kept.
        app.invoke_fetch_lenses();
        assert!(!state.borrow().sheets.lenses_wanted);
        app.invoke_fetch_answered(false);
        assert!(!app.get_fetch_open());
        assert!(state.borrow().sheets.fetch.is_none());
        // Whatever lands next leaves it declined.
        state.borrow_mut().sheets.fetching = true;
        deliver(
            &app,
            Outcome::LensesFetchFailed {
                message: "offline".into(),
            },
        );
        assert!(state.borrow().sheets.fetch.is_none());
        assert!(!app.get_fetch_open());

        // A batch run never opens it.
        state.borrow_mut().window.batch = true;
        state.borrow_mut().sheets.fetching = true;
        app.invoke_fetch_lenses();
        deliver(&app, Outcome::LensesFetched);
        assert!(state.borrow().sheets.fetch.is_none());
        assert!(!app.get_fetch_open());
        crate::testing::remove_scratch(state, store.root());
    }

    /// Pressed while a download is in hand, with Settings opened
    /// meanwhile: the offer does not open over Settings when the
    /// download lands; it opens once Settings is shut.
    #[test]
    fn the_queued_lens_offer_does_not_open_over_another_sheet() {
        let store = store("lens-over", &[]);
        let (app, state) = window(cpu(), &store);
        crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
        app.invoke_models_fetch_all();
        let first = state.borrow().sheets.models.coming.unwrap().0;
        app.invoke_fetch_lenses();
        app.set_settings_open(true);
        put(&store, first);
        deliver(&app, Outcome::Fetched { model: first });
        assert!(!app.get_fetch_open(), "not over Settings");
        assert!(state.borrow().sheets.fetch.is_none());
        assert!(state.borrow().sheets.lenses_wanted, "still wanted");
        assert_eq!(sent(&state).len(), 1, "the queue holds meanwhile");
        // Settings shut: the offer comes by itself, the queue held.
        app.set_settings_open(false);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
        slint::platform::update_timers_and_animations();
        assert!(lens_offer_is_up(&state, &app), "after Settings");
        assert!(!state.borrow().sheets.lenses_wanted);
        assert_eq!(sent(&state).len(), 1, "the queue waits for the answer");
        app.invoke_fetch_answered(false);
        assert_eq!(sent(&state).len(), 2, "then goes on");
        crate::STATE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(store.root());
    }

    /// A scratch folder under the build's own `target/tmp`.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("models-folder-{name}-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A small file in `store`'s Sky folder: something of the models'.
    fn begun(store: &Store, name: &str, bytes: &[u8]) -> PathBuf {
        let path = store.dir(&SKY).join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn kept_folder(file: &std::path::Path) -> String {
        settings::Settings::load_from(file).shared.models_folder
    }

    /// No folder chosen: the line names the cache's store, as before
    /// there was a choice, and Use default is not offered.
    #[test]
    fn the_folder_line_names_the_store_and_no_default_until_one_is_chosen() {
        let dir = scratch("line");
        let store = Store::user_in(None).unwrap();
        let (app, state) = window(cpu(), &store);
        show(&mut state.borrow_mut(), &app);
        assert_eq!(
            app.get_models_folder(),
            store.root().display().to_string().as_str()
        );
        assert!(!app.get_models_folder_chosen());
        assert!(app.get_models_folder_free());
        assert!(!app.get_models_move_offer());
        crate::testing::remove_scratch(state, &dir);
    }

    /// A folder picked while the old one holds models: the move is
    /// offered and nothing changes until it is answered. Move copies
    /// every file, keeps one already there at its size, removes the
    /// old copies, and names the folder in the settings; the store is
    /// the new folder.
    #[test]
    fn a_new_folder_takes_the_models_with_it_when_asked() {
        let dir = scratch("move");
        let file = dir.join("settings.json");
        settings::use_file(Some(file.clone()));
        let old = Store::at(dir.join("old"));
        let license = begun(&old, "LICENSE.txt", b"license");
        let weights = begun(&old, "begun.part", b"half a model");
        let new = Store::at(dir.join("new"));
        let there = begun(&new, "LICENSE.txt", b"LICENSE");
        let (app, state) = window(cpu(), &old);
        FOLDER_CHOSEN_IN_TEST.with(|c| *c.borrow_mut() = Some(Some(new.root().to_path_buf())));
        app.invoke_models_folder_choose();
        assert!(app.get_models_move_offer());
        assert_eq!(
            state.borrow().develop.store.as_ref().unwrap().root(),
            old.root()
        );
        assert!(license.is_file() && weights.is_file());
        assert_eq!(kept_folder(&file), "");

        app.invoke_models_move(true);
        assert!(!app.get_models_move_offer());
        {
            let st = state.borrow();
            let store = st.develop.store.as_ref().unwrap();
            assert_eq!(store.root(), new.root());
            assert!(store.chosen());
            assert!(!st.sheets.models.moving && !st.sheets.fetching);
        }
        assert_eq!(std::fs::read(&there).unwrap(), b"LICENSE", "kept");
        assert_eq!(
            std::fs::read(new.dir(&SKY).join("begun.part")).unwrap(),
            b"half a model"
        );
        assert!(!license.exists() && !weights.exists());
        // The model's folder goes; the old store's own folder stays.
        assert!(!old.dir(&SKY).exists() && old.root().is_dir());
        assert!(new.root().join(greycard_ai::store::MARK).is_file());
        assert_eq!(kept_folder(&file), new.root().to_string_lossy());
        assert_eq!(
            app.get_models_folder(),
            new.root().display().to_string().as_str()
        );
        assert!(app.get_models_folder_chosen());
        settings::use_file(None);
        crate::testing::remove_scratch(state, &dir);
    }

    /// Leave them: the store is the folder picked and the models stay
    /// where they were; here Use default, from a chosen folder back to
    /// the cache's, which the settings then do not name.
    #[test]
    fn declining_the_move_points_at_the_folder_and_moves_nothing() {
        let dir = scratch("decline");
        let file = dir.join("settings.json");
        settings::use_file(Some(file.clone()));
        let chosen = Store::user_in(Some(dir.join("chosen"))).unwrap();
        let license = begun(&chosen, "LICENSE.txt", b"license");
        let (app, state) = window(cpu(), &chosen);
        show(&mut state.borrow_mut(), &app);
        assert!(app.get_models_folder_chosen());
        // The cache's store is whatever this machine has: only that
        // nothing arrives in it is asked.
        let default = Store::default_user().unwrap();
        let had = default.dir(&SKY).join("LICENSE.txt").exists();
        app.invoke_models_folder_default();
        assert!(app.get_models_move_offer());
        app.invoke_models_move(false);
        {
            let st = state.borrow();
            let store = st.develop.store.as_ref().unwrap();
            assert_eq!(store.root(), default.root());
            assert!(!store.chosen());
        }
        assert!(license.is_file(), "left where it was");
        assert_eq!(default.dir(&SKY).join("LICENSE.txt").exists(), had);
        assert_eq!(kept_folder(&file), "");
        assert!(!app.get_models_folder_chosen());

        // An empty folder picked is taken at once, with nothing asked,
        // where the cache's store holds nothing; on a machine whose
        // cache has models the move is offered, and is declined here.
        let empty = dir.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        folder_picked(&mut state.borrow_mut(), &app, Some(empty.clone()));
        assert_eq!(app.get_models_move_offer(), default.holds_any());
        if app.get_models_move_offer() {
            app.invoke_models_move(false);
        }
        assert_eq!(state.borrow().develop.store.as_ref().unwrap().root(), empty);
        assert_eq!(kept_folder(&file), empty.to_string_lossy());
        settings::use_file(None);
        crate::testing::remove_scratch(state, &dir);
    }

    /// While a download runs the folder cannot be changed: the buttons
    /// wait, a pick is refused, and an offer made before it is held
    /// until the download is over, nothing moved meanwhile.
    #[test]
    fn the_folder_is_not_changed_while_a_download_runs() {
        let dir = scratch("busy");
        let old = Store::at(dir.join("old"));
        let license = begun(&old, "LICENSE.txt", b"license");
        let new = dir.join("new");
        std::fs::create_dir_all(&new).unwrap();
        let (app, state) = window(cpu(), &old);
        app.invoke_models_fetch_all();
        assert!(state.borrow().sheets.fetching);
        assert!(!app.get_models_folder_free());
        FOLDER_CHOSEN_IN_TEST.with(|c| *c.borrow_mut() = Some(Some(new.clone())));
        app.invoke_models_folder_choose();
        assert!(
            FOLDER_CHOSEN_IN_TEST
                .with(|c| c.borrow_mut().take())
                .is_some(),
            "no chooser asked"
        );
        folder_picked(&mut state.borrow_mut(), &app, Some(new.clone()));
        assert!(!app.get_models_move_offer());
        assert_eq!(
            state.borrow().develop.store.as_ref().unwrap().root(),
            old.root()
        );

        // An offer up, then a download begun from elsewhere.
        {
            let mut st = state.borrow_mut();
            st.sheets.models = FetchAll {
                here: Some(cpu()),
                ..FetchAll::default()
            };
            st.sheets.fetching = false;
        }
        folder_picked(&mut state.borrow_mut(), &app, Some(new.clone()));
        assert!(app.get_models_move_offer());
        state.borrow_mut().sheets.fetching = true;
        app.invoke_models_move(true);
        assert!(app.get_models_move_offer(), "held");
        assert!(license.is_file() && !new.join(SKY.dir()).exists());
        assert_eq!(
            state.borrow().develop.store.as_ref().unwrap().root(),
            old.root()
        );
        crate::testing::remove_scratch(state, &dir);
    }

    /// A chosen folder that is not there (a drive unplugged): the line
    /// says it cannot be found, no model is in the store, nothing can
    /// be downloaded, and the folder is never made nor the cache's
    /// used in its place.
    #[test]
    fn a_folder_not_found_says_so_and_holds_nothing() {
        let dir = scratch("unplugged");
        let gone = dir.join("drive/models");
        let store = Store::user_in(Some(gone.clone())).unwrap();
        let (app, state) = window(cpu(), &store);
        app.set_settings_category("Models".into());
        app.invoke_settings_asked();
        assert_eq!(
            app.get_models_folder(),
            format!("Cannot find {}", gone.display()).as_str()
        );
        assert!(lines(&app).iter().all(|l| l.status != "in the store"));
        assert_eq!(line(&app, &SKY).status, "not downloaded");
        assert!(!app.get_models_fetch_enabled());
        app.invoke_models_fetch_all();
        assert!(queued(&state).is_empty() && sent(&state).is_empty());
        assert_eq!(state.borrow().develop.store.as_ref().unwrap().root(), gone);
        assert!(!dir.join("drive").exists());
        crate::testing::remove_scratch(state, &dir);
    }

    /// The folder they are in by another path, here a link, or one
    /// inside it: refused, nothing offered or moved, the store as it
    /// was.
    #[cfg(unix)]
    #[test]
    fn the_same_folder_by_another_path_is_not_taken() {
        let dir = scratch("link");
        let old = Store::at(dir.join("old"));
        let license = begun(&old, "LICENSE.txt", b"license");
        let link = dir.join("link");
        std::os::unix::fs::symlink(old.root(), &link).unwrap();
        let inner = old.root().join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        let (app, state) = window(cpu(), &old);
        for to in [link, inner, dir.clone()] {
            folder_picked(&mut state.borrow_mut(), &app, Some(to.clone()));
            assert!(!app.get_models_move_offer(), "{to:?}");
            assert_eq!(
                state.borrow().develop.store.as_ref().unwrap().root(),
                old.root()
            );
        }
        assert!(license.is_file());
        crate::testing::remove_scratch(state, &dir);
    }

    /// A path that is not Unicode cannot be kept whole in the settings:
    /// refused, the store as it was.
    #[cfg(unix)]
    #[test]
    fn a_folder_whose_path_is_not_unicode_is_refused() {
        use std::os::unix::ffi::OsStrExt;
        let dir = scratch("unicode");
        let old = Store::at(dir.join("old"));
        let (app, state) = window(cpu(), &old);
        let odd = dir.join(std::ffi::OsStr::from_bytes(b"models-\xff"));
        // A disk that takes no such name (a Mac's) cannot hand one to
        // the picker either.
        if std::fs::create_dir_all(&odd).is_err() {
            crate::testing::remove_scratch(state, &dir);
            return;
        }
        folder_picked(&mut state.borrow_mut(), &app, Some(odd));
        assert_eq!(
            state.borrow().develop.store.as_ref().unwrap().root(),
            old.root()
        );
        crate::testing::remove_scratch(state, &dir);
    }

    /// A move a file of which will not copy keeps the models and the
    /// store where they were, the settings untouched, and says so on
    /// the status line; the new folder holds nothing of the move's.
    #[cfg(unix)]
    #[test]
    fn a_move_that_fails_keeps_the_old_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("failed");
        let file = dir.join("settings.json");
        settings::use_file(Some(file.clone()));
        let old = Store::at(dir.join("old"));
        let locked = begun(&old, "a.onnx", b"weights");
        let license = begun(&old, "LICENSE.txt", b"license");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::File::open(&locked).is_ok();
        let new = dir.join("new");
        std::fs::create_dir_all(&new).unwrap();
        let (app, state) = window(cpu(), &old);
        folder_picked(&mut state.borrow_mut(), &app, Some(new.clone()));
        app.invoke_models_move(true);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
        if !readable {
            assert_eq!(
                state.borrow().develop.store.as_ref().unwrap().root(),
                old.root()
            );
            assert!(!state.borrow().sheets.fetching);
            assert_eq!(app.get_status(), "some models could not be moved");
            assert_eq!(kept_folder(&file), "");
            assert!(locked.is_file() && license.is_file());
            assert!(!new.join(SKY.dir()).exists());
        }
        settings::use_file(None);
        crate::testing::remove_scratch(state, &dir);
    }

    /// The editor's start reads the folder chosen for the models before
    /// it looks for ONNX Runtime, which a CPU-only runtime may be kept
    /// in, and before any store is read.
    #[test]
    fn the_folder_is_read_before_the_runtime_is_looked_for() {
        let source = include_str!("startup.rs");
        let at = |what: &str| source.find(what).unwrap_or_else(|| panic!("{what}"));
        let follow = at(".follow_models_folder();");
        assert!(follow < at("greycard_ai::runtime::status()"));
        assert!(follow < at("greycard_ai::Store::sweep_user_in_background()"));
        assert!(follow < at("greycard_ai::Store::user().ok()"));
    }

    /// A settings file that does not keep the folder (read only, here a
    /// folder in its place): the store stays where it was, for Move and
    /// for Leave them alike, and a move takes its copies back out.
    #[test]
    fn a_folder_the_settings_do_not_keep_changes_nothing() {
        let dir = scratch("unkept");
        let file = dir.join("settings.json");
        std::fs::create_dir_all(&file).unwrap();
        settings::use_file(Some(file.clone()));
        let old = Store::at(dir.join("old"));
        let license = begun(&old, "LICENSE.txt", b"license");
        let new = dir.join("new");
        std::fs::create_dir_all(&new).unwrap();
        let (app, state) = window(cpu(), &old);
        for yes in [true, false] {
            folder_picked(&mut state.borrow_mut(), &app, Some(new.clone()));
            assert!(app.get_models_move_offer());
            app.invoke_models_move(yes);
            let st = state.borrow();
            assert_eq!(
                st.develop.store.as_ref().unwrap().root(),
                old.root(),
                "{yes}"
            );
            assert!(!st.sheets.models.moving && !st.sheets.fetching);
        }
        assert_eq!(app.get_status(), "some models could not be moved");
        assert!(license.is_file());
        assert!(!new.join(SKY.dir()).exists(), "the copies taken back out");
        assert!(!new.join(greycard_ai::store::MARK).exists(), "not marked");
        assert_eq!(
            app.get_models_folder(),
            old.root().display().to_string().as_str()
        );
        settings::use_file(None);
        crate::testing::remove_scratch(state, &dir);
    }

    /// A move that switched and could not remove an old copy (held open
    /// on Windows) says nothing on the status line, the log has it; one
    /// that did not switch says so.
    #[test]
    fn old_copies_left_behind_after_the_switch_are_only_logged() {
        let dir = scratch("left");
        let old = Store::at(dir.join("old"));
        let (app, state) = window(cpu(), &old);
        let left = greycard_ai::moving::Moved {
            switched: true,
            failed: vec![(dir.join("held.dll"), "in use".into())],
            ..Default::default()
        };
        state.borrow_mut().sheets.fetching = true;
        moved_all(&mut state.borrow_mut(), &app, &left);
        assert!(!state.borrow().sheets.fetching);
        assert_ne!(app.get_status(), "some models could not be moved");
        let unswitched = greycard_ai::moving::Moved {
            switched: false,
            ..left
        };
        moved_all(&mut state.borrow_mut(), &app, &unswitched);
        assert_eq!(app.get_status(), "some models could not be moved");
        crate::testing::remove_scratch(state, &dir);
    }

    /// A move whose thread panics still ends: its closure hears of a
    /// failed move, switched as the switch last said, so the sheet is
    /// not left moving.
    #[test]
    fn a_move_that_panics_still_ends() {
        for switched in [false, true] {
            let heard = std::sync::Arc::new(std::sync::Mutex::new(None));
            let into = heard.clone();
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let ends = MoveEnds::new(move |moved| *into.lock().unwrap() = Some(moved));
                ends.switched
                    .store(switched, std::sync::atomic::Ordering::SeqCst);
                panic!("a move gone wrong");
            }));
            assert!(ran.is_err());
            let moved = heard.lock().unwrap().take().expect("heard");
            assert_eq!(moved.switched, switched);
            assert_eq!(moved.failed.len(), 1);
        }
        // One that ends as it should hands on what it did.
        let heard = std::sync::Arc::new(std::sync::Mutex::new(None));
        let into = heard.clone();
        let mut ends = MoveEnds::new(move |moved| *into.lock().unwrap() = Some(moved));
        ends.moved = Some(greycard_ai::moving::Moved {
            copied: 3,
            switched: true,
            ..Default::default()
        });
        drop(ends);
        assert_eq!(heard.lock().unwrap().as_ref().unwrap().copied, 3);
    }

    /// The folder chosen, there but empty and unmarked (the settings
    /// edited by hand, a sync that dropped the mark), cannot be found;
    /// picked again, it is marked and found.
    #[test]
    fn the_folder_chosen_picked_again_is_marked_and_found() {
        let dir = scratch("unmarked");
        let file = dir.join("settings.json");
        settings::use_file(Some(file.clone()));
        let empty = dir.join("models");
        std::fs::create_dir_all(&empty).unwrap();
        let store = Store::user_in(Some(empty.clone())).unwrap();
        let (app, state) = window(cpu(), &store);
        show(&mut state.borrow_mut(), &app);
        assert_eq!(
            app.get_models_folder(),
            format!("Cannot find {}", empty.display()).as_str()
        );
        folder_picked(&mut state.borrow_mut(), &app, Some(empty.clone()));
        assert!(empty.join(greycard_ai::store::MARK).is_file());
        assert!(state.borrow().develop.store.as_ref().unwrap().found());
        assert_eq!(
            app.get_models_folder(),
            empty.display().to_string().as_str()
        );
        assert_eq!(kept_folder(&file), empty.to_string_lossy());
        settings::use_file(None);
        crate::testing::remove_scratch(state, &dir);
    }
}
