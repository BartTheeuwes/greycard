//! The models and the machine they run on: the providers, WebGPU,
//! the card's memory and the denoiser's record of losing it, which
//! model a learned shape needs and the step it takes for one, Core
//! ML's files and its warm, and the learned denoiser's loading.

use super::*;
use greycard_ai::denoise::CardLoad;

/// The providers this build offers on this machine, asked once they
/// are known: none while ONNX Runtime cannot be had, which is not kept,
/// as Microsoft's CPU-only runtime fetched meanwhile brings the CPU.
pub fn providers() -> &'static [Provider] {
    static PROVIDERS: std::sync::OnceLock<Vec<Provider>> = std::sync::OnceLock::new();
    if greycard_ai::runtime::status().is_err() {
        return &[];
    }
    PROVIDERS.get_or_init(Provider::available)
}

/// Whether the providers here include WebGPU, which the generative
/// remove runs on and nothing else: [`providers`], or what a test set
/// with [`set_test_webgpu`].
pub fn on_webgpu() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if let Some(on) = TEST_WEBGPU.with(|t| t.get()) {
        return on;
    }
    providers().contains(&Provider::WebGpu)
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_WEBGPU: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// [`on_webgpu`]'s answer on this thread, for a test; `None` asks the
/// providers again.
#[cfg(any(test, feature = "testing"))]
pub fn set_test_webgpu(on: Option<bool>) {
    TEST_WEBGPU.with(|t| t.set(on));
}

/// Whether the learned denoiser is on record as off this card: it lost
/// the card while it ran (`greycard_ai::runtime::denoisers_off_card`),
/// or what a test set with [`set_test_off_card`].
pub fn learned_off_card() -> bool {
    off_card_seam();
    #[cfg(any(test, feature = "testing"))]
    if let Some(off) = TEST_OFF_CARD.with(|t| t.get()) {
        return off;
    }
    greycard_ai::runtime::denoisers_off_card()
}

/// [`learned_off_card`] as this process knows it now, the record never
/// read for it (`greycard_ai::runtime::denoisers_off_card_known`): for
/// the window's thread, where the first read would load ONNX Runtime
/// and ask the adapter. The worker reads the record before its first
/// develop, and the window asks again after each.
pub fn learned_off_card_known() -> bool {
    off_card_seam();
    #[cfg(any(test, feature = "testing"))]
    if let Some(off) = TEST_OFF_CARD.with(|t| t.get()) {
        return off;
    }
    greycard_ai::runtime::denoisers_off_card_known()
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_OFF_CARD: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// In this crate's tests, the off-card checks are a test's
/// (`greycard_ai::runtime::off_card_for_tests`): none reads the user's
/// store, ONNX Runtime, or an adapter. Nothing in a binary, which runs
/// the real path; a crate built on this one opts its tests out itself.
pub(crate) fn off_card_seam() {
    #[cfg(test)]
    greycard_ai::runtime::off_card_for_tests();
}

/// Try the learned denoiser on this card again (the Noise section's Try
/// again): this card's entries taken off the record under `store_root`
/// and the denoiser let back on in this process
/// (`greycard_ai::runtime::forget_off_card`); a test's answer on this
/// thread ([`set_test_off_card`]) goes with it.
pub fn forget_learned_off_card(store_root: Option<&std::path::Path>) {
    off_card_seam();
    match store_root {
        Some(root) => {
            greycard_ai::runtime::forget_off_card(root, providers());
        }
        None => greycard_ai::runtime::let_denoisers_back_on(),
    }
    #[cfg(any(test, feature = "testing"))]
    TEST_OFF_CARD.with(|t| t.set(None));
}

/// [`learned_off_card`]'s answer on this thread, for a test; `None`
/// asks the record's again.
#[cfg(any(test, feature = "testing"))]
pub fn set_test_off_card(off: Option<bool>) {
    TEST_OFF_CARD.with(|t| t.set(off));
}

/// Whether a model on `provider` works in memory that is not the
/// machine's: only on a GPU known for a card of its own. Not where the
/// adapter's kind is not known, so that a caller about to ask the
/// machine for memory asks too much and never too little.
pub fn has_its_own_memory(provider: Provider) -> bool {
    let gpu = matches!(provider, Provider::WebGpu | Provider::Cuda);
    let unified = || {
        #[cfg(any(test, feature = "testing"))]
        if let Some(on) = TEST_UNIFIED.with(|t| t.get()) {
            return Some(on);
        }
        greycard_ai::runtime::webgpu_unified()
    };
    gpu && apart(unified(), cfg!(target_os = "macos"))
}

/// [`has_its_own_memory`] for a GPU, from whether its adapter is known
/// to share the machine's memory. A Mac's always counts as shared.
fn apart(unified: Option<bool>, mac: bool) -> bool {
    !mac && unified == Some(false)
}

/// Whether the GPU the models run on shares the machine's memory
/// (`runtime::webgpu_unified`), false when it is not known.
pub fn unified() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if let Some(on) = TEST_UNIFIED.with(|t| t.get()) {
        return on;
    }
    greycard_ai::runtime::webgpu_unified().unwrap_or(false)
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_UNIFIED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// [`unified`]'s answer on this thread, for a test; `None` asks the
/// adapter.
#[cfg(any(test, feature = "testing"))]
pub fn set_test_unified(on: Option<bool>) {
    TEST_UNIFIED.with(|t| t.set(on));
}

/// The bytes of the card the generative remove would run on, where it
/// is a card of its own whose memory is known
/// (`runtime::webgpu_memory`): none on unified memory, which keeps its
/// own bounds (§421), without WebGPU, on a CPU adapter or one of no
/// known type, or where the backend will not say; and none until the
/// adapter has been asked for elsewhere (the models probe, a model's
/// load), so the window's thread never waits on its probe: not known is
/// not short. In a test, what it set with [`set_test_card`], else none,
/// never the machine's own card.
pub fn card_memory() -> Option<u64> {
    #[cfg(any(test, feature = "testing"))]
    return TEST_CARD.with(|t| t.get()).flatten();
    #[allow(unreachable_code)]
    if !on_webgpu() {
        return None;
    }
    greycard_ai::runtime::webgpu_card_memory_if_probed()
}

/// [`card_memory`] for a thread that may wait on the adapter's probe
/// (the worker's): asked, not only read once asked elsewhere, so the
/// first removal of a launch, or of a headless export that never
/// probes, is said for the card it is.
pub(super) fn card_memory_probed() -> Option<u64> {
    if !on_webgpu() {
        return None;
    }
    greycard_ai::runtime::webgpu_card_memory()
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_CARD: std::cell::Cell<Option<Option<u64>>> = const { std::cell::Cell::new(None) };
}

/// [`card_memory`]'s answer on this thread, for a test; `None` is
/// none.
#[cfg(any(test, feature = "testing"))]
pub fn set_test_card(card: Option<Option<u64>>) {
    TEST_CARD.with(|t| t.set(card));
}

/// Whether the Subject original is on record as having failed on
/// WebGPU, for the adapter and build this launch would use — asked,
/// and cached, once: the first call opens a `wgpu::Instance` and
/// blocks on `request_adapter` to name it, and every one after reads
/// and parses `providers.json`, neither of which belongs on the
/// render path, where a Subject want still waiting asks this every
/// frame. The record cannot change under a launch already up:
/// `runtime::open` is its only writer, and it never turns a WebGPU
/// failure for this file back into a success mid-launch.
pub fn subject_original_failed_on_webgpu(store: &Store) -> bool {
    static CACHED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHED.get_or_init(|| greycard_ai::subject::original_failed_on_webgpu(store, providers()))
}

/// The model a shape needs, if any. For Subject that depends on the
/// providers, on what `store` already has, on which models cannot be
/// had this session (`unavailable`: declined, or their fetch failed),
/// and on whether the original is on record as having failed on
/// WebGPU (`greycard_ai::subject::model_for`); so the store the worker
/// loads from is the one to pass.
pub fn model_for(
    shape: &Shape,
    store: Option<&Store>,
    unavailable: &[&str],
) -> Option<&'static Model> {
    model_with(
        shape,
        |m| store.is_some_and(|s| s.have(m)),
        providers(),
        unavailable,
        |_| store.is_some_and(subject_original_failed_on_webgpu),
    )
}

/// `model_for` with what the store has, the providers, and whether the
/// original is on record as failing on WebGPU, given rather than read
/// from a real store: for a test.
pub fn model_with(
    shape: &Shape,
    have: impl Fn(&Model) -> bool,
    providers: &[Provider],
    unavailable: &[&str],
    original_failed_on_webgpu: impl Fn(&Model) -> bool,
) -> Option<&'static Model> {
    match shape {
        // A Background runs the same Subject model and takes one
        // minus its matte; it waits on, and is offered, the same file.
        Shape::Subject { .. } | Shape::Background { .. } => Some(greycard_ai::subject::pick(
            providers.contains(&Provider::WebGpu),
            have,
            |m| unavailable.contains(&m.id),
            original_failed_on_webgpu,
        )),
        Shape::Sky { .. } => Some(sky_model(have, unavailable)),
        // The sky's prior alone: its labels are the outline.
        Shape::Landscape { .. } if !shape.is_unknown() => Some(&SKY),
        Shape::Object { .. } => Some(&SAM),
        Shape::Part { .. } => Some(&SAM3),
        // The frame's depth map: made by the worker's own path, not a
        // learned raster's, but its model is waited on, offered, and
        // its runtime offered first, as theirs are.
        Shape::Depth { .. } => Some(&greycard_ai::DEPTH),
        _ => None,
    }
}

/// What to do for a learned shape wanted: ask the worker for it, offer
/// its model, or wait (the sheet is busy, or every model it could use
/// was declined).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Ask(&'static greycard_ai::Model),
    /// A model to offer, and whether it is the Subject rewrite offered
    /// in place of an original already in the store — a card that
    /// original falls back to the CPU on — rather than a first-ever
    /// Subject offer, which the sheet's note reads differently.
    Offer(&'static greycard_ai::Model, bool),
    Wait,
}

/// The step for `shape`, given what the store has, the providers, the
/// models declined this session, those whose fetch failed, whether the
/// sheet is free for an offer, and whether the Subject original is on
/// record as having failed on WebGPU. A Subject whose WebGPU file was
/// declined or could not be fetched is offered the original. A model
/// whose fetch failed is not offered again this session, as one
/// declined is not: offline, the sheet would come straight back.
pub fn step(
    shape: &Shape,
    have: impl Fn(&greycard_ai::Model) -> bool + Copy,
    providers: &[greycard_ai::Provider],
    declined: &[&'static str],
    failed: &[&'static str],
    sheet_free: bool,
    original_failed_on_webgpu: impl Fn(&greycard_ai::Model) -> bool,
) -> Option<Step> {
    let unavailable: Vec<&str> = declined.iter().chain(failed).copied().collect();
    let model = model_with(
        shape,
        have,
        providers,
        &unavailable,
        original_failed_on_webgpu,
    )?;
    Some(if have(model) {
        Step::Ask(model)
    } else if sheet_free && !declined.contains(&model.id) && !failed.contains(&model.id) {
        // The store already has the Subject original: this offer is
        // the rewrite standing in for it, not the first Subject offer.
        Step::Offer(
            model,
            model.id == greycard_ai::SUBJECT_WEBGPU.id && have(&greycard_ai::SUBJECT),
        )
    } else if matches!(shape, Shape::Subject { .. } | Shape::Background { .. })
        && have(&greycard_ai::SUBJECT)
    {
        // Nothing to offer right now (another sheet is up, a fetch is
        // running, or this model was already declined or failed this
        // session), but the store's own original runs: use it rather
        // than wait on an offer that is not coming this round. A
        // Background wants exactly what a Subject want does — the
        // same model, the same fallback — so it is treated as one
        // here too. For either want alone: an Object or a Sky asked
        // for with the Subject model would load the wrong file.
        Step::Ask(&greycard_ai::SUBJECT)
    } else {
        Step::Wait
    })
}

/// The Subject model to offer beside a Whole person or an Object being
/// asked for: its edge is Subject's matte (`takes_subject_edge`), but
/// its own run never waits on it. `may_offer`: the sheet is free, the
/// shape was just asked for from the People menu or clicked (not loaded
/// or pasted), and the edge offer was not declined this session. None
/// for any other shape, without `may_offer`, with either Subject file in
/// the store, or with the file `step` would pick for a Subject declined
/// or failed to fetch this session.
pub fn edge_offer(
    shape: &Shape,
    have: impl Fn(&greycard_ai::Model) -> bool + Copy,
    providers: &[greycard_ai::Provider],
    declined: &[&'static str],
    failed: &[&'static str],
    may_offer: bool,
    original_failed_on_webgpu: impl Fn(&greycard_ai::Model) -> bool,
) -> Option<&'static greycard_ai::Model> {
    let sheet_free = may_offer;
    if !takes_subject_edge(shape)
        || !may_offer
        || have(&greycard_ai::SUBJECT)
        || have(&greycard_ai::SUBJECT_WEBGPU)
    {
        return None;
    }
    match step(
        &Shape::Subject { fine: false },
        have,
        providers,
        declined,
        failed,
        sheet_free,
        original_failed_on_webgpu,
    )? {
        Step::Offer(model, _) => Some(model),
        _ => None,
    }
}

/// The model a run with nobody to offer a fetch to uses for `shape`:
/// the file [`step`] asks for with the session's `declined` and no
/// sheet free, so an export and the window pick the same; else the one
/// [`model_for`] names, for the report of what the frame went without.
pub fn unattended(
    shape: &Shape,
    store: Option<&Store>,
    declined: &[&'static str],
) -> Option<&'static Model> {
    unattended_with(
        shape,
        |m| store.is_some_and(|s| s.have(m)),
        providers(),
        declined,
        |_| store.is_some_and(subject_original_failed_on_webgpu),
    )
}

/// [`unattended`] with what the store has, the providers, and whether
/// the original is on record as failing on WebGPU given rather than
/// read from a real store: for a test.
pub fn unattended_with(
    shape: &Shape,
    have: impl Fn(&Model) -> bool + Copy,
    providers: &[Provider],
    declined: &[&'static str],
    original_failed_on_webgpu: impl Fn(&Model) -> bool + Copy,
) -> Option<&'static Model> {
    match step(
        shape,
        have,
        providers,
        declined,
        &[],
        false,
        original_failed_on_webgpu,
    )? {
        Step::Ask(model) => Some(model),
        Step::Offer(..) | Step::Wait => {
            model_with(shape, have, providers, declined, original_failed_on_webgpu)
        }
    }
}

/// The model a Sky shape waits on: the prior first, then SAM for the
/// outline; with both in the store, the prior (asked for by name, the
/// worker loads SAM beside it). SAM declined or not to be fetched this
/// session leaves the prior alone, whose own labels are then the
/// outline: a coarser sky, never a false one, since the gate is the
/// prior's.
fn sky_model(have: impl Fn(&Model) -> bool, unavailable: &[&str]) -> &'static Model {
    if have(&SKY) && !have(&SAM) && !unavailable.contains(&SAM.id) {
        &SAM
    } else {
        &SKY
    }
}

/// Fetch `model`'s file for Core ML in the background where it has one
/// the store lacks. A Mac that had a denoiser tier before its fp16 file
/// was published gets it with no sheet, the tier's license having been
/// shown when the tier came, from the same place under the same
/// license; [`Ai::denoiser`] loads the tier again once it is here. The
/// depth model's comes the same way, its session loaded again once the
/// file is here (`Ai::depth_fp16_arrived`).
/// Asked at every develop while the tier waits for it, so it starts at
/// most one fetch a tier at a time, leaves a file another thread is
/// fetching to that one, and gives up on a tier for the process only
/// once a fetch of its own has failed.
pub(super) fn fetch_core_ml_quietly(store: &Store, model: &'static Model) {
    // The tiers being fetched here, and those whose fetch failed.
    static STATE: std::sync::Mutex<(Vec<&'static str>, Vec<&'static str>)> =
        std::sync::Mutex::new((Vec::new(), Vec::new()));
    let state = || STATE.lock().unwrap_or_else(|e| e.into_inner());
    if greycard_ai::registry::core_ml_file(model).is_none() || store.core_ml_path(model).is_some() {
        return;
    }
    {
        let mut s = state();
        if s.0.contains(&model.id) || s.1.contains(&model.id) {
            return;
        }
        s.0.push(model.id);
    }
    /// Takes the tier off the list under way however its fetch ends.
    struct Done(&'static str, bool);
    impl Drop for Done {
        fn drop(&mut self) {
            let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
            s.0.retain(|id| *id != self.0);
            // A panic is a failure too, or one that always happens
            // would start a thread at every develop.
            if self.1 || std::thread::panicking() {
                s.1.push(self.0);
            }
        }
    }
    let store = store.clone();
    let spawned = std::thread::Builder::new()
        .name("core-ml-fetch".into())
        .spawn(move || {
            let mut done = Done(model.id, false);
            let result = store.fetch_core_ml(model, |_| {});
            match (result, store.core_ml_path(model).is_some()) {
                (_, true) => log::info!(
                    "{}: its file for Core ML arrived; the tier loads it at its next develop",
                    model.name
                ),
                (Err(e), false) => {
                    log::info!("{}: its file for Core ML did not arrive: {e}", model.name);
                    done.1 = true;
                }
                // Another thread has it under way; asked again later.
                (Ok(()), false) => {}
            }
        });
    if let Err(e) = spawned {
        state().0.retain(|id| *id != model.id);
        log::info!(
            "{}: no thread to fetch its file for Core ML: {e}",
            model.name
        );
    }
}

/// Said in the log, once a process, where the denoiser would be offered
/// this machine's NPU on `providers` but the store lacks Intel's
/// provider for it (`greycard_ai::npu::wanted`): the denoiser runs
/// without it until it is downloaded. It is never fetched unasked, its
/// license not having been shown: the window offers it after a develop
/// the denoiser answered, and Download all and `greycard models --fetch
/// npu` take it.
fn say_npu_wanted(store: &Store, providers: &[Provider]) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SAID: AtomicBool = AtomicBool::new(false);
    if SAID.load(Ordering::Relaxed)
        || !greycard_ai::denoise::npu_on_offer(providers)
        || greycard_ai::npu::wanted(store).is_none()
    {
        return;
    }
    if !SAID.swap(true, Ordering::Relaxed) {
        tracing::info!(
            "an Intel NPU is here, but not Intel's provider for it: the denoiser runs without it \
             until the provider is downloaded (offered in the window, or `greycard models --fetch \
             npu`)"
        );
    }
}

/// Why the learned denoiser is not to be had.
#[derive(Debug)]
pub enum NoDenoiser {
    /// Its model is not in the store.
    Missing,
    /// It would not load.
    Failed(String),
    /// The card is short of the memory to load it.
    Short(CardShort),
}

/// The models Core ML has loaded in this process, Sky and the
/// denoiser's tiers, by id: their compile is in the cache, and
/// [`warm_core_ml`] has nothing to do for them.
static CORE_ML_LOADED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

pub(super) fn core_ml_loaded(id: &'static str) {
    let mut loaded = CORE_ML_LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if !loaded.contains(&id) {
        loaded.push(id);
    }
}

/// Core ML's compile of `model` made now, on a Mac, so the model's
/// first use is as quick as its second: Core ML compiles a graph at a
/// session's first load and keeps the compile in the user's cache.
/// Only the models Core ML runs, Sky and the denoiser's tiers (the
/// others stay off it, `Provider::without_core_ml`); a tier's fp16
/// file, which Core ML opens in its place, is fetched first. One warm
/// at a time, so four models landing do not compile at once, and none
/// for a model already loaded in this process, the worker's or a warm
/// before. Anywhere else, or without Core ML on offer, nothing (a
/// tier's fp16 file still comes, `fetch_core_ml_quietly`). Blocks for
/// the load, so for a thread of its own. A failure is logged and costs
/// nothing: the first use compiles, as it did.
pub fn warm_core_ml(store: &Store, model: &'static Model) {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if !cfg!(target_os = "macos") || !providers().contains(&Provider::CoreMl) {
        return;
    }
    let tier = greycard_ai::tier_of(model).is_some();
    if model.id != SKY.id && !tier {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if CORE_ML_LOADED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&model.id)
    {
        log::info!("{}: loaded already; no compile to make ahead", model.name);
        return;
    }
    let started = Instant::now();
    let loaded = if tier {
        if greycard_ai::registry::core_ml_file(model).is_some()
            && !greycard_ai::denoise::fp32_refused()
            && let Err(e) = store.fetch_core_ml(model, |_| {})
        {
            log::info!("{}: its file for Core ML did not arrive: {e}", model.name);
        }
        off_card_seam();
        Denoiser::from_store(store, model, providers())
            .map(|_| ())
            .map_err(|e| e.to_string())
    } else {
        Sky::load(store, providers())
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    match loaded {
        Ok(()) => {
            core_ml_loaded(model.id);
            log::info!(
                "{}: Core ML's compile made ahead, {:.1} s",
                model.name,
                started.elapsed().as_secs_f64()
            );
        }
        Err(e) => log::info!("{}: no compile made ahead: {e}", model.name),
    }
}

impl Ai {
    /// Whether the learned denoiser `model` is there to be loaded: the
    /// runtime and the model in the store. Asked without loading it, so
    /// a develop that keeps the network's answer never pays for a load.
    pub fn denoiser_there(&self, model: &'static Model) -> Result<(), NoDenoiser> {
        #[cfg(any(test, feature = "testing"))]
        if self.denoiser_by_test.is_some() {
            return Ok(());
        }
        // Any tier on a card a learned denoiser lost: not run there, nor
        // fetched for it. A merge made again declines on it up front.
        if learned_off_card() {
            return Err(NoDenoiser::Failed(crate::stages::OFF_CARD.to_string()));
        }
        // No runtime here: fetching the model would not help. A test's
        // load needs none.
        #[cfg(any(test, feature = "testing"))]
        let off = greycard_ai::denoise::loads_by_test().is_none();
        #[cfg(not(any(test, feature = "testing")))]
        let off = true;
        if off {
            greycard_ai::runtime::status().map_err(|why| NoDenoiser::Failed(why.to_string()))?;
        }
        let store = self.store.as_ref().ok_or(NoDenoiser::Missing)?;
        if !store.have(model) {
            return Err(NoDenoiser::Missing);
        }
        Ok(())
    }

    /// The learned denoiser `model`, loaded the first time it is asked
    /// for, once the card has the room ([`Ai::denoise_load_room`]);
    /// another tier replaces the one loaded.
    pub fn denoiser(&mut self, model: &'static Model) -> Result<&mut Denoiser, NoDenoiser> {
        self.denoiser_there(model)?;
        // The open frame's from here on, whoever loaded it.
        if !self.takes_nothing {
            self.denoiser_ahead = false;
        }
        let store = self.store.clone().ok_or(NoDenoiser::Missing)?;
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        // Loaded without its fp16 file, which has come since (from the
        // sheet's fetch, or the background one): loaded again, once.
        let arrived = self.awaiting_fp16 == Some(model.id) && store.core_ml_path(model).is_some();
        if arrived {
            tracing::info!("{}: its file for Core ML is here; loading it", model.name);
        }
        // Loaded without the NPU, whose provider has come since (the
        // window's offer, or Download all): loaded again, once, and the
        // NPU timed.
        let npu_arrived = self.denoiser.as_ref().is_some_and(|(id, d)| {
            *id == model.id
                && !d.npu_offered()
                && greycard_ai::denoise::npu_offered_from(&store, &self.providers)
        });
        if npu_arrived {
            tracing::info!(
                "{}: Intel's provider for the NPU is here; loading it",
                model.name
            );
        }
        if arrived || npu_arrived || self.denoiser.as_ref().is_none_or(|(id, _)| *id != model.id) {
            self.denoiser = None;
            self.awaiting_fp16 = None;
            #[cfg(any(test, feature = "testing"))]
            if let Some(load) = &self.denoiser_by_test {
                let denoiser = load();
                self.denoiser_tiling = Some((model.id, denoiser.tiling(), denoiser.runs()));
                return Ok(&mut self.denoiser.insert((model.id, denoiser)).1);
            }
            let card = self.denoise_load_room(model).map_err(NoDenoiser::Short)?;
            // Asked before the load, which asks for itself: a file that
            // lands while the tier loads is then still awaited, and the
            // tier loads again at the next develop.
            let had = store.core_ml_path(model).is_some();
            off_card_seam();
            let mut loaded = Denoiser::from_store_on(&store, model, &self.providers, card);
            // The NPU alone would not load it: the card's turn, as it
            // has the room.
            if loaded.is_err() && card == CardLoad::Without {
                self.denoise_small_load_room(model)
                    .map_err(NoDenoiser::Short)?;
                let small = CardLoad::Small;
                loaded = Denoiser::from_store_on(&store, model, &self.providers, small);
            }
            let denoiser = loaded.map_err(|e| NoDenoiser::Failed(e.to_string()))?;
            core_ml_loaded(model.id);
            self.denoiser_tiling = Some((model.id, denoiser.tiling(), denoiser.runs()));
            self.denoiser = Some((model.id, denoiser));
            let wants = self.providers.contains(&Provider::CoreMl)
                && greycard_ai::registry::core_ml_file(model).is_some()
                && !greycard_ai::denoise::fp32_refused()
                && !greycard_ai::denoise::fp16_off();
            if wants && !had {
                self.awaiting_fp16 = Some(model.id);
            }
        }
        if self.quiet_fetch && self.awaiting_fp16 == Some(model.id) {
            fetch_core_ml_quietly(&store, model);
        }
        say_npu_wanted(&store, &self.providers);
        Ok(&mut self
            .denoiser
            .as_mut()
            .expect("a denoiser was just loaded")
            .1)
    }

    /// The providers a model is loaded on: those offered here, asked
    /// the first time, or a test's.
    pub fn providers(&mut self) -> &[Provider] {
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        &self.providers
    }

    /// The disk cache's answer for `prepared` was read without loading
    /// `model`: its Core ML fp16 file is fetched quietly where a load
    /// would have fetched it ([`Ai::denoiser`]), so a session whose
    /// frames are all answered does not leave the file unfetched.
    pub fn denoiser_answered_unloaded(&mut self, model: &'static Model) {
        if !self.quiet_fetch {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let wants = self.providers().contains(&Provider::CoreMl)
            && !greycard_ai::denoise::fp32_refused()
            && !greycard_ai::denoise::fp16_off();
        if wants {
            fetch_core_ml_quietly(&store, model);
        }
    }

    /// Where the learned denoiser `model` runs, while it is loaded.
    pub fn denoiser_provider(&self, model: &'static Model) -> Option<Provider> {
        self.denoiser
            .as_ref()
            .filter(|(id, _)| *id == model.id)
            .map(|(_, d)| d.provider())
    }

    /// The tiling the learned denoiser `model` ran at, and what on,
    /// kept after its session is dropped: the disk cache's key, read
    /// without loading it again.
    pub fn denoiser_tiling(
        &self,
        model: &'static Model,
    ) -> Option<(greycard_ai::denoise::Tiling, greycard_ai::denoise::Runs)> {
        // A test's is known with no load, and no adapter asked for it.
        #[cfg(any(test, feature = "testing"))]
        if let (Some(at), None) = (self.tiling_by_test, self.denoiser_tiling) {
            return Some((at, greycard_ai::denoise::Runs::new(false)));
        }
        match &self.denoiser {
            Some((id, d)) if *id == model.id => Some((d.tiling(), d.runs())),
            _ => self
                .denoiser_tiling
                .filter(|(id, ..)| *id == model.id)
                .map(|(_, t, r)| (t, r)),
        }
    }
}

#[cfg(test)]
mod tests;
