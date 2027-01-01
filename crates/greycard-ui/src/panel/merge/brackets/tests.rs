use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use greycard_core::merge::Noise;
use greycard_core::merge::testing::{mosaic, write_dng};
use greycard_engine::merge::give::{Editor, Holder};
use slint::{ComponentHandle, Model};

use super::super::{HEARD, LEND};
use super::*;
use crate::Shared;
use crate::roots::{View, land_sent, open_view};
use crate::testing::{state_for, window};

thread_local! {
    /// The menus' looks kept from being made, for a test to land; none
    /// lets each be made where it is asked.
    static HELD: RefCell<Option<Vec<(u64, Search)>>> = const { RefCell::new(None) };
}

/// The menus' look `search` given back to be made, or kept.
pub(super) fn hold(key: u64, search: Search) -> Option<Search> {
    HELD.with(|h| match h.borrow_mut().as_mut() {
        Some(held) => {
            held.push((key, search));
            None
        }
        None => Some(search),
    })
}

/// A bracket's exposures, over the middle one's, and their shutters.
const STEPS: [(f32, (u32, u32)); 3] = [(1.0 / 3.8, (1, 400)), (1.0, (1, 100)), (3.8, (1, 25))];

/// A folder of small raws, indexed, on a window with the grid over it.
struct Card {
    shoot: PathBuf,
    writer: greycard_library::Library,
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    dir: crate::testing::Scratch,
}

impl Card {
    /// Each shot of `shots`: its name, its step of [`STEPS`], and the
    /// minute it was taken, in manual exposure.
    fn of(what: &str, shots: &[(&str, usize, usize)]) -> Card {
        let dir = crate::testing::scratch_dir(what);
        let root = dir.join("photos");
        let shoot = root.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        for (k, &(name, step, _)) in shots.iter().enumerate() {
            let (gain, shutter) = STEPS[step];
            let samples = mosaic(96, 64, gain, Noise::ASSUMED, 9 + k as u64);
            write_dng(&shoot.join(name), samples, 96, 64, shutter, "Bracket");
        }
        let db = dir.join("index").join("library.sqlite");
        let mut writer = greycard_library::Library::open(&db).unwrap();
        writer.index_tree(&root, &mut |_| {}).unwrap();
        // The raws made here are all of one second and no program.
        let conn = rusqlite::Connection::open(&db).unwrap();
        for (name, _, minute) in shots {
            let at = format!("2026-12-29 10:{minute:02}:00");
            let set = conn
                .execute(
                    "UPDATE files SET taken = ?1, program = 1 WHERE name = ?2",
                    [at.as_str(), name],
                )
                .unwrap();
            assert_eq!(set, 1, "{name}");
        }
        drop(conn);
        let app = window(0);
        app.window()
            .set_size(slint::LogicalSize::new(1400.0, 900.0));
        app.set_grid_open(true);
        let (state, worker) = state_for(&app, Vec::new());
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
            st.views.sort = crate::sort::Kept::by_name();
            st.views.library.roots.add(&root).unwrap();
            let collections = dir.join(crate::collections::DIR);
            st.views.collections.dir = Some(collections.clone());
            st.views.stacks =
                crate::stacks::Store::load(greycard_library::stacks::dir_in(&collections));
        }
        let card = Card {
            shoot,
            writer,
            app,
            state,
            worker,
            dir,
        };
        card.list();
        card
    }

    /// The folder's list as the index has it now.
    fn list(&self) {
        open_view(&self.state, &self.app, &self.worker, View::Roots(None));
        land_sent(&self.state, &self.app, &self.worker);
    }

    /// The frames `names` made a closed stack, the first on top.
    fn stack(&self, names: &[&str]) {
        let mut st = self.state.borrow_mut();
        let refs = names
            .iter()
            .map(|n| {
                let f = st.file_by_path(&self.shoot.join(n)).unwrap();
                let hint = hint_of_file(&st, f).unwrap();
                Reference {
                    hash: greycard_library::hash_file(Path::new(&hint)).unwrap(),
                    hint,
                    version: None,
                }
            })
            .collect();
        st.views.stacks.make(refs);
        crate::panel::stacks::settle(&mut st, &self.app, &self.worker);
    }

    /// Every stack taken apart.
    fn unstack(&self) {
        let mut st = self.state.borrow_mut();
        let ids: Vec<String> = st.views.stacks.list.iter().map(|s| s.id.clone()).collect();
        st.views.stacks.unstack_all(ids.iter().map(String::as_str));
    }

    /// Every stack opened, or closed.
    fn open(&self, open: bool) {
        let mut st = self.state.borrow_mut();
        let ids: Vec<String> = st.views.stacks.list.iter().map(|s| s.id.clone()).collect();
        for id in ids {
            st.views.stacks.set_open(&id, open);
        }
        crate::panel::stacks::settle(&mut st, &self.app, &self.worker);
    }

    /// The frames `names` selected, or all listed for none.
    fn select(&self, names: &[&str]) {
        let mut st = self.state.borrow_mut();
        let cells: Vec<usize> = match names {
            [] => (0..st.cells.len()).collect(),
            names => names
                .iter()
                .map(|n| {
                    let f = st.file_by_path(&self.shoot.join(n)).unwrap();
                    st.own_cell(f).unwrap()
                })
                .collect(),
        };
        st.current = Some(cells[0]);
        st.views.picked = cells;
        crate::panel::browser::show_set(&mut st, &self.app);
    }

    /// Merge to HDR over the frames `names`, or all listed for none.
    fn merge(&self, names: &[&str]) {
        self.select(names);
        self.app.invoke_merge_hdr();
    }

    /// Merge to one HDR over the same.
    fn merge_one(&self, names: &[&str]) {
        self.select(names);
        self.app.invoke_merge_one_hdr();
    }

    /// How many brackets the frame menu and the menu bar say the frames
    /// `names` are.
    fn offered(&self, names: &[&str]) -> i32 {
        self.select(names);
        self.app.invoke_bar_facts_asked();
        let bar = self.app.get_menu_brackets();
        self.app.invoke_frame_menu_asked(-1);
        assert_eq!(self.app.get_menu_brackets(), bar, "the two menus agree");
        bar
    }

    /// The index brought up to what is on disk, and the list with it.
    fn index(&mut self) {
        self.writer
            .index_tree(self.shoot.parent().unwrap(), &mut |_| {})
            .unwrap();
        self.list();
    }

    /// The names of the frames the merge `name` says it was made from.
    fn made_from(&self, name: &str) -> Vec<String> {
        let mut frames = tag_of(&self.shoot.join(name)).unwrap().frames;
        frames.sort();
        frames
    }

    /// The merges written, by name.
    fn written(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(&self.shoot)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("-HDR") && n.ends_with(".dng"))
            .collect();
        out.sort();
        out
    }

    /// The stacks, each as its members' names in order.
    fn stacks(&self) -> Vec<Vec<String>> {
        let st = self.state.borrow();
        let name = |r: &Reference| file_name(Path::new(&r.hint));
        let mut out: Vec<Vec<String>> = st
            .views
            .stacks
            .list
            .iter()
            .map(|s| s.refs.iter().map(name).collect())
            .collect();
        out.sort();
        out
    }

    /// The jobs list's rows: name, phase, line, and failures.
    fn jobs(&self) -> Vec<[String; 4]> {
        self.app
            .get_jobs()
            .iter()
            .map(|r| [r.name, r.phase, r.line, r.failures].map(|s| s.to_string()))
            .collect()
    }

    fn done(self) {
        assert!(with_queue(|q| !q.running
            && q.waiting.is_empty()
            && q.runs.is_empty()));
        assert!(!self.app.get_merge_running());
        HEARD.with(|h| *h.borrow_mut() = None);
        drop(self.writer);
        self.state.borrow_mut().views.index_reader = None;
        drop(self.app);
        drop(self.worker);
        crate::testing::remove_scratch(self.state, &self.dir);
    }
}

/// `each` called at every progress line of the merges to come.
fn hear(each: impl FnMut(&str) + 'static) {
    HEARD.with(|h| *h.borrow_mut() = Some(Box::new(each)));
}

/// Three brackets a minute apart, `A`, `B`, and `C`, of three frames each.
const THREE: [(&str, usize, usize); 9] = [
    ("A0.dng", 0, 1),
    ("A1.dng", 1, 1),
    ("A2.dng", 2, 1),
    ("B0.dng", 0, 2),
    ("B1.dng", 1, 2),
    ("B2.dng", 2, 2),
    ("C0.dng", 0, 3),
    ("C1.dng", 1, 3),
    ("C2.dng", 2, 3),
];

/// A card's stacks all selected: a merge for each that is a bracket, one
/// at a time in the list's order, each on top of its own stack; a stack
/// of one exposure and a frame of no stack skipped and counted; one row
/// on the jobs list. Asked again, nothing is merged twice.
#[test]
fn every_brackets_stack_is_merged_and_nothing_else() {
    let mut shots = THREE[..6].to_vec();
    shots.extend([("D0.dng", 1, 4), ("D1.dng", 1, 4), ("E0.dng", 1, 5)]);
    let mut card = Card::of("merge-brackets", &shots);
    card.stack(&["A1.dng", "A0.dng", "A2.dng"]);
    card.stack(&["B1.dng", "B0.dng", "B2.dng"]);
    card.stack(&["D0.dng", "D1.dng"]);
    assert_eq!(card.app.get_thumbs().row_count(), 4, "closed");

    // What is written and what waits as each merge reads its first frame.
    let heard = Rc::new(RefCell::new(Vec::new()));
    let (into, shoot) = (heard.clone(), card.shoot.clone());
    hear(move |line| {
        if line == "merging frame 1 of 3" {
            let there = |n: &str| shoot.join(n).exists();
            let waiting = with_queue(|q| q.running.then_some(q.waiting.len()));
            into.borrow_mut()
                .push((there("A1-HDR.dng"), there("B1-HDR.dng"), waiting));
        }
    });
    card.merge(&[]);
    assert_eq!(
        *heard.borrow(),
        [(false, false, Some(1)), (true, false, Some(0))],
        "the second begun once the first is written"
    );
    assert_eq!(card.written(), ["A1-HDR.dng", "B1-HDR.dng"]);
    assert_eq!(
        crate::testing::toast(&card.app),
        "2 brackets to merge; 2 of the selected frames skipped"
    );
    assert_eq!(card.app.get_status(), "merged 2 of 2 brackets");
    assert_eq!(
        card.jobs(),
        [[
            "Merge 2 brackets to HDR",
            "done",
            "Merged 2 of 2 brackets",
            ""
        ]]
    );
    let stacked = vec![
        vec!["A1-HDR.dng", "A1.dng", "A0.dng", "A2.dng"],
        vec!["B1-HDR.dng", "B1.dng", "B0.dng", "B2.dng"],
        vec!["D0.dng", "D1.dng"],
    ];
    assert_eq!(card.stacks(), stacked);

    card.writer
        .index_tree(card.shoot.parent().unwrap(), &mut |_| {})
        .unwrap();
    card.list();
    assert_eq!(card.app.get_thumbs().row_count(), 4, "the merges on top");
    card.merge(&[]);
    assert_eq!(
        card.app.get_status(),
        "not merged: no bracket to merge among the selected frames"
    );
    assert_eq!(card.written(), ["A1-HDR.dng", "B1-HDR.dng"]);
    assert_eq!(card.stacks(), stacked);
    card.done();
}

/// Stacks that are open: the frames selected of each are a merge when
/// they are a bracket, and one left short of an exposure is not.
#[test]
fn open_stacks_are_merged_by_the_frames_selected() {
    let card = Card::of("merge-brackets-open", &THREE);
    for s in ["A", "B", "C"] {
        let names = [1, 0, 2].map(|i| format!("{s}{i}.dng"));
        card.stack(&names.each_ref().map(String::as_str));
    }
    card.open(true);
    card.merge(&[
        "A0.dng", "A1.dng", "A2.dng", "B0.dng", "B1.dng", "B2.dng", "C1.dng",
    ]);
    assert_eq!(card.written(), ["A1-HDR.dng", "B1-HDR.dng"]);
    assert_eq!(
        crate::testing::toast(&card.app),
        "2 brackets to merge; 1 of the selected frames skipped"
    );
    card.done();
}

/// Frames of no stack: several brackets among them are a merge each, named
/// after its first; one bracket and a frame more is one merge of them all,
/// as it was asked.
#[test]
fn frames_of_no_stack_are_split_only_into_several_brackets() {
    let card = Card::of("merge-brackets-loose", &THREE);
    card.merge(&["A0.dng", "A1.dng", "A2.dng", "B0.dng"]);
    assert_eq!(card.written(), ["A0-HDR.dng"]);
    assert_eq!(card.app.get_status(), "merged 4 frames into A0-HDR.dng");
    assert_eq!(card.jobs()[0][0], "Merge 4 frames to HDR");

    card.unstack();
    card.list();
    card.merge(&["B0.dng", "B1.dng", "B2.dng", "C0.dng", "C1.dng", "C2.dng"]);
    assert_eq!(card.written(), ["A0-HDR.dng", "B0-HDR.dng", "C0-HDR.dng"]);
    assert_eq!(
        card.stacks(),
        [
            ["B0-HDR.dng", "B0.dng", "B1.dng", "B2.dng"],
            ["C0-HDR.dng", "C0.dng", "C1.dng", "C2.dng"]
        ]
    );
    card.done();
}

/// A merge refused partway: the rest go on, and the row ends failed with
/// the bracket and why under it. The names already taken are left as they
/// are, and each result takes the next.
#[test]
fn a_bracket_that_fails_does_not_stop_the_rest() {
    let card = Card::of("merge-brackets-fail", &THREE);
    for s in ["A", "B", "C"] {
        let names = [0, 1, 2].map(|i| format!("{s}{i}.dng"));
        card.stack(&names.each_ref().map(String::as_str));
    }
    for taken in ["A0-HDR.dng", "C0-HDR.dng"] {
        std::fs::write(card.shoot.join(taken), taken).unwrap();
    }
    // A frame cut short once its merge is under way: found a bracket, and
    // refused as its samples are read.
    let bad = card.shoot.join("B2.dng");
    hear(move |line| {
        if line == "merging frame 1 of 3" {
            let whole = std::fs::read(&bad).unwrap();
            std::fs::write(&bad, &whole[..whole.len().min(64)]).unwrap();
        }
    });
    card.merge(&[]);
    assert_eq!(
        card.written(),
        ["A0-HDR-1.dng", "A0-HDR.dng", "C0-HDR-1.dng", "C0-HDR.dng"]
    );
    for taken in ["A0-HDR.dng", "C0-HDR.dng"] {
        let there = std::fs::read(card.shoot.join(taken)).unwrap();
        assert_eq!(there, taken.as_bytes(), "never written over");
    }
    let jobs = card.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0][1], "failed");
    assert_eq!(jobs[0][2], "Merged 2 of 3 brackets");
    assert!(jobs[0][3].starts_with("B0.dng: "), "{jobs:?}");
    assert_eq!(jobs[0][3].lines().count(), 1, "{jobs:?}");
    assert_eq!(card.app.get_status(), "merged 2 of 3 brackets");
    card.done();
}

/// What a run's merges ask of the editor's memory (§1129).
#[derive(Default)]
struct Lent {
    /// The holds lent, and how many are out now.
    holds: usize,
    out: usize,
    /// Which hold was asked to let go.
    asked: Vec<usize>,
}

/// The hold of a run's merge `at`, on a machine with `free` bytes.
struct Hold {
    at: usize,
    free: u64,
    lent: Arc<Mutex<Lent>>,
}

impl Holder for Hold {
    fn available(&self) -> Option<u64> {
        Some(self.free)
    }

    fn let_go(&self, _needs: u64) {
        self.lent.lock().unwrap().asked.push(self.at);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.lent.lock().unwrap().out -= 1;
    }
}

/// The merges of the next ask lent to on a machine with `free` bytes at
/// each in turn. No hold is out when another is lent.
fn lend(free: &'static [u64]) -> Arc<Mutex<Lent>> {
    let lent = Arc::new(Mutex::new(Lent::default()));
    let to = lent.clone();
    LEND.with(|l| {
        *l.borrow_mut() = Some(Box::new(move || {
            let mut now = to.lock().unwrap();
            assert_eq!(now.out, 0, "one merge's hold at a time");
            let at = now.holds;
            now.holds += 1;
            now.out += 1;
            Editor(Arc::new(Hold {
                at,
                free: free[at],
                lent: to.clone(),
            }))
        }));
    });
    lent
}

/// Each merge of a run asks for its own memory, as one alone does, and has
/// let its hold go before the next asks. One refused is kept with the
/// reason and leaves no file, the rest are merged, and the same selection
/// asked again makes the one left.
#[test]
fn a_bracket_refused_its_memory_does_not_stop_the_rest() {
    let card = Card::of("merge-brackets-memory", &THREE);
    for s in ["A", "B", "C"] {
        let names = [0, 1, 2].map(|i| format!("{s}{i}.dng"));
        card.stack(&names.each_ref().map(String::as_str));
    }
    let lent = lend(&[u64::MAX, 0, u64::MAX]);
    card.merge(&[]);
    {
        let lent = lent.lock().unwrap();
        assert_eq!((lent.holds, lent.out), (3, 0));
        assert_eq!(lent.asked, [1], "only the one short of it");
    }
    assert_eq!(card.written(), ["A0-HDR.dng", "C0-HDR.dng"]);
    let mut there: Vec<String> = std::fs::read_dir(&card.shoot)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('B') || n.starts_with('.'))
        .collect();
    there.sort();
    assert_eq!(there, ["B0.dng", "B1.dng", "B2.dng"], "nothing half made");
    let jobs = card.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0][1], "failed");
    assert_eq!(jobs[0][2], "Merged 2 of 3 brackets");
    assert!(
        jobs[0][3].starts_with("B0.dng: these frames need about ")
            && jobs[0][3].ends_with(" GB of memory and 0.0 GB is free; close other programs"),
        "{jobs:?}"
    );
    assert_eq!(
        card.stacks(),
        [
            vec!["A0-HDR.dng", "A0.dng", "A1.dng", "A2.dng"],
            vec!["B0.dng", "B1.dng", "B2.dng"],
            vec!["C0-HDR.dng", "C0.dng", "C1.dng", "C2.dng"],
        ]
    );

    let lent = lend(&[u64::MAX]);
    card.merge(&[]);
    assert_eq!(lent.lock().unwrap().holds, 1);
    assert_eq!(card.written(), ["A0-HDR.dng", "B0-HDR.dng", "C0-HDR.dng"]);
    card.done();
}

/// Stop on the run's row: the merge in hand is written and stacked, the
/// rest are never begun, and a merge asked after the run still runs.
#[test]
fn stop_ends_the_run_after_the_merge_in_hand() {
    let card = Card::of("merge-brackets-stop", &THREE);
    for s in ["A", "B", "C"] {
        let names = [0, 1, 2].map(|i| format!("{s}{i}.dng"));
        card.stack(&names.each_ref().map(String::as_str));
    }
    let (state, app) = (Rc::downgrade(&card.state), card.app.as_weak());
    let after = [0, 1].map(|i| card.shoot.join(format!("C{i}.dng")));
    let mut stopped = false;
    hear(move |_| {
        if std::mem::replace(&mut stopped, true) {
            return;
        }
        let (state, app) = (state.upgrade().unwrap(), app.unwrap());
        let row = app.get_jobs().row_data(0).unwrap();
        assert!(row.can_stop);
        with_queue(|q| {
            q.waiting.push_back(Asked {
                job: Job::Merge(Merge {
                    kind: Kind::Hdr,
                    files: after.to_vec(),
                    edits: vec![None; 2],
                    waiting: vec![false; 2],
                    stack: None,
                    placement: greycard_edit::Placement::Beside,
                    write_sidecars: false,
                    fresh: Default::default(),
                }),
                of: None,
            })
        });
        stop(&mut state.borrow_mut(), &app, row.id);
        assert_eq!(app.get_jobs().row_data(0).unwrap().phase, "stopping");
        assert_eq!(with_queue(|q| q.waiting.len()), 1);
    });
    card.merge(&[]);
    assert_eq!(card.written(), ["A0-HDR.dng", "C0-HDR.dng"]);
    assert_eq!(
        card.jobs(),
        [[
            "Merge 3 brackets to HDR",
            "stopped",
            "Merged 1 of 3 brackets",
            ""
        ]]
    );
    let stacks = card.stacks();
    assert_eq!(stacks[0][0], "A0-HDR.dng");
    assert_eq!(stacks[1], ["B0.dng", "B1.dng", "B2.dng"]);
    card.done();
}

/// A run stopped while another merge is in hand ends at once, none of it
/// merged.
#[test]
fn a_run_that_waits_is_stopped_at_once() {
    let card = Card::of("merge-brackets-wait", &THREE[..6]);
    with_queue(|q| q.running = true);
    card.merge(&[]);
    assert_eq!(card.app.get_status(), super::super::queued());
    assert_eq!(with_queue(|q| q.waiting.len()), 2);
    let id = card.app.get_jobs().row_data(0).unwrap().id;
    stop(&mut card.state.borrow_mut(), &card.app, id);
    assert_eq!(
        card.jobs(),
        [[
            "Merge 2 brackets to HDR",
            "stopped",
            "Merged 0 of 2 brackets",
            ""
        ]]
    );
    assert!(card.written().is_empty());
    with_queue(|q| q.running = false);
    card.app.set_merge_running(false);
    card.done();
}

/// Two brackets of one folder whose first frames share a name but for the
/// extension: each result a file of its own, the second numbered.
#[test]
fn two_brackets_of_one_name_make_two_files() {
    let card = Card::of(
        "merge-brackets-names",
        &[
            ("A0.nef", 0, 1),
            ("A1.nef", 1, 1),
            ("A2.nef", 2, 1),
            ("A0.arw", 0, 2),
            ("A1.arw", 1, 2),
            ("A2.arw", 2, 2),
        ],
    );
    card.merge(&[]);
    assert_eq!(card.app.get_status(), "merged 2 of 2 brackets");
    assert_eq!(card.written(), ["A0-HDR-1.dng", "A0-HDR.dng"]);
    let stacks = card.stacks();
    assert_eq!(stacks.len(), 2);
    for (stack, merged) in stacks.iter().zip(["A0-HDR-1.dng", "A0-HDR.dng"]) {
        assert_eq!(stack[0], merged);
        let kind = Path::new(&stack[1]).extension();
        assert!(stack[1..].iter().all(|n| Path::new(n).extension() == kind));
    }
    card.done();
}

/// A bracket's frames each on top of a closed stack of its own (its other
/// takes under it): no stack is a bracket's, so the tops are one merge, as
/// they always were.
#[test]
fn frames_each_in_a_stack_of_its_own_are_one_merge() {
    let card = Card::of(
        "merge-brackets-tops",
        &[
            ("A0.dng", 0, 1),
            ("A1.dng", 1, 1),
            ("A2.dng", 2, 1),
            ("X0.dng", 0, 2),
            ("X1.dng", 1, 3),
            ("X2.dng", 2, 4),
        ],
    );
    for i in 0..3 {
        card.stack(&[&format!("A{i}.dng"), &format!("X{i}.dng")]);
    }
    card.merge(&[]);
    assert_eq!(card.written(), ["A0-HDR.dng"]);
    assert_eq!(card.app.get_status(), "merged 3 frames into A0-HDR.dng");
    assert_eq!(card.jobs()[0][0], "Merge 3 frames to HDR");
    card.done();
}

/// Loose frames that are two brackets and one more: a merge a bracket, and
/// the one left out said as the run starts.
#[test]
fn a_frame_beside_two_brackets_is_skipped_and_said() {
    let mut shots = THREE[..6].to_vec();
    shots.push(("E0.dng", 1, 5));
    let card = Card::of("merge-brackets-stray", &shots);
    card.merge(&[]);
    assert_eq!(card.written(), ["A0-HDR.dng", "B0-HDR.dng"]);
    assert_eq!(
        crate::testing::toast(&card.app),
        "2 brackets to merge; 1 of the selected frames skipped"
    );
    card.done();
}

/// What says a bracket is merged is our merge's own tag, not a file's name:
/// another program's `A0-HDR.dng` in the stack keeps nothing from being
/// merged, ours does whether the frames are stacked or not, and once ours
/// is deleted the bracket is merged again.
#[test]
fn a_merge_is_known_by_its_tag_and_not_its_name() {
    let mut shots = THREE[..6].to_vec();
    shots.push(("A0-HDR.dng", 1, 1));
    let mut card = Card::of("merge-brackets-tag", &shots);
    let conn = rusqlite::Connection::open(card.dir.join("index").join("library.sqlite")).unwrap();
    let set = conn
        .execute(
            "UPDATE files SET mosaic = 'none' WHERE name = 'A0-HDR.dng'",
            [],
        )
        .unwrap();
    assert_eq!(set, 1);
    drop(conn);
    card.stack(&["A0.dng", "A1.dng", "A2.dng", "A0-HDR.dng"]);
    card.stack(&["B0.dng", "B1.dng", "B2.dng"]);
    card.merge(&[]);
    let both = ["A0-HDR-1.dng", "A0-HDR.dng", "B0-HDR.dng"];
    assert_eq!(card.written(), both);

    // Before the index has them, and after, in stacks and out.
    let refused = "not merged: no bracket to merge among the selected frames";
    card.merge(&[]);
    assert_eq!(card.app.get_status(), refused);
    card.writer
        .index_tree(card.shoot.parent().unwrap(), &mut |_| {})
        .unwrap();
    card.unstack();
    card.list();
    card.merge(&["A0.dng", "A1.dng", "A2.dng", "B0.dng", "B1.dng", "B2.dng"]);
    assert_eq!(card.app.get_status(), refused);
    assert_eq!(card.written(), both);

    std::fs::remove_file(card.shoot.join("B0-HDR.dng")).unwrap();
    card.writer
        .index_tree(card.shoot.parent().unwrap(), &mut |_| {})
        .unwrap();
    card.list();
    card.merge(&["A0.dng", "A1.dng", "A2.dng", "B0.dng", "B1.dng", "B2.dng"]);
    assert_eq!(card.app.get_status(), "merged 3 frames into B0-HDR.dng");
    assert_eq!(card.written(), both);
    card.done();
}

/// The same selection asked again while its run is going: no bracket is
/// merged twice, and what was asked goes on.
#[test]
fn a_run_asked_again_before_its_end_makes_no_second_copies() {
    let card = Card::of("merge-brackets-twice", &THREE);
    for s in ["A", "B", "C"] {
        let names = [0, 1, 2].map(|i| format!("{s}{i}.dng"));
        card.stack(&names.each_ref().map(String::as_str));
    }
    let (state, app) = (Rc::downgrade(&card.state), card.app.as_weak());
    let worker = Rc::downgrade(&card.worker);
    let mut again = false;
    hear(move |_| {
        if !std::mem::replace(&mut again, true) {
            let (state, app) = (state.upgrade().unwrap(), app.unwrap());
            let worker = worker.upgrade().unwrap();
            super::super::ask(&mut state.borrow_mut(), &app, &worker, Kind::Hdr, false);
            assert_eq!(
                app.get_status(),
                "not merged: no bracket to merge among the selected frames"
            );
        }
    });
    card.merge(&[]);
    assert_eq!(card.app.get_status(), "merged 3 of 3 brackets");
    assert_eq!(card.written(), ["A0-HDR.dng", "B0-HDR.dng", "C0-HDR.dng"]);
    assert_eq!(card.jobs().len(), 1);
    card.done();
}

/// A closed stack stands for all it keeps, a frame the list does not show
/// too: a search that leaves a frame out leaves it in the merge.
#[test]
fn a_closed_stack_brings_the_frames_a_search_hides() {
    let card = Card::of("merge-brackets-hidden", &THREE[..6]);
    card.stack(&["A1.dng", "A0.dng", "A2.dng"]);
    card.stack(&["B1.dng", "B0.dng", "B2.dng"]);
    let hidden = card.shoot.join("A2.dng");
    {
        let mut st = card.state.borrow_mut();
        let mut all = listed(&st);
        let f = st.file_by_path(&hidden).unwrap();
        let has = |l: &Listed| l.members.iter().position(|m| m.file == f);
        let a = all.iter_mut().find(|l| has(l).is_some()).unwrap();
        let at = has(a).unwrap();
        a.members.remove(at);
        a.refs.remove(at);
        let c = st.own_cell(a.members[0].file).unwrap();
        let group = closed(&st, a, c, true);
        let names: Vec<String> = group.frames.iter().map(|f| file_name(&f.path)).collect();
        assert_eq!(names, ["A1.dng", "A0.dng", "A2.dng"]);
        st.current = None;
    }
    card.done();
}

/// The frame on screen after a run: the top of the stack it was the top
/// of, the merge once the index has it.
#[test]
fn the_merge_takes_its_tops_place_on_screen() {
    let mut card = Card::of("merge-brackets-screen", &THREE);
    for s in ["A", "B", "C"] {
        let names = [1, 0, 2].map(|i| format!("{s}{i}.dng"));
        card.stack(&names.each_ref().map(String::as_str));
    }
    let on_screen = |card: &Card| {
        let st = card.state.borrow();
        file_name(st.path_at(st.current.unwrap()).unwrap())
    };
    card.merge(&[]);
    assert_eq!(on_screen(&card), "A1.dng");
    card.writer
        .index_tree(card.shoot.parent().unwrap(), &mut |_| {})
        .unwrap();
    crate::roots::refresh_view(&card.state, &card.app, &card.worker);
    land_sent(&card.state, &card.app, &card.worker);
    assert_eq!(on_screen(&card), "A1-HDR.dng");
    assert_eq!(card.app.get_thumbs().row_count(), 3, "still closed");
    card.done();
}

const A_AND_B: [&str; 6] = ["A0.dng", "A1.dng", "A2.dng", "B0.dng", "B1.dng", "B2.dng"];

/// The menus name the brackets, and offer them as one picture, only where
/// the selection is two or more: not over one bracket, one and a stray
/// frame, or stacks that are no bracket's.
#[test]
fn one_merge_is_offered_only_over_several_brackets() {
    let mut shots = THREE.to_vec();
    shots.extend([("D0.dng", 1, 4), ("D1.dng", 1, 4)]);
    let card = Card::of("merge-one-offered", &shots);
    assert_eq!(card.offered(&["A0.dng"]), 0);
    assert_eq!(card.offered(&A_AND_B[..3]), 0);
    assert_eq!(card.offered(&A_AND_B[..4]), 0);
    assert_eq!(card.offered(&A_AND_B), 2);
    assert_eq!(card.offered(&[]), 3);
    assert_eq!(card.offered(&A_AND_B[..2]), 0, "gone with the selection");

    card.stack(&["A1.dng", "A0.dng", "A2.dng"]);
    card.stack(&["B1.dng", "B0.dng", "B2.dng"]);
    card.stack(&["D0.dng", "D1.dng"]);
    assert_eq!(card.offered(&["A1.dng", "B1.dng"]), 2);
    assert_eq!(card.offered(&["A1.dng", "B1.dng", "D0.dng"]), 2);
    assert_eq!(
        card.offered(&["A1.dng", "D0.dng"]),
        1,
        "one, and no second item"
    );
    assert_eq!(card.offered(&["A1.dng"]), 0);
    card.done();
}

/// The frame menu opened over the grid's first frame.
fn open_frame_menu(app: &App) {
    crate::testing::settle(app);
    let cell = crate::testing::keyed(app, "GridSheet::cell", 0)
        .and_then(|c| c.query_descendants().match_id("GridSheet::ct").find_first())
        .unwrap();
    let (at, size) = (cell.absolute_position(), cell.size());
    crate::testing::click_with(
        app,
        slint::platform::PointerEventButton::Right,
        at.x + size.width / 2.0,
        at.y + size.height / 2.0,
    );
}

/// The frame menu's merges to HDR, as it reads.
fn frame_menu_hdrs(app: &App) -> Vec<String> {
    let entries = crate::testing::menu_entries(app);
    let said = entries.iter().filter_map(|e| e.accessible_label());
    said.map(|l| l.to_string())
        .filter(|l| l.ends_with("HDR"))
        .collect()
}

/// Both menus as they are drawn: two items over two brackets, the one
/// picture's right under the brackets'. Over one bracket the frame menu
/// has the one item as ever, and the bar keeps the second, off.
#[test]
fn both_menus_show_the_same_two_items() {
    use slint::platform::{Key, PointerEventButton};

    let card = Card::of("merge-one-menus", &THREE[..6]);
    let app = &card.app;
    app.set_menu_bar_drawn(true);
    app.set_menu_bar_shown(true);
    let one = crate::i18n::text("Merge to HDR");
    let two = [
        tr!("Merge {n} bracket to HDR" | "Merge {n} brackets to HDR" % 2),
        crate::i18n::text("Merge to one HDR"),
    ];
    let hdr = |l: &String| *l == one || two.contains(l);
    let frame_menu = || -> Vec<String> {
        open_frame_menu(app);
        let said = frame_menu_hdrs(app);
        crate::testing::press(app, Key::Escape);
        crate::testing::settle(app);
        said
    };
    let texts = || {
        slint::platform::update_timers_and_animations();
        i_slint_backend_testing::ElementHandle::find_by_element_type_name(app, "Text")
            .filter(|e| e.size().width > 0.0)
            .collect::<Vec<_>>()
    };
    let click = |words: &str| {
        let e = texts()
            .into_iter()
            .find(|e| e.accessible_label().is_some_and(|l| l == words));
        e.unwrap_or_else(|| panic!("no {words:?} drawn"))
            .mock_single_click(PointerEventButton::Left);
    };
    let menu_bar = || -> Vec<String> {
        // On screen as the bar knows it, which needs a frame open.
        app.set_selected(0);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(150));
        app.invoke_bar_facts_asked();
        click(&tr!("menu" => "Frame"));
        click(&crate::i18n::text("Merge"));
        let mut rows = texts();
        rows.sort_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y));
        let said = rows.iter().filter_map(|e| e.accessible_label());
        let said = said.map(|l| l.to_string()).filter(hdr).collect();
        crate::testing::press(app, Key::Escape);
        crate::testing::press(app, Key::Escape);
        crate::testing::settle(app);
        said
    };

    card.select(&A_AND_B);
    assert_eq!(frame_menu(), two);
    assert_eq!(menu_bar(), two);
    card.select(&A_AND_B[..3]);
    assert_eq!(frame_menu(), [one.as_str()]);
    assert_eq!(menu_bar(), [one.as_str(), two[1].as_str()]);

    let asked = Rc::new(std::cell::Cell::new(0));
    let a = asked.clone();
    app.on_merge_one_hdr(move || a.set(a.get() + 1));
    for (names, times) in [(&A_AND_B[..3], 0), (&A_AND_B[..], 1)] {
        card.select(names);
        app.set_selected(0);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(150));
        app.invoke_bar_facts_asked();
        click(&tr!("menu" => "Frame"));
        click(&crate::i18n::text("Merge"));
        click(&two[1]);
        assert_eq!(asked.get(), times);
        crate::testing::press(app, Key::Escape);
        crate::testing::press(app, Key::Escape);
        crate::testing::settle(app);
    }
    card.done();
}

/// A look still being made when the selection moves on says nothing of the
/// new one, and only the last selection waits its turn after it.
#[test]
fn a_look_overtaken_says_nothing() {
    let card = Card::of("merge-one-late", &THREE);
    HELD.with(|h| *h.borrow_mut() = Some(Vec::new()));
    let ask = |names: &[&str]| {
        card.select(names);
        card.app.invoke_bar_facts_asked();
    };
    ask(&A_AND_B);
    ask(&[]);
    ask(&A_AND_B[..4]);
    let land = || {
        let (key, search) = HELD.with(|h| {
            let mut h = h.borrow_mut();
            let held = h.as_mut().unwrap();
            assert_eq!(held.len(), 1, "one look at a time");
            held.remove(0)
        });
        let found = search.run();
        looked(&mut card.state.borrow_mut(), &card.app, key, &search, found);
        card.app.get_menu_brackets()
    };
    assert_eq!(land(), 0, "of a selection gone");
    ask(&A_AND_B);
    assert_eq!(land(), 0, "one bracket and a frame, and gone too");
    assert_eq!(land(), 2);
    // Left and come back to: the look stopped halfway does not count.
    ask(&[]);
    ask(&A_AND_B);
    ask(&[]);
    assert_eq!(land(), 0);
    assert_eq!(land(), 3);
    HELD.with(|h| assert!(h.borrow_mut().take().unwrap().is_empty()));
    card.done();
}

/// A look that lands with the frame menu open leaves its rows where they
/// are, and the next opening has what it found, with no second look.
#[test]
fn an_open_frame_menu_keeps_its_rows() {
    let card = Card::of("merge-one-open-menu", &THREE[..6]);
    let app = &card.app;
    HELD.with(|h| *h.borrow_mut() = Some(Vec::new()));
    card.select(&A_AND_B);
    open_frame_menu(app);
    let one = [crate::i18n::text("Merge to HDR")];
    assert_eq!(frame_menu_hdrs(app), one);
    let (key, search) = HELD.with(|h| h.borrow_mut().as_mut().unwrap().remove(0));
    let found = search.run();
    looked(&mut card.state.borrow_mut(), app, key, &search, found);
    assert_eq!(app.get_menu_brackets(), 2);
    crate::testing::settle(app);
    assert_eq!(frame_menu_hdrs(app), one);
    crate::testing::press(app, slint::platform::Key::Escape);
    open_frame_menu(app);
    assert_eq!(frame_menu_hdrs(app).len(), 2);
    HELD.with(|h| assert!(h.borrow_mut().take().unwrap().is_empty()));
    card.done();
}

/// A merge made before is no frame of the one merge where the frames are
/// not taken by their stacks either: the one open stack all selected.
#[test]
fn one_merge_leaves_out_a_merge_among_the_frames() {
    let mut card = Card::of("merge-one-again", &THREE[..6]);
    card.merge_one(&[]);
    card.index();
    card.open(true);
    card.merge_one(&[]);
    assert_eq!(card.app.get_status(), "merged 6 frames into A0-HDR-1.dng");
    assert_eq!(card.made_from("A0-HDR-1.dng"), A_AND_B);
    card.done();
}

/// The brackets' stacks made one by the merge are put back by one Undo,
/// the merge left as a file of no stack.
#[test]
fn an_undo_gives_the_stacks_back() {
    let card = Card::of("merge-one-undo", &THREE[..6]);
    card.stack(&["A0.dng", "A1.dng", "A2.dng"]);
    card.stack(&["B0.dng", "B1.dng", "B2.dng"]);
    let two = card.stacks();
    card.merge_one(&[]);
    assert_eq!(card.stacks().len(), 1);
    card.app.invoke_undo();
    assert_eq!(card.stacks(), two);
    assert_eq!(card.written(), ["A0-HDR.dng"]);
    card.done();
}

/// Two brackets of no stack asked as one picture are one merge of all six,
/// which is neither bracket's: asked by the bracket after, each is made.
/// And with both made, the one picture still is.
#[test]
fn one_merge_and_the_brackets_merges_do_not_stand_for_each_other() {
    let mut card = Card::of("merge-one-loose", &THREE[..6]);
    card.merge_one(&[]);
    assert_eq!(card.app.get_status(), "merged 6 frames into A0-HDR.dng");
    assert_eq!(card.jobs()[0][0], "Merge 6 frames to HDR");
    assert_eq!(card.written(), ["A0-HDR.dng"]);
    assert_eq!(card.made_from("A0-HDR.dng"), A_AND_B);
    let mut all = vec!["A0-HDR.dng"];
    all.extend(A_AND_B);
    assert_eq!(card.stacks(), [all]);

    // Its stack opened: every frame of it selected, the merge too.
    card.index();
    card.open(true);
    assert_eq!(card.offered(&[]), 2);
    card.merge(&[]);
    assert_eq!(card.app.get_status(), "merged 2 of 2 brackets");
    let three = ["A0-HDR-1.dng", "A0-HDR.dng", "B0-HDR.dng"];
    assert_eq!(card.written(), three);
    assert_eq!(card.made_from("A0-HDR-1.dng"), A_AND_B[..3]);
    assert_eq!(card.made_from("B0-HDR.dng"), A_AND_B[3..]);

    // The brackets' own merges, on top of their stacks, keep neither the
    // offer nor the one merge from being made, and are no frames of it.
    card.index();
    card.open(false);
    let tops = ["A0-HDR-1.dng", "B0-HDR.dng"];
    assert_eq!(card.offered(&tops), 2);
    card.merge_one(&tops);
    assert_eq!(card.app.get_status(), "merged 6 frames into A0-HDR-2.dng");
    assert_eq!(card.made_from("A0-HDR-2.dng"), A_AND_B);
    card.done();
}

/// Closed stacks give all their frames to the one merge, one that is no
/// bracket's too, and the open ones the frames selected; it goes on top of
/// one stack of them.
#[test]
fn one_merge_takes_every_frame_of_a_closed_stack() {
    let mut shots = THREE.to_vec();
    shots.extend([("D0.dng", 1, 4), ("D1.dng", 1, 4)]);
    let card = Card::of("merge-one-stacks", &shots);
    card.stack(&["A1.dng", "A0.dng", "A2.dng"]);
    card.stack(&["B1.dng", "B0.dng", "B2.dng"]);
    card.stack(&["C1.dng", "C0.dng", "C2.dng"]);
    card.stack(&["D0.dng", "D1.dng"]);
    {
        let mut st = card.state.borrow_mut();
        let c = st
            .views
            .stacks
            .list
            .iter()
            .find(|s| s.refs[0].hint.ends_with("C1.dng"));
        let id = c.unwrap().id.clone();
        st.views.stacks.set_open(&id, true);
        crate::panel::stacks::settle(&mut st, &card.app, &card.worker);
    }
    card.merge_one(&["A1.dng", "B1.dng", "C0.dng", "D0.dng"]);
    assert_eq!(card.app.get_status(), "merged 9 frames into A1-HDR.dng");
    let nine = [&A_AND_B[..], &["C0.dng", "D0.dng", "D1.dng"]].concat();
    assert_eq!(card.made_from("A1-HDR.dng"), nine);
    assert_eq!(card.written(), ["A1-HDR.dng"]);
    let stacks = card.stacks();
    assert_eq!(
        stacks[0],
        [
            "A1-HDR.dng",
            "A1.dng",
            "A0.dng",
            "A2.dng",
            "B1.dng",
            "B0.dng",
            "B2.dng",
            "C0.dng",
            "D0.dng",
            "D1.dng"
        ]
    );
    assert_eq!(stacks[1..], [["C1.dng", "C2.dng"]]);
    card.done();
}

/// The one merge asks for the memory of all its frames, and refused it says
/// why as any merge does, writes nothing, and leaves the stacks.
#[test]
fn one_merge_refused_its_memory_says_why() {
    let card = Card::of("merge-one-memory", &THREE[..6]);
    card.stack(&["A0.dng", "A1.dng", "A2.dng"]);
    card.stack(&["B0.dng", "B1.dng", "B2.dng"]);
    let lent = lend(&[0]);
    card.merge_one(&[]);
    assert_eq!(lent.lock().unwrap().asked, [0]);
    let said = card.app.get_status();
    assert!(
        said.starts_with("not merged: these frames need about "),
        "{said}"
    );
    assert!(card.written().is_empty());
    assert_eq!(
        card.stacks(),
        [A_AND_B[..3].to_vec(), A_AND_B[3..].to_vec()]
    );
    card.done();
}
