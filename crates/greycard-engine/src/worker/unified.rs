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
}
