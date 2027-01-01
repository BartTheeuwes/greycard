use super::*;
use crate::roots::land_sent;
use crate::testing::{scratch_dir, state_for, window};
use slint::Model;
use std::path::Path;

/// A folder of one frame.
fn shoot(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("x.tif"), b"").unwrap();
    dir.to_path_buf()
}

fn open_dir(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, dir: &Path) {
    crate::panel::browser::open_folder(state, app, worker, dir);
    land_sent(state, app, worker);
}

fn press(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, back: bool) {
    app.invoke_visit(back);
    land_sent(state, app, worker);
}

fn open_now(state: &Rc<Shared>) -> Option<PathBuf> {
    state.borrow().views.recent.open.clone()
}

fn folder(name: &str) -> Place {
    Place::Folder(PathBuf::from(name))
}

/// A folder on a stack, left with no frame current.
fn stop(name: &str) -> Stop {
    Stop {
        place: folder(name),
        screen: Screen::default(),
        frame: None,
        compared: Compared::Chosen,
    }
}

fn places(stack: &VecDeque<Stop>) -> Vec<Place> {
    stack.iter().map(|s| s.place.clone()).collect()
}

/// A mouse button pressed and let go at `at`, as the window has it.
fn side_button(app: &App, at: slint::LogicalPosition, button: slint::platform::PointerEventButton) {
    use slint::platform::WindowEvent;
    for event in [
        WindowEvent::PointerMoved { position: at },
        WindowEvent::PointerPressed {
            position: at,
            button,
        },
        WindowEvent::PointerReleased {
            position: at,
            button,
        },
    ] {
        app.window().dispatch_event(event);
    }
}

/// A subfolder opened from its tile in the grid: back (the mouse's
/// own button, pressed over the other tile) lands on the folder it
/// was opened from, forward on the subfolder again, and a new open
/// from the folder clears the way forward.
#[test]
fn back_returns_to_the_folder_a_tile_was_opened_from() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::PointerEventButton;
    let dir = scratch_dir("visited-tiles");
    let a = shoot(&dir.join("a"));
    let b = shoot(&a.join("b"));
    let c = shoot(&a.join("c"));
    let app = window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, Vec::new());
    open_dir(&state, &app, &worker, &a);
    app.set_grid_open(true);
    land_sent(&state, &app, &worker);
    assert_eq!(app.get_grid_tiles().row_count(), 2, "b and c as tiles");

    app.invoke_grid_tile_picked(0);
    land_sent(&state, &app, &worker);
    assert_eq!(open_now(&state), Some(b.clone()));
    assert_eq!(app.get_grid_tiles().row_count(), 0, "b has no folders");

    // The back button over a cell of b's.
    slint::platform::update_timers_and_animations();
    let cell = ElementHandle::find_by_element_id(&app, "GridSheet::ct")
        .next()
        .expect("a cell on the sheet");
    let (at, size) = (cell.absolute_position(), cell.size());
    let middle = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    side_button(&app, middle, PointerEventButton::Back);
    land_sent(&state, &app, &worker);
    assert_eq!(open_now(&state), Some(a.clone()), "back to the folder");
    land_sent(&state, &app, &worker);

    // The forward button over c's tile in a: b again, not c.
    slint::platform::update_timers_and_animations();
    let tile = crate::testing::keyed(&app, "GridSheet::folder-tile", "c").expect("c's tile");
    let (at, size) = (tile.absolute_position(), tile.size());
    let middle = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    side_button(&app, middle, PointerEventButton::Forward);
    land_sent(&state, &app, &worker);
    assert_eq!(open_now(&state), Some(b.clone()), "forward again");
    press(&state, &app, &worker, false);
    assert_eq!(open_now(&state), Some(b.clone()), "nothing further on");

    press(&state, &app, &worker, true);
    land_sent(&state, &app, &worker);
    app.invoke_grid_tile_picked(1);
    land_sent(&state, &app, &worker);
    assert_eq!(open_now(&state), Some(c.clone()));
    press(&state, &app, &worker, false);
    assert_eq!(open_now(&state), Some(c.clone()), "forward cleared");
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(a.clone()));
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(a.clone()), "nothing before");
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// Alt+← and Alt+→ in the grid go back and forward as the side
/// buttons do.
#[test]
fn alt_and_the_arrows_go_back_and_forward() {
    use slint::platform::{Key, WindowEvent};
    let alt = |app: &App, key: Key| {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Alt.into(),
        });
        crate::testing::press(app, key);
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Alt.into(),
        });
    };
    let dir = scratch_dir("visited-alt");
    let a = shoot(&dir.join("a"));
    let b = shoot(&dir.join("b"));
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    open_dir(&state, &app, &worker, &a);
    open_dir(&state, &app, &worker, &b);
    app.set_grid_open(true);
    land_sent(&state, &app, &worker);
    alt(&app, Key::LeftArrow);
    land_sent(&state, &app, &worker);
    assert_eq!(open_now(&state), Some(a.clone()), "back");
    alt(&app, Key::RightArrow);
    land_sent(&state, &app, &worker);
    assert_eq!(open_now(&state), Some(b.clone()), "forward");
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// In the lightbox the side buttons ask for the folders too, and
/// step no frame.
#[test]
fn the_lightbox_goes_back_and_forward_too() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::PointerEventButton;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = state_for(&app, crate::testing::folder(3));
    let visits = Rc::new(std::cell::RefCell::new(Vec::new()));
    let asked = visits.clone();
    app.on_visit(move |back| asked.borrow_mut().push(back));
    let steps = Rc::new(std::cell::Cell::new(0));
    let stepped = steps.clone();
    app.on_grid_step(move |_, _, _, _| stepped.set(stepped.get() + 1));
    app.set_grid_open(true);
    app.set_lightbox(true);
    app.invoke_grid_range(0.0, 773.0, 8, 0.0);
    slint::platform::update_timers_and_animations();
    let cell = ElementHandle::find_by_element_id(&app, "GridSheet::ct")
        .next()
        .expect("a cell on the sheet");
    let (at, size) = (cell.absolute_position(), cell.size());
    let middle = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    side_button(&app, middle, PointerEventButton::Back);
    side_button(&app, middle, PointerEventButton::Forward);
    assert_eq!(*visits.borrow(), [true, false]);
    assert_eq!(steps.get(), 0);
}

/// A folder gone since it was visited is dropped; one not answering
/// is passed over and kept, there to go to once it answers.
#[test]
fn a_folder_gone_is_dropped_and_one_not_answering_kept() {
    let dir = scratch_dir("visited-gone");
    let (a, b, c, d) = (
        shoot(&dir.join("a")),
        shoot(&dir.join("b")),
        shoot(&dir.join("c")),
        shoot(&dir.join("d")),
    );
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    for f in [&a, &b, &c, &d] {
        open_dir(&state, &app, &worker, f);
    }
    crate::testing::remove_dir_retry(&c);
    crate::roots::tests::NOT_ANSWERING.with(|n| n.borrow_mut().push(b.clone()));
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(a.clone()), "c gone, b silent");
    crate::roots::tests::NOT_ANSWERING.with(|n| n.borrow_mut().clear());
    press(&state, &app, &worker, false);
    assert_eq!(open_now(&state), Some(b.clone()), "b kept");
    press(&state, &app, &worker, false);
    assert_eq!(open_now(&state), Some(d.clone()), "c dropped");
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A tree's folder, the root's own view, and the folder opened
/// from the disk are one place: the switch makes no history.
#[test]
fn a_folder_is_one_place_however_it_is_listed() {
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let r = PathBuf::from("/r");
    let mut st = state.borrow_mut();
    let mut seen = Vec::new();
    for view in [
        View::Branch {
            root: r.clone(),
            folder: r.clone(),
            deep: false,
        },
        View::Roots(Some(r.clone())),
        View::Folder,
    ] {
        st.views.view = view;
        st.views.recent.open = Some(r.clone());
        seen.push(place_of(&st));
    }
    assert_eq!(seen, vec![Some(Place::Folder(r)); 3]);
    st.views.view = View::Queue;
    assert_eq!(place_of(&st), None);
}

/// The stacks as a browser has them: a place asked for moves them
/// only when it lands, several steps at once moving every place
/// passed over.
#[test]
fn the_stacks_move_when_the_place_asked_for_lands() {
    let mut v = Visited::default();
    for p in ["a", "b", "c", "d"] {
        v.landed(Some(folder(p)), None);
    }
    v.landed(Some(folder("d")), None);
    assert_eq!(places(&v.back), [folder("a"), folder("b"), folder("c")]);
    // Back three, b found gone on the way.
    v.asked = Some(Asked {
        dir: Direction::Back,
        at: 2,
        gone: vec![1],
        to: folder("a"),
    });
    v.landed(Some(folder("a")), None);
    assert!(v.back.is_empty());
    assert_eq!(
        places(&v.forward),
        [folder("d"), folder("c")],
        "c next forward"
    );
    assert_eq!(v.here, Some(folder("a")));
}

/// A stack put back by an undo has an id of its own: the places that
/// compared it find it by that one, and no other is touched.
#[test]
fn a_stack_put_back_is_found_by_the_places_that_compared_it() {
    let stop = |id: &str| Stop {
        place: folder("a"),
        screen: GRID,
        frame: None,
        compared: Compared::Stack(id.into()),
    };
    let mut v = Visited {
        back: [stop("old"), stop("other")].into(),
        forward: [stop("old")].into(),
        compared: Compared::Stack("old".into()),
        ..Visited::default()
    };
    v.renamed(&[("old".to_string(), "new".to_string())].into());
    assert_eq!(v.back, [stop("new"), stop("other")]);
    assert_eq!(v.forward, [stop("new")]);
    assert_eq!(v.compared, Compared::Stack("new".into()));
}

/// A press superseded by another open before its place lands: the
/// place asked for never shown is not history, and the one shown is.
#[test]
fn a_superseded_ask_leaves_what_was_shown() {
    let mut v = Visited::default();
    v.landed(Some(folder("a")), None);
    v.landed(Some(folder("b")), None);
    v.asked = Some(Asked {
        dir: Direction::Back,
        at: 0,
        gone: Vec::new(),
        to: folder("a"),
    });
    v.landed(Some(folder("c")), None);
    assert_eq!(places(&v.back), [folder("a"), folder("b")]);
    assert!(v.forward.is_empty());
    assert!(v.asked.is_none());
}

/// A press whose place opened to nothing (a folder emptied): the
/// history still has what is on screen, and the next press goes
/// past the place asked for, not to it again.
#[test]
fn a_failed_ask_leaves_the_history_and_the_next_press_goes_past_it() {
    let dir = scratch_dir("visited-empty");
    let (a, b, c) = (
        shoot(&dir.join("a")),
        shoot(&dir.join("b")),
        shoot(&dir.join("c")),
    );
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    for f in [&a, &b, &c] {
        open_dir(&state, &app, &worker, f);
    }
    std::fs::remove_file(b.join("x.tif")).unwrap();
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(c.clone()), "b opened to nothing");
    assert_eq!(
        state.borrow().views.visited.here,
        Some(Place::Folder(c.clone()))
    );
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(a.clone()), "past b");
    assert_eq!(
        places(&state.borrow().views.visited.forward),
        [Place::Folder(c.clone()), Place::Folder(b.clone())]
    );
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The export queue is no place: entering and leaving it leaves the
/// history as it was.
#[test]
fn the_queue_leaves_the_history_be() {
    let mut v = Visited::default();
    v.landed(Some(folder("a")), None);
    v.landed(Some(folder("b")), None);
    v.forward.push_back(stop("c"));
    v.landed(None, None);
    v.landed(Some(folder("b")), None);
    assert_eq!(places(&v.back), [folder("a")]);
    assert_eq!(places(&v.forward), [folder("c")]);
    assert_eq!(v.here, Some(folder("b")));
}

/// A look that comes back after another list opened is dropped:
/// nothing opened, nothing asked.
#[test]
fn a_look_after_another_open_is_dropped() {
    let dir = scratch_dir("visited-late");
    let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    open_dir(&state, &app, &worker, &a);
    open_dir(&state, &app, &worker, &b);
    let press = {
        let mut st = state.borrow_mut();
        st.views.visited.looking = true;
        Press {
            dir: Direction::Back,
            generation: st.views.view_generation - 1,
            stack: st.views.visited.back.clone(),
            start: 0,
            gone: Vec::new(),
        }
    };
    arrive(&state, &app, &worker, press, &[Answer::There]);
    assert_eq!(crate::roots::sent_reads(), 0, "nothing opened");
    let st = state.borrow();
    assert!(!st.views.visited.looking);
    assert!(st.views.visited.asked.is_none());
    assert_eq!(places(&st.views.visited.back), [Place::Folder(a.clone())]);
    drop(st);
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A second press before the first's place lands, finding nothing
/// further (the next place on a share not answering), leaves the
/// first's ask be: its place lands as the back step.
#[test]
fn a_second_press_finding_nothing_keeps_the_first() {
    let dir = scratch_dir("visited-second");
    let (x, a, b) = (
        shoot(&dir.join("x")),
        shoot(&dir.join("a")),
        shoot(&dir.join("b")),
    );
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    for f in [&x, &a, &b] {
        open_dir(&state, &app, &worker, f);
    }
    crate::roots::tests::NOT_ANSWERING.with(|n| n.borrow_mut().push(x.clone()));
    app.invoke_visit(true);
    app.invoke_visit(true);
    land_sent(&state, &app, &worker);
    crate::roots::tests::NOT_ANSWERING.with(|n| n.borrow_mut().clear());
    assert_eq!(open_now(&state), Some(a.clone()));
    {
        let st = state.borrow();
        assert_eq!(places(&st.views.visited.back), [Place::Folder(x.clone())]);
        assert_eq!(
            places(&st.views.visited.forward),
            [Place::Folder(b.clone())]
        );
    }
    press(&state, &app, &worker, false);
    assert_eq!(open_now(&state), Some(b.clone()), "forward to b kept");
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// An open by hand of the place a failed press asked for is a new
/// open, not the press's back step.
#[test]
fn an_open_by_hand_lets_go_of_the_ask() {
    let dir = scratch_dir("visited-hand");
    let (a, b, c) = (
        shoot(&dir.join("a")),
        shoot(&dir.join("b")),
        shoot(&dir.join("c")),
    );
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    for f in [&a, &b, &c] {
        open_dir(&state, &app, &worker, f);
    }
    std::fs::remove_file(b.join("x.tif")).unwrap();
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(c.clone()), "b opened to nothing");
    shoot(&b);
    open_dir(&state, &app, &worker, &b);
    let st = state.borrow();
    assert_eq!(
        places(&st.views.visited.back),
        [a, b.clone(), c].map(Place::Folder)
    );
    assert!(st.views.visited.forward.is_empty());
    assert_eq!(st.views.visited.here, Some(Place::Folder(b)));
    drop(st);
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// Two presses out, the first's place landing late: the stacks move
/// for it, and the second's ask stays, nearer by what was taken.
#[test]
fn a_first_press_landing_late_keeps_the_second() {
    let mut v = Visited::default();
    for p in ["a", "b", "c", "d"] {
        v.landed(Some(folder(p)), None);
    }
    v.asked = Some(Asked {
        dir: Direction::Back,
        at: 1,
        gone: Vec::new(),
        to: folder("b"),
    });
    v.landed(Some(folder("c")), None);
    assert_eq!(places(&v.back), [folder("a"), folder("b")]);
    assert_eq!(places(&v.forward), [folder("d")]);
    let asked = v.asked.clone().expect("the second press still out");
    assert_eq!((asked.at, asked.to.clone()), (0, folder("b")));
    v.landed(Some(folder("b")), None);
    assert_eq!(places(&v.back), [folder("a")]);
    assert_eq!(places(&v.forward), [folder("d"), folder("c")]);
}

/// Places gone taken off from the farthest, so the nearer keep
/// their depth.
#[test]
fn places_gone_are_dropped_from_the_farthest() {
    let mut v = Visited {
        back: VecDeque::from(["a", "b", "c", "d"].map(stop)),
        ..Visited::default()
    };
    v.drop_gone(Direction::Back, &[0, 2]);
    assert_eq!(places(&v.back), [folder("a"), folder("c")]);
}

/// The walk stops at the first place there, looking no further, and
/// stops at its last look rather than passing places it has not
/// looked at.
#[test]
fn the_walk_stops_at_the_first_there_and_at_its_reach() {
    let dir = scratch_dir("visited-walk");
    let here = shoot(&dir.join("here"));
    crate::roots::tests::NOT_ANSWERING.with(|n| n.borrow_mut().push(dir.join("silent")));
    let answers = answer(&[Check::Look(here), Check::Look(dir.join("silent"))]);
    assert_eq!(answers, [Answer::There]);
    crate::roots::tests::NOT_ANSWERING.with(|n| n.borrow_mut().clear());
    let mut checks: Vec<Check> = (0..LOOKS)
        .map(|i| Check::Look(dir.join(format!("gone{i}"))))
        .collect();
    checks.push(Check::There);
    let answers = answer(&checks);
    assert_eq!(answers.len(), LOOKS);
    assert!(answers.iter().all(|a| *a == Answer::Gone("not there")));
    crate::testing::remove_dir_retry(&dir);
}

fn left(place: &str, frame: Option<&str>) -> Stop {
    Stop {
        place: folder(place),
        screen: Screen::default(),
        frame: frame.map(PathBuf::from),
        compared: Compared::Chosen,
    }
}

fn file(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(name))
}

/// A place goes on the back stack with the frame current when it
/// was left, or none; back gives the place left to the forward
/// stack with its own frame, the places passed over keeping theirs.
#[test]
fn a_place_keeps_the_frame_it_was_left_on() {
    let mut v = Visited::default();
    v.landed(Some(folder("a")), file("a/1"));
    v.landed(Some(folder("b")), file("a/3"));
    v.landed(Some(folder("c")), None);
    v.landed(Some(folder("d")), file("c/2"));
    assert_eq!(
        v.back,
        [
            left("a", Some("a/3")),
            left("b", None),
            left("c", Some("c/2"))
        ]
    );
    // Back two, from d on d/5.
    v.asked = Some(Asked {
        dir: Direction::Back,
        at: 1,
        gone: Vec::new(),
        to: folder("b"),
    });
    v.landed(Some(folder("b")), file("d/5"));
    assert_eq!(v.back, [left("a", Some("a/3"))]);
    assert_eq!(
        v.forward,
        [left("d", Some("d/5")), left("c", Some("c/2"))],
        "c keeps its frame, d has the one it was left on"
    );
    // Forward one, from b on b/4.
    v.asked = Some(Asked {
        dir: Direction::Forward,
        at: 0,
        gone: Vec::new(),
        to: folder("c"),
    });
    v.landed(Some(folder("c")), file("b/4"));
    assert_eq!(v.back, [left("a", Some("a/3")), left("b", Some("b/4"))]);
    assert_eq!(v.forward, [left("d", Some("d/5"))]);
}

/// The export queue's frame is not the place's: a place left from
/// over the queue keeps none, one read again keeps its own.
#[test]
fn the_queue_s_frame_is_not_the_place_s() {
    let mut v = Visited::default();
    v.landed(Some(folder("a")), None);
    v.landed(None, file("a/2"));
    v.landed(Some(folder("b")), file("q/1"));
    assert_eq!(v.back, [left("a", None)]);
    v.landed(None, file("b/1"));
    v.landed(Some(folder("b")), file("q/1"));
    v.landed(Some(folder("c")), file("b/2"));
    assert_eq!(v.back, [left("a", None), left("b", Some("b/2"))]);
}

/// The stacks hold `KEPT` stops, the oldest going first, each with
/// its frame.
#[test]
fn the_stack_keeps_its_last_hundred() {
    let mut v = Visited::default();
    for i in 0..=KEPT + 1 {
        let prev = i.checked_sub(1).map(|p| format!("{p}/x"));
        v.landed(Some(folder(&i.to_string())), prev.map(PathBuf::from));
    }
    assert_eq!(v.back.len(), KEPT);
    assert_eq!(v.back[0], left("1", Some("1/x")));
    let last = KEPT.to_string();
    let last_file = format!("{KEPT}/x");
    assert_eq!(v.back[KEPT - 1], left(&last, Some(&last_file)));
}

/// A folder of `n` frames, 0.tif and on.
fn shoot_of(dir: &Path, n: usize) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).unwrap();
    (0..n)
        .map(|i| {
            let f = dir.join(format!("{i}.tif"));
            std::fs::write(&f, b"").unwrap();
            f
        })
        .collect()
}

fn current(state: &Rc<Shared>) -> Option<PathBuf> {
    frame_of(&state.borrow())
}

/// The frame `f` of the list made current, as a click on it does.
fn pick(state: &Rc<Shared>, app: &App, f: &Path) {
    let row = {
        let st = state.borrow();
        let i = st.files.iter().position(|p| p == f).expect("in the list");
        crate::panel::browser::row_of(&st, i).expect("shown")
    };
    app.invoke_select(row as i32);
    assert_eq!(current(state).as_deref(), Some(f));
}

/// Back and forward between two folders from the disk land on the
/// frame each was left on, not the first; a frame gone since falls
/// back to the first, as before; an open by hand is as before.
#[test]
fn back_and_forward_land_on_the_frame_left() {
    let dir = scratch_dir("visited-frames");
    let dir = dunce::canonicalize(&dir).unwrap();
    let a = shoot_of(&dir.join("a"), 4);
    let b = shoot_of(&dir.join("b"), 3);
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    // As in a session: a list landing opens its frame.
    state.borrow_mut().launch.setup_ran = true;
    open_dir(&state, &app, &worker, &dir.join("a"));
    pick(&state, &app, &a[2]);
    open_dir(&state, &app, &worker, &dir.join("b"));
    assert_eq!(current(&state), Some(b[0].clone()), "a new open as before");
    pick(&state, &app, &b[1]);
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(dir.join("a")));
    assert_eq!(current(&state), Some(a[2].clone()), "back on a's frame");
    press(&state, &app, &worker, false);
    assert_eq!(open_now(&state), Some(dir.join("b")));
    assert_eq!(current(&state), Some(b[1].clone()), "forward on b's frame");
    // a's frame gone: back to a as an open of it would land.
    std::fs::remove_file(&a[2]).unwrap();
    press(&state, &app, &worker, true);
    assert_eq!(open_now(&state), Some(dir.join("a")));
    assert_eq!(
        current(&state),
        Some(a[0].clone()),
        "the frame gone, the first"
    );
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A root's folder, every root, and a collection, each left on a
/// frame: back and forward land on it.
#[test]
fn views_and_collections_come_back_on_their_frame() {
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    let dir = scratch_dir("visited-views");
    let dir = dunce::canonicalize(&dir).unwrap();
    let root = dir.join("photos");
    let (one, two) = (root.join("one"), root.join("two"));
    let mut files = Vec::new();
    for (k, folder) in [&one, &two].into_iter().enumerate() {
        std::fs::create_dir_all(folder).unwrap();
        for (i, n) in ["x.tif", "y.tif", "z.tif"].iter().enumerate() {
            let p = folder.join(n);
            write_frame(&p, [&R5, &R6, &A7][i], (k * 3 + i) as u16 + 1);
            files.push(p);
        }
    }
    let db = dir.join("index").join("library.sqlite");
    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_tree(&root, &mut |_| {}).unwrap();
    drop(writer);
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    {
        let mut st = state.borrow_mut();
        st.launch.setup_ran = true;
        st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
        st.views.sort = crate::sort::Kept::by_name();
        st.views.library.roots.add(&root).unwrap();
        st.views.collections.dir = Some(dir.join(crate::collections::DIR));
    }
    let view = |state: &Rc<Shared>, v: View| {
        crate::roots::open_view(state, &app, &worker, v);
        land_sent(state, &app, &worker);
    };
    view(&state, View::Roots(None));
    pick(&state, &app, &files[4]);
    // A collection of two's x and z.
    let id = {
        let mut st = state.borrow_mut();
        let at: Vec<usize> = [&files[3], &files[5]]
            .iter()
            .map(|f| st.files.iter().position(|p| p == *f).unwrap())
            .collect();
        let frames = crate::panel::collections::frames_of(&st, &at);
        let mut c = crate::collections::Collection::new("picks");
        c.add(&frames);
        let id = c.id.clone();
        st.views.collections.list.push(c);
        st.views.collections.save(&id);
        id
    };
    view(&state, crate::tree::view_for(&root, &one, false));
    pick(&state, &app, &files[1]);
    view(&state, View::Collection { id: id.clone() });
    pick(&state, &app, &files[5]);
    press(&state, &app, &worker, true);
    assert_eq!(
        current(&state),
        Some(files[1].clone()),
        "the folder on its frame"
    );
    press(&state, &app, &worker, true);
    assert_eq!(state.borrow().views.view, View::Roots(None));
    assert_eq!(
        current(&state),
        Some(files[4].clone()),
        "every root on its frame"
    );
    press(&state, &app, &worker, false);
    assert_eq!(current(&state), Some(files[1].clone()));
    press(&state, &app, &worker, false);
    assert_eq!(state.borrow().views.view, View::Collection { id });
    assert_eq!(
        current(&state),
        Some(files[5].clone()),
        "the collection on its frame"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// One turn of the event loop, which runs the window's change
/// handlers and so reads the screen.
fn turn() {
    for _ in 0..4 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
        slint::platform::update_timers_and_animations();
    }
}

fn screen(module: Module, view: Option<Show>) -> Screen {
    Screen { module, view }
}

const GRID: Screen = Screen {
    module: Module::Library,
    view: Some(Show::Grid),
};
const DEVELOP: Screen = Screen {
    module: Module::Develop,
    view: None,
};

fn screens(stack: &VecDeque<Stop>) -> Vec<Screen> {
    stack.iter().map(|s| s.screen).collect()
}

/// A folder of `n` frames open in Library's grid, with the screen
/// read. The caller owns the scratch folder, which is removed when
/// dropped.
fn in_grid(
    tag: &str,
    n: usize,
) -> (
    crate::testing::Scratch,
    Vec<PathBuf>,
    App,
    Rc<Shared>,
    Rc<Worker>,
) {
    let dir = scratch_dir(tag);
    let files = shoot_of(&dir.join("a"), n);
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    state.borrow_mut().launch.setup_ran = true;
    app.set_grid_open(true);
    open_dir(&state, &app, &worker, &dir.join("a"));
    turn();
    (dir, files, app, state, worker)
}

#[test]
fn a_screen_is_named_as_the_window_names_it() {
    assert_eq!(Screen::named("library/grid"), Some(GRID));
    assert_eq!(
        Screen::named("library/lightbox"),
        Some(screen(Module::Library, Some(Show::Lightbox)))
    );
    assert_eq!(Screen::named("develop/"), Some(DEVELOP));
    // A module with no views has no view, whatever the window says.
    assert_eq!(Screen::named("develop/grid"), Some(DEVELOP));
    assert_eq!(Screen::named("map/"), None);
    assert_eq!(Screen::named("library/unknown"), None);
    for s in [GRID, DEVELOP, screen(Module::Library, Some(Show::Compare))] {
        let name = format!("{}/{}", s.module_name(), s.view_name());
        assert_eq!(Screen::named(&name), Some(s));
    }
}

/// Going to a module and going to a view each leave a stop behind,
/// in the order shown, and a screen returned to by hand is recorded
/// again. The place stays the same throughout.
#[test]
fn a_module_and_a_view_are_each_a_stop() {
    let (dir, _, app, state, _worker) = in_grid("visited-screens", 2);
    assert!(state.borrow().views.visited.back.is_empty());
    app.invoke_workspace_asked("develop".into());
    turn();
    app.invoke_workspace_asked("library".into());
    turn();
    app.invoke_library_view_to("loupe".into());
    turn();
    app.invoke_library_view_to("grid".into());
    turn();
    let st = state.borrow();
    let v = &st.views.visited;
    assert_eq!(
        screens(&v.back),
        vec![
            GRID,
            DEVELOP,
            GRID,
            screen(Module::Library, Some(Show::Loupe))
        ]
    );
    assert_eq!(places(&v.back), vec![Place::Folder(dir.join("a")); 4]);
    assert!(v.forward.is_empty());
    assert_eq!(v.at, GRID);
    assert!(app.get_visit_back_on() && !app.get_visit_forward_on());
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// Back to a screen of the open folder shows it without reading a
/// list, and forward shows the one left. The frame on screen stays.
#[test]
fn a_step_in_the_place_open_reads_no_list_and_keeps_the_photo() {
    let (dir, files, app, state, worker) = in_grid("visited-step", 3);
    pick(&state, &app, &files[0]);
    app.invoke_workspace_asked("develop".into());
    turn();
    pick(&state, &app, &files[2]);
    turn();
    assert_eq!(
        state.borrow().views.visited.back.len(),
        1,
        "a photo is no stop"
    );
    app.invoke_visit(true);
    assert_eq!(crate::roots::sent_reads(), 0, "no list read");
    turn();
    assert_eq!(app.get_screen(), "library/grid");
    assert_eq!(current(&state), Some(files[2].clone()), "the photo stays");
    {
        let st = state.borrow();
        let v = &st.views.visited;
        assert!(v.back.is_empty());
        assert_eq!(screens(&v.forward), vec![DEVELOP]);
    }
    assert!(!app.get_visit_back_on() && app.get_visit_forward_on());
    press(&state, &app, &worker, false);
    turn();
    assert_eq!(app.get_screen(), "develop/");
    {
        let st = state.borrow();
        let v = &st.views.visited;
        assert_eq!(screens(&v.back), vec![GRID]);
        assert!(v.forward.is_empty());
    }
    crate::testing::remove_scratch(state, &dir);
}

/// A folder opened from Develop makes one stop, Develop on the
/// folder left. Back opens that folder in Develop again, on the
/// frame it was left on.
#[test]
fn back_to_another_place_shows_its_screen_when_its_list_lands() {
    let (dir, files, app, state, worker) = in_grid("visited-place-screen", 3);
    shoot_of(&dir.join("b"), 2);
    app.invoke_workspace_asked("develop".into());
    turn();
    pick(&state, &app, &files[1]);
    open_dir(&state, &app, &worker, &dir.join("b"));
    turn();
    // To the grid, the way a user would go from the folder's frame.
    app.invoke_workspace_asked("library".into());
    app.invoke_library_view_to("grid".into());
    turn();
    {
        let st = state.borrow();
        let v = &st.views.visited;
        assert_eq!(screens(&v.back), vec![GRID, DEVELOP, DEVELOP]);
        assert_eq!(
            places(&v.back),
            vec![
                Place::Folder(dir.join("a")),
                Place::Folder(dir.join("a")),
                Place::Folder(dir.join("b"))
            ]
        );
    }
    // Back: Develop on b, with no list read. Back again: a, in
    // Develop.
    press(&state, &app, &worker, true);
    turn();
    assert_eq!(app.get_screen(), "develop/");
    assert_eq!(open_now(&state), Some(dir.join("b")));
    press(&state, &app, &worker, true);
    turn();
    assert_eq!(open_now(&state), Some(dir.join("a")));
    assert_eq!(app.get_screen(), "develop/");
    assert_eq!(current(&state), Some(files[1].clone()), "on the photo left");
    {
        let st = state.borrow();
        let v = &st.views.visited;
        assert_eq!(screens(&v.back), vec![GRID]);
        assert_eq!(screens(&v.forward), vec![GRID, DEVELOP]);
    }
    crate::testing::remove_scratch(state, &dir);
}

/// While a requested list is loading the screen is not read: what
/// shows on the way is no stop, and the place that lands makes one
/// stop, on the screen the request was made from.
#[test]
fn a_screen_on_the_way_to_a_list_is_no_stop() {
    let mut v = Visited {
        here: Some(folder("a")),
        shown: true,
        at: DEVELOP,
        ..Default::default()
    };
    v.reading();
    // The grid, shown while b is read.
    v.shows(GRID, None, Compared::Chosen);
    assert!(v.back.is_empty(), "held");
    v.landed(Some(folder("b")), None);
    v.shows(GRID, None, Compared::Chosen);
    assert_eq!(screens(&v.back), vec![DEVELOP]);
    assert_eq!(places(&v.back), vec![folder("a")]);
    assert_eq!(v.at, GRID);
    // A list that is not a place (the export queue's) lands: the
    // screen it shows is a stop of the place that is still current.
    v.reading();
    v.shows(GRID, None, Compared::Chosen);
    v.landed(None, None);
    let queue = screen(Module::Library, Some(Show::Loupe));
    v.shows(queue, None, Compared::Chosen);
    assert_eq!(screens(&v.back), vec![DEVELOP, GRID]);
    assert_eq!(v.at, queue);
}

/// A step whose screen could not be shown ends on the screen it was
/// taken from, and that screen is not kept on its own forward
/// stack.
#[test]
fn a_step_that_shows_nothing_new_is_taken_back() {
    let loupe = screen(Module::Library, Some(Show::Loupe));
    let mut v = Visited {
        here: Some(folder("a")),
        shown: true,
        at: GRID,
        back: VecDeque::from([Stop {
            place: folder("a"),
            screen: loupe,
            frame: None,
            compared: Compared::Chosen,
        }]),
        ..Default::default()
    };
    let here = Stop {
        place: folder("a"),
        screen: GRID,
        frame: None,
        compared: Compared::Chosen,
    };
    let to = v.way_taken(Direction::Back, 0, &[], Some(here));
    assert_eq!(to.map(|s| s.screen), Some(loupe));
    v.sync = ScreenSync::AcceptNext {
        stepped: Some(Direction::Back),
    };
    // Nothing to cull, so the grid stays.
    v.shows(GRID, None, Compared::Chosen);
    assert!(v.back.is_empty() && v.forward.is_empty());
    assert_eq!(v.at, GRID);
}

/// Stops in one folder share one disk check, so a place with many
/// stops is skipped with one check.
#[test]
fn the_stops_of_a_place_share_its_look() {
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let st = state.borrow();
    let stops = [
        stop("/gone/a"),
        stop("/gone/a"),
        stop("/gone/b"),
        stop("/gone/a"),
    ];
    let stops: Vec<&Stop> = stops.iter().collect();
    let checks = checks(&st, &stops);
    assert!(matches!(checks[0], Check::Look(_)));
    assert!(matches!(checks[1], Check::As(1)));
    assert!(matches!(checks[2], Check::Look(_)));
    assert!(matches!(checks[3], Check::As(3)));
    assert_eq!(
        answer(&checks),
        vec![Answer::Gone("not there"); 4],
        "each stop answered, two looks"
    );
}

/// The lightbox is a Library view: going in makes a stop, and back
/// leaves it for the grid.
#[test]
fn the_lightbox_is_a_view() {
    let (dir, _, app, state, worker) = in_grid("visited-lightbox", 2);
    app.invoke_lightbox_enter();
    turn();
    assert_eq!(app.get_screen(), "library/lightbox");
    assert_eq!(screens(&state.borrow().views.visited.back), vec![GRID]);
    press(&state, &app, &worker, true);
    turn();
    assert!(!app.get_lightbox());
    assert_eq!(app.get_screen(), "library/grid");
    press(&state, &app, &worker, false);
    turn();
    assert!(app.get_lightbox());
    crate::testing::remove_scratch(state, &dir);
}

/// The top bar's two buttons are dimmed when there is nowhere to
/// go, and a click goes that way.
#[test]
fn the_top_bar_s_buttons_go_back_and_forward() {
    let (dir, _, app, state, _worker) = in_grid("visited-buttons", 2);
    app.window()
        .set_size(slint::LogicalSize::new(1400.0, 900.0));
    let on = |id: &str| crate::testing::all_by_id(&app, id)[0].accessible_enabled();
    turn();
    assert_eq!(on("TopBar::back-button"), Some(false));
    assert_eq!(on("TopBar::forward-button"), Some(false));
    // A click on a dimmed button does nothing.
    crate::testing::click_id(&app, "TopBar::back-button");
    turn();
    assert_eq!(app.get_screen(), "library/grid");
    app.invoke_workspace_asked("develop".into());
    turn();
    assert_eq!(on("TopBar::back-button"), Some(true));
    crate::testing::click_id(&app, "TopBar::back-button");
    turn();
    assert_eq!(app.get_screen(), "library/grid");
    assert_eq!(on("TopBar::back-button"), Some(false));
    assert_eq!(on("TopBar::forward-button"), Some(true));
    crate::testing::click_id(&app, "TopBar::forward-button");
    turn();
    assert_eq!(app.get_screen(), "develop/");
    crate::testing::remove_scratch(state, &dir);
}

/// Two quick back presses where the first starts opening B and the
/// second lands back in the already-open folder A: B's in-flight read
/// is canceled so landing it later does not override A or clear forward.
#[test]
fn two_quick_back_presses_to_open_folder_cancel_the_in_flight_read() {
    let dir = scratch_dir("visited-cancel-in-flight");
    let a = dir.join("a");
    let b = dir.join("b");
    shoot_of(&a, 2);
    shoot_of(&b, 2);
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    state.borrow_mut().launch.setup_ran = true;
    app.set_grid_open(true);
    open_dir(&state, &app, &worker, &a);
    turn();
    open_dir(&state, &app, &worker, &b);
    turn();
    open_dir(&state, &app, &worker, &a);
    turn();
    // First back starts reading b without landing it yet.
    app.invoke_visit(true);
    assert!(state.borrow().views.visited.reading);
    // Second back targets a (already open) and cancels b's read.
    app.invoke_visit(true);
    turn();
    assert!(!state.borrow().views.visited.reading);
    // Landing b's stale read must be ignored.
    land_sent(&state, &app, &worker);
    turn();
    assert_eq!(open_now(&state), Some(a.clone()));
    assert_eq!(
        places(&state.borrow().views.visited.forward),
        vec![Place::Folder(a.clone()), Place::Folder(b.clone())]
    );
    crate::testing::remove_scratch(state, &dir);
}

/// Opening an empty folder fails without landing a list, and must not
/// leave history recording blocked.
#[test]
fn an_empty_folder_does_not_block_recording_screens() {
    let (dir, _, app, state, worker) = in_grid("visited-empty-read", 2);
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    open_dir(&state, &app, &worker, &empty);
    turn();
    assert!(!state.borrow().views.visited.reading);
    app.invoke_workspace_asked("develop".into());
    turn();
    assert_eq!(screens(&state.borrow().views.visited.back), vec![GRID]);
    assert_eq!(state.borrow().views.visited.at, DEVELOP);
    crate::testing::remove_scratch(state, &dir);
}

/// Pressing back to a screen in the current folder while a manual open
/// of another folder is still in flight cancels the manual open.
#[test]
fn back_during_a_manual_slow_open_cancels_the_manual_open() {
    let (dir, _, app, state, worker) = in_grid("visited-manual-cancel", 2);
    let b = dir.join("b");
    shoot_of(&b, 2);
    app.invoke_workspace_asked("develop".into());
    turn();
    // Start a manual open of b without landing it.
    crate::panel::browser::open_folder(&state, &app, &worker, &b);
    assert!(state.borrow().views.visited.reading);
    // Press back to a's grid.
    app.invoke_visit(true);
    turn();
    assert_eq!(app.get_screen(), "library/grid");
    assert!(!state.borrow().views.visited.reading);
    // Landing b's stale read must not override a's grid.
    land_sent(&state, &app, &worker);
    turn();
    assert_eq!(open_now(&state), Some(dir.join("a")));
    assert_eq!(app.get_screen(), "library/grid");
    assert_eq!(
        screens(&state.borrow().views.visited.forward),
        vec![DEVELOP]
    );
    crate::testing::remove_scratch(state, &dir);
}

/// The multi-threaded `answer_threaded` path shares duplicate folder
/// checks via `Check::As` and stops at the first reachable candidate.
#[test]
fn threaded_answer_shares_checks_and_stops_at_first_there() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let probes = Arc::new(AtomicUsize::new(0));
    let seen = probes.clone();
    let checks = [
        Check::Look(PathBuf::from("/gone")),
        Check::As(1),
        Check::Look(PathBuf::from("/here")),
        Check::Look(PathBuf::from("/after")),
    ];
    let answers = answer_threaded(&checks, move |p| {
        seen.fetch_add(1, Ordering::Relaxed);
        Some(p == std::path::Path::new("/here"))
    });
    assert_eq!(
        answers,
        vec![
            Answer::Gone("not there"),
            Answer::Gone("not there"),
            Answer::There
        ]
    );
    assert!(
        probes.load(Ordering::Relaxed) <= 3,
        "Check::As reused /gone"
    );
}
