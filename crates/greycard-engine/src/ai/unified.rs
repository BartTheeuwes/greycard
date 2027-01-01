//! The generative remove on unified memory (a Mac's, or an integrated
//! GPU's on Linux or Windows), where the card's free figure is never
//! known and [`give_back_card`] lets nothing go: each removal's way
//! fitted to what the machine has free beside the editor (the shelf's
//! oldest bases let go before the way steps down), what the last
//! removal left let go before one that runs other graphs where the two
//! would not fit ([`lets_go_before`]), and the remove's sessions given
//! back once that memory is needed. Every other model's guard counts the
//! same room there ([`Ai::fit_shared`]) and lets the same go.
//!
//! The machine's way ([`greycard_ai::remove::policy`]) is chosen by its
//! size alone, off Apple's hardware by the models' share of it
//! ([`greycard_ai::remove::Machine::sized`]). On the owner's 24 GB Mac
//! with a 102 MP frame open the UNet kept with the decoder whole took
//! the process from 13 to 22.5 GB in the decoder, and the removals'
//! sessions stayed held after, as the card's give-back never runs
//! there. A Mac swaps rather than refuse, so the cost was the whole
//! machine's, not a refusal said; on Linux the system killed the editor
//! and the desktop's shell with it (issue 450).

use super::*;

/// What lets the oldest bases of the shelf of frames left go for so many
/// bytes at least: how many went, and their bytes ([`Ai::set_shelf_let_go`]).
pub type ShelfLetGo = Box<dyn FnMut(u64) -> (usize, u64) + Send>;

/// When the remove's sessions are looked at on unified memory
/// ([`give_back_unified`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// The user left the frame the fills were made on (another frame
    /// opened and shown, or the editor left for the grid or the cull),
    /// with so many bytes the system says it could give without
    /// swapping.
    Left(Option<u64>),
    /// A round of the window's fills is over, with so many bytes the
    /// system says it could give without swapping
    /// ([`greycard_ai::ram::available`]).
    RoundOver(Option<u64>),
}

/// What is let go of the remove's on unified memory
/// ([`unified_release`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    /// No WebGPU session lives: ONNX Runtime's context is gone, and
    /// with it what the removals held.
    Nothing,
    /// Not needed: the sessions are kept, the next fill paying no load.
    Keep,
    /// Needed, but another model's WebGPU session is open, beside which
    /// letting the remove's go gives nothing back: kept, short of real
    /// pressure.
    Blocked,
    /// The remove's sessions, the only WebGPU ones: with none left the
    /// context goes, and everything with it.
    Remove,
    /// Under real pressure, the remove's and every other WebGPU session.
    /// Sessions outside that context (Core ML's, the CPU's) are never
    /// let go for it: they hold none of its buffers.
    RemoveAndWebGpu,
}

/// Room kept over what the open frame's work needs before the system's
/// own figure counts as pressure: the window's textures can grow between
/// the read and the next develop's landing, the same half GiB kept over
/// a model's peak on a card ([`CARD_MARGIN`]).
pub const PRESSURE_MARGIN: u64 = CARD_MARGIN;

/// What is let go of the remove's on unified memory at `moment`, with
/// `beside` free of the allowance and wanted by the open frame
/// ([`crate::memory::Beside`]), `held` about what the removals hold
/// while a WebGPU session lives (the last run's peak,
/// [`greycard_ai::remove::Remove::held`]), whether the remove's own
/// sessions live, and whether another model's WebGPU session does.
///
/// The system's figure (`available`) is read with the remove's sessions
/// held, so it counts them as taken. A round's end leaves the frame that
/// used them open, and that frame's own work is no reason to let them
/// go: a 16 GB Mac would load the UNet again for each of three single
/// removals, and the system compresses an idle UNet before it swaps.
/// So over a round they go only on real pressure, the system able to
/// give less than [`PRESSURE_MARGIN`] whatever the frame wants. On
/// leaving the frame the next frame's work does need the room now:
/// they go where the system can give less than that work wants and the
/// margin, or where what is held leaves it short even were the whole
/// shelf let go (`beside.room` and `beside.shelf` less `held` under
/// `beside.need`). Under pressure every other WebGPU session goes with
/// them; short without it, only where letting them go returns memory,
/// no other WebGPU session open. Otherwise kept: the next fill pays no
/// load the machine's way would not.
pub fn unified_release(
    moment: Moment,
    beside: crate::memory::Beside,
    held: u64,
    remove_lives: bool,
    webgpu_others: bool,
) -> Release {
    if !remove_lives && !webgpu_others {
        return Release::Nothing;
    }
    let pressed = match moment {
        Moment::Left(available) => {
            available.is_some_and(|a| a < beside.need.saturating_add(PRESSURE_MARGIN))
        }
        Moment::RoundOver(available) => available.is_some_and(|a| a < PRESSURE_MARGIN),
    };
    let short = matches!(moment, Moment::Left(_))
        && beside
            .room
            .saturating_add(beside.shelf)
            .saturating_sub(held)
            < beside.need;
    if pressed {
        if webgpu_others {
            Release::RemoveAndWebGpu
        } else {
            Release::Remove
        }
    } else if !short {
        Release::Keep
    } else if webgpu_others {
        Release::Blocked
    } else {
        Release::Remove
    }
}

/// Whether the WebGPU sessions go before a film's print of `need` bytes
/// at its peak on unified memory: where the machine's allowance has not
/// the `room` for it beside the open frame and what the removals hold
/// (`held`), or the system can give less than it and the margin
/// ([`PRESSURE_MARGIN`]; `available`, read with the sessions held).
/// The allowance is asked as well as the system because a Mac counts
/// what it could compress as free: on a 24 GB one with a 102 MP frame it
/// said 9.6 GiB and more, and the print took the process to 23 GB.
pub fn lets_go_for_film(need: u64, room: u64, held: u64, available: Option<u64>) -> bool {
    room.saturating_sub(held) < need
        || available.is_some_and(|a| a < need.saturating_add(PRESSURE_MARGIN))
}

/// A holder of WebGPU sessions on another thread, behind a lock of its
/// own (the thumbnails' reducer's models): read and let go from the
/// worker's thread without waiting on it, so a run in flight there is
/// never pulled from under it.
pub trait Elsewhere: Send + Sync {
    /// Whether it holds a WebGPU session; its lock held (a run in
    /// flight) counts as holding.
    fn holds_webgpu(&self) -> bool;
    /// Whether it holds one that a run has now, so that
    /// [`Elsewhere::let_go_webgpu`] would let nothing go.
    fn webgpu_in_use(&self) -> bool;
    /// Its WebGPU sessions let go where its lock is free; false, and
    /// nothing let go, while a run holds it.
    fn let_go_webgpu(&self) -> bool;
}

impl Elsewhere for std::sync::Mutex<Ai> {
    fn holds_webgpu(&self) -> bool {
        match self.try_lock() {
            Ok(ai) => ai.holds_webgpu(),
            Err(std::sync::TryLockError::WouldBlock) => true,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().holds_webgpu(),
        }
    }

    fn webgpu_in_use(&self) -> bool {
        matches!(self.try_lock(), Err(std::sync::TryLockError::WouldBlock))
    }

    fn let_go_webgpu(&self) -> bool {
        let mut ai = match self.try_lock() {
            Ok(ai) => ai,
            Err(std::sync::TryLockError::WouldBlock) => return false,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        };
        ai.drop_webgpu_sessions();
        if let Some(r) = ai.remove.as_mut() {
            r.let_go_sessions();
        }
        true
    }
}

/// Whether every WebGPU session goes before a removal on unified
/// memory: the last removal ran other graphs (another sampler, as a
/// Fast fill after a Best one, or another side) and left `left` bytes
/// ([`Remove::left_for_other`]) in ONNX Runtime's WebGPU context,
/// which keeps them while any session lives, and something does
/// (`kept`: another model's session, or the remove's own VAE ones);
/// with the next's peak (`next`) that is past the `room` free for it.
/// A UNet let go first frees nothing there, so the two would be held at
/// once. With nothing to keep the context, the remove's own let-go
/// ends it; with room, or none known, what is there stays, and the
/// models after load nothing again.
pub fn lets_go_before(left: Option<u64>, next: u64, room: Option<u64>, kept: bool) -> bool {
    kept && matches!((left, room), (Some(l), Some(r)) if l.saturating_add(next) > r)
}

/// Whether a removal run in `way`, of `next` bytes at its peak, wants
/// ONNX Runtime's WebGPU context to itself: one session at a time, and
/// that for want of `room`, whether fitted down to it (`lets_unet_go`) or
/// past the room even so. Its figure holds only where each of its
/// sessions gives back what it took, and none does while another model's
/// lives; those load again in about a second. Never where the UNet is
/// kept open, which would go with them, nor with room or none known.
pub fn goes_alone(
    way: greycard_ai::remove::Way,
    lets_unet_go: bool,
    next: u64,
    room: Option<u64>,
) -> bool {
    !way.memory.keeps_unet() && room.is_some_and(|r| lets_unet_go || next > r)
}

/// The room for a model about to run on unified memory: what is free
/// beside the editor (`beside`), the shelf's bases counted as gone and
/// what the open frame's work takes meanwhile left out, and off Apple's
/// hardware no more than the models' `share` and what the system could
/// give (`available`), with what the models hold already (`own`) its own
/// to give ([`greycard_ai::ram::unified_room`]). None where neither is
/// known. The one reckoning of it: the remove's way
/// ([`Ai::fit_removal`]) and every other model's guard
/// ([`Ai::fit_shared`]) are fitted to it.
pub fn room_beside(
    beside: Option<crate::memory::Beside>,
    share: Option<u64>,
    available: Option<u64>,
    own: u64,
) -> Option<u64> {
    let room = beside.map(|b| b.room.saturating_add(b.shelf).saturating_sub(b.during));
    let pressed = share.map(|s| greycard_ai::ram::unified_room(s, available, own));
    match (room, pressed) {
        (Some(r), Some(p)) => Some(r.min(p)),
        (r, p) => r.or(p),
    }
}

/// A machine whose GPU shares its memory, as a model's guard reads it
/// ([`Ai::fit_shared`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedMachine {
    /// Its physical memory.
    pub ram: u64,
    /// What the system could give without swapping, where it says.
    pub available: Option<u64>,
    /// Apple's hardware, which the models' share does not hold
    /// ([`greycard_ai::remove::Machine::sized`]).
    pub apple: bool,
}

impl SharedMachine {
    /// This machine, where its GPU shares its memory and it says how
    /// much it has. Asks for the adapter where nothing has yet, as the
    /// card's free figure does.
    #[cfg(not(any(test, feature = "testing")))]
    fn here() -> Option<Self> {
        if !greycard_ai::remove::fits_room(greycard_ai::runtime::webgpu_unified()) {
            return None;
        }
        Some(Self {
            ram: greycard_ai::ram::physical()?,
            available: greycard_ai::ram::available(),
            apple: greycard_ai::remove::APPLE,
        })
    }

    /// The room for a model on it ([`room_beside`]). With no open frame
    /// known (an export, a merge, the command line) `beside` is what the
    /// editor may take of the machine in all
    /// ([`crate::memory::Machine`]), nothing counted as held.
    pub fn room(self, beside: Option<crate::memory::Beside>, own: u64) -> u64 {
        use greycard_ai::remove::Machine;
        let share = Machine::sized(Some(self.ram), Some(true), self.apple).share();
        let beside = beside.unwrap_or(self.alone());
        room_beside(Some(beside), share, self.available, own).unwrap_or(0)
    }

    fn alone(self) -> crate::memory::Beside {
        crate::memory::Beside {
            room: crate::memory::Machine::of(self.ram).allowance,
            during: 0,
            need: 0,
            shelf: 0,
        }
    }
}

/// Whether the other models' WebGPU sessions, `held` bytes between them
/// (none with none open), go before a model of `peak` bytes at its peak
/// on unified memory: only where it is short of the `room` for it, which
/// counts the whole shelf as gone ([`room_beside`]), as before a removal
/// ([`goes_alone`]). A base is made again at rest; a session's load is
/// waited for.
pub fn sessions_go(peak: u64, held: Option<u64>, room: u64) -> bool {
    held.is_some_and(|h| peak.saturating_add(h) > room)
}

/// The tile the learned denoiser `model` runs at on unified memory where
/// its own, `tile`, is `short` bytes short: the largest that fits, its
/// own or one of [`DENOISE_SMALLER_TILES`], else the least; and what it
/// is short of even so. It is never refused there, as no removal is.
pub fn shared_tile(model: &Model, tile: usize, short: u64) -> (usize, u64) {
    let left = |t: usize| {
        (denoise_peak_of(model, t).saturating_add(short))
            .saturating_sub(denoise_peak_of(model, tile))
    };
    let t = std::iter::once(tile)
        .chain(DENOISE_SMALLER_TILES)
        .filter(|&t| t <= tile)
        .find(|&t| left(t) == 0)
        .unwrap_or(denoise_least(tile));
    (t, left(t))
}

/// On unified memory, where the card's free figure is never known and
/// [`give_back_card`] lets nothing go: the remove's sessions let go at
/// `moment` where [`unified_release`] says they are needed, with
/// `beside` the room (none off unified memory). Between jobs on the
/// worker, never while a merge runs, and only while what a removal
/// left is held. True when anything went; each outcome logged.
pub fn give_back_unified(
    ais: &mut [&mut Ai],
    beside: Option<crate::memory::Beside>,
    moment: Moment,
) -> bool {
    let Some(beside) = beside else {
        return false;
    };
    if !ais.iter().any(|a| a.removes_ran) {
        return false;
    }
    let Some(_hold) = give_back_lock() else {
        return false;
    };
    let remove_lives = greycard_ai::remove::unet_open()
        || ais
            .iter()
            .any(|a| a.remove.as_ref().is_some_and(Remove::holds_vae));
    #[cfg(any(test, feature = "testing"))]
    let remove_lives = remove_lives || ais.iter().any(|a| a.unet_by_test.is_some());
    // The holders on other threads count, a run in flight among them as
    // holding: the reducer's models keep the context as the worker's do.
    let webgpu_others = ais.iter().any(|a| a.holds_other_webgpu_sessions())
        || ais
            .iter()
            .flat_map(|a| a.elsewhere.iter())
            .any(|e| e.holds_webgpu());
    let held = ais
        .iter()
        .filter_map(|a| a.remove.as_ref())
        .map(Remove::held)
        .max()
        .unwrap_or(greycard_ai::remove::Way::FRUGAL.peak(greycard_ai::remove::MAX));
    let release = unified_release(moment, beside, held, remove_lives, webgpu_others);
    let when = match moment {
        Moment::Left(Some(a)) => {
            format!(
                "the frame left, the system able to give {} GiB",
                gib_said(a)
            )
        }
        Moment::Left(None) => "the frame left".to_string(),
        Moment::RoundOver(Some(a)) => {
            format!(
                "the fills over, the system able to give {} GiB",
                gib_said(a)
            )
        }
        Moment::RoundOver(None) => "the fills over".to_string(),
    };
    let figures = format!(
        "{} GiB free beside the editor, about {} GiB of it held by the removals, {} GiB wanted for the open frame's work",
        gib_said(beside.room),
        gib_said(held),
        gib_said(beside.need)
    );
    let said = match release {
        Release::Nothing => "no WebGPU session open, nothing held",
        Release::Keep => "the remove's sessions kept",
        Release::Blocked => {
            "the remove's sessions kept: another model's WebGPU session is open, and letting them go would give nothing back"
        }
        Release::Remove => {
            "the remove's sessions let go, the only WebGPU ones open; the next removal loads them again"
        }
        Release::RemoveAndWebGpu => {
            "the remove's sessions and every other WebGPU session let go (LaMa's, the learned denoiser's, the masks' and the depth model's where on WebGPU), none of Core ML's; the next removal loads them again"
        }
    };
    tracing::info!("unified memory, {when}: {said}; {figures}");
    match release {
        Release::Nothing => {
            for ai in ais.iter_mut() {
                ai.removes_ran = false;
            }
            return false;
        }
        Release::Keep | Release::Blocked => return false,
        Release::Remove | Release::RemoveAndWebGpu => {}
    }
    for ai in ais.iter_mut() {
        ai.remove = None;
        ai.removes_ran = false;
        if release == Release::RemoveAndWebGpu {
            ai.drop_webgpu_sessions();
            ai.refused.clear();
            // Elsewhere, only where no run holds the lock.
            for e in &ai.elsewhere {
                e.let_go_webgpu();
            }
        }
    }
    greycard_ai::remove::let_go_unet();
    #[cfg(any(test, feature = "testing"))]
    for ai in ais.iter_mut() {
        ai.let_go_unet_by_test();
    }
    greycard_ai::runtime::trim_heap();
    true
}

/// The figures a model's guard counted on unified memory, for the log:
/// the `room` for it and its `peak`, what other sessions hold where any
/// are open, and what was read of the `machine`.
fn shared_said(
    what: &str,
    (room, peak): (u64, u64),
    held: Option<u64>,
    machine: SharedMachine,
) -> String {
    let held = held.map_or(String::new(), |h| {
        format!(", {} GiB held by other models' sessions", gib_said(h))
    });
    let available = machine.available.map_or(String::new(), |a| {
        format!(", the system able to give {} GiB", gib_said(a))
    });
    format!(
        "{what}: {} GiB free for it beside the editor on unified memory, {} GiB at its peak{held}; a machine of {} GiB{available}",
        gib_said(room),
        gib_said(peak),
        gib_said(machine.ram),
    )
}

/// The log's word of a model `left` bytes short on unified memory once
/// all that may go has, none where it fits.
pub(super) fn said_short_still(what: &str, left: u64) {
    if left > 0 {
        tracing::info!(
            "{what}: {} GiB short still, with nothing more to let go: it runs all the same",
            gib_said(left)
        );
    }
}

impl Ai {
    /// What is free of the machine's memory beside the editor for the
    /// fills about to be made ([`crate::memory::Beside`]): on unified
    /// memory the remove's way is fitted to it
    /// ([`greycard_ai::remove::Remove::fit_to`]) and the shelf's bases
    /// let go for it ([`Ai::set_shelf_let_go`]); none to leave the
    /// machine's way, after the round. The other models' guards read it
    /// too ([`Ai::fit_shared`]), in a round of fills and wherever else the
    /// worker sets it: the open frame's develops and its masks.
    pub fn set_fill_room(&mut self, room: Option<crate::memory::Beside>) {
        self.fill_room = room;
    }

    /// What lets the oldest of the shelf's bases go for a removal short
    /// of room on unified memory, for so many bytes at least: how many
    /// went and their bytes. None after the round.
    pub fn set_shelf_let_go(&mut self, let_go: Option<ShelfLetGo>) {
        self.shelf_let_go = let_go;
    }

    /// Whether a removal ran since the remove's sessions were last let go.
    pub fn removes_ran(&self) -> bool {
        self.removes_ran
    }

    /// Whether a removal ran, as a test has it.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_removes_ran_by_test(&mut self, ran: bool) {
        self.removes_ran = ran;
    }

    /// The remove loaded, as a test has it.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_remove_by_test(&mut self, remove: Remove) {
        self.remove = Some(remove);
    }

    /// What the remove holds of the machine's memory between fills, for
    /// the prefetch's room where the room is fitted (`fits`,
    /// [`greycard_ai::remove::fits_room`]): its last run's peak while
    /// what a removal left is held ([`greycard_ai::remove::Remove::held`]),
    /// nothing once let go, with no remove loaded (a load that failed
    /// holds nothing), or where the room is not fitted.
    pub fn held_beside(&self, fits: bool) -> u64 {
        if !fits || !self.removes_ran {
            return 0;
        }
        self.remove
            .as_ref()
            .filter(|r| r.fits())
            .map_or(0, Remove::held)
    }

    /// The remove a removal of `patch` is about to run: loaded where it
    /// is not, or again for a Fast fill whose files came after. A test's
    /// fills load no model: one below nothing fails as a load fails.
    pub(super) fn load_remove(&mut self, patch: &Patch) -> Result<(), NoFill> {
        #[cfg(any(test, feature = "testing"))]
        if let Some(v) = self.fill_by_test {
            return if v < 0.0 {
                Err(NoFill::Failed("the model would not load".into()))
            } else {
                Ok(())
            };
        }
        if self
            .remove
            .as_ref()
            .is_some_and(|r| !(patch.fast && !r.has_fast()))
        {
            return Ok(());
        }
        let store = self.store.clone().expect("a store, asked before");
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        // The card's memory, or the machine's on unified memory: the
        // remove keeps more open on unified memory with more.
        let machine = greycard_ai::remove::Machine::here();
        match Remove::load_on(&store, &self.providers, Some(machine)) {
            Ok(r) => {
                self.remove = Some(r);
                Ok(())
            }
            Err(e) => {
                tracing::debug!("remove model: {e}");
                Err(NoFill::Failed(e.to_string()))
            }
        }
    }

    /// The remove, loaded for a removal of `patch` about to run at
    /// `size`, fitted to the room beside the editor where it is fitted,
    /// and the shelf's oldest bases let go where the way fitted, at that
    /// size's peak with what the open frame's work takes meanwhile, is
    /// still past the room: as many as cover the shortfall, no more.
    /// Where the last removal ran other graphs and what it left would
    /// not fit beside this one's ([`lets_go_before`]), every WebGPU
    /// session goes first; and so where the way fitted is one session at a
    /// time for want of room ([`goes_alone`]), since what a session lets go
    /// is given back only once no other lives. Elsewhere, or with no room
    /// known, the remove is as it was and nothing goes.
    pub(super) fn fit_removal(&mut self, patch: &Patch, size: usize) {
        let name = patch.name();
        let Some(remove) = self.remove.as_ref() else {
            return;
        };
        let beside = self.fill_room;
        // What the remove holds now the system's figure counts taken,
        // and so its own to give for this removal.
        let own = if greycard_ai::remove::unet_open() || remove.holds_vae() {
            remove.held()
        } else {
            0
        };
        // The room beside the editor, held to the models' share and to
        // what the system could give as the round began, off Apple's
        // hardware.
        let room = room_beside(beside, remove.share(), self.fill_available, own);
        // What the last removal left, read before the fit takes this
        // one's side.
        let left = remove.left_for_other(steps_for(patch), size);
        let alive = self.context_kept();
        let remove = self.remove.as_mut().expect("asked above");
        // The shelf is let go before the way is stepped down: its bases
        // are made again at rest, a way's picture is the edit's.
        remove.fit_to(room, size);
        let way = remove.way();
        let unified = remove.fits();
        let lets_unet_go = remove.lets_unet_go();
        #[cfg(any(test, feature = "testing"))]
        self.ways_by_test.push(way);
        if !unified {
            return;
        }
        let next = way.peak(size);
        if lets_go_before(left, next, room, alive.is_some()) {
            tracing::info!(
                "fill {name}: the last removal's {} GiB stay in ONNX Runtime's WebGPU context while {} open, and with this one's {} GiB at {size} are past the {} GiB free for it on unified memory: every WebGPU session let go first",
                gib_said(left.unwrap_or(0)),
                alive.unwrap_or("a session is"),
                gib_said(next),
                gib_said(room.unwrap_or(0))
            );
            let busy = self.let_go_context();
            if busy {
                tracing::info!(
                    "fill {name}: another thread's model is running, its sessions kept; what the last removal left goes once it lets them go"
                );
            }
        } else if goes_alone(way, lets_unet_go, next, room)
            && let Some(alive) = self.context_kept()
        {
            tracing::info!(
                "fill {name}: {} GiB free for it on unified memory, and {alive} open, beside which ONNX Runtime's WebGPU context would keep each of its three sessions' memory: every WebGPU session let go first",
                gib_said(room.unwrap_or(0))
            );
            if self.let_go_context() {
                tracing::info!(
                    "fill {name}: another thread's model is running, its sessions kept: the removal holds what each of its own leaves"
                );
            }
        }
        let Some(b) = beside else {
            return;
        };
        let short = way
            .peak(size)
            .saturating_add(b.during)
            .saturating_sub(b.room);
        if short == 0 {
            return;
        }
        let Some(bytes) = self.let_shelf_go(&format!("fill {name}"), short) else {
            return;
        };
        said_short_still(&format!("fill {name}"), short.saturating_sub(bytes));
    }

    /// The oldest of the shelf's bases let go for `what`, `short` bytes
    /// short beside the editor on unified memory: the bytes that went,
    /// said in the log. None with no shelf lent.
    fn let_shelf_go(&mut self, what: &str, short: u64) -> Option<u64> {
        let (went, bytes) = self.shelf_let_go.as_mut()?(short);
        tracing::info!(
            "{what}: {} GiB short beside the editor on unified memory: {went} of the shelf's bases let go, {} GiB",
            gib_said(short),
            gib_said(bytes)
        );
        Some(bytes)
    }

    /// The machine a model's guard counts its room on, where its GPU
    /// shares its memory; none on a card, whose own free figure is read
    /// instead ([`Ai::free_memory`]). A test's is what it set, never the
    /// machine running it. What the system could give is read now, not as
    /// a round began ([`Ai::set_fill_available`]): what has gone since is
    /// in it, as it is out of what is held.
    fn shared_machine(&self) -> Option<SharedMachine> {
        #[cfg(any(test, feature = "testing"))]
        let machine = self.machine_by_test;
        #[cfg(not(any(test, feature = "testing")))]
        let machine = SharedMachine::here();
        machine
    }

    /// About what the session `name` ([`Ai::other_webgpu_sessions`])
    /// holds between runs.
    fn session_holds(&self, name: &str) -> u64 {
        #[cfg(any(test, feature = "testing"))]
        if name == "a test's" {
            return self.freed_by_test;
        }
        if let Some((id, d)) = self.denoiser.as_ref().filter(|(id, _)| *id == name) {
            return greycard_ai::registry::MODELS
                .iter()
                .find(|m| m.id == *id)
                .map_or(0, |m| denoise_peak_of(m, d.tiling().tile));
        }
        session_held(name)
    }

    /// What WebGPU sessions other than `me`, the asking model's own,
    /// hold of unified memory: this one's, those lent for the round
    /// ([`Ai::lend_others`]), and what the removals left in the context
    /// while any session keeps it. None with none open; a holder on
    /// another thread ([`Elsewhere`]) counts as open, its bytes not known.
    /// And what `me` holds itself, nothing where it is not open.
    fn shared_held(&self, me: &str) -> (Option<u64>, u64) {
        let mut open = self.elsewhere.iter().any(|e| e.holds_webgpu());
        let (mut others, mut own) = (0u64, 0u64);
        for name in self.other_webgpu_sessions() {
            if name == me {
                own = self.session_holds(name);
            } else {
                open = true;
                others = others.saturating_add(self.session_holds(name));
            }
        }
        for ai in self.lent.iter().flatten() {
            for name in ai.other_webgpu_sessions() {
                open = true;
                others = others.saturating_add(ai.session_holds(name));
            }
        }
        let unet = greycard_ai::remove::unet_open();
        #[cfg(any(test, feature = "testing"))]
        let unet = unet || self.unet_by_test.is_some();
        let ais = || std::iter::once(self).chain(self.lent.iter().flatten());
        let vae = ais().any(|a| a.remove.as_ref().is_some_and(Remove::holds_vae));
        // The removals' buffers stay while any session does, `me`'s too.
        let left = unet || vae || ((open || own > 0) && ais().any(|a| a.removes_ran));
        if left {
            open = true;
            let held = ais()
                .filter_map(|a| a.remove.as_ref())
                .map(Remove::held)
                .max()
                .unwrap_or(greycard_ai::remove::UNET_ON_CARD);
            others = others.saturating_add(held);
        }
        (open.then_some(others), own)
    }

    /// The open frame's learned pair `pair`, so many bytes, lent for a
    /// learned mask: gone where the mask's model runs and is short of the
    /// room ([`Ai::fit_shared`]), else back by [`Ai::take_pair`]. The room
    /// set with it ([`Ai::set_fill_room`]) counts it as held.
    pub fn lend_pair(&mut self, pair: (crate::walk::DroppedPair, u64)) {
        self.pair_lent = Some(pair);
    }

    /// The pair lent, back, or none where it went or none was lent.
    pub fn take_pair(&mut self) -> Option<crate::walk::DroppedPair> {
        self.pair_lent.take().map(|(pair, _)| pair)
    }

    /// The room set for the window's work ([`Ai::set_fill_room`]) as it
    /// is with the pair lent let go ([`Ai::lend_pair`]).
    fn room_less_pair(&self) -> Option<crate::memory::Beside> {
        let pair = self.pair_lent.as_ref().map_or(0, |(_, bytes)| *bytes);
        self.fill_room.map(|b| crate::memory::Beside {
            room: b.room.saturating_add(pair),
            ..b
        })
    }

    /// What is free for the model `me` on unified memory as it stands,
    /// the pair lent and the shelf's bases counted as gone and the other
    /// models' sessions as staying: nothing is let go. None on a card.
    pub(crate) fn shared_free(&self, me: &str) -> Option<u64> {
        let machine = self.shared_machine()?;
        let (others, own) = self.shared_held(me);
        let others = others.unwrap_or(0);
        let room = machine.room(self.room_less_pair(), own.saturating_add(others));
        Some(room.saturating_sub(others))
    }

    /// Room for a model about to run on unified memory, `peak` bytes at
    /// its peak: counted as a removal's is ([`room_beside`]), and where
    /// it is short, what goes before a removal goes before it: the open
    /// frame's learned pair where it is lent ([`Ai::lend_pair`]), the
    /// shelf's oldest bases by as much as it is short still, and the
    /// other models' WebGPU sessions where those are not enough
    /// ([`sessions_go`]). `what` is its name
    /// in the log and `me` its session's ([`Ai::other_webgpu_sessions`]),
    /// which may go with the others: the caller loads it after. None on a
    /// card, where nothing is read or let go; else the bytes it is short
    /// of still. It is refused nothing, as a removal is not. Its figures
    /// are in the log whether it fits or not.
    pub(super) fn fit_shared(&mut self, what: &str, me: &str, peak: u64) -> Option<u64> {
        let machine = self.shared_machine()?;
        let (mut others, own) = self.shared_held(me);
        let gone = self.room_less_pair();
        let room = machine.room(gone, own.saturating_add(others.unwrap_or(0)));
        tracing::info!("{}", shared_said(what, (room, peak), others, machine));
        if sessions_go(peak, others, room) && self.let_go_for_shared(what) {
            others = None;
        }
        let held = others.unwrap_or(0);
        let taken = peak.saturating_add(held);
        let short = |b: Option<crate::memory::Beside>| {
            let b = b.unwrap_or(machine.alone());
            taken.saturating_add(b.during).saturating_sub(b.room)
        };
        let mut asked = short(self.fill_room);
        if asked > 0
            && let Some((pair, bytes)) = self.pair_lent.take()
        {
            // Freed here, before the model takes its room.
            drop(pair);
            tracing::info!(
                "{what}: {} GiB short beside the editor on unified memory: the open frame's learned pair let go, {} GiB",
                gib_said(asked),
                gib_said(bytes)
            );
            asked = short(gone);
            // Out of the room for the models after it too.
            self.fill_room = gone;
        }
        let given = if asked > 0 {
            self.let_shelf_go(what, asked).unwrap_or(0)
        } else {
            0
        };
        // Nor are the bases gone counted again for a model after it.
        if let Some(b) = self.fill_room.as_mut() {
            let went = given.min(b.shelf);
            b.room = b.room.saturating_add(went);
            b.shelf -= went;
        }
        Some(asked.saturating_sub(given).max(taken.saturating_sub(room)))
    }

    /// Every WebGPU session let go for `what`, short on unified memory
    /// ([`Ai::let_go_context`]). Not while a merge runs, whose denoiser
    /// shares the context ([`give_back_lock`]). True when they went, none
    /// kept by another thread's run.
    fn let_go_for_shared(&mut self, what: &str) -> bool {
        let Some(_hold) = give_back_lock() else {
            tracing::info!("{what}: a merge runs, and the models' sessions are kept");
            return false;
        };
        if self.let_go_context() || greycard_ai::remove::unet_open() {
            tracing::info!(
                "{what}: the WebGPU sessions let go but one in use or being opened, which keeps the memory until it is done"
            );
            return false;
        }
        self.removes_ran = false;
        for a in self.lent.iter_mut().flatten() {
            a.removes_ran = false;
        }
        tracing::info!(
            "{what}: every WebGPU session let go first; each loads again at its next use"
        );
        true
    }

    /// What keeps ONNX Runtime's one WebGPU context alive beside the
    /// remove's UNet, said for the log, or none: a session of another
    /// model here, in a model lent for the round ([`Ai::lend_others`]),
    /// or on another thread ([`Elsewhere`], where a run in flight counts
    /// as holding), or the remove's own VAE sessions, here or lent.
    pub(super) fn context_kept(&self) -> Option<&'static str> {
        if self.holds_other_webgpu_sessions() {
            Some("another model's session is")
        } else if self.lent.iter().flatten().any(|a| {
            a.holds_other_webgpu_sessions() || a.remove.as_ref().is_some_and(Remove::holds_vae)
        }) {
            Some("another of the worker's models' sessions is")
        } else if self.elsewhere.iter().any(|e| e.holds_webgpu()) {
            Some("a session on another thread is")
        } else if self.remove.as_ref().is_some_and(Remove::holds_vae) {
            Some("the remove's own VAE sessions are")
        } else {
            None
        }
    }

    /// Every WebGPU session let go, so ONNX Runtime's context ends and
    /// gives back what it kept: this one's, the lent models' (idle on
    /// this thread), the remove's VAE sessions and its held UNet, and
    /// those of the holders on other threads that have no run in flight
    /// ([`Elsewhere::let_go_webgpu`], which takes their lock without
    /// waiting and lets nothing go while a run holds it). Core ML's and
    /// the CPU's stay. True when a holder elsewhere was busy, so the
    /// context outlives this until it lets go.
    pub(super) fn let_go_context(&mut self) -> bool {
        self.drop_webgpu_sessions();
        self.refused.clear();
        if let Some(r) = self.remove.as_mut() {
            r.let_go_sessions();
        }
        for a in self.lent.iter_mut().flatten() {
            a.drop_webgpu_sessions();
            a.refused.clear();
            if let Some(r) = a.remove.as_mut() {
                r.let_go_sessions();
            }
        }
        let busy = self
            .elsewhere
            .iter()
            .fold(false, |busy, e| !e.let_go_webgpu() | busy);
        greycard_ai::remove::let_go_unet();
        #[cfg(any(test, feature = "testing"))]
        self.let_go_unet_by_test();
        greycard_ai::runtime::trim_heap();
        if !busy && let Some(r) = self.remove.as_mut() {
            r.forget_ran();
        }
        busy
    }

    /// Before a film's print of `need` bytes at its peak, of a picture
    /// of `pixels`, on a unified machine of `ram` bytes the system could
    /// give `available` of now: what the removals hold let go, with every
    /// other WebGPU session, whose context would keep its buffers, where
    /// the print does not fit beside it ([`lets_go_for_film`]). These
    /// models', those lent to them ([`Ai::lend_others`]), and `others`',
    /// the worker's that are not lent: the remove's UNet is one a
    /// process, whichever ran it. Only where a removal ran since they
    /// last went, and never while a merge runs. The next removal loads
    /// its models again. The frame is counted at rest under a film
    /// alone: what else its edit keeps is not known here. `beside` is
    /// what is held besides it, the open frame while a set's other is
    /// printed. True when they went.
    pub fn give_back_for_film(
        &mut self,
        others: &mut [&mut Ai],
        (ram, available): (u64, Option<u64>),
        (pixels, beside): (u64, u64),
        need: u64,
    ) -> bool {
        use crate::memory::{Beside, Gpu, Uses};
        let ran = |a: &Ai| a.removes_ran;
        if !(ran(self) || self.lent.iter().flatten().any(ran) || others.iter().any(|a| ran(a))) {
            return false;
        }
        let held = std::iter::once(&*self)
            .chain(self.lent.iter().flatten())
            .chain(others.iter().map(|a| &**a))
            .filter_map(|a| a.remove.as_ref())
            .map(Remove::held)
            .max()
            .unwrap_or(greycard_ai::remove::Way::FRUGAL.peak(greycard_ai::remove::MAX));
        let uses = Uses {
            film: true,
            ..Uses::NONE
        };
        let room = Beside::of(ram, pixels, Gpu::Unified, uses, beside, 0).room;
        if !lets_go_for_film(need, room, held, available) {
            return false;
        }
        let Some(_hold) = give_back_lock() else {
            return false;
        };
        let mut busy = self.let_go_context();
        for a in others.iter_mut() {
            busy |= a.let_go_context();
        }
        // A UNet still being opened is not let go: looked at again.
        let left = busy || greycard_ai::remove::unet_open();
        self.removes_ran &= left;
        for a in self.lent.iter_mut().flatten() {
            a.removes_ran &= left;
        }
        for a in others.iter_mut() {
            a.removes_ran &= left;
        }
        tracing::info!(
            "unified memory, a film's print ahead: {} GiB wanted, {} GiB free beside the frames in hand, about {} GiB of it held by the removals: {}",
            gib_said(need),
            gib_said(room),
            gib_said(held),
            if left {
                "the WebGPU sessions let go but one in use or being opened, which keeps the memory until it is done"
            } else {
                "every WebGPU session let go; the next removal loads its models again"
            }
        );
        true
    }

    /// After a removal: where nothing kept ONNX Runtime's WebGPU context
    /// alive past it ([`Ai::context_kept`], the remove's UNet held
    /// counted too), the context ended with its last session, and
    /// nothing it left is counted against the next removal.
    pub(super) fn note_context(&mut self) {
        let unet = greycard_ai::remove::unet_open();
        #[cfg(any(test, feature = "testing"))]
        let unet = unet || self.unet_by_test.is_some();
        if !unet
            && self.context_kept().is_none()
            && let Some(r) = self.remove.as_mut()
        {
            r.forget_ran();
        }
    }

    /// Whether this holds a WebGPU session in ONNX Runtime's context,
    /// the remove's VAE sessions counted ([`Elsewhere`]).
    pub fn holds_webgpu(&self) -> bool {
        self.holds_other_webgpu_sessions() || self.remove.as_ref().is_some_and(Remove::holds_vae)
    }

    /// What the system could give without swapping as a round of the
    /// window's fills begins, none after it ([`Ai::fill_available`]).
    pub fn set_fill_available(&mut self, available: Option<u64>) {
        self.fill_available = available;
    }

    /// The worker's other models lent for a round of the window's fills,
    /// in their order: what keeps ONNX Runtime's context alive is read
    /// and let go across them ([`Ai::context_kept`]).
    pub fn lend_others(&mut self, others: Vec<Option<Ai>>) {
        self.lent = others;
    }

    /// The models lent for the round back, in the order lent.
    pub fn take_others(&mut self) -> Vec<Option<Ai>> {
        std::mem::take(&mut self.lent)
    }

    /// The holders of WebGPU sessions on other threads ([`Elsewhere`]).
    pub fn set_elsewhere(&mut self, elsewhere: Vec<std::sync::Arc<dyn Elsewhere>>) {
        self.elsewhere = elsewhere;
    }

    /// Whether this holds a session other than the remove's in ONNX
    /// Runtime's one WebGPU context, whose buffer cache keeps what the
    /// remove's let go: LaMa's, the learned denoiser's, a mask's
    /// model's, or the depth model's, on WebGPU. Core ML's and the
    /// CPU's are not in it.
    pub fn holds_other_webgpu_sessions(&self) -> bool {
        self.other_webgpu_sessions().next().is_some()
    }

    /// Those sessions by name, the denoiser's by its tier's.
    pub(super) fn other_webgpu_sessions(&self) -> impl Iterator<Item = &'static str> {
        let web = |p: Provider| p == Provider::WebGpu;
        let pair = |(a, b): (Provider, Provider)| web(a) || web(b);
        let held = |name: &'static str, on: Option<bool>| on.unwrap_or(false).then_some(name);
        // A test's sessions holding the card back are WebGPU's.
        #[cfg(any(test, feature = "testing"))]
        let by_test = held("a test's", Some(self.freed_by_test > 0));
        #[cfg(not(any(test, feature = "testing")))]
        let by_test = None;
        [
            held("subject", self.subject.as_ref().map(|m| web(m.provider()))),
            held("sky", self.sky.as_ref().map(|m| web(m.provider()))),
            held("fill", self.fill.as_ref().map(|m| web(m.provider()))),
            self.denoiser
                .as_ref()
                .and_then(|(tier, d)| web(d.provider()).then_some(*tier)),
            held("sam", self.sam.as_ref().map(|m| pair(m.providers()))),
            held("sam3", self.sam3.as_ref().map(|m| pair(m.providers()))),
            held(
                "depth",
                self.depth_session.as_ref().map(|d| web(d.provider())),
            ),
            by_test,
        ]
        .into_iter()
        .flatten()
    }

    /// Every WebGPU session but the remove's dropped
    /// ([`Ai::holds_other_webgpu_sessions`]); Core ML's and the CPU's
    /// stay, and what any made is kept, as [`Ai::drop_sessions`] keeps it.
    pub(super) fn drop_webgpu_sessions(&mut self) {
        let web = |p: Provider| p == Provider::WebGpu;
        let pair = |(a, b): (Provider, Provider)| web(a) || web(b);
        if self.subject.as_ref().is_some_and(|m| web(m.provider())) {
            self.subject = None;
        }
        if self.sky.as_ref().is_some_and(|m| web(m.provider())) {
            self.sky = None;
        }
        if self.fill.as_ref().is_some_and(|m| web(m.provider())) {
            self.fill = None;
        }
        if self
            .denoiser
            .as_ref()
            .is_some_and(|(_, d)| web(d.provider()))
        {
            self.denoiser = None;
        }
        if self.sam.as_ref().is_some_and(|m| pair(m.providers())) {
            self.sam = None;
        }
        if self.sam3.as_ref().is_some_and(|m| pair(m.providers())) {
            self.sam3 = None;
        }
        if self
            .depth_session
            .as_ref()
            .is_some_and(|d| web(d.provider()))
        {
            self.depth_session = None;
        }
        #[cfg(any(test, feature = "testing"))]
        {
            self.freed_by_test = 0;
        }
    }
}

#[cfg(test)]
mod tests;
