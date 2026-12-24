//! The models' room on the card, per run: a removal at 1024 or 512,
//! a learned mask (or its fall to the CPU), and the denoiser's tile
//! ladder; the wait of an export or a merge, the card given back
//! across the worker's models and its lock, the sessions dropped
//! and kept, and the shorts a job takes when it ends.

use super::*;

/// How many times an export or a merge asks the card for a model it is
/// short of, and how long it waits between: three asks, ten seconds in
/// all, the card given back once before them ([`Ai::room`]); another
/// program may let the memory go. A window's job does not wait.
pub const PATIENT_TRIES: u32 = 3;
pub const PATIENT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How an export or a merge waits on a card that is short: how many
/// asks in all, how long between, and whether the export was canceled
/// meanwhile.
#[derive(Clone)]
pub struct Patience {
    pub tries: u32,
    pub wait: std::time::Duration,
    pub canceled: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Patience {
    /// `tries` asks, [`PATIENT_WAIT`] apart, never canceled: a merge's,
    /// which has no cancel of its own to look at.
    pub fn of(tries: u32) -> Self {
        Self {
            tries,
            wait: PATIENT_WAIT,
            canceled: Arc::new(|| false),
        }
    }
}

/// Held for reading by each merge running on its own thread, with a
/// learned denoiser of its own on ONNX Runtime's one WebGPU context, and
/// for writing across a give-back. That context and its buffer cache
/// have no lock of their own (only the factory that hands it out does),
/// so a session dropped while a merge's run takes from the cache would
/// race it: no give-back while a merge runs, and none can begin one
/// halfway through a drop.
#[cfg_attr(test, allow(dead_code))]
static GIVE_BACK: std::sync::RwLock<()> = std::sync::RwLock::new(());

// A unit test's merges are its own thread's, so one test's merge does
// not hold another's give-back.
#[cfg(test)]
thread_local! {
    static MERGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A merge running, while this lives ([`GIVE_BACK`]).
pub struct MergeRunning {
    #[cfg(not(test))]
    _read: std::sync::RwLockReadGuard<'static, ()>,
}

impl MergeRunning {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        #[cfg(test)]
        MERGES.with(|m| m.set(m.get() + 1));
        Self {
            #[cfg(not(test))]
            _read: merge_hold(&GIVE_BACK),
        }
    }
}

#[cfg(test)]
impl Drop for MergeRunning {
    fn drop(&mut self) {
        MERGES.with(|m| m.set(m.get() - 1));
    }
}

/// The give-back's hold, kept across the drop: none while a merge runs.
pub(super) fn give_back_lock() -> Option<Box<dyn std::any::Any>> {
    #[cfg(not(test))]
    {
        give_back_hold(&GIVE_BACK).map(|w| Box::new(w) as Box<dyn std::any::Any>)
    }
    #[cfg(test)]
    {
        (MERGES.with(|m| m.get()) == 0).then(|| Box::new(()) as Box<dyn std::any::Any>)
    }
}

/// A merge's hold on `lock`: shared, and taken whatever a panic left.
#[cfg_attr(test, allow(dead_code))]
fn merge_hold(lock: &'static std::sync::RwLock<()>) -> std::sync::RwLockReadGuard<'static, ()> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

/// A give-back's hold on `lock`: none while a merge holds it, and taken
/// whatever a panic left.
#[cfg_attr(test, allow(dead_code))]
fn give_back_hold(
    lock: &'static std::sync::RwLock<()>,
) -> Option<std::sync::RwLockWriteGuard<'static, ()>> {
    match lock.try_write() {
        Ok(w) => Some(w),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// Whether a merge runs now, for [`give_back_due`]'s answer.
fn merge_running() -> bool {
    give_back_lock().is_none()
}

/// The most the card has offered this process
/// ([`greycard_ai::runtime::webgpu_budget_most`]) against its whole
/// heap ([`offer_as_size`]); none while a test has the free figure
/// ([`set_free_by_test`]). Read after the free figure, so the reading
/// that refuses is in it.
fn card_offer_now() -> Option<u64> {
    #[cfg(any(test, feature = "testing"))]
    if FREE_BY_TEST.with(|f| f.borrow().is_some()) {
        return None;
    }
    offer_as_size(
        greycard_ai::runtime::webgpu_budget_most(),
        greycard_ai::runtime::webgpu_memory(),
    )
}

/// What the worker lets go of the card for a learned mask or a removal
/// short of it, each named with its bytes: the engine's working sets
/// that a develop makes again ([`Ai::set_card_release`]).
pub type CardRelease = Box<dyn FnMut() -> Vec<(&'static str, u64)> + Send>;

/// Told before a learned mask runs on the CPU for the card's memory
/// ([`Ai::set_on_cpu`]).
pub type OnCpu = Box<dyn Fn() + Send>;

/// The window's side of the card, lent for the open frame's removals
/// still short once the engine has let go of what it can
/// ([`Ai::set_window_card`]): the picture-sized textures the window
/// draws from, which it can do without while the removals run, drawing
/// a small stand-in of the picture meanwhile.
pub trait WindowCard: Send + Sync {
    /// Let go of them, and say what went: asked from the worker's
    /// thread, it waits for the window's answer, a bounded time. Every
    /// call is followed by one to [`WindowCard::take_back`], whatever it
    /// answered.
    fn lend(&self) -> WindowLent;
    /// Take them up again, the picture as it was or the newer one that
    /// landed meanwhile, and return once they are up, or a bounded time
    /// later: the card's next free figure is read after it.
    fn take_back(&self);
}

/// What the window let go of for a lend ([`WindowCard::lend`]), each
/// named with the bytes the card got back.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WindowLent {
    /// Put up again at the take back: the loan's.
    pub lent: Vec<(&'static str, u64)>,
    /// Let go for good (the Original's kept pictures, developed again
    /// when next shown): never back, so never the loan's.
    pub let_go: Vec<(&'static str, u64)>,
}

impl WindowLent {
    /// The lent ones alone, as a lend that let nothing go for good.
    pub fn lent(lent: Vec<(&'static str, u64)>) -> Self {
        Self {
            lent,
            let_go: Vec::new(),
        }
    }
}

/// The window's textures lent for the open frame's removals
/// ([`WindowCard::lend`]), with the bytes they gave the card: held
/// across the removals of a fill round and the rounds after it, and
/// taken up again when this goes, however they end: made, failed,
/// refused, stopped, or a panic unwinding past it.
pub struct WindowLoan {
    card: Arc<dyn WindowCard>,
    bytes: u64,
}

impl Drop for WindowLoan {
    fn drop(&mut self) {
        let started = std::time::Instant::now();
        self.card.take_back();
        tracing::info!(
            "the window's pictures taken up again, {} GiB, in {:.2} s",
            gib_said(self.bytes),
            started.elapsed().as_secs_f64()
        );
    }
}

/// Which of the learned masks' sessions were loaded on the CPU for the
/// card's memory ([`Ai::mask_room`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct CpuChosen {
    pub(super) sam: bool,
    pub(super) sam_large: bool,
    pub(super) sam3: bool,
    pub(super) subject: bool,
    pub(super) sky: bool,
}

/// What was let go for a learned mask, in words for the log: "the
/// sharpen's working set (0.8 GiB) and the local contrast's (0.9 GiB)".
fn freed_words(freed: &[(&'static str, u64)]) -> String {
    let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
    let items: Vec<String> = freed
        .iter()
        .map(|(what, bytes)| format!("{what} ({:.1} GiB)", gib(*bytes)))
        .collect();
    match items.as_slice() {
        [] => "nothing".into(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// What the log says of a learned mask's second ask of the card, after
/// the first found it short (`why`) and the engine let go of `freed`:
/// the free memory before and after, and where the mask runs.
fn second_ask_said(
    why: &str,
    freed: &[(&'static str, u64)],
    before: Option<u64>,
    after: Option<u64>,
    fits: bool,
) -> String {
    let gib = |b: Option<u64>| b.unwrap_or(0) as f64 / (1u64 << 30) as f64;
    match (fits, freed.is_empty()) {
        (true, _) => format!(
            "a learned mask: begun on the card once the engine let go of {}, {:.1} GiB free before and {:.1} after",
            freed_words(freed),
            gib(before),
            gib(after)
        ),
        (false, true) => {
            format!("{why}; nothing of the engine's to let go: the mask runs on the CPU")
        }
        (false, false) => format!(
            "{why}; the engine let go of {}, {:.1} GiB free before and {:.1} after, short still: the mask runs on the CPU",
            freed_words(freed),
            gib(before),
            gib(after)
        ),
    }
}

/// What the log says of a removal's or the learned denoiser's ask of
/// the card once the engine let go of `freed`, the ask before it short
/// (`why`): the free memory before and after, and whether it begins.
fn release_said(
    what: &str,
    why: &str,
    freed: &[(&'static str, u64)],
    before: Option<u64>,
    after: Option<u64>,
    fits: bool,
) -> String {
    let gib = |b: Option<u64>| b.unwrap_or(0) as f64 / (1u64 << 30) as f64;
    let (freed, before, after) = (freed_words(freed), gib(before), gib(after));
    if fits {
        format!(
            "{what}: begun once the engine let go of {freed}, {before:.1} GiB free before and {after:.1} after"
        )
    } else {
        format!(
            "{why}; the engine let go of {freed}, {before:.1} GiB free before and {after:.1} after, short still"
        )
    }
}

/// The one line the log says of a run that was short and had our own
/// memory given back for it ([`Ai::room`]), for a tester's report from
/// a card of their own: the need, the free memory before anything went
/// and after the last, what went (a session's bytes not known), the
/// budget the backend offers this process now with its own use counted
/// in against the card's heap, and whether it begins. Short still, who
/// holds the rest is as [`holder`] says.
pub(crate) fn given_back_said(
    what: &str,
    need: u64,
    given: &[(&'static str, Option<u64>)],
    (before, after): (Option<u64>, Option<u64>),
    (budget, card): (Option<u64>, Option<u64>),
    fits: bool,
) -> String {
    let gib =
        |b: Option<u64>| b.map_or("not known".to_string(), |b| format!("{} GiB", gib_said(b)));
    let items: Vec<String> = given
        .iter()
        .map(|(w, b)| match b {
            Some(b) => format!("{w} {} GiB", gib_said(*b)),
            None => (*w).to_string(),
        })
        .collect();
    let end = if fits {
        "begun".to_string()
    } else {
        let left = need.saturating_sub(after.unwrap_or(0));
        let by = match holder(None, need, after.unwrap_or(0), budget, card) {
            Holder::Editor => "greycard holds the rest",
            _ => "another program holds the rest, or the budget cannot say",
        };
        format!("short still by {} GiB; {by}", gib_said(left))
    };
    format!(
        "{what}: needs {} GiB; {} free before the give-back; given back: {}; {} free after; budget {} of the card's {}: {end}",
        gib_said(need),
        gib(before),
        items.join(", "),
        gib(after),
        gib(budget),
        gib(card),
    )
}

/// What the log and a refusal call the learned denoiser at `tile`.
fn what_at(tile: usize) -> String {
    format!("the learned denoiser at a tile of {tile}")
}

/// Where the learned denoiser runs, as the card has the memory for it
/// ([`Ai::denoise_room_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenoiseOn {
    /// Where it was loaded, at its own tiling.
    Card,
    /// On the card at this smaller tile.
    Tile(usize),
}

/// A model's run refused for the card's memory ([`short_of`]): an
/// export or a merge fails its item on it, where a develop stands in.
#[derive(Debug, Clone)]
pub struct CardShort(pub String);

impl std::fmt::Display for CardShort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CardShort {}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// The card's free memory as a test on this thread has it, read in
    /// turn, the last read again; `None` leaves the card asked.
    static FREE_BY_TEST: std::cell::RefCell<Option<Vec<Option<u64>>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// How many patient waits on a short card this thread has slept, for
    /// a test that counts them where each is no time at all.
    static WAITS_BY_TEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many patient waits on a short card this thread has slept.
#[cfg(test)]
pub fn waits_by_test() -> usize {
    WAITS_BY_TEST.with(|w| w.get())
}

/// Sets the card's free memory this thread's reads by [`card_free_now`]
/// get, one a read, the last again: for a test.
#[cfg(any(test, feature = "testing"))]
pub fn set_free_by_test(figures: Option<Vec<Option<u64>>>) {
    FREE_BY_TEST.with(|f| *f.borrow_mut() = figures);
}

/// The card's free memory now, and its name
/// ([`greycard_ai::runtime::webgpu_free_memory`]), or as a test has it.
pub fn card_free_now() -> Option<(u64, String)> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(next) = free_by_test() {
        return next;
    }
    let (free, _) = greycard_ai::runtime::webgpu_free_memory()?;
    let card = greycard_ai::runtime::webgpu_name().unwrap_or_else(|| "the card".into());
    Some((free, card))
}

/// The next of the free figures a test on this thread has set, if it
/// has set any.
#[cfg(any(test, feature = "testing"))]
fn free_by_test() -> Option<Option<(u64, String)>> {
    FREE_BY_TEST.with(|f| {
        let mut f = f.borrow_mut();
        let figures = f.as_mut()?;
        let next = if figures.len() > 1 {
            figures.remove(0)
        } else {
            figures.first().copied().flatten()
        };
        Some(next.map(|b| (b, "the card".into())))
    })
}

/// [`card_free_now`] once the WebGPU adapter has been asked for by
/// something else, and none before: a develop on the worker never sets
/// off the adapter's probe.
fn card_free_if_probed() -> Option<(u64, String)> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(next) = free_by_test() {
        return next;
    }
    let (free, _) = greycard_ai::runtime::webgpu_free_memory_if_probed()?;
    let card = greycard_ai::runtime::webgpu_name().unwrap_or_else(|| "the card".into());
    Some((free, card))
}

/// Whether the card has the room for a GPU op's working set of `need`
/// bytes, with [`CARD_MARGIN`] over it, as far as is known now and
/// without letting anything go: [`op_room`]'s first look, for a caller
/// deciding ahead of a walk. Yes where the free memory is not known.
pub fn op_fits(need: u64) -> bool {
    card_free_if_probed().is_none_or(|(free, _)| free >= need + CARD_MARGIN)
}

/// Why the card has not the room for a GPU op of the develop (`what`)
/// to make a working set of `need` bytes, with [`CARD_MARGIN`] over
/// it, or none when it has: asked again after `give_back` has let go
/// of the working sets the ops keep, which a develop makes again (as a
/// learned mask asks a second time, §610). Where the card's free
/// memory is not known (unified memory, a CPU adapter, an adapter not
/// yet probed) the op runs, and a card that fails it all the same
/// fails that frame's op alone.
pub fn op_room(need: u64, what: &str, give_back: impl FnOnce()) -> Option<String> {
    let (free, _) = card_free_if_probed()?;
    if free >= need + CARD_MARGIN {
        return None;
    }
    give_back();
    let (free, card) = card_free_if_probed()?;
    short_of(&card, free, need + CARD_MARGIN, what, None)
}

/// The card given back once a fill's model has run in any of `ais`,
/// the worker's models, or a UNet was opened ahead, when the card has
/// less than [`KEEP_FLOOR`] and [`CARD_MARGIN`] free with them held, or
/// at once when `force`d after a short: every ONNX Runtime session they hold
/// dropped, the UNet held between removals let go, and the host's
/// heap trimmed. ONNX Runtime's WebGPU provider keeps one context a
/// process for all its sessions, and the buffers a session lets go
/// stay in that context's cache while any other session lives: beside
/// a kept denoiser, letting a held UNet go gave none of the process's
/// 7.75 GiB back, and the denoiser's next run made 2.9 GiB more beside
/// them. With no session left the context goes, and with it
/// everything. Called on the worker between jobs, off the queue's
/// lock, never mid-walk. Not while a merge runs (its turn comes after),
/// nor where the card's free memory is not known: on unified memory
/// the models stay as they always have. True when anything was let go.
pub fn give_back_card(ais: &mut [&mut Ai], force: bool) -> bool {
    let Some(_hold) = give_back_lock() else {
        return false;
    };
    let ran = ais
        .iter_mut()
        .fold(false, |ran, ai| ai.take_fills_ran() | ran)
        | greycard_ai::remove::take_prepared();
    if !(ran || force) {
        return false;
    }
    let Some((before, card)) = ais.first().and_then(|a| a.free_memory()) else {
        return false;
    };
    // With room for the window's develop, the sessions are kept: a
    // model loaded again costs the next fill or mask seconds.
    if !force && before >= KEEP_FLOOR + CARD_MARGIN {
        tracing::info!(
            "{card}: the models' sessions kept, {:.1} GiB free",
            before as f64 / (1u64 << 30) as f64
        );
        return false;
    }
    let held = ais.iter().any(|a| a.holds_sessions());
    for ai in ais.iter_mut() {
        ai.drop_sessions();
    }
    let unet = greycard_ai::remove::let_go_unet();
    #[cfg(any(test, feature = "testing"))]
    let unet = ais
        .iter_mut()
        .fold(unet, |unet, ai| ai.let_go_unet_by_test() | unet);
    if !(held || unet) {
        return false;
    }
    greycard_ai::runtime::trim_heap();
    for ai in ais.iter_mut() {
        ai.refused.clear();
        ai.depth_card_freed();
    }
    if let Some((after, card)) = ais.first().and_then(|a| a.free_memory()) {
        tracing::info!(
            "{card}: the models' sessions let go, the card's {:.1} GiB given back",
            after.saturating_sub(before) as f64 / (1u64 << 30) as f64
        );
    }
    true
}

/// Whether [`give_back_card`] is to be asked now: a fill's model ran,
/// no merge runs, and the card's free memory is known. It reads the
/// card again and keeps the sessions while there is room. Asked under
/// the queue's lock, so the give-back itself waits until it is let go.
pub fn give_back_due(ais: &[&Ai]) -> bool {
    ais.iter().any(|a| a.fills_ran())
        && !merge_running()
        && ais.first().and_then(|a| a.free_memory()).is_some()
}

/// Whether the learned denoiser, loaded, may run at `tile` on the card
/// now, refused with why when it is short: the last word before its
/// run, after [`Ai::denoise_room_for`] has given the card back and
/// waited. Where the card's free memory is not known it may.
pub fn denoise_room(model: &Model, tile: usize) -> Result<(), CardShort> {
    let what = format!("the learned denoiser at a tile of {tile}");
    match card_free_now().and_then(|(free, card)| {
        // Read after the free figure; too small only where its least
        // tile is past the card too.
        let small = denoise_small(model, tile, card_offer_now());
        short_of(&card, free, denoise_needs_of(model, tile), &what, small)
    }) {
        Some(why) => Err(CardShort(why)),
        None => Ok(()),
    }
}

impl Ai {
    /// Whether the fill `engine` makes is held to the card's memory: a
    /// removal's; and in a test making fills with no model, one a
    /// removal would make here.
    pub(super) fn held_to_card(&self, patch: &Patch, window: Window, engine: Engine) -> bool {
        #[cfg(any(test, feature = "testing"))]
        if self.fill_by_test.is_some() {
            return matches!(
                engine_for(
                    patch.remove,
                    true,
                    &self.providers,
                    window,
                    self.depth_in(patch, window)
                ),
                Ok(Engine::Remove)
            ) && !(past_four(window) && !self.remove_holds(patch, window));
        }
        let _ = (patch, window);
        engine == Engine::Remove
    }

    /// Whether the card has the memory free a removal of `window`
    /// about to run needs ([`short_of_memory`], [`Ai::room`]): the card
    /// given back, the engine's working sets let go, and an export's
    /// waits on the way. Refused, the fill is left as the base has
    /// it and is not remembered as failed, so it is asked for again;
    /// the worker is told ([`Ai::take_fill_short`]). A removal never
    /// falls to the CPU, which takes minutes a fill, nor to LaMa, which
    /// the user did not choose. The answer is the side it runs at.
    ///
    /// A window run at 1024 runs at 512, taken down to it as one past
    /// 1024 is taken to 1024, only as the last resort: on a card that
    /// can never hold 1024, whatever is given back ([`Ai::never_holds`]);
    /// or once the full way at 1024 is gone and it is still short. For
    /// the window's fills that is the ask after the card was given back
    /// across the worker's models ([`Ai::card_given_back`]); for an
    /// export, its frame tried again or a frame of a set already short
    /// ([`Ai::set_fill_fallback`]). Until then it is refused at 1024 as
    /// it always was. Short at 512 too, it is refused at 512, the last
    /// ask. A window past 2048, which 512 would take down by more than
    /// [`greycard_ai::remove::FACTOR`], is asked at 1024 alone.
    pub(super) fn room_for_remove(
        &mut self,
        patch: &Patch,
        window: Window,
    ) -> Result<usize, NoFill> {
        use greycard_ai::remove::{FACTOR, MAX};
        const SMALL: usize = 512;
        let Some(size) = greycard_ai::remove::run_size(window.width, window.height) else {
            return Ok(MAX);
        };
        if size <= SMALL || window.width.max(window.height) > FACTOR * SMALL {
            return self.room_for_remove_at(patch, window, size).map(|()| size);
        }
        let cold = remove_needs(size, false);
        if let Some(card) = self.never_holds(cold) {
            tracing::info!(
                "fill {}: a removal at {size} needs {} GiB, past the card's {} GiB: runs at 512, the window of {}x{} taken down to it",
                patch.name(),
                gib_said(cold),
                gib_said(card),
                window.width,
                window.height
            );
            return self
                .room_for_remove_at(patch, window, SMALL)
                .map(|()| SMALL);
        }
        if !self.fill_fallback && !self.due_at_512_for(patch, window) {
            let first = self.room_for_remove_at(patch, window, size);
            if first.is_err() {
                self.short_at_1024.insert(patch.id, (patch.clone(), window));
            }
            return first.map(|()| size);
        }
        // The last resort: as they were, for a run at 512 that is no
        // refusal.
        self.due_at_512.remove(&patch.id);
        let said = (
            self.short.clone(),
            self.fill_short,
            self.short_failed,
            self.short_figures,
        );
        // Refused as it is with nothing free since, the window's ask at
        // 1024 is not made again; an export's always is.
        let free = self.free_restored();
        let hopeless = self.patience.is_none()
            && self.refused.get(&patch.id).is_some_and(|(p, w, at, ..)| {
                same_fill(p, patch) && *w == window && free.is_some_and(|f| f <= *at)
            });
        if !hopeless && self.room_for_remove_at(patch, window, size).is_ok() {
            return Ok(size);
        }
        let need = remove_needs(size, self.unet_held(patch, size));
        let at = self.free_memory().map_or(0, |(f, _)| f);
        // Refused at 512 too, its words and figures are the last ask's.
        self.room_for_remove_at(patch, window, SMALL)?;
        tracing::info!(
            "fill {}: a removal at {size} is still short, {} GiB free of the {} GiB it needs: runs at 512, the window of {}x{} taken down to it",
            patch.name(),
            gib_said(at),
            gib_said(need),
            window.width,
            window.height
        );
        (
            self.short,
            self.fill_short,
            self.short_failed,
            self.short_figures,
        ) = said;
        self.refused.remove(&patch.id);
        Ok(SMALL)
    }

    /// The card's memory, the least of a discrete card's whole
    /// ([`Ai::card_whole`]) and the most it has offered this process,
    /// where `need` is past it: a run of that need never fits, whatever
    /// is given back. Not known, none; and none where the free memory is
    /// not known (unified memory, an integrated GPU, whose adapter's
    /// figure is the driver's carve-out), which is never short.
    fn never_holds(&self, need: u64) -> Option<u64> {
        // The offer is read after a free figure, as `room` reads it.
        self.free_memory()?;
        [self.card_whole(), self.card_offer()]
            .into_iter()
            .flatten()
            .min()
            .filter(|&card| need > card)
    }

    /// Whether `patch`'s removal, refused at 1024 by the ask just made,
    /// is asked again, at 512 where 1024 is still short: a develop's
    /// round says it still to come, not refused ([`Ai::card_given_back`]).
    pub fn asks_again_at_512(&self, patch: &Patch) -> bool {
        self.short_at_1024.contains_key(&patch.id)
    }

    /// Whether `patch`'s removal in `window` is due at 512 where 1024 is
    /// still short ([`Ai::card_given_back`]).
    pub(super) fn due_at_512_for(&self, patch: &Patch, window: Window) -> bool {
        self.due_at_512
            .get(&patch.id)
            .is_some_and(|(p, w)| same_fill(p, patch) && *w == window)
    }

    /// The card was given back across the worker's models after a
    /// removal at 1024 was refused: the full way at 1024 is gone for
    /// each so refused, and each is asked again, at 512 where 1024 is
    /// still short ([`Ai::room_for_remove`]). True when any was, so
    /// the worker asks again even where nothing was given back.
    pub fn card_given_back(&mut self) -> bool {
        let any = !self.short_at_1024.is_empty();
        let refused: Vec<_> = self.short_at_1024.drain().collect();
        self.due_at_512.extend(refused);
        any
    }

    /// Whether a removal at 1024 still short of the card after its
    /// give-backs and an export's waits runs at 512 at once: on for an
    /// export's frame tried again after the card was given back, and
    /// for a frame of a set whose frame before was short, as a learned
    /// mask falls to the CPU ([`Ai::set_cpu_fallback`]); on for the
    /// window's fills asked again after the card was given back across
    /// the worker's models; off for the rest.
    pub fn set_fill_fallback(&mut self, on: bool) {
        self.fill_fallback = on;
    }

    /// [`Ai::room_for_remove`] at `size`, refused as it says.
    fn room_for_remove_at(
        &mut self,
        patch: &Patch,
        window: Window,
        size: usize,
    ) -> Result<(), NoFill> {
        let what = format!("a removal at {size}");
        let need = |ai: &Ai| remove_needs(size, ai.unet_held(patch, size));
        // A queue's UNet at the other size is kept: beside the others'
        // sessions, letting it go gives nothing back, and the queue's
        // next fill would open it again.
        let keep_unet = self.unet_held_elsewhere(patch, size);
        let refuse = |ai: &mut Ai, why: String| {
            ai.fill_short = true;
            ai.short_failed = true;
            // As the card will be once the window's pictures are back.
            let free = ai.free_restored().unwrap_or(0);
            ai.short_figures = Some((need(ai), free));
            ai.short = Some(why.clone());
            let needs = need(ai);
            let ours = ai.short_ours;
            ai.refused.insert(
                patch.id,
                (patch.clone(), window, free, needs, why.clone(), ours),
            );
            NoFill::Failed(why)
        };
        let small = move |offer| removal_small(size, offer);
        // The last of our own to let go, the window's pictures, is a
        // removal's alone.
        match self.room(&what, &need, &small, keep_unet, true, true) {
            Ok(()) => Ok(()),
            Err(why) => Err(refuse(self, why)),
        }
    }

    /// Room on the card for a learned mask's model ([`mask_needs`],
    /// [`Ai::room`]), on a machine whose models run on WebGPU: asked
    /// before its load or a cold encoder run, and the model loaded
    /// after. Short after the card is given back, a mask that may fall
    /// to the CPU ([`Ai::set_cpu_fallback`]) has the engine let go of
    /// what a develop makes again ([`Ai::set_card_release`]) and asks
    /// once more; short still, this job's masks run on the CPU
    /// ([`Ai::mask_providers`]), the worker told before the run
    /// ([`Ai::set_on_cpu`]) and after it ([`Ai::take_mask_short`]).
    /// One that may not, or one whose export was canceled, is refused,
    /// left out as for a model that failed and asked for again; the
    /// worker is told ([`Ai::take_mask_short`]).
    pub(crate) fn mask_room(&mut self, model: MaskModel) -> Result<(), String> {
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        if !self.providers.contains(&Provider::WebGpu) || self.mask_cpu {
            return Ok(());
        }
        let (short, hit_short) = (self.short.clone(), self.hit_short);
        let need = move |_: &Ai| mask_needs(model);
        let small = move |offer| too_small(mask_needs(model), offer).then_some("it");
        let Err(why) = self.room("a learned mask", &need, &small, false, false, false) else {
            self.leave_cpu();
            return Ok(());
        };
        self.mask_short = true;
        if !self.cpu_fallback || self.patience.as_ref().is_some_and(|p| (p.canceled)()) {
            self.short_failed = true;
            return Err(why);
        }
        let before = self.free_memory().map(|(b, _)| b);
        // An export's masks go to the CPU as they always did: the
        // engine's sets are let go for the denoiser and a removal alone.
        let freed = if self.patience.is_some() {
            Vec::new()
        } else {
            self.release_card()
        };
        let after = self.free_memory().map(|(b, _)| b);
        // A second read not known fits, as `room` has it.
        let fits = after.is_none_or(|b| b >= mask_needs(model));
        tracing::info!("{}", second_ask_said(&why, &freed, before, after, fits));
        // Not refused, the short is not the develop's or the export's
        // to fail on; a patient walk keeps it met, so its later frames
        // ask once.
        self.short = short;
        if fits || self.patience.is_none() {
            self.hit_short = hit_short;
        }
        if fits {
            self.mask_short = false;
            self.leave_cpu();
            return Ok(());
        }
        self.mask_cpu = true;
        // Sessions on the card the give-back left go now, so the run is
        // the CPU's whole.
        self.drop_card_masks();
        if let Some(told) = &self.on_cpu {
            told();
        }
        Ok(())
    }

    /// The card has the room for a learned mask: the masks' sessions
    /// loaded on the CPU for its memory go, so the next is the card's.
    /// A session loaded on the card since, or one on the CPU of its own
    /// accord, stays.
    fn leave_cpu(&mut self) {
        let chosen = std::mem::take(&mut self.cpu_chosen);
        let on_cpu = |p: Provider| p == Provider::Cpu;
        if chosen.sam && self.sam.as_ref().is_some_and(|s| on_cpu(s.providers().0)) {
            self.sam = None;
        }
        if chosen.sam_large
            && self
                .sam_large
                .as_ref()
                .is_some_and(|s| on_cpu(s.providers().0))
        {
            self.sam_large = None;
        }
        if chosen.sam3 && self.sam3.as_ref().is_some_and(|s| on_cpu(s.providers().0)) {
            self.sam3 = None;
        }
        if chosen.subject && self.subject.as_ref().is_some_and(|s| on_cpu(s.provider())) {
            self.subject = None;
        }
        if chosen.sky && self.sky.as_ref().is_some_and(|s| on_cpu(s.provider())) {
            self.sky = None;
        }
    }

    /// The learned masks' sessions on the card dropped, by each one's
    /// own provider: SAM's and its larger sibling's, the People model's,
    /// Subject's, and the sky model's. What they made is kept.
    fn drop_card_masks(&mut self) {
        let on_card = |p: Provider| p != Provider::Cpu;
        if self.sam.as_ref().is_some_and(|s| on_card(s.providers().0)) {
            self.sam = None;
        }
        if self
            .sam_large
            .as_ref()
            .is_some_and(|s| on_card(s.providers().0))
        {
            self.sam_large = None;
        }
        if self.sam3.as_ref().is_some_and(|s| on_card(s.providers().0)) {
            self.sam3 = None;
        }
        if self.subject.as_ref().is_some_and(|s| on_card(s.provider())) {
            self.subject = None;
        }
        if self.sky.as_ref().is_some_and(|s| on_card(s.provider())) {
            self.sky = None;
        }
    }

    /// Whether a learned mask short of the card may run on the CPU
    /// rather than be refused: on for the open frame's mask, People and
    /// Landscape jobs and an export's frame tried again; off for the
    /// rest, which refuse as before. Off, this job's CPU choice goes.
    pub fn set_cpu_fallback(&mut self, on: bool) {
        self.cpu_fallback = on;
        if !on {
            self.mask_cpu = false;
        }
    }

    /// What the engine lets go of the card for a learned mask or a
    /// removal ([`Ai::set_card_release`]), each named with its bytes; a
    /// test's card gets them back.
    fn release_card(&mut self) -> Vec<(&'static str, u64)> {
        let Some(release) = self.card_release.as_mut() else {
            return Vec::new();
        };
        let freed: Vec<_> = release().into_iter().filter(|(_, b)| *b > 0).collect();
        #[cfg(any(test, feature = "testing"))]
        if let Some(free) = self.free_memory_by_test.as_mut() {
            *free += freed.iter().map(|(_, b)| b).sum::<u64>();
        }
        freed
    }

    /// What the worker lets go of the card when a learned mask or a
    /// removal is short of it, or none: the engine's working sets, for
    /// the open frame's masks and fills on the worker's thread.
    pub fn set_card_release(&mut self, release: Option<CardRelease>) {
        self.card_release = release;
    }

    /// Whether a release is set ([`Ai::set_card_release`]), for a test
    /// that it is cleared after its job.
    #[cfg(test)]
    pub(crate) fn holds_card_release(&self) -> bool {
        self.card_release.is_some()
    }

    /// Told before a learned mask runs on the CPU for the card's
    /// memory, or none.
    pub fn set_on_cpu(&mut self, told: Option<OnCpu>) {
        self.on_cpu = told;
    }

    /// The providers a learned mask's model is loaded on: the CPU alone
    /// when this job's masks run there for the card's memory.
    pub(super) fn mask_providers(&self) -> Vec<Provider> {
        if self.mask_cpu {
            vec![Provider::Cpu]
        } else {
            self.providers.clone()
        }
    }

    /// Whether this job's learned masks run on the CPU for the card's
    /// memory.
    pub fn masks_on_cpu(&self) -> bool {
        self.mask_cpu
    }

    /// Where the learned denoiser `model`, loaded, runs, as the card has
    /// the memory for it ([`denoise_needs`], [`Ai::room`]): at its own
    /// tile, or a smaller one. Its session may be dropped on the way,
    /// when the card is given back: the caller loads it again. Where it
    /// does not run on WebGPU it runs as it is.
    pub fn denoise_room_for(&mut self, model: &'static Model) -> Result<DenoiseOn, CardShort> {
        let Some((_, d)) = self.denoiser.as_ref().filter(|(id, _)| *id == model.id) else {
            return Ok(DenoiseOn::Card);
        };
        if d.provider() != Provider::WebGpu {
            return Ok(DenoiseOn::Card);
        }
        let tile = d.tiling().tile;
        self.denoise_room_at(model, tile)
    }

    /// [`Ai::denoise_room_for`] for a denoiser on the card at `tile`.
    /// Short after its own give-back, the engine's working sets let go,
    /// and an export's waits ([`Ai::room`]): the largest of
    /// [`DENOISE_SMALLER_TILES`] under it the card has the room for.
    /// Short at every tile, it is refused in the words it always had,
    /// and the engine's own denoise stands in, or an export fails. The
    /// log says what was chosen and why. Where the card's memory is not
    /// known it runs as it is.
    pub(crate) fn denoise_room_at(
        &mut self,
        model: &'static Model,
        tile: usize,
    ) -> Result<DenoiseOn, CardShort> {
        let what = format!("the learned denoiser at a tile of {tile}");
        let short = self.short.clone();
        // A canceled export lets nothing go.
        let release =
            self.card_release.is_some() && !self.patience.as_ref().is_some_and(|p| (p.canceled)());
        // Asked at its own tile without an export's waits: a smaller tile
        // the card has the room for is no reason to wait.
        let patience = self.patience.take();
        // Too small for it only where its least tile is past the card too.
        let least = denoise_least(tile);
        let small = move |offer| denoise_small(model, tile, offer);
        let first = self.room(
            &what,
            &|_| denoise_needs_of(model, tile),
            &small,
            false,
            release,
            false,
        );
        self.patience = patience;
        let Err(mut why) = first else {
            return Ok(DenoiseOn::Card);
        };
        // Past the whole card at its own tile, `room` gave nothing back
        // and let nothing go: our own sessions and the engine's sets go
        // before the smaller tiles are judged, as an export's ask at the
        // smallest does.
        let past_card = self
            .card_size()
            .is_some_and(|size| denoise_needs_of(model, tile) > size);
        if past_card {
            self.give_back_own(false);
        }
        if release && past_card {
            let before = self.free_memory().map(|(b, _)| b);
            let freed = self.release_card();
            if !freed.is_empty() {
                let after = self.free_memory().map(|(b, _)| b);
                tracing::info!(
                    "{}",
                    release_said(&what, &why, &freed, before, after, false)
                );
            }
        }
        // The largest tile, its own or smaller, the card has the room for.
        let fitting = |ai: &Ai, from: usize| {
            let free = ai.free_memory().map(|(f, _)| f);
            std::iter::once(tile)
                .chain(DENOISE_SMALLER_TILES)
                .filter(|&t| t <= from)
                .find(|&t| free.is_none_or(|f| f >= denoise_needs_of(model, t)))
        };
        // The need as it is compared: the refusal's tenth can round it
        // away.
        let found = format!(
            "{why} ({} GiB needed)",
            gib_said(denoise_needs_of(model, tile))
        );
        let at = |t: usize| {
            if t == tile {
                DenoiseOn::Card
            } else {
                DenoiseOn::Tile(t)
            }
        };
        let smaller = fitting(self, tile).filter(|&t| t < tile);
        if let Some(t) = smaller {
            tracing::info!(
                "{found}: the learned denoiser runs at a tile of {t}, which needs {} GiB",
                gib_said(denoise_needs_of(model, t))
            );
            // Handled, no refusal and no short met.
            self.short = short;
            return Ok(at(t));
        }
        // Short at every tile: an export waits its tries at the smallest,
        // then runs at the largest it has the room for.
        if self.patience.is_some() {
            let what = format!("the learned denoiser at a tile of {least}");
            if self
                .room(
                    &what,
                    &|_| denoise_needs_of(model, least),
                    &small,
                    false,
                    false,
                    false,
                )
                .is_ok()
                && let Some(t) = fitting(self, tile)
            {
                tracing::info!("{found}: after the waits, it runs at a tile of {t}");
                self.short = short;
                return Ok(at(t));
            }
            // Said at its own tile, as it always was, the card as it is.
            if let Some(w) = self.free_memory().and_then(|(free, card)| {
                let small = small(self.card_offer());
                short_of(
                    &card,
                    free,
                    denoise_needs_of(model, tile),
                    &what_at(tile),
                    small,
                )
            }) {
                why = w;
            }
        }
        tracing::info!("{found}, short at every smaller tile");
        self.short = Some(why.clone());
        self.short_failed = true;
        Err(CardShort(why))
    }

    /// Whether `what`, about to run and asking `need` of the card, may
    /// begin. The need is found first, since it may wait for a UNet
    /// being opened ahead, and the free figure read after it. Short,
    /// the card is given back first
    /// ([`Ai::give_back_own`]) and asked once more; then, with
    /// `release`, the engine lets go of what a develop makes again
    /// ([`Ai::set_card_release`]) and it is asked again; then, with
    /// `lend`, the window lends the pictures it draws from
    /// ([`Ai::set_window_card`]), held across the removals after it
    /// until the worker ends it ([`Ai::end_window_loan`]), ended at once
    /// where it is still short, and it is asked again: our own memory
    /// goes before we wait on another program's. Then, in an export or
    /// a merge ([`Patience`]), asked again its tries in all, its wait
    /// apart, unless the export is canceled or a short was met already
    /// in this walk. Short past all of them, the walk has met it. Where
    /// the free memory is not known it may. Refused, `small` is given
    /// what the card offers ([`Ai::card_offer`]), read after the free
    /// figure, and answers what the card is too small for, if anything;
    /// else the budget read with the free figure, against the card's
    /// heap, says whether the rest is greycard's own or another
    /// program's ([`holder`], [`short_by`]); neither changes whether the
    /// run is refused. Where
    /// anything was given back, one line of the log says the free
    /// memory before and after, what went, and the budget.
    fn room(
        &mut self,
        what: &str,
        need: &dyn Fn(&Ai) -> u64,
        small: &dyn Fn(Option<u64>) -> Option<&'static str>,
        keep_unet: bool,
        release: bool,
        lend: bool,
    ) -> Result<(), String> {
        let short = |ai: &mut Ai| -> Result<(), String> {
            let need = need(ai);
            match ai.free_memory() {
                Some((free, card)) => {
                    // Both read after the free figure, as the backend
                    // reads them with it.
                    let by = holder(
                        small(ai.card_offer()),
                        need,
                        free,
                        ai.card_budget(),
                        ai.card_size(),
                    );
                    ai.short_ours = by == Holder::Editor;
                    short_by(&card, free, need, what, by).map_or(Ok(()), Err)
                }
                None => Ok(()),
            }
        };
        self.short_ours = false;
        let Err(mut why) = short(self) else {
            return Ok(());
        };
        let before = self.free_memory().map(|(f, _)| f);
        // What went, for the line said at the end: a session's bytes are
        // not known.
        let mut given: Vec<(&'static str, Option<u64>)> = Vec::new();
        let said = |ai: &Ai, given: &[(&'static str, Option<u64>)], fits: bool| {
            if !given.is_empty() {
                let line = given_back_said(
                    what,
                    need(ai),
                    given,
                    (before, ai.free_memory().map(|(f, _)| f)),
                    (ai.card_budget(), ai.card_size()),
                    fits,
                );
                tracing::info!("{line}");
            }
        };
        // Past the whole card nothing given back or waited for helps.
        let past_card = self.card_size().is_some_and(|size| need(self) > size);
        let patience = self.patience.clone();
        let met = patience.is_some() && self.hit_short;
        // Asked only where it matters: a test counts the looks.
        let canceled = || patience.as_ref().is_some_and(|p| (p.canceled)());
        if !past_card && !met && self.give_back_own(keep_unet) {
            given.push(("the models' sessions", None));
            match short(self) {
                Ok(()) => {
                    tracing::info!("{what}: begun once the card was given back");
                    said(self, &given, true);
                    return Ok(());
                }
                Err(w) => why = w,
            }
        }
        // Each frame of a set makes the sets again, so each lets go of
        // them, met or not; a canceled export lets nothing go.
        if release && !past_card && self.card_release.is_some() && !canceled() {
            let before = self.free_memory().map(|(b, _)| b);
            let freed = self.release_card();
            if freed.is_empty() {
                tracing::info!("{why}; nothing of the engine's to let go");
            } else {
                given.extend(freed.iter().map(|&(w, b)| (w, Some(b))));
                let fits = short(self);
                let after = self.free_memory().map(|(b, _)| b);
                let line = release_said(what, &why, &freed, before, after, fits.is_ok());
                tracing::info!("{line}");
                match fits {
                    Ok(()) => {
                        said(self, &given, true);
                        return Ok(());
                    }
                    Err(w) => why = w,
                }
            }
        }
        // The window's pictures, for the window's own removals alone
        // (an export waits instead): lent once, and held across the
        // removals after it until the worker ends the loan
        // ([`Ai::end_window_loan`]).
        if lend
            && !past_card
            && patience.is_none()
            && self.window_card.is_some()
            && self.window_loan.is_none()
        {
            let freed = self.lend_window();
            if freed.is_empty() {
                tracing::info!("{why}; nothing of the window's to let go");
            } else {
                given.extend(freed.iter().map(|&(w, b)| (w, Some(b))));
                match short(self) {
                    Ok(()) => {
                        said(self, &given, true);
                        return Ok(());
                    }
                    // Too little: the pictures go back up at once
                    // rather than stand in over a refusal.
                    Err(w) => {
                        self.end_window_loan();
                        why = short(self).err().unwrap_or(w);
                    }
                }
            }
        }
        if !past_card
            && !met
            && let Some(p) = &patience
        {
            for _ in 1..p.tries {
                if (p.canceled)() {
                    break;
                }
                tracing::info!("{why}; asked again in {:?}", p.wait);
                #[cfg(test)]
                WAITS_BY_TEST.with(|w| w.set(w.get() + 1));
                std::thread::sleep(p.wait);
                match short(self) {
                    Ok(()) => {
                        said(self, &given, true);
                        return Ok(());
                    }
                    Err(w) => why = w,
                }
            }
        }
        if patience.is_some() {
            self.hit_short = true;
        }
        said(self, &given, false);
        tracing::info!("{why}");
        self.short = Some(why.clone());
        Err(why)
    }

    /// The window's pictures lent for the open frame's removals
    /// ([`WindowCard::lend`]), held until the worker ends the loan
    /// ([`Ai::end_window_loan`]): what went, lent or let go for good, by
    /// name and the bytes the card got back; the loan holds the lent
    /// alone, and there is none where nothing was lent or no window is
    /// set. A test's card gets the bytes back.
    fn lend_window(&mut self) -> Vec<(&'static str, u64)> {
        let Some(card) = self.window_card.clone() else {
            return Vec::new();
        };
        let answer = card.lend();
        let some = |v: Vec<(&'static str, u64)>| -> Vec<_> {
            v.into_iter().filter(|(_, b)| *b > 0).collect()
        };
        let (lent, let_go) = (some(answer.lent), some(answer.let_go));
        let bytes = lent.iter().map(|(_, b)| b).sum::<u64>();
        // Taken back after whatever it answered: an answer too late for
        // the wait still lent.
        self.window_loan = Some(WindowLoan { card, bytes });
        #[cfg(any(test, feature = "testing"))]
        if let Some(free) = self.free_memory_by_test.as_mut() {
            *free += bytes + let_go.iter().map(|(_, b)| b).sum::<u64>();
        }
        // Nothing lent (an answer past the wait, or nothing to lend):
        // taken back now, a late lend with it, rather than held over the
        // rounds after for nothing; a removal short again asks again.
        if lent.is_empty() {
            self.end_window_loan();
        }
        lent.into_iter().chain(let_go).collect()
    }

    /// The window's side of the card, lent for the open frame's
    /// removals still short once the engine has let go of what it can
    /// ([`Ai::room`]); none where there is no window (a headless
    /// export), and then nothing is lent. One lent already is taken
    /// back first.
    pub fn set_window_card(&mut self, card: Option<Arc<dyn WindowCard>>) {
        self.end_window_loan();
        self.window_card = card;
    }

    /// Whether the window's pictures are lent ([`Ai::lend_window`]).
    pub fn window_lent(&self) -> bool {
        self.window_loan.is_some()
    }

    /// The window's pictures taken up again, returning once they are up
    /// or a bounded time later ([`WindowCard::take_back`]): called by
    /// the worker before anything but the open frame's next fill, so the
    /// card's next free figure is read with them back. A test's card
    /// gives the bytes up again.
    pub fn end_window_loan(&mut self) {
        let Some(loan) = self.window_loan.take() else {
            return;
        };
        #[cfg(any(test, feature = "testing"))]
        if let Some(free) = self.free_memory_by_test.as_mut() {
            *free = free.saturating_sub(loan.bytes);
        }
        drop(loan);
    }

    /// The card's free memory as it will be once the window's pictures
    /// are back: what a refusal records and says, and what a refusal is
    /// judged against again ([`Ai::room_for_remove`]).
    pub(super) fn free_restored(&self) -> Option<u64> {
        let lent = self.window_loan.as_ref().map_or(0, |l| l.bytes);
        self.free_memory().map(|(f, _)| f.saturating_sub(lent))
    }

    /// The budget the backend offers this process now, read with the
    /// free figure ([`greycard_ai::runtime::webgpu_budget_last`]), or as
    /// a test has it: its [`Ai::budget_by_test`] beside a free figure it
    /// set, else none.
    fn card_budget(&self) -> Option<u64> {
        #[cfg(any(test, feature = "testing"))]
        if self.free_memory_by_test.is_some() || self.fill_by_test.is_some() {
            return self
                .budget_by_test
                .filter(|_| self.free_memory_by_test.is_some());
        }
        #[cfg(any(test, feature = "testing"))]
        if FREE_BY_TEST.with(|f| f.borrow().is_some()) {
            return None;
        }
        greycard_ai::runtime::webgpu_budget_last()
    }

    /// The card given back by this alone, right before a run it is
    /// short of: every session it holds dropped, the UNet held between
    /// removals let go, and the heap trimmed. The caller loads what it
    /// runs after. Not while a merge runs on its own thread (so a
    /// merge's own models never give back), nor where the card's free
    /// memory is not known (unified memory). True when anything went.
    fn give_back_own(&mut self, keep_unet: bool) -> bool {
        if self.free_memory().is_none() {
            return false;
        }
        let Some(_hold) = give_back_lock() else {
            return false;
        };
        let held = self.holds_sessions();
        self.drop_sessions();
        let unet = !keep_unet && greycard_ai::remove::let_go_unet();
        #[cfg(any(test, feature = "testing"))]
        let unet = unet | (!keep_unet && self.let_go_unet_by_test());
        if held || unet {
            greycard_ai::runtime::trim_heap();
            self.refused.clear();
        }
        held || unet
    }

    /// The card's whole memory, read on the worker's thread, which may
    /// wait on the adapter's probe ([`card_memory_probed`]); in a test,
    /// what it set, else none, never the machine's own card.
    fn card_whole(&self) -> Option<u64> {
        #[cfg(any(test, feature = "testing"))]
        return self.card_by_test.flatten();
        #[allow(unreachable_code)]
        card_memory_probed()
    }

    /// The need and the card's whole memory where `patch`, a removal
    /// the remove would make in `window`, is one the card can never
    /// hold ([`FillHaves::why_not`]).
    /// One past four times the remove's side is LaMa's on such a card
    /// ([`past_four`]), never refused for it.
    pub(super) fn never_on_card(&self, patch: &Patch, window: Window) -> Option<(u64, u64)> {
        if past_four(window) {
            return None;
        }
        self.never_holds_removal(patch, window)
    }

    /// [`Ai::never_on_card`] whatever the window's size.
    pub(super) fn never_holds_removal(&self, patch: &Patch, window: Window) -> Option<(u64, u64)> {
        if !self.removal_by_size(patch, window) {
            return None;
        }
        let haves = FillHaves {
            webgpu: true,
            card: self.card_whole(),
            ..FillHaves::default()
        };
        match haves.why_not(patch.fill_choice()) {
            Some(FillNotHere::Card { need, have }) => Some((need, have)),
            _ => None,
        }
    }

    /// The cold need and the card's memory where `patch`, a removal the
    /// remove would make in `window`, is too large for this card at
    /// any size it may run at, judged from the window alone before any
    /// develop (issue 310): its size the window's ([`run_size`]), or 512
    /// where [`Ai::room_for_remove`] may take it down to that, against
    /// the least of the card's whole and the most it has offered this
    /// process ([`Ai::never_holds`], which reads the free figure first
    /// so that most is the card's best yet), never the free figure of
    /// the moment. Freeing memory cannot help such a fill. When in doubt
    /// it may fit, and the card's ask decides: None where the card's
    /// offer is not known (unified memory, or no free figure read yet),
    /// or where [`Ai::never_on_card`] says it first.
    ///
    /// [`run_size`]: greycard_ai::remove::run_size
    ///
    /// One past four times the remove's side is LaMa's on such a card
    /// ([`past_four`]), never refused for it.
    pub(super) fn too_large_for_card(
        &self,
        patch: &Patch,
        window: Window,
    ) -> Option<(u64, u64, usize)> {
        if past_four(window) {
            return None;
        }
        self.too_large_removal(patch, window)
    }

    /// [`Ai::too_large_for_card`] whatever the window's size.
    pub(super) fn too_large_removal(
        &self,
        patch: &Patch,
        window: Window,
    ) -> Option<(u64, u64, usize)> {
        use greycard_ai::remove::FACTOR;
        const SMALL: usize = 512;
        if !self.removal_by_size(patch, window) || self.never_holds_removal(patch, window).is_some()
        {
            return None;
        }
        let size = greycard_ai::remove::run_size(window.width, window.height)?;
        let least = if size <= SMALL || window.width.max(window.height) > FACTOR * SMALL {
            size
        } else {
            SMALL
        };
        // With no budget read yet it may fit: the card's ask decides. Else
        // the free figure is read now, so the most offered is as high as
        // the card has ever offered: a first reading taken while another
        // program held some of it does not refuse for good.
        self.card_offer()?;
        let need = remove_needs(least, false);
        let card = self.never_holds(need)?;
        Some((need, card, least))
    }

    /// What a develop says of `retouch`'s removals the card keeps from
    /// being made, worked out afresh from now: by name, the need and the
    /// card's memory. Only a Fill the picture shown left as it was
    /// (`unmade`, none where no retouch made the picture) is said: with
    /// the card's whole where it can never hold the remove
    /// ([`Ai::never_on_card`]), or with the free figure of its refusal
    /// while that refusal holds ([`Ai::still_refused`]'s rule) and it is
    /// not still to be made this round (`pending`) unless this round's
    /// own ask was the refusal (`failed`, by name). A fill held,
    /// deleted, made Patch, or being made says nothing. Then whether
    /// the rest of the card was greycard's own ([`Holder::Editor`]); last,
    /// whether it is too large for this card at any size, said from its
    /// window with the card's memory ([`Ai::too_large_for_card`]).
    pub fn card_shorts(
        &self,
        retouch: &Retouch,
        unmade: Option<&[u64]>,
        pending: &[u64],
        failed: &[String],
    ) -> Vec<(String, u64, u64, bool, bool)> {
        let Some(unmade) = unmade else {
            return Vec::new();
        };
        retouch
            .patches
            .iter()
            .filter(|p| p.method == greycard_edit::retouch::Method::Fill && p.remove)
            .filter(|p| unmade.contains(&p.id))
            .filter_map(|p| {
                // Its window as last found, else one the remove takes.
                let window = self
                    .windows
                    .get(&p.id)
                    .filter(|(kept, ..)| same_fill(kept, p))
                    .map_or(
                        Window {
                            x: 0,
                            y: 0,
                            width: 512,
                            height: 512,
                        },
                        |(_, _, w, _)| *w,
                    );
                if let Some((need, have)) = self.never_on_card(p, window) {
                    return Some((p.name(), need, have, false, false));
                }
                if let Some((need, card, _)) = self.too_large_for_card(p, window) {
                    return Some((p.name(), need, card, false, true));
                }
                let (kept, _, at, need, _, ours) = self.refused.get(&p.id)?;
                if !same_fill(kept, p) {
                    return None;
                }
                // Refused by this round's own ask: its figure is the one
                // to say, whatever the card frees after it.
                if failed.contains(&p.name()) {
                    return Some((p.name(), *need, *at, *ours, false));
                }
                // Else while the refusal holds and it is not asked again.
                let holds = self.free_restored().is_none_or(|f| f <= *at);
                (holds && !pending.contains(&p.id)).then(|| (p.name(), *need, *at, *ours, false))
            })
            .collect()
    }

    /// The bytes of the card's own memory, where known; in a test, what
    /// it set ([`Ai::card_by_test`]).
    fn card_size(&self) -> Option<u64> {
        #[cfg(any(test, feature = "testing"))]
        if self.free_memory_by_test.is_some() || self.fill_by_test.is_some() {
            return self.card_by_test.flatten();
        }
        greycard_ai::runtime::webgpu_memory()
    }

    /// Whether the UNet a removal of `patch` at `size` runs is open on
    /// the card ([`greycard_ai::remove::unet_held`]), waiting for one
    /// being opened ahead, or as a test has it. One held at the other
    /// size is not counted: with another model's session on ONNX
    /// Runtime's WebGPU context, letting it go gives the card nothing
    /// back.
    fn unet_held(&self, patch: &Patch, size: usize) -> bool {
        #[cfg(any(test, feature = "testing"))]
        if let Some(held) = self.unet_held_by_test {
            return held;
        }
        #[cfg(any(test, feature = "testing"))]
        if let Some((at, _)) = self.unet_by_test {
            return at == size;
        }
        self.store
            .as_ref()
            .is_some_and(|s| greycard_ai::remove::unet_held(s, steps_for(patch), size))
    }

    /// Whether a UNet for `patch`'s removals at a size other than `size`
    /// is held, a queue's ([`greycard_ai::remove::unet_held_elsewhere`]),
    /// or as a test has it.
    fn unet_held_elsewhere(&self, patch: &Patch, size: usize) -> bool {
        #[cfg(any(test, feature = "testing"))]
        if let Some((at, _)) = self.unet_by_test {
            return at != size;
        }
        self.store
            .as_ref()
            .is_some_and(|s| greycard_ai::remove::unet_held_elsewhere(s, steps_for(patch), size))
    }

    /// A test's UNet held for a queue ([`Ai::unet_by_test`]) let go, its
    /// bytes given back to the test's card. True when one went.
    #[cfg(any(test, feature = "testing"))]
    pub(super) fn let_go_unet_by_test(&mut self) -> bool {
        let Some((_, bytes)) = self.unet_by_test.take() else {
            return false;
        };
        if let Some(free) = self.free_memory_by_test.as_mut() {
            *free += bytes;
        }
        true
    }

    /// Whether a fill's model ran since the card was last given back,
    /// taken.
    pub fn take_fills_ran(&mut self) -> bool {
        std::mem::take(&mut self.fills_ran)
    }

    /// Whether a fill's model ran since the card was last given back.
    pub fn fills_ran(&self) -> bool {
        self.fills_ran
    }

    /// Whether a fill was refused for the card's memory since the
    /// shorts were cleared, taken: the worker gives the card back across
    /// its models and asks for the fills again.
    pub fn take_fill_short(&mut self) -> bool {
        std::mem::take(&mut self.fill_short)
    }

    /// Whether a removal was made below its size for the card's memory,
    /// or one so made was taken from the fills kept, since this was last
    /// asked, taken.
    pub fn take_stepped_down(&mut self) -> bool {
        std::mem::take(&mut self.stepped_down)
    }

    /// A picture an earlier walk kept, with a removal made below its
    /// size in it, taken by this job: as [`Ai::take_stepped_down`] says.
    pub fn step_down(&mut self) {
        self.stepped_down = true;
    }

    /// Whether a learned mask was refused for the card's memory since
    /// the shorts were cleared, taken: the worker gives the card back
    /// across its models.
    pub fn take_mask_short(&mut self) -> bool {
        std::mem::take(&mut self.mask_short)
    }

    /// The shorts met so far forgotten: before each develop round, so
    /// one met by another job does not move the next.
    pub fn clear_shorts(&mut self) {
        // Refused at 1024 by a round the worker did not ask again for
        // (one given way to a newer develop): asked again at 1024 by the
        // next, not held refused at 1024's figures ([`Ai::still_refused`]).
        for (id, _) in self.short_at_1024.drain() {
            self.refused.remove(&id);
        }
        self.fill_short = false;
        self.mask_short = false;
        self.mask_cpu = false;
        self.short = None;
        self.short_figures = None;
        self.short_ours = false;
    }

    /// How an export or a merge waits on a card that is short, or none
    /// for the window's jobs; and whether a walk of it met a short. A
    /// new patience clears what the last walk met.
    pub fn set_patience(&mut self, patience: Option<Patience>) {
        // The set ends: the depth model it kept goes.
        if patience.is_none() && !self.depth_kept {
            self.drop_depth_session();
        }
        self.patience = patience;
        self.hit_short = false;
        self.short_failed = false;
        self.clear_shorts();
    }

    /// The walk met no short since its patience was set: a frame tried
    /// again after the card is given back starts afresh.
    pub fn retry_patiently(&mut self) {
        self.hit_short = false;
        self.short_failed = false;
        self.clear_shorts();
    }

    /// Whether a patient walk met a short it gave up on.
    pub fn hit_short(&self) -> bool {
        self.hit_short
    }

    /// Whether a patient walk was refused a run for the card's memory,
    /// no fallback taking it: the frame is tried again on it, and its
    /// set's later frames take a mask's CPU at once. A short a smaller
    /// tile handled is met ([`Ai::hit_short`]), not this.
    pub fn short_failed(&self) -> bool {
        self.short_failed
    }

    /// The need and the free figure of the last removal refused for the
    /// card's memory, taken.
    pub fn take_short_figures(&mut self) -> Option<(u64, u64)> {
        self.short_figures.take()
    }

    /// Whether the last run refused for the card's memory was short of
    /// what greycard itself held ([`Holder::Editor`]), not another
    /// program's or the card's size: the window says so.
    pub fn short_was_ours(&self) -> bool {
        self.short_ours
    }

    /// Every ONNX Runtime session this holds dropped: the remove's,
    /// LaMa's, the learned denoiser's, and the masks' models'. What they
    /// made is kept (SAM's embeddings, the scenes, the mattes, the
    /// people, and the disk caches), so only the sessions load again,
    /// at their next use. Every field named, so a new model's is not
    /// missed.
    pub fn drop_sessions(&mut self) {
        let Ai {
            store: _,
            follows_user: _,
            store_seen: _,
            masks_root: _,
            file: _,
            providers: _,
            depth: _,
            depth_answer: _,
            depth_failed: _,
            depth_af: _,
            depth_session,
            depth_lenses: _,
            depth_kept: _,
            depth_awaiting_fp16: _,
            depth_given: _,
            #[cfg(any(test, feature = "testing"))]
            depth_test_loaded,
            #[cfg(any(test, feature = "testing"))]
                depth_loads: _,
            #[cfg(any(test, feature = "testing"))]
                depth_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                depth_runs: _,
            #[cfg(any(test, feature = "testing"))]
                depth_short_by_test: _,
            subject,
            sam,
            sam_large,
            sky,
            scene: _,
            sky_cut: _,
            last_sky: _,
            fill,
            remove,
            fills_queued: _,
            fill_room: _,
            fill_available: _,
            lent: _,
            elsewhere: _,
            shelf_let_go: _,
            removes_ran,
            denoiser,
            denoiser_tiling: _,
            awaiting_fp16: _,
            fills: _,
            failed: _,
            windows: _,
            shown: _,
            hidden_keys: _,
            refused: _,
            short_at_1024: _,
            due_at_512: _,
            lama_past_four: _,
            superseded: _,
            fill_fallback: _,
            preview: _,
            own_curve: _,
            embedding: _,
            object_views: _,
            large_views: _,
            object_legacy: _,
            object_compare: _,
            sam3,
            presets: _,
            encodings: _,
            people: _,
            parts_view: _,
            picture: _,
            cache: _,
            print: _,
            retouched: _,
            given: _,
            fell_back: _,
            salt: _,
            other_side: _,
            disk: _,
            quiet_fetch: _,
            subject_matte: _,
            #[cfg(any(test, feature = "testing"))]
                sams_edge_only: _,
            #[cfg(any(test, feature = "testing"))]
                scene_runs: _,
            #[cfg(any(test, feature = "testing"))]
                fill_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                f16_by_test: _,
            #[cfg(any(test, feature = "testing"))]
            free_memory_by_test,
            #[cfg(any(test, feature = "testing"))]
            freed_by_test,
            #[cfg(any(test, feature = "testing"))]
                unet_held_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                card_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                offer_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                offer_read_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                budget_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                held_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                ran_at_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                rooms_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                ways_by_test: _,
            #[cfg(any(test, feature = "testing"))]
            core_ml_by_test,
            #[cfg(any(test, feature = "testing"))]
                unet_by_test: _,
            short: _,
            fills_ran: _,
            fill_short: _,
            mask_short: _,
            card_release: _,
            on_cpu: _,
            mask_cpu: _,
            stepped_down: _,
            cpu_chosen,
            cpu_fallback: _,
            patience: _,
            hit_short: _,
            short_failed: _,
            short_figures: _,
            short_ours: _,
            window_card: _,
            window_loan: _,
        } = self;
        *subject = None;
        *sam = None;
        *sam_large = None;
        *sky = None;
        *cpu_chosen = CpuChosen::default();
        *fill = None;
        *remove = None;
        *denoiser = None;
        *sam3 = None;
        *depth_session = None;
        // With every session gone, nothing of the remove's is held.
        *removes_ran = false;
        #[cfg(any(test, feature = "testing"))]
        {
            *depth_test_loaded = false;
            *core_ml_by_test = false;
        }
        // A test's card has what its sessions held back; on unified
        // memory, with no card's figure, they are gone all the same.
        #[cfg(any(test, feature = "testing"))]
        {
            let freed = std::mem::take(freed_by_test);
            if let Some(free) = free_memory_by_test.as_mut() {
                *free += freed;
            }
        }
    }

    /// Whether this holds any ONNX Runtime session, every field named
    /// as in [`Ai::drop_sessions`].
    pub fn holds_sessions(&self) -> bool {
        let Ai {
            store: _,
            follows_user: _,
            store_seen: _,
            masks_root: _,
            file: _,
            providers: _,
            depth: _,
            depth_answer: _,
            depth_failed: _,
            depth_af: _,
            depth_session,
            depth_lenses: _,
            depth_kept: _,
            depth_awaiting_fp16: _,
            depth_given: _,
            #[cfg(any(test, feature = "testing"))]
                depth_test_loaded: _,
            #[cfg(any(test, feature = "testing"))]
                depth_loads: _,
            #[cfg(any(test, feature = "testing"))]
                depth_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                depth_runs: _,
            #[cfg(any(test, feature = "testing"))]
                depth_short_by_test: _,
            subject,
            sam,
            sam_large,
            sky,
            scene: _,
            sky_cut: _,
            last_sky: _,
            fill,
            remove,
            fills_queued: _,
            fill_room: _,
            fill_available: _,
            lent: _,
            elsewhere: _,
            shelf_let_go: _,
            removes_ran: _,
            denoiser,
            denoiser_tiling: _,
            awaiting_fp16: _,
            fills: _,
            failed: _,
            windows: _,
            shown: _,
            hidden_keys: _,
            refused: _,
            short_at_1024: _,
            due_at_512: _,
            lama_past_four: _,
            superseded: _,
            fill_fallback: _,
            preview: _,
            own_curve: _,
            embedding: _,
            object_views: _,
            large_views: _,
            object_legacy: _,
            object_compare: _,
            sam3,
            presets: _,
            encodings: _,
            people: _,
            parts_view: _,
            picture: _,
            cache: _,
            print: _,
            retouched: _,
            given: _,
            fell_back: _,
            salt: _,
            other_side: _,
            disk: _,
            quiet_fetch: _,
            subject_matte: _,
            #[cfg(any(test, feature = "testing"))]
                sams_edge_only: _,
            #[cfg(any(test, feature = "testing"))]
                scene_runs: _,
            #[cfg(any(test, feature = "testing"))]
                fill_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                f16_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                free_memory_by_test: _,
            #[cfg(any(test, feature = "testing"))]
            freed_by_test,
            #[cfg(any(test, feature = "testing"))]
                unet_held_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                card_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                offer_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                offer_read_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                budget_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                held_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                ran_at_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                rooms_by_test: _,
            #[cfg(any(test, feature = "testing"))]
                ways_by_test: _,
            #[cfg(any(test, feature = "testing"))]
            core_ml_by_test,
            #[cfg(any(test, feature = "testing"))]
                unet_by_test: _,
            short: _,
            fills_ran: _,
            fill_short: _,
            mask_short: _,
            card_release: _,
            on_cpu: _,
            mask_cpu: _,
            stepped_down: _,
            cpu_chosen: _,
            cpu_fallback: _,
            patience: _,
            hit_short: _,
            short_failed: _,
            short_figures: _,
            short_ours: _,
            window_card: _,
            window_loan: _,
        } = self;
        let held = subject.is_some()
            || sam.is_some()
            || sam_large.is_some()
            || sky.is_some()
            || fill.is_some()
            || remove.is_some()
            || denoiser.is_some()
            || sam3.is_some()
            || depth_session.is_some();
        // A test's sessions are what it says they hold back.
        #[cfg(any(test, feature = "testing"))]
        let held = held || *freed_by_test > 0 || *core_ml_by_test;
        held
    }

    /// The last run refused for the card's memory, taken.
    pub fn take_short(&mut self) -> Option<String> {
        self.short.take()
    }

    /// The bytes free on the card now ([`card_free_now`]), or as a test
    /// has it, and the card's name.
    pub(super) fn free_memory(&self) -> Option<(u64, String)> {
        #[cfg(any(test, feature = "testing"))]
        if self.free_memory_by_test.is_some() || self.fill_by_test.is_some() {
            // The budget read with the free figure, as the backend's is.
            if self.free_memory_by_test.is_some()
                && let Some(offer) = self.offer_by_test
            {
                self.offer_read_by_test
                    .fetch_max(offer, std::sync::atomic::Ordering::Relaxed);
            }
            let held = self
                .held_by_test
                .as_ref()
                .map_or(0, |h| h.load(std::sync::atomic::Ordering::Relaxed));
            return self
                .free_memory_by_test
                .map(|b| (b.saturating_sub(held), "the card".into()));
        }
        card_free_now()
    }

    /// The most the card has offered this process against its whole
    /// heap ([`card_offer_now`]), or as a test has them, beside its free
    /// figure ([`Ai::card_size`]): only what a free read has read.
    fn card_offer(&self) -> Option<u64> {
        #[cfg(any(test, feature = "testing"))]
        if self.free_memory_by_test.is_some() || self.fill_by_test.is_some() {
            let read = self
                .offer_read_by_test
                .load(std::sync::atomic::Ordering::Relaxed);
            return offer_as_size((read > 0).then_some(read), self.card_size());
        }
        card_offer_now()
    }
}

#[cfg(test)]
mod tests;
