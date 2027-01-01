//! A removal in hand put aside between its UNet calls for a develop
//! asked for, and gone on with after: how soon it lets go, that nothing
//! of it is kept as a fill till it is whole, that it ends in the bits it
//! would have had, and that no run of develops keeps it from its end.
//! The graphs are a test's, whose answers go by what they are given.

use super::tests::open_under;
use super::*;
use greycard_ai::remove::{Load, Part, Remove, Steps};
use greycard_edit::WhiteBalance;
use greycard_edit::retouch::{Method, Patch};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);

/// One removal, under an exposure and a white balance.
fn removal(exposure: f32, temperature: f64) -> Edit {
    let mut edit = Edit {
        white_balance: WhiteBalance::Custom {
            temperature,
            tint: 0.0,
        },
        retouch: Retouch {
            enabled: true,
            patches: vec![Patch {
                id: 1,
                method: Method::Fill,
                points: vec![[0.5, 0.5]],
                radius: 0.05,
                remove: true,
                ..Default::default()
            }],
        },
        ..Edit::default()
    };
    // Read by the finish alone in the window, and by the sharpen's walk
    // past the retouch: the fill's window is the same.
    edit.light.exposure = exposure;
    edit.sharpen.enabled = true;
    edit.sharpen.iterations = 4 + exposure as u32;
    edit
}

fn develop(edit: Edit, generation: u64) -> Job {
    Job::Develop {
        edit,
        generation,
        turn: 0,
        of: None,
    }
}

/// What the worker says of a develop: its generation, the fills to come,
/// and the picture.
struct Landed {
    generation: u64,
    pending: usize,
    bits: Vec<u16>,
}

/// A worker whose removals run on a test's graphs, and what it does.
struct Bench {
    worker: Worker,
    landed: Receiver<Landed>,
    /// The UNet's call a test holds the worker in, by number, and what
    /// lets it go.
    held: Receiver<usize>,
    go: Sender<()>,
    /// How long each call takes, in milliseconds.
    pace: Arc<std::sync::atomic::AtomicU64>,
    /// How long the UNet takes to open, in milliseconds.
    opening: Arc<std::sync::atomic::AtomicU64>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    loads: Arc<Mutex<Vec<Part>>>,
    dir: crate::testing::Scratch,
    paths: Vec<PathBuf>,
}

impl Bench {
    fn new(what: &str, hold_at: &[usize]) -> Self {
        let dir = crate::testing::scratch_dir(what);
        let paths: Vec<PathBuf> = ["a", "b"]
            .iter()
            .map(|n| {
                let path = dir.join(format!("{what}-{n}.dng"));
                crate::testing::linear_dng(&path, 256, 192, "Test", "Cam");
                super::prefetch::watch(&format!("{what}-{n}.dng"));
                path
            })
            .collect();
        let (tx, landed) = channel();
        let tx = Mutex::new(tx);
        let worker = Worker::new(move |o| match o {
            Outcome::Developed {
                generation,
                fills,
                image: Developed::Halves(h),
                ..
            } => {
                assert!(fills.failed.is_empty(), "{:?}", fills.failed);
                let _ = tx.lock().unwrap().send(Landed {
                    generation,
                    pending: fills.pending.len(),
                    bits: h.pixels.iter().map(|v| v.to_bits()).collect(),
                });
            }
            Outcome::Failed { message, .. } => panic!("{message}"),
            _ => {}
        });
        worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
        let (said, held) = channel();
        let (go, wait) = channel::<()>();
        let (said, wait) = (Mutex::new(said), Mutex::new(wait));
        let hold_at = Mutex::new(hold_at.to_vec());
        let pace: Arc<std::sync::atomic::AtomicU64> = Arc::default();
        let calls: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
        let loads: Arc<Mutex<Vec<Part>>> = Arc::default();
        let (slow, count) = (pace.clone(), calls.clone());
        let told: greycard_ai::remove::CallByTest = Arc::new(move || {
            let call = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let slow = slow.load(std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(slow));
            let mut at = hold_at.lock().unwrap();
            if at.first() == Some(&call) {
                at.remove(0);
                drop(at);
                let _ = said.lock().unwrap().send(call);
                let _ = wait.lock().unwrap().recv_timeout(WAIT);
            }
        });
        let seen = loads.clone();
        let opening: Arc<std::sync::atomic::AtomicU64> = Arc::default();
        let opens = opening.clone();
        worker.remove_by_test(Arc::new(move || {
            let (seen, opens) = (seen.clone(), opens.clone());
            Remove::for_test(None, true)
                .loading_by_test(Arc::new(move |load: Load| {
                    seen.lock().unwrap().push(load.part);
                    if load.part == Part::Unet {
                        let ms = opens.load(std::sync::atomic::Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(ms));
                    }
                    Box::new(())
                }))
                .varying_by_test(told.clone())
        }));
        Self {
            worker,
            landed,
            held,
            go,
            pace,
            opening,
            calls,
            loads,
            dir,
            paths,
        }
    }

    fn open(&self, edit: Edit, generation: u64) {
        self.worker
            .send(open_under(&self.paths[0], edit, generation));
    }

    fn held(&self) -> usize {
        self.held.recv_timeout(WAIT).expect("the UNet's call")
    }

    fn next(&self) -> Landed {
        self.landed.recv_timeout(WAIT).expect("a develop lands")
    }

    /// The next develop with every fill made, under `generation`.
    fn whole(&self, generation: u64) -> Vec<u16> {
        loop {
            let l = self.next();
            if l.generation == generation && l.pending == 0 {
                return l.bits;
            }
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn loads(&self, part: Part) -> usize {
        let loads = self.loads.lock().unwrap();
        loads.iter().filter(|p| **p == part).count()
    }

    /// The fills on the disk, and their marks.
    fn files(&self) -> Vec<PathBuf> {
        fn under(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                match e.path() {
                    p if p.is_dir() => under(&p, out),
                    p => out.push(p),
                }
            }
        }
        let mut out = Vec::new();
        under(&self.dir.join("masks"), &mut out);
        out
    }

    fn end(self) {
        assert!(self.worker.stop_within(WAIT));
        drop(self.worker);
        crate::testing::remove_dir_retry(&self.dir);
    }
}

/// The picture of `edit` whose removal nothing interrupts.
fn unstopped(what: &str, edit: Edit) -> Vec<u16> {
    let bench = Bench::new(what, &[]);
    bench.open(edit, 1);
    let bits = bench.whole(1);
    assert_eq!(bench.calls(), Steps::Euler25.calls());
    assert!(!bench.files().is_empty(), "kept on the disk once whole");
    bench.end();
    bits
}

/// A develop that leaves the fill's window as it is lands after the UNet
/// call in hand, with nothing of the fill kept; the fill goes on once the
/// editor is quiet, no call or encode made twice, to the unstopped one's
/// bits.
#[test]
fn a_develop_puts_the_removal_aside_and_it_goes_on() {
    let of = Steps::Euler25.calls();
    let bench = Bench::new("aside-same", &[5, 6]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.next().pending, 1);
    assert_eq!(bench.held(), 5);
    bench.worker.send(develop(removal(1.0, 5000.0), 2));
    bench.go.send(()).unwrap();
    let l = bench.next();
    assert_eq!((l.generation, l.pending), (2, 1), "the develop, first");
    // Held in the first call after it: none was made between.
    assert_eq!(bench.held(), 6);
    let marks = |p: &PathBuf| p.extension().is_some_and(|e| e == "making");
    let files = bench.files();
    assert!(files.iter().all(marks), "{files:?}");
    bench.go.send(()).unwrap();
    let bits = bench.whole(2);
    assert_eq!(bench.calls(), of);
    assert_eq!(bench.loads(Part::Encoder), 1);
    bench.end();
    assert!(bits == unstopped("aside-same-whole", removal(1.0, 5000.0)));
}

/// A develop of another white balance changes the fill's window: what was
/// made is no part of the new one's, which is an unstopped one's to the
/// bit. The balance put back, the first goes on where it was.
#[test]
fn a_develop_of_another_window_begins_its_own() {
    let of = Steps::Euler25.calls();
    let bench = Bench::new("aside-white", &[5]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.held(), 5);
    bench.worker.send(develop(removal(0.0, 7000.0), 2));
    bench.go.send(()).unwrap();
    let bits = bench.whole(2);
    assert_eq!(bench.calls(), 5 + of);
    assert_eq!(bench.loads(Part::Encoder), 2);
    bench.worker.send(develop(removal(0.0, 5000.0), 3));
    let back = bench.whole(3);
    assert_eq!(bench.calls(), 2 * of, "gone on with from its fifth");
    bench.end();
    assert!(bits == unstopped("aside-white-whole", removal(0.0, 7000.0)));
    assert!(back == unstopped("aside-white-back", removal(0.0, 5000.0)));
    assert!(bits != back);
}

/// Another frame opened puts the removal aside at the call in hand, and
/// the frame opened again goes on with it.
#[test]
fn an_open_puts_the_removal_aside_for_the_frames_return() {
    let bench = Bench::new("aside-open", &[7]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.held(), 7);
    let other = open_under(&bench.paths[1], Edit::default(), 2);
    bench.worker.send(other);
    bench.go.send(()).unwrap();
    bench.whole(2);
    assert_eq!(bench.calls(), 7);
    assert_eq!(bench.files(), Vec::<PathBuf>::new());
    bench.open(removal(0.0, 5000.0), 3);
    let bits = bench.whole(3);
    assert_eq!(bench.calls(), Steps::Euler25.calls());
    assert_eq!(bench.loads(Part::Encoder), 1);
    bench.end();
    assert!(bits == unstopped("aside-open-whole", removal(0.0, 5000.0)));
}

/// The Original's develop aside is made at the next call too, and the
/// fill, which no develop after it lists again, goes on by itself.
#[test]
fn the_originals_develop_puts_the_removal_aside() {
    let bench = Bench::new("aside-original", &[4, 5]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.next().generation, 1);
    assert_eq!(bench.held(), 4);
    bench.worker.send(Job::DevelopAside {
        edit: Edit::default(),
        generation: 2,
        turn: 0,
        of: None,
    });
    bench.go.send(()).unwrap();
    assert_eq!(bench.next().generation, 2);
    assert_eq!(bench.held(), 5);
    bench.go.send(()).unwrap();
    let bits = bench.whole(1);
    assert_eq!(bench.calls(), Steps::Euler25.calls());
    bench.end();
    assert!(bits == unstopped("aside-original-whole", removal(0.0, 5000.0)));
}

/// A develop asked for at each UNet call, six in a row, does not keep the
/// fill from its end: each time it is gone on with it makes one call at
/// least, and none is made twice. It goes on after a longer quiet each
/// time ([`super::engine::aside_quiet`]).
#[test]
fn a_develop_at_every_call_does_not_keep_a_removal_from_its_end() {
    let of = Steps::Euler25.calls();
    let times = 6;
    let every: Vec<usize> = (1..=times).collect();
    let bench = Bench::new("aside-every", &every);
    bench.open(removal(0.0, 5000.0), 1);
    let edit = |n: usize| removal((n % 2) as f32, 5000.0);
    let mut asked = None;
    for n in 1..=times {
        assert_eq!(bench.held(), n);
        if let Some(at) = asked {
            let (quiet, was) = (
                super::engine::aside_quiet(n as u32 - 1),
                Instant::now() - at,
            );
            assert!(was >= quiet, "call {n} after {was:?}, not {quiet:?}");
        }
        asked = Some(Instant::now());
        bench.worker.send(develop(edit(n), 1 + n as u64));
        bench.go.send(()).unwrap();
    }
    let bits = bench.whole(1 + times as u64);
    assert_eq!(bench.calls(), of);
    assert_eq!(bench.loads(Part::Encoder), 1);
    // Its UNet once a going on, and no more.
    assert_eq!(bench.loads(Part::Unet), times + 1);
    bench.end();
    assert!(bits == unstopped("aside-every-whole", edit(times)));
}

/// The quiet a fill put aside waits for: none for one that was not, then
/// doubled each time in a row, to eight times the first.
#[test]
fn the_quiet_doubles_each_time_a_fill_is_put_aside() {
    let quiet = super::keep::QUIET;
    let waits: Vec<_> = (0..=6).map(super::engine::aside_quiet).collect();
    assert_eq!(
        waits,
        [0, 1, 2, 4, 8, 8, 8].map(|n: u32| quiet * n),
        "by times put aside"
    );
    assert_eq!(super::engine::aside_quiet(u32::MAX), quiet * 8);
}

/// Another frame's own fill, asked for with the first's put aside, is its
/// own to the bit, and leaves the first's to go on with.
#[test]
fn another_frames_fill_passes_one_put_aside_by() {
    let of = Steps::Euler25.calls();
    let bench = Bench::new("aside-second", &[7]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.held(), 7);
    let other = open_under(&bench.paths[1], removal(0.0, 7000.0), 2);
    bench.worker.send(other);
    bench.go.send(()).unwrap();
    let second = bench.whole(2);
    assert_eq!(bench.calls(), 7 + of);
    bench.open(removal(0.0, 5000.0), 3);
    let first = bench.whole(3);
    assert_eq!(bench.calls(), 2 * of);
    bench.end();
    assert!(first == unstopped("aside-second-a", removal(0.0, 5000.0)));
    assert!(second == unstopped("aside-second-b", removal(0.0, 7000.0)));
}

/// Leaving the editor with a fill put aside, waiting for its quiet: the
/// worker ends at once, no call made and nothing kept.
#[test]
fn a_stop_does_not_go_on_with_a_removal_put_aside() {
    let bench = Bench::new("aside-stop-waiting", &[3]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.held(), 3);
    bench.worker.send(develop(removal(1.0, 5000.0), 2));
    bench.go.send(()).unwrap();
    while bench.next().generation != 2 {}
    assert!(bench.worker.stop_within(WAIT));
    // One more where this thread was held past the quiet.
    assert!(bench.calls() <= 4, "{} calls", bench.calls());
    assert_eq!(bench.files(), Vec::<PathBuf>::new());
    bench.end();
}

/// While the window is at work, a fill put aside stays so: no UNet is
/// opened between two develops of a drag, to hold the next behind it.
#[test]
fn a_removal_put_aside_waits_for_the_editor_to_be_quiet() {
    let bench = Bench::new("aside-quiet", &[3]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.held(), 3);
    let edited = bench.worker.edited();
    edited.touch();
    bench.worker.send(develop(removal(1.0, 5000.0), 2));
    bench.go.send(()).unwrap();
    // The slider at work, a touch each few milliseconds. A machine that
    // held this thread past the quiet has shown nothing.
    let (began, mut last, mut longest) = (Instant::now(), Instant::now(), Duration::ZERO);
    while began.elapsed() < super::keep::QUIET * 5 {
        edited.touch();
        longest = longest.max(last.elapsed());
        last = Instant::now();
        std::thread::sleep(Duration::from_millis(4));
    }
    let made = bench.calls();
    if longest < super::keep::QUIET / 2 {
        assert_eq!(made, 3, "gone on with as the slider moved");
    }
    bench.whole(2);
    assert_eq!(bench.calls(), Steps::Euler25.calls());
    bench.end();
}

/// A develop of the frame waits for one call, so a fill gets on; an open
/// for none; with nothing asked for it runs on.
#[test]
fn what_a_removal_is_put_aside_for() {
    let waits = |develop: Option<Job>, made: usize| {
        let queue = Mutex::new(Queue::default());
        queue.lock().unwrap().develop = develop;
        super::engine::waits_on_fill(&queue, made)
    };
    let edit = || removal(0.0, 5000.0);
    assert!(!waits(None, 3));
    assert!(!waits(Some(develop(edit(), 2)), 0));
    assert!(waits(Some(develop(edit(), 2)), 1));
    let open = || Some(open_under(std::path::Path::new("b.dng"), edit(), 2));
    assert!(waits(open(), 0) && waits(open(), 1));
}

/// Leaving the editor drops the removal in hand, put aside for nobody.
#[test]
fn a_stop_ends_a_removal_put_aside_or_not() {
    let bench = Bench::new("aside-stop", &[3]);
    bench.open(removal(0.0, 5000.0), 1);
    assert_eq!(bench.held(), 3);
    bench.worker.queue.0.lock().unwrap().stopping = true;
    bench.go.send(()).unwrap();
    assert!(bench.worker.stop_within(WAIT));
    assert_eq!(bench.calls(), 3);
    assert_eq!(bench.files(), Vec::<PathBuf>::new());
    bench.end();
}

/// An export's removal runs through whatever the window asks meanwhile,
/// and its file is one nothing was asked beside: of the open frame with
/// the window's own fill of it put aside, which it goes on with, and of
/// another.
#[test]
fn an_exports_removal_runs_through_the_windows_develops() {
    let of = Steps::Euler25.calls();
    let export = |what: &str, own: bool, disturbed: bool| {
        // The window's fill to its fourth call, then the export's calls,
        // the last among them.
        let hold: &[usize] = if own { &[4, 6, of] } else { &[4, of] };
        let bench = Bench::new(what, hold);
        let edit = removal(0.0, 5000.0);
        bench.open(if own { edit.clone() } else { Edit::default() }, 1);
        let out = bench.dir.join("out.png");
        let settings = greycard_render::export::Settings {
            format: greycard_render::export::Format::Png,
            ..Default::default()
        };
        let set = Arc::new(crate::queue::Set::new(
            1,
            None,
            settings,
            greycard_render::export::OnExists::Overwrite,
        ));
        let job = Job::ExportSet {
            set,
            frames: vec![crate::queue::Frame {
                source: bench.paths[usize::from(!own)].clone(),
                edit,
                version: None,
                turn: 0,
                time_shift: 0,
                said: Default::default(),
                read_position: false,
                seed_blend: false,
                ours: None,
                ours_beside: Vec::new(),
                moved_from: None,
                out: out.clone(),
            }],
        };
        if own {
            assert_eq!(bench.held(), 4);
            // The export waits on the queue; the develop puts the
            // window's aside, and the export goes before its going on.
            bench.worker.send(job);
            bench.worker.send(develop(removal(1.0, 5000.0), 2));
            bench.go.send(()).unwrap();
        } else {
            bench.worker.send(job);
        }
        let at = bench.held();
        let generation = if disturbed {
            // At a call of the export's: a develop, then another.
            bench.worker.send(develop(removal(2.0, 5000.0), 3));
            3
        } else {
            0
        };
        assert!(at < of);
        bench.go.send(()).unwrap();
        // Held in the export's last call: one removal so far, and the
        // develop not begun. Read here, as once the export's develop is
        // made its file is written off the worker, which may have begun
        // the window's own removal before the file is there.
        assert_eq!(bench.held(), of);
        assert_eq!(bench.loads(Part::Encoder), 1, "{what}");
        let early = bench.landed.try_iter().any(|l| l.generation == 3);
        assert!(!early, "{what}: the develop landed amid the export's");
        bench.go.send(()).unwrap();
        if disturbed {
            while bench.next().generation != generation {}
        }
        let began = Instant::now();
        while !out.exists() {
            assert!(began.elapsed() < WAIT, "no file written");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The window's develop has a removal of its own to make only
        // where the export's was another frame's.
        if own || !disturbed {
            assert_eq!(bench.loads(Part::Encoder), 1, "{what}");
        }
        assert!(bench.worker.stop_within(WAIT));
        let picture = image::open(&out).expect("the file").to_rgb16();
        bench.end();
        picture
    };
    let through = export("aside-export", false, false);
    assert!(through == export("aside-export-asked", false, true));
    assert!(through == export("aside-export-own", true, true));
}

/// How long a develop waits on a removal in hand whose calls take 100
/// ms, by the call it is asked in, and the whole of the fill's time:
/// printed, for the note.
#[test]
#[ignore = "a timing, printed"]
fn a_develops_wait_on_a_removal() {
    let timed = |at: Option<usize>| {
        let hold: Vec<usize> = at.into_iter().collect();
        let bench = Bench::new("aside-timing", &hold);
        bench.pace.store(100, std::sync::atomic::Ordering::SeqCst);
        let began = Instant::now();
        bench.open(removal(0.0, 5000.0), 1);
        let mut last = 1;
        if let Some(at) = at {
            assert_eq!(bench.held(), at);
            bench.worker.send(develop(removal(1.0, 5000.0), 2));
            let sent = Instant::now();
            bench.go.send(()).unwrap();
            while bench.next().generation != 2 {}
            let waited = sent.elapsed().as_secs_f64() * 1e3;
            eprintln!("asked in call {at}: landed after {waited:.0} ms");
            last = 2;
        }
        // Where the develop waited for the fill it came with it.
        if bench.calls() < Steps::Euler25.calls() {
            bench.whole(last);
        }
        let whole = began.elapsed().as_secs_f64() * 1e3;
        eprintln!("the fill, asked in {at:?}: {whole:.0} ms");
        bench.end();
    };
    timed(None);
    for at in [2, 12, 23] {
        timed(Some(at));
    }
}

/// What a fill costs a user who goes on editing, a develop each so often
/// for a minute: how long the develops wait in all, the longest, how
/// often the UNet is opened, and when the fill lands. The UNet opens in
/// 4.6 s and a call takes 1.25 (§569's card at 1024), all by the test's
/// quiet over the editor's 0.8 s: printed in the editor's seconds.
#[test]
#[ignore = "a timing, printed"]
fn a_busy_editors_waits_on_a_removal() {
    use std::sync::atomic::Ordering::SeqCst;
    let scale = super::keep::QUIET.as_secs_f64() / 0.8;
    let of = |s: f64| Duration::from_secs_f64(s * scale);
    for every in [1.0, 2.0, 3.0, 5.0, 8.0, 12.0] {
        let bench = Bench::new("aside-busy", &[]);
        bench.pace.store(of(1.25).as_millis() as u64, SeqCst);
        bench.opening.store(of(4.6).as_millis() as u64, SeqCst);
        let began = Instant::now();
        bench.open(removal(0.0, 5000.0), 1);
        let (mut generation, mut waits) = (1, Vec::new());
        let mut landed = None;
        while began.elapsed() < of(60.0) {
            // The user looks at what landed, and edits again.
            let until = Instant::now() + of(every);
            while let Ok(l) = bench
                .landed
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                if l.pending == 0 && landed.is_none() {
                    landed = Some(began.elapsed());
                }
            }
            generation += 1;
            let sent = Instant::now();
            let edit = removal((generation % 2) as f32, 5000.0);
            bench.worker.send(develop(edit, generation));
            loop {
                let l = bench.next();
                if l.pending == 0 && landed.is_none() {
                    landed = Some(began.elapsed());
                }
                if l.generation == generation {
                    break;
                }
            }
            waits.push(sent.elapsed().as_secs_f64() / scale);
        }
        if landed.is_none() {
            bench.whole(generation);
            landed = Some(began.elapsed());
        }
        eprintln!(
            "a develop each {every} s: {} develops, {} over 1 s, {:.1} s waited in all, {:.1} at the longest; {} UNets opened; landed at {:.1} s",
            waits.len(),
            waits.iter().filter(|w| **w > 1.0).count(),
            waits.iter().sum::<f64>(),
            waits.iter().fold(0.0, |a: f64, b| a.max(*b)),
            bench.loads(Part::Unet),
            landed.unwrap().as_secs_f64() / scale,
        );
        bench.end();
    }
}
