use super::*;
use crate::panel::edit::{read_edit, show_edit};
use crate::testing::window;

/// A film shown on the panel reads back as itself, to the bit: opening
/// a frame records nothing, the default writes nothing, and a stock the
/// data lacks is kept as its id.
#[test]
fn a_film_shown_reads_back_as_itself() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let plain = state.borrow().develop.edit.clone();
    assert!(plain.film.is_default());
    show_edit(&state.borrow(), &plain, &app, None);
    assert_eq!(read_edit(&app, &plain, None).film, plain.film);
    let mut edit = plain.clone();
    edit.film = Film {
        enabled: true,
        negative: "agfa_vista_200".into(),
        paper: "kodak_portra_endura".into(),
        base: Some(-0.31),
        exposure: 0.45,
        halation: false,
        grain: true,
        grain_amount: 1.35,
        grain_color_amount: Some(0.2),
        filter: greycard_edit::LensFilter::Orange,
        format: FilmFormat::SixSeven,
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_film_enabled());
    assert_eq!((app.get_film_halation(), app.get_film_grain()), (0.0, 1.35));
    assert!(app.get_film_grain_split());
    assert_eq!(app.get_film_grain_chroma(), 0.2);
    assert_eq!(app.get_film_filter(), "orange");
    assert_eq!(app.get_film_format(), "6x7");
    assert_eq!(app.get_film_negative(), "agfa_vista_200");
    assert_eq!(read_edit(&app, &edit, None).film, edit.film);
    // A drag of the Exposure back to the step its value shows.
    app.set_film_exposure(0.4504);
    assert_eq!(read_edit(&app, &edit, None).film.exposure, 0.45);
    app.set_film_exposure(0.7);
    let moved = read_edit(&app, &edit, None).film;
    assert_eq!(moved.exposure, 0.7);
    // The recorded base stays through a move that is not the pair's.
    assert_eq!(moved.base, Some(-0.31));
}

/// The Halation and Grain sliders reach the edit in the one form each
/// amount has: none is the switch off, the film's own the switch alone,
/// and any other the number beside it. A hand-written amount the
/// sliders cannot write is shown as it acts and kept as it is.
#[test]
fn the_amounts_read_in_one_form() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "agfa_vista_200".into(),
        paper: "kodak_portra_endura".into(),
        base: Some(-0.31),
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    assert_eq!((app.get_film_halation(), app.get_film_grain()), (1.0, 1.0));
    for (shown, switch, amount) in [
        (0.0, false, 1.0),
        (0.004, false, 1.0),
        (0.5004, true, 0.5),
        (1.0, true, 1.0),
        (2.0, true, 2.0),
    ] {
        app.set_film_halation(shown);
        app.set_film_grain(shown);
        let f = read_edit(&app, &edit, None).film;
        assert_eq!((f.halation, f.halation_amount), (switch, amount), "{shown}");
        assert_eq!((f.grain, f.grain_amount), (switch, amount), "{shown}");
    }
    let mut odd = edit.clone();
    odd.film.halation = false;
    odd.film.halation_amount = 1.5;
    odd.film.grain_amount = 0.0;
    odd.film.grain_color_amount = Some(7.0);
    show_edit(&state.borrow(), &odd, &app, None);
    assert_eq!((app.get_film_halation(), app.get_film_grain()), (0.0, 0.0));
    assert_eq!(read_edit(&app, &odd, None).film, odd.film);
}

/// The sliders by hand: a double-click puts each back at the film's
/// own, from none and from past it.
#[test]
fn the_amount_sliders_reset_to_the_films_own() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 3000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_collapsed_film(false);
    offer(&app, film::made_pack());
    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_paper".into(),
        base: Some(0.0),
        ..Film::default()
    };
    edit.film.set_halation(0.0);
    edit.film.set_grain(1.6);
    edit.film.set_grain_color(Some(0.2));
    show_edit(&state.borrow(), &edit, &app, None);
    state.borrow_mut().develop.edit = edit.clone();
    app.set_panel_tab("Film".into());
    crate::testing::settle(&app);
    let shown = |id: &str| {
        ElementHandle::find_by_element_id(&app, id)
            .find_map(|e| e.accessible_value())
            .unwrap_or_else(|| panic!("{id} is drawn"))
    };
    for (id, was) in [
        ("FilmSection::film-halation-slider", "0%"),
        ("FilmSection::film-grain-slider", "160%"),
        ("FilmSection::film-grain-chroma-slider", "20%"),
    ] {
        assert_eq!(shown(id), was);
        let (at, size) = crate::testing::by_id(&app, id);
        let (x, y) = (at.x + 30.0, at.y + size.height / 2.0);
        crate::testing::click(&app, x, y);
        crate::testing::click(&app, x, y);
        crate::testing::settle(&app);
        assert_eq!(shown(id), "100%");
    }
    let read = read_edit(&app, &edit, None).film;
    assert_eq!((read.halation_held(), read.grain_held()), (1.0, 1.0));
    assert_eq!((read.halation_amount, read.grain_amount), (1.0, 1.0));
    assert_eq!(read.grain_color_held(), Some(1.0), "still split");
}

/// Split grain by hand: the chroma's slider comes with it at the one
/// slider's amount, the picture's edit the same but for the split; the
/// two then move apart, each slider its own part; and off again, the
/// one amount is the luma's. A black and white film keeps the split and
/// has the switch and the chroma's slider stand down.
#[test]
fn split_grain_gives_the_chroma_a_slider_of_its_own() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 3000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_collapsed_film(false);
    offer(&app, film::made_pack());
    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_paper".into(),
        base: Some(0.0),
        ..Film::default()
    };
    edit.film.set_grain(0.6);
    show_edit(&state.borrow(), &edit, &app, None);
    state.borrow_mut().develop.edit = edit.clone();
    app.set_panel_tab("Film".into());
    crate::testing::settle(&app);
    let find = |id: &str| ElementHandle::find_by_element_id(&app, id).next();
    let toggle = "FilmSection::film-grain-split-toggle";
    let chroma = "FilmSection::film-grain-chroma-slider";
    let value = |id: &str| find(id).and_then(|e| e.accessible_value()).unwrap();
    assert!(find(chroma).is_none(), "one slider until it is split");
    let press = || {
        find(toggle).unwrap().invoke_accessible_default_action();
        crate::testing::settle(&app);
    };
    press();
    assert_eq!(value(chroma), "60%");
    let split = state.borrow().develop.edit.film.clone();
    assert_eq!(
        (split.grain_held(), split.grain_color_held()),
        (0.6, Some(0.6))
    );
    app.set_film_grain_chroma(0.0);
    app.invoke_develop_changed();
    let apart = state.borrow().develop.edit.film.clone();
    assert_eq!(
        (apart.grain_held(), apart.grain_color_held()),
        (0.6, Some(0.0))
    );
    app.set_film_grain(1.5);
    app.invoke_develop_changed();
    let apart = state.borrow().develop.edit.film.clone();
    assert_eq!(
        (apart.grain_held(), apart.grain_color_held()),
        (1.5, Some(0.0))
    );
    // A print of one color: both rest, and keep what they hold.
    app.set_film_one_color(true);
    crate::testing::settle(&app);
    press();
    assert!(app.get_film_grain_split(), "at rest");
    assert_eq!(find(toggle).unwrap().accessible_enabled(), Some(false));
    assert_eq!(state.borrow().develop.edit.film, apart);
    app.set_film_one_color(false);
    crate::testing::settle(&app);
    press();
    assert!(find(chroma).is_none());
    let one = state.borrow().develop.edit.film.clone();
    assert_eq!((one.grain_held(), one.grain_color_held()), (1.5, None));
}

/// The timers on until `done`, the match's thread given real time to
/// answer: false if it never came.
fn until(app: &App, done: impl Fn() -> bool) -> bool {
    for _ in 0..1500 {
        if done() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(40));
        slint::platform::update_timers_and_animations();
        let _ = app;
    }
    done()
}

/// The first change names the stocks a switch-on picks and takes the
/// grey match of the pair; a move of the Exposure keeps that base; a
/// paper picked takes the new pair's. The match is never made on the
/// window's thread: a pair not matched yet reads with no base, the
/// match is made on a thread of its own, and its base lands in the
/// step of the change that asked for it, one step and not two. On
/// greycard-film's made pack, handed to the window.
#[test]
fn the_first_change_records_the_stocks_and_the_base() {
    let pack = film::made_pack();
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, None);
    let before = state.borrow().sidecars[0].states();
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    let negative = film::default_negative(&pack).unwrap();
    let paper = film::default_paper(&pack, &negative).unwrap();
    {
        let on = &state.borrow().develop.edit.film;
        assert_eq!(
            (on.negative.as_str(), on.paper.as_str()),
            (negative.as_str(), paper.as_str())
        );
    }
    // The step lands once the match is back, with its base, alone.
    let recorded = || {
        let st = state.borrow();
        st.sidecars[0].states() > before && st.sidecars[0].current().film.base.is_some()
    };
    assert!(until(&app, recorded), "the match's step never landed");
    let matched = film::base_known(&pack, &negative, &paper)
        .expect("matched")
        .unwrap();
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[0].states(), before + 1, "one step, not two");
        assert_eq!(st.sidecars[0].current().film.base, Some(matched));
    }
    assert!(
        !film::matched_on(std::thread::current().id()),
        "a match ran on the window's thread"
    );
    let mut edit = plain.clone();
    edit.film = state.borrow().develop.edit.film.clone();
    // A base recorded under other defaults is kept through a move of
    // the Exposure.
    edit.film.base = Some(matched + 1.0);
    show_edit(&state.borrow(), &edit, &app, None);
    app.set_film_exposure(-0.5);
    assert_eq!(read_edit(&app, &edit, None).film.base, Some(matched + 1.0));
    // Another paper is another pair: its match, once found, is taken.
    let other = film::papers(&pack)
        .into_iter()
        .find(|s| s.id != paper)
        .map(|s| s.id);
    if let Some(other) = other {
        show_edit(&state.borrow(), &edit, &app, None);
        app.set_film_paper(other.as_str().into());
        let read = read_edit(&app, &edit, None).film;
        assert_eq!(read.paper, other);
        if read.base.is_none() {
            assert!(until(&app, || film::base_known(&pack, &negative, &other)
                .is_some()));
        }
        let again = read_edit(&app, &edit, None).film;
        assert_eq!(
            again.base,
            film::base_known(&pack, &negative, &other).and_then(Result::ok)
        );
    }
    assert!(!film::matched_on(std::thread::current().id()));
}

/// A match back by the time the save's rest is up, taken in the same
/// pass of the timers as the save: the look comes first (its time is
/// the earlier) and finds the save timer stopped though its callback is
/// still to come. The base still lands in the change's step. A loaded
/// runner met this by chance; one jump of the clock past the rest
/// meets it every time. On a pack of its own, so no other test in the
/// process has matched its pair before it (the matches are kept by the
/// pack's id).
#[test]
fn a_match_back_in_the_saves_own_pass_lands_in_its_step() {
    let mut own = (*film::made_pack()).clone();
    own.hashes
        .insert("a_match_back_in_the_saves_own_pass".into(), "0".into());
    let pack = std::sync::Arc::new(own);
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, None);
    let before = state.borrow().sidecars[0].states();
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    let (negative, paper) = {
        let f = &state.borrow().develop.edit.film;
        assert!(f.base.is_none(), "the match was known already: no race");
        (f.negative.clone(), f.paper.clone())
    };
    // The match's answer sent, with no timer run meanwhile.
    let key = (pack.id(), negative.clone(), paper.clone());
    let sent = || SENT.lock().unwrap().contains(&key);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !sent() {
        assert!(std::time::Instant::now() < deadline, "the match never came");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // The look's time and the save's both up in the one pass this runs.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
    let matched = film::base_known(&pack, &negative, &paper)
        .expect("matched")
        .unwrap();
    let st = state.borrow();
    assert_eq!(st.sidecars[0].states(), before + 1, "one step");
    assert_eq!(st.sidecars[0].current().film.base, Some(matched));
}

/// A window over a pack of its own for test `name`, so no other test in
/// the process has matched its pairs before it (the matches are kept by
/// the pack's id), and the film switched on in it: the pair the
/// switch-on picked, its match out. The pack, the window, its state and
/// worker, and the number of states before the switch.
type Unmatched = (
    Arc<Pack>,
    App,
    std::rc::Rc<crate::Shared>,
    std::rc::Rc<crate::worker::Worker>,
    usize,
);

fn switched_on_unmatched(name: &str) -> Unmatched {
    let mut own = (*film::made_pack()).clone();
    own.hashes.insert(name.into(), "0".into());
    let pack = Arc::new(own);
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, None);
    let before = state.borrow().sidecars[0].states();
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    assert!(
        state.borrow().develop.edit.film.base.is_none(),
        "the match was known already: no race"
    );
    (pack, app, state, worker, before)
}

/// How many of the frame's states, the current one with them, have the
/// film on and no base: none should, once the match is back.
fn baseless(state: &std::rc::Rc<crate::Shared>) -> usize {
    let st = state.borrow();
    let line = &st.sidecars[0];
    line.history
        .iter()
        .map(|s| s.edit())
        .chain([line.current()])
        .filter(|e| e.film.enabled && e.film.base.is_none())
        .count()
}

/// A stock picked and the Exposure moved while the stock's grey match
/// is still out: the film's step, which the Exposure's move would
/// record, waits as the save's rest does, so the two are one step with
/// the base, and no step is without it.
#[test]
fn a_setting_moved_while_the_match_is_out_waits_for_it() {
    let (pack, app, state, _worker, before) =
        switched_on_unmatched("a_setting_moved_while_the_match_is_out");
    // No timer run since the switch, so the match's answer is not in.
    app.set_exposure(0.5);
    app.invoke_view_changed();
    assert_eq!(
        state.borrow().sidecars[0].states(),
        before,
        "the film's step was recorded with its match out"
    );
    let recorded = || state.borrow().sidecars[0].states() > before;
    assert!(until(&app, recorded), "the step never landed");
    let (negative, paper) = {
        let f = &state.borrow().develop.edit.film;
        (f.negative.clone(), f.paper.clone())
    };
    let matched = film::base_known(&pack, &negative, &paper)
        .expect("matched")
        .unwrap();
    {
        let st = state.borrow();
        let line = &st.sidecars[0];
        assert_eq!(line.states(), before + 1, "one step");
        assert_eq!(line.current().film.base, Some(matched));
        assert_eq!(line.current().light.exposure, 0.5);
    }
    assert_eq!(baseless(&state), 0);
}

/// A stock picked, its grey match back before the save's rest is up,
/// and then the Exposure moved: the film's step, recorded as the
/// Exposure moves, has the base, and the Exposure's step moves the
/// Exposure alone.
#[test]
fn a_match_back_before_another_setting_moves_is_in_the_films_step() {
    let (pack, app, state, _worker, before) =
        switched_on_unmatched("a_match_back_before_another_setting_moves");
    let (negative, paper) = {
        let f = &state.borrow().develop.edit.film;
        (f.negative.clone(), f.paper.clone())
    };
    // The match's answer sent, and taken by a look well within the rest.
    let key = (pack.id(), negative.clone(), paper.clone());
    let sent = || SENT.lock().unwrap().contains(&key);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !sent() {
        assert!(std::time::Instant::now() < deadline, "the match never came");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
    slint::platform::update_timers_and_animations();
    let matched = film::base_known(&pack, &negative, &paper)
        .expect("matched")
        .unwrap();
    assert_eq!(state.borrow().develop.edit.film.base, Some(matched));
    assert_eq!(
        state.borrow().sidecars[0].states(),
        before,
        "within the rest"
    );
    app.set_exposure(0.5);
    app.invoke_view_changed();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
    slint::platform::update_timers_and_animations();
    {
        let st = state.borrow();
        let line = &st.sidecars[0];
        assert_eq!(line.states(), before + 2, "two steps");
        let film_step = line.history.last().expect("the film's step").edit();
        assert_eq!(film_step.film.base, Some(matched), "the film's step");
        assert_ne!(film_step.light.exposure, 0.5);
        assert_eq!(line.current().film.base, Some(matched));
        assert_eq!(line.current().light.exposure, 0.5);
    }
    assert_eq!(baseless(&state), 0);
}

/// A pair whose match failed does not print: the panel says so
/// (`film-known` off, so the Look and the display curve are not shown
/// superseded), and the match is not asked for again.
#[test]
fn a_failed_match_is_not_acting() {
    let pack = film::made_pack();
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let mut edit = state.borrow().develop.edit.clone();
    // The paper is what fails here: a film named as the paper.
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_slide".into(),
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_film_known(), "not known to fail yet: it acts");
    // Its match fails (off the window's thread), and is kept failed.
    let p = pack.clone();
    let found = std::thread::spawn(move || film::base_for(&p, "test_film", "test_slide"))
        .join()
        .unwrap();
    assert!(found.is_err(), "{found:?}");
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(!app.get_film_known());
    // A base recorded wins over the failure: it prints.
    edit.film.base = Some(0.0);
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_film_known());
}

/// The Film tab and its strip button are there on every frame, for
/// the NEGATIVE section; the FILM section only with the film data and
/// a raw, its controls in order once there, found by their element
/// ids. A picture keeps the tab, without the FILM section.
#[test]
fn the_film_section_shows_only_with_the_film_data_and_a_raw() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_collapsed_film(false);
    crate::testing::settle(&app);
    let button = |app: &App| {
        crate::testing::settle(app);
        crate::testing::keyed(app, "StripIcon::root", "film").is_some()
    };
    let built = |app: &App, section: &str| {
        crate::testing::settle(app);
        crate::testing::count_id(app, &format!("{section}::root")) > 0
    };
    let find = |id: &str| {
        crate::testing::settle(&app);
        ElementHandle::find_by_element_id(&app, &format!("FilmSection::{id}")).next()
    };
    assert!(button(&app), "the tab's button without the data");
    app.set_panel_tab("Film".into());
    assert!(built(&app, "NegativeSection"), "no data, the negative");
    assert!(!built(&app, "FilmSection"), "no data, no film section");
    app.set_panel_tab("Develop".into());
    app.set_film_available(true);
    crate::testing::keyed(&app, "StripIcon::root", "film")
        .unwrap()
        .invoke_accessible_default_action();
    assert_eq!(app.get_panel_tab(), "Film");
    assert_eq!(app.get_tool_lit(), "film");
    let mut last = f32::MIN;
    for id in [
        "film-negative-menu",
        "film-paper-menu",
        "film-filter-menu",
        "film-format-menu",
        "film-exposure-slider",
        "film-halation-slider",
        "film-grain-slider",
        "film-grain-split-toggle",
    ] {
        let e = find(id).unwrap_or_else(|| panic!("{id} is drawn"));
        let y = e.absolute_position().y;
        assert!(y > last, "{id} under the one before");
        last = y;
    }
    // A picture: the tab stays, with the negative and without the film.
    app.set_raw_input(false);
    assert!(button(&app));
    assert_eq!(app.get_panel_tab(), "Film");
    assert!(built(&app, "NegativeSection"));
    assert!(!built(&app, "FilmSection"));
    app.set_raw_input(true);
    app.set_panel_tab("Develop".into());
    // Shift+F opens it, and again hides the panel.
    crate::testing::press_shift(&app, "F");
    assert_eq!(app.get_panel_tab(), "Film");
    crate::testing::press_shift(&app, "F");
    assert!(app.get_right_hidden());
}

/// NEGATIVE is the Film tab's, above FILM, and the Develop tab's no
/// longer: its header and its dropper's button on Film, under the
/// film data's offer or its controls alike, and none of it on Develop.
#[test]
fn the_negative_heads_the_film_tab_and_not_the_develop_tab() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_film_available(true);
    app.set_collapsed_negative(false);
    app.set_collapsed_film(false);
    let built = |app: &App, id: &str| {
        crate::testing::settle(app);
        crate::testing::count_id(app, id) > 0
    };
    app.set_panel_tab("Develop".into());
    assert!(built(&app, "LightSection::root"), "Develop is drawn");
    assert!(!built(&app, "NegativeSection::root"), "not on Develop");
    app.set_panel_tab("Film".into());
    assert!(built(&app, "NegativeSection::root"), "on Film");
    let negative = crate::testing::header(&app, "NegativeSection");
    let film = crate::testing::header(&app, "FilmSection");
    assert!(negative.0.y < film.0.y, "NEGATIVE above FILM");
    // The dropper's button is here: taken up, it stays in hand on this
    // tab, and goes down on Develop, where its button is not.
    app.set_negative_enabled(true);
    crate::testing::click_id(&app, "NegativeSection::sample-button");
    assert_eq!(app.get_picking(), "Negative");
    app.invoke_tab_changed("Film".into());
    assert_eq!(app.get_picking(), "Negative", "in hand on Film");
    app.set_panel_tab("Develop".into());
    app.invoke_tab_changed("Develop".into());
    assert_eq!(app.get_picking(), "", "down off Film");
}

/// The film data not on this machine nor offered: the Film tab is
/// there all the same, its NEGATIVE whole, and switching it on
/// converts as it does with the data.
#[test]
fn the_negative_shows_without_the_film_data() {
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_film_available(false);
    app.set_film_offered(false);
    app.set_collapsed_negative(false);
    crate::testing::settle(&app);
    assert!(crate::testing::keyed(&app, "StripIcon::root", "film").is_some());
    app.set_panel_tab("Film".into());
    crate::testing::settle(&app);
    assert_eq!(crate::testing::count_id(&app, "FilmSection::root"), 0);
    assert_eq!(crate::testing::count_id(&app, "NegativeSection::root"), 1);
    assert!(
        crate::testing::count_id(&app, "NegativeSection::film-type-choice") > 0,
        "its controls drawn"
    );
}

/// A slide is offered among the films, and its paper stands down: the
/// menu off, the film known to print with a paper the data lacks. A
/// negative's paper is its own again.
#[test]
fn a_slides_paper_stands_down() {
    let pack = film::made_pack();
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let offered: Vec<String> = slint::Model::iter(&app.get_film_negatives())
        .map(|o| o.key.to_string())
        .collect();
    assert!(offered.iter().any(|k| k == "test_slide"), "{offered:?}");
    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "test_slide".into(),
        paper: "no_such_paper".into(),
        base: Some(0.0),
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_film_scanned());
    assert!(app.get_film_known());
    edit.film.negative = "test_film".into();
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(!app.get_film_scanned());
    assert!(!app.get_film_known(), "a negative needs its paper");
}

/// Picking another film stock or paper updates the button's shown name
/// and slide state at once, including when the pair's grey match is
/// already known and no background match runs.
#[test]
fn picking_a_stock_updates_its_shown_name_and_scanned_state() {
    let mut own = (*film::made_pack()).clone();
    own.hashes
        .insert("picking_a_stock_updates_its_shown_name".into(), "0".into());
    own.profiles.get_mut("test_slide").unwrap().name = "Test Slide".into();
    let default_neg = film::default_negative(&own).unwrap();
    let default_paper = film::default_paper(&own, &default_neg).unwrap();
    let mut other_paper = own.profiles[&default_paper].clone();
    other_paper.id = "test_paper_2".into();
    other_paper.name = "Test Paper 2".into();
    own.profiles.insert(other_paper.id.clone(), other_paper);
    let pack = std::sync::Arc::new(own);

    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, None);
    assert_eq!(
        app.get_film_negative_name().as_str(),
        film::name_of(&pack, &default_neg)
    );
    assert_eq!(
        app.get_film_paper_name().as_str(),
        film::name_of(&pack, &default_paper)
    );
    assert!(!app.get_film_scanned());

    // Turn film on and pick a slide stock: the button label and
    // scanned state update immediately on `develop_changed`.
    app.set_film_enabled(true);
    app.set_film_negative("test_slide".into());
    app.invoke_develop_changed();
    assert_eq!(app.get_film_negative_name().as_str(), "Test Slide");
    assert!(app.get_film_scanned());

    // Pre-warm the grey match for the default negative so switching
    // back hits the cached-base path where `landed` never runs.
    let p = pack.clone();
    let neg = default_neg.clone();
    let pap = default_paper.clone();
    let _ = std::thread::spawn(move || film::base_for(&p, &neg, &pap))
        .join()
        .unwrap();
    assert!(film::base_known(&pack, &default_neg, &default_paper).is_some());

    app.set_film_negative(default_neg.as_str().into());
    app.invoke_develop_changed();
    assert_eq!(
        app.get_film_negative_name().as_str(),
        film::name_of(&pack, &default_neg)
    );
    assert!(!app.get_film_scanned());

    // Switching paper updates the paper button's label immediately too.
    app.set_film_paper("test_paper_2".into());
    app.invoke_develop_changed();
    assert_eq!(app.get_film_paper_name().as_str(), "Test Paper 2");
}

/// The Filter menu offers none and the five colors, shows the one
/// chosen by its name, and a pick reaches the edit; every filter the
/// edit knows is offered by the name it writes.
#[test]
fn the_filter_menu_picks_the_edits_filter() {
    use i_slint_backend_testing::ElementHandle;
    let pack = film::made_pack();
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_collapsed_film(false);
    offer(&app, pack.clone());
    app.set_panel_tab("Film".into());
    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_paper".into(),
        base: Some(0.0),
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    crate::testing::settle(&app);
    assert!(
        ElementHandle::find_by_element_id(&app, "FilmSection::film-filter-menu")
            .next()
            .is_some(),
        "the Filter menu is drawn"
    );
    assert_eq!(app.get_film_filter(), "none");
    for &f in greycard_edit::LensFilter::ALL {
        app.set_film_filter(f.name().into());
        assert_eq!(read_edit(&app, &edit, None).film.filter, f);
    }
    let mut red = edit.clone();
    red.film.filter = greycard_edit::LensFilter::Red;
    show_edit(&state.borrow(), &red, &app, None);
    crate::testing::settle(&app);
    assert_eq!(app.get_film_filter(), "red");
    assert_eq!(read_edit(&app, &red, None).film, red.film);
}

/// The Format menu lists every format the edit knows, in order and each
/// in words of its own, the one in force checked; a pick reaches the
/// edit and shows on the button; and any but 35 mm is off the section's
/// defaults.
#[test]
fn the_format_menu_picks_the_edits_format() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_collapsed_film(false);
    offer(&app, film::made_pack());
    app.set_panel_tab("Film".into());
    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_paper".into(),
        base: Some(0.0),
        ..Film::default()
    };
    for &format in FilmFormat::ALL {
        let mut sized = edit.clone();
        sized.film.format = format;
        show_edit(&state.borrow(), &sized, &app, None);
        crate::testing::settle(&app);
        assert_eq!(app.get_film_format(), format.name());
        assert_eq!(read_edit(&app, &sized, None).film, sized.film);
        // The panel over another edit, as a pick leaves it.
        assert_eq!(read_edit(&app, &edit, None).film.format, format);
        assert_eq!(
            stands_as(&sized.film, &edit.film),
            format == FilmFormat::Mm35
        );
    }
    show_edit(&state.borrow(), &edit, &app, None);
    crate::testing::settle(&app);
    let menu = || {
        ElementHandle::find_by_element_id(&app, "FilmSection::film-format-menu")
            .next()
            .expect("the Format menu is drawn")
    };
    assert_eq!(menu().accessible_value().as_deref(), Some("35mm"));
    menu().invoke_accessible_default_action();
    crate::testing::settle(&app);
    let mut rows: Vec<ElementHandle> =
        ElementHandle::find_by_element_type_name(&app, "PopItem").collect();
    rows.sort_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y));
    let ids: Vec<String> = rows
        .iter()
        .map(|r| r.accessible_id().unwrap_or_default().to_string())
        .collect();
    let names: Vec<&str> = FilmFormat::ALL.iter().map(|f| f.name()).collect();
    assert_eq!(ids, names);
    let words: std::collections::BTreeSet<String> = rows
        .iter()
        .map(|r| r.accessible_label().unwrap_or_default().to_string())
        .collect();
    assert_eq!(words.len(), names.len(), "{words:?}");
    assert_eq!(rows[0].accessible_checked(), Some(true), "35 mm in force");
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::Return);
    crate::testing::settle(&app);
    assert_eq!(app.get_film_format(), "6x6");
    assert_eq!(menu().accessible_value().as_deref(), Some("6x6"));
    assert_eq!(read_edit(&app, &edit, None).film.format, FilmFormat::SixSix);
}

/// The film stock menu lists its stocks under a heading for each kind
/// (color negatives, then slides), a menu of one kind (the made pack's
/// one paper) under none; the keys pass over a heading, which is said
/// as words and is no choice, and a pick under one reaches the edit.
#[test]
fn the_stock_menus_group_their_stocks_under_headings() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let pack = film::made_pack();
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_collapsed_film(false);
    offer(&app, pack.clone());
    app.set_panel_tab("Film".into());
    let lines = |m: ModelRc<MenuOption>| -> Vec<(bool, String)> {
        slint::Model::iter(&m)
            .map(|o| (o.head, if o.head { o.label } else { o.key }.to_string()))
            .collect()
    };
    let negatives = lines(app.get_film_negatives());
    assert_eq!(
        negatives,
        [
            (true, crate::tr!("COLOR NEGATIVE")),
            (false, "test_film".into()),
            (true, crate::tr!("SLIDE")),
            (false, "test_slide".into()),
        ]
    );
    assert_eq!(lines(app.get_film_papers()), [(false, "test_paper".into())]);

    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_paper".into(),
        base: Some(0.0),
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    crate::testing::settle(&app);
    ElementHandle::find_by_element_id(&app, "FilmSection::film-negative-menu")
        .next()
        .expect("the film stock menu")
        .invoke_accessible_default_action();
    crate::testing::settle(&app);
    let by_y = |type_name: &str| {
        let mut found: Vec<ElementHandle> =
            ElementHandle::find_by_element_type_name(&app, type_name).collect();
        found.sort_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y));
        found
    };
    let heads = by_y("PopHead");
    let rows = by_y("PopItem");
    let words: Vec<String> = heads
        .iter()
        .map(|h| h.accessible_label().unwrap_or_default().to_string())
        .collect();
    assert_eq!(words, [crate::tr!("COLOR NEGATIVE"), crate::tr!("SLIDE")]);
    assert!(
        heads
            .iter()
            .all(|h| h.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Text)),
        "a heading is said as words, not as a choice"
    );
    let ids: Vec<String> = rows
        .iter()
        .map(|r| r.accessible_id().unwrap_or_default().to_string())
        .collect();
    assert_eq!(ids, ["test_film", "test_slide"]);
    let y = |e: &ElementHandle| e.absolute_position().y;
    assert!(y(&heads[0]) < y(&rows[0]) && y(&rows[0]) < y(&heads[1]) && y(&heads[1]) < y(&rows[1]));
    assert_eq!(
        rows[0].accessible_checked(),
        Some(true),
        "the stock in force"
    );

    // Down reaches the first stock past its heading, Down again the
    // slide past the second, and Return picks it.
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::settle(&app);
    crate::testing::press(&app, Key::Return);
    crate::testing::settle(&app);
    assert!(by_y("PopItem").is_empty(), "the pick shut the menu");
    assert_eq!(app.get_film_negative(), "test_slide");
    assert_eq!(read_edit(&app, &edit, None).film.negative, "test_slide");
}

/// The Film tab with NEGATIVE open, without the film data and with it,
/// and the Develop tab without NEGATIVE, drawn by Slint's software
/// renderer for the owner's eye. Run with
/// `GREYCARD_NEGATIVE_CAPTURES=DIR` and `--ignored`.
#[test]
#[ignore]
fn capture_the_negative_in_the_film_tab() {
    let Some(dir) = std::env::var_os("GREYCARD_NEGATIVE_CAPTURES") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::testing::drawing_backend();
    let app = window(1);
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let shot = |app: &App, name: &str| {
        app.window()
            .set_size(slint::LogicalSize::new(1600.0, 1800.0));
        for _ in 0..8 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
            crate::testing::settle(app);
        }
        let s = app.window().take_snapshot().expect("a drawing backend");
        image::RgbaImage::from_raw(s.width(), s.height(), s.as_bytes().to_vec())
            .unwrap()
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    };
    app.set_raw_input(true);
    app.set_film_available(false);
    app.set_film_offered(false);
    app.set_collapsed_negative(false);
    app.set_collapsed_film(false);
    app.set_negative_enabled(true);
    app.set_panel_tab("Film".into());
    shot(&app, "1-film-tab-without-the-data");
    app.set_film_available(true);
    shot(&app, "2-film-tab-with-the-data");
    app.set_panel_tab("Develop".into());
    shot(&app, "3-develop-tab");
}

/// Film switched on for the first time on a large picture starts at the
/// format its size picks: in the edit, in the menu, and in the history's
/// step, one step that undo takes back. From there it is the edit's own:
/// 35 mm picked by hand stays through the switch.
#[test]
fn a_first_switch_on_picks_a_larger_format_for_a_large_picture() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, film::made_pack());
    sized(&state, (21_016, 11_608));
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, None);
    assert_eq!(read_edit(&app, &plain, None).film, plain.film);
    let before = state.borrow().sidecars[0].states();
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    assert_eq!(app.get_film_format(), "6x9");
    assert_eq!(state.borrow().develop.edit.film.format, FilmFormat::SixNine);
    let recorded = || {
        let st = state.borrow();
        st.sidecars[0].states() > before && st.sidecars[0].current().film.base.is_some()
    };
    assert!(until(&app, recorded), "the step never landed");
    {
        let st = state.borrow();
        let line = &st.sidecars[0].line;
        assert_eq!(line.states(), before + 1, "one step");
        assert_eq!(line.current().film.format, FilmFormat::SixNine);
        assert_eq!(
            line.describe(line.position()).as_deref(),
            Some("Film on, Film format 120 (6 × 9)")
        );
    }
    app.invoke_undo();
    assert!(state.borrow().develop.edit.film.is_default());
    assert_eq!(app.get_film_format(), "35mm");
    app.invoke_redo();
    assert_eq!(app.get_film_format(), "6x9");
    for (enabled, format) in [(true, "35mm"), (false, "35mm"), (true, "35mm")] {
        app.set_film_enabled(enabled);
        app.set_film_format(format.into());
        app.invoke_develop_changed();
        let film = state.borrow().develop.edit.film.clone();
        assert_eq!((film.enabled, film.format), (enabled, FilmFormat::Mm35));
    }
}

/// An edit that has its film already, with no format written, is a 35 mm
/// one on a large picture too: shown, moved, and switched off and on.
#[test]
fn an_edit_with_its_film_keeps_35_mm_on_a_large_picture() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, film::made_pack());
    sized(&state, (21_016, 11_608));
    let mut edit = state.borrow().develop.edit.clone();
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_paper".into(),
        base: Some(0.0),
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    assert_eq!(app.get_film_format(), "35mm");
    assert_eq!(read_edit(&app, &edit, None).film, edit.film);
    app.set_film_exposure(0.5);
    assert_eq!(read_edit(&app, &edit, None).film.format, FilmFormat::Mm35);
    edit.film.enabled = false;
    show_edit(&state.borrow(), &edit, &app, None);
    app.set_film_enabled(true);
    assert_eq!(read_edit(&app, &edit, None).film.format, FilmFormat::Mm35);
}

/// A size the open has not said yet is read from the raw's own header at
/// the switch; an ordinary picture, and a file that will not say, start
/// at 35 mm.
#[test]
fn a_switch_on_before_the_size_is_known_reads_the_header() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, film::made_pack());
    let plain = state.borrow().develop.edit.clone();
    let switched_on = || {
        show_edit(&state.borrow(), &plain, &app, None);
        app.set_film_enabled(true);
        read_edit(&app, &plain, None).film.format
    };
    let scratch = greycard_core::testing::Scratch::new("film-format-header");
    let raw = scratch.path().join("pano.dng");
    let dng = greycard_core::testing::own_render::linear_dng_sized(12_000, 8);
    std::fs::write(&raw, dng).unwrap();
    FRAME.with(|f| *f.borrow_mut() = Some((raw, None)));
    assert_eq!(switched_on(), FilmFormat::SixSix);
    let gone = scratch.path().join("gone.dng");
    FRAME.with(|f| *f.borrow_mut() = Some((gone, None)));
    assert_eq!(switched_on(), FilmFormat::Mm35);
    sized(&state, (6000, 4000));
    assert_eq!(switched_on(), FilmFormat::Mm35);
}

/// The open frame's size, as its open says it.
fn sized(state: &std::rc::Rc<crate::Shared>, size: (u32, u32)) {
    let mut st = state.borrow_mut();
    let path = st.path_of(0).clone();
    st.develop.opened_sizes.retain(|(p, _)| *p != path);
    st.develop.opened_sizes.push((path, Some(size)));
    panel_frame(&st, Some(0));
}
