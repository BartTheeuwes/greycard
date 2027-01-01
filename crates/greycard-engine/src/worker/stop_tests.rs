//! A develop that stops when nobody wants it: the window's first round
//! giving way to a newer request, and an export's frame to its set's
//! cancel.

use super::supersede::Superseded;
use super::tests::aberrated_frame;
use super::*;
use crate::stages::{Keep, Stage};
use greycard_edit::WhiteBalance;

/// An edit at the white `temperature`, which makes a base of its own.
fn white(temperature: f64) -> Edit {
    Edit {
        white_balance: WhiteBalance::Custom {
            temperature,
            tint: 0.0,
        },
        ..Edit::default()
    }
}

/// `edit` with its sharpen on at `iterations`: another develop of the
/// same base.
fn sharpened(edit: &Edit, iterations: u32) -> Edit {
    let mut edit = edit.clone();
    edit.sharpen.enabled = true;
    edit.sharpen.iterations = iterations;
    edit
}

fn develop(edit: &Edit, generation: u64) -> Job {
    Job::Develop {
        edit: edit.clone(),
        generation,
        turn: 0,
        of: None,
    }
}

/// A first round of `edit` on `input` from `held`, on the CPU, under
/// the hold a worker on `queue` gives it: the outcome and the round.
fn first_round(
    input: &Input,
    edit: &Edit,
    generation: u64,
    held: &mut Option<FrameKept>,
    queue: &Mutex<Queue>,
    (path, open): (Option<&std::path::Path>, bool),
) -> (Outcome, develop::Round) {
    let deliver: Deliver = Arc::new(|_| {});
    let hold = Superseded::new(queue, path, open, input, None, false);
    let mut round = Round::first().superseded();
    let (outcome, _) = develop_round(
        input,
        edit,
        0,
        generation,
        held,
        &mut Ai::new(),
        (None, None),
        &mut None,
        &deliver,
        &mut round,
        &hold,
    );
    (outcome, round)
}

/// A develop of `edit` through, with nothing to give way to.
fn through(input: &Input, edit: &Edit, held: &mut Option<FrameKept>) -> Arc<Halves> {
    let deliver: Deliver = Arc::new(|_| {});
    let (outcome, _) = develop_round(
        input,
        edit,
        0,
        9,
        held,
        &mut Ai::new(),
        (None, None),
        &mut None,
        &deliver,
        &mut Round::first(),
        &crate::walk::NoHold,
    );
    match outcome {
        Outcome::Developed {
            image: Developed::Halves(h),
            ..
        } => h,
        _ => panic!("the develop failed"),
    }
}

fn bits(h: &Halves) -> Vec<u16> {
    h.pixels.iter().map(|v| v.to_bits()).collect()
}

/// A develop making a new base gives way at the stage a newer develop
/// of another base is sent at: it says it gave way and delivers
/// nothing, keeps no base, no developed picture, and no develop for the
/// frame's pictures to be made from; the newer develop after it is a
/// fresh one's to the bit.
#[test]
fn a_superseded_develop_stops_keeps_nothing_and_the_newer_is_a_fresh_one() {
    let input = Input::Raw(Arc::new(aberrated_frame(160, 120)));
    let queue = Mutex::new(Queue::default());
    let mut held = None;
    through(&input, &Edit::default(), &mut held);
    queue.lock().unwrap().newer_at_by_test = Some(("demosaic", develop(&white(4000.0), 3)));
    let (outcome, round) = first_round(&input, &white(6500.0), 2, &mut held, &queue, (None, false));
    assert!(round.gave_way);
    assert!(matches!(outcome, Outcome::Failed { generation: 2, .. }));
    assert_eq!(queue.lock().unwrap().gave_way_by_test, ["demosaic"]);
    let h = held.as_ref().unwrap();
    assert!(!h.kept.holds(Keep::Base), "no base of the stopped edit");
    assert!(!h.kept.holds(Keep::Developed), "no developed picture");
    assert!(
        h.developed_as.is_none(),
        "nothing for the pictures to be made from"
    );
    let after = through(&input, &white(4000.0), &mut held);
    let fresh = through(&input, &white(4000.0), &mut None);
    assert_eq!(bits(&after), bits(&fresh));
}

/// A newer develop of the same base: the base being made is what it
/// starts from, so the develop goes on past the stage the newer one was
/// sent at, keeps the base, and gives way only after it; the newer
/// develop takes the base up without making it again, and is a fresh
/// one's to the bit.
#[test]
fn a_develop_whose_base_the_newer_needs_makes_the_base_and_then_gives_way() {
    let input = Input::Raw(Arc::new(aberrated_frame(160, 120)));
    let queue = Mutex::new(Queue::default());
    let mut held = None;
    through(&input, &Edit::default(), &mut held);
    let stale = sharpened(&white(6500.0), 10);
    let newer = sharpened(&white(6500.0), 30);
    queue.lock().unwrap().newer_at_by_test = Some(("demosaic", develop(&newer, 3)));
    let stamp = held.as_ref().unwrap().stamp;
    let (_, round) = first_round(&input, &stale, 2, &mut held, &queue, (None, false));
    assert!(round.gave_way, "nothing past the base is the newer one's");
    let at = queue.lock().unwrap().gave_way_by_test.clone();
    assert_eq!(at.len(), 1);
    assert!(
        !matches!(
            at[0],
            "prepare" | "CA" | "demosaic" | "move into the working space" | "lens"
        ),
        "gave way in the base, at the {}",
        at[0]
    );
    let h = held.as_ref().unwrap();
    let base = h.kept.picture(Keep::Base).cloned().expect("the base kept");
    assert!(
        Arc::ptr_eq(&base, &h.image),
        "the frame's base is the new one"
    );
    assert_eq!(h.stamp, stamp + 1, "a new base for the masks");
    assert!(
        h.planes.is_none() && h.mask_picture.is_none(),
        "nothing of the base before stays beside it"
    );
    let after = through(&input, &newer, &mut held);
    let h = held.as_ref().unwrap();
    assert!(
        Arc::ptr_eq(h.kept.picture(Keep::Base).unwrap(), &base),
        "the newer develop started from the base"
    );
    assert_eq!(h.stamp, stamp + 1, "and did not make it again");
    assert_eq!(bits(&after), bits(&through(&input, &newer, &mut None)));
}

/// What a first round gives way to, asked before its first stage: an
/// open of another file, and a develop of the frame that needs nothing
/// it makes; never an open of its own file, an aside, a develop of
/// another file (which the worker would not make), nor, for an open's
/// round, a develop of its own frame.
#[test]
fn a_first_round_gives_way_only_to_a_request_with_no_use_for_it() {
    let input = Input::Raw(Arc::new(aberrated_frame(96, 64)));
    let here = std::path::Path::new("/frames/a.dng");
    let open = |path: &str| Job::Open {
        path: path.into(),
        version: None,
        edit: Edit::default(),
        generation: 3,
        seed_blend: false,
        turn: 0,
        stance_known: false,
        learned: Vec::new(),
    };
    let elsewhere = Job::Develop {
        edit: white(4000.0),
        generation: 3,
        turn: 0,
        of: Some(("/frames/b.dng".into(), None)),
    };
    let aside = Job::DevelopAside {
        edit: white(4000.0),
        generation: 3,
        turn: 0,
        of: None,
    };
    let gives_way = |job: Job, opening: bool| {
        let queue = Mutex::new(Queue::default());
        queue.lock().unwrap().newer_at_by_test = Some(("prepare", job));
        let (_, round) = first_round(
            &input,
            &white(6500.0),
            2,
            &mut None,
            &queue,
            (Some(here), opening),
        );
        round.gave_way
    };
    assert!(gives_way(open("/frames/b.dng"), false));
    assert!(gives_way(open("/frames/b.dng"), true));
    assert!(!gives_way(open("/frames/a.dng"), false));
    assert!(gives_way(develop(&white(4000.0), 3), false));
    assert!(
        !gives_way(develop(&white(4000.0), 3), true),
        "an open's own"
    );
    assert!(!gives_way(aside, false));
    assert!(!gives_way(elsewhere, false));
}

/// Models whose network runs in tiles and asks between them whether
/// it is still wanted, as the learned denoiser does.
struct Tiles {
    asked: usize,
}

impl crate::walk::Models for Tiles {
    fn can_denoise(
        &mut self,
        _: &'static greycard_ai::Model,
    ) -> Result<(), crate::walk::NoLearned> {
        Ok(())
    }

    fn denoise(
        &mut self,
        model: &'static greycard_ai::Model,
        frame: &RawFrame,
        prepared: &greycard_core::develop::Prepared,
    ) -> Result<Vec<f32>, crate::walk::NoLearned> {
        self.denoise_until(model, frame, prepared, &|| false)
    }

    fn denoise_until(
        &mut self,
        _: &'static greycard_ai::Model,
        _: &RawFrame,
        prepared: &greycard_core::develop::Prepared,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>, crate::walk::NoLearned> {
        for _ in 0..8 {
            self.asked += 1;
            if stop() {
                return Err(crate::walk::NoLearned::Failed("stopped".into()));
            }
        }
        greycard_core::develop::demosaic_prepared(
            prepared,
            &greycard_core::develop::DevelopSettings::default(),
        )
        .map(|(rgb, _, _)| rgb)
        .map_err(|e| crate::walk::NoLearned::Failed(e.to_string()))
    }

    fn fill(
        &mut self,
        _: &greycard_edit::retouch::Patch,
        _: &greycard_core::develop::retouch::Region,
        _: &WorkingImage,
    ) -> Option<crate::ai::FillValues> {
        None
    }

    fn could_fill_more(&mut self, _: &greycard_edit::retouch::Retouch, _: &WorkingImage) -> bool {
        false
    }

    fn rasters(
        &mut self,
        _: crate::stages::Masks,
        _: &Arc<WorkingImage>,
        _: Option<crate::walk::Patched<'_>>,
        _: &crate::walk::Meta,
    ) -> crate::walk::Rasters {
        crate::walk::Rasters::new()
    }
}

/// A hold that says stop at its `at`th ask inside the learned
/// denoiser, and never between stages.
struct InsideAt {
    asks: std::cell::Cell<usize>,
    at: usize,
}

impl crate::walk::Hold for InsideAt {
    fn give_way_inside(&self, stage: &Stage) -> bool {
        assert!(matches!(stage, Stage::Learned(_)));
        self.asks.set(self.asks.get() + 1);
        self.asks.get() >= self.at
    }
}

/// The learned denoiser stopped between its tiles is the walk's
/// give-way, not a failure the engine's own path stands in for: no
/// tile after the stop runs, the walk ends there, and nothing of it is
/// kept. Unstopped, the same walk runs every tile.
#[test]
fn the_learned_denoiser_stopped_between_tiles_gives_way() {
    let input = Input::Raw(Arc::new(aberrated_frame(96, 64)));
    let mut edit = Edit::default();
    edit.noise.learned = greycard_edit::Learned::Best;
    let (steps, plan) = window_steps(&edit, &input.walked().facts(0), None, false);
    assert!(steps.ops().any(|s| matches!(s, Stage::Learned(_))));
    let walk = |at: usize, models: &mut Tiles| {
        let mut kept = crate::walk::Kept::new();
        let hold = InsideAt {
            asks: std::cell::Cell::new(0),
            at,
        };
        let walked = crate::walk::walk(
            &steps,
            &plan,
            &input.walked(),
            &mut kept,
            models,
            &mut None,
            &hold,
        );
        (walked, kept)
    };
    let mut tiles = Tiles { asked: 0 };
    let (walked, kept) = walk(3, &mut tiles);
    assert!(matches!(
        walked,
        Err(crate::walk::Stopped::GaveWay("learned denoiser"))
    ));
    assert_eq!(tiles.asked, 3, "no tile after the stop");
    assert!(!kept.holds(Keep::Pair) && !kept.holds(Keep::Base));
    let mut tiles = Tiles { asked: 0 };
    let (walked, kept) = walk(usize::MAX, &mut tiles);
    let walked = walked.expect("the walk through");
    assert!(walked.meta.stood_in.is_none(), "the network ran");
    assert_eq!(tiles.asked, 8);
    assert!(kept.holds(Keep::Base));
}

/// A hold that says stop at its `at`th ask inside a stage, and counts
/// them by the stage's name.
struct AnyInsideAt {
    asks: std::cell::RefCell<Vec<&'static str>>,
    at: usize,
}

impl crate::walk::Hold for AnyInsideAt {
    fn give_way_inside(&self, stage: &Stage) -> bool {
        let mut asks = self.asks.borrow_mut();
        asks.push(stage.name());
        asks.len() >= self.at
    }
}

/// The Mimizan demosaic stopped between its bank's priors is the walk's
/// give-way: no prior after the stop runs, and nothing of it is kept.
/// Unstopped, it asks before each of the 21, after its search, and
/// before and after its second step. The
/// plain half of a learned pair stops the same way, past the network's
/// tiles.
#[test]
fn the_mimizan_demosaic_stopped_between_priors_gives_way() {
    let pattern = greycard_core::raw::CfaPattern::xtrans();
    let input = Input::Raw(Arc::new(super::tests::aberrated_frame_on(pattern, 96, 66)));
    let walk = |edit: &Edit, at: usize| {
        let (steps, plan) = window_steps(edit, &input.walked().facts(0), None, false);
        let mut kept = crate::walk::Kept::new();
        let hold = AnyInsideAt {
            asks: Default::default(),
            at,
        };
        let walked = crate::walk::walk(
            &steps,
            &plan,
            &input.walked(),
            &mut kept,
            &mut Tiles { asked: 0 },
            &mut None,
            &hold,
        );
        (walked, kept, hold.asks.into_inner())
    };
    let mut edit = Edit {
        demosaic: greycard_edit::Demosaic::Mimizan,
        ..Edit::default()
    };
    let (walked, kept, asks) = walk(&edit, 3);
    assert!(matches!(
        walked,
        Err(crate::walk::Stopped::GaveWay("demosaic"))
    ));
    assert_eq!(asks, ["demosaic"; 3], "no prior after the stop");
    assert!(!kept.holds(Keep::Base));
    let (walked, kept, asks) = walk(&edit, usize::MAX);
    walked.expect("the walk through");
    assert_eq!(asks.iter().filter(|a| **a == "demosaic").count(), 24);
    assert!(kept.holds(Keep::Base));

    edit.noise.learned = greycard_edit::Learned::Best;
    let (walked, kept, asks) = walk(&edit, 8 + 3);
    assert!(matches!(
        walked,
        Err(crate::walk::Stopped::GaveWay("learned denoiser"))
    ));
    assert_eq!(asks, ["learned denoiser"; 11]);
    assert!(!kept.holds(Keep::Pair) && !kept.holds(Keep::Base));
}

/// An export's walk under a set already canceled stops at its first
/// stage, with the export's own word for it, and makes nothing.
#[test]
fn an_export_s_walk_stops_on_its_set_s_cancel() {
    let input = Input::Raw(Arc::new(aberrated_frame(96, 64)));
    let mut ai = Ai::new();
    let deliver: Deliver = Arc::new(|_| {});
    let stop = greycard_core::stop::Stop::new();
    stop.stop();
    let mut models = WorkerModels::new(&mut ai, None, &deliver, 0).with_stop(stop);
    let why = super::export::walk_export(
        input,
        &Edit::default(),
        0,
        &mut models,
        None,
        &mut None,
        &greycard_render::export::Settings::default(),
    )
    .err()
    .expect("stopped");
    assert_eq!(why, super::export::STOPPED);
}

/// What a worker says of a set of `names`, linear DNGs of our own
/// writing in `dir`, written into the subfolder `sub` beside them when
/// given, else into `dir/out`, the cancel pressed as frame `cancel_at`
/// begins: each frame's end, in order.
fn export_set(
    dir: &std::path::Path,
    names: &[&str],
    sub: Option<&str>,
    cancel_at: usize,
) -> Vec<String> {
    let out = match sub {
        Some(sub) => dir.join(sub),
        None => dir.join("out"),
    };
    if sub.is_none() {
        std::fs::create_dir_all(&out).unwrap();
    }
    let frames: Vec<crate::queue::Frame> = names
        .iter()
        .map(|n| {
            let source = dir.join(format!("{n}.dng"));
            crate::testing::linear_dng(&source, 96, 64, "Test", "Cam");
            crate::queue::Frame {
                source,
                edit: Edit::default(),
                version: None,
                turn: 0,
                time_shift: 0,
                said: Default::default(),
                read_position: false,
                seed_blend: false,
                ours: None,
                ours_beside: Vec::new(),
                moved_from: None,
                out: out.join(format!("{n}.jpg")),
            }
        })
        .collect();
    let set = crate::queue::Set::new(
        frames.len(),
        sub.is_none().then(|| out.clone()),
        greycard_render::export::Settings::default(),
        greycard_render::export::OnExists::Increment,
    )
    .with_sub(sub.map(PathBuf::from));
    let set = Arc::new(set);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let worker = Worker::new(move |o| {
        let line = match o {
            Outcome::SetFrameStarted { set, index, .. } => {
                // Pressed as this frame begins: the deliver runs on the
                // worker's thread, before the frame's walk.
                if index == cancel_at {
                    set.cancel();
                }
                return;
            }
            Outcome::SetFrameDone { index, done, .. } => match done {
                crate::queue::Done::Exported { .. } => format!("exported {index}"),
                crate::queue::Done::Canceled => format!("canceled {index}"),
                other => format!("{other:?} {index}"),
            },
            Outcome::SetDone { .. } => "done".into(),
            _ => return,
        };
        tx.lock().unwrap().send(line).unwrap();
    });
    worker.send(Job::ExportSet { set, frames });
    let mut said = Vec::new();
    loop {
        let line = rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .expect("the worker answers");
        if line == "done" {
            break;
        }
        said.push(line);
    }
    worker.stop();
    said
}

/// The editor stopping ends a walk nobody is left to look at, at its
/// first ask: the open's, a develop's, the Original's aside, and a fill
/// round's that makes its base again. With the editor not stopping, the
/// aside and the fill round go through.
#[test]
fn a_walk_gives_way_to_the_editor_stopping() {
    let input = Input::Raw(Arc::new(aberrated_frame(96, 80)));
    let queue = Mutex::new(Queue::default());
    let deliver: Deliver = Arc::new(|_| {});
    let edit = Edit::default();
    let aside = || {
        develop_aside(
            &input,
            &edit,
            0,
            2,
            None,
            &mut Ai::new(),
            (None, None),
            &mut None,
            &deliver,
            &super::engine::Newer(&queue),
        )
    };
    let fill_round = || {
        let mut round = Round::next((0, 0));
        let (outcome, _) = develop_round(
            &input,
            &edit,
            0,
            2,
            &mut None,
            &mut Ai::new(),
            (None, None),
            &mut None,
            &deliver,
            &mut round,
            &super::engine::Newer(&queue),
        );
        (outcome, round.gave_way)
    };
    // A newer develop alone stops neither.
    queue.lock().unwrap().develop = Some(develop(&white(4000.0), 3));
    assert!(matches!(aside(), Some(Outcome::Developed { .. })));
    assert!(matches!(fill_round(), (Outcome::Developed { .. }, false)));
    {
        let mut q = queue.lock().unwrap();
        q.develop = None;
        q.stopping = true;
    }
    assert!(aside().is_none());
    assert!(fill_round().1);
    for open in [false, true] {
        let mut held = None;
        let (outcome, round) = first_round(&input, &edit, 2, &mut held, &queue, (None, open));
        assert!(matches!(outcome, Outcome::Failed { .. }) && round.gave_way);
        assert!(held.unwrap().kept.is_empty(), "nothing made");
    }
}

/// An export's frame in hand goes on through the editor stopping: its
/// picture is one never stopped's to the bit, and nothing else is left
/// beside it.
#[test]
fn a_stop_lets_the_export_in_hand_finish() {
    let dir = crate::testing::scratch_dir("stop-export");
    let source = dir.join("a.dng");
    crate::testing::linear_dng(&source, 96, 64, "Test", "Cam");
    let write = |stops: bool| {
        let folder = dir.join(if stops { "stopped" } else { "through" });
        std::fs::create_dir_all(&folder).unwrap();
        let (tx, said) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (tx, wait) = (Mutex::new(tx), Mutex::new(wait));
        let worker = Worker::new(move |o| {
            let line = match o {
                // Held on the worker's thread, before the frame's walk.
                Outcome::SetFrameStarted { .. } => "started",
                Outcome::SetFrameDone {
                    done: crate::queue::Done::Exported { .. },
                    ..
                } => "exported",
                Outcome::SetFrameDone { .. } => "not exported",
                _ => return,
            };
            let _ = tx.lock().unwrap().send(line);
            if line == "started" {
                let _ = wait.lock().unwrap().recv();
            }
        });
        worker.send(Job::ExportSet {
            set: Arc::new(crate::queue::Set::new(
                1,
                None,
                greycard_render::export::Settings::default(),
                greycard_render::export::OnExists::Overwrite,
            )),
            frames: vec![crate::queue::Frame {
                source: source.clone(),
                edit: Edit::default(),
                version: None,
                turn: 0,
                time_shift: 0,
                said: Default::default(),
                read_position: false,
                seed_blend: false,
                ours: None,
                ours_beside: Vec::new(),
                moved_from: None,
                out: folder.join("a.jpg"),
            }],
        });
        let next = || said.recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(next(), Ok("started"));
        if stops {
            worker.queue.0.lock().unwrap().stopping = true;
        }
        go.send(()).unwrap();
        assert_eq!(next(), Ok("exported"), "stops {stops}");
        assert!(worker.stop_within(std::time::Duration::from_secs(60)));
        assert_eq!(files_in(&folder), ["a.jpg"]);
        // The pixels, not the bytes: the file has the second it was made.
        image::open(folder.join("a.jpg")).unwrap().to_rgb8()
    };
    assert!(write(false) == write(true));
    crate::testing::remove_dir_retry(&dir);
}

/// The files in `dir`, by name.
fn files_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// The set's cancel stops the frame in hand, which is counted as
/// canceled and leaves no file, nor any subfolder made for it; the
/// frames before it are written, those after passed over.
#[test]
fn a_set_s_cancel_stops_the_frame_in_hand_and_writes_nothing_of_it() {
    let dir = crate::testing::scratch_dir("stop-export");
    let said = export_set(&dir, &["a", "b", "c"], None, 1);
    assert_eq!(said, ["exported 0", "canceled 1", "canceled 2"]);
    assert_eq!(files_in(&dir.join("out")), ["a.jpg"]);
    crate::testing::remove_dir_retry(&dir);
    let dir = crate::testing::scratch_dir("stop-export-sub");
    let said = export_set(&dir, &["a", "b"], Some("exports/inner"), 0);
    assert_eq!(said, ["canceled 0", "canceled 1"]);
    assert!(
        !dir.join("exports").exists(),
        "each level of the subfolder made for it is gone"
    );
    crate::testing::remove_dir_retry(&dir);
}

/// The folders a frame made are taken away innermost first, and only as
/// far as each is empty: one another frame wrote into stays, with the
/// folders above it.
#[test]
fn the_folders_a_stopped_frame_made_go_as_far_as_they_are_empty() {
    let dir = crate::testing::scratch_dir("stop-export-dirs");
    let deep = dir.join("a").join("b").join("c");
    let made = super::export::missing_dirs(&deep);
    assert_eq!(made, [deep.clone(), dir.join("a/b"), dir.join("a")]);
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(dir.join("a/b/other.jpg"), b"x").unwrap();
    super::export::remove_made(&made);
    assert!(!deep.exists(), "the innermost, empty, goes");
    assert!(dir.join("a/b/other.jpg").exists(), "one not empty stays");
    assert!(dir.join("a").exists(), "and so does what is above it");
    assert!(super::export::missing_dirs(&dir).is_empty(), "nothing made");
    crate::testing::remove_dir_retry(&dir);
}

/// A first round on the device, from `held` under a worker on `queue`.
fn first_round_on(
    input: &Input,
    edit: &Edit,
    held: &mut Option<FrameKept>,
    queue: &Mutex<Queue>,
    gpu: &mut Option<greycard_gpu::Context>,
) -> develop::Round {
    let deliver: Deliver = Arc::new(|_| {});
    let lent = gpu.is_some();
    let hold = Superseded::new(queue, None, false, input, None, lent);
    let mut round = Round::first().superseded();
    develop_round(
        input,
        edit,
        0,
        2,
        held,
        &mut Ai::new(),
        (None, None),
        gpu,
        &deliver,
        &mut round,
        &hold,
    );
    round
}

/// A develop of `edit` through on the device: the viewport's texture,
/// read back.
fn through_on(
    input: &Input,
    edit: &Edit,
    held: &mut Option<FrameKept>,
    gpu: &mut Option<greycard_gpu::Context>,
) -> WorkingImage {
    let deliver: Deliver = Arc::new(|_| {});
    let (outcome, _) = develop_round(
        input,
        edit,
        0,
        9,
        held,
        &mut Ai::new(),
        (None, None),
        gpu,
        &deliver,
        &mut Round::first(),
        &crate::walk::NoHold,
    );
    let Outcome::Developed {
        image: Developed::Texture(texture),
        ..
    } = outcome
    else {
        panic!("the develop on the device");
    };
    super::tests::read_viewport(gpu.as_ref().expect("a device"), &texture)
}

/// `clarity` on, with the sharpen: the local contrast and the sharpen
/// one run on the device.
fn clear(clarity: f32) -> Edit {
    let mut edit = sharpened(&Edit::default(), 10);
    edit.detail.enabled = true;
    edit.detail.clarity = clarity;
    edit
}

/// On the device: a develop from the kept base gives way before its run
/// of the local contrast and the sharpen when a newer develop of other
/// local contrast is sent at it, the base kept; the newer develop then
/// is a fresh one's on the same device to the bit. The give-way inside
/// the sharpen's submissions is not tested here: whether a frame's
/// sharpen is split at all is the device's pace, a clock's, and a frame
/// small enough for a test is one submission.
#[test]
fn a_superseded_develop_on_the_device_stops_before_its_run() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        super::tests::skipped("the device's give-way");
        return;
    };
    let input = Input::Raw(Arc::new(aberrated_frame(160, 120)));
    let queue = Mutex::new(Queue::default());
    let mut gpu = Some(ctx);
    let mut held = None;
    through_on(&input, &clear(0.3), &mut held, &mut gpu);
    let base = held
        .as_ref()
        .and_then(|h| h.kept.picture(Keep::Base).cloned())
        .expect("a base");
    queue.lock().unwrap().newer_at_by_test = Some(("local contrast", develop(&clear(0.6), 3)));
    let round = first_round_on(&input, &clear(0.45), &mut held, &queue, &mut gpu);
    assert!(round.gave_way);
    assert_eq!(queue.lock().unwrap().gave_way_by_test, ["local contrast"]);
    let h = held.as_ref().unwrap();
    assert!(Arc::ptr_eq(h.kept.picture(Keep::Base).unwrap(), &base));
    let after = through_on(&input, &clear(0.6), &mut held, &mut gpu);
    let mut fresh_gpu = Some(greycard_gpu::Context::own().expect("a second context"));
    let fresh = through_on(&input, &clear(0.6), &mut None, &mut fresh_gpu);
    assert_eq!(after.data, fresh.data);
}

/// On the device: a develop that gives way at the sharpen has kept its
/// picture before it, and not the masks' bands still being made beside
/// the walk. The newer develop, of another sharpen alone, has them all
/// the same, and so has the one after it: from a picture kept in memory,
/// and with the Detail section on from one kept on the device.
#[test]
fn a_develop_stopped_at_the_sharpen_leaves_the_newer_its_masks_bands() {
    use greycard_edit::mask::{Component, Mask, Shape};
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        super::tests::skipped("the bands after a give-way");
        return;
    };
    // Each iteration a submission of its own, so that a stop inside the
    // device's run is asked about whatever the device's pace.
    ctx.set_sharpen_batching(greycard_gpu::Batching::Every(1));
    let masked = |temperature: f64, iterations: u32, clarity: f32| {
        let mut edit = sharpened(&white(temperature), iterations);
        edit.detail.enabled = clarity != 0.0;
        edit.detail.clarity = clarity;
        let mut texture = greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Linear {
                        from: [0.0, 2.0],
                        to: [0.0, 3.0],
                        curvature: 0.0,
                    },
                    ..Component::default()
                }],
                ..Mask::default()
            },
            ..Default::default()
        };
        texture.look.detail.texture = -1.0;
        edit.adjustments.push(texture);
        edit
    };
    let bands = |held: &Option<FrameKept>| {
        let planes = held.as_ref().unwrap().planes.clone();
        planes.map(|p| p.data.clone())
    };
    let input = Input::Raw(Arc::new(aberrated_frame(160, 120)));
    let mut gpu = Some(ctx);
    for clarity in [0.0, 0.3] {
        let masked = |temperature, iterations| masked(temperature, iterations, clarity);
        let queue = Mutex::new(Queue::default());
        let mut held = None;
        through_on(&input, &masked(4000.0, 10), &mut held, &mut gpu);
        // The white moved, and the sharpen before that develop is done.
        let newer = develop(&masked(6500.0, 12), 3);
        queue.lock().unwrap().newer_at_by_test = Some(("sharpen", newer));
        let round = first_round_on(&input, &masked(6500.0, 10), &mut held, &queue, &mut gpu);
        assert!(round.gave_way);
        assert_eq!(queue.lock().unwrap().gave_way_by_test, ["sharpen"]);
        let kept = &held.as_ref().unwrap().kept;
        assert_eq!(kept.on_device(Keep::PreSharpen), clarity != 0.0);
        let mut fresh = None;
        through_on(&input, &masked(6500.0, 12), &mut fresh, &mut gpu);
        let fresh = bands(&fresh).expect("the bands");
        for iterations in [12, 14] {
            through_on(&input, &masked(6500.0, iterations), &mut held, &mut gpu);
            let at = format!("clarity {clarity}, {iterations} iterations");
            let after = bands(&held).unwrap_or_else(|| panic!("no bands at {at}"));
            assert!(after == fresh, "the bands differ at {at}");
        }
    }
}
