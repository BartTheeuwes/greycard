//! How the frame's depth reaches a develop stage that reads it, proved
//! with the test's probe ([`crate::stages::DepthProbe`]): the window's
//! two rounds, a slider moved after, another frame, an export, the
//! reduced develop, and no model.

use super::*;
use crate::stages::{
    DEPTH_PROBE, DepthRef, Keep, Purpose, Stage, Step, Tap, needs, stages, wants_depth,
};
use crate::walk::{DepthRead, NoHold};
use greycard_ai::{Provider, depth as da3};

/// A stand-in for the depth model: an answer at the model's size whose
/// depth grows down the frame and with the luma.
fn stand_in(rgb: &greycard_ai::Rgb8) -> da3::Raw {
    let (w, h) = da3::input_size(rgb.width, rgb.height);
    let luma = rgb.luma();
    da3::Raw {
        width: w,
        height: h,
        depth: (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let l = luma[(y * rgb.height / h) * rgb.width + x * rgb.width / w];
                1.0 + 4.0 * y as f32 / h as f32 + l
            })
            .collect(),
        sky: vec![0.0; w * h],
    }
}

/// An edit whose develop runs past the patched picture (the Detail
/// section on), with the probe in it or not.
fn edit(probe: bool) -> Edit {
    let mut edit = Edit::default();
    edit.detail.enabled = true;
    edit.detail.clarity = 0.3;
    if probe {
        edit.adjustments.push(greycard_edit::Adjustment {
            id: 9,
            name: DEPTH_PROBE.into(),
            ..Default::default()
        });
    }
    edit
}

/// Frames of our own writing, `width` by `height`, in a scratch folder.
fn dngs(
    what: &str,
    names: &[&str],
    width: usize,
    height: usize,
) -> (crate::testing::Scratch, Vec<PathBuf>) {
    let dir = crate::testing::scratch_dir(what);
    let paths = names
        .iter()
        .map(|n| {
            let path = dir.join(n);
            crate::testing::linear_dng(&path, width, height, "Test", "Cam");
            path
        })
        .collect();
    (dir, paths)
}

fn ai_on(dir: &std::path::Path, model: bool) -> Ai {
    let mut ai = Ai::for_test_on_disk(greycard_ai::Store::at(dir.join("models")));
    if model {
        ai.depth_by_test = Some(stand_in);
    }
    ai
}

/// Where the probe sits in each list: past the patched picture and the
/// refined masks' picture, before the Detail section, in the window's,
/// an export's, and the reduced develop's, and in none of what the
/// models see or a prefetch's base; `needs` says so before the decode.
#[test]
fn the_probe_reads_the_depth_past_the_patched_picture() {
    let (dir, paths) = dngs("depth-stages", &["a.dng"], 96, 64);
    let (input, _) = open(&paths[0]).unwrap();
    let facts = input.walked().facts(0);
    let export = Purpose::Export(Box::default());
    for purpose in [Purpose::Viewport, export.clone(), Purpose::Reduced] {
        let steps = stages(&edit(true), &purpose, &facts, None);
        let at = |want: &dyn Fn(&Step) -> bool| steps.steps.iter().position(want);
        let probe = at(&|s| matches!(s, Step::Op(Stage::DepthProbe(None)))).expect("the probe");
        let patched = at(&|s| *s == Step::Keep(Keep::Patched)).unwrap();
        let detail = at(&|s| matches!(s, Step::Op(Stage::LocalContrast(_)))).unwrap();
        assert!(patched < probe && probe < detail, "{purpose:?}");
        assert!(steps.reads_depth() && needs(&edit(true), &purpose).depth);
        assert_eq!(steps.depth_readers(), ["depth probe"]);
        assert!(!stages(&edit(false), &purpose, &facts, None).reads_depth());
        assert!(!needs(&edit(false), &purpose).depth);
    }
    // After the refined masks' picture too, which is the patched one's.
    let mut refined = edit(true);
    refined.adjustments.push(greycard_edit::Adjustment {
        id: 1,
        mask: greycard_edit::mask::Mask {
            refine: 0.5,
            components: vec![greycard_edit::mask::Component::default()],
            ..Default::default()
        },
        ..Default::default()
    });
    assert!(greycard_render::refine::refines(&refined));
    let steps = stages(&refined, &Purpose::Viewport, &facts, None);
    let tap = steps
        .steps
        .iter()
        .position(|s| *s == Step::Tap(Tap::MaskPicture))
        .expect("the refined masks' picture");
    let probe = steps
        .steps
        .iter()
        .position(|s| matches!(s, Step::Op(Stage::DepthProbe(_))))
        .unwrap();
    assert!(tap < probe);
    for purpose in [Purpose::ModelsSee, Purpose::Prefetch] {
        assert!(!wants_depth(&edit(true), &purpose));
        assert!(!stages(&edit(true), &purpose, &facts, None).reads_depth());
    }
    // The map given makes the list another, by its key alone.
    let map = Arc::new(greycard_ai::Mask::new(2, 1, vec![1.0, 0.5]));
    let given = |key: u64| DepthRef {
        key,
        map: map.clone(),
        af: None,
    };
    let without = stages(&edit(true), &Purpose::Viewport, &facts, None);
    let mut with = without.clone();
    with.given_depth(Some(&given(7)));
    assert_ne!(with, without);
    let mut other = without.clone();
    other.given_depth(Some(&DepthRef {
        key: 7,
        map: Arc::new(greycard_ai::Mask::new(1, 1, vec![0.0])),
        af: None,
    }));
    assert_eq!(with, other, "by the key");
    other.given_depth(Some(&given(8)));
    assert_ne!(with, other);
    other.given_depth(None);
    assert_eq!(other, without);
    crate::testing::remove_dir_retry(&dir);
}

/// A walk without the map, then the same list given it: the second
/// walks again from the patched picture, the picture to the bit the
/// first's and the one without the probe (the probe changes nothing),
/// and what the probe read is carried with the picture, so a walk that
/// starts past it still says it.
#[test]
fn the_map_given_after_walks_again_from_the_patched_picture() {
    let (dir, paths) = dngs("depth-resume", &["a.dng"], 96, 64);
    let (input, _) = open(&paths[0]).unwrap();
    let facts = input.walked().facts(0);
    let walking = input.walked();
    let (mut steps, plan) = window_steps(&edit(true), &facts, None, false);
    let mut kept = crate::walk::Kept::new();
    let walk = |steps: &crate::stages::Steps, kept: &mut crate::walk::Kept| {
        crate::walk::walk(
            steps,
            &plan,
            &walking,
            kept,
            &mut crate::walk::NoModels,
            &mut None,
            &NoHold,
        )
        .unwrap()
    };
    let first = walk(&steps, &mut kept);
    assert_eq!(first.meta.depth, Some(DepthRead::Without));
    let given = DepthRef {
        key: 1,
        map: Arc::new(greycard_ai::Mask::new(4, 3, vec![0.5; 12])),
        af: None,
    };
    steps.given_depth(Some(&given));
    let second = walk(&steps, &mut kept);
    assert_eq!(second.from, Some(Keep::Patched));
    assert_eq!(second.meta.depth, Some(DepthRead::Given(given.clone())));
    let third = walk(&steps, &mut kept);
    assert_eq!(third.from, Some(Keep::Developed), "nothing to walk");
    assert_eq!(third.meta.depth, Some(DepthRead::Given(given)));
    let picture = |w: &crate::walk::Walked| match &w.buf {
        crate::walk::Buf::Working(image) => image.data.clone(),
        _ => panic!("on the CPU, in memory"),
    };
    let (plain_steps, plain_plan) = window_steps(&edit(false), &facts, None, false);
    let plain = crate::walk::walk(
        &plain_steps,
        &plain_plan,
        &walking,
        &mut crate::walk::Kept::new(),
        &mut crate::walk::NoModels,
        &mut None,
        &NoHold,
    )
    .unwrap();
    assert_eq!(plain.meta.depth, None);
    assert!(
        picture(&first) == picture(&plain),
        "the probe changes nothing"
    );
    assert!(picture(&second) == picture(&plain));
    crate::testing::remove_dir_retry(&dir);
}

/// The depth report of a develop's outcome.
fn depth_of(outcome: &Outcome) -> DepthReport {
    match outcome {
        Outcome::Developed { fills, .. } => fills.depth.clone(),
        Outcome::Failed { message, .. } => panic!("{message}"),
        _ => panic!("developed"),
    }
}

/// One round of the window's develop of `edit` on `input`.
fn round(
    input: &Input,
    edit: &Edit,
    generation: u64,
    held: &mut Option<FrameKept>,
    ai: &mut Ai,
    round: &mut Round,
) -> (Outcome, Arc<WorkingImage>) {
    let deliver: Deliver = Arc::new(|_| {});
    let (outcome, picture) = develop_round(
        input,
        edit,
        0,
        generation,
        held,
        ai,
        (None, None),
        &mut None,
        &deliver,
        round,
        &NoHold,
    );
    (outcome, picture.expect("a picture on the CPU"))
}

/// The window's rounds: the first picture without the map, said
/// pending, and the worker's round after it makes the map and walks
/// again, the base kept; a slider moved after reads the map kept, the
/// model not run again; another frame has none of the first's; and
/// the picture is the edit's without the probe throughout.
#[test]
fn the_windows_rounds_give_the_map_once() {
    let (dir, paths) = dngs("depth-window", &["a.dng", "b.dng"], 96, 64);
    let mut ai = ai_on(&dir, true);
    ai.forget(Some(paths[0].clone()));
    let (input, _) = open(&paths[0]).unwrap();
    let mut held = None;
    let (first, p1) = round(
        &input,
        &edit(true),
        1,
        &mut held,
        &mut ai,
        &mut Round::first(),
    );
    assert_eq!(depth_of(&first), DepthReport::Pending);
    assert_eq!(ai.depth_runs(), 0, "the first picture runs no model");
    let h = held.as_ref().unwrap();
    assert_eq!(h.meta.depth, Some(DepthRead::Without));
    let stamp = h.stamp;
    let mut first = first;
    assert!(
        super::engine::FillsDue::after(&mut first, &edit(true), 0, Round::first(), None, None)
            .is_some(),
        "a round is due"
    );
    // The worker's round: the map made, then the walk.
    super::depth::round(&mut ai, &edit(true), 0, &mut |_| {});
    assert_eq!(ai.depth_runs(), 1);
    let (second, p2) = round(
        &input,
        &edit(true),
        1,
        &mut held,
        &mut ai,
        &mut Round::next((0, 0)),
    );
    assert_eq!(depth_of(&second), DepthReport::Given);
    let want = ai.develop_depth_cached(&paths[0], &edit(true), 0).unwrap();
    let h = held.as_ref().unwrap();
    assert_eq!(h.meta.depth, Some(DepthRead::Given(want.clone())));
    assert_eq!(h.stamp, stamp, "the base kept");
    let mut second = second;
    assert!(
        super::engine::FillsDue::after(
            &mut second,
            &edit(true),
            0,
            Round::next((0, 0)),
            Some(0),
            None
        )
        .is_none(),
        "the rounds end"
    );
    assert!(p1.data == p2.data, "the probe changes nothing");
    let (_, plain) = round(
        &input,
        &edit(false),
        1,
        &mut None,
        &mut ai_on(&dir, false),
        &mut Round::first(),
    );
    assert!(plain.data == p1.data);
    // A slider moved: the map kept, no run.
    for (i, exposure) in [0.2, 0.4, 0.6].into_iter().enumerate() {
        let mut moved = edit(true);
        moved.light.exposure = exposure;
        let (o, _) = round(
            &input,
            &moved,
            2 + i as u64,
            &mut held,
            &mut ai,
            &mut Round::first(),
        );
        assert_eq!(depth_of(&o), DepthReport::Given);
    }
    assert_eq!(ai.depth_runs(), 1, "a drag never runs the model");
    // Another frame: not the first's map.
    ai.forget(Some(paths[1].clone()));
    let (other, _) = open(&paths[1]).unwrap();
    let mut held_b = None;
    let (o, _) = round(
        &other,
        &edit(true),
        9,
        &mut held_b,
        &mut ai,
        &mut Round::first(),
    );
    assert_eq!(depth_of(&o), DepthReport::Pending);
    assert_eq!(
        held_b.as_ref().unwrap().meta.depth,
        Some(DepthRead::Without)
    );
    super::depth::round(&mut ai, &edit(true), 0, &mut |_| {});
    let given_b = ai.develop_depth_cached(&paths[1], &edit(true), 0).unwrap();
    assert_ne!(given_b, want);
    crate::testing::remove_dir_retry(&dir);
}

/// Without the model the window's develop draws without what reads the
/// depth, says why in the Depth mask's words, and asks no round: no
/// model is run or fetched. A run that failed is said so too, and the
/// rounds end on it.
#[test]
fn without_the_model_the_window_draws_without_and_asks_no_round() {
    let (dir, paths) = dngs("depth-window-missing", &["a.dng"], 96, 64);
    let mut ai = ai_on(&dir, false);
    ai.forget(Some(paths[0].clone()));
    let (input, _) = open(&paths[0]).unwrap();
    let mut held = None;
    let (mut o, picture) = round(
        &input,
        &edit(true),
        1,
        &mut held,
        &mut ai,
        &mut Round::first(),
    );
    let DepthReport::Missing(why) = depth_of(&o) else {
        panic!("missing: {:?}", depth_of(&o));
    };
    assert!(
        why.contains("not downloaded") || greycard_ai::runtime::status().is_err(),
        "{why}"
    );
    assert_eq!(held.as_ref().unwrap().meta.depth, Some(DepthRead::Without));
    assert!(
        super::engine::FillsDue::after(&mut o, &edit(true), 0, Round::first(), None, None)
            .is_none()
    );
    // The worker's round, were one asked, fails and says so after.
    super::depth::round(&mut ai, &edit(true), 0, &mut |_| {});
    let (o, again) = round(
        &input,
        &edit(true),
        1,
        &mut held,
        &mut ai,
        &mut Round::next((0, 0)),
    );
    assert!(matches!(depth_of(&o), DepthReport::Missing(_)));
    assert!(picture.data == again.data);
    assert!(!dir.join("models").exists(), "nothing fetched");
    crate::testing::remove_dir_retry(&dir);
}

/// The worker's own loop: an open's first picture says the depth
/// pending, the round after it under the same generation has it; a
/// slider moved after has it at once with no round after; another
/// frame opened runs its own round. One answer kept for each frame.
#[test]
fn the_worker_makes_the_depth_after_the_first_picture() {
    let (dir, paths) = dngs("depth-worker", &["a.dng", "b.dng"], 96, 64);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let worker = Worker::new(move |o| match o {
        Outcome::Developed {
            generation, fills, ..
        } => tx.lock().unwrap().send((generation, fills.depth)).unwrap(),
        Outcome::Failed { message, .. } => panic!("{message}"),
        _ => {}
    });
    worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
    worker.depth_by_test(stand_in);
    let open_of = |path: &std::path::Path, generation: u64| Job::Open {
        path: path.to_path_buf(),
        version: None,
        edit: edit(true),
        generation,
        seed_blend: false,
        turn: 0,
        stance_known: false,
        learned: Vec::new(),
    };
    let wait = std::time::Duration::from_secs(120);
    let next = || rx.recv_timeout(wait).expect("the worker says");
    worker.send(open_of(&paths[0], 1));
    assert_eq!(next(), (1, DepthReport::Pending));
    assert_eq!(next(), (1, DepthReport::Given));
    let mut moved = edit(true);
    moved.light.exposure = 0.5;
    worker.send(Job::Develop {
        edit: moved,
        generation: 2,
        turn: 0,
        of: None,
    });
    assert_eq!(next(), (2, DepthReport::Given));
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(800))
            .is_err(),
        "no round after a develop that had the map"
    );
    worker.send(open_of(&paths[1], 3));
    assert_eq!(next(), (3, DepthReport::Pending));
    assert_eq!(next(), (3, DepthReport::Given));
    worker.stop();
    let answers = std::fs::read_dir(dir.join("masks"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".answer.png"))
        .count();
    assert_eq!(answers, 2, "one answer a frame");
    crate::testing::remove_dir_retry(&dir);
}

/// An export makes the map before its walk and gives it to the stage;
/// without the model it is written without it and says so in what was
/// left out, nothing fetched.
#[test]
fn an_export_makes_the_depth_before_its_walk() {
    let (dir, paths) = dngs("depth-export", &["a.dng"], 96, 64);
    let (input, _) = open(&paths[0]).unwrap();
    let facts = input.walked().facts(0);
    let deliver: Deliver = Arc::new(|_| {});
    let settings = greycard_render::export::Settings::default();
    let export = |ai: &mut Ai| {
        ai.forget(Some(paths[0].clone()));
        super::export::walk_for_export(
            input.walked(),
            &edit(true),
            0,
            &mut WorkerModels::new(ai, None, &deliver, 0),
            None,
            &settings,
            &mut crate::walk::Kept::new(),
            &mut None,
        )
        .expect("the export's walk")
    };
    let mut ai = ai_on(&dir, true);
    let (image, _, left_out) = export(&mut ai);
    assert!(left_out.is_empty(), "{left_out:?}");
    assert_eq!(ai.depth_runs(), 1, "made before the walk");
    let want = ai.develop_depth_cached(&paths[0], &edit(true), 0).unwrap();
    // The list the export walked had it: the same models' answer given.
    let purpose = Purpose::Export(Box::new(settings.clone()));
    let mut steps = stages(&edit(true), &purpose, &facts, None);
    let mut models = WorkerModels::new(&mut ai, None, &deliver, 0);
    models.edit = edit(true);
    assert_eq!(models.depth_for_export(&mut steps), None);
    assert!(
        steps
            .ops()
            .any(|s| matches!(s, Stage::DepthProbe(Some(d)) if *d == want))
    );
    drop(models);
    assert_eq!(ai.depth_runs(), 1, "read from then on");
    // No model: out without it, said.
    let mut bare = ai_on(&dir.join("bare"), false);
    let (without, _, left_out) = export(&mut bare);
    assert_eq!(left_out.len(), 1, "{left_out:?}");
    assert!(
        left_out[0].starts_with("the depth probe: the depth map: ")
            && left_out[0].ends_with("; written without it"),
        "{}",
        left_out[0]
    );
    assert!(image.data == without.data, "the probe changes nothing");
    assert!(!dir.join("bare").join("models").exists(), "nothing fetched");
    crate::testing::remove_dir_retry(&dir);
}

/// Two frames, the second squarer, so a run of the Depth model on it
/// adds to the session the first left on the card; and an `Ai` whose
/// loads load no model, on a card with room for it.
fn larger_after(what: &str) -> (crate::testing::Scratch, [PathBuf; 2], Ai) {
    let (dir, _) = dngs(what, &[], 0, 0);
    let paths = [("a.dng", 96), ("b.dng", 64)].map(|(name, width)| {
        let path = dir.join(name);
        crate::testing::linear_dng(&path, width, 64, "Test", "Cam");
        path
    });
    da3::load_by_test();
    let store = crate::ai::test_support::store_with(&dir.join("models"), &greycard_ai::DEPTH);
    let mut ai = Ai::for_test(store, vec![Provider::WebGpu, Provider::Cpu]);
    ai.free_memory_by_test = Some(8 << 30);
    (dir, paths, ai)
}

/// The loads of [`larger_after`]'s two frames where the card filled up
/// between them: the first's on the card, the second's on the CPU.
fn card_then_cpu() -> Vec<Vec<Provider>> {
    vec![vec![Provider::WebGpu, Provider::Cpu], vec![Provider::Cpu]]
}

/// An export whose card fills up after its first frame makes the next
/// frame's depth on the CPU at its first try, where no mask may fall
/// there: not refused, not waited for, and nothing left out.
#[test]
fn an_exports_held_depth_model_short_of_the_card_runs_on_the_cpu() {
    let (_dir, paths, mut ai) = larger_after("depth-export-short");
    let deliver: Deliver = Arc::new(|_| {});
    let settings = greycard_render::export::Settings::default();
    ai.set_patience(Some(crate::ai::Patience {
        tries: crate::ai::PATIENT_TRIES,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| false),
    }));
    ai.set_cpu_fallback(false);
    let waits = crate::ai::waits_by_test();
    for path in &paths {
        let (input, _) = open(path).unwrap();
        ai.forget(Some(path.clone()));
        let mut models = WorkerModels::new(&mut ai, None, &deliver, 0);
        models.patient = true;
        let (_, _, left_out) = super::export::walk_for_export(
            input.walked(),
            &edit(true),
            0,
            &mut models,
            None,
            &settings,
            &mut crate::walk::Kept::new(),
            &mut None,
        )
        .expect("the export's walk");
        drop(models);
        assert!(left_out.is_empty(), "{left_out:?}");
        ai.free_memory_by_test = Some(1 << 28);
    }
    assert!(!ai.short_failed(), "the frame is not tried again");
    assert_eq!(crate::ai::waits_by_test(), waits);
    assert_eq!(da3::take_loads_by_test(), card_then_cpu());
}

/// The masks pasted onto many frames, the card filling up after the
/// first: the next frame's depth map is made on the CPU, though that
/// job's masks may not fall there, and the thumbnail is not left to wait
/// for a model.
#[test]
fn pasted_depth_masks_short_of_the_card_are_made_on_the_cpu() {
    use super::masks::{MasksMade, masks_for};
    let (_dir, paths, mut ai) = larger_after("depth-pasted-short");
    let mut masked = Edit::default();
    let mut a = greycard_edit::Adjustment {
        id: 1,
        ..Default::default()
    };
    a.mask.components.push(greycard_edit::mask::Component {
        shape: greycard_edit::mask::Shape::Depth {
            near: 0.0,
            far: 0.3,
            near_feather: 0.0,
            far_feather: 0.1,
        },
        ..Default::default()
    });
    a.look.light.exposure = 0.7;
    masked.adjustments.push(a);
    ai.keep_depth(true);
    for path in &paths {
        super::tests::write_sidecar(path, masked.clone(), 0);
        let frame = Frame::file(path);
        assert_eq!(masks_for(&frame, &mut ai, None, &|_| false), MasksMade::All);
        ai.free_memory_by_test = Some(1 << 28);
    }
    assert_eq!(da3::take_loads_by_test(), card_then_cpu());
}

/// The reduced develop reads the map from the cache alone, before the
/// decode: none wanted without the probe; not cached, drawn without it
/// (with the model or not, and the model never run); cached, given, and
/// the picture as without the probe.
#[test]
fn the_reduced_develop_reads_the_depth_from_the_cache_alone() {
    use crate::reduced::ReducedDepth;
    let (dir, paths) = dngs("depth-reduced", &["a.dng"], 96, 64);
    let path = &paths[0];
    let mut bare = ai_on(&dir, false);
    assert!(matches!(
        crate::reduced::depth_ready(&mut bare, path, &edit(false), 0),
        ReducedDepth::Off
    ));
    assert!(matches!(
        crate::reduced::depth_ready(&mut bare, path, &edit(true), 0),
        ReducedDepth::Without(why, _) if why.contains("not downloaded")
    ));
    let mut ai = ai_on(&dir, true);
    assert!(crate::reduced::depth_ready(&mut ai, path, &edit(true), 0).without());
    assert_eq!(ai.depth_runs(), 0, "never run by the reduced develop");
    ai.develop_depth(path, &edit(true), 0).unwrap();
    let mut reader = ai_on(&dir, false);
    let ReducedDepth::Given(depth) = crate::reduced::depth_ready(&mut reader, path, &edit(true), 0)
    else {
        panic!("cached");
    };
    let with = crate::reduced::develop_reading(
        path,
        &edit(true),
        0,
        None,
        (None, Some(&depth), None),
        &NoHold,
    )
    .unwrap();
    let plain = crate::reduced::develop(path, &edit(false), 0, None).unwrap();
    assert!(with.image.data == plain.image.data);
    crate::testing::remove_dir_retry(&dir);
}

/// A round whose run the card is short of gives the card back and then
/// runs again; the second run, the card freed, makes the map.
#[test]
fn a_short_run_is_asked_again_after_the_give_back() {
    let (dir, paths) = dngs("depth-round-short", &["a.dng"], 96, 64);
    let mut ai = ai_on(&dir, true);
    ai.forget(Some(paths[0].clone()));
    ai.depth_short_by_test = 1;
    let mut said = Vec::new();
    let runs = std::cell::Cell::new(0);
    super::depth::round(&mut ai, &edit(true), 0, &mut |ai| {
        runs.set(ai.depth_runs());
        said.push("given back");
    });
    assert_eq!(said, ["given back"]);
    assert_eq!(runs.get(), 1, "the first run before the give-back");
    assert_eq!(ai.depth_runs(), 2, "and the second after it");
    assert!(ai.develop_depth_cached(&paths[0], &edit(true), 0).is_some());
    assert!(
        ai.take_short().is_none() && !ai.take_mask_short(),
        "the round's shorts taken"
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A round short twice keeps the depth as failed: the next settle's
/// develop says it missing and asks no round, so the model is not
/// loaded twice again; a give-back that frees the card, or the frame
/// opened again, asks it again.
#[test]
fn a_twice_short_round_is_not_asked_again_on_the_next_settle() {
    let (dir, paths) = dngs("depth-round-twice", &["a.dng"], 96, 64);
    let mut ai = ai_on(&dir, true);
    ai.forget(Some(paths[0].clone()));
    let (input, _) = open(&paths[0]).unwrap();
    ai.depth_short_by_test = 2;
    let mut gave = 0;
    super::depth::round(&mut ai, &edit(true), 0, &mut |_| gave += 1);
    assert_eq!((gave, ai.depth_runs()), (1, 2));
    assert!(
        ai.develop_depth_missing(&paths[0], &edit(true), 0)
            .is_some()
    );
    let mut held = None;
    let mut moved = edit(true);
    moved.light.exposure = 0.3;
    let (mut o, _) = round(&input, &moved, 2, &mut held, &mut ai, &mut Round::first());
    assert!(matches!(depth_of(&o), DepthReport::Missing(_)));
    assert!(
        super::engine::FillsDue::after(&mut o, &moved, 0, Round::first(), None, None).is_none(),
        "no round on the settle"
    );
    assert_eq!(ai.depth_runs(), 2, "the model not loaded again");
    ai.depth_card_freed();
    assert_eq!(ai.develop_depth_missing(&paths[0], &edit(true), 0), None);
    ai.depth_stayed_short(&paths[0], &edit(true), 0, "short".into());
    ai.forget(Some(paths[0].clone()));
    assert_eq!(ai.develop_depth_missing(&paths[0], &edit(true), 0), None);
    crate::testing::remove_dir_retry(&dir);
}

/// `edit(false)` with the lens blur on at `amount`, focused on the near
/// plane, or Auto.
fn blurred(amount: f32, focus: Option<f32>) -> Edit {
    let mut e = edit(false);
    e.lens_blur.enabled = true;
    e.lens_blur.amount = amount;
    e.lens_blur.focus = focus;
    e
}

/// A depth step at the model's size over a 3:2 frame: the left half at
/// the near plane, the right half five times as far.
fn step_map() -> DepthRef {
    let (w, h) = (24, 16);
    DepthRef {
        key: 5,
        map: Arc::new(greycard_ai::Mask::new(
            w,
            h,
            (0..w * h)
                .map(|i| if i % w < w / 2 { 1.0 } else { 0.2 })
                .collect(),
        )),
        af: None,
    }
}

/// The lens blur is a step only where it acts, read as a stage that
/// reads the depth: off, at no Amount, or at its default, the list is
/// the one without it, so every existing sidecar develops as before.
/// On, it sits past the patched picture and the refined masks' picture,
/// before the Detail section, with the blurred picture kept after it,
/// in the window's, an export's, and the reduced develop's lists, and
/// in none of what the models see.
#[test]
fn the_lens_blur_is_a_step_only_where_it_acts() {
    let (dir, paths) = dngs("lens-blur-stages", &["a.dng"], 96, 64);
    let (input, _) = open(&paths[0]).unwrap();
    let facts = input.walked().facts(0);
    let export = Purpose::Export(Box::default());
    let plain = edit(false);
    let mut off = blurred(0.8, Some(0.4));
    off.lens_blur.enabled = false;
    let none = blurred(0.0, None);
    for purpose in [
        Purpose::Viewport,
        export.clone(),
        Purpose::Reduced,
        Purpose::ModelsSee,
    ] {
        let want = stages(&plain, &purpose, &facts, None);
        for e in [&off, &none] {
            assert_eq!(stages(e, &purpose, &facts, None), want, "{purpose:?}");
            assert!(!needs(e, &purpose).depth);
        }
    }
    let on = blurred(0.5, None);
    for purpose in [Purpose::Viewport, export, Purpose::Reduced] {
        let steps = stages(&on, &purpose, &facts, None);
        let at = |want: &dyn Fn(&Step) -> bool| steps.steps.iter().position(want);
        let blur = at(&|s| matches!(s, Step::Op(Stage::LensBlur(b)) if b.depth.is_none()))
            .expect("the lens blur");
        let patched = at(&|s| *s == Step::Keep(Keep::Patched)).unwrap();
        let kept = at(&|s| *s == Step::Keep(Keep::Blurred)).unwrap();
        let detail = at(&|s| matches!(s, Step::Op(Stage::LocalContrast(_)))).unwrap();
        assert!(
            patched < blur && blur + 1 == kept && kept < detail,
            "{purpose:?}"
        );
        assert!(steps.reads_depth() && needs(&on, &purpose).depth);
        assert_eq!(steps.depth_readers(), ["lens blur"]);
    }
    assert!(!wants_depth(&on, &Purpose::ModelsSee));
    assert!(
        !stages(&on, &Purpose::ModelsSee, &facts, None)
            .ops()
            .any(|s| matches!(s, Stage::LensBlur(_)))
    );
    crate::testing::remove_dir_retry(&dir);
}

/// The window's walk without the map draws the picture as without the
/// lens blur, to the bit, and says so; given a depth step, it walks
/// again from the patched picture: the near half, in focus, is the
/// patched picture to the bit and the far half is blurred. A Detail move
/// after walks from the blurred picture.
#[test]
fn the_lens_blur_reads_its_depth_and_keeps_the_focus_sharp() {
    let (dir, paths) = dngs("lens-blur-walk", &["a.dng"], 96, 64);
    let (input, _) = open(&paths[0]).unwrap();
    let facts = input.walked().facts(0);
    let walking = input.walked();
    let on = blurred(1.0, Some(1.0));
    let (mut steps, plan) = window_steps(&on, &facts, None, false);
    let mut kept = crate::walk::Kept::new();
    let walk = |steps: &crate::stages::Steps,
                plan: &[crate::walk::Place],
                kept: &mut crate::walk::Kept| {
        crate::walk::walk(
            steps,
            plan,
            &walking,
            kept,
            &mut crate::walk::NoModels,
            &mut None,
            &NoHold,
        )
        .unwrap()
    };
    let picture = |w: &crate::walk::Walked| match &w.buf {
        crate::walk::Buf::Working(image) => image.data.clone(),
        _ => panic!("on the CPU, in memory"),
    };
    let first = walk(&steps, &plan, &mut kept);
    assert_eq!(first.meta.depth, Some(DepthRead::Without));
    let (plain_steps, plain_plan) = window_steps(&edit(false), &facts, None, false);
    let plain = walk(&plain_steps, &plain_plan, &mut crate::walk::Kept::new());
    assert!(picture(&first) == picture(&plain), "no map, no blur");

    let map = step_map();
    steps.given_depth(Some(&map));
    let second = walk(&steps, &plan, &mut kept);
    assert_eq!(second.from, Some(Keep::Patched));
    assert_eq!(second.meta.depth, Some(DepthRead::Given(map.clone())));
    let patched = kept.picture(Keep::Patched).unwrap().clone();
    let blurred = kept.picture(Keep::Blurred).unwrap().clone();
    let (w, h) = (patched.width, patched.height);
    let (mut near, mut far) = (0usize, 0f32);
    for y in 0..h {
        for x in 0..w {
            let i = 3 * (y * w + x);
            let (a, b) = (&patched.data[i..i + 3], &blurred.data[i..i + 3]);
            if x < w / 2 - 8 {
                assert_eq!(a, b, "in focus at ({x}, {y})");
                near += 1;
            } else if x > w / 2 + 8 {
                far = far.max((0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max));
            }
        }
    }
    assert!(near > 0 && far > 1e-3, "far moved by {far}");

    let mut clearer = on.clone();
    clearer.detail.clarity = 0.6;
    let (mut moved, plan) = window_steps(&clearer, &facts, None, false);
    moved.given_depth(Some(&map));
    let third = walk(&moved, &plan, &mut kept);
    assert_eq!(third.from, Some(Keep::Blurred));
    crate::testing::remove_dir_retry(&dir);
}

/// An export makes the depth before the walk and blurs with it; without
/// the model it is written without the blur, its picture the one with
/// no lens blur, and says so in what was left out, nothing fetched.
#[test]
fn an_export_without_the_depth_model_goes_without_the_lens_blur() {
    let (dir, paths) = dngs("lens-blur-export", &["a.dng"], 96, 64);
    let (input, _) = open(&paths[0]).unwrap();
    let deliver: Deliver = Arc::new(|_| {});
    let settings = greycard_render::export::Settings::default();
    let export = |ai: &mut Ai, edit: &Edit| {
        ai.forget(Some(paths[0].clone()));
        super::export::walk_for_export(
            input.walked(),
            edit,
            0,
            &mut WorkerModels::new(ai, None, &deliver, 0),
            None,
            &settings,
            &mut crate::walk::Kept::new(),
            &mut None,
        )
        .expect("the export's walk")
    };
    let on = blurred(1.0, None);
    let mut plain_ai = ai_on(&dir.join("plain"), false);
    let (plain, ..) = export(&mut plain_ai, &edit(false));
    let mut ai = ai_on(&dir, true);
    let (with, _, left_out) = export(&mut ai, &on);
    assert!(left_out.is_empty(), "{left_out:?}");
    assert_eq!(ai.depth_runs(), 1, "made before the walk");
    assert!(with.data != plain.data, "blurred");
    let mut bare = ai_on(&dir.join("bare"), false);
    let (without, _, left_out) = export(&mut bare, &on);
    assert_eq!(left_out.len(), 1, "{left_out:?}");
    assert!(
        left_out[0].starts_with("the lens blur: the depth map: ")
            && left_out[0].contains("not downloaded")
            && left_out[0].ends_with("; written without it"),
        "{}",
        left_out[0]
    );
    assert!(without.data == plain.data, "as without the lens blur");
    assert!(!dir.join("bare").join("models").exists(), "nothing fetched");
    crate::testing::remove_dir_retry(&dir);
}

/// The reduced develop with no map cached draws without the lens blur,
/// its picture as without it, and with the map cached draws it.
#[test]
fn the_reduced_develop_draws_the_lens_blur_only_with_the_map_cached() {
    use crate::reduced::ReducedDepth;
    let (dir, paths) = dngs("lens-blur-reduced", &["a.dng"], 384, 256);
    let path = &paths[0];
    let on = blurred(1.0, None);
    let mut ai = ai_on(&dir, true);
    let depth = crate::reduced::depth_ready(&mut ai, path, &on, 0);
    assert!(depth.without());
    let without =
        crate::reduced::develop_reading(path, &on, 0, None, (None, depth.map(), None), &NoHold)
            .unwrap();
    let plain = crate::reduced::develop(path, &edit(false), 0, None).unwrap();
    assert!(without.image.data == plain.image.data);
    ai.develop_depth(path, &on, 0).unwrap();
    let ReducedDepth::Given(map) = crate::reduced::depth_ready(&mut ai, path, &on, 0) else {
        panic!("cached");
    };
    let with =
        crate::reduced::develop_reading(path, &on, 0, None, (None, Some(&map), None), &NoHold)
            .unwrap();
    assert!(with.image.data != plain.image.data, "blurred");
    crate::testing::remove_dir_retry(&dir);
}

/// An export makes the map of a frame whose thumbnails the reduced
/// develop made without it: they count as kept no more, and the export
/// tells their cells, which ask again; the frame is then made with it.
/// One whose export left the map unmade, or whose lens blur is off,
/// tells nothing.
#[test]
fn an_export_s_map_ends_the_thumbnails_made_without_it() {
    use crate::edited_pictures::{BIG, Edited, Made, REDUCED_RECIPE, Shows};
    let (dir, paths) = dngs("lens-blur-thumbs", &["a.dng"], 96, 64);
    let path = &paths[0];
    let on = blurred(1.0, None);
    let cache: ThumbCache = Arc::new(std::sync::Mutex::new(Some(
        greycard_library::thumbs::Thumbs::at(
            dir.join("thumbs"),
            greycard_library::thumbs::DEFAULT_CAP,
        )
        .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
    )));
    let edited = Edited::new(cache);
    let hash = greycard_library::hash_file(path).unwrap();
    let frame = crate::version_key::Key::file(path);
    edited.settle_key(&frame, &hash, 7, None);
    let mut reducer_ai = ai_on(&dir, false);
    let depth = crate::reduced::depth_ready(&mut reducer_ai, path, &on, 0);
    let wait = depth.wait().expect("without the map").clone();
    let picture = |size: u32| greycard_library::thumbs::Thumb {
        width: size,
        height: size / 2,
        rgb: vec![90; (size * (size / 2) * 3) as usize],
    };
    let made = Made {
        big: picture(BIG),
        thumbs: crate::made::MADE.iter().map(|&s| (s, picture(s))).collect(),
    };
    let marked = edited.mark(&hash, 7, REDUCED_RECIPE).expect("free");
    edited
        .store_reduced_as(&hash, 7, &made, &marked, Some(&wait))
        .unwrap();
    drop(marked);
    assert!(edited.all_kept(&hash, 7));
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = told.clone();
    let deliver: Deliver = Arc::new(move |o| {
        if let Outcome::EditedKept { frame } = o {
            heard.lock().unwrap().push(frame);
        }
    });
    // No model: the export goes without the map, and tells nothing.
    let mut bare = ai_on(&dir, false);
    assert!(bare.develop_depth(path, &on, 0).is_err());
    super::engine::depth_made(&edited, &bare, (path, &on, 0), &deliver);
    assert!(told.lock().unwrap().is_empty() && edited.all_kept(&hash, 7));
    // The export's map made: no longer kept, and the frame told.
    let mut export_ai = ai_on(&dir, true);
    export_ai.develop_depth(path, &on, 0).unwrap();
    assert!(!edited.all_kept(&hash, 7), "stale once the map is cached");
    assert!(edited.lookup(&hash, BIG, Shows::Edit(7)).is_none());
    super::engine::depth_made(&edited, &export_ai, (path, &edit(false), 0), &deliver);
    assert!(
        told.lock().unwrap().is_empty(),
        "no lens blur, nothing told"
    );
    super::engine::depth_made(&edited, &export_ai, (path, &on, 0), &deliver);
    assert_eq!(*told.lock().unwrap(), vec![frame]);
    // The reduced develop's next look finds the map.
    assert!(matches!(
        crate::reduced::depth_ready(&mut reducer_ai, path, &on, 0),
        crate::reduced::ReducedDepth::Given(_)
    ));
    crate::testing::remove_dir_retry(&dir);
}
