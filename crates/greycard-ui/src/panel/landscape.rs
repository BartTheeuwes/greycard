//! The Landscape button. Pressed, the sky's model runs once on the
//! picture's preview (or not at all, when a Sky or the button already
//! ran it on this develop), and a menu opens of only what it found:
//! the sky when the sky's gate passes, and the water, foliage,
//! mountains and buildings whose own gates pass, the largest first.
//! Picking one makes that shape as the Sky button makes a sky. When
//! nothing passes, nothing opens and the status line says so.

use std::path::PathBuf;
use std::rc::Rc;

use greycard_ai::landscape::Offer;
use greycard_edit::mask::{Component, Mode, Shape};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::panel::assets::offer_model;
use crate::panel::edit::{read_edit, show_edit};
use crate::panel::mask::{Step, name_first_shape, step};
use crate::worker::Job;
use crate::{App, Shared, State, WORKER, tr};

/// The mask the button was pressed on, by id, and the mode a shape
/// picked from its menu joins by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pending {
    pub(crate) id: u64,
    pub(crate) mode: Mode,
}

pub(crate) use greycard_engine::ai::{kind_of, words_of};

/// The sky's model's step: ask, offer it, or wait. A Landscape shape
/// wants the prior alone.
fn model_step(st: &State) -> Option<Step> {
    let shape = Shape::of_kind("Water");
    let store = st.develop.store.clone();
    let have = |m: &greycard_ai::Model| store.as_ref().is_some_and(|s| s.have(m));
    let sheet_free = st.sheets.fetch.is_none() && !st.sheets.fetching;
    step(
        &shape,
        have,
        crate::ai::providers(),
        &st.sheets.declined,
        &st.sheets.fetch_failed,
        sheet_free,
        |_| false,
    )
}

/// The button, on the chosen mask, the shape it makes to join by
/// `mode`: what the model finds is asked for, the model offered first
/// if it is not downloaded. Whether a develop is due, from the
/// dropper the press put down (`mask::put_down`).
pub(crate) fn pressed(st: &mut State, app: &App, mode: &str) -> bool {
    let Some(a) = st
        .develop
        .target
        .and_then(|i| st.develop.edit.adjustments.get(i))
    else {
        return false;
    };
    // A mask's first shape is always Add, as the other buttons have it.
    let mode = if a.mask.components.is_empty() {
        Mode::Add
    } else {
        Mode::from_name(mode).unwrap_or_default()
    };
    let id = a.id;
    // Whatever else was in hand is put down, by the one way.
    let develop = crate::panel::mask::put_down(st, app);
    st.develop.landscape_offer = None;
    st.develop.landscape_pending = Some(Pending { id, mode });
    st.develop.landscape_asked = false;
    resume(st, app);
    develop
}

/// A press waiting goes on as the model's state allows: asked for with
/// the model in the store; its model offered when the sheet is free;
/// let go, and said why, when it was declined or could not be fetched
/// this session; else it waits for the download or the sheet in hand,
/// and says so. Again whenever a download ends.
pub(crate) fn resume(st: &mut State, app: &App) {
    if st.develop.landscape_pending.is_none() {
        return;
    }
    match model_step(st) {
        // The model is here and the runtime can be fetched: offered
        // first, and this goes on again once it lands.
        Some(Step::Ask(_))
            if crate::panel::assets::runtime_first(
                st,
                app,
                crate::panel::assets::AfterRuntime::Nothing,
            ) => {}
        Some(Step::Ask(_)) => ask(st, app),
        Some(Step::Offer(model, falls_back)) => offer_model(st, app, model, falls_back),
        _ if st.sheets.declined.contains(&greycard_ai::SKY.id) => {
            st.develop.landscape_pending = None;
            app.set_status(declined().into());
        }
        _ if st.sheets.fetch_failed.contains(&greycard_ai::SKY.id) => {
            st.develop.landscape_pending = None;
            app.set_status(tr!("the Sky model could not be fetched this session").into());
        }
        _ => app.set_status(waiting().into()),
    }
}

/// The status line for a press that waits on a download or a sheet.
pub(crate) fn waiting() -> String {
    tr!("the landscape is found once the download in hand is done")
}
/// And for one whose model was declined.
fn declined() -> String {
    tr!("without the Sky model no landscape can be found")
}

fn ask(st: &mut State, app: &App) {
    WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(Job::Landscape);
        }
    });
    // The model is at work from here: the status line's bar runs.
    st.develop.landscape_asked = true;
    app.set_status(tr!("finding the landscape...").into());
    app.window().request_redraw();
}

/// The sky's model arrived (or its offer was answered): a press
/// waiting on it goes on, or is let go.
pub(crate) fn model_answered(st: &mut State, app: &App, have: bool) {
    if st.develop.landscape_pending.is_none() {
        return;
    }
    if have {
        ask(st, app);
    } else {
        st.develop.landscape_pending = None;
        app.set_status(declined().into());
    }
}

/// What the model found, for the press waiting on it: its menu opens
/// over the button, or, with nothing found, the status line says so.
/// An answer for a picture no longer open, or with no press waiting,
/// is let go.
pub(crate) fn found(
    st: &mut State,
    app: &App,
    file: Option<PathBuf>,
    offers: Result<(Vec<Offer>, &'static str, f64), String>,
) {
    // Another picture's: the press waiting is left for its own answer.
    if let Some(f) = &file
        && !crate::panel::browser::is_open_file(st, f)
    {
        return;
    }
    let Some(pending) = st.develop.landscape_pending.take() else {
        return;
    };
    let open = st.current.and_then(|c| st.path_at(c)).cloned();
    let (offers, provider, seconds) = match offers {
        Ok(o) => o,
        Err(e) => {
            tracing::error!("Landscape: {e}");
            app.set_status(tr!("Landscape: {e}", e = e).into());
            return;
        }
    };
    let words: Vec<slint::SharedString> = offers.iter().map(|o| words_of(o).into()).collect();
    let kinds: Vec<slint::SharedString> = offers.iter().map(|o| kind_of(o).into()).collect();
    app.set_landscape_offers(ModelRc::new(VecModel::from(words)));
    app.set_landscape_kinds(ModelRc::new(VecModel::from(kinds)));
    if offers.is_empty() {
        let note = crate::ai::none_found_note("landscape", open.as_deref());
        crate::panel::plate::say_not_found(st, app, note);
        return;
    }
    st.develop.landscape_offer = Some(pending);
    app.set_landscape_menu_shown(true);
    let n = offers.len();
    app.set_status(
        tr!(
            "{n} shape found on {provider} in {seconds} s"
                | "{n} shapes found on {provider} in {seconds} s" % n,
            provider = provider,
            seconds = format!("{seconds:.2}")
        )
        .into(),
    );
}

/// The status while a shape of `kind` is found: a whole sentence a
/// kind, since "finding the {}..." with a noun dropped in does not
/// translate (the noun's article and gender are the sentence's).
fn finding(kind: &str) -> String {
    match kind {
        "Sky" => tr!("finding the sky..."),
        "Water" => tr!("finding the water..."),
        "Foliage" => tr!("finding the foliage..."),
        "Mountain" => tr!("finding the mountain..."),
        "Building" => tr!("finding the building..."),
        _ => tr!("finding the landscape..."),
    }
}

/// A shape picked from the menu, by kind, into the mask the button was
/// pressed on; whether the edit changed.
pub(crate) fn chosen(st: &mut State, app: &App, kind: &str) -> bool {
    let Some(pending) = st.develop.landscape_offer.take() else {
        return false;
    };
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    st.develop.edit = edit;
    let Some((index, a)) = st
        .develop
        .edit
        .adjustments
        .iter_mut()
        .enumerate()
        .find(|(_, a)| a.id == pending.id)
    else {
        return false;
    };
    let mode = if a.mask.components.is_empty() {
        Mode::Add
    } else {
        pending.mode
    };
    a.mask.components.push(Component {
        shape: Shape::of_kind(kind),
        mode,
        invert: false,
        enabled: true,
    });
    let named = name_first_shape(a, kind).then(|| a.name.clone());
    let which = a.mask.components.len() - 1;
    st.develop.tried.insert((a.id, which), named);
    st.develop.fresh_mask = None;
    st.develop.target = Some(index);
    app.set_component(which as i32);
    show_edit(st, &st.develop.edit, app, st.develop.target);
    crate::panel::mask::shape_landed(st, app);
    app.set_status(finding(kind).into());
    true
}

/// Whether the menu `found` raised still opens, asked a turn later as
/// it is about to: its offer not gone (`stopped`) and its mask still
/// there.
pub(crate) fn menu_wanted(st: &State) -> bool {
    st.develop
        .landscape_offer
        .is_some_and(|p| st.develop.edit.adjustments.iter().any(|a| a.id == p.id))
}

/// Escape, another mask, another tab or another picture: the press
/// waiting and the menu's offer go.
pub(crate) fn stopped(st: &mut State) {
    st.develop.landscape_pending = None;
    // And a shape waiting on its model's answer is the user's to keep.
    st.develop.fresh_learned = None;
    st.develop.landscape_offer = None;
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_find_landscape(move |mode| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::mask::offer_again(&mut state.borrow_mut(), "Landscape");
            if pressed(&mut state.borrow_mut(), &app, mode.as_str()) {
                app.invoke_develop_changed();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_add_landscape(move |kind| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let changed = chosen(&mut state.borrow_mut(), &app, kind.as_str());
            if changed {
                app.invoke_view_changed();
            }
        });
    }
    {
        let state = state.clone();
        app.on_landscape_menu_wanted(move || menu_wanted(&state.borrow()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{folder, state_for, window};
    use crate::worker::{Outcome, Worker};
    use greycard_ai::landscape::Group;
    use greycard_ai::landscape::Kind;
    use greycard_edit::mask::Mask;
    use slint::Model;

    /// A window on the Masks tab with one empty mask chosen.
    fn masks() -> (App, Rc<Shared>, Rc<Worker>) {
        let app = window(1);
        let (state, worker) = state_for(&app, folder(1));
        app.set_panel_tab("Masks".into());
        {
            let mut st = state.borrow_mut();
            st.develop.edit.adjustments.push(greycard_edit::Adjustment {
                id: 1,
                name: "Mask 1".into(),
                enabled: true,
                mask: Mask::default(),
                look: Default::default(),
                quick_brush: None,
                opacity: 1.0,
            });
            st.develop.target = Some(0);
        }
        {
            let st = state.borrow();
            crate::panel::edit::show_edit(&st, &st.develop.edit, &app, Some(0));
        }
        (app, state, worker)
    }

    fn shapes(st: &State) -> Vec<Shape> {
        st.develop.edit.adjustments[0]
            .mask
            .components
            .iter()
            .map(|c| c.shape.clone())
            .collect()
    }

    fn coast() -> Vec<Offer> {
        vec![
            Offer {
                kind: Kind::Group(Group::Foliage),
                area: 0.33,
            },
            Offer {
                kind: Kind::Sky,
                area: 0.25,
            },
            Offer {
                kind: Kind::Group(Group::Water),
                area: 0.166,
            },
        ]
    }

    fn strings(m: ModelRc<slint::SharedString>) -> Vec<String> {
        (0..m.row_count())
            .map(|i| m.row_data(i).unwrap().to_string())
            .collect()
    }

    /// Every kind the landscape offers, the sky and each group, has a
    /// "finding the ..." line of its own, none falling to the general one.
    #[test]
    fn every_kind_has_its_finding_line() {
        for kind in std::iter::once(Kind::Sky).chain(Group::ALL.into_iter().map(Kind::Group)) {
            let word = kind_of(&Offer { kind, area: 0.0 });
            let said = finding(word);
            assert_ne!(said, finding("Nothing"), "{word}");
            assert!(said.contains(&word.to_lowercase()), "{word}: {said}");
        }
    }

    #[test]
    fn an_offer_reads_as_its_kind_and_its_share() {
        let words: Vec<String> = coast().iter().map(words_of).collect();
        assert_eq!(words, ["Foliage 33%", "Sky 25%", "Water 17%"]);
        let tiny = Offer {
            kind: Kind::Group(Group::Building),
            area: 0.003,
        };
        assert_eq!(words_of(&tiny), "Building 1%");
        for g in Group::ALL {
            let kind = kind_of(&Offer {
                kind: Kind::Group(g),
                area: 0.1,
            });
            assert!(
                matches!(Shape::of_kind(kind), Shape::Landscape { .. }),
                "{kind}"
            );
        }
    }

    /// What was found goes on the menu, in the order found, and the
    /// menu opens; a pick makes that shape in the mask the button was
    /// pressed on, named for it as a first shape is, and asks for its
    /// raster as the Sky button's does.
    #[test]
    fn what_is_found_is_offered_and_a_pick_makes_it() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        st.develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Subtract,
        });
        found(&mut st, &app, None, Ok((coast(), "WebGPU", 0.42)));
        assert!(st.develop.landscape_pending.is_none());
        assert_eq!(
            strings(app.get_landscape_offers()),
            ["Foliage 33%", "Sky 25%", "Water 17%"]
        );
        assert_eq!(
            strings(app.get_landscape_kinds()),
            ["Foliage", "Sky", "Water"]
        );
        assert!(app.get_landscape_menu_shown());
        assert_eq!(app.get_status(), "3 shapes found on WebGPU in 0.42 s");
        assert!(chosen(&mut st, &app, "Water"));
        // The mask's first shape is Add, whatever the row said.
        let c = &st.develop.edit.adjustments[0].mask.components[0];
        assert_eq!(c.shape, Shape::of_kind("Water"));
        assert_eq!(c.mode, Mode::Add);
        assert_eq!(st.develop.edit.adjustments[0].name, "Water 1");
        assert_eq!(app.get_status(), "finding the water...");
        // The menu's offer is spent: a second pick from a stale menu
        // makes nothing.
        assert!(!chosen(&mut st, &app, "Foliage"));
        assert_eq!(shapes(&st).len(), 1);
        // Pressed again, the sky from it is a sky, joined by the mode
        // the button was pressed with.
        st.develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Subtract,
        });
        found(&mut st, &app, None, Ok((coast(), "WebGPU", 0.01)));
        assert!(chosen(&mut st, &app, "Sky"));
        let c = &st.develop.edit.adjustments[0].mask.components[1];
        assert_eq!(c.shape, Shape::Sky { picks: Vec::new() });
        assert_eq!(c.mode, Mode::Subtract);
    }

    #[test]
    fn nothing_found_says_so_and_opens_nothing() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        app.set_status("finding the landscape...".into());
        st.develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Add,
        });
        found(&mut st, &app, None, Ok((Vec::new(), "CPU", 0.3)));
        assert!(!app.get_landscape_menu_shown());
        assert!(st.develop.landscape_offer.is_none());
        let said = crate::testing::toast(&app);
        assert!(said.starts_with("no landscape found in "), "{said}");
        assert_eq!(
            crate::testing::toast_kind(&app),
            Some(crate::ToastKind::Warning)
        );
        assert_eq!(app.get_status(), "", "the finding line goes");
        assert!(shapes(&st).is_empty());
    }

    /// An answer nobody waits on, or for a picture no longer open, is
    /// let go: no menu over another picture.
    #[test]
    fn an_answer_for_another_picture_or_no_press_is_let_go() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        found(&mut st, &app, None, Ok((coast(), "CPU", 0.3)));
        assert!(!app.get_landscape_menu_shown() && st.develop.landscape_offer.is_none());
        st.develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Add,
        });
        found(
            &mut st,
            &app,
            Some(PathBuf::from("/elsewhere/another.CR3")),
            Ok((coast(), "CPU", 0.3)),
        );
        assert!(!app.get_landscape_menu_shown() && st.develop.landscape_offer.is_none());
        // Escape puts a press down with the rest.
        st.develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Add,
        });
        crate::panel::parts::stopped(&mut st);
        assert!(st.develop.landscape_pending.is_none());
    }

    /// Delivered as the worker delivers it: the menu's model and its
    /// raise, through the deliver path.
    #[test]
    fn the_worker_s_answer_reaches_the_menu() {
        let (app, state, _worker) = masks();
        state.borrow_mut().develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Add,
        });
        crate::panel::deliver::deliver(
            &app,
            Outcome::Landscape {
                file: None,
                offers: Ok((coast(), "CPU", 0.2)),
            },
        );
        assert_eq!(app.get_landscape_offers().row_count(), 3);
        assert!(state.borrow().develop.landscape_offer.is_some());
    }

    /// The window's open popups.
    fn popups(app: &App) -> usize {
        slint::private_unstable_api::re_exports::WindowInner::from_pub(app.window())
            .active_popups()
            .len()
    }

    /// Turns of the event loop: the one that starts the menu's timer
    /// (the raise's change is seen) and the one it is due on.
    fn a_turn() {
        for _ in 0..2 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
            slint::platform::update_timers_and_animations();
        }
    }

    /// The masks window with the mask's buttons shown and a press
    /// waiting, the answer delivered as the worker delivers it.
    fn answered() -> (App, Rc<Shared>, Rc<Worker>) {
        let (app, state, worker) = masks();
        app.set_target(1);
        a_turn();
        state.borrow_mut().develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Add,
        });
        crate::panel::deliver::deliver(
            &app,
            Outcome::Landscape {
                file: None,
                offers: Ok((coast(), "CPU", 0.2)),
            },
        );
        (app, state, worker)
    }

    /// The menu opens from a timer a turn after the answer, not from
    /// the change it raised, and is over the button then.
    #[test]
    fn the_menu_opens_a_turn_after_the_answer() {
        let (app, _state, _worker) = answered();
        assert_eq!(popups(&app), 0, "none yet");
        // The turn whose change handlers see the raise: still none.
        slint::platform::update_timers_and_animations();
        assert_eq!(popups(&app), 0, "not from the change");
        a_turn();
        assert_eq!(popups(&app), 1, "the menu is up");
        assert!(app.get_menu_up(), "the menu took the keys' focus");
        assert!(!app.get_landscape_menu_shown(), "the raise is spent");
    }

    /// The mask deleted between the answer and the turn: no menu opens
    /// for it, nor over the next mask chosen, the raise spent there.
    #[test]
    fn no_menu_opens_for_a_mask_deleted_in_between() {
        let (app, state, _worker) = answered();
        crate::testing::delete_mask(&app);
        assert!(state.borrow().develop.edit.adjustments.is_empty());
        a_turn();
        assert_eq!(popups(&app), 0);
        {
            let mut st = state.borrow_mut();
            st.develop.edit.adjustments.push(greycard_edit::Adjustment {
                id: 2,
                name: "Mask 2".into(),
                ..Default::default()
            });
            st.develop.target = Some(0);
        }
        {
            let st = state.borrow();
            crate::panel::edit::show_edit(&st, &st.develop.edit, &app, Some(0));
        }
        a_turn();
        assert_eq!(popups(&app), 0);
        assert!(!app.get_landscape_menu_shown());
        // Put down with Escape in between, the mask and its button
        // still there: the same.
        let (app, state, _worker) = answered();
        app.invoke_stop_placing();
        assert!(state.borrow().develop.landscape_offer.is_none());
        a_turn();
        assert_eq!(popups(&app), 0);
        assert!(!app.get_landscape_menu_shown());
    }

    /// Landscape sits after Background, on the empty tab and in the
    /// shape menu, and its menu is what was found, each entry making
    /// its kind.
    #[test]
    fn landscape_follows_background_and_its_menu_is_what_was_found() {
        let slint = greycard_slint::MASK_SLINT;
        let (before, button) = slint
            .split_once("landscape-button := PanelButton {")
            .expect("the empty tab's button");
        let previous = before.rsplit("PanelButton {").next().unwrap();
        assert!(previous.contains("@tr(\"Background\")"), "{previous}");
        assert!(button.contains("text: @tr(\"Landscape\");"));
        assert!(button.contains("mountain.svg"));
        assert!(button.contains("root.create-with-landscape()"));
        let menus = greycard_slint::MASK_MENUS_SLINT;
        let (before, _) = menus
            .split_once("root.landscape-picked();")
            .expect("the shape menu's entry");
        let previous = before.rsplit("PopItem {").nth(1).unwrap();
        assert!(previous.contains("@tr(\"Background\")"), "{previous}");
        assert!(slint.contains("landscape-picked => { root.find-landscape(root.pending-op); }"));
        let menu = slint.split("landscape-menu := PopMenu {").nth(1).unwrap();
        assert!(menu.contains("for offer[i] in root.landscape-offers: PopItem"));
        assert!(menu.contains("root.add-landscape(root.landscape-kinds[i])"));
    }

    /// Pressed with no model in the store and none to offer this
    /// session: said, and nothing waits.
    #[test]
    fn a_press_without_the_model_says_so() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        st.develop.store = None;
        st.sheets.declined.push(greycard_ai::SKY.id);
        pressed(&mut st, &app, "Add");
        assert!(st.develop.landscape_pending.is_none());
        assert_eq!(
            app.get_status(),
            "without the Sky model no landscape can be found"
        );
    }

    /// Pressed while a download runs: the press waits and says so, and
    /// when the download ends it goes on as the model's state allows,
    /// here let go, the Sky model's fetch having failed.
    #[test]
    fn a_press_during_a_download_waits_for_it() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        st.develop.store = None;
        st.sheets.fetching = true;
        pressed(&mut st, &app, "Add");
        assert!(st.develop.landscape_pending.is_some(), "the press waits");
        assert_eq!(
            app.get_status(),
            "the landscape is found once the download in hand is done"
        );
        st.sheets.fetching = false;
        st.sheets.fetch_failed.push(greycard_ai::SKY.id);
        resume(&mut st, &app);
        assert!(st.develop.landscape_pending.is_none());
        assert_eq!(
            app.get_status(),
            "the Sky model could not be fetched this session"
        );
    }

    /// A Landscape press before its frame's file moved twice: what was
    /// found on an earlier path is the frame's and is offered; another
    /// file's answer leaves the press waiting.
    #[test]
    fn a_landscape_press_before_two_moves_is_offered() {
        let (app, state, worker) = masks();
        let mut st = state.borrow_mut();
        st.develop.landscape_pending = Some(Pending {
            id: 1,
            mode: Mode::Add,
        });
        let paths = crate::testing::open_and_follow(
            &mut st,
            &app,
            &worker,
            &["/nowhere/B.CR3", "/nowhere/C.CR3"],
        );
        found(
            &mut st,
            &app,
            Some(std::path::PathBuf::from("/nowhere/other.CR3")),
            Ok((coast(), "CPU", 0.1)),
        );
        assert!(st.develop.landscape_pending.is_some(), "still waiting");
        assert!(!app.get_landscape_menu_shown());
        found(
            &mut st,
            &app,
            Some(paths[0].clone()),
            Ok((coast(), "CPU", 0.1)),
        );
        assert!(st.develop.landscape_pending.is_none());
        assert!(app.get_landscape_menu_shown());
    }
}
