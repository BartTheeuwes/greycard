use super::*;
use crate::ai::test_support::{GIB, remove_patch};

/// ONNX Runtime's one WebGPU context as the give-back meets it, and
/// the sessions outside it: the WebGPU sessions open and what each
/// holds, the buffers those let go kept in the context's cache while
/// any other WebGPU session lives, every byte of it returned only
/// when the last goes; a session outside the context (Core ML's)
/// returns its own bytes when dropped, and nothing of the cache.
struct Context {
    open: Vec<(&'static str, u64, bool)>,
    cached: u64,
}

impl Context {
    /// The sessions whose name `going` picks dropped: the bytes the
    /// machine gets back.
    fn drop_where(&mut self, going: impl Fn(&str) -> bool) -> u64 {
        let (gone, kept): (Vec<_>, Vec<_>) = self.open.iter().partition(|(n, ..)| going(n));
        self.open = kept;
        let outside: u64 = gone
            .iter()
            .filter(|(.., web)| !web)
            .map(|(_, b, _)| b)
            .sum();
        self.cached += gone
            .iter()
            .filter(|(.., web)| *web)
            .map(|(_, b, _)| b)
            .sum::<u64>();
        if self.open.iter().any(|(.., web)| *web) {
            outside
        } else {
            outside + std::mem::take(&mut self.cached)
        }
    }
}

/// The remove's sessions on unified memory: on leaving a frame let
/// go where what they hold leaves its work short, kept where another
/// WebGPU session would keep their buffers anyway; over a round let
/// go on the system's pressure alone, the other WebGPU sessions with
/// them, never Core ML's. Each release chosen returns what the
/// removals held, in a context that keeps released buffers as ONNX
/// Runtime's does, and drops no session outside it.
#[test]
fn the_remove_lets_go_only_what_returns_memory() {
    use crate::memory::Beside;
    let held = 9 * GIB;
    let roomy = Beside {
        room: 12 * GIB,
        during: GIB,
        need: GIB,
        shelf: 0,
    };
    let short = Beside {
        room: 9 * GIB,
        ..roomy
    };
    let calm = Moment::RoundOver(Some(8 * GIB));
    let pressed = Moment::RoundOver(Some(GIB / 4));
    let unknown = Moment::RoundOver(None);
    let left = Moment::Left(None);
    assert_eq!(
        unified_release(left, roomy, held, true, true),
        Release::Keep
    );
    assert_eq!(
        unified_release(left, short, held, true, false),
        Release::Remove
    );
    assert_eq!(
        unified_release(left, short, held, true, true),
        Release::Blocked
    );
    assert_eq!(
        unified_release(left, short, held, false, true),
        Release::Blocked
    );
    assert_eq!(
        unified_release(left, short, held, false, false),
        Release::Nothing
    );
    // A shelf that would cover the frame's work keeps them; pressure
    // lets them go whatever the room.
    let shelved = Beside {
        shelf: 2 * GIB,
        ..short
    };
    assert_eq!(
        unified_release(left, shelved, held, true, false),
        Release::Keep
    );
    let left_pressed = Moment::Left(Some(GIB));
    assert_eq!(
        unified_release(left_pressed, roomy, held, true, false),
        Release::Remove
    );
    assert_eq!(
        unified_release(left_pressed, roomy, held, true, true),
        Release::RemoveAndWebGpu
    );
    for moment in [calm, unknown] {
        for beside in [roomy, short] {
            assert_eq!(
                unified_release(moment, beside, held, true, true),
                Release::Keep
            );
        }
    }
    assert_eq!(
        unified_release(pressed, roomy, held, true, false),
        Release::Remove
    );
    assert_eq!(
        unified_release(pressed, roomy, held, true, true),
        Release::RemoveAndWebGpu
    );
    assert_eq!(
        unified_release(pressed, roomy, held, false, true),
        Release::RemoveAndWebGpu
    );
    // On leaving, pressure is what the next frame's work wants and the
    // margin; at a round's end, with the frame that used them still
    // open, the margin alone: short of the frame's work but not of the
    // margin, they are kept (a 16 GB Mac's three single removals load
    // the UNet once).
    let need = roomy.need + PRESSURE_MARGIN;
    for (moment, release) in [
        (Moment::Left(Some(need)), Release::Keep),
        (Moment::Left(Some(need - 1)), Release::Remove),
        (Moment::RoundOver(Some(need - 1)), Release::Keep),
        (Moment::RoundOver(Some(PRESSURE_MARGIN)), Release::Keep),
        (
            Moment::RoundOver(Some(PRESSURE_MARGIN - 1)),
            Release::Remove,
        ),
    ] {
        assert_eq!(
            unified_release(moment, roomy, held, true, false),
            release,
            "{moment:?}"
        );
    }
    for moment in [left, calm, pressed] {
        for remove in [false, true] {
            for others in [false, true] {
                for core_ml in [false, true] {
                    let mut open = Vec::new();
                    // The remove's held UNet, or the buffers its
                    // sessions let go cached beside another.
                    let cached = if remove {
                        open.push(("unet", 5 * GIB, true));
                        4 * GIB
                    } else if others {
                        held
                    } else {
                        0
                    };
                    if others {
                        open.push(("lama", GIB, true));
                    }
                    if core_ml {
                        open.push(("denoiser on Core ML", GIB, false));
                    }
                    let mut context = Context { open, cached };
                    let release = unified_release(moment, short, held, remove, others);
                    let back = match release {
                        Release::Nothing | Release::Keep | Release::Blocked => 0,
                        Release::Remove => context.drop_where(|n| n == "unet"),
                        Release::RemoveAndWebGpu => {
                            context.drop_where(|n| n == "unet" || n == "lama")
                        }
                    };
                    let what = format!("{moment:?} {remove} {others} {core_ml}: {release:?}");
                    if matches!(release, Release::Remove | Release::RemoveAndWebGpu) {
                        assert!(back >= held, "{what}: {back}");
                    }
                    // Core ML's session is never let go.
                    assert_eq!(
                        context.open.iter().any(|(n, ..)| n.contains("Core ML")),
                        core_ml,
                        "{what}"
                    );
                }
            }
        }
    }
    // The remove's alone beside another WebGPU session gives nothing
    // back; beside a Core ML one, all of it.
    let mut beside = Context {
        open: vec![("unet", 5 * GIB, true), ("lama", GIB, true)],
        cached: 4 * GIB,
    };
    assert_eq!(beside.drop_where(|n| n == "unet"), 0);
    let mut apart = Context {
        open: vec![("unet", 5 * GIB, true), ("denoiser", GIB, false)],
        cached: 4 * GIB,
    };
    assert_eq!(apart.drop_where(|n| n == "unet"), 9 * GIB);
}

/// The give-back on unified memory: nothing off it (no room known),
/// after a round with no removal (LaMa's, or fills kept), or while
/// a merge runs; on leaving, the remove's let go where short and
/// they are the only WebGPU ones, kept beside another; over a round,
/// kept without pressure, and under it the remove's and the other
/// WebGPU sessions let go, a Core ML session kept.
#[test]
fn the_give_back_on_unified_memory() {
    use crate::memory::Beside;
    let short = Some(Beside {
        room: 4 * GIB,
        during: GIB,
        need: 2 * GIB,
        shelf: 0,
    });
    let roomy = Some(Beside {
        room: 64 * GIB,
        during: GIB,
        need: 2 * GIB,
        shelf: 0,
    });
    let calm = Moment::RoundOver(Some(16 * GIB));
    let pressed = Moment::RoundOver(Some(GIB / 4));
    let image = WorkingImage::new(200, 100);
    let unified = |freed: u64| {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        ai.freed_by_test = freed;
        ai.unet_by_test = Some((1024, 5 * GIB));
        ai
    };
    let made = |ai: &mut Ai, id| {
        let patch = remove_patch(id);
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(&patch, &region, &image).expect("made");
    };
    let mut ai = unified(0);
    made(&mut ai, 1);
    assert!(ai.removes_ran());
    assert!(!give_back_unified(&mut [&mut ai], None, Moment::Left(None)));
    assert!(ai.removes_ran() && ai.unet_by_test.is_some());
    let merge = MergeRunning::new();
    assert!(!give_back_unified(
        &mut [&mut ai],
        short,
        Moment::Left(None)
    ));
    drop(merge);
    assert!(ai.unet_by_test.is_some());
    // Kept with room, and over a round without pressure however short.
    assert!(!give_back_unified(
        &mut [&mut ai],
        roomy,
        Moment::Left(None)
    ));
    assert!(!give_back_unified(&mut [&mut ai], short, calm));
    assert!(ai.removes_ran() && ai.unet_by_test.is_some());
    // Left short, the only WebGPU session: it goes.
    assert!(give_back_unified(&mut [&mut ai], short, Moment::Left(None)));
    assert!(ai.unet_by_test.is_none() && ai.remove.is_none() && !ai.removes_ran());
    assert!(!give_back_unified(&mut [&mut ai], short, pressed));

    // Left short beside LaMa's WebGPU session: kept, as the drop
    // would give nothing back.
    let mut beside = unified(GIB);
    made(&mut beside, 2);
    assert!(!give_back_unified(
        &mut [&mut beside],
        short,
        Moment::Left(None)
    ));
    assert!(beside.unet_by_test.is_some() && beside.freed_by_test == GIB);
    // Under pressure the remove's and the WebGPU session go; the
    // Core ML session stays.
    beside.core_ml_by_test = true;
    let mut other = unified(0);
    other.unet_by_test = None;
    other.freed_by_test = GIB;
    assert!(give_back_unified(
        &mut [&mut beside, &mut other],
        roomy,
        pressed
    ));
    assert!(beside.unet_by_test.is_none() && beside.freed_by_test == 0);
    assert_eq!(other.freed_by_test, 0);
    assert!(beside.core_ml_by_test && beside.holds_sessions());
    assert!(!beside.holds_other_webgpu_sessions());

    // LaMa's fills are not the remove's: nothing is looked at.
    let mut lama = unified(GIB);
    let patch = Patch {
        remove: false,
        ..remove_patch(4)
    };
    let region = patch.region(image.width, image.height).unwrap();
    lama.fill(&patch, &region, &image).expect("made");
    assert!(!lama.removes_ran());
    assert!(!give_back_unified(&mut [&mut lama], short, pressed));
    assert!(lama.unet_by_test.is_some() && lama.freed_by_test == GIB);
}

/// A removal about to run has its remove fitted to the room at the
/// side it runs at, on unified memory, a Mac's or another's, and the
/// shelf's bases let go for exactly what the way fitted is still short
/// of at that side's peak; with room, none. LaMa's fill, a fill kept,
/// and a discrete card's removal fit nothing and let none go.
#[test]
fn a_removal_is_fitted_and_the_shelf_let_go_for_it() {
    use crate::memory::Beside;
    use greycard_ai::remove::{MAX, Machine, Remove, Way};
    let image = WorkingImage::new(200, 100);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let with = |unified: bool, apple: bool, beside: Beside| {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        ai.remove = Some(Remove::for_test(
            Some(Machine {
                memory: Some(24 * GIB),
                unified: Some(unified),
                source: None,
            }),
            apple,
        ));
        ai.set_fill_room(Some(beside));
        let asked = asked.clone();
        ai.set_shelf_let_go(Some(Box::new(move |bytes| {
            asked.lock().unwrap().push(bytes);
            (1, bytes)
        })));
        ai
    };
    let fill = |ai: &mut Ai, patch: &Patch| {
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(patch, &region, &image).expect("made");
        ai.ran_at_by_test.last().expect("begun").1
    };
    let [_, whole, _, frugal] = Way::LADDER;
    let short = Beside {
        room: 5 * GIB,
        during: 2 * GIB,
        need: 4 * GIB,
        shelf: 0,
    };
    // Short: fitted to one session at a time, and the shelf asked for
    // what it still lacks at the side it runs at: this window's is 512,
    // and asks less than a run at 1024 would.
    let mut ai = with(true, true, short);
    let side = fill(&mut ai, &remove_patch(1));
    assert_eq!(side, 512);
    assert_eq!(ai.ways_by_test, [frugal]);
    let lacks = frugal.peak(side) + 2 * GIB - 5 * GIB;
    assert_eq!(*asked.lock().unwrap(), [lacks]);
    assert!(lacks < frugal.peak(MAX) + 2 * GIB - 5 * GIB);
    // What it holds after is that run's.
    assert_eq!(ai.held_beside(true), frugal.peak(side));
    // Kept: nothing fitted, nothing let go.
    fill(&mut ai, &remove_patch(1));
    assert_eq!(ai.ways_by_test, [frugal]);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // LaMa's: neither.
    let lama = Patch {
        remove: false,
        ..remove_patch(2)
    };
    fill(&mut ai, &lama);
    assert_eq!(ai.ways_by_test, [frugal]);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // With room: the machine's way, and the shelf kept.
    asked.lock().unwrap().clear();
    let roomy = Beside {
        room: 16 * GIB,
        ..short
    };
    let mut ai = with(true, true, roomy);
    fill(&mut ai, &remove_patch(3));
    assert_eq!(ai.ways_by_test, [whole]);
    assert!(asked.lock().unwrap().is_empty());
    // A shelf to let go: the machine's way kept, and the shelf asked
    // for what that way lacks.
    asked.lock().unwrap().clear();
    let shelved = Beside {
        shelf: 8 * GIB,
        ..short
    };
    let mut ai = with(true, true, shelved);
    let side = fill(&mut ai, &remove_patch(5));
    assert_eq!(ai.ways_by_test, [whole]);
    assert_eq!(
        *asked.lock().unwrap(),
        [whole.peak(side) + 2 * GIB - 5 * GIB]
    );
    asked.lock().unwrap().clear();
    // Unified memory not Apple's (an integrated GPU on Linux or
    // Windows): fitted and let go for as a Mac's, here within its share.
    let mut shared = with(true, false, short);
    let side = fill(&mut shared, &remove_patch(6));
    assert_eq!(shared.ways_by_test, [frugal]);
    assert_eq!(
        *asked.lock().unwrap(),
        [frugal.peak(side) + 2 * GIB - 5 * GIB]
    );
    assert_eq!(shared.held_beside(true), frugal.peak(side));
    asked.lock().unwrap().clear();
    // A discrete card's: its own way, nothing let go, and nothing
    // counted held.
    for (unified, apple) in [(false, true), (false, false)] {
        let mut card = with(unified, apple, short);
        let way = card.remove.as_ref().unwrap().way();
        fill(&mut card, &remove_patch(4));
        assert_eq!(card.ways_by_test, [way], "{unified} {apple}");
        assert!(asked.lock().unwrap().is_empty(), "{unified} {apple}");
        assert_eq!(card.held_beside(true), 0);
    }
}

/// A removal whose model will not load holds nothing: no removal is
/// counted run, nothing is counted held beside the editor, so the
/// prefetch is not starved, and the give-back has nothing to look at,
/// whatever other WebGPU session (LaMa's) is open. A remove loaded with
/// none run holds nothing either.
#[test]
fn a_removal_that_failed_to_load_holds_nothing() {
    use crate::memory::Beside;
    let image = WorkingImage::new(200, 100);
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.fill_by_test = Some(-1.0);
    // LaMa's WebGPU session open.
    ai.freed_by_test = GIB;
    let patch = remove_patch(1);
    let region = patch.region(image.width, image.height).unwrap();
    assert!(ai.fill(&patch, &region, &image).is_err());
    assert!(!ai.removes_ran());
    assert_eq!(ai.held_beside(true), 0);
    let short = Some(Beside {
        room: GIB,
        during: GIB,
        need: 2 * GIB,
        shelf: 0,
    });
    assert!(!give_back_unified(
        &mut [&mut ai],
        short,
        Moment::Left(None)
    ));
    assert_eq!(ai.freed_by_test, GIB);
    // Counted run with no remove loaded: still nothing held.
    ai.set_removes_ran_by_test(true);
    assert_eq!(ai.held_beside(true), 0);
}

/// Every WebGPU session goes before a removal only where the last ran
/// other graphs, something keeps ONNX Runtime's context alive, and what
/// the last left with the next's peak is past the room.
#[test]
fn what_goes_before_a_removal_of_other_graphs() {
    let (left, next) = (Some(6 * GIB), 6 * GIB);
    assert!(lets_go_before(left, next, Some(11 * GIB), true));
    // Room for both, nothing to keep the context, the same graphs, or
    // no room known: nothing.
    assert!(!lets_go_before(left, next, Some(12 * GIB), true));
    assert!(!lets_go_before(left, next, Some(11 * GIB), false));
    assert!(!lets_go_before(None, next, Some(0), true));
    assert!(!lets_go_before(left, next, None, true));
}

/// A Fast fill after a Best one on a 16 GB integrated GPU's machine,
/// with the denoiser's WebGPU session open: the Best removal's buffers
/// stay in ONNX Runtime's context beside it, so the Fast one would load
/// beside them, past the models' share. Every WebGPU session goes
/// before it, and the most the context holds is one removal's. A second
/// fill of the same graphs, a machine with room, and a discrete card
/// keep the session.
#[test]
fn a_fast_fill_after_a_best_one_never_holds_both() {
    use crate::memory::Beside;
    use greycard_ai::remove::{Machine, Remove, Steps, Way};
    let image = WorkingImage::new(200, 100);
    let roomy = Beside {
        room: 12 * GIB,
        during: GIB,
        need: GIB,
        shelf: 0,
    };
    // A 16 GB machine as Linux reports it, the system able to give all
    // but 3 GiB.
    let ram = 15 * GIB + GIB / 3;
    let with = |ram: u64, unified: bool| {
        let machine = if unified {
            Machine::sized(Some(ram), Some(true), false)
        } else {
            Machine {
                memory: Some(ram),
                unified: Some(false),
                source: None,
            }
        };
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        ai.freed_by_test = GIB;
        ai.remove = Some(Remove::for_test(Some(machine), false));
        ai.set_fill_room(Some(roomy));
        ai
    };
    let fill = |ai: &mut Ai, patch: &Patch| {
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(patch, &region, &image).expect("made");
        ai.ran_at_by_test.last().expect("begun").1
    };
    let best = remove_patch(1);
    let fast = Patch {
        fast: true,
        ..remove_patch(2)
    };
    let mut ai = with(ram, true);
    let share = ai.remove.as_ref().unwrap().share().expect("a share");
    assert!(share < 8 * GIB);
    assert_eq!(ai.remove.as_ref().unwrap().way(), Way::FRUGAL);
    // The Best removal ran: what it left, and the denoiser's session.
    let side = fill(&mut ai, &best);
    ai.remove
        .as_mut()
        .unwrap()
        .set_ran_by_test(Steps::Euler25, side, Way::FRUGAL);
    let mut context = Context {
        open: vec![("denoiser", GIB, true)],
        cached: Way::FRUGAL.peak(side),
    };
    // The same graphs again: what is there is taken up, nothing goes.
    fill(&mut ai, &remove_patch(3));
    assert_eq!(ai.freed_by_test, GIB);
    // The Fast one: everything goes before it.
    let side = fill(&mut ai, &fast);
    assert_eq!(ai.freed_by_test, 0, "the denoiser's session let go");
    assert!(ai.remove.as_ref().is_some_and(|r| !r.holds_vae()));
    if ai.freed_by_test == 0 {
        context.drop_where(|_| true);
    }
    let peak =
        context.cached + context.open.iter().map(|o| o.1).sum::<u64>() + Way::FRUGAL.peak(side);
    assert!(peak <= share, "{peak} of {share}");
    // Left in place it would have been past the share.
    assert!(Way::FRUGAL.peak(side) * 2 + GIB > share);

    // A machine with room keeps the session; so does a discrete card.
    for (ram, unified) in [(64 * GIB, true), (16 * GIB, false)] {
        let mut ai = with(ram, unified);
        ai.set_fill_room(Some(Beside {
            room: 40 * GIB,
            ..roomy
        }));
        ai.remove
            .as_mut()
            .unwrap()
            .set_ran_by_test(Steps::Euler25, side, Way::FRUGAL);
        fill(&mut ai, &fast);
        assert_eq!(ai.freed_by_test, GIB, "{ram} {unified}");
    }
}

/// A Fast fill after a Best one lets go what keeps the context alive
/// across every holder: the worker's other models lent for the round,
/// and the reducer's on its own thread, whose lock is taken without
/// waiting. A holder elsewhere with a run in flight (its lock held) is
/// counted as keeping the context and is not let go.
#[test]
fn the_let_go_reaches_every_holder_but_a_busy_one() {
    use crate::memory::Beside;
    use greycard_ai::remove::{Machine, Remove, Steps, Way};
    use std::sync::{Arc, Mutex};
    let image = WorkingImage::new(200, 100);
    let fill = |ai: &mut Ai, patch: &Patch| {
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(patch, &region, &image).expect("made");
        ai.ran_at_by_test.last().expect("begun").1
    };
    let holder = || {
        let mut other = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
        other.freed_by_test = GIB;
        other
    };
    let ram = 15 * GIB + GIB / 3;
    let ready = || {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        let machine = Machine::sized(Some(ram), Some(true), false);
        let mut remove = Remove::for_test(Some(machine), false);
        remove.set_ran_by_test(Steps::Euler25, 512, Way::FRUGAL);
        ai.remove = Some(remove);
        ai.set_fill_room(Some(Beside {
            room: 12 * GIB,
            during: GIB,
            need: GIB,
            shelf: 0,
        }));
        // Only the lent model and the reducer's hold sessions.
        ai.lend_others(vec![None, Some(holder()), None]);
        let reducer: Arc<Mutex<Ai>> = Arc::new(Mutex::new(holder()));
        ai.set_elsewhere(vec![reducer.clone() as Arc<dyn Elsewhere>]);
        (ai, reducer)
    };
    let fast = Patch {
        fast: true,
        ..remove_patch(2)
    };
    // Idle elsewhere: all of it goes.
    let (mut ai, reducer) = ready();
    assert_eq!(
        ai.context_kept(),
        Some("another of the worker's models' sessions is")
    );
    fill(&mut ai, &fast);
    let back = ai.take_others();
    assert_eq!(back.len(), 3);
    assert!(back[0].is_none() && back[2].is_none());
    assert_eq!(back[1].as_ref().unwrap().freed_by_test, 0);
    assert_eq!(reducer.lock().unwrap().freed_by_test, 0);
    // The context gone, what the last removal left is forgotten.
    assert_eq!(
        ai.remove.as_ref().unwrap().left_for_other(Steps::Lcm4, 512),
        None
    );
    // Busy elsewhere: counted as keeping the context, kept.
    let (mut ai, reducer) = ready();
    ai.lend_others(Vec::new());
    let running = reducer.lock().unwrap();
    assert_eq!(ai.context_kept(), Some("a session on another thread is"));
    fill(&mut ai, &fast);
    drop(running);
    assert_eq!(reducer.lock().unwrap().freed_by_test, GIB);
    // What the last removal left is still counted: the context lives.
    assert!(
        ai.remove
            .as_ref()
            .unwrap()
            .left_for_other(Steps::Lcm4, 512)
            .is_some()
    );
}

/// What the last removal left is forgotten once its context is known
/// gone: a removal with nothing else open ends the context with its own
/// sessions, so a denoiser loaded after it and a Fast fill later keep
/// the denoiser. And on a 30 GiB machine a 1024 removal then a 512 one
/// by the same sampler lets nothing go: the UNet's weights are not
/// counted twice.
#[test]
fn a_gone_context_and_a_side_change_let_nothing_go() {
    use crate::memory::Beside;
    use greycard_ai::remove::{MAX, Machine, Remove, Steps, Way};
    let image = WorkingImage::new(200, 100);
    let fill = |ai: &mut Ai, patch: &Patch| {
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(patch, &region, &image).expect("made");
        ai.ran_at_by_test.last().expect("begun").1
    };
    let beside = Beside {
        room: 20 * GIB,
        during: GIB,
        need: GIB,
        shelf: 0,
    };
    let with = |ram: u64| {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        let machine = Machine::sized(Some(ram), Some(true), false);
        ai.remove = Some(Remove::for_test(Some(machine), false));
        ai.set_fill_room(Some(beside));
        ai
    };
    let mut ai = with(15 * GIB + GIB / 3);
    // The Best removal ran alone and the context went with it.
    ai.remove
        .as_mut()
        .unwrap()
        .set_ran_by_test(Steps::Euler25, 512, Way::FRUGAL);
    ai.note_context();
    assert_eq!(
        ai.remove.as_ref().unwrap().left_for_other(Steps::Lcm4, 512),
        None
    );
    // The denoiser loaded since: a Fast fill keeps it.
    ai.freed_by_test = GIB;
    fill(
        &mut ai,
        &Patch {
            fast: true,
            ..remove_patch(2)
        },
    );
    assert_eq!(ai.freed_by_test, GIB);

    // 30.5 GiB: the UNet kept, in tiles, with the denoiser open.
    let mut ai = with(30 * GIB + GIB / 2);
    // 14 GiB of room: the 1024 removal's whole peak and the 512's
    // would be past it, its working buffers and the 512's are not.
    ai.set_fill_room(Some(Beside {
        room: 15 * GIB,
        ..beside
    }));
    let tiled = Way::LADDER[2];
    assert_eq!(ai.remove.as_ref().unwrap().way(), tiled);
    ai.freed_by_test = GIB;
    ai.remove
        .as_mut()
        .unwrap()
        .set_ran_by_test(Steps::Euler25, MAX, tiled);
    let side = fill(&mut ai, &remove_patch(4));
    assert_eq!(side, 512);
    assert_eq!(ai.freed_by_test, GIB, "a side's change lets nothing go");
    let left = tiled.peak(MAX) - greycard_ai::remove::UNET_ON_CARD;
    assert!(left + tiled.peak(512) <= 14 * GIB);
    assert!(tiled.peak(MAX) + tiled.peak(512) > 14 * GIB);
}

/// A low figure from the system as one round begins holds that round's
/// removal small; the next round, with memory free, runs the machine's
/// way: the pressure is read at each round, never kept from the load.
#[test]
fn pressure_at_one_round_does_not_cap_the_next() {
    use crate::memory::Beside;
    use greycard_ai::remove::{Machine, Remove, Way};
    let image = WorkingImage::new(200, 100);
    let fill = |ai: &mut Ai, patch: &Patch| {
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(patch, &region, &image).expect("made");
    };
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.fill_by_test = Some(0.25);
    // 64 GB: all three kept on its share.
    let machine = Machine::sized(Some(62 * GIB), Some(true), false);
    ai.remove = Some(Remove::for_test(Some(machine), false));
    assert_eq!(ai.remove.as_ref().unwrap().way(), Way::LADDER[0]);
    ai.set_fill_room(Some(Beside {
        room: 40 * GIB,
        during: GIB,
        need: GIB,
        shelf: 0,
    }));
    // Pressed: 8 GiB to give, 6 of it for the removal at 512, under
    // every way that keeps the UNet: one session at a time.
    ai.set_fill_available(Some(8 * GIB));
    fill(&mut ai, &remove_patch(1));
    assert_eq!(ai.ways_by_test, [Way::FRUGAL]);
    // Free again: the machine's way.
    ai.set_fill_available(Some(50 * GIB));
    fill(&mut ai, &remove_patch(2));
    assert_eq!(ai.ways_by_test, [Way::FRUGAL, Way::LADDER[0]]);
    // Not read: the share alone.
    ai.set_fill_available(None);
    fill(&mut ai, &remove_patch(3));
    assert_eq!(ai.ways_by_test.last(), Some(&Way::LADDER[0]));
}

/// Before a film's print the removals' sessions go where it does not
/// fit beside them, by the machine's allowance or by what the system can
/// give: the 102 MP frame on a 24 GB Mac that reached 23 GB. A drag's
/// quick print keeps them, as does a machine with room for both.
#[test]
fn a_films_print_lets_the_remove_go_where_both_do_not_fit() {
    let px = 8736 * 11648;
    let whole = greycard_gpu::Context::film_print_bytes(8736, 11648);
    let quick = greycard_gpu::Context::film_print_bytes(1089, 1452);
    let open = || {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
        ai.unet_by_test = Some((1024, 5 * GIB));
        // Another model's session, which would keep the context.
        ai.freed_by_test = GIB;
        ai.set_removes_ran_by_test(true);
        ai
    };
    for (ram, available, need, goes) in [
        // The system's own figure alone said there was room.
        (24 * GIB, Some(14 * GIB), whole, true),
        (24 * GIB, None, whole, true),
        (64 * GIB, Some(32 * GIB), whole, false),
        (64 * GIB, None, whole, false),
        // Room by the allowance, but other programs hold it.
        (64 * GIB, Some(4 * GIB), whole, true),
        (32 * GIB, Some(14 * GIB), quick, false),
    ] {
        let what = format!("{ram} {available:?} {need}");
        let mut ai = open();
        assert_eq!(
            ai.give_back_for_film(&mut [], (ram, available), (px, 0), need),
            goes,
            "{what}"
        );
        assert_eq!(ai.unet_by_test.is_none(), goes, "{what}");
        assert_eq!(ai.holds_other_webgpu_sessions(), !goes, "{what}");
        assert_eq!(ai.removes_ran(), !goes, "{what}");
        // Nothing of a removal's left: nothing more to let go.
        if goes {
            assert!(
                !ai.give_back_for_film(&mut [], (ram, available), (px, 0), need),
                "{what}"
            );
        }
    }
    // Never while a merge runs, nor where no removal ran.
    let mut ai = open();
    let merge = MergeRunning::new();
    assert!(!ai.give_back_for_film(&mut [], (24 * GIB, None), (px, 0), whole));
    drop(merge);
    ai.set_removes_ran_by_test(false);
    assert!(!ai.give_back_for_film(&mut [], (24 * GIB, None), (px, 0), whole));
    assert!(ai.unet_by_test.is_some());
}

/// The removals' sessions go for a print whichever of the worker's
/// models ran them: the walk's own, one lent to it, or one at hand.
#[test]
fn a_films_print_lets_go_what_any_of_the_models_hold() {
    let whole = greycard_gpu::Context::film_print_bytes(8736, 11648);
    let machine = (24 * GIB, None);
    let ai = |ran: bool| {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
        ai.freed_by_test = GIB;
        ai.set_removes_ran_by_test(ran);
        ai
    };
    for ran in 0..3 {
        let (mut own, lent, mut other) = (ai(ran == 0), ai(ran == 1), ai(ran == 2));
        own.lend_others(vec![Some(lent), None]);
        assert!(own.give_back_for_film(&mut [&mut other], machine, (8736 * 11648, 0), whole));
        let lent = own.take_others().remove(0).unwrap();
        for a in [&own, &lent, &other] {
            assert!(
                !a.holds_other_webgpu_sessions() && !a.removes_ran(),
                "{ran}"
            );
        }
    }
    let (mut own, mut other) = (ai(false), ai(false));
    assert!(!own.give_back_for_film(&mut [&mut other], machine, (8736 * 11648, 0), whole));
    assert!(own.holds_other_webgpu_sessions() && other.holds_other_webgpu_sessions());
}

/// The open frame held beside a set's other counts against the print: a
/// 24 MP frame alone leaves room for the sessions, and beside a 102 MP
/// one open under a film it does not.
#[test]
fn a_sets_film_print_counts_the_open_frame() {
    use crate::memory::{COST, Gpu, Uses};
    let need = greycard_gpu::Context::film_print_bytes(6000, 4000);
    let film = Uses {
        film: true,
        ..Uses::NONE
    };
    let open = COST.charged(8736 * 11648, Gpu::Unified, film).0;
    for (beside, goes) in [(0, false), (open, true)] {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
        ai.unet_by_test = Some((1024, 5 * GIB));
        ai.set_removes_ran_by_test(true);
        let gone = ai.give_back_for_film(&mut [], (24 * GIB, None), (6000 * 4000, beside), need);
        assert_eq!(gone, goes, "{beside}");
        assert_eq!(ai.unet_by_test.is_none(), goes, "{beside}");
    }
}

/// Which graphs a removal loaded and let go, in order, and the shelf's.
type Seen = Arc<std::sync::Mutex<Vec<String>>>;

/// The models of a 24 GiB Mac with `beside` free for a round of fills,
/// another model's WebGPU session open, whose remove loads graphs with
/// no model; the shelf gives what it has.
fn mac_24(beside: crate::memory::Beside) -> (Ai, Seen) {
    use greycard_ai::remove::{Machine, Remove};
    struct Loaded(String, Seen);
    impl Drop for Loaded {
        fn drop(&mut self) {
            self.1.lock().unwrap().push(format!("{} let go", self.0));
        }
    }
    let seen = Seen::default();
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.fill_by_test = Some(0.25);
    ai.freed_by_test = GIB;
    let log = seen.clone();
    let machine = Machine::sized(Some(24 * GIB), Some(true), true);
    ai.set_remove_by_test(
        Remove::for_test(Some(machine), true).loading_by_test(Arc::new(move |load| {
            let name = format!("{:?}", load.part);
            log.lock().unwrap().push(name.clone());
            Box::new(Loaded(name, log.clone()))
        })),
    );
    ai.set_fill_room(Some(beside));
    let (log, mut shelf) = (seen.clone(), beside.shelf);
    ai.set_shelf_let_go(Some(Box::new(move |bytes| {
        let went = bytes.min(shelf);
        shelf -= went;
        log.lock().unwrap().push("the shelf".into());
        (1, went)
    })));
    (ai, seen)
}

/// A flat middle grey, and a removal in it whose window runs at 1024.
fn at_1024(id: u64) -> (WorkingImage, Patch) {
    let mut image = WorkingImage::new(3000, 2000);
    image.data.fill(0.18);
    let patch = Patch {
        radius: 0.15,
        ..remove_patch(id)
    };
    (image, patch)
}

/// The owner's Best fill on a 24 GB Mac: a 102 MP frame, 3.29 GiB on the
/// shelf. The account gives the figures its log had, 4.62 GiB short with
/// the UNet kept, and 1.33 still with the shelf gone. One session at a
/// time fits with part of the shelf let go: the other model's session
/// goes first, and no graph is open beside another, with more fills
/// queued behind it or not.
#[test]
fn a_102_mp_fill_on_a_24_gb_mac_fits() {
    use crate::memory::{Beside, Gpu, Uses};
    use greycard_ai::remove::{MAX, Way};
    let px = 8736 * 11648;
    let hundredth = |b: u64| (b as f64 / GIB as f64 * 100.0).round() as u64;
    let shelf = 329 * GIB / 100;
    let beside = Beside::of(24 * GIB, px, Gpu::Unified, Uses::NONE, shelf, shelf);
    let short = |way: Way| (way.peak(MAX) + beside.during).saturating_sub(beside.room);
    let kept = Way::LADDER[2];
    assert_eq!(hundredth(short(kept)), 462);
    assert_eq!(hundredth(short(kept) - shelf), 133);
    assert!(short(Way::FRUGAL) < shelf);

    let (image, patch) = at_1024(1);
    let region = patch.region(image.width, image.height).unwrap();
    for queued in [false, true] {
        let (mut ai, seen) = mac_24(beside);
        ai.fills_queued(queued);
        ai.fill(&patch, &region, &image).expect("made");
        assert_eq!(ai.ran_at_by_test.last().unwrap().1, MAX);
        assert_eq!(ai.ways_by_test, [Way::FRUGAL]);
        assert_eq!(ai.freed_by_test, 0, "the other session let go");
        assert_eq!(
            *seen.lock().unwrap(),
            [
                "the shelf",
                "Encoder",
                "Encoder let go",
                "Unet",
                "Unet let go",
                "Decoder",
                "Decoder let go",
            ],
            "{queued}"
        );
    }
}

/// With room the same fill lets nothing go: not the shelf, not another
/// model's session, and the UNet is kept for the next.
#[test]
fn a_fill_with_room_lets_nothing_go() {
    use crate::memory::{Beside, Gpu, Uses};
    use greycard_ai::remove::Way;
    let (image, patch) = at_1024(2);
    let region = patch.region(image.width, image.height).unwrap();
    // 24 MP on the same machine, and nothing left on the shelf.
    let beside = Beside::of(24 * GIB, 6000 * 4000, Gpu::Unified, Uses::NONE, 0, 0);
    let (mut ai, seen) = mac_24(beside);
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(ai.ways_by_test, [Way::LADDER[1]]);
    assert_eq!(ai.freed_by_test, GIB);
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "Encoder",
            "Encoder let go",
            "Unet",
            "Decoder",
            "Decoder let go"
        ]
    );
}

/// A UNet kept by a fill that had the room is let go before the encoder
/// of one that has not.
#[test]
fn a_unet_kept_goes_before_the_encoder_of_a_fill_short_of_room() {
    use crate::memory::Beside;
    let (image, patch) = at_1024(3);
    let region = patch.region(image.width, image.height).unwrap();
    let roomy = Beside {
        room: 12 * GIB,
        during: GIB,
        need: GIB,
        shelf: 0,
    };
    let (mut ai, seen) = mac_24(roomy);
    // Alone in the context, so nothing but the UNet is there to go.
    ai.freed_by_test = 0;
    ai.fill(&patch, &region, &image).expect("made");
    seen.lock().unwrap().clear();
    ai.set_fill_room(Some(Beside {
        room: 8 * GIB,
        ..roomy
    }));
    let (_, again) = at_1024(4);
    ai.fill(&again, &region, &image).expect("made");
    assert_eq!(
        seen.lock().unwrap()[..3],
        ["Unet let go", "Encoder", "Encoder let go"]
    );
}

/// A removal wants the context to itself where it runs one session at a
/// time for want of room, and only there.
#[test]
fn a_removal_goes_alone_only_for_want_of_room() {
    use greycard_ai::remove::{MAX, Way};
    let one = Way::FRUGAL;
    let next = one.peak(MAX);
    assert!(goes_alone(one, true, next, Some(next)));
    assert!(goes_alone(one, false, next, Some(next - 1)));
    assert!(!goes_alone(one, false, next, Some(next)));
    assert!(!goes_alone(one, false, next, None));
    for way in &Way::LADDER[..3] {
        assert!(!goes_alone(*way, false, way.peak(MAX), Some(0)), "{way:?}");
    }
}

/// A machine of `gib` whose GPU shares its memory, Apple's or not: off
/// Apple's hardware the system says it could give all but 4 GiB.
fn shared(gib: u64, apple: bool) -> SharedMachine {
    SharedMachine {
        ram: gib * GIB,
        available: Some((gib - 4) * GIB),
        apple,
    }
}

/// The models on `machine` beside an open frame of `px` pixels, a base of
/// it on the shelf, and `held` bytes in another model's session; the bytes
/// asked of the shelf, which gives what it has.
fn on_shared(
    machine: SharedMachine,
    px: u64,
    held: u64,
) -> (Ai, Arc<std::sync::atomic::AtomicU64>) {
    use crate::memory::{Beside, Gpu, Uses};
    use std::sync::atomic::{AtomicU64, Ordering};
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    // The runner's own card is never read.
    ai.fill_by_test = Some(0.25);
    ai.machine_by_test = Some(machine);
    ai.freed_by_test = held;
    let mut shelf = 12 * px;
    let beside = Beside::of(machine.ram, px, Gpu::Unified, Uses::NONE, shelf, shelf);
    ai.set_fill_room(Some(beside));
    let asked = Arc::new(AtomicU64::new(0));
    let seen = asked.clone();
    ai.set_shelf_let_go(Some(Box::new(move |bytes| {
        seen.store(bytes, Ordering::Relaxed);
        let went = bytes.min(shelf);
        shelf -= went;
        (1, went)
    })));
    (ai, asked)
}

const MASKS: [MaskModel; 5] = [
    MaskModel::Sky,
    MaskModel::Subject,
    MaskModel::Sam,
    MaskModel::People,
    MaskModel::Depth,
];

/// What each model does at each size of machine, Apple's and not, beside
/// a 45 and a 102 MP frame: the shelf asked, a fill's models (8.6 GiB)
/// let go where they are held and it does not fit beside them, and what
/// it is short of then, tenths of a GiB rounded up. A mask or a fill of
/// LaMa's always runs; the denoiser at the tile given.
#[test]
fn each_model_at_each_machine() {
    use std::sync::atomic::Ordering;
    // Megapixels, the machine, a fill's models held; then for Sky,
    // Subject, SAM, People, Depth, and LaMa, what each is short of; those
    // that let the fill's models go; those that ask the shelf; and the
    // denoiser's tile. Letters as in the names, D for Depth, N for the
    // denoiser.
    type Row = (u64, u64, bool, [u64; 6], &'static str, &'static str, usize);
    let rows: [Row; 20] = [
        (45, 8, false, [7, 58, 23, 43, 18, 20], "", "KSMPDLN", 256),
        (
            45,
            8,
            true,
            [7, 58, 23, 43, 18, 20],
            "KSMPDLN",
            "KSMPDLN",
            256,
        ),
        (45, 16, false, [0, 5, 0, 0, 0, 0], "", "S", 1024),
        (45, 16, true, [0, 5, 0, 0, 0, 0], "KSMPDLN", "S", 1024),
        (45, 24, false, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (45, 24, true, [0, 0, 0, 0, 0, 0], "SMPN", "DL", 1024),
        (45, 36, false, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (45, 36, true, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (45, 64, false, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (45, 64, true, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (102, 8, false, [15, 66, 31, 51, 26, 28], "", "KSMPDLN", 256),
        (
            102,
            8,
            true,
            [15, 66, 31, 51, 26, 28],
            "KSMPDLN",
            "KSMPDLN",
            256,
        ),
        (102, 16, false, [0, 41, 6, 26, 1, 3], "", "KSMPDLN", 512),
        (
            102,
            16,
            true,
            [0, 41, 6, 26, 1, 3],
            "KSMPDLN",
            "KSMPDLN",
            512,
        ),
        (102, 24, false, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (102, 24, true, [0, 0, 0, 0, 0, 0], "KSMPDLN", "", 1024),
        (102, 36, false, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (102, 36, true, [0, 0, 0, 0, 0, 0], "", "S", 1024),
        (102, 64, false, [0, 0, 0, 0, 0, 0], "", "", 1024),
        (102, 64, true, [0, 0, 0, 0, 0, 0], "", "", 1024),
    ];
    for apple in [true, false] {
        for (mp, gib, holds, short, gone, shelf, tile) in rows {
            let held = if holds { 86 * TENTH_GIB } else { 0 };
            let at = format!("{mp} MP on {gib} GiB, held {holds}, Apple's {apple}");
            let new = || on_shared(shared(gib, apple), mp * 1_000_000, held);
            let (mut went, mut asked_of) = (String::new(), String::new());
            let mut left = Vec::new();
            for (letter, (me, what), peak) in MASKS
                .iter()
                .zip("KSMPD".chars())
                .map(|(m, l)| (l, m.names(), m.peak()))
                .chain([('L', ("fill", "LaMa"), lama_peak())])
            {
                let (mut ai, asked) = new();
                let l = ai.fit_shared(what, me, peak).expect("unified");
                left.push(l.div_ceil(TENTH_GIB));
                if holds && ai.freed_by_test == 0 {
                    went.push(letter);
                }
                if asked.load(Ordering::Relaxed) > 0 {
                    asked_of.push(letter);
                }
            }
            let (mut ai, asked) = new();
            let on = ai
                .denoise_room_at(&greycard_ai::DENOISE_BEST, 1024)
                .expect("never refused");
            if holds && ai.freed_by_test == 0 {
                went.push('N');
            }
            if asked.load(Ordering::Relaxed) > 0 {
                asked_of.push('N');
            }
            assert_eq!(left, short, "short, {at}");
            assert_eq!(went, gone, "let go, {at}");
            assert_eq!(asked_of, shelf, "the shelf, {at}");
            let wants = if tile == 1024 {
                DenoiseOn::Card
            } else {
                DenoiseOn::Tile(tile)
            };
            assert_eq!(on, wants, "the denoiser, {at}");
        }
    }
}

/// Off Apple's hardware a model is held to what the system could give
/// less 2 GiB, what the models hold already its own to give, and to half
/// the machine; Apple's to the editor's room alone.
#[test]
fn the_share_holds_a_model_off_apples_hardware() {
    let machine = |apple, available| SharedMachine {
        ram: 64 * GIB,
        available: Some(available * GIB),
        apple,
    };
    // 6 GiB to give, 4 of it for a model.
    let short = |apple, available, held| {
        let (mut ai, _) = on_shared(machine(apple, available), 24_000_000, held);
        // A round's reading, taken before what has gone since, is not read.
        ai.set_fill_available(Some(0));
        let left = ai.fit_shared("the Subject model", "subject", 6 * GIB);
        (
            left.expect("unified") / GIB,
            held > 0 && ai.freed_by_test == 0,
        )
    };
    assert_eq!(short(true, 6, 0), (0, false));
    assert_eq!(short(false, 6, 0), (2, false));
    assert_eq!(short(false, 8, 0), (0, false));
    // 3 GiB held: 7 with it, 9 wanted; let go, the 6 fit.
    assert_eq!(short(false, 6, 3 * GIB), (0, true));
    // Half of 64 GiB, however much is free.
    assert_eq!(
        room_beside(None, Some(32 * GIB), Some(60 * GIB), 0),
        Some(32 * GIB)
    );
    assert_eq!(room_beside(None, None, Some(60 * GIB), 0), None);
}

/// With no open frame known, an export's, a merge's, or the command
/// line's, a model is held to what the editor may take of the machine.
#[test]
fn with_no_frame_known_the_editors_share_is_the_room() {
    let short = |gib| {
        let (mut ai, _) = on_shared(shared(gib, true), 24_000_000, 0);
        ai.set_fill_room(None);
        ai.set_shelf_let_go(None);
        ai.fit_shared("the Subject model", "subject", 6 * GIB)
            .expect("unified")
    };
    // Two thirds of 8 GiB less 2 is 3.33.
    assert_eq!(gib_said(short(8)), "2.67");
    assert_eq!(short(16), 0);
}

/// On a card nothing is counted, asked of the shelf, or let go here,
/// whatever room was lent, and each guard decides as the card's own free
/// figure has it: run, step down a tile, fall to the CPU, or refuse.
#[test]
fn a_card_is_judged_by_its_own_figure_alone() {
    use std::sync::atomic::Ordering;
    let on_card = |free: Option<u64>| {
        let (mut ai, asked) = on_shared(shared(8, true), 102_000_000, 0);
        ai.machine_by_test = None;
        ai.free_memory_by_test = free;
        (ai, asked)
    };
    let best = &greycard_ai::DENOISE_BEST;
    for free in [None, Some(GIB), Some(5 * GIB), Some(64 * GIB)] {
        for m in MASKS {
            let (mut ai, asked) = on_card(free);
            let (me, what) = m.names();
            assert_eq!(ai.fit_shared(what, me, m.peak()), None);
            assert_eq!(ai.shared_free(me), None);
            let fits = free.is_none_or(|f| f >= mask_needs(m));
            assert_eq!(ai.mask_room(m).is_ok(), fits, "{what} with {free:?}");
            assert_eq!(asked.load(Ordering::Relaxed), 0);
        }
        let (mut ai, asked) = on_card(free);
        let fits = free.is_none_or(|f| f >= denoise_needs_of(best, 1024));
        let on = ai.denoise_room_at(best, 1024);
        assert_eq!(matches!(on, Ok(DenoiseOn::Card)), fits, "{free:?}: {on:?}");
        assert_eq!(asked.load(Ordering::Relaxed), 0);
    }
    // Half a GiB is short at every tile, and still refused there.
    let (mut ai, _) = on_card(Some(GIB / 2));
    assert!(ai.denoise_room_at(best, 1024).is_err());
    // On unified memory the same guards refuse nothing.
    let (mut ai, asked) = on_shared(shared(8, true), 102_000_000, 0);
    ai.free_memory_by_test = Some(GIB);
    assert_eq!(ai.mask_room(MaskModel::Subject), Ok(()));
    assert!(asked.load(Ordering::Relaxed) > 0);
    assert!(ai.denoise_room_at(best, 1024).is_ok());
    // LaMa short on a card goes to the CPU, and stays put here.
    let (mut card, _) = on_card(Some(GIB));
    assert_eq!(card.lama_room(1 << 20), vec![Provider::Cpu]);
    let (mut ai, _) = on_shared(shared(8, true), 102_000_000, 0);
    ai.free_memory_by_test = Some(GIB);
    let both = vec![Provider::WebGpu, Provider::Cpu];
    assert_eq!(ai.lama_room(1 << 20), both);
}

/// A model's own open session is not counted against it, nor let go for
/// it where it fits; and none goes while a merge runs.
#[test]
fn a_models_own_session_is_its_own() {
    let (mut ai, _) = on_shared(shared(16, true), 45_000_000, 4 * GIB);
    // 5.6 GiB free: a model of 4 holding 4 already.
    assert_eq!(ai.fit_shared("its own", "a test's", 4 * GIB), Some(0));
    assert_eq!(ai.freed_by_test, 4 * GIB);
    assert_eq!(ai.fit_shared("another", "sky", 4 * GIB), Some(0));
    assert_eq!(ai.freed_by_test, 0);
}

/// The figures a guard counted, as a tester reads them in the log.
#[test]
fn the_log_says_what_was_counted() {
    let mac = SharedMachine {
        ram: 24 * GIB,
        available: Some(9 * GIB),
        apple: true,
    };
    assert_eq!(
        shared_said("SAM", (7 * GIB, 5 * GIB / 2), Some(2 * GIB), mac),
        "SAM: 7.0 GiB free for it beside the editor on unified memory, 2.5 GiB at its peak, 2.0 GiB held by other models' sessions; a machine of 24.0 GiB, the system able to give 9.0 GiB"
    );
    let bare = SharedMachine {
        available: None,
        ..mac
    };
    assert_eq!(
        shared_said("SAM", (7 * GIB, 5 * GIB / 2), None, bare),
        "SAM: 7.0 GiB free for it beside the editor on unified memory, 2.5 GiB at its peak; a machine of 24.0 GiB"
    );
}

/// Every denoiser on unified memory takes the largest tile that fits and
/// never one larger than its own; short at the least, it runs there and
/// says by how much.
#[test]
fn a_denoiser_short_of_shared_memory_steps_down() {
    for (_, m) in greycard_ai::DENOISERS
        .iter()
        .chain(greycard_ai::registry::XTRANS_DENOISERS)
    {
        for tile in [256, 384, 512, 1024] {
            assert_eq!(shared_tile(m, tile, 0), (tile, 0), "{}", m.id);
            let over = |t| denoise_peak_of(m, tile) - denoise_peak_of(m, t);
            for t in DENOISE_SMALLER_TILES.into_iter().filter(|&t| t < tile) {
                assert_eq!(shared_tile(m, tile, over(t)), (t, 0), "{} {tile}", m.id);
            }
            let least = denoise_least(tile);
            assert_eq!(
                shared_tile(m, tile, over(least) + GIB),
                (least, GIB),
                "{} {tile}",
                m.id
            );
        }
    }
}

/// What goes for a model short beside a fill's models held, in order: the
/// pair lent, then the shelf, and the sessions only where both are not
/// enough. Each case is the least that does.
#[test]
fn the_pair_goes_before_the_shelf_and_the_sessions() {
    use std::sync::atomic::Ordering;
    let held = 86 * TENTH_GIB;
    // A frame of so many megapixels on so many GiB; whether the pair goes,
    // the shelf is asked, and the fill's models go.
    for (model, mp, gib, held, goes) in [
        (MaskModel::Sky, 24, 24, held, (false, false, false)),
        (MaskModel::Depth, 45, 24, held, (true, true, false)),
        (MaskModel::People, 102, 36, held, (true, false, false)),
        (MaskModel::Subject, 102, 36, held, (true, true, false)),
        // With the sessions gone there is room beside the pair.
        (MaskModel::Subject, 45, 24, held, (false, false, true)),
        (MaskModel::Subject, 102, 24, 0, (true, false, false)),
        (MaskModel::Subject, 45, 24, 0, (false, false, false)),
    ] {
        let at = format!("{model:?}, {mp} MP on {gib} GiB, held {held}");
        let px = mp * 1_000_000;
        let (mut ai, asked) = on_shared(shared(gib, true), px, held);
        let pair = 24 * px;
        let beside = ai.fill_room.expect("set");
        ai.set_fill_room(Some(crate::memory::Beside {
            room: beside.room - pair,
            ..beside
        }));
        ai.lend_pair((crate::walk::DroppedPair::empty_by_test(), pair));
        assert_eq!(ai.mask_room(model), Ok(()), "{at}");
        let went = (
            ai.take_pair().is_none(),
            asked.load(Ordering::Relaxed) > 0,
            held > 0 && ai.freed_by_test == 0,
        );
        assert_eq!(went, goes, "{at}");
        // Gone, it is out of the room for the model after.
        let room = ai.fill_room.expect("set");
        let whole = beside.room + beside.shelf;
        let left = if goes.0 { 0 } else { pair };
        assert_eq!(room.room + room.shelf, whole - left, "{at}");
    }
}

/// Two models in one job, as a Sky's and SAM's are: what went for the
/// first is not asked of the shelf again for the second.
#[test]
fn what_went_for_one_model_is_there_for_the_next() {
    use std::sync::atomic::Ordering;
    // 3.63 GiB beside the frame less 1.14 of shelf, and 1.71 for the
    // sharpen: 0.78 for the first model, 1.92 with the shelf gone.
    let (mut ai, asked) = on_shared(shared(16, true), 102_000_000, 0);
    let one = 19 * TENTH_GIB;
    assert_eq!(ai.fit_shared("one", "sky", one), Some(0));
    assert!(asked.swap(0, Ordering::Relaxed) > 0);
    assert_eq!(ai.fit_shared("the next", "sam", one), Some(0));
    assert_eq!(asked.load(Ordering::Relaxed), 0);
}
