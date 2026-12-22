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
    let [_, whole, tiled, _] = Way::LADDER;
    let short = Beside {
        room: 5 * GIB,
        during: 2 * GIB,
        need: 4 * GIB,
        shelf: 0,
    };
    // Short: fitted to the UNet kept in tiles, and the shelf asked for
    // what it still lacks at the side it runs at: this window's is 512,
    // and asks less than a run at 1024 would.
    let mut ai = with(true, true, short);
    let side = fill(&mut ai, &remove_patch(1));
    assert_eq!(side, 512);
    assert_eq!(ai.ways_by_test, [tiled]);
    let lacks = tiled.peak(side) + 2 * GIB - 5 * GIB;
    assert_eq!(*asked.lock().unwrap(), [lacks]);
    assert!(lacks < tiled.peak(MAX) + 2 * GIB - 5 * GIB);
    // What it holds after is that run's.
    assert_eq!(ai.held_beside(true), tiled.peak(side));
    // Kept: nothing fitted, nothing let go.
    fill(&mut ai, &remove_patch(1));
    assert_eq!(ai.ways_by_test, [tiled]);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // LaMa's: neither.
    let lama = Patch {
        remove: false,
        ..remove_patch(2)
    };
    fill(&mut ai, &lama);
    assert_eq!(ai.ways_by_test, [tiled]);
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
    assert_eq!(shared.ways_by_test, [tiled]);
    assert_eq!(
        *asked.lock().unwrap(),
        [tiled.peak(side) + 2 * GIB - 5 * GIB]
    );
    assert_eq!(shared.held_beside(true), tiled.peak(side));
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
    // every way that keeps the UNet: the lowest of them.
    ai.set_fill_available(Some(8 * GIB));
    fill(&mut ai, &remove_patch(1));
    assert_eq!(ai.ways_by_test, [Way::LADDER[2]]);
    // Free again: the machine's way.
    ai.set_fill_available(Some(50 * GIB));
    fill(&mut ai, &remove_patch(2));
    assert_eq!(ai.ways_by_test, [Way::LADDER[2], Way::LADDER[0]]);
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
