//! The worker's side of the remove on unified memory
//! ([`crate::ai::give_back_unified`]): what is free beside the editor
//! for a round of the window's fills, the shelf lent to the open
//! frame's models for it, and the give-back at a round's end and on
//! leaving the frame. Off unified memory none of it reads anything: the
//! card's give-back ([`crate::ai::give_back_card`]) is the one there.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::base::FrameKept;
use super::shelf::Shelf;
use super::{Ai, Queue};

/// [`crate::ai::give_back_unified`] over the worker's models at
/// `moment`, as the card's give-back asks [`crate::ai::give_back_card`].
pub(super) fn give_back_after_fills(
    ai: &mut Ai,
    others: [&mut Option<Ai>; 3],
    beside: Option<crate::memory::Beside>,
    moment: crate::ai::Moment,
    lock: &Mutex<Queue>,
) -> bool {
    let mut all: Vec<&mut Ai> = vec![ai];
    all.extend(others.into_iter().filter_map(Option::as_mut));
    let gave = crate::ai::give_back_unified(&mut all, beside, moment);
    #[cfg(test)]
    if gave {
        let mut q = lock.lock().expect("worker queue");
        let begun = q.ran_at_by_test.len();
        q.unified_gave_by_test.push(begun);
        let landed = q.landed.as_ref().map(|(g, _)| *g);
        q.unified_gave_landed_by_test.push(landed);
    }
    #[cfg(not(test))]
    let _ = lock;
    gave
}

/// What lets the oldest bases of the shelf `lent` go for so many bytes,
/// never the open frame's (`open`), for the open frame's models
/// ([`crate::ai::Ai::set_shelf_let_go`]).
pub(super) fn shelf_let_go(
    lent: &Arc<Mutex<Option<Shelf>>>,
    open: Option<PathBuf>,
) -> crate::ai::ShelfLetGo {
    let lent = lent.clone();
    Box::new(move |bytes| {
        lent.lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .map_or((0, 0), |s| s.let_go_oldest(bytes, open.as_deref()))
    })
}

/// The shelf lent for a round of fills, back.
pub(super) fn take_lent(lent: &Arc<Mutex<Option<Shelf>>>) -> Option<Shelf> {
    lent.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Whether the open frame's learned pair, `pair` bytes, goes before a
/// removal with `beside` free of the machine: where a removal run the
/// machine's own way, `peak` bytes at its most, with what the frame's
/// work takes meanwhile, does not fit beside the pair. The account does
/// not count the pair of a frame whose denoiser is on (24 bytes a pixel,
/// 2.3 GiB at 102 MP), and it goes before the shelf's bases do: a move of
/// the strength makes it again, from the denoiser's answer on the disk.
pub(super) fn pair_goes(pair: u64, beside: crate::memory::Beside, peak: u64) -> bool {
    pair > 0 && beside.room < peak.saturating_add(beside.during).saturating_add(pair)
}

/// The open frame's learned pair let go, freed here, before a round of
/// its fills on unified memory short of the room for its largest, a
/// removal where there is one ([`pair_goes`]); never one with no base
/// kept after it, which the round starts from. The bytes that went. A
/// pair resting with the denoiser off goes before every round, asked or
/// not. A learned mask's goes by [`lend_mask_room`].
pub(super) fn let_go_pair(
    base: Option<&mut FrameKept>,
    edit: &greycard_edit::Edit,
    here: Here,
    beside: Option<crate::memory::Beside>,
) -> u64 {
    let mut fills = edit
        .retouch
        .patches
        .iter()
        .filter(|p| edit.retouch.enabled && p.method == greycard_edit::retouch::Method::Fill)
        .peekable();
    if fills.peek().is_none() {
        return 0;
    }
    let (what, peak) = if fills.any(|p| p.remove) {
        ("a removal", here.removal_peak())
    } else {
        // Patch's fills are LaMa's, a smaller model.
        ("a fill", here.fitted_ram().map(|_| crate::ai::lama_peak()))
    };
    let (Some(base), Some(beside), Some(peak)) = (base, beside, peak) else {
        return 0;
    };
    if !base.kept.holds(crate::stages::Keep::Base) {
        return 0;
    }
    let pair = base.kept.pair_bytes();
    if !pair_goes(pair, beside, peak) {
        return 0;
    }
    drop(base.kept.drop_pair());
    tracing::info!(
        "{what} on unified memory, {} GiB free beside the editor and {} wanted: the open frame's learned pair let go, {} GiB",
        crate::ai::gib_said(beside.room.saturating_sub(pair)),
        crate::ai::gib_said(peak.saturating_add(beside.during)),
        crate::ai::gib_said(pair)
    );
    pair
}

/// The room lent to the open frame's models for a develop or a mask on
/// unified memory, as a round of fills lends it: what is free `beside`
/// the editor, and the shelf, whose oldest bases a model short of room lets go ([`crate::ai::Ai::fit_shared`]).
/// The shelf comes back by [`take_room`]. Nothing is lent, read, or
/// changed where `beside` is none: on a card.
pub(super) fn lend_room(
    ai: &mut Ai,
    shelf: &mut Option<Shelf>,
    open: Option<PathBuf>,
    beside: Option<crate::memory::Beside>,
) -> Option<Arc<Mutex<Option<Shelf>>>> {
    beside?;
    #[cfg(test)]
    ai.rooms_lent_by_test.extend(beside);
    ai.set_fill_room(beside);
    let lent = Arc::new(Mutex::new(shelf.take()));
    ai.set_shelf_let_go(Some(shelf_let_go(&lent, open)));
    Some(lent)
}

/// What [`lend_room`] lent, back.
pub(super) fn take_room(
    ai: &mut Ai,
    lent: &mut Option<Arc<Mutex<Option<Shelf>>>>,
    shelf: &mut Option<Shelf>,
) {
    let Some(lent) = lent.take() else {
        return;
    };
    ai.set_shelf_let_go(None);
    ai.set_fill_room(None);
    *shelf = take_lent(&lent);
}

/// The worker's other models (`slots`, the masks', a person's, a
/// set's) taken, in that order, to lend to the open frame's for a round
/// of its fills ([`crate::ai::Ai::lend_others`]).
pub(super) fn lend_others(slots: [&mut Option<Ai>; 3]) -> Vec<Option<Ai>> {
    slots.into_iter().map(Option::take).collect()
}

/// The models lent for a round back in their slots, in the order lent.
/// Nothing when none was lent.
pub(super) fn take_others(others: Vec<Option<Ai>>, slots: [&mut Option<Ai>; 3]) {
    if others.is_empty() {
        return;
    }
    for (slot, ai) in slots.into_iter().zip(others) {
        *slot = ai;
    }
}

/// What the worker reads of the machine for the remove's room: its
/// memory, and whether its GPU shares it (as the adapter says once it
/// has been asked for).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Here {
    pub ram: Option<u64>,
    pub unified: Option<bool>,
}

impl Here {
    /// This machine, as production reads it: never blocking on the
    /// adapter's probe ([`greycard_ai::runtime::webgpu_unified_if_probed`]).
    pub(super) fn now() -> Self {
        Here {
            ram: greycard_ai::ram::physical(),
            unified: greycard_ai::runtime::webgpu_unified_if_probed(),
        }
    }

    /// The machine a worker reads: a test's where it set one (`by_test`);
    /// in a test build (the testing feature's too) none otherwise,
    /// whatever the machine running it, a Mac's included; else this
    /// machine.
    pub(super) fn of(by_test: Option<Here>) -> Self {
        by_test.unwrap_or_else(|| {
            if cfg!(any(test, feature = "testing")) {
                Here::default()
            } else {
                Here::now()
            }
        })
    }

    /// The machine's memory where the remove's room is fitted and its
    /// sessions given back ([`greycard_ai::remove::fits_room`]): unified
    /// memory, a Mac's or an integrated GPU's. None on a card, with no
    /// adapter asked yet, or where the system will not say.
    pub(super) fn fitted_ram(self) -> Option<u64> {
        self.ram
            .filter(|_| greycard_ai::remove::fits_room(self.unified))
    }

    /// This machine, its GPU counted as sharing the memory where no
    /// adapter was asked for the models yet and the engine's own device
    /// does (`gpu`): the first removal of a session.
    pub(super) fn or_by(self, gpu: Option<&greycard_gpu::Context>) -> Self {
        let shares = || (super::shelf::Gpu::of(gpu) == super::shelf::Gpu::Unified).then_some(true);
        Here {
            unified: self.unified.or_else(shares),
            ..self
        }
    }

    /// What a removal takes at its most on this machine by the machine's
    /// own way ([`greycard_ai::remove::policy`]), where its way is fitted
    /// to the room ([`Here::fitted_ram`]).
    pub(super) fn removal_peak(self) -> Option<u64> {
        use greycard_ai::remove::{APPLE, MAX, Machine, Way, policy};
        let ram = self.fitted_ram()?;
        let machine = Machine::sized(Some(ram), self.unified, APPLE);
        let var = |name| std::env::var(name).ok();
        let p = policy(
            Some(machine),
            var("GREYCARD_REMOVE_RESIDENT").as_deref(),
            var("GREYCARD_REMOVE_TILED").as_deref(),
        );
        Some(
            Way {
                memory: p.memory,
                vae: p.vae,
            }
            .peak(MAX),
        )
    }

    /// The machine's memory for a round of fills, whatever its GPU: the
    /// remove itself, once loaded, says whether its room is fitted
    /// ([`crate::ai::Ai::set_fill_room`]).
    pub(super) fn fill_ram(self) -> Option<u64> {
        self.ram
    }
}

/// What the system could give now without swapping
/// ([`greycard_ai::ram::available`]), or a test's figure; a test build
/// reads no system's.
pub(super) fn available_now(by_test: Option<u64>) -> Option<u64> {
    by_test.or_else(|| {
        if cfg!(any(test, feature = "testing")) {
            None
        } else {
            greycard_ai::ram::available()
        }
    })
}

/// What is free beside the editor on a machine of `ram` bytes
/// ([`crate::memory::Beside`]): beside the frame of `facts` under
/// `edit` (the open frame's base, under the edit of its last develop,
/// or a frame just read and not yet developed), and the shelf's bases,
/// those of the open file at `open` kept from what may be let go. None
/// without the memory or a frame.
pub(super) fn beside_of(
    ram: Option<u64>,
    open: Option<&Path>,
    frame: Option<(&crate::stages::Facts, &greycard_edit::Edit)>,
    shelf: Option<&Shelf>,
    gpu: Option<&greycard_gpu::Context>,
) -> Option<crate::memory::Beside> {
    let ram = ram?;
    let (facts, edit) = frame?;
    Some(crate::memory::Beside::of(
        ram,
        crate::memory::pixels(facts),
        super::shelf::Gpu::of(gpu),
        super::shelf::Uses::of(edit),
        shelf.map_or(0, Shelf::bytes),
        shelf.map_or(0, |s| s.bytes_but(open)),
    ))
}

/// The open frame's base as [`beside_of`] reads it: its facts, and the
/// edit of its last develop.
pub(super) fn kept_frame(
    base: Option<&FrameKept>,
) -> Option<(&crate::stages::Facts, &greycard_edit::Edit)> {
    let b = base?;
    Some((
        &b.facts,
        b.developed_as.as_ref().map_or(&b.edit, |(e, _)| e),
    ))
}

/// The bytes the open frame holds at rest under the edit of its last
/// develop ([`crate::memory::Cost::charged`]), none with none open.
pub(super) fn open_bytes(base: Option<&FrameKept>, gpu: Option<&greycard_gpu::Context>) -> u64 {
    kept_frame(base).map_or(0, |(facts, edit)| {
        crate::memory::COST
            .charged(
                crate::memory::pixels(facts),
                super::shelf::Gpu::of(gpu),
                super::shelf::Uses::of(edit),
            )
            .0
    })
}

/// [`beside_of`] where the room is fitted alone ([`Here::fitted_ram`]).
pub(super) fn unified_beside(
    here: Here,
    open: Option<&Path>,
    frame: Option<(&crate::stages::Facts, &greycard_edit::Edit)>,
    shelf: Option<&Shelf>,
    gpu: Option<&greycard_gpu::Context>,
) -> Option<crate::memory::Beside> {
    beside_of(here.fitted_ram(), open, frame, shelf, gpu)
}

/// [`unified_beside`] for a develop or a mask of the open frame, its GPU
/// read from the engine's own device where no adapter was asked for the
/// models yet ([`Here::or_by`]). A develop's learned denoiser runs with
/// no pair beside it: a walk that comes to the network has let go of the
/// one of the edit before ([`crate::walk::Kept`]).
pub(super) fn beside_model(
    here: Here,
    open: Option<&Path>,
    frame: Option<(&crate::stages::Facts, &greycard_edit::Edit)>,
    shelf: Option<&Shelf>,
    gpu: Option<&greycard_gpu::Context>,
) -> Option<crate::memory::Beside> {
    unified_beside(here.or_by(gpu), open, frame, shelf, gpu)
}

/// The room lent for a learned mask of the open frame, as [`lend_room`]
/// lends it, and the frame's learned pair with it, counted as held: it
/// goes first, and only once a model about to run is short of the room
/// beside it, since a mask kept from before runs none. Never one with no
/// base kept after it. Back by [`take_mask_room`]. Nothing is lent on a
/// card, nor for a mask no model makes (`learned`).
pub(super) fn lend_mask_room(
    ai: &mut Ai,
    shelf: &mut Option<Shelf>,
    base: Option<&mut FrameKept>,
    learned: bool,
    (here, gpu): (Here, Option<&greycard_gpu::Context>),
    open: Option<PathBuf>,
) -> Option<Arc<Mutex<Option<Shelf>>>> {
    let base = base.filter(|_| learned)?;
    let whole = beside_model(
        here,
        open.as_deref(),
        kept_frame(Some(&*base)),
        shelf.as_ref(),
        gpu,
    )?;
    let pair = base.kept.pair_bytes();
    let beside = crate::memory::Beside {
        room: whole.room.saturating_sub(pair),
        ..whole
    };
    // What the pair's going gives back, past nothing free.
    let gives = whole.room - beside.room;
    if pair > 0 && base.kept.holds(crate::stages::Keep::Base) {
        ai.lend_pair((base.kept.drop_pair(), gives));
    }
    lend_room(ai, shelf, open, Some(beside))
}

/// What [`lend_mask_room`] lent, back: the pair in the frame it was of,
/// where it did not go.
pub(super) fn take_mask_room(
    ai: &mut Ai,
    lent: &mut Option<Arc<Mutex<Option<Shelf>>>>,
    shelf: &mut Option<Shelf>,
    base: Option<&mut FrameKept>,
) {
    if let (Some(pair), Some(base)) = (ai.take_pair(), base) {
        base.kept.keep_pair(pair);
    }
    take_room(ai, lent, shelf);
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: u64 = 1 << 30;

    /// The room is read on unified memory, whoever made it: a discrete
    /// card and an adapter not yet asked read none, as before; a round's
    /// fills read the machine's memory on every machine.
    #[test]
    fn the_room_is_read_on_unified_memory() {
        let unified = Here {
            ram: Some(24 * G),
            unified: Some(true),
        };
        assert_eq!(unified.fitted_ram(), Some(24 * G));
        for other in [
            Here {
                unified: Some(false),
                ..unified
            },
            Here {
                unified: None,
                ..unified
            },
            Here {
                ram: None,
                ..unified
            },
        ] {
            assert_eq!(other.fitted_ram(), None, "{other:?}");
            assert_eq!(other.fill_ram(), other.ram);
        }
        // A test's machine where it set one, none where it did not.
        assert_eq!(Here::of(Some(unified)), unified);
        assert_eq!(Here::of(None), Here::default());
    }

    /// The open frame's learned pair goes before a removal that would not
    /// fit beside it: the owner's 102 MP frame on a 24 GB Mac, the shelf
    /// full or empty. With room for both it stays, as it does where there
    /// is none to let go.
    #[test]
    fn a_learned_pair_goes_only_where_a_removal_does_not_fit_beside_it() {
        use crate::memory::{Beside, Gpu, Uses};
        let here = |gib: u64| Here {
            ram: Some(gib * G),
            unified: Some(true),
        };
        let goes = |gib: u64, px: u64, shelf: u64, pair: u64| {
            let beside = Beside::of(gib * G, px, Gpu::Unified, Uses::NONE, shelf, shelf);
            pair_goes(pair, beside, here(gib).removal_peak().expect("unified"))
        };
        let (large, small) = (8736 * 11648, 6000 * 4000);
        for shelf in [0, 329 * G / 100] {
            assert!(goes(24, large, shelf, 24 * large), "{shelf}");
        }
        assert!(!goes(24, large, 0, 0), "no pair");
        assert!(!goes(24, small, 0, 24 * small));
        assert!(!goes(64, large, 4 * G, 24 * large));
        // To the byte.
        let beside = Beside {
            room: 12 * G,
            during: G,
            need: G,
            shelf: 0,
        };
        assert!(!pair_goes(2 * G, beside, 9 * G));
        assert!(pair_goes(2 * G + 1, beside, 9 * G));
        // On a card the way is not fitted, and nothing is asked.
        let card = Here {
            unified: Some(false),
            ..here(24)
        };
        assert_eq!(card.removal_peak(), None);
        assert_eq!(card.or_by(None), card);
    }

    /// The shelf lent for a develop or a mask comes back whole, and
    /// nothing is lent, set, or taken where there is no room to reckon:
    /// on a card.
    #[test]
    fn the_room_lent_comes_back() {
        let beside = crate::memory::Beside {
            room: 4 << 30,
            during: 0,
            need: 0,
            shelf: 0,
        };
        for (lends, to) in [(true, Some(beside)), (false, None)] {
            let mut ai = Ai::for_test(greycard_ai::Store::at("no-store"), Vec::new());
            ai.machine_by_test = Some(crate::ai::SharedMachine {
                ram: 24 << 30,
                available: None,
                apple: true,
            });
            let before = ai.shared_free("sky");
            let mut shelf = Some(Shelf::new(super::super::shelf::Budget::Bytes(1 << 30)));
            let mut lent = lend_room(&mut ai, &mut shelf, None, to);
            assert_eq!(lent.is_some(), lends);
            assert_eq!(shelf.is_none(), lends);
            assert_eq!(ai.rooms_lent_by_test.len(), usize::from(lends));
            assert_eq!(ai.shared_free("sky") == before, !lends);
            take_room(&mut ai, &mut lent, &mut shelf);
            assert!(shelf.is_some() && lent.is_none());
            assert_eq!(ai.shared_free("sky"), before);
        }
    }
}
