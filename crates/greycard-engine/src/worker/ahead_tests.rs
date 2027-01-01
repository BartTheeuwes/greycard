//! The learned denoiser for the neighbors: read from disk for any, run
//! for the next alone and at rest, stopped for whatever is asked.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use super::ahead::{Denoises, Nearness, StageClock, at_rest, is_next};
use super::prefetch::{Ahead, Fetched, prefetch_with, said, watch};
use super::shelf::{Budget, FileKey, Shelf};
use super::*;
use crate::walk::NoLearned;

/// The tiles a test's network runs in.
const TILES: usize = 8;

/// What a test's network did, and what it is to do.
#[derive(Default)]
pub(super) struct Seen {
    /// Every answer is in the disk cache.
    on_disk: AtomicBool,
    /// Runs begun, ended, and tiles run.
    pub(super) begun: AtomicUsize,
    ended: AtomicUsize,
    tiles: AtomicUsize,
    /// Runs in hand now, and the most there were at once.
    now: AtomicUsize,
    most: AtomicUsize,
    /// How long a tile takes.
    tile_ms: AtomicUsize,
    /// Asked while no run was allowed.
    not_run: AtomicUsize,
}

/// A test's network: the plain demosaic, in [`TILES`] tiles.
pub(super) struct Network {
    seen: Arc<Seen>,
    run: bool,
}

impl Network {
    pub(super) fn new(run: bool) -> (Self, Arc<Seen>) {
        let seen = Arc::new(Seen::default());
        let net = Self {
            seen: seen.clone(),
            run,
        };
        (net, seen)
    }
}

fn plain(prepared: &Prepared) -> Vec<f32> {
    greycard_core::develop::demosaic_prepared(prepared, &DevelopSettings::default())
        .expect("a mosaic")
        .0
}

impl Denoises for Network {
    fn there(&mut self, _: &'static greycard_ai::Model) -> Result<(), NoLearned> {
        Ok(())
    }

    fn answer(
        &mut self,
        _: &'static greycard_ai::Model,
        _: &RawFrame,
        prepared: &Prepared,
        stop: &dyn Fn() -> bool,
        near: &Nearness,
    ) -> Result<Vec<f32>, NoLearned> {
        let seen = &self.seen;
        if seen.on_disk.load(Ordering::SeqCst) {
            return Ok(plain(prepared));
        }
        if !self.run {
            seen.not_run.fetch_add(1, Ordering::SeqCst);
            return Err(NoLearned::Failed("not run ahead now".into()));
        }
        seen.begun.fetch_add(1, Ordering::SeqCst);
        let now = seen.now.fetch_add(1, Ordering::SeqCst) + 1;
        seen.most.fetch_max(now, Ordering::SeqCst);
        let mut stopped = false;
        near.begun();
        near.tiles(TILES);
        for _ in 0..TILES {
            near.tile();
            if stop() {
                stopped = true;
                break;
            }
            seen.tiles.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(
                seen.tile_ms.load(Ordering::SeqCst) as u64
            ));
        }
        seen.now.fetch_sub(1, Ordering::SeqCst);
        if stopped {
            return Err(NoLearned::Failed("stopped".into()));
        }
        near.made();
        seen.ended.fetch_add(1, Ordering::SeqCst);
        Ok(plain(prepared))
    }
}

impl DenoisesByTest for Network {
    fn may_run(&mut self, run: bool) {
        self.run = run;
    }
}

pub(super) fn learned_edit() -> Edit {
    let mut edit = Edit::default();
    edit.noise.learned = greycard_edit::Learned::Fast;
    edit
}

/// A scratch folder with Bayer raws of our own named `names`.
pub(super) fn raws(what: &str, names: &[&str]) -> (crate::testing::Scratch, Vec<PathBuf>) {
    let dir = crate::testing::scratch_dir(what);
    let paths = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let path = dir.join(n);
            let bytes = greycard_core::testing::mosaic::bayer_dng(96, 64, i as u16);
            std::fs::write(&path, bytes).unwrap();
            watch(n);
            path
        })
        .collect();
    (dir, paths)
}

pub(super) fn neighbor(path: &std::path::Path, edit: Edit, side: Side, steps: u8) -> Neighbor {
    Neighbor {
        path: path.to_path_buf(),
        edit,
        turn: 0,
        seed_blend: false,
        side,
        steps,
        read_first: None,
    }
}

fn fetch(n: &Neighbor, shelf: &mut Shelf, net: &mut Network, ahead: Ahead) -> Fetched {
    prefetch_with(n, None, &[], shelf, &mut None, None, net, &|_| ahead)
}

fn has_decode(shelf: &Shelf, path: &std::path::Path) -> bool {
    let key = FileKey::of(path).expect("on the disk");
    let ends = super::shelf::Ends::of(path).expect("read");
    shelf.decoded(path, &key.stat, &ends).is_some()
}

/// A neighbor whose denoise is on disk is made as any is: its base on
/// the shelf, the picture a walk of the same edit with the same network
/// makes, with no run.
#[test]
fn a_neighbor_denoised_before_is_prepared() {
    let (dir, p) = raws("ahead-hit", &["ah-hit-B.dng"]);
    let (mut net, seen) = Network::new(false);
    seen.on_disk.store(true, Ordering::SeqCst);
    let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
    for side in [Side::Previous, Side::Next] {
        let n = neighbor(&p[0], learned_edit(), side, 1);
        let got = fetch(&n, &mut shelf, &mut net, Ahead::Nothing);
        match side {
            Side::Previous => assert_eq!(got, Fetched::Landed),
            Side::Next => assert_eq!(got, Fetched::Skipped("its base is on the shelf".into())),
        }
    }
    assert_eq!((shelf.len(), shelf.pairs()), (1, 1));
    assert_eq!(seen.begun.load(Ordering::SeqCst), 0);

    let (input, _) = open(&p[0]).expect("our DNG decodes");
    let key = FileKey::of(&p[0]).unwrap().decoded(&input);
    let taken = shelf
        .take(&key, &learned_edit(), 0, (false, false), None)
        .expect("the open takes it");
    let mut asks = crate::testing::PlainDenoiser;
    let fresh = FrameKept::walked_with(&input.walked(), &learned_edit(), 0, &mut asks);
    assert!(taken.image.data == fresh.image.data);
    assert!(taken.meta.stood_in.is_none());
    crate::testing::remove_dir_retry(&dir);
}

/// With no answer on disk and no run allowed, no base is made and none
/// stands in: the decode is kept, and the prefetch after takes it.
#[test]
fn a_neighbor_not_denoised_keeps_its_decode_alone() {
    let (dir, p) = raws("ahead-miss", &["ah-miss-B.dng"]);
    let (mut net, seen) = Network::new(false);
    let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
    let n = neighbor(&p[0], learned_edit(), Side::Next, 1);
    assert_eq!(
        fetch(&n, &mut shelf, &mut net, Ahead::Nothing),
        Fetched::Undenoised("not run ahead now".into())
    );
    assert_eq!((shelf.len(), seen.begun.load(Ordering::SeqCst)), (0, 0));
    assert_eq!(shelf.bytes(), 96 * 64 * 2, "the mosaic, counted");
    assert!(has_decode(&shelf, &p[0]));

    seen.on_disk.store(true, Ordering::SeqCst);
    assert_eq!(
        fetch(&n, &mut shelf, &mut net, Ahead::Nothing),
        Fetched::Landed
    );
    let line = said("ah-miss-B.dng")
        .into_iter()
        .find(|l| l.starts_with("prefetched"))
        .expect("landed");
    assert!(!line.contains("decode "), "not decoded again: {line}");
    assert!(shelf.said().starts_with("1 base(s), 1 learned pair(s), "));
    crate::testing::remove_dir_retry(&dir);
}

/// A run is stopped before the next tile by a request and by the window
/// at work, with nothing of it kept but the decode. The open of the very
/// frame stops it too where it has more than half a second to go, and has
/// it go on to its base near its end.
#[test]
fn a_run_ahead_stops_between_tiles_for_its_own_open_too_but_near_its_end() {
    let (dir, p) = raws("ahead-stop", &["ah-stop-B.dng"]);
    let n = neighbor(&p[0], learned_edit(), Side::Next, 1);
    for asked in [Ahead::Work, Ahead::Window, Ahead::ItsOpen] {
        let (mut net, seen) = Network::new(true);
        // Three of eight done in 450 ms or more: as long again to go, and
        // more.
        if asked == Ahead::ItsOpen {
            seen.tile_ms.store(150, Ordering::SeqCst);
        }
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        let tiles = seen.clone();
        let ahead = |_: &crate::stages::Facts| {
            if tiles.tiles.load(Ordering::SeqCst) >= 3 {
                asked
            } else {
                Ahead::Nothing
            }
        };
        assert!(matches!(
            prefetch_with(&n, None, &[], &mut shelf, &mut None, None, &mut net, &ahead),
            Fetched::Abandoned("learned denoiser", _)
        ));
        assert_eq!(seen.tiles.load(Ordering::SeqCst), 3, "{asked:?}");
        assert_eq!(seen.ended.load(Ordering::SeqCst), 0);
        assert_eq!(shelf.len(), 0);
        assert!(has_decode(&shelf, &p[0]));
    }
    let (mut net, seen) = Network::new(true);
    let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
    let tiles = seen.clone();
    let ahead = |_: &crate::stages::Facts| {
        if tiles.tiles.load(Ordering::SeqCst) >= 3 {
            Ahead::ItsOpen
        } else {
            Ahead::Nothing
        }
    };
    assert_eq!(
        prefetch_with(&n, None, &[], &mut shelf, &mut None, None, &mut net, &ahead),
        Fetched::Landed,
        "its tiles take no time: near its end"
    );
    assert_eq!(seen.tiles.load(Ordering::SeqCst), TILES);
    crate::testing::remove_dir_retry(&dir);
}

/// The network may run only with the open frame finished and no other
/// model's work under way, a set's, a person's, or a merge.
#[test]
fn the_network_runs_ahead_only_at_rest() {
    let ai = || Some(Ai::for_test(greycard_ai::Store::at("no-store"), Vec::new()));
    let no = [false; 3];
    assert!(at_rest(no, [&None, &None, &None]));
    for i in 0..3 {
        let mut unfinished = no;
        unfinished[i] = true;
        assert!(!at_rest(unfinished, [&None, &None, &None]));
        let mut others = [None, None, None];
        others[i] = ai();
        assert!(!at_rest(no, others.each_ref()));
    }
    let merge = crate::ai::MergeRunning::new();
    assert!(!at_rest(no, [&None, &None, &None]));
    drop(merge);
    assert!(at_rest(no, [&None, &None, &None]));

    let at = |side, steps| neighbor("a.dng".as_ref(), Edit::default(), side, steps);
    let left = Heading::steady(Side::Previous);
    assert!(is_next(&at(Side::Previous, 1), left));
    assert!(!is_next(&at(Side::Next, 1), left), "the one behind");
    assert!(!is_next(&at(Side::Previous, 2), left), "the second ahead");
}

/// The network's run is not one of the stages a slider may meet right
/// after a step: the clock leaves it out.
#[test]
fn the_run_is_apart_from_the_stages_clock() {
    let clock = StageClock::new();
    clock.apart(|| {
        std::thread::sleep(Duration::from_millis(60));
        clock.tick();
    });
    assert!(clock.longest() < Duration::from_millis(60));
    std::thread::sleep(Duration::from_millis(60));
    clock.tick();
    assert!(clock.longest() >= Duration::from_millis(60));
}

/// The worker's own never begins a run it could not stop soon or that
/// would run on the CPU: none before the model has been loaded on this
/// machine, none where its last load settled on the CPU, none with no
/// disk cache; and it leaves the cache as it was.
#[test]
fn the_worker_s_run_ahead_is_refused_on_the_cpu_and_before_a_first_load() {
    let dir = crate::testing::scratch_dir("ahead-refused");
    let cache = greycard_ai::DenoiseCache::at(dir.join("denoise"));
    let model = &greycard_ai::registry::DENOISE_FAST;
    let frame = super::tests::aberrated_frame(32, 32);
    let prepared =
        greycard_core::develop::prepare(&frame, &DevelopSettings::default(), false).unwrap();
    let mut ai = Ai::for_test(
        greycard_ai::Store::at(dir.join("models")),
        vec![greycard_ai::Provider::Cpu],
    );
    let deliver: Deliver = Arc::new(|_| {});
    let mut ask = |cache: Option<&greycard_ai::DenoiseCache>, run: bool| {
        let clock = StageClock::new();
        let mut own = super::ahead::Own {
            models: WorkerModels::new(&mut ai, cache, &deliver, 0),
            run,
            clock: &clock,
        };
        match own.answer(model, &frame, &prepared, &|| false, &Nearness::default()) {
            Err(NoLearned::Failed(why)) => why,
            _ => panic!("refused"),
        }
    };
    assert_eq!(ask(Some(&cache), false), "not run ahead now");
    assert_eq!(
        ask(Some(&cache), true),
        "it has not run on this machine yet"
    );
    assert_eq!(ask(None, true), "no disk cache to keep it in");
    cache.keep_runs(model, greycard_ai::Provider::Cpu);
    assert_eq!(ask(Some(&cache), true), "it runs on the CPU here");
    let kept: Vec<_> = std::fs::read_dir(cache.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(kept, ["runs"], "no answer, whole or partial");
    crate::testing::remove_dir_retry(&dir);
}

/// The tiles of the fixture network below: six of a 96 by 64 mosaic.
const SMALL: greycard_ai::denoise::Tiling = greycard_ai::denoise::Tiling {
    tile: 32,
    margin: 16,
};

/// The loads of a real session on the fixture network, which says it runs
/// on the card: each load counted, `held` bytes of the card taken by it,
/// and `then` done to the denoiser; none without ONNX Runtime.
fn real(
    held: &Arc<std::sync::atomic::AtomicU64>,
    bytes: u64,
    then: impl Fn(&mut greycard_ai::Denoiser) + Send + Sync + 'static,
) -> Option<(crate::ai::DenoiserByTest, Arc<AtomicUsize>)> {
    if let Err(why) = greycard_ai::runtime::status() {
        greycard_ai::runtime::absent_in_test(why);
        return None;
    }
    let loads = Arc::new(AtomicUsize::new(0));
    let (n, held) = (loads.clone(), held.clone());
    let load = move || {
        n.fetch_add(1, Ordering::SeqCst);
        held.store(bytes, Ordering::SeqCst);
        // The last ask before the run reads the machine's card.
        crate::ai::set_free_by_test(Some(vec![Some(u64::MAX)]));
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../greycard-ai/tests/fixtures/replicate.onnx"
        );
        let cpu = [greycard_ai::Provider::Cpu];
        let mut d = greycard_ai::Denoiser::load_tiled(path.as_ref(), &cpu, SMALL)
            .expect("the fixture loads");
        d.say_on(greycard_ai::Provider::WebGpu);
        then(&mut d);
        d
    };
    Some((Arc::new(load), loads))
}

const GIB: u64 = 1 << 30;

/// The worker's models on a card with `free` free, their denoiser
/// [`real`]'s, and a disk cache where it has run before.
struct Real {
    dir: crate::testing::Scratch,
    cache: greycard_ai::DenoiseCache,
    ai: Ai,
    frame: RawFrame,
    prepared: Prepared,
    held: greycard_ai::runtime::Held,
    near: Nearness,
    loads: Arc<AtomicUsize>,
}

const MODEL: &greycard_ai::Model = &greycard_ai::registry::DENOISE_FAST;

impl Real {
    fn new(
        what: &str,
        free: u64,
        takes: u64,
        then: impl Fn(&mut greycard_ai::Denoiser) + Send + Sync + 'static,
    ) -> Option<Self> {
        let taken = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (load, loads) = real(&taken, takes, then)?;
        let dir = crate::testing::scratch_dir(what);
        let cache = greycard_ai::DenoiseCache::at(dir.join("denoise"));
        cache.keep_runs(MODEL, greycard_ai::Provider::WebGpu);
        let mut ai = Ai::for_test(
            greycard_ai::Store::at(dir.join("models")),
            vec![greycard_ai::Provider::WebGpu, greycard_ai::Provider::Cpu],
        );
        ai.free_memory_by_test = Some(free);
        ai.held_by_test = Some(taken);
        ai.denoiser_by_test = Some(load);
        ai.tiling_by_test = Some(SMALL);
        let frame = super::tests::aberrated_frame(96, 64);
        let prepared =
            greycard_core::develop::prepare(&frame, &DevelopSettings::default(), false).unwrap();
        Some(Self {
            dir,
            cache,
            ai,
            frame,
            prepared,
            held: greycard_ai::runtime::Held::new(),
            near: Nearness::default(),
            loads,
        })
    }

    /// A run ahead of the network, `stop` asked as it goes.
    fn run(&mut self, stop: &dyn Fn() -> bool) -> Result<Vec<f32>, NoLearned> {
        let deliver: Deliver = Arc::new(|_| {});
        self.near = Nearness::default();
        WorkerModels::new(&mut self.ai, Some(&self.cache), &deliver, 0).denoise_ahead(
            MODEL,
            &self.frame,
            &self.prepared,
            None,
            stop,
            &self.near,
            &self.held,
        )
    }

    /// The answers in the disk cache, whole or partial.
    fn answers(&self) -> usize {
        std::fs::read_dir(self.cache.dir())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name() != "runs")
            .count()
    }

    fn loads(&self) -> usize {
        self.loads.load(Ordering::SeqCst)
    }

    fn open(&self) -> bool {
        self.ai.denoiser_provider(MODEL).is_some()
    }

    fn end(self) {
        crate::ai::set_free_by_test(None);
        crate::testing::remove_dir_retry(&self.dir);
    }
}

/// The real session asks before its load and before each tile, and stops
/// at the first yes, whether from the worker's queue, a merge begun
/// meanwhile, or a model of the user's about to be opened, with nothing
/// in the cache; not stopped, its answer is there.
#[test]
fn the_real_network_stops_between_tiles_for_each_who_asks() {
    let Some(mut r) = Real::new("ahead-real-stop", 64 * GIB, 0, |_| {}) else {
        return;
    };
    assert!(r.run(&|| true).is_err());
    assert_eq!((r.loads(), r.answers()), (0, 0), "before its load");
    // Asked once before the load, then before each tile.
    for who in ["queue", "merge"] {
        let asks = Cell::new(0);
        let merge = RefCell::new(None);
        let out = r.run(&|| {
            asks.set(asks.get() + 1);
            if asks.get() == 4 && who == "merge" {
                *merge.borrow_mut() = Some(crate::ai::MergeRunning::new());
            }
            asks.get() == 4 && who == "queue"
        });
        assert!(out.is_err(), "{who}");
        assert_eq!((asks.get(), r.answers()), (4, 0), "{who}");
        assert!(r.near.running(), "stopped, and said so after");
    }
    let asks = Cell::new(0);
    r.run(&|| {
        asks.set(asks.get() + 1);
        false
    })
    .expect("runs");
    assert_eq!((asks.get(), r.answers()), (7, 1), "six tiles");
    assert!(!r.near.running());
    greycard_ai::remove::while_unet_opens_by_test(|| {
        assert!(super::base::ahead_stops(&|| false, &r.held));
    });
    assert!(!super::base::ahead_stops(&|| false, &r.held));
    r.end();
}

/// Someone opening a model of the user's has the real run stop, and
/// waits until the card is given back.
#[test]
fn the_real_network_stops_for_a_model_about_to_be_opened() {
    let Some(mut r) = Real::new("ahead-real-unwanted", 64 * GIB, 0, |_| {}) else {
        return;
    };
    let held: &'static greycard_ai::runtime::Held =
        Box::leak(Box::new(greycard_ai::runtime::Held::new()));
    let deliver: Deliver = Arc::new(|_| {});
    let asks = Cell::new(0);
    let opener = Cell::new(None);
    let out = WorkerModels::new(&mut r.ai, Some(&r.cache), &deliver, 0).denoise_ahead(
        MODEL,
        &r.frame,
        &r.prepared,
        None,
        &|| {
            asks.set(asks.get() + 1);
            if asks.get() == 4 {
                opener.set(Some(std::thread::spawn(|| {
                    held.ahead_gives_way(Duration::from_secs(60))
                })));
                until("asked", || held.ahead_unwanted());
            }
            false
        },
        &Nearness::default(),
        held,
    );
    assert!(out.is_err());
    assert_eq!(asks.get(), 4);
    assert!(opener.take().unwrap().join().unwrap());
    assert_eq!(r.answers(), 0);
    r.end();
}

/// The card is asked again once the model is loaded: with the load's own
/// memory taken there is no room, and no tile is run.
#[test]
fn the_card_is_asked_again_after_the_load() {
    let Some(mut r) = Real::new("ahead-real-room", 64 * GIB, 64 * GIB, |_| {}) else {
        return;
    };
    let asks = Cell::new(0);
    let out = r.run(&|| {
        asks.set(asks.get() + 1);
        false
    });
    assert!(matches!(out, Err(NoLearned::Short(_))));
    assert_eq!((r.loads(), asks.get(), r.answers()), (1, 1, 0));
    assert!(!r.open(), "and it is let go");
    r.end();
}

/// After a run ahead, whole or stopped, the denoiser it loaded is let go
/// where the window's work would be short beside it, and only then; one
/// the open frame loaded stays. Another model's session and the UNet
/// stay through all of it, whatever the card has free, and with the UNet
/// there no run is begun.
#[test]
fn a_run_ahead_gives_back_its_own_and_nothing_else() {
    for stopped in [false, true] {
        for (free, kept) in [(4 * GIB, false), (64 * GIB, true)] {
            let Some(mut r) = Real::new("ahead-real-back", free, 0, |_| {}) else {
                return;
            };
            let asks = Cell::new(0);
            let out = r.run(&|| {
                asks.set(asks.get() + 1);
                stopped && asks.get() == 3
            });
            assert_eq!((out.is_err(), r.loads()), (stopped, 1));
            assert_eq!(r.open(), kept, "{free} free, stopped {stopped}");
            r.end();
        }
    }
    let mut r = Real::new("ahead-real-open-s", 4 * GIB, 0, |_| {}).unwrap();
    r.ai.denoiser(MODEL).expect("the open frame's");
    r.run(&|| false).expect("runs");
    assert!(r.open(), "the open frame's own stays");
    assert_eq!(r.loads(), 1);
    r.end();

    // Another model's session, with the room beside it and without.
    for (free, runs) in [(4 * GIB, false), (8 * GIB, true)] {
        let mut r = Real::new("ahead-real-other", free, 4 * GIB, |_| {}).unwrap();
        r.ai.freed_by_test = GIB;
        let _ = r.run(&|| false);
        assert_eq!(r.loads(), usize::from(runs));
        assert_eq!(r.ai.freed_by_test, GIB);
        r.end();
    }
    for free in [2 * GIB, 64 * GIB] {
        let mut r = Real::new("ahead-real-unet", free, 0, |_| {}).unwrap();
        r.ai.unet_by_test = Some((512, 5 * GIB));
        assert!(matches!(r.run(&|| false), Err(NoLearned::Short(_))));
        assert_eq!(r.loads(), 0);
        assert!(r.ai.unet_by_test.is_some());
        r.end();
    }
}

/// A card lost in a run ahead, of a denoiser held as the card's: no model
/// is put off it, on record or in this process; the sessions on it are
/// let go; and none is run ahead again.
#[test]
fn a_card_lost_in_a_run_ahead_ends_the_runs_ahead_alone() {
    let store = crate::testing::scratch_dir("ahead-real-lost-store");
    let at = store.to_path_buf();
    let lost = move |d: &mut greycard_ai::Denoiser| {
        d.hold_on_card(greycard_ai::runtime::OnCard::new(
            &at, MODEL.id, "hash", "a card", "a build",
        ));
        d.fail_after(2, "the run failed: VK_ERROR_DEVICE_LOST");
    };
    let Some(mut r) = Real::new("ahead-real-lost", 64 * GIB, 0, lost) else {
        return;
    };
    assert!(matches!(r.run(&|| false), Err(NoLearned::Failed(_))));
    assert_eq!((r.loads(), r.answers()), (1, 0));
    assert!(r.held.ahead_off() && !r.open());
    assert!(!greycard_ai::runtime::off_card_path(&store).exists());
    let again = r.run(&|| panic!("not begun"));
    assert!(matches!(again, Err(NoLearned::Failed(_))));
    assert_eq!(r.loads(), 1);
    r.end();
    crate::testing::remove_dir_retry(&store);
}

/// A worker, the generations its develops land under, and an open of
/// `path` sent to it.
struct Walk {
    worker: super::Worker,
    landed: std::sync::mpsc::Receiver<u64>,
}

impl Walk {
    fn new() -> Self {
        let (tx, landed) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = super::Worker::new(move |o| {
            if let Outcome::Developed { generation, .. } | Outcome::Failed { generation, .. } = o {
                let _ = tx.lock().unwrap().send(generation);
            }
        });
        Self { worker, landed }
    }

    fn open(&self, path: &std::path::Path, edit: Edit, generation: u64) {
        self.worker
            .send(super::tests::open_under(path, edit, generation));
    }

    fn lands(&self, generation: u64) {
        let got = self
            .landed
            .recv_timeout(Duration::from_secs(60))
            .expect("lands");
        assert_eq!(got, generation);
    }
}

/// The worker's own models on the real session: the next frame's answer
/// is in the disk cache with no open of it asked for, and with a UNet
/// held none is made and the UNet stays.
#[test]
fn the_worker_runs_its_own_network_ahead_but_not_beside_a_unet() {
    for unet in [false, true] {
        let names = match unet {
            false => ["ah-own-A.dng", "ah-own-B.dng"],
            true => ["ah-unet-A.dng", "ah-unet-B.dng"],
        };
        let taken = Arc::default();
        let Some((load, loads)) = real(&taken, 0, |_| {}) else {
            return;
        };
        let (dir, p) = raws("ahead-own", &names);
        let cache = greycard_ai::DenoiseCache::at(dir.join("denoise"));
        cache.keep_runs(MODEL, greycard_ai::Provider::WebGpu);
        let walk = Walk::new();
        walk.worker
            .models_by_test(greycard_ai::Store::at(dir.join("models")));
        walk.worker.free_by_test(4 * GIB, 0, 0);
        walk.worker.denoiser_by_test(load, SMALL, cache);
        if unet {
            walk.worker.unet_by_test(512, 5 * GIB);
        }
        walk.open(&p[0], Edit::default(), 1);
        walk.worker.neighbors(
            1,
            Heading::steady(Side::Next),
            vec![neighbor(&p[1], learned_edit(), Side::Next, 1)],
        );
        walk.lands(1);
        let (made, line) = match unet {
            false => (1, format!("prefetched {}, the next frame", names[1])),
            true => (
                0,
                "is not denoised ahead: the remove's model is open".into(),
            ),
        };
        until("the next frame looked at", || {
            said(names[1]).iter().any(|l| l.contains(&line))
        });
        assert_eq!(loads.load(Ordering::SeqCst), made);
        assert_eq!(walk.worker.gave_back_by_test(), 0, "nothing else let go");
        assert!(walk.worker.stop());
        crate::testing::remove_dir_retry(&dir);
    }
}

/// The worker holding another of its models, a person's, a set's, or the
/// masks' of frames not open, runs no network ahead until it lets go.
#[test]
fn the_worker_runs_none_ahead_beside_its_other_models() {
    let (dir, p) = raws("ahead-others", &["ah-oth-A.dng", "ah-oth-B.dng"]);
    for i in 0..3 {
        let walk = Walk::new();
        let (net, seen) = Network::new(false);
        walk.worker.denoises_by_test(Box::new(net));
        let mut held = [false; 3];
        held[i] = true;
        walk.open(&p[0], Edit::default(), 1);
        walk.lands(1);
        walk.worker.others_by_test(held);
        walk.worker.neighbors(
            1,
            Heading::steady(Side::Next),
            vec![neighbor(&p[1], learned_edit(), Side::Next, 1)],
        );
        until("looked at", || seen.not_run.load(Ordering::SeqCst) == 1);
        std::thread::sleep(super::prefetch::QUIET * 5);
        assert_eq!(seen.begun.load(Ordering::SeqCst), 0, "{i}");
        assert_eq!(seen.not_run.load(Ordering::SeqCst), 1, "not walked again");
        walk.worker.others_by_test([false; 3]);
        until("run once let go", || seen.ended.load(Ordering::SeqCst) == 1);
        assert!(walk.worker.stop());
    }
    crate::testing::remove_dir_retry(&dir);
}

/// The worker stopped with a run in hand ends within a tile, its thread
/// joined; and a step onto the frame being made stops the run, its decode
/// taken by the open.
#[test]
fn a_run_in_hand_ends_for_a_step_onto_its_frame_and_for_a_stop() {
    let names = ["ah-step-A.dng", "ah-step-B.dng"];
    let (dir, p) = raws("ahead-step", &names);
    for stop in [false, true] {
        let walk = Walk::new();
        let (net, seen) = Network::new(false);
        // Eight tiles in four seconds.
        seen.tile_ms.store(500, Ordering::SeqCst);
        walk.worker.denoises_by_test(Box::new(net));
        walk.open(&p[0], Edit::default(), 1);
        walk.worker.neighbors(
            1,
            Heading::steady(Side::Next),
            vec![neighbor(&p[1], learned_edit(), Side::Next, 1)],
        );
        walk.lands(1);
        until("two tiles", || seen.tiles.load(Ordering::SeqCst) == 2);
        if !stop {
            walk.open(&p[1], learned_edit(), 2);
            walk.lands(2);
        }
        assert!(walk.worker.stop());
        assert_eq!(seen.ended.load(Ordering::SeqCst), 0);
        assert!(seen.tiles.load(Ordering::SeqCst) <= 3);
        if !stop {
            let line = format!("the decode of {} from the shelf", names[1]);
            assert!(said(names[1]).contains(&line));
        }
    }
    crate::testing::remove_dir_retry(&dir);
}

/// Wait, to a minute, until `seen`.
pub(super) fn until(what: &str, seen: impl Fn() -> bool) {
    let asked = Instant::now();
    while !seen() {
        assert!(asked.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The worker on its thread, none of the neighbors denoised before: the
/// network runs for the next frame alone, once the others' decodes are
/// kept; a
/// develop asked for stops it within a tile, and it is begun again once
/// the window is quiet; a newer open's run is the only one then; and no
/// two are ever in hand.
#[test]
fn the_worker_runs_the_network_for_the_next_frame_at_rest() {
    let names = ["ah-w-A.dng", "ah-w-B.dng", "ah-w-C.dng", "ah-w-D.dng"];
    let (dir, p) = raws("ahead-worker", &names);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let worker = super::Worker::new(move |o| {
        if let Outcome::Developed { generation, .. } | Outcome::Failed { generation, .. } = o {
            tx.lock().unwrap().send(generation).unwrap();
        }
    });
    let landed = |generation: u64| {
        let got = rx.recv_timeout(Duration::from_secs(60)).expect("lands");
        assert_eq!(got, generation);
    };
    let (net, seen) = Network::new(false);
    // Long enough that the develop below meets the run in hand.
    seen.tile_ms.store(200, Ordering::SeqCst);
    worker.denoises_by_test(Box::new(net));
    let open = |path: &PathBuf, generation: u64| {
        worker.send(Job::Open {
            path: path.clone(),
            version: None,
            edit: Edit::default(),
            generation,
            seed_blend: false,
            turn: 0,
            stance_known: false,
            learned: Vec::new(),
        });
    };
    let count = |n: &AtomicUsize| n.load(Ordering::SeqCst);
    open(&p[0], 1);
    worker.neighbors(
        1,
        Heading::steady(Side::Next),
        vec![
            neighbor(&p[1], learned_edit(), Side::Next, 1),
            neighbor(&p[2], learned_edit(), Side::Previous, 1),
            neighbor(&p[3], learned_edit(), Side::Next, 2),
        ],
    );
    landed(1);
    until("the next frame's run begun", || count(&seen.begun) == 1);
    for name in ["ah-w-C.dng", "ah-w-D.dng"] {
        assert!(
            said(name).iter().any(|l| l.ends_with("its decode is kept")),
            "before the run: {name}"
        );
    }
    let mut moved = Edit::default();
    moved.light.exposure = 0.5;
    worker.send(Job::Develop {
        edit: moved,
        generation: 2,
        turn: 0,
        of: None,
    });
    landed(2);
    assert_eq!(count(&seen.ended), 0, "stopped");
    assert!(count(&seen.tiles) < TILES);
    seen.tile_ms.store(1, Ordering::SeqCst);
    until("B made once quiet", || {
        said("ah-w-B.dng")
            .iter()
            .any(|l| l.starts_with("prefetched ah-w-B.dng, the next frame"))
    });
    for name in ["ah-w-C.dng", "ah-w-D.dng"] {
        until("the others' decodes kept", || {
            said(name)
                .iter()
                .any(|l| l.ends_with("not run ahead now; its decode is kept"))
        });
        assert!(!said(name).iter().any(|l| l.starts_with("prefetched")));
    }
    assert_eq!((count(&seen.begun), count(&seen.ended)), (2, 1));
    assert_eq!(count(&seen.most), 1, "never two at once");
    worker.stop();
    crate::testing::remove_dir_retry(&dir);
}

/// How long a step onto the frame being denoised waits for its info and
/// as-shot white, and for its picture, by how far into the run it comes;
/// a develop of the open frame meeting a run; and the worker stopped with
/// one in hand. On the machine's own card and models, over the first two
/// raws of `GREYCARD_WALK_DIR` under the `GREYCARD_WALK_LEARNED` tier
/// (`fast` or `best`), whose disk cache under `XDG_CACHE_HOME` it empties
/// of answers before each: point both at copies.
#[test]
#[ignore = "a measurement over real raws"]
fn step_onto_a_run_timing() {
    let Some(dir) = std::env::var_os("GREYCARD_WALK_DIR") else {
        eprintln!("GREYCARD_WALK_DIR is not set");
        return;
    };
    let mut edit = Edit::default();
    edit.noise.learned = match std::env::var("GREYCARD_WALK_LEARNED").as_deref() {
        Ok("fast") => greycard_edit::Learned::Fast,
        _ => greycard_edit::Learned::Best,
    };
    let mut p: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("the walk's folder")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .collect();
    p.sort();
    let name = super::engine::file_label(&p[1]);
    watch(&name);
    let cache = greycard_ai::DenoiseCache::user().expect("a cache");
    let forget = || {
        for e in std::fs::read_dir(cache.dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            if e.path().extension().is_some_and(|x| x == "dng") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    };
    let begun = || {
        let line = format!("prefetching the next frame, {name}");
        said(&name).iter().filter(|l| **l == line).count()
    };
    for (what, into) in [
        ("step", 300),
        ("step", 1500),
        ("step", 3000),
        ("step", 4000),
        ("step", 4500),
        ("develop", 1500),
        ("stop", 1500),
    ] {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = super::Worker::new(move |o| {
            let said = match o {
                Outcome::Opened { generation, .. } => ("opened", generation),
                Outcome::Developed { generation, .. } => ("developed", generation),
                Outcome::Failed { generation, .. } => ("failed", generation),
                _ => return,
            };
            let _ = tx.lock().unwrap().send((said, Instant::now()));
        });
        let device = super::tests::device_to_lend("the step's timing");
        if let Some((d, q)) = &device {
            worker.set_gpu(d, q);
        }
        let lands = |generation: u64, sent: Instant| {
            let mut line = String::new();
            loop {
                let ((what, g), at) = rx.recv_timeout(Duration::from_secs(120)).expect("lands");
                if g == generation {
                    line += &format!(" {what} {:.2} s", (at - sent).as_secs_f64());
                    if what != "opened" {
                        return line;
                    }
                }
            }
        };
        // Once with the model loaded, so its first run is behind it.
        worker.send(super::tests::open_under(&p[0], edit.clone(), 1));
        lands(1, Instant::now());
        forget();
        let before = begun();
        worker.neighbors(
            1,
            Heading::steady(Side::Next),
            vec![neighbor(&p[1], edit.clone(), Side::Next, 1)],
        );
        until("begun", || begun() > before);
        std::thread::sleep(Duration::from_millis(into));
        let sent = Instant::now();
        let line = match what {
            "step" => {
                worker.send(super::tests::open_under(&p[1], edit.clone(), 2));
                lands(2, sent)
            }
            "develop" => {
                let mut moved = edit.clone();
                moved.light.exposure = 0.5;
                worker.send(Job::Develop {
                    edit: moved,
                    generation: 2,
                    turn: 0,
                    of: None,
                });
                lands(2, sent)
            }
            _ => String::new(),
        };
        let stopping = Instant::now();
        let stopped = worker.stop();
        eprintln!(
            "{what} {into} ms after the prefetch began:{line}; stopped {stopped} in {:.2} s",
            stopping.elapsed().as_secs_f64()
        );
    }
    for line in said(&name) {
        eprintln!("  {line}");
    }
    // As every program of ours ends once a model was opened: the C
    // library's exit tears Dawn down after the driver, and dies in it.
    if std::env::var_os("GREYCARD_WALK_EXITS").is_none() {
        greycard_ai::runtime::end(0);
    }
}

/// The worker stopped, as a close or a quit stops it, while it denoises
/// the open frame's develop, an open's and the Original's aside: it ends
/// within a tile, where the whole run would outlast the stop's wait.
/// Nothing of the develop is delivered or kept on the disk, and the save
/// of another frame queued behind it is made before the worker ends.
#[test]
fn a_stop_ends_the_open_frame_s_denoise_within_a_tile() {
    const TILE: Duration = Duration::from_millis(1500);
    for aside in [false, true] {
        let (tile, tiles) = std::sync::mpsc::channel();
        let tile = Mutex::new(tile);
        // The load is on the worker's thread, as the tiles are.
        let slow = move |_: &mut greycard_ai::Denoiser| {
            let tile = tile.lock().unwrap().clone();
            super::base::TILES_BY_TEST.with(|t| {
                *t.borrow_mut() = Some(Box::new(move || {
                    let _ = tile.send(());
                    std::thread::sleep(TILE);
                }));
            });
        };
        let Some((load, _)) = real(&Arc::default(), 0, slow) else {
            return;
        };
        let (dir, p) = raws("stop-denoise", &["st-den-A.dng", "st-den-B.dng"]);
        let cache = greycard_ai::DenoiseCache::at(dir.join("denoise"));
        let answers = cache.dir().to_path_buf();
        let (tx, said) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = super::Worker::new(move |o| {
            let line = match o {
                Outcome::Developed { generation, .. } => format!("developed {generation}"),
                Outcome::Failed { generation, .. } => format!("failed {generation}"),
                Outcome::EditedKept { frame } => format!("saved {}", frame.said()),
                _ => return,
            };
            let _ = tx.lock().unwrap().send(line);
        });
        worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
        worker.free_by_test(4 * GIB, 0, 0);
        worker.denoiser_by_test(load, SMALL, cache);
        if aside {
            worker.send(super::tests::open_under(&p[0], Edit::default(), 1));
            let line = said.recv_timeout(Duration::from_secs(60)).unwrap();
            assert_eq!(line, "developed 1");
            worker.send(Job::DevelopAside {
                edit: learned_edit(),
                generation: 2,
                turn: 0,
                of: None,
            });
        } else {
            worker.send(super::tests::open_under(&p[0], learned_edit(), 1));
        }
        tiles
            .recv_timeout(Duration::from_secs(60))
            .expect("the denoise begins");
        let other = Frame {
            path: p[1].clone(),
            version: None,
            name: None,
        };
        let name = other.said();
        let mut edit = Edit::default();
        edit.light.exposure = 1.0;
        worker.send(Job::Keep {
            frame: other,
            edit,
            turn: 0,
            iso: None,
            start: None,
        });
        assert!(
            worker.stop(),
            "aside {aside}: the stop waited its whole limit"
        );
        assert!(worker.finished());
        assert!(tiles.try_iter().count() <= 1, "aside {aside}");
        let said: Vec<String> = said.try_iter().collect();
        assert_eq!(said, [format!("saved {name}")], "aside {aside}");
        let kept = std::fs::read_dir(&answers).map_or(0, |d| {
            d.flatten().filter(|e| e.file_name() != "runs").count()
        });
        assert_eq!(kept, 0, "aside {aside}: an answer on the disk");
        crate::testing::remove_dir_retry(&dir);
    }
}

/// A worker with a cache of the edits' pictures at `thumbs` and the real
/// session, `tile` long a tile, each tile said; its answers kept beside.
#[allow(clippy::type_complexity)]
fn with_pictures(
    dir: &std::path::Path,
    thumbs: &str,
    tile: Duration,
) -> Option<(
    super::Worker,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Receiver<Outcome>,
)> {
    let (tx, tiles) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let slow = move |_: &mut greycard_ai::Denoiser| {
        let tx = tx.lock().unwrap().clone();
        super::base::TILES_BY_TEST.with(|t| {
            *t.borrow_mut() = Some(Box::new(move || {
                let _ = tx.send(());
                std::thread::sleep(tile);
            }));
        });
    };
    let (load, _) = real(&Arc::default(), 0, slow)?;
    let (tx, said) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let worker = super::Worker::new(move |o| {
        let _ = tx.lock().unwrap().send(o);
    });
    worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
    worker.free_by_test(4 * GIB, 0, 0);
    let answers = greycard_ai::DenoiseCache::at(dir.join(format!("{thumbs}-denoise")));
    worker.denoiser_by_test(load, SMALL, answers);
    worker.set_thumb_cache(Some(
        greycard_library::thumbs::Thumbs::at(
            dir.join(thumbs),
            greycard_library::thumbs::DEFAULT_CAP,
        )
        .with_previews(
            crate::edited_pictures::BIG,
            greycard_library::thumbs::DEFAULT_PREVIEW_CAP,
        ),
    ));
    Some((worker, tiles, said))
}

/// A develop of the saved edit cut by a stop leaves none of its pictures
/// in the cache, nor the picture before it under its key, whether the
/// save came before the develop or as it ran; the next session makes
/// them, a session's never cut to the byte.
#[test]
fn a_develop_a_stop_cuts_keeps_no_picture_and_the_next_session_does() {
    let (dir, p) = raws("stop-pictures", &["st-pic-A.dng"]);
    let edit = learned_edit();
    let save = || Job::Keep {
        frame: Frame::file(p[0].clone()),
        edit: edit.clone(),
        turn: 0,
        iso: None,
        start: None,
    };
    let kept = |worker: &super::Worker| {
        let edited = worker.edited();
        let hash = greycard_library::hash_file(&p[0]).unwrap();
        let shows = crate::edited_pictures::Shows::Edit(edited.key_of(&p[0], &edit));
        crate::made::MADE
            .iter()
            .chain([crate::edited_pictures::BIG].iter())
            .map(|&size| edited.lookup(&hash, size, shows).map(|k| k.rgb))
            .collect::<Vec<_>>()
    };
    // A save goes ahead of an open waiting, and is of no frame open then.
    let lands = |said: &std::sync::mpsc::Receiver<Outcome>| {
        while !matches!(
            said.recv_timeout(Duration::from_secs(60)).unwrap(),
            Outcome::Developed { generation: 1, .. }
        ) {}
    };
    let whole = |thumbs: &str| {
        let (worker, _tiles, said) = with_pictures(&dir, thumbs, Duration::ZERO)?;
        assert!(kept(&worker).iter().all(Option::is_none), "{thumbs}");
        worker.send(super::tests::open_under(&p[0], edit.clone(), 1));
        lands(&said);
        worker.send(save());
        until("the pictures kept", || {
            kept(&worker).iter().all(Option::is_some)
        });
        assert!(worker.stop_all(Duration::from_secs(60)));
        Some(kept(&worker))
    };
    let Some(never_cut) = whole("whole") else {
        return;
    };
    for before in [true, false] {
        let thumbs = format!("cut-{before}");
        let (worker, tiles, said) =
            with_pictures(&dir, &thumbs, Duration::from_millis(1500)).unwrap();
        worker.send(super::tests::open_under(&p[0], Edit::default(), 1));
        lands(&said);
        if before {
            worker.send(save());
        }
        worker.send(Job::Develop {
            edit: edit.clone(),
            generation: 2,
            turn: 0,
            of: None,
        });
        tiles
            .recv_timeout(Duration::from_secs(60))
            .expect("the denoise begins");
        if !before {
            worker.send(save());
        }
        assert!(worker.stop(), "save before {before}: waited its limit");
        assert!(worker.stop_all(Duration::from_secs(60)));
        assert!(
            kept(&worker).iter().all(Option::is_none),
            "save before {before}: a picture of a develop cut"
        );
        assert!(
            !said
                .try_iter()
                .any(|o| matches!(o, Outcome::Developed { .. } | Outcome::Failed { .. })),
            "save before {before}: the cut develop said"
        );
        drop(worker);
        assert!(whole(&thumbs).unwrap() == never_cut, "save before {before}");
    }
    crate::testing::remove_dir_retry(&dir);
}

/// What a worker said of a develop, an export, or a frame's corners.
enum Told {
    Developed {
        generation: u64,
        learned: LearnedReport,
        /// Fills still to come.
        pending: bool,
    },
    Exported,
    Edges,
}

/// A worker over two frames of its own with the real session, the first
/// open under the learned denoiser and then switched off.
struct Switched {
    dir: crate::testing::Scratch,
    p: Vec<PathBuf>,
    worker: super::Worker,
    told: std::sync::mpsc::Receiver<Told>,
    /// What the shelf gave to be freed off the worker.
    given: Arc<Mutex<Vec<super::shelf::Gone>>>,
    off: Edit,
    on: Edit,
}

impl Switched {
    /// On a machine of `ram`, under the edit `change` makes; `lost`, with
    /// a device lent for the first develop and lost before the switch.
    /// None where there is no runtime, or no device to lose.
    fn new(what: &str, ram: u64, lost: bool, change: impl Fn(&mut Edit)) -> Option<Self> {
        let (load, _) = real(&Arc::default(), 0, |_| {})?;
        let (a, b) = (format!("{what}-A.dng"), format!("{what}-B.dng"));
        let (dir, p) = raws(what, &[&a, &b]);
        let cache = greycard_ai::DenoiseCache::at(dir.join("denoise"));
        cache.keep_runs(MODEL, greycard_ai::Provider::WebGpu);
        let (tx, told) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = super::Worker::new(move |o| {
            let said = match o {
                Outcome::Developed {
                    generation,
                    learned,
                    fills,
                    ..
                } => Told::Developed {
                    generation,
                    learned,
                    pending: !fills.pending.is_empty(),
                },
                Outcome::Failed { message, .. } => panic!("{message}"),
                Outcome::SetFrameDone { .. } => Told::Exported,
                Outcome::Edges { .. } => Told::Edges,
                _ => return,
            };
            let _ = tx.lock().unwrap().send(said);
        });
        worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
        worker.free_by_test(4 * GIB, 0, 0);
        worker.fill_by_test(0.9);
        worker.denoiser_by_test(load, SMALL, cache);
        worker.shelf_on_by_test(Budget::of(ram), super::shelf::Machine::of(ram));
        let given = worker.let_go_by_test();
        if lost {
            let Some((device, queue)) = super::tests::device_to_lend("a switch") else {
                super::tests::skipped("a device lost before a switch");
                return None;
            };
            worker.set_gpu(&device, &queue);
        }
        let mut on = learned_edit();
        change(&mut on);
        let mut off = on.clone();
        off.noise.enabled = false;
        let s = Self {
            dir,
            p,
            worker,
            told,
            given,
            off,
            on,
        };
        s.worker
            .send(super::tests::open_under(&s.p[0], s.on.clone(), 1));
        s.lands(1);
        if lost {
            // Told to a worker already waiting, past its own look for a
            // loss: the develop is what has it look again.
            until("the worker at rest", || s.worker.doing().0.is_none());
            (s.worker.gpu_lost_teller())(false);
        }
        assert!(matches!(s.develop(&s.off, 2), LearnedReport::Off), "{what}");
        Some(s)
    }

    fn next(&self) -> Told {
        self.told
            .recv_timeout(Duration::from_secs(60))
            .expect("the worker says")
    }

    /// The develop `generation` landed, every fill of it made.
    fn lands(&self, generation: u64) -> LearnedReport {
        loop {
            if let Told::Developed {
                generation: g,
                learned,
                pending: false,
            } = self.next()
                && g == generation
            {
                return learned;
            }
        }
    }

    fn develop(&self, edit: &Edit, generation: u64) -> LearnedReport {
        self.worker.send(Job::Develop {
            edit: edit.clone(),
            generation,
            turn: 0,
            of: None,
        });
        self.lands(generation)
    }

    /// The learned pairs given to be freed off the worker so far.
    fn pairs(&self) -> usize {
        let given = self.given.lock().unwrap();
        given
            .iter()
            .filter(|g| matches!(g, super::shelf::Gone::Pair(_)))
            .count()
    }

    /// The switch back on: whether it had the pair, and how many pairs
    /// had been given to be freed off the worker by then.
    fn back_on(self) -> (bool, usize) {
        let pairs = self.pairs();
        let kept = match self.develop(&self.on, 90) {
            LearnedReport::Kept => true,
            LearnedReport::Cached { .. } => false,
            other => panic!("{other:?}"),
        };
        assert!(self.worker.stop());
        crate::testing::remove_dir_retry(&self.dir);
        (kept, pairs)
    }
}

/// With room and nothing asked between, the pair waits for the switch
/// back on.
#[test]
fn the_worker_keeps_a_resting_pair_for_the_switch_back_on() {
    let Some(s) = Switched::new("rest-none", 64 * GIB, false, |_| {}) else {
        return;
    };
    // Past the worker's look at the room once idle.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.back_on(), (true, 0));
}

/// On a machine with no room for it, the pair goes once the worker is
/// idle, freed off it.
#[test]
fn the_worker_lets_a_resting_pair_go_at_idle_without_the_room() {
    let Some(s) = Switched::new("rest-idle", GIB, false, |_| {}) else {
        return;
    };
    until("the pair let go", || s.pairs() == 1);
    assert_eq!(s.back_on(), (false, 1));
}

/// An export lets the open frame's go before its own work.
#[test]
fn the_worker_lets_a_resting_pair_go_for_an_export() {
    let Some(s) = Switched::new("rest-export", 64 * GIB, false, |_| {}) else {
        return;
    };
    s.worker.send(Job::ExportSet {
        set: Arc::new(crate::queue::Set::new(
            1,
            None,
            greycard_render::export::Settings::default(),
            greycard_render::export::OnExists::Overwrite,
        )),
        frames: vec![crate::queue::Frame {
            source: s.p[0].clone(),
            edit: s.off.clone(),
            version: None,
            turn: 0,
            time_shift: 0,
            said: Default::default(),
            read_position: false,
            seed_blend: false,
            ours: None,
            ours_beside: Vec::new(),
            out: s.p[0].with_extension("jpg"),
            moved_from: None,
        }],
    });
    assert!(matches!(s.next(), Told::Exported));
    assert_eq!(s.back_on(), (false, 1));
}

/// The corners filled past the frame's edge: the pair goes first, and is
/// freed in place, before the memory free is read. Never given to be
/// freed a little later.
#[test]
fn the_worker_frees_a_resting_pair_in_place_for_the_corners() {
    let corners = |e: &mut Edit| {
        e.geometry.angle = 6.0;
        e.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.0, 0.0, 1.0, 1.0]));
        e.geometry.past_edge = true;
        e.geometry.fill_edge = true;
    };
    let Some(s) = Switched::new("rest-edges", 64 * GIB, false, corners) else {
        return;
    };
    let reach = greycard_render::edges::Reach::of(&s.off.geometry, 96, 64, None)
        .expect("a reach")
        .expect("corners past the edge");
    s.worker.send(Job::Edges {
        reach,
        generation: 2,
        again: false,
    });
    assert!(matches!(s.next(), Told::Edges));
    assert_eq!(s.back_on(), (false, 0));
}

/// A removal's round, the same: gone, and freed in place.
#[test]
fn the_worker_frees_a_resting_pair_in_place_for_a_fill() {
    let Some(s) = Switched::new("rest-fill", 64 * GIB, false, |_| {}) else {
        return;
    };
    let mut filled = s.off.clone();
    filled.retouch = greycard_edit::retouch::Retouch {
        enabled: true,
        patches: vec![greycard_edit::retouch::Patch {
            id: 1,
            method: greycard_edit::retouch::Method::Fill,
            points: vec![[0.5, 0.3]],
            radius: 0.05,
            feather: 0.2,
            ..Default::default()
        }],
    };
    s.develop(&filled, 3);
    assert_eq!(s.back_on(), (false, 0));
}

/// A removal under the denoiser on unified memory: the pair in use goes
/// in place where the machine has no room for both, and a move of the
/// strength after makes it again from the answer on the disk; with room,
/// off unified memory, and before LaMa's fill it stays.
#[test]
fn the_worker_frees_a_pair_in_use_for_a_removal_short_of_room() {
    use super::unified::Here;
    let machine = |gib: u64, unified| Here {
        ram: Some(gib * GIB),
        unified: Some(unified),
    };
    for (what, here, remove, kept) in [
        ("short", machine(8, true), true, false),
        ("room", machine(64, true), true, true),
        ("card", machine(8, false), true, true),
        ("lama", machine(8, true), false, true),
    ] {
        let name = format!("pair-fill-{what}");
        let Some(s) = Switched::new(&name, 64 * GIB, false, |_| {}) else {
            return;
        };
        s.worker.machine_by_test(here);
        s.develop(&s.on, 3);
        let mut filled = s.on.clone();
        filled.retouch = greycard_edit::retouch::Retouch {
            enabled: true,
            patches: vec![greycard_edit::retouch::Patch {
                id: 1,
                method: greycard_edit::retouch::Method::Fill,
                points: vec![[0.5, 0.3]],
                radius: 0.05,
                feather: 0.2,
                remove,
                ..Default::default()
            }],
        };
        s.develop(&filled, 4);
        let mut moved = filled.clone();
        moved.noise.learned_strength = 0.4;
        let report = s.develop(&moved, 5);
        assert_eq!(
            matches!(report, LearnedReport::Kept),
            kept,
            "{what}: {report:?}"
        );
        assert_eq!(s.pairs(), 0, "{what}: freed in place");
        assert!(s.worker.stop());
        crate::testing::remove_dir_retry(&s.dir);
    }
}

/// The frame left and opened again: the shelf has its base without the
/// pair, given to be freed off the worker.
#[test]
fn the_worker_lets_a_resting_pair_go_with_its_frame() {
    let Some(s) = Switched::new("rest-left", 64 * GIB, false, |_| {}) else {
        return;
    };
    for (path, edit, generation) in [(&s.p[1], Edit::default(), 3), (&s.p[0], s.off.clone(), 4)] {
        s.worker
            .send(super::tests::open_under(path, edit, generation));
        s.lands(generation);
    }
    assert_eq!(s.back_on(), (false, 1));
}

/// The device lost between: the pair's demosaic was the device's and the
/// switch off's is the CPU's, so the pair goes as that walk begins, and
/// the worker finds none resting to let go when idle.
#[test]
fn the_worker_rests_no_pair_past_a_lost_device() {
    let Some(s) = Switched::new("rest-lost", GIB, true, |_| {}) else {
        return;
    };
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.back_on(), (false, 0));
}

/// On unified memory the open frame's learned denoiser runs whatever the
/// room, a real session of it: with room beside another model's session
/// it is loaded once and that session kept; short of it, every session
/// goes, its own too, and it is loaded again for the run. A develop after
/// counts the same room, though the frame keeps the network's pair: one
/// that ran the network again would have let that go first.
#[test]
fn a_denoise_on_unified_memory_lets_go_only_where_it_is_short() {
    // The fast tier wants a quarter of a GiB at its least tile; 4 GiB of
    // machine leave the editor 0.67, and 1 is held.
    for (gib, loaded) in [(64, 1), (4, 2)] {
        let Some((load, loads)) = real(&Arc::default(), 0, |_| {}) else {
            return;
        };
        let (dir, p) = raws("shared-denoise", &["sh-den-A.dng"]);
        let (tx, said) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = super::Worker::new(move |o| {
            if let Outcome::Developed { generation, .. } = o {
                let _ = tx.lock().unwrap().send(generation);
            }
        });
        worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
        worker.free_by_test(0, GIB, 0);
        worker.machine_by_test(super::unified::Here {
            ram: Some(gib * GIB),
            unified: Some(true),
        });
        let cache = greycard_ai::DenoiseCache::at(dir.join("denoise"));
        worker.denoiser_by_test(load, SMALL, cache);
        let lands = |generation| {
            while said.recv_timeout(Duration::from_secs(60)).unwrap() != generation {}
        };
        worker.send(super::tests::open_under(&p[0], learned_edit(), 1));
        lands(1);
        for generation in [2, 3] {
            let mut edit = learned_edit();
            edit.light.exposure = generation as f32;
            worker.send(Job::Develop {
                edit,
                generation,
                turn: 0,
                of: None,
            });
            lands(generation);
        }
        assert_eq!(loads.load(Ordering::SeqCst), loaded, "{gib} GiB");
        let rooms = worker.rooms_lent_by_test();
        assert!(rooms.len() > 1, "{rooms:?}");
        assert!(rooms.iter().all(|r| *r == rooms[0]), "{rooms:?}");
        worker.stop();
        crate::testing::remove_dir_retry(&dir);
    }
}
