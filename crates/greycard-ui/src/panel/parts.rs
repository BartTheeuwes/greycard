//! The People menu and the person a part is of. A part chosen from the
//! masks panel's menu on a picture of one person is made at once, as
//! Subject is, and is that person's, remembered as a pick is; on a
//! picture of no one it is made at once and is everyone's. On a
//! picture of more, the people are outlined and the next click picks
//! one, or All people takes everyone. A part that lands on a picture
//! where its person is not settled, pasted or synced there, asks the
//! same way, its guess outlined more strongly; one whose person is not
//! there at all asks too, with no guess, saying it was made for someone
//! else. A click there picks the person for this picture's copy alone.

use std::path::PathBuf;
use std::rc::Rc;

use crate::tr;
use greycard_edit::mask::{Component, Mode, PARTS, PartKind, Person, Route, Shape};
use slint::ComponentHandle;

use crate::ai::{Ask, Asking, Candidate, Key};
use crate::panel::assets::offer_model;
use crate::panel::edit::{read_edit, show_edit};
use crate::panel::mask::{Step, name_first_shape, step};
use crate::panel::viewport::{source_known, source_to_view, view_to_source};
use crate::worker::Job;
use crate::{App, PersonBox, Shared, State, WORKER};

/// What the placing state is called while a person is to be picked.
pub(crate) const PICKING: &str = "Part";

/// A part chosen from the menu, waiting on the people on the picture
/// (or on its model's download first).
#[derive(Debug, Clone)]
pub(crate) struct Pending {
    /// The adjustment it goes into, by id.
    pub(crate) id: u64,
    pub(crate) part: &'static PartKind,
    pub(crate) mode: Mode,
}

/// A person to be picked: for a new part, or for a placed one asking.
#[derive(Debug, Clone)]
pub(crate) struct Choosing {
    /// The adjustment, by id.
    pub(crate) id: u64,
    /// The part asking, by its index in the mask; none for a new part.
    pub(crate) component: Option<usize>,
    /// The new part's entry and mode.
    pub(crate) part: &'static PartKind,
    pub(crate) mode: Mode,
    pub(crate) ask: Ask,
}

/// The menu's entry by its label.
pub(crate) fn by_label(label: &str) -> Option<&'static PartKind> {
    PARTS.iter().find(|p| p.label == label)
}

/// What the status line says before a part is made: on the CPU, that
/// it takes a while; nothing otherwise.
fn before_run(route: &Route) -> Option<&'static str> {
    crate::ai::parts_on_cpu().then(|| crate::ai::part_on_cpu(route))
}

/// The status while the part labeled `label` is found: a whole sentence
/// a part, as the landscape's kinds have (`landscape::finding`), since
/// a noun dropped into one sentence does not translate.
fn finding(label: &str) -> String {
    match label {
        "Whole person" => tr!("finding the whole person..."),
        "Face" => tr!("finding the face..."),
        "Facial skin" => tr!("finding the facial skin..."),
        "Eyebrows" => tr!("finding the eyebrows..."),
        "Eyes" => tr!("finding the eyes..."),
        "Iris" => tr!("finding the iris..."),
        "Lips" => tr!("finding the lips..."),
        "Teeth" => tr!("finding the teeth..."),
        "Skin" => tr!("finding the skin..."),
        "Hair" => tr!("finding the hair..."),
        "Hands" => tr!("finding the hands..."),
        // Status line: the clothing on the upper body
        "Top" => tr!("finding the top..."),
        // Status line: the clothing on the lower body, trousers or a skirt
        "Bottoms" => tr!("finding the bottoms..."),
        "Shoes" => tr!("finding the shoes..."),
        "All clothing" => tr!("finding the all clothing..."),
        // Status line: a part of a person this version has no name for
        _ => tr!("finding the part..."),
    }
}

/// The People model's step for a part: ask, offer it, or wait.
fn part_step(st: &State, part: &PartKind) -> Option<Step> {
    let shape = Shape::of_kind(&format!("Part:{}", part.phrase));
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

/// A part chosen from the menu, by its label, into the chosen mask:
/// the people on the picture are found first, the model offered first
/// if it is not downloaded. Whether a develop is due, from the
/// dropper the part put down (`mask::put_down`).
pub(crate) fn chosen(st: &mut State, app: &App, label: &str, mode: &str) -> bool {
    let Some(part) = by_label(label) else {
        app.set_status(tr!("{label} is not on the People menu", label = label).into());
        return false;
    };
    let Some(index) = st.develop.target else {
        return false;
    };
    let Some(a) = st.develop.edit.adjustments.get(index) else {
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
    st.develop.part_pending = Some(Pending { id, part, mode });
    st.develop.people_asked = false;
    match part_step(st, part) {
        // The model is here and the runtime can be fetched: offered
        // first, the people found once it lands.
        Some(Step::Ask(_))
            if crate::panel::assets::runtime_first(
                st,
                app,
                crate::panel::assets::AfterRuntime::Nothing,
            ) => {}
        Some(Step::Ask(_)) => ask_people(st, app, part),
        Some(Step::Offer(model, falls_back)) => offer_model(st, app, model, falls_back),
        _ => {
            st.develop.part_pending = None;
            app.set_status(tr!("the People model is not downloaded").into());
        }
    }
    develop
}

fn ask_people(st: &mut State, app: &App, part: &PartKind) {
    WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(Job::People);
        }
    });
    // The model is at work from here: the status line's bar runs.
    st.develop.people_asked = true;
    let status =
        before_run(&part.route).map_or_else(|| tr!("finding the people..."), str::to_string);
    app.set_status(status.into());
    app.window().request_redraw();
}

/// The People model arrived (or its offer was answered): a part waiting
/// on it goes on, or is let go.
pub(crate) fn model_answered(st: &mut State, app: &App, have: bool) {
    let Some(part) = st.develop.part_pending.as_ref().map(|p| p.part) else {
        return;
    };
    if have {
        ask_people(st, app, part);
    } else {
        st.develop.part_pending = None;
        app.set_status(tr!("without the People model no person or part can be found").into());
    }
}

/// The people on the picture, for the part waiting on them: with one
/// the part is made at once and is theirs, kept as a person picked on a
/// group is (their signature, where their face is and the picture), so
/// pasted onto a picture of someone else it finds no one rather than
/// them; with none, at once and everyone's, there being no one to
/// remember; with more, the picking starts. Whether the edit changed,
/// for the caller to say so once it has let go of the state.
pub(crate) fn people_found(
    st: &mut State,
    app: &App,
    file: Option<PathBuf>,
    people: Result<(Vec<Candidate>, &'static str, f64), String>,
) -> bool {
    // Another picture since: its people are not this one's, and the
    // press waiting is left for its own answer.
    if let Some(f) = &file
        && !crate::panel::browser::is_open_file(st, f)
    {
        return false;
    }
    let Some(pending) = st.develop.part_pending.take() else {
        return false;
    };
    let (people, provider, seconds) = match people {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("People mask: {e}");
            app.set_status(tr!("People mask: {why}", why = e).into());
            return false;
        }
    };
    tracing::info!(
        "{} people found on {provider} in {seconds:.2} s",
        people.len()
    );
    match &people[..] {
        [] => return add(st, app, &pending, None),
        [one] => return add(st, app, &pending, Some(one.person())),
        _ => {}
    }
    st.develop.choosing = Some(Choosing {
        id: pending.id,
        component: None,
        part: pending.part,
        mode: pending.mode,
        ask: Ask {
            people,
            guess: None,
            why: Asking::Unsure,
        },
    });
    arm(st, app, &tr!("click the person, or All people"));
    false
}

fn arm(st: &mut State, app: &App, hint: &str) {
    app.set_placing_into(true);
    app.set_placing(PICKING.into());
    crate::panel::deliver::show_hint(app, st, hint);
    app.window().request_redraw();
}

/// The part into its adjustment, of `person` or of everyone; whether
/// it went in.
fn add(st: &mut State, app: &App, pending: &Pending, person: Option<Person>) -> bool {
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
    a.mask.components.push(Component {
        shape: Shape::Part {
            phrase: pending.part.phrase.to_string(),
            route: pending.part.route.clone(),
            person,
        },
        mode: pending.mode,
        invert: false,
        enabled: true,
    });
    let named = name_first_shape(a, pending.part.label).then(|| a.name.clone());
    let which = a.mask.components.len() - 1;
    st.develop.tried.insert((a.id, which), named);
    // Asked for from the menu: the Subject model its edge runs may be
    // offered beside it (`mask::ask_for`).
    st.sheets.edge_offer_due = crate::ai::takes_subject_edge(&a.mask.components[which].shape);
    st.develop.fresh_mask = None;
    st.develop.target = Some(index);
    app.set_component(which as i32);
    show_edit(st, &st.develop.edit, app, st.develop.target);
    crate::panel::mask::shape_landed(st, app);
    let status = before_run(&pending.part.route)
        .map(str::to_string)
        .unwrap_or_else(|| finding(pending.part.label));
    app.set_status(status.into());
    true
}

/// Put the person `person` (none: everyone) into the placed part
/// `component` of adjustment `id`, picked out of an ask of two or more
/// when `group`; whether it went in.
fn repick(
    st: &mut State,
    app: &App,
    id: u64,
    component: usize,
    person: Option<Person>,
    group: bool,
) -> bool {
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    st.develop.edit = edit;
    let Some(c) = st
        .develop
        .edit
        .adjustments
        .iter_mut()
        .find(|a| a.id == id)
        .and_then(|a| a.mask.components.get_mut(component))
    else {
        return false;
    };
    let before = c.shape.clone();
    if let Shape::Part {
        person: p,
        route,
        phrase,
    } = &mut c.shape
    {
        *p = person.clone();
        let route = route.clone();
        let label = greycard_edit::mask::part_of(phrase).map_or("", |k| k.label);
        let status = before_run(&route)
            .map(str::to_string)
            .unwrap_or_else(|| finding(label));
        st.develop.part_asks.remove(&(id, component));
        show_edit(st, &st.develop.edit, app, st.develop.target);
        app.set_status(status.into());
        // The other frames a paste or a sync took it to, offered.
        crate::panel::parts_all::picked(st, app, id, &before, person.as_ref(), group);
        return true;
    }
    false
}

/// A click on the picture while a person is to be picked: the person
/// under it, if any. None when no person is being picked; else whether
/// the edit changed.
pub(crate) fn pressed(st: &mut State, app: &App, x: f32, y: f32) -> Option<bool> {
    let choosing = st.develop.choosing.as_ref()?;
    let at = view_to_source(st, app, x, y);
    let (w, h) = st.develop.source_size;
    let aspect = if w > 0 { h as f32 / w as f32 } else { 1.0 };
    let Some(i) = crate::ai::picked(&choosing.ask.people, at, aspect) else {
        app.set_status(tr!("no one there: click a person, or All people").into());
        return Some(false);
    };
    let person = choosing.ask.people[i].person();
    let group = choosing.ask.people.len() > 1;
    let choosing = st.develop.choosing.take().expect("checked above");
    app.set_placing("".into());
    Some(match choosing.component {
        None => add(
            st,
            app,
            &Pending {
                id: choosing.id,
                part: choosing.part,
                mode: choosing.mode,
            },
            Some(person),
        ),
        Some(c) => repick(st, app, choosing.id, c, Some(person), group),
    })
}

/// All people, while a person is to be picked; whether the edit
/// changed.
pub(crate) fn all_people(st: &mut State, app: &App) -> bool {
    let Some(choosing) = st.develop.choosing.take() else {
        return false;
    };
    app.set_placing("".into());
    match choosing.component {
        None => add(
            st,
            app,
            &Pending {
                id: choosing.id,
                part: choosing.part,
                mode: choosing.mode,
            },
            None,
        ),
        Some(c) => repick(st, app, choosing.id, c, None, false),
    }
}

/// Escape, or anything else that puts the tool down: the picking and
/// any part waiting on its people go with it.
pub(crate) fn stopped(st: &mut State) {
    st.develop.choosing = None;
    st.develop.part_pending = None;
    // And a Landscape press, which waits on the picture the same way.
    crate::panel::landscape::stopped(st);
}

/// Another frame's edit on the panel: its people are not the last
/// picture's. The asks are keyed by adjustment and component, and a
/// part pasted across is the same shape on both frames, so the last
/// frame's ask would otherwise stand for this one's.
pub(crate) fn another_picture(st: &mut State) {
    stopped(st);
    st.develop.part_asks.clear();
    st.develop.part_dismissed.clear();
    st.develop.tried.clear();
}

/// A placed part asked which person it is of on this picture: kept,
/// and the picking armed when it is the chosen mask's on the Masks tab.
pub(crate) fn asked(st: &mut State, app: &App, key: Key, ask: Ask) {
    // The pick in hand for this part takes the fresh ask's people: the
    // picture's may have moved under it (`picture_changed`).
    if let Some(choosing) = st.develop.choosing.as_mut()
        && choosing.id == key.0
        && choosing.component == Some(key.1)
    {
        choosing.ask = ask.clone();
        let words = ask.words();
        st.develop.part_asks.insert(key, ask);
        arm(st, app, words);
        return;
    }
    st.develop.part_asks.insert(key, ask);
    rearm(st, app);
}

/// The open frame's picture was read again from new bytes
/// (`browser::reread_open`): the people found on the old pixels are
/// not its own. A new part's pick in hand finds them again, the part
/// still in hand, and picks again once they are found. A placed
/// part's asks go, the pick of one with them: the worker makes the
/// parts again on the new pixels and asks again where it is still
/// unsure, which arms the pick again; one it is now sure of asks
/// nothing.
pub(crate) fn picture_changed(st: &mut State, app: &App) {
    st.develop.part_asks.clear();
    let Some(choosing) = st.develop.choosing.take() else {
        return;
    };
    app.set_placing("".into());
    if choosing.component.is_none() {
        st.develop.part_pending = Some(Pending {
            id: choosing.id,
            part: choosing.part,
            mode: choosing.mode,
        });
        ask_people(st, app, choosing.part);
    }
}

/// The mask, by index, to choose for the picking when the Masks tab is
/// shown: the chosen one when a part of it asks, else the first with a
/// part that asks; none when nothing on the picture asks.
pub(crate) fn asking_mask(st: &State) -> Option<usize> {
    let asks = |i: usize, dismissed: bool| {
        st.develop.edit.adjustments.get(i).is_some_and(|a| {
            st.develop
                .part_asks
                .keys()
                .any(|k| k.0 == a.id && (dismissed || !st.develop.part_dismissed.contains(k)))
        })
    };
    // The mask chosen asks: it, whatever was put down. Else another
    // only for an ask not put down with Escape.
    st.develop
        .target
        .filter(|&t| asks(t, true))
        .or_else(|| (0..st.develop.edit.adjustments.len()).find(|&i| asks(i, false)))
}

/// Escape while a placed part asks: not brought back on its own.
pub(crate) fn dismissed(st: &mut State) {
    if let Some(Choosing {
        id,
        component: Some(c),
        ..
    }) = st.develop.choosing
    {
        st.develop.part_dismissed.insert((id, c));
    }
}

/// The picking for the chosen mask's part that asks, when there is one
/// and nothing else is in hand: on choosing the mask or the shape.
pub(crate) fn rearm(st: &mut State, app: &App) {
    if st.develop.placing.is_some()
        || st.develop.choosing.is_some()
        || !app.get_picking().is_empty()
        || app.get_panel_tab() != "Masks"
    {
        return;
    }
    let Some(a) = st
        .develop
        .target
        .and_then(|i| st.develop.edit.adjustments.get(i))
    else {
        return;
    };
    let chosen = crate::panel::mask::chosen_row(app, &a.mask);
    // The chosen shape first, then any of the mask's that asks.
    let key = chosen
        .into_iter()
        .chain(0..a.mask.components.len())
        .map(|c| (a.id, c))
        .find(|k| st.develop.part_asks.contains_key(k));
    let Some(key) = key else {
        return;
    };
    let Some(Shape::Part { phrase, .. }) = a.mask.components.get(key.1).map(|c| &c.shape) else {
        st.develop.part_asks.remove(&key);
        return;
    };
    let part = greycard_edit::mask::part_of(phrase).unwrap_or(&PARTS[0]);
    let ask = st.develop.part_asks[&key].clone();
    let words = ask.words();
    st.develop.choosing = Some(Choosing {
        id: key.0,
        component: Some(key.1),
        part,
        mode: Mode::Add,
        ask,
    });
    arm(st, app, words);
}

/// The people's outlines on the view while one is to be picked.
pub(crate) fn boxes(st: &State, app: &App) -> Vec<PersonBox> {
    let Some(choosing) = st.develop.choosing.as_ref().filter(|_| source_known(st)) else {
        return Vec::new();
    };
    choosing
        .ask
        .people
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // All four corners: a turn, a shear, or a keystone leaves
            // the box's sides off the view's.
            let [x0, y0, x1, y1] = p.face;
            let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
                .map(|(u, v)| source_to_view(st, app, u, v));
            let low = corners
                .iter()
                .fold((f32::MAX, f32::MAX), |m, c| (m.0.min(c.0), m.1.min(c.1)));
            let high = corners
                .iter()
                .fold((f32::MIN, f32::MIN), |m, c| (m.0.max(c.0), m.1.max(c.1)));
            PersonBox {
                x: low.0,
                y: low.1,
                w: high.0 - low.0,
                h: high.1 - low.1,
                guess: choosing.ask.guess == Some(i),
            }
        })
        .collect()
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_add_part(move |label, mode| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::mask::offer_again(&mut state.borrow_mut(), "Part");
            if chosen(&mut state.borrow_mut(), &app, label.as_str(), mode.as_str()) {
                app.invoke_develop_changed();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_all_people(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let changed = all_people(&mut state.borrow_mut(), &app);
            if changed {
                app.invoke_view_changed();
            }
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use greycard_edit::brush::Raster;
    use greycard_edit::mask::Mask;

    use super::*;
    use crate::testing::{folder, state_for, window};
    use crate::worker::{Outcome, Worker};

    /// Two people side by side, faces only, each known by a signature
    /// of their own.
    pub(crate) fn two() -> Vec<Candidate> {
        [[0.2, 0.1, 0.3, 0.25], [0.6, 0.1, 0.7, 0.25]]
            .into_iter()
            .enumerate()
            .map(|(i, face)| Candidate {
                face,
                at: [(face[0] + face[2]) / 2.0, (face[1] + face[3]) / 2.0],
                signature: greycard_edit::mask::Signature {
                    kind: "colors-1".into(),
                    values: vec![i as f32; 22],
                },
                body: None,
                picture: None,
            })
            .collect()
    }

    /// A window on the Masks tab with one empty mask chosen, over a
    /// picture 1200 by 800.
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
            st.develop.source_size = (1200, 800);
        }
        (app, state, worker)
    }

    fn pending(st: &mut State, label: &str) {
        st.develop.part_pending = Some(Pending {
            id: 1,
            part: by_label(label).unwrap(),
            mode: Mode::Add,
        });
    }

    fn shapes(st: &State) -> Vec<Shape> {
        st.develop.edit.adjustments[0]
            .mask
            .components
            .iter()
            .map(|c| c.shape.clone())
            .collect()
    }

    /// The view's point over a face's center.
    fn over(st: &State, app: &App, p: &Candidate) -> (f32, f32) {
        source_to_view(st, app, p.at[0], p.at[1])
    }

    /// A picture of one person never asks, and the part is hers: her
    /// signature, her face's place and her picture, as a pick on a
    /// group keeps them, never the everyone All people stores.
    #[test]
    fn a_part_on_a_picture_of_one_is_made_at_once_and_is_hers() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        pending(&mut st, "Iris");
        let mut her = two().remove(0);
        her.picture = Some("5e1d".into());
        assert!(people_found(
            &mut st,
            &app,
            None,
            Ok((vec![her.clone()], "CPU", 0.1))
        ));
        let Shape::Part {
            phrase,
            route,
            person: Some(p),
        } = &shapes(&st)[0]
        else {
            panic!("a part of her: {:?}", shapes(&st));
        };
        assert_eq!((phrase.as_str(), route), ("iris of the eye", &Route::Eye));
        assert_eq!(*p, her.person());
        assert_eq!(p.picture.as_deref(), Some("5e1d"));
        assert_eq!(p.at, her.at);
        assert_ne!(shapes(&st)[0], Shape::of_kind("Part:iris of the eye"));
        assert!(st.develop.choosing.is_none() && st.develop.part_pending.is_none());
        assert_eq!(app.get_placing(), "");
        assert!(boxes(&st, &app).is_empty(), "no one outlined");
        assert_eq!(st.develop.edit.adjustments[0].name, "Iris 1");
        // A face no body went with is remembered the same way.
        pending(&mut st, "Lips");
        let bodiless = two().remove(1);
        assert!(bodiless.body.is_none());
        assert!(people_found(
            &mut st,
            &app,
            None,
            Ok((vec![bodiless.clone()], "CPU", 0.1))
        ));
        assert!(matches!(
            &shapes(&st)[1],
            Shape::Part { person: Some(p), .. } if *p == bodiless.person()
        ));
        // Nobody at all: no one to remember, everyone's.
        pending(&mut st, "Hair");
        assert!(people_found(
            &mut st,
            &app,
            None,
            Ok((Vec::new(), "CPU", 0.1))
        ));
        assert_eq!(shapes(&st)[2], Shape::of_kind("Part:hair"));
    }

    #[test]
    fn a_part_on_a_picture_of_two_waits_for_the_person_picked() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        pending(&mut st, "Lips");
        assert!(!people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1))));
        assert!(shapes(&st).is_empty(), "nothing made before the pick");
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(app.get_status(), "click the person, or All people");
        let outlined = boxes(&st, &app);
        assert_eq!(outlined.len(), 2);
        assert!(outlined.iter().all(|b| !b.guess && b.w > 0.0 && b.h > 0.0));
        // A click on no one keeps the picking.
        let (x, y) = source_to_view(&st, &app, 0.95, 0.6);
        assert_eq!(pressed(&mut st, &app, x, y), Some(false));
        assert!(st.develop.choosing.is_some());
        // A click on the second face picks her.
        let people = two();
        let (x, y) = over(&st, &app, &people[1]);
        assert_eq!(pressed(&mut st, &app, x, y), Some(true));
        assert_eq!(
            shapes(&st),
            [Shape::Part {
                phrase: "lips".into(),
                route: Route::Mouth,
                person: Some(people[1].person()),
            }]
        );
        assert!(st.develop.choosing.is_none());
        assert_eq!(app.get_placing(), "");
        assert!(boxes(&st, &app).is_empty());
        // Not picking: a click is not the picking's.
        assert_eq!(pressed(&mut st, &app, x, y), None);
    }

    #[test]
    fn all_people_and_escape_while_a_person_is_to_be_picked() {
        let (app, state, _worker) = masks();
        {
            let mut st = state.borrow_mut();
            pending(&mut st, "Top");
            people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1)));
            assert!(all_people(&mut st, &app));
            assert_eq!(shapes(&st), [Shape::of_kind("Part:upper body clothing")]);
            assert_eq!(app.get_placing(), "");
            pending(&mut st, "Hands");
            people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1)));
        }
        // Escape puts it down, and nothing is made.
        app.invoke_stop_placing();
        let st = state.borrow();
        assert!(st.develop.choosing.is_none() && st.develop.part_pending.is_none());
        assert_eq!(app.get_placing(), "");
        assert_eq!(shapes(&st).len(), 1);
    }

    /// New mask puts down the picking of a person for a part of another
    /// mask: a click after it makes no part there.
    #[test]
    fn a_new_mask_puts_the_picking_of_a_person_down() {
        let (app, state, _worker) = masks();
        {
            let mut st = state.borrow_mut();
            pending(&mut st, "Hands");
            people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1)));
            assert!(st.develop.choosing.is_some());
        }
        app.invoke_new_mask();
        let mut st = state.borrow_mut();
        assert_eq!(st.develop.edit.adjustments.len(), 2);
        assert!(st.develop.choosing.is_none() && st.develop.part_pending.is_none());
        assert_eq!(app.get_placing(), "");
        assert_eq!(app.get_status(), "", "its hint went too");
        let (x, y) = over(&st, &app, &two()[1]);
        assert_eq!(pressed(&mut st, &app, x, y), None);
        assert!(shapes(&st).is_empty(), "no part in the first mask");
        assert_eq!(st.develop.target, Some(1), "the new one still chosen");
    }

    /// Escape takes the picker's hint off the status line, and leaves
    /// whatever has been written over it.
    #[test]
    fn escape_drops_the_pickers_hint_and_leaves_what_replaced_it() {
        let (app, state, _worker) = masks();
        for keep in ["", "developing..."] {
            {
                let mut st = state.borrow_mut();
                pending(&mut st, "Hands");
                people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1)));
            }
            assert_eq!(app.get_status(), "click the person, or All people");
            if !keep.is_empty() {
                app.set_status(keep.into());
            }
            app.invoke_stop_placing();
            assert_eq!(app.get_placing(), "");
            assert_eq!(app.get_status(), keep);
        }
    }

    /// A placed part that asks on this picture: the people outlined,
    /// the guess more strongly, and a click picks the person for this
    /// picture's copy of the shape.
    #[test]
    fn a_part_that_asks_is_picked_again_on_its_picture() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        let people = two();
        let elsewhere = Shape::Part {
            phrase: "lips".into(),
            route: Route::Mouth,
            person: Some(greycard_edit::mask::Person {
                signature: greycard_edit::mask::Signature {
                    kind: "colors-1".into(),
                    values: vec![7.0; 22],
                },
                at: [0.9, 0.9],
                picture: None,
            }),
        };
        st.develop.edit.adjustments[0]
            .mask
            .components
            .push(Component {
                shape: elsewhere,
                ..Default::default()
            });
        asked(
            &mut st,
            &app,
            (1, 0),
            Ask {
                people: people.clone(),
                guess: Some(0),
                why: Asking::Unsure,
            },
        );
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(app.get_status(), "which person? click one, or All people");
        let guessed: Vec<bool> = boxes(&st, &app).iter().map(|b| b.guess).collect();
        assert_eq!(guessed, [true, false], "the guess highlighted, not picked");
        assert!(matches!(
            &shapes(&st)[0],
            Shape::Part { person: Some(p), .. } if p.at == [0.9, 0.9]
        ));
        let (x, y) = over(&st, &app, &people[1]);
        assert_eq!(pressed(&mut st, &app, x, y), Some(true));
        assert!(matches!(
            &shapes(&st)[0],
            Shape::Part { person: Some(p), .. } if *p == people[1].person()
        ));
        assert!(st.develop.part_asks.is_empty());
        // Asked again, All people takes everyone on this copy.
        asked(
            &mut st,
            &app,
            (1, 0),
            Ask {
                people,
                guess: None,
                why: Asking::Unsure,
            },
        );
        assert!(all_people(&mut st, &app));
        assert!(matches!(&shapes(&st)[0], Shape::Part { person: None, .. }));
    }

    /// A shape taken up while a placed part asks which person puts the
    /// ask down as Esc does: dismissed, so the Masks tab shown again
    /// does not go back to its mask for it. A decision, not an
    /// accident of the one way tools are put down (`mask::put_down`).
    #[test]
    fn a_shape_taken_up_dismisses_a_parts_ask_as_esc_does() {
        for by_shape in [true, false] {
            let (app, state, _worker) = masks();
            {
                let mut st = state.borrow_mut();
                st.develop.edit.adjustments[0]
                    .mask
                    .components
                    .push(Component {
                        shape: Shape::of_kind("Part:lips"),
                        ..Default::default()
                    });
                asked(
                    &mut st,
                    &app,
                    (1, 0),
                    Ask {
                        people: two(),
                        guess: None,
                        why: Asking::Unsure,
                    },
                );
            }
            assert_eq!(app.get_placing(), PICKING);
            if by_shape {
                app.invoke_add_shape("Linear".into(), "Add".into());
                assert_eq!(app.get_placing(), "Linear");
                let st = state.borrow();
                assert!(
                    st.develop.choosing.is_none(),
                    "the ask left under the shape"
                );
                assert!(st.develop.part_dismissed.contains(&(1, 0)));
            }
            app.invoke_stop_placing();
            let mut st = state.borrow_mut();
            assert!(st.develop.choosing.is_none());
            assert!(st.develop.part_dismissed.contains(&(1, 0)), "{by_shape}");
            // Its mask let go, the Masks tab shown again does not go
            // back to it, as for an ask put down with Escape.
            st.develop.target = None;
            assert_eq!(asking_mask(&st), None, "{by_shape}");
        }
    }

    /// `people` moved by `dx` across the picture: the same people found
    /// again on a picture written over.
    fn moved(people: &[Candidate], dx: f32) -> Vec<Candidate> {
        people
            .iter()
            .cloned()
            .map(|mut p| {
                p.face[0] += dx;
                p.face[2] += dx;
                p.at[0] += dx;
                p
            })
            .collect()
    }

    /// A fresh ask for the part whose pick is in hand takes its place:
    /// its people are drawn and picked from, not the last ask's.
    #[test]
    fn a_fresh_ask_replaces_the_pick_in_hand() {
        let (app, state, _worker) = masks();
        with_a_part(&state);
        let mut st = state.borrow_mut();
        let ask = |people| Ask {
            people,
            guess: None,
            why: Asking::Unsure,
        };
        asked(&mut st, &app, (1, 0), ask(two()));
        assert!(st.develop.choosing.is_some());
        let fresh = moved(&two(), 0.1);
        asked(&mut st, &app, (1, 0), ask(fresh.clone()));
        assert_eq!(app.get_placing(), PICKING);
        let at: Vec<f32> = st
            .develop
            .choosing
            .as_ref()
            .unwrap()
            .ask
            .people
            .iter()
            .map(|p| p.at[0])
            .collect();
        assert_eq!(at, fresh.iter().map(|p| p.at[0]).collect::<Vec<_>>());
        // The fresh ask's people are the ones picked from.
        let (x, y) = over(&st, &app, &fresh[1]);
        assert_eq!(pressed(&mut st, &app, x, y), Some(true));
        assert!(matches!(
            &shapes(&st)[0],
            Shape::Part { person: Some(p), .. } if *p == fresh[1].person()
        ));
    }

    /// The open picture read again from new bytes: a placed part's pick
    /// in hand and its asks go, for the worker to ask again; a new
    /// part's pick stays in hand, its people asked for again.
    #[test]
    fn a_picture_read_again_lets_go_of_its_people() {
        let (app, state, _worker) = masks();
        with_a_part(&state);
        let mut st = state.borrow_mut();
        asked(
            &mut st,
            &app,
            (1, 0),
            Ask {
                people: two(),
                guess: None,
                why: Asking::Unsure,
            },
        );
        assert!(st.develop.choosing.is_some());
        picture_changed(&mut st, &app);
        assert!(st.develop.choosing.is_none() && st.develop.part_asks.is_empty());
        assert_eq!(app.get_placing(), "");
        assert!(st.develop.part_pending.is_none());
        // A new part waiting on a pick of two.
        pending(&mut st, "Iris");
        assert!(!people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1))));
        assert!(st.develop.choosing.is_some());
        picture_changed(&mut st, &app);
        assert!(st.develop.choosing.is_none());
        assert_eq!(
            st.develop.part_pending.as_ref().map(|p| p.part.label),
            Some("Iris"),
            "still in hand, its people asked for"
        );
        // Found again: the pick is armed on them.
        let fresh = moved(&two(), 0.1);
        assert!(!people_found(
            &mut st,
            &app,
            None,
            Ok((fresh.clone(), "CPU", 0.1))
        ));
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(
            st.develop.choosing.as_ref().unwrap().ask.people[0].at,
            fresh[0].at
        );
    }

    /// A placed part asking, as the worker says it, on `file`.
    fn ask_from(file: Option<PathBuf>) -> Outcome {
        Outcome::Mask {
            key: (1, 0),
            shape: Shape::of_kind("Part:lips"),
            file,
            raster: Arc::new(Raster::from_data(1.0, 4, vec![0; 16])),
            provider: Some("CPU"),
            seconds: 0.1,
            note: Some("which person? click one, or All people".into()),
            part: Some(crate::ai::Unresolved::Ask(Ask {
                people: two(),
                guess: None,
                why: Asking::Unsure,
            })),
        }
    }

    fn with_a_part(state: &Rc<Shared>) {
        let mut st = state.borrow_mut();
        st.develop.edit.adjustments[0]
            .mask
            .components
            .push(Component {
                shape: Shape::of_kind("Part:lips"),
                ..Default::default()
            });
        st.current = Some(0);
    }

    /// An ask made on a picture no longer open is that picture's: it
    /// arms nothing on the one open now.
    #[test]
    fn an_ask_from_another_picture_is_dropped() {
        let (app, state, _worker) = masks();
        with_a_part(&state);
        let open = state.borrow().files[0].clone();
        crate::panel::deliver::deliver(&app, ask_from(Some(PathBuf::from("/nowhere/else.CR3"))));
        assert!(state.borrow().develop.part_asks.is_empty());
        assert_eq!(app.get_placing(), "");
        crate::panel::deliver::deliver(&app, ask_from(Some(open)));
        assert_eq!(state.borrow().develop.part_asks.len(), 1);
        assert_eq!(app.get_placing(), PICKING);
    }

    /// An ask that lands off the Masks tab waits; showing the tab
    /// chooses its mask and arms the picking.
    #[test]
    fn an_ask_off_the_masks_tab_is_armed_when_the_tab_is_shown() {
        let (app, state, _worker) = masks();
        with_a_part(&state);
        app.set_panel_tab("Develop".into());
        app.invoke_tab_changed("Develop".into());
        assert_eq!(state.borrow().develop.target, None);
        let open = state.borrow().files[0].clone();
        crate::panel::deliver::deliver(&app, ask_from(Some(open)));
        assert_eq!(app.get_placing(), "", "not off the Masks tab");
        app.set_panel_tab("Masks".into());
        app.invoke_tab_changed("Masks".into());
        assert_eq!(state.borrow().develop.target, Some(0));
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(boxes(&state.borrow(), &app).len(), 2);
        // Put down with Escape, it is not brought back by the tab: the
        // mask the user goes to is theirs to choose.
        app.invoke_stop_placing();
        app.set_panel_tab("Develop".into());
        app.invoke_tab_changed("Develop".into());
        app.set_panel_tab("Masks".into());
        app.invoke_tab_changed("Masks".into());
        assert_eq!(state.borrow().develop.target, None);
        assert_eq!(app.get_placing(), "");
        // Choosing its mask brings it back.
        app.invoke_target_changed(1);
        assert_eq!(app.get_placing(), PICKING);
    }

    /// A lips mask made on one woman's portrait, as pasted onto
    /// another picture: her signature, her face's place there.
    fn made_for_her(st: &mut State) {
        st.develop.edit.adjustments[0]
            .mask
            .components
            .push(Component {
                shape: her_lips(),
                ..Default::default()
            });
        st.current = Some(0);
    }

    /// The lips shape [`made_for_her`] adds: what the worker is asked
    /// for, and so the shape its answer carries.
    fn her_lips() -> Shape {
        Shape::Part {
            phrase: "lips".into(),
            route: Route::Mouth,
            person: Some(greycard_edit::mask::Person {
                signature: greycard_edit::mask::Signature {
                    kind: "colors-1".into(),
                    values: vec![7.0; 22],
                },
                at: [0.9, 0.9],
                picture: Some("her portrait".into()),
            }),
        }
    }

    /// A part whose person is not on the open picture, as the worker
    /// says it (`ai::decided`): asking, no guess, made for someone else.
    fn someone_else(people: Vec<Candidate>, file: PathBuf) -> Outcome {
        let ask = Ask {
            people,
            guess: None,
            why: Asking::SomeoneElse,
        };
        Outcome::Mask {
            key: (1, 0),
            shape: her_lips(),
            file: Some(file),
            raster: Arc::new(Raster::from_data(1.0, 4, vec![0; 16])),
            provider: Some("CPU"),
            seconds: 0.1,
            note: Some(ask.words().into()),
            part: Some(crate::ai::Unresolved::Ask(ask)),
        }
    }

    /// The status line while a part made for someone else asks.
    fn someone_else_words() -> &'static str {
        Ask {
            why: Asking::SomeoneElse,
            ..Default::default()
        }
        .words()
    }

    /// Pasted onto a portrait of someone else, a part asks as an unsure
    /// one does, with no guess and its own words; a click on her makes
    /// this picture's copy hers, as she is known here.
    #[test]
    fn a_part_made_for_someone_else_asks_on_a_portrait() {
        let (app, state, _worker) = masks();
        made_for_her(&mut state.borrow_mut());
        let open = state.borrow().files[0].clone();
        let mut stranger = two().remove(1);
        stranger.picture = Some("this picture".into());
        crate::panel::deliver::deliver(&app, someone_else(vec![stranger.clone()], open));
        let mut st = state.borrow_mut();
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(app.get_status(), someone_else_words());
        let outlined = boxes(&st, &app);
        assert_eq!(outlined.len(), 1);
        assert!(!outlined[0].guess, "outlined, never a guess");
        assert!(matches!(
            &shapes(&st)[0],
            Shape::Part { person: Some(p), .. } if p.at == [0.9, 0.9]
        ));
        let (x, y) = over(&st, &app, &stranger);
        assert_eq!(pressed(&mut st, &app, x, y), Some(true));
        assert!(matches!(
            &shapes(&st)[0],
            Shape::Part { person: Some(p), .. }
                if *p == stranger.person() && p.picture.as_deref() == Some("this picture")
        ));
        assert!(st.develop.part_asks.is_empty() && st.develop.choosing.is_none());
        assert_eq!(app.get_placing(), "");
    }

    /// On a group, every face is outlined, none as a guess; All people
    /// makes this picture's copy everyone's, and Escape leaves it as it
    /// was, its mask empty, until its mask is chosen again.
    #[test]
    fn a_part_made_for_someone_else_on_a_group_all_people_and_escape() {
        let (app, state, _worker) = masks();
        made_for_her(&mut state.borrow_mut());
        let open = state.borrow().files[0].clone();
        crate::panel::deliver::deliver(&app, someone_else(two(), open.clone()));
        {
            let mut st = state.borrow_mut();
            assert_eq!(app.get_status(), someone_else_words());
            let guessed: Vec<bool> = boxes(&st, &app).iter().map(|b| b.guess).collect();
            assert_eq!(guessed, [false, false]);
            assert!(all_people(&mut st, &app));
            assert!(matches!(&shapes(&st)[0], Shape::Part { person: None, .. }));
            // Back to hers, asked again.
            st.develop.edit.adjustments[0].mask.components.clear();
            made_for_her(&mut st);
        }
        crate::panel::deliver::deliver(&app, someone_else(two(), open));
        assert_eq!(app.get_placing(), PICKING);
        app.invoke_stop_placing();
        {
            let st = state.borrow();
            assert_eq!(app.get_placing(), "");
            assert!(st.develop.choosing.is_none());
            assert!(matches!(
                &shapes(&st)[0],
                Shape::Part { person: Some(p), .. } if p.at == [0.9, 0.9]
            ));
            assert!(
                st.develop.part_asks.contains_key(&(1, 0)),
                "still asking, not armed"
            );
        }
        // Coming back to the Masks tab and choosing its mask asks again,
        // in its own words.
        app.set_panel_tab("Develop".into());
        app.invoke_tab_changed("Develop".into());
        app.set_panel_tab("Masks".into());
        app.invoke_tab_changed("Masks".into());
        app.invoke_target_changed(1);
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(app.get_status(), someone_else_words());
        assert_eq!(boxes(&state.borrow(), &app).len(), 2);
    }

    /// On a picture of no one, nothing is outlined: the mask stays
    /// empty and the status line says so, as before.
    #[test]
    fn a_part_on_a_picture_of_no_one_asks_nothing() {
        let (app, state, _worker) = masks();
        made_for_her(&mut state.borrow_mut());
        let open = state.borrow().files[0].clone();
        let note = "no one is in 0.CR3";
        crate::panel::deliver::deliver(
            &app,
            Outcome::Mask {
                key: (1, 0),
                shape: her_lips(),
                file: Some(open),
                raster: Arc::new(Raster::from_data(1.0, 4, vec![0; 16])),
                provider: Some("CPU"),
                seconds: 0.1,
                note: Some(note.into()),
                part: Some(crate::ai::Unresolved::Nobody),
            },
        );
        let st = state.borrow();
        assert_eq!(app.get_placing(), "");
        assert_eq!(app.get_status(), note);
        assert!(st.develop.part_asks.is_empty() && st.develop.choosing.is_none());
        assert!(boxes(&st, &app).is_empty());
    }

    /// The whole person goes as every part does: made at once and hers
    /// on a picture of one, the mask named for it; on a picture of two,
    /// the one clicked, or All people.
    #[test]
    fn a_whole_person_is_made_and_picked_as_a_part_is() {
        let (app, state, _worker) = masks();
        let mut st = state.borrow_mut();
        let person = |p: Option<greycard_edit::mask::Person>| Shape::Part {
            phrase: "person".into(),
            route: Route::Whole,
            person: p,
        };
        pending(&mut st, "Whole person");
        let her = two().remove(0);
        assert!(people_found(
            &mut st,
            &app,
            None,
            Ok((vec![her.clone()], "CPU", 0.1))
        ));
        assert_eq!(shapes(&st), [person(Some(her.person()))]);
        assert_eq!(st.develop.edit.adjustments[0].name, "Whole person 1");
        // Two: the second picked.
        pending(&mut st, "Whole person");
        assert!(!people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1))));
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(boxes(&st, &app).len(), 2);
        let people = two();
        let (x, y) = over(&st, &app, &people[1]);
        assert_eq!(pressed(&mut st, &app, x, y), Some(true));
        assert_eq!(shapes(&st)[1], person(Some(people[1].person())));
        // Two again: All people.
        pending(&mut st, "Whole person");
        people_found(&mut st, &app, None, Ok((two(), "CPU", 0.1)));
        assert!(all_people(&mut st, &app));
        assert_eq!(shapes(&st)[2], person(None));
        assert_eq!(app.get_placing(), "");
        // Asked for from the menu, so the Subject model its edge runs
        // may be offered beside it; another part makes no such offer.
        assert!(st.sheets.edge_offer_due);
        pending(&mut st, "Lips");
        people_found(&mut st, &app, None, Ok((vec![her.clone()], "CPU", 0.1)));
        assert!(!st.sheets.edge_offer_due);
    }

    #[test]
    fn a_label_the_menu_does_not_have_says_so() {
        let (app, state, _worker) = masks();
        chosen(&mut state.borrow_mut(), &app, "Ears", "Add");
        assert!(app.get_status().contains("Ears"));
        assert!(state.borrow().develop.part_pending.is_none());
    }

    /// Every part of the table has its own line, its label in lower case.
    #[test]
    fn every_part_has_its_finding_line() {
        crate::i18n::select_on_this_thread(Some(""));
        for p in PARTS {
            let want = format!("finding the {}...", p.label.to_lowercase());
            assert_eq!(finding(p.label), want);
        }
        assert_eq!(finding(""), "finding the part...");
    }

    /// The shared People menu rows match `PARTS` in order, with Whole person
    /// first above the grouped parts.
    #[test]
    fn the_menu_is_the_tables_labels() {
        let slint = greycard_slint::MASK_MENUS_SLINT;
        let mut menu: Vec<&str> = slint
            .split("root.part-picked(\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        let table: Vec<&str> = PARTS.iter().map(|p| p.label).collect();
        assert_eq!(menu, table, "in the menu's order");
        menu.dedup();
        assert_eq!(menu.len(), PARTS.len());
        for p in PARTS {
            assert_eq!(by_label(p.label), Some(p));
        }
        assert_eq!(menu[0], "Whole person");
        // The button says People, under a two-person icon Subject's
        // one-person icon is told from.
        let button = greycard_slint::MASK_SLINT
            .split("parts-button := PanelButton {")
            .nth(1)
            .unwrap();
        assert!(button.contains("text: @tr(\"People\");"));
        assert!(button.contains("users-round.svg"));
        let first = slint.split("component PeopleRows").nth(1).unwrap();
        let (top, rest) = first.split_once("PopLine").unwrap();
        assert_eq!(top.matches("PopItem").count(), 1, "{top}");
        assert!(top.contains("part-picked(\"Whole person\""));
        let group = rest.split("PopItem").nth(1).unwrap();
        assert!(
            group.contains("text: @tr(\"Face\");") && group.contains("enabled: false"),
            "{group}"
        );
    }

    /// The view as it stands: the zoom asked for, the center and the
    /// frame's size.
    fn view(state: &Rc<Shared>) -> (f32, (f32, f32), (u32, u32)) {
        let st = state.borrow();
        (st.develop.zoom, st.develop.center, st.develop.image_size)
    }

    /// The part's raster and the develop after it, as the worker
    /// delivers them.
    fn land(app: &App, state: &Rc<Shared>) {
        let (shape, generation) = {
            let st = state.borrow();
            (shapes(&st)[0].clone(), st.develop.generation)
        };
        crate::panel::deliver::deliver(
            app,
            Outcome::Mask {
                key: (1, 0),
                shape,
                file: None,
                raster: Arc::new(Raster::from_data(1.0, 4, vec![255; 16])),
                provider: Some("CPU"),
                seconds: 0.1,
                note: None,
                part: None,
            },
        );
        crate::panel::deliver::deliver(
            app,
            Outcome::Developed {
                generation,
                turn: 0,
                kind: crate::finish::Source::SCENE,
                image: crate::worker::Developed::Halves(Arc::new(crate::worker::Halves {
                    width: 1200,
                    height: 800,
                    pixels: Vec::new(),
                })),
                guide: Arc::new(crate::finish::Guide::NONE),
                planes: None,
                white: crate::worker::WhiteBase::IDENTITY,
                seconds: 0.1,
                sharpen: None,
                sources: Vec::new(),
                learned: crate::worker::LearnedReport::Off,
                fills: crate::worker::FillReport::default(),
                settles: false,
            },
        );
    }

    /// Zoomed in on a group, a person picked with a click on her face
    /// is the pick's click and not the zoom's: the press takes the
    /// picking out of hand, and its release used to read as a plain
    /// click on the picture and go back to Fit. The view stays where
    /// it was through the pick, the part's raster landing and the
    /// develop after it; and on a picture of one, where the part is
    /// made with no click, the same.
    #[test]
    fn a_person_picked_on_a_zoomed_view_keeps_the_view() {
        use i_slint_backend_testing::ElementHandle;
        let (app, state, _worker) = masks();
        {
            let mut st = state.borrow_mut();
            st.develop.image_size = (1200, 800);
            st.develop.zoom = 2.0;
            st.develop.center = (330.0, 230.0);
            pending(&mut st, "Lips");
        }
        let before = view(&state);
        crate::panel::deliver::deliver(
            &app,
            Outcome::People {
                file: None,
                people: Ok((two(), "CPU", 0.1)),
            },
        );
        assert_eq!(app.get_placing(), PICKING);
        assert_eq!(view(&state), before, "the people found move nothing");

        // The click, inside the first face's own outline on the
        // viewport.
        let viewport = ElementHandle::find_by_element_type_name(&app, "Viewport")
            .next()
            .expect("the viewport is on screen");
        let (base, size) = (viewport.absolute_position(), viewport.size());
        let people = two();
        let (x, y) = over(&state.borrow(), &app, &people[0]);
        assert!(
            x > 20.0 && y > 60.0 && x < size.width - 20.0 && y < size.height - 20.0,
            "the face is on the view, clear of All people: {x}, {y} in {size:?}"
        );
        crate::testing::click(&app, base.x + x, base.y + y);
        assert_eq!(
            shapes(&state.borrow()),
            [Shape::Part {
                phrase: "lips".into(),
                route: Route::Mouth,
                person: Some(people[0].person()),
            }],
            "the click picked her"
        );
        assert_eq!(view(&state), before, "the pick's release is not a zoom");
        land(&app, &state);
        assert_eq!(view(&state), before, "nor is the mask landing");

        // A picture of one: made at once, landed, the view where it was.
        {
            let mut st = state.borrow_mut();
            st.develop.edit.adjustments[0].mask.components.clear();
            pending(&mut st, "Lips");
        }
        crate::panel::deliver::deliver(
            &app,
            Outcome::People {
                file: None,
                people: Ok((vec![people[1].clone()], "CPU", 0.1)),
            },
        );
        assert_eq!(shapes(&state.borrow()).len(), 1);
        land(&app, &state);
        assert_eq!(view(&state), before);

        // A plain click on the picture still goes back to Fit: what
        // is latched is the press's, not a rule against zooming.
        crate::testing::click(&app, base.x + x, base.y + y);
        assert_eq!(
            state.borrow().develop.zoom,
            0.0,
            "a plain click goes back to Fit"
        );
    }

    /// Every phrase the menu asks for is in the table the model ships
    /// (`prompts.py`'s SHIPPED, which `table.py` writes), and so are
    /// the ones the routes and the people ask on their own.
    #[test]
    fn every_phrase_is_shipped() {
        let prompts = include_str!("../../../../tools/ai/sam3_trial/prompts.py");
        let shipped = prompts
            .split("SHIPPED = [")
            .nth(1)
            .and_then(|s| s.split(']').next())
            .expect("prompts.py has SHIPPED");
        let phrases: Vec<&str> = shipped
            .lines()
            .map(|l| l.split('#').next().unwrap_or(""))
            .flat_map(|l| l.split(','))
            .map(|p| p.trim().trim_matches('"'))
            .filter(|p| !p.is_empty())
            .collect();
        for p in PARTS {
            assert!(phrases.contains(&p.phrase), "{} ({})", p.label, p.phrase);
        }
        for own in [
            greycard_ai::sam3::FACE,
            greycard_ai::sam3::EYES,
            greycard_ai::sam3::MOUTH,
            greycard_ai::sam3::PERSON,
        ] {
            assert!(phrases.contains(&own), "{own}");
        }
    }

    /// A Part asked before its frame's file moved twice (A to B to C, or
    /// A to B and back to A), each followed and opened again: the people
    /// found on an earlier path are the frame's, and the part is made.
    /// An answer for another file is not, and leaves the press waiting.
    #[test]
    fn a_part_asked_before_two_moves_is_made() {
        for to in [["/nowhere/B.CR3", "/nowhere/C.CR3"], ["/nowhere/B.CR3", ""]] {
            let (app, state, worker) = masks();
            let mut st = state.borrow_mut();
            pending(&mut st, "Iris");
            let first = st.path_of(0).to_string_lossy().into_owned();
            let to = [
                to[0],
                if to[1].is_empty() {
                    first.as_str()
                } else {
                    to[1]
                },
            ];
            let paths = crate::testing::open_and_follow(&mut st, &app, &worker, &to);
            let one = || Ok((vec![two().remove(0)], "CPU", 0.1));
            assert!(!people_found(
                &mut st,
                &app,
                Some(std::path::PathBuf::from("/nowhere/other.CR3")),
                one()
            ));
            assert!(st.develop.part_pending.is_some(), "still waiting");
            assert!(people_found(&mut st, &app, Some(paths[1].clone()), one()));
            assert_eq!(shapes(&st).len(), 1, "{to:?}");
            assert!(!people_found(&mut st, &app, Some(paths[2].clone()), one()));
            assert_eq!(shapes(&st).len(), 1);
        }
    }
}
