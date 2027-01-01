use std::cell::RefCell;
use std::rc::Rc;

use super::{refit_crop, show_geometry};
use crate::testing::{drag, retouch_state, window};
use crate::{App, Crop};
use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;

/// A source small enough that the whole of it, and the room
/// around it, sit inside a test window's viewport at zoom 1.
const SW: f32 = 400.0;
const SH: f32 = 300.0;

/// The viewport's own local position (logical pixels, no window
/// offset) of a point of the plane at fraction `f`: the inverse
/// of `view_to_plane` at zoom 1, center (0, 0). What the render
/// step works out for the overlay, and what a test works out by
/// hand for where to press.
fn local(app: &App, f: (f32, f32)) -> (f32, f32) {
    let scale = app.window().scale_factor();
    let (vw, vh) = (app.get_view_width() as f32, app.get_view_height() as f32);
    ((f.0 * SW + vw / 2.0) / scale, (f.1 * SH + vh / 2.0) / scale)
}

/// A window in crop mode, over a source of `SW` by `SH`, zoom
/// pinned at one so a test can work out the view's mapping by
/// hand, with a small crop already at the middle so there is
/// room outside it to press on. The overlay's own rectangle is
/// set to match by hand too, exactly as the render step would
/// have left it, since nothing here drives that step to run.
/// The viewport's own top left, in the window's own logical
/// pixels.
fn draw_setup(app: &App) -> (Rc<crate::Shared>, slint::LogicalPosition) {
    let (state, _worker) = retouch_state(app);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (SW as u32, SH as u32);
        st.develop.zoom = 1.0;
    }
    app.set_crop_mode(true);
    app.set_geo_has_crop(true);
    app.set_geo_crop_x(0.4);
    app.set_geo_crop_y(0.4);
    app.set_geo_crop_w(0.2);
    app.set_geo_crop_h(0.2);
    let (l, t) = local(app, (0.4, 0.4));
    let (r, b) = local(app, (0.6, 0.6));
    app.set_crop_left(l);
    app.set_crop_top(t);
    app.set_crop_width(r - l);
    app.set_crop_height(b - t);
    let base = ElementHandle::find_by_element_type_name(app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    (state, base)
}

/// The view put so [`local`] holds under the panel's geometry: a turn's
/// frame starts off the plane's own corner, and the center takes that up.
fn plane_in_place(app: &App, state: &Rc<crate::Shared>) {
    let origin = super::read_geometry(app).bounds(SW, SH).origin;
    state.borrow_mut().develop.center = (-origin.0, -origin.1);
}

/// What the window says of a point of the plane at fraction `f`: on the
/// photo, or off it.
fn on_photo(app: &App, f: (f32, f32)) -> bool {
    let (x, y) = local(app, f);
    app.invoke_crop_photo_at(x, y)
}

/// The window position (logical pixels) of a point of the plane
/// at fraction `f`: what a test presses or drags to, to land on a
/// fraction it chose.
fn at(app: &App, base: slint::LogicalPosition, f: (f32, f32)) -> (f32, f32) {
    let p = local(app, f);
    (base.x + p.0, base.y + p.1)
}

/// Alt held through a [`drag`]: off the photo, as inside the crop, a
/// fresh crop drawn rather than the picture turned or the crop moved.
fn draw(app: &App, path: &[(f32, f32)]) {
    let alt: slint::SharedString = slint::platform::Key::Alt.into();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: alt.clone() });
    drag(app, path);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: alt });
}

#[test]
fn alt_and_a_drag_outside_the_crop_draws_a_new_one_with_the_right_fractions() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    // Well clear of the crop at the middle (0.4 to 0.6 each way),
    // to its near corner and past its far one.
    let press = at(&app, base, (0.05, 0.05));
    let to = at(&app, base, (0.9, 0.85));
    draw(&app, &[press, to]);
    assert!(app.get_geo_has_crop());
    let got = (
        app.get_geo_crop_x(),
        app.get_geo_crop_y(),
        app.get_geo_crop_w(),
        app.get_geo_crop_h(),
    );
    let want = (0.05f32, 0.05f32, 0.85f32, 0.8f32);
    assert!(
        (got.0 - want.0).abs() < 5e-3
            && (got.1 - want.1).abs() < 5e-3
            && (got.2 - want.2).abs() < 5e-3
            && (got.3 - want.3).abs() < 5e-3,
        "{got:?} vs {want:?}"
    );
}

#[test]
fn an_aspect_set_holds_while_a_crop_is_drawn() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    app.set_aspect_name("1:1".into());
    let press = at(&app, base, (0.05, 0.05));
    let to = at(&app, base, (0.09, 0.45));
    draw(&app, &[press, to]);
    assert!(app.get_geo_has_crop());
    let (w, h) = (app.get_geo_crop_w() * SW, app.get_geo_crop_h() * SH);
    assert!((w - h).abs() < 1.0, "{w} by {h} is not square");
}

#[test]
fn a_tiny_drag_outside_the_crop_changes_nothing() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let press = at(&app, base, (0.05, 0.05));
    let to = (press.0 + 2.0, press.1 + 1.0);
    drag(&app, &[press, to]);
    assert_eq!(app.get_geo_crop_x(), 0.4);
    assert_eq!(app.get_geo_crop_y(), 0.4);
    assert_eq!(app.get_geo_crop_w(), 0.2);
    assert_eq!(app.get_geo_crop_h(), 0.2);
}

#[test]
fn a_drag_inside_the_crop_still_moves_it() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let press = at(&app, base, (0.5, 0.5));
    let to = (press.0 + 40.0, press.1);
    drag(&app, &[press, to]);
    let scale = app.window().scale_factor();
    let want_x = 0.4 + 40.0 * scale / SW;
    assert!(
        (app.get_geo_crop_x() - want_x).abs() < 5e-3,
        "{}",
        app.get_geo_crop_x()
    );
    assert!((app.get_geo_crop_w() - 0.2).abs() < 5e-3);
    assert!((app.get_geo_crop_h() - 0.2).abs() < 5e-3);
    assert_eq!(app.get_geo_angle(), 0.0, "and the picture not turned");
}

#[test]
fn drawing_past_the_anchor_flips_the_rectangle() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let press = at(&app, base, (0.2, 0.2));
    let mid = at(&app, base, (0.35, 0.35));
    let past = at(&app, base, (0.05, 0.35));
    draw(&app, &[press, mid, past]);
    let got = (
        app.get_geo_crop_x(),
        app.get_geo_crop_y(),
        app.get_geo_crop_w(),
        app.get_geo_crop_h(),
    );
    // The pointer crossed back over the anchor's x: the anchor is
    // now the rectangle's right edge, not a wall it stopped at.
    let want = (0.05f32, 0.2f32, 0.15f32, 0.15f32);
    assert!(
        (got.0 - want.0).abs() < 5e-3
            && (got.1 - want.1).abs() < 5e-3
            && (got.2 - want.2).abs() < 5e-3
            && (got.3 - want.3).abs() < 5e-3,
        "{got:?} vs {want:?}"
    );
}

#[test]
fn a_press_off_the_picture_is_pulled_onto_it_not_wiped() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    // Just past the top left corner of the plane: off the
    // picture, where a zero-size crop there used to fail to fit
    // and fall back to the whole frame, wiping the one set.
    let press = at(&app, base, (-0.05, -0.05));
    let to = at(&app, base, (0.5, 0.4));
    draw(&app, &[press, to]);
    assert!(app.get_geo_has_crop());
    let (w, h) = (app.get_geo_crop_w(), app.get_geo_crop_h());
    assert!(w > 0.3 && w < 0.6 && h > 0.2 && h < 0.5, "{w} by {h}");
}

#[test]
fn a_press_in_a_corner_a_turn_cut_away_is_pulled_onto_the_picture() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    // A small straighten: a point just inside the plane's own
    // corner sits in a wedge the turn cut away, off the source
    // though it is within the unit square.
    app.set_geo_angle(3.0);
    let press = at(&app, base, (0.005, 0.005));
    let to = at(&app, base, (0.5, 0.4));
    draw(&app, &[press, to]);
    assert!(app.get_geo_has_crop());
    let (w, h) = (app.get_geo_crop_w(), app.get_geo_crop_h());
    assert!(w > 0.0 && h > 0.0 && w < 0.6 && h < 0.5, "{w} by {h}");
}

/// A click outside the crop zooms, on the shaded photo as off it, held
/// still or slipped by no more than the four pixels a drag must clear:
/// no crop, no turn, and no step in the history. One pixel more draws,
/// and no smaller than the least a crop may be.
#[test]
fn a_plain_click_outside_the_crop_still_zooms() {
    let (app, state, _worker, base) = turn_setup(1);
    rest();
    let steps = state.borrow().sidecars[0].history.len();
    let zooms = Rc::new(std::cell::Cell::new(0));
    let n = zooms.clone();
    app.on_toggle_zoom(move |_, _| n.set(n.get() + 1));
    let mut want = 0;
    for f in [(0.05, 0.05), (-0.1, 0.1)] {
        let (x, y) = at(&app, base, f);
        for slip in [(0.0, 0.0), (3.0, 2.0), (-4.0, 4.0)] {
            drag(&app, &[(x, y), (x + slip.0, y + slip.1)]);
            want += 1;
            assert_eq!(zooms.get(), want, "from {f:?}, slipped {slip:?}");
        }
    }
    rest();
    crop_is(&app, [0.4, 0.4, 0.2, 0.2]);
    assert_eq!(app.get_geo_angle(), 0.0);
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[0].history.len(), steps, "no step");
        assert!(st.develop.crop_draw.is_none());
        assert!(st.develop.crop_turn.is_none());
    }
    let (x, y) = at(&app, base, (0.05, 0.05));
    drag(&app, &[(x, y), (x + 5.0, y)]);
    assert_eq!(zooms.get(), want, "a drag is no click");
    let least = greycard_edit::geometry::MIN_CROP * SH;
    let (w, h) = (app.get_geo_crop_w() * SW, app.get_geo_crop_h() * SH);
    assert!(w > least - 0.01 && h > least - 0.01, "{w} by {h}");
    assert!((app.get_geo_crop_x() - 0.05).abs() < 5e-3, "drawn there");
}

/// A crop drawn from the photo and carried past the frame stops at its
/// edge; carried into a wedge a turn leaves, it is held on the photo, or
/// goes to the pointer where the crop is let past.
#[test]
fn a_crop_drawn_off_the_photo_is_held_on_it_unless_let_past() {
    for past_edge in [false, true] {
        let app = window(1);
        let (state, base) = draw_setup(&app);
        app.set_geo_past_edge(past_edge);
        let p = |f| at(&app, base, f);
        drag(&app, &[p((0.3, 0.3)), p((0.1, 0.1)), p((-0.1, 0.1))]);
        crop_is(&app, [0.0, 0.1, 0.3, 0.2]);
        assert_eq!(app.get_geo_angle(), 0.0, "not turned off the photo");
        app.set_geo_angle(20.0);
        plane_in_place(&app, &state);
        crop_at(&app, [0.4, 0.4, 0.2, 0.2]);
        drag(&app, &[p((0.5, 0.3)), p((0.3, 0.2)), p((0.02, 0.02))]);
        let g = super::read_geometry(&app);
        let crop = g.crop.expect("a crop");
        assert_eq!(g.fits(&crop, SW, SH), !past_edge, "{crop:?}");
        if past_edge {
            crop_is(&app, [0.02, 0.02, 0.48, 0.28]);
        }
    }
}

/// A plain drag from the photo outside the crop draws a new one from
/// the press, held to the aspect as Draw's is, turns nothing, and is
/// one step in the history.
#[test]
fn a_drag_on_the_photo_outside_the_crop_draws_a_new_one_in_one_step() {
    let (app, state, _worker, base) = turn_setup(1);
    rest();
    let steps = state.borrow().sidecars[0].history.len();
    let p = |f| at(&app, base, f);
    drag(&app, &[p((0.05, 0.05)), p((0.2, 0.3)), p((0.35, 0.75))]);
    crop_is(&app, [0.05, 0.05, 0.3, 0.7]);
    assert_eq!(app.get_geo_angle(), 0.0, "not turned");
    assert!(state.borrow().develop.crop_draw.is_none(), "let go");
    assert!(!app.get_crop_draw_armed());
    rest();
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
    app.set_aspect_name("1:1".into());
    crop_at(&app, [0.4, 0.4, 0.2, 0.2]);
    drag(&app, &[p((0.05, 0.05)), p((0.09, 0.45))]);
    let (w, h) = (app.get_geo_crop_w() * SW, app.get_geo_crop_h() * SH);
    assert!((w - h).abs() < 1.0, "{w} by {h} is not square");
}

/// What is the photo and what is off it follows the outline as the
/// picture is turned, tilted, and stretched: a press in the wedge a turn
/// leaves inside the frame turns the picture, and one on the photo past
/// its unturned edge draws.
#[test]
fn the_photo_drawn_on_follows_its_turned_outline() {
    // The wedge at the top left of a 20° turn, and the top corner of
    // the turned photo, above the plane's own edge.
    let wedge = (0.02, 0.02);
    for past_edge in [false, true] {
        let app = window(1);
        let (state, base) = draw_setup(&app);
        app.set_geo_past_edge(past_edge);
        app.set_geo_angle(20.0);
        plane_in_place(&app, &state);
        let g = super::read_geometry(&app);
        let (pw, ph) = g.plane_size(SW, SH);
        let above = [(8.0, 8.0), (SW - 8.0, 8.0)]
            .map(|s| g.to_plane(s, SW, SH))
            .into_iter()
            .find(|p| p.1 < -5.0)
            .expect("a corner above the plane");
        let above = (above.0 / pw, above.1 / ph);
        assert!(!on_photo(&app, wedge));
        assert!(on_photo(&app, above));
        let p = |f| at(&app, base, f);
        let (x, y) = p(wedge);
        drag(&app, &[(x, y), (x + 20.0, y - 20.0)]);
        assert_ne!(app.get_geo_angle(), 20.0, "the wedge turns");
        app.set_geo_angle(20.0);
        plane_in_place(&app, &state);
        crop_at(&app, [0.4, 0.4, 0.2, 0.2]);
        drag(&app, &[p(above), p((0.5, 0.3))]);
        assert_eq!(app.get_geo_angle(), 20.0, "the photo draws");
        assert!(app.get_geo_crop_y() < 0.3, "{}", app.get_geo_crop_y());
        assert!(
            (app.get_geo_crop_y() + app.get_geo_crop_h() - 0.3).abs() < 0.02,
            "down to the pointer"
        );
    }
    // Every geometry agrees with the map from the source: a point just
    // inside the outline is on the photo, one just outside it is not.
    type Set = fn(&App);
    let cases: [(&str, Set); 5] = [
        ("turned", |a| a.set_geo_angle(-12.0)),
        ("a quarter and turned", |a| {
            a.set_geo_turns(1);
            a.set_geo_angle(7.0);
        }),
        ("flipped and turned", |a| {
            a.set_geo_flip(true);
            a.set_geo_angle(9.0);
        }),
        ("tilted", |a| a.set_geo_vertical(40.0)),
        ("desqueezed", |a| a.set_geo_desqueeze(1.33)),
    ];
    for (case, set) in cases {
        let app = window(1);
        let (state, _base) = draw_setup(&app);
        set(&app);
        plane_in_place(&app, &state);
        let g = super::read_geometry(&app);
        for t in [0.1f32, 0.5, 0.9] {
            for (edge, out) in [
                ((t * SW, 0.0), (0.0, -1.0)),
                ((t * SW, SH), (0.0, 1.0)),
                ((0.0, t * SH), (-1.0, 0.0)),
                ((SW, t * SH), (1.0, 0.0)),
            ] {
                for (by, on) in [(-3.0f32, true), (3.0, false)] {
                    let s = (edge.0 + out.0 * by, edge.1 + out.1 * by);
                    let r = g.to_plane(s, SW, SH);
                    assert_eq!(
                        on_photo(&app, (r.0 / SW, r.1 / SH)),
                        on,
                        "{case}: source point {s:?}"
                    );
                }
            }
        }
    }
}

/// A press that just misses the crop takes the side or the corner it
/// missed, all along each side; past that reach it draws, and just
/// inside a side it moves the crop.
#[test]
fn a_near_miss_of_the_crop_resizes_it() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let pressed = Rc::new(RefCell::new(Vec::new()));
    {
        let pressed = pressed.clone();
        app.on_crop_pressed(move |i| pressed.borrow_mut().push(i));
    }
    // The view held still under the clicks that miss.
    app.on_toggle_zoom(|_, _| {});
    let (l, t) = (base.x + app.get_crop_left(), base.y + app.get_crop_top());
    let (w, h) = (app.get_crop_width(), app.get_crop_height());
    let (r, b) = (l + w, t + h);
    let (qx, qy) = (l + w * 0.3, t + h * 0.3);
    for (at, want) in [
        ((qx, t - 15.0), Some(1)),
        ((r + 15.0, qy), Some(3)),
        ((qx, b + 15.0), Some(5)),
        ((l - 15.0, qy), Some(7)),
        ((l - 15.0, t - 15.0), Some(0)),
        ((r + 15.0, t - 15.0), Some(2)),
        ((r + 15.0, b + 15.0), Some(4)),
        ((l - 15.0, b + 15.0), Some(6)),
        ((qx, t + 4.0), Some(8)),
        ((l + 4.0, qy), Some(8)),
        ((qx, t - 17.0), None),
        ((r + 17.0, qy), None),
        ((l - 17.0, t - 17.0), None),
    ] {
        pressed.borrow_mut().clear();
        crate::testing::click(&app, at.0, at.1);
        assert_eq!(pressed.borrow().first().copied(), want, "at {at:?}");
    }
    // And the drag resizes: the left side alone, the rest left be.
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let (x, y) = at(&app, base, (0.4, 0.45));
    drag(&app, &[(x - 12.0, y), (x - 32.0, y), (x - 52.0, y)]);
    crop_is(&app, [0.3, 0.4, 0.3, 0.2]);
    assert_eq!(app.get_geo_angle(), 0.0);
    // Two pixels farther out than the last that resizes, it draws.
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let (x, y) = at(&app, base, (0.4, 0.45));
    drag(&app, &[(x - 17.0, y), (x - 57.0, y - 60.0)]);
    crop_is(&app, [0.2575, 0.25, 0.1, 0.2]);
}

/// Zoomed in until the photo covers the view there is no canvas to turn
/// it by: every press outside the crop draws, to the view's very edge.
#[test]
fn a_photo_past_the_view_leaves_nothing_to_turn_by() {
    let app = window(1);
    let (state, base) = draw_setup(&app);
    let (vw, vh) = (app.get_view_width() as f32, app.get_view_height() as f32);
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 8.0;
        st.develop.image_size = (SW as u32, SH as u32);
        st.develop.center = (SW / 2.0, SH / 2.0);
    }
    assert!(vw < 8.0 * SW && vh < 8.0 * SH);
    for f in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let scale = app.window().scale_factor();
        assert!(
            app.invoke_crop_photo_at(f.0 * vw / scale, f.1 * vh / scale),
            "{f:?}"
        );
    }
    drag(
        &app,
        &[
            (base.x + 2.0, base.y + 40.0),
            (base.x + 60.0, base.y + 90.0),
        ],
    );
    assert_eq!(app.get_geo_angle(), 0.0, "not turned");
    assert!(app.get_geo_crop_w() < 0.1, "drawn");
}

/// Under the crop tool a middle drag pans, from the crop's body as
/// from outside it: the crop is neither moved nor drawn anew, and
/// the tool stays up.
#[test]
fn a_middle_drag_pans_under_the_crop() {
    use slint::platform::PointerEventButton;
    let app = window(1);
    let (state, base) = draw_setup(&app);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (SW as u32, SH as u32);
        st.develop.center = (SW / 2.0, SH / 2.0);
    }
    let middle = PointerEventButton::Middle;
    let center = || state.borrow().develop.center;
    for f in [(0.5, 0.5), (0.05, 0.05)] {
        let (x, y) = at(&app, base, f);
        let before = center();
        crate::testing::drag_with(&app, middle, &[(x, y), (x + 10.0, y), (x + 40.0, y + 20.0)]);
        assert_ne!(center(), before, "a middle drag from {f:?} panned");
        assert!(app.get_crop_mode(), "the crop is still up");
        assert_eq!(
            (app.get_geo_crop_x(), app.get_geo_crop_w()),
            (0.4, 0.2),
            "and untouched"
        );
        assert!(state.borrow().develop.crop_draw.is_none(), "nothing drawn");
    }
    // A left press while the middle pans outside the crop draws
    // nothing, its release or not.
    let (x, y) = at(&app, base, (0.05, 0.05));
    let p = |dx: f32| slint::LogicalPosition::new(x + dx, y);
    let left = PointerEventButton::Left;
    use slint::platform::WindowEvent;
    for event in [
        WindowEvent::PointerMoved { position: p(0.0) },
        WindowEvent::PointerPressed {
            position: p(0.0),
            button: middle,
        },
        WindowEvent::PointerMoved { position: p(10.0) },
        WindowEvent::PointerPressed {
            position: p(10.0),
            button: left,
        },
        WindowEvent::PointerMoved { position: p(60.0) },
        WindowEvent::PointerReleased {
            position: p(60.0),
            button: left,
        },
        WindowEvent::PointerReleased {
            position: p(60.0),
            button: middle,
        },
    ] {
        app.window().dispatch_event(event);
    }
    assert!(state.borrow().develop.crop_draw.is_none(), "nothing drawn");
    assert_eq!((app.get_geo_crop_x(), app.get_geo_crop_w()), (0.4, 0.2));
    // A middle click on the crop's body: 200% there.
    let (x, y) = at(&app, base, (0.5, 0.5));
    crate::testing::click_with(&app, middle, x, y);
    assert_eq!(state.borrow().develop.zoom, 2.0);
    assert_eq!(app.get_geo_crop_x(), 0.4, "the crop untouched");
}

/// Space pressed, held (its repeats), or let go on the window's keys.
fn space(app: &App, kind: char) {
    use slint::platform::WindowEvent;
    let text: slint::SharedString = " ".into();
    app.window().dispatch_event(match kind {
        'p' => WindowEvent::KeyPressed { text },
        'r' => WindowEvent::KeyPressRepeated { text },
        _ => WindowEvent::KeyReleased { text },
    });
}

/// [`turn_setup`] with the picture's size known, so a drag pans, and
/// the history at rest.
fn hand_setup() -> (
    App,
    Rc<crate::Shared>,
    Rc<crate::worker::Worker>,
    slint::LogicalPosition,
) {
    let (app, state, worker, base) = turn_setup(1);
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (SW as u32, SH as u32);
        // Where `local` has the plane, so all of it can be pressed.
        st.develop.center = (0.0, 0.0);
    }
    rest();
    (app, state, worker, base)
}

/// Space held over the crop, a left drag from `from` (a fraction of
/// the plane): it pans by the drag, moves, turns, and draws nothing,
/// makes no step, and its release does not zoom.
#[track_caller]
fn space_drag_pans(from: (f32, f32)) {
    let (app, state, _worker, base) = hand_setup();
    let steps = state.borrow().sidecars[0].history.len();
    let before = state.borrow().develop.center;
    let (x, y) = at(&app, base, from);
    space(&app, 'p');
    space(&app, 'r');
    drag(&app, &[(x, y), (x + 10.0, y), (x + 40.0, y + 20.0)]);
    space(&app, 'r');
    space(&app, 'u');
    rest();
    crop_is(&app, [0.4, 0.4, 0.2, 0.2]);
    assert_eq!(app.get_geo_angle(), 0.0, "not turned");
    let st = state.borrow();
    assert_eq!(
        st.develop.center,
        (before.0 - 40.0, before.1 - 20.0),
        "panned by the drag"
    );
    assert_eq!(st.develop.zoom, 1.0, "a hold that panned does not zoom");
    assert_eq!(st.sidecars[0].history.len(), steps, "no step");
    assert!(app.get_crop_mode(), "the crop is still open");
}

#[test]
fn space_and_a_drag_inside_the_crop_pans() {
    space_drag_pans((0.5, 0.5));
}

#[test]
fn space_and_a_drag_outside_the_crop_pans() {
    space_drag_pans((0.1, 0.1));
}

#[test]
fn space_and_a_drag_on_a_corner_or_an_edge_of_the_crop_pans() {
    space_drag_pans((0.6, 0.6));
    space_drag_pans((0.4, 0.5));
}

/// Draw, the level, and a guide in hand: Space's drag pans and each is
/// still in hand after, to draw as before.
#[test]
fn space_and_a_drag_pans_over_draw_the_level_and_a_guide() {
    let (app, state, _worker, base) = hand_setup();
    let (x, y) = at(&app, base, (0.5, 0.5));
    let path = [(x, y), (x + 10.0, y), (x + 40.0, y + 20.0)];
    let pans = |what: &str| {
        let before = state.borrow().develop.center;
        space(&app, 'p');
        drag(&app, &path);
        space(&app, 'u');
        let st = state.borrow();
        assert_eq!(
            st.develop.center,
            (before.0 - 40.0, before.1 - 20.0),
            "{what}"
        );
        assert_eq!(st.develop.zoom, 1.0, "{what}");
    };
    app.set_crop_draw_armed(true);
    pans("Draw");
    assert!(app.get_crop_draw_armed(), "Draw still in hand");
    crop_is(&app, [0.4, 0.4, 0.2, 0.2]);
    app.set_level_mode(true);
    pans("the level");
    assert!(app.get_level_mode(), "the level still in hand");
    assert_eq!(app.get_geo_angle(), 0.0);
    app.set_level_mode(false);
    let strokes = Rc::new(std::cell::Cell::new(0));
    let n = strokes.clone();
    app.on_guide_stroke(move |_, _, _, _| n.set(n.get() + 1));
    app.set_guide_mode("Vertical".into());
    pans("a guide");
    assert_eq!(strokes.get(), 0, "no stroke");
    drag(&app, &path);
    assert_eq!(strokes.get(), 1, "the guide draws again");
}

/// In the crop a tap of Space zooms once, at its release, and a held
/// one too, however often the key repeats; Shift taken meanwhile does
/// not lose the release.
#[test]
fn space_tapped_or_held_in_the_crop_zooms_once() {
    use slint::platform::{Key, WindowEvent};
    let (app, _state, _worker, base) = hand_setup();
    let zooms = Rc::new(std::cell::Cell::new(0));
    let n = zooms.clone();
    app.on_zoom_key(move |_| n.set(n.get() + 1));
    space(&app, 'p');
    assert_eq!(zooms.get(), 0, "it waits for the release");
    space(&app, 'u');
    assert_eq!(zooms.get(), 1, "a tap");
    space(&app, 'p');
    for _ in 0..4 {
        space(&app, 'r');
    }
    space(&app, 'u');
    assert_eq!(zooms.get(), 2, "a hold");
    let shift: slint::SharedString = Key::Shift.into();
    space(&app, 'p');
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    space(&app, 'u');
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
    assert_eq!(zooms.get(), 3, "let go with Shift held");
    let (x, y) = at(&app, base, (0.5, 0.5));
    drag(&app, &[(x, y), (x + 20.0, y)]);
    assert!(app.get_geo_crop_x() > 0.4, "the hand is put down");
}

/// Shift is no hand in the crop: its drag inside still moves the crop.
#[test]
fn shift_is_no_hand_in_the_crop() {
    use slint::platform::{Key, WindowEvent};
    let (app, state, _worker, base) = hand_setup();
    let before = state.borrow().develop.center;
    let text: slint::SharedString = Key::Shift.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    let (x, y) = at(&app, base, (0.5, 0.5));
    drag(&app, &[(x, y), (x + 20.0, y)]);
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    assert!(app.get_geo_crop_x() > 0.4, "moved");
    assert_eq!(state.borrow().develop.center, before);
}

/// Space pressed in the middle of a drag of the crop's body, a corner,
/// a crop drawn, a turn, or Draw: the drag goes on as without it, and
/// the release of the key does not zoom under it.
#[test]
fn space_in_a_crop_drag_leaves_it_be() {
    let end = |with: bool, from: (f32, f32), draw: bool| {
        let (app, state, _worker, base) = hand_setup();
        app.set_crop_draw_armed(draw);
        let before = state.borrow().develop.center;
        let (x, y) = at(&app, base, from);
        press_through(&app, &[(x, y), (x + 10.0, y)]);
        if with {
            space(&app, 'p');
            space(&app, 'r');
        }
        let p = |dx: f32| slint::LogicalPosition::new(x + dx, y);
        let to = |dx: f32| slint::platform::WindowEvent::PointerMoved { position: p(dx) };
        app.window().dispatch_event(to(20.0));
        if with {
            space(&app, 'u');
        }
        app.window().dispatch_event(to(30.0));
        release_at(&app, (x + 30.0, y));
        let st = state.borrow();
        assert_eq!((st.develop.center, st.develop.zoom), (before, 1.0));
        (
            app.get_geo_crop_x(),
            app.get_geo_crop_w(),
            app.get_geo_angle(),
        )
    };
    for (from, draw) in [
        ((0.5, 0.5), false),
        ((0.5, 0.1), false),
        ((-0.1, 0.1), false),
        ((0.4, 0.4), false),
        ((0.5, 0.5), true),
    ] {
        let plain = end(false, from, draw);
        assert_ne!(plain, (0.4, 0.2, 0.0), "the drag did something");
        assert_eq!(end(true, from, draw), plain, "from {from:?}, Draw {draw}");
    }
}

/// Space let go before the button: the pan goes on to the button's
/// release, as over the other tools, and the crop is dragged again
/// after it.
#[test]
fn a_pan_over_the_crop_outlives_space() {
    let (app, state, _worker, base) = hand_setup();
    let before = state.borrow().develop.center;
    let (x, y) = at(&app, base, (0.5, 0.5));
    space(&app, 'p');
    press_through(&app, &[(x, y), (x + 10.0, y)]);
    space(&app, 'u');
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x + 30.0, y),
        });
    release_at(&app, (x + 30.0, y));
    assert_eq!(state.borrow().develop.center, (before.0 - 30.0, before.1));
    assert_eq!(state.borrow().develop.zoom, 1.0);
    crop_is(&app, [0.4, 0.4, 0.2, 0.2]);
    // The crop went with the picture.
    drag(&app, &[(x + 30.0, y), (x + 50.0, y)]);
    assert!(app.get_geo_crop_x() > 0.4, "the crop moves again");
}

/// The Angle slider given the keys, by a press on its label.
fn take_angle(app: &App) {
    let (x, y) = crate::testing::slider_label(app, "RotateSection::angle");
    crate::testing::click(app, x, y);
    assert_ne!(
        app.global::<crate::SliderKeys>().get_holder(),
        0,
        "the slider has the keys"
    );
}

/// With the Angle slider holding the keys, Space over the crop is the
/// hand all the same, and its tap still zooms once, at the release.
/// The slider keeps the keys through both, so an arrow after is its
/// own and steps no frame.
#[test]
fn space_is_the_hand_in_the_crop_and_leaves_its_slider_the_keys() {
    use slint::platform::Key;
    let (app, state, _worker, base) = turn_setup(2);
    state.borrow_mut().develop.image_size = (SW as u32, SH as u32);
    state.borrow_mut().develop.center = (0.0, 0.0);
    rest();
    let zooms = Rc::new(std::cell::Cell::new(0));
    let n = zooms.clone();
    app.on_zoom_key(move |_| n.set(n.get() + 1));
    take_angle(&app);
    let arrow = |after: &str| {
        let angle = app.get_geo_angle();
        crate::testing::press(&app, Key::RightArrow);
        assert!(app.get_geo_angle() > angle, "{after}: the arrow turns");
        assert_eq!(app.get_selected(), 0, "{after}: and steps no frame");
    };
    arrow("at first");
    space(&app, 'p');
    space(&app, 'r');
    assert_eq!(zooms.get(), 0, "it waits for the release");
    space(&app, 'u');
    assert_eq!(zooms.get(), 1, "a tap");
    arrow("a tap");

    let (before, crop, angle) = (
        state.borrow().develop.center,
        app.get_geo_crop_x(),
        app.get_geo_angle(),
    );
    let (x, y) = at(&app, base, (0.5, 0.5));
    space(&app, 'p');
    space(&app, 'r');
    drag(&app, &[(x, y), (x + 10.0, y), (x + 40.0, y)]);
    space(&app, 'u');
    assert_eq!(state.borrow().develop.center, (before.0 - 40.0, before.1));
    assert_eq!(zooms.get(), 1, "a hold that panned does not zoom");
    assert_eq!((app.get_geo_crop_x(), app.get_geo_angle()), (crop, angle));
    // The pointer moving on over the crop, and out of it and back,
    // leaves the slider the keys too, until a press on the picture.
    let to = |x: f32, y: f32| {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y),
            });
        slint::platform::update_timers_and_animations();
    };
    to(x + 45.0, y);
    arrow("a pan, and a move");
    let (ox, oy) = at(&app, base, (0.1, 0.1));
    to(ox, oy);
    to(x + 45.0, y);
    arrow("a pan, and a move out and back");
}

/// The zoom on a chord a focused switch passes on (Space it keeps):
/// its release is the switch's, so it zooms at once, however often it
/// is pressed, and puts no hand up over the crop.
#[test]
fn a_zoom_a_switch_passes_on_puts_no_hand_up() {
    use slint::platform::{Key, WindowEvent};
    let (app, state, _worker, base) = hand_setup();
    crate::keys::set_for_tests("zoom-1to1", "Ctrl+K");
    let zooms = Rc::new(std::cell::Cell::new(0));
    let n = zooms.clone();
    app.on_zoom_key(move |_| n.set(n.get() + 1));
    let on = app.get_geo_past_edge();
    let (p, size) = crate::testing::by_id(&app, "CropSection::past-edge-toggle");
    crate::testing::click(&app, p.x + 10.0, p.y + size.height / 2.0);
    assert_ne!(app.get_geo_past_edge(), on, "the switch took the click");
    let ctrl: slint::SharedString = Key::Control.into();
    for taps in 1..=2 {
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "k".into() });
        assert_eq!(zooms.get(), taps, "at once");
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "k".into() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: ctrl.clone() });
        assert_eq!(zooms.get(), taps, "and no more");
    }
    let (before, left) = (state.borrow().develop.center, app.get_geo_crop_x());
    let (x, y) = at(&app, base, (0.5, 0.5));
    drag(&app, &[(x, y), (x + 20.0, y)]);
    assert_eq!(state.borrow().develop.center, before, "no pan");
    assert!(app.get_geo_crop_x() > left, "the crop moves");
    crate::keys::reset_for_tests();
}

/// The window left with Space held under the slider: the release is
/// never heard, and the hand is not left up.
#[test]
fn the_window_left_puts_the_sliders_hand_down() {
    use slint::platform::WindowEvent;
    let (app, _state, _worker, base) = hand_setup();
    take_angle(&app);
    space(&app, 'p');
    app.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    slint::platform::update_timers_and_animations();
    app.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    slint::platform::update_timers_and_animations();
    let (x, y) = at(&app, base, (0.5, 0.5));
    drag(&app, &[(x, y), (x + 20.0, y)]);
    assert!(app.get_geo_crop_x() > 0.4, "the crop moves");
}

/// The crop left with Space held, by Esc or by Done: the release does
/// not zoom the view it was closed to.
#[test]
fn the_crop_left_with_space_held_zooms_nothing() {
    for done in [false, true] {
        let (app, _state, _worker, base) = hand_setup();
        let zooms = Rc::new(std::cell::Cell::new(0));
        let n = zooms.clone();
        app.on_zoom_key(move |_| n.set(n.get() + 1));
        space(&app, 'p');
        if done {
            crate::testing::click_id(&app, "CropSection::crop-done-button");
        } else {
            crate::testing::press(&app, slint::platform::Key::Escape);
        }
        assert!(!app.get_crop_mode(), "left, done {done}");
        space(&app, 'r');
        space(&app, 'u');
        assert_eq!(zooms.get(), 0, "done {done}");
        assert!(!app.get_crop_mode(), "still left, done {done}");
        // The keys back from the button to the picture.
        let (x, y) = at(&app, base, (0.5, 0.5));
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y),
            });
        space(&app, 'p');
        space(&app, 'u');
        assert_eq!(zooms.get(), 1, "the next tap zooms, done {done}");
    }
}

/// Under the hand the wheel still zooms and a middle drag still pans.
#[test]
fn the_wheel_and_a_middle_drag_work_under_the_crops_hand() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (app, state, _worker, base) = hand_setup();
    let (x, y) = at(&app, base, (0.5, 0.5));
    space(&app, 'p');
    let before = state.borrow().develop.center;
    crate::testing::drag_with(
        &app,
        PointerEventButton::Middle,
        &[(x, y), (x + 10.0, y), (x + 40.0, y + 20.0)],
    );
    assert_eq!(
        state.borrow().develop.center,
        (before.0 - 40.0, before.1 - 20.0)
    );
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(x, y),
        delta_x: 0.0,
        delta_y: 60.0,
    });
    assert!(state.borrow().develop.zoom > 1.0, "zoomed in");
    crop_is(&app, [0.4, 0.4, 0.2, 0.2]);
}

/// Space typed in the custom ratio's box is the box's, with the crop
/// open: no hand, and no zoom.
#[test]
fn space_in_the_ratios_box_is_typed() {
    let (app, _state, _worker, base) = hand_setup();
    let zooms = Rc::new(std::cell::Cell::new(0));
    let n = zooms.clone();
    app.on_zoom_key(move |_| n.set(n.get() + 1));
    app.set_aspect_name("Custom".into());
    app.set_aspect_custom("".into());
    let (p, size) = crate::testing::by_id(&app, "CropSection::custom-aspect-field");
    crate::testing::click(&app, p.x + size.width / 2.0, p.y + size.height / 2.0);
    crate::testing::type_text(&app, "7 :3");
    assert_eq!(app.get_aspect_custom(), "7 :3");
    assert_eq!(zooms.get(), 0);
    let (x, y) = at(&app, base, (0.5, 0.5));
    let left = app.get_geo_crop_x();
    drag(&app, &[(x, y), (x + 20.0, y)]);
    assert!(app.get_geo_crop_x() > left, "no hand left up");
}

/// The zoom on Ctrl+K: held, it is the hand over the crop and over a
/// brush, and either of the two keys let go first puts the hand down
/// when K goes, its zoom with it.
#[test]
fn a_zoom_on_a_chord_is_let_go_in_either_order() {
    use slint::platform::{Key, WindowEvent};
    for tool in ["crop", "heal"] {
        for ctrl_first in [false, true] {
            let (app, state, _worker, base) = hand_setup();
            crate::keys::set_for_tests("zoom-1to1", "Ctrl+K");
            if tool == "heal" {
                app.set_crop_mode(false);
                app.set_panel_tab("Retouch".into());
                app.invoke_retouch_toggled("Heal".into());
            }
            let case = format!("{tool}, Ctrl first {ctrl_first}");
            let zooms = Rc::new(std::cell::Cell::new(0));
            let n = zooms.clone();
            app.on_zoom_key(move |_| n.set(n.get() + 1));
            let ctrl: slint::SharedString = Key::Control.into();
            let k: slint::SharedString = "k".into();
            let down = |text: &slint::SharedString| {
                app.window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            };
            let up = |text: &slint::SharedString| {
                app.window()
                    .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
            };
            down(&ctrl);
            down(&k);
            assert_eq!(zooms.get(), 0, "{case}: it waits");
            if ctrl_first {
                up(&ctrl);
                up(&k);
            } else {
                up(&k);
                up(&ctrl);
            }
            assert_eq!(zooms.get(), 1, "{case}: a tap");
            let before = state.borrow().develop.center;
            let (x, y) = at(&app, base, (0.5, 0.5));
            drag(&app, &[(x, y), (x + 10.0, y), (x + 20.0, y)]);
            assert_eq!(state.borrow().develop.center, before, "{case}: no hand");
            crate::keys::reset_for_tests();
        }
    }
}

/// A middle click during a left drag of the crop's body takes the
/// window's hold on the drag with it: the drag ends there, and the
/// next left drag of the body moves the crop again.
#[test]
fn a_middle_click_in_a_crop_drag_ends_it() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let app = window(1);
    let (state, base) = draw_setup(&app);
    let (left, middle) = (PointerEventButton::Left, PointerEventButton::Middle);
    let (x, y) = at(&app, base, (0.5, 0.5));
    let p = |dx: f32| slint::LogicalPosition::new(x + dx, y);
    for event in [
        WindowEvent::PointerMoved { position: p(0.0) },
        WindowEvent::PointerPressed {
            position: p(0.0),
            button: left,
        },
        WindowEvent::PointerMoved { position: p(20.0) },
        WindowEvent::PointerPressed {
            position: p(20.0),
            button: middle,
        },
        WindowEvent::PointerReleased {
            position: p(20.0),
            button: middle,
        },
    ] {
        app.window().dispatch_event(event);
    }
    assert!(state.borrow().develop.crop_drag.is_none(), "the drag ended");
    let moved = app.get_geo_crop_x();
    assert!(moved > 0.4, "it moved first: {moved}");
    // Off the window and released there: nothing reaches the body.
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: p(400.0),
        button: left,
    });
    let (x, y) = at(&app, base, (moved + 0.1, 0.5));
    crate::testing::drag(&app, &[(x, y), (x + 10.0, y), (x + 20.0, y)]);
    assert!(app.get_geo_crop_x() > moved, "the next drag moves it");
    assert!(state.borrow().develop.crop_drag.is_none());
}

#[test]
fn a_right_click_outside_the_crop_still_opens_the_frame_menu() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let press = at(&app, base, (0.05, 0.05));
    let position = slint::LogicalPosition::new(press.0, press.1);
    let button = slint::platform::PointerEventButton::Right;
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed { position, button });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased { position, button });
    assert!(app.get_menu_up(), "a right click still opens the menu");
    // And drew nothing: it is not a draw gesture.
    assert_eq!(app.get_geo_crop_x(), 0.4);
}

#[test]
fn a_pointer_cancel_mid_draw_clears_the_anchor() {
    let app = window(1);
    let (state, base) = draw_setup(&app);
    app.set_crop_draw_armed(true);
    let press = at(&app, base, (0.05, 0.05));
    let to = at(&app, base, (0.5, 0.4));
    let button = slint::platform::PointerEventButton::Left;
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(press.0, press.1),
        });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: slint::LogicalPosition::new(press.0, press.1),
            button,
        });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(to.0, to.1),
        });
    assert!(
        state.borrow().develop.crop_draw.is_some(),
        "the drag cleared the threshold and started a draw"
    );
    // The window lets go of the gesture instead of a release
    // ending it (focus lost, here simulated as the pointer
    // leaving the window mid-drag).
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    assert!(
        state.borrow().develop.crop_draw.is_none(),
        "the cancel let go of the anchor"
    );
}

/// The window points of an arc about `center` (window pixels), 280
/// pixels out, so off the photo to the left of a crop at its middle,
/// from `from` degrees counter-clockwise on the screen through `by`
/// more, in 5° steps: a drag sweeping `by` about it.
fn arc(center: (f32, f32), from: f32, by: f32) -> Vec<(f32, f32)> {
    let steps = (by.abs() / 5.0).ceil() as usize;
    (0..=steps)
        .map(|i| {
            let b = (from + by * i as f32 / steps as f32).to_radians();
            (center.0 + 280.0 * b.cos(), center.1 - 280.0 * b.sin())
        })
        .collect()
}

/// The middle of the crop on screen, in window pixels, as the
/// overlay's rectangle has it.
fn crop_middle(app: &App, base: slint::LogicalPosition) -> (f32, f32) {
    (
        base.x + app.get_crop_left() + app.get_crop_width() / 2.0,
        base.y + app.get_crop_top() + app.get_crop_height() / 2.0,
    )
}

/// How far a source point turned on screen, counter-clockwise, about
/// the plane's middle, from one geometry to the next: what the eye
/// sees the picture do.
fn seen_turn(before: &greycard_edit::Geometry, after: &greycard_edit::Geometry) -> f32 {
    let bearing = |g: &greycard_edit::Geometry| {
        let (x, y) = g.to_plane((300.0, 100.0), SW, SH);
        let (pw, ph) = g.plane_size(SW, SH);
        (-(y - ph / 2.0)).atan2(x - pw / 2.0).to_degrees()
    };
    (bearing(after) - bearing(before) + 540.0).rem_euclid(360.0) - 180.0
}

/// A drag from off the photo with nothing in hand turns the picture by
/// the angle the pointer sweeps about the crop's middle: counter-
/// clockwise up, clockwise down, across the bearing's seam behind the
/// middle (165° to 185°) with no jump, and the way the pointer went
/// on screen with the frame mirrored or turned a quarter too. The
/// crop is refitted on the slider's path, and the grid it lays goes
/// with the release.
#[test]
fn a_drag_off_the_photo_turns_the_picture_by_its_sweep() {
    for (flip, turns) in [(false, 0), (true, 0), (true, 1), (false, 3)] {
        for by in [20.0f32, -15.0] {
            let app = window(1);
            let (state, base) = draw_setup(&app);
            app.set_geo_flip(flip);
            app.set_geo_turns(turns);
            let before = super::read_geometry(&app);
            drag(&app, &arc(crop_middle(&app, base), 165.0, by));
            let after = super::read_geometry(&app);
            let case = format!("flip {flip}, turns {turns}, by {by}");
            assert!((after.angle - by).abs() < 0.05, "{case}: {}", after.angle);
            assert!(
                (seen_turn(&before, &after) - by).abs() < 0.05,
                "{case}: seen {}",
                seen_turn(&before, &after)
            );
            assert!(app.get_geo_has_crop(), "{case}: the crop kept");
            assert!(!app.get_angle_moving(), "{case}: no grid after it");
            assert!(state.borrow().develop.crop_turn.is_none(), "{case}");
            assert!(
                state.borrow().develop.crop_draw.is_none(),
                "{case}: nothing drawn"
            );
        }
    }
}

/// The pivot is the crop's middle where the overlay's rectangle has
/// it, so a crop away from the view's middle turns by the sweep about
/// its own middle. The rectangle is the render step's, worked out at
/// any zoom and pan, so the turn reads no zoom or pan of its own.
#[test]
fn a_turn_pivots_on_the_crop_where_the_view_shows_it() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    crop_at(&app, [0.55, 0.5, 0.2, 0.25]);
    drag(&app, &arc(crop_middle(&app, base), 175.0, -25.0));
    assert!(
        (app.get_geo_angle() + 25.0).abs() < 0.05,
        "{}",
        app.get_geo_angle()
    );
}

/// A turn stops at the slider's ends, and a drag carried on past one
/// and back comes back where it left, as the slider's own drag does.
#[test]
fn a_turn_stops_at_the_sliders_ends() {
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let middle = crop_middle(&app, base);
    drag(&app, &arc(middle, 200.0, 80.0));
    assert_eq!(app.get_geo_angle(), 45.0);
    app.set_geo_angle(-40.0);
    drag(&app, &arc(middle, 200.0, -30.0));
    assert_eq!(app.get_geo_angle(), -45.0);
    app.set_geo_angle(0.0);
    let mut there_and_back = arc(middle, 200.0, 80.0);
    there_and_back.extend(arc(middle, 280.0, -50.0));
    drag(&app, &there_and_back);
    assert!(
        (app.get_geo_angle() - 30.0).abs() < 0.05,
        "{}",
        app.get_geo_angle()
    );
}

/// Shift makes a turn a tenth as fine, as it does a slider's drag,
/// taken or let go in the middle of one.
#[test]
fn shift_turns_a_tenth_as_far() {
    let mut turn = super::Turn::new((0.0, 0.0), (100.0, 0.0), 2.0);
    let at = |deg: f32| {
        let b = deg.to_radians();
        (100.0 * b.cos(), -100.0 * b.sin())
    };
    assert!((turn.moved(at(10.0), false) - 12.0).abs() < 1e-4);
    assert!((turn.moved(at(30.0), true) - 14.0).abs() < 1e-4);
    assert!((turn.moved(at(20.0), false) - 4.0).abs() < 1e-4);
    // Through the window, with Shift held.
    let app = window(1);
    let (_state, base) = draw_setup(&app);
    let shift: slint::SharedString = slint::platform::Key::Shift.into();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: shift.clone(),
        });
    drag(&app, &arc(crop_middle(&app, base), 200.0, 30.0));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: shift });
    assert!(
        (app.get_geo_angle() - 3.0).abs() < 0.05,
        "{}",
        app.get_geo_angle()
    );
}

/// Near the crop's middle the pointer turns nothing: the angle holds
/// while it is there, and where it comes out the bearing is taken
/// afresh, so passing by the middle to the far side is no half turn.
#[test]
fn a_pointer_near_the_middle_turns_nothing() {
    let at = |deg: f32, r: f32| {
        let b = deg.to_radians();
        (r * b.cos(), -r * b.sin())
    };
    let mut turn = super::Turn::new((0.0, 0.0), at(0.0, 100.0), 0.0);
    assert!((turn.moved(at(10.0, 100.0), false) - 10.0).abs() < 1e-4);
    // In past the middle, a few pixels off it, and out on the far side.
    assert!((turn.moved(at(10.0, 20.0), false) - 10.0).abs() < 1e-4);
    assert!((turn.moved(at(190.0, 5.0), false) - 10.0).abs() < 1e-4);
    assert!((turn.moved(at(170.0, 100.0), false) - 10.0).abs() < 1e-4);
    // And on from there by its sweep.
    assert!((turn.moved(at(180.0, 100.0), false) - 20.0).abs() < 1e-4);
    // Pressed near the middle: the turn starts where the pointer leaves.
    let mut turn = super::Turn::new((0.0, 0.0), at(0.0, 10.0), 5.0);
    assert!((turn.moved(at(90.0, 100.0), false) - 5.0).abs() < 1e-4);
    assert!((turn.moved(at(80.0, 100.0), false) + 5.0).abs() < 1e-4);
}

/// A window with `count` frames, the first open over a source of `SW`
/// by `SH` at zoom 1, on the Crop tab in crop mode with a small crop
/// at the middle, and the viewport's top left.
fn turn_setup(
    count: usize,
) -> (
    App,
    Rc<crate::Shared>,
    Rc<crate::worker::Worker>,
    slint::LogicalPosition,
) {
    let app = window(count);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(count));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (SW as u32, SH as u32);
        st.develop.shown_size = (SW as u32, SH as u32);
        st.develop.shown_turn = Some((0, crate::panel::edit::current_turn(&st)));
        st.develop.zoom = 1.0;
    }
    app.set_panel_tab("Crop".into());
    app.set_crop_mode(true);
    crop_at(&app, [0.4, 0.4, 0.2, 0.2]);
    let base = ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    (app, state, worker, base)
}

/// A left press at `path[0]` and a move through the rest, not let go.
fn press_through(app: &App, path: &[(f32, f32)]) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let p = |q: (f32, f32)| slint::LogicalPosition::new(q.0, q.1);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: p(path[0]),
    });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: p(path[0]),
        button: PointerEventButton::Left,
    });
    for &q in &path[1..] {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: p(q) });
    }
}

fn release_at(app: &App, q: (f32, f32)) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(q.0, q.1),
            button: slint::platform::PointerEventButton::Left,
        });
}

/// Holding Alt during a crop rotation does not show the previous slider's
/// clipping overlay.
#[test]
fn alt_in_a_turn_shows_no_clipping() {
    let (app, _state, _worker, base) = turn_setup(1);
    let hold = app.global::<crate::SliderHold>();
    hold.invoke_hold(crate::AltView::Highlights);
    hold.set_held(false);
    let path = arc(crop_middle(&app, base), 165.0, 10.0);
    press_through(&app, &path);
    assert!(hold.get_held(), "turning");
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Alt.into(),
        });
    assert_eq!(app.get_alt_view(), crate::AltView::None);
    release_at(&app, *path.last().unwrap());
}

/// Culling entered in the middle of a turn puts the turn down with
/// the other tools, the grid and the hold with it: the release after
/// it neither ends culling nor turns anything.
#[test]
fn culling_entered_mid_turn_puts_the_turn_down() {
    let (app, state, _worker, base) = turn_setup(1);
    let path = arc(crop_middle(&app, base), 200.0, -10.0);
    press_through(&app, &path);
    assert!(state.borrow().develop.crop_turn.is_some(), "turning");
    {
        let mut st = state.borrow_mut();
        crate::panel::cull::enter_developed(&mut st, &app);
    }
    {
        let st = state.borrow();
        assert!(st.develop.crop_turn.is_none(), "put down");
        assert!(st.culling.developed.is_some(), "in culling");
    }
    assert!(!app.get_angle_moving(), "no grid");
    assert!(!app.global::<crate::SliderHold>().get_held(), "no hold");
    release_at(&app, *path.last().unwrap());
    assert!(
        state.borrow().culling.developed.is_some(),
        "the release did not leave culling"
    );
}

/// Another frame opened in the middle of a turn (an arrow key with the
/// button held) puts the turn down: the moves after it set nothing on
/// the new frame.
#[test]
fn another_frame_opened_mid_turn_puts_the_turn_down() {
    let (app, state, _worker, base) = turn_setup(2);
    let middle = crop_middle(&app, base);
    press_through(&app, &arc(middle, 200.0, -10.0));
    assert!((app.get_geo_angle() + 10.0).abs() < 0.05, "turned first");
    app.invoke_select(1);
    assert!(state.borrow().develop.crop_turn.is_none(), "put down");
    assert!(!app.get_angle_moving());
    assert_eq!(app.get_geo_angle(), 0.0, "the new frame's own angle");
    let on = arc(middle, 190.0, -20.0);
    for &q in &on {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(q.0, q.1),
            });
    }
    release_at(&app, *on.last().unwrap());
    assert_eq!(app.get_geo_angle(), 0.0, "nothing set on the new frame");
}

/// A turn is one step in the history however long it rests on the
/// way, named as the Angle slider's step is ("Straighten"), and the
/// grid lies over the crop while it moves.
#[test]
fn a_turn_is_one_step_named_as_the_angles() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (app, state, _worker, base) = turn_setup(1);
    rest();
    let steps = state.borrow().sidecars[0].history.len();
    let path = arc(crop_middle(&app, base), 200.0, -12.0);
    let p = |i: usize| slint::LogicalPosition::new(path[i].0, path[i].1);
    let button = PointerEventButton::Left;
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: p(0) });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: p(0),
        button,
    });
    for i in 1..path.len() {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: p(i) });
        assert!(app.get_angle_moving(), "the grid while it moves");
        rest();
        assert_eq!(
            state.borrow().sidecars[0].history.len(),
            steps,
            "no step while it is held"
        );
    }
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: p(path.len() - 1),
        button,
    });
    assert!(!app.get_angle_moving(), "the grid goes at the release");
    rest();
    let st = state.borrow();
    let line = &st.sidecars[0];
    assert_eq!(line.history.len(), steps + 1, "one step");
    assert!((line.current().geometry.angle + 12.0).abs() < 0.05);
    let said = greycard_edit::history::describe_step(
        line.history.last().expect("the step before").edit(),
        line.current(),
        line.current_label(),
        &line.snapshots,
    );
    assert_eq!(said, "Straighten -12.0°");
}

/// With Draw in hand a drag from off the photo draws a crop too, from
/// the photo's nearest point, and with the level in hand it draws the
/// level's line, as before: neither turns the picture by the sweep.
#[test]
fn draw_or_the_level_in_hand_turns_nothing_by_a_sweep() {
    let app = window(1);
    let (state, base) = draw_setup(&app);
    app.set_crop_draw_armed(true);
    drag(
        &app,
        &[at(&app, base, (-0.05, 0.05)), at(&app, base, (0.3, 0.25))],
    );
    crop_is(&app, [0.0, 0.05, 0.3, 0.2]);
    assert_eq!(app.get_geo_angle(), 0.0, "Draw: not turned");
    // The level: a line 3° up from the left levels the picture by -3°,
    // where a sweep about the crop's middle would have said otherwise.
    app.set_level_mode(true);
    let from = at(&app, base, (0.05, 0.1));
    let to = (from.0 + 200.0, from.1 - 200.0 * 3f32.to_radians().tan());
    drag(
        &app,
        &[from, ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0), to],
    );
    assert!(
        (app.get_geo_angle() + 3.0).abs() < 0.05,
        "{}",
        app.get_geo_angle()
    );
    assert!(!app.get_level_mode(), "the level put down");
    assert!(state.borrow().develop.crop_turn.is_none());
}

/// A click off the photo that never drags turns nothing and takes no
/// hold: it zooms (`a_plain_click_outside_the_crop_still_zooms`).
#[test]
fn a_click_off_the_photo_turns_nothing() {
    let app = window(1);
    let (state, base) = draw_setup(&app);
    let p = at(&app, base, (-0.1, 0.1));
    crate::testing::click(&app, p.0, p.1);
    assert_eq!(app.get_geo_angle(), 0.0);
    assert!(!app.get_angle_moving());
    assert!(!app.global::<crate::SliderHold>().get_held());
    assert!(state.borrow().develop.crop_turn.is_none());
    crop_is(&app, [0.4, 0.4, 0.2, 0.2]);
}

/// The crop set to `c` (fractions of the plane) and the overlay's
/// rectangle with it, as the render step would leave them: what
/// a drag on the picture then finds there.
fn crop_at(app: &App, c: [f32; 4]) {
    app.set_geo_has_crop(true);
    app.set_geo_crop_x(c[0]);
    app.set_geo_crop_y(c[1]);
    app.set_geo_crop_w(c[2]);
    app.set_geo_crop_h(c[3]);
    let (l, t) = local(app, (c[0], c[1]));
    let (r, b) = local(app, (c[0] + c[2], c[1] + c[3]));
    app.set_crop_left(l);
    app.set_crop_top(t);
    app.set_crop_width(r - l);
    app.set_crop_height(b - t);
}

fn crop_is(app: &App, want: [f32; 4]) {
    let got = [
        app.get_geo_crop_x(),
        app.get_geo_crop_y(),
        app.get_geo_crop_w(),
        app.get_geo_crop_h(),
    ];
    assert!(
        got.iter().zip(want).all(|(g, w)| (g - w).abs() < 5e-3),
        "{got:?} vs {want:?}"
    );
}

/// The crop at the whole frame, in crop mode, on the Crop tab so
/// the section's Draw button is there to press.
fn full_frame_setup(app: &App) -> slint::LogicalPosition {
    let (_state, base) = draw_setup(app);
    crop_at(app, [0.0, 0.0, 1.0, 1.0]);
    app.set_panel_tab("Crop".into());
    base
}

fn click_draw(app: &App) {
    let (at, size) = crate::testing::by_id(app, "CropSection::draw-button");
    crate::testing::click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

#[test]
fn a_drag_inside_a_whole_frame_crop_still_moves_it_and_draws_nothing() {
    let app = window(1);
    let base = full_frame_setup(&app);
    drag(
        &app,
        &[at(&app, base, (0.3, 0.3)), at(&app, base, (0.6, 0.5))],
    );
    // A move with nowhere to go: the crop stays the whole frame,
    // where a draw would have left the drag's own rectangle.
    crop_is(&app, [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn draw_then_a_drag_inside_the_crop_draws_a_fresh_one_once() {
    let app = window(1);
    let base = full_frame_setup(&app);
    click_draw(&app);
    assert!(app.get_crop_draw_armed(), "the button put Draw in hand");
    drag(
        &app,
        &[at(&app, base, (0.3, 0.3)), at(&app, base, (0.6, 0.5))],
    );
    crop_is(&app, [0.3, 0.3, 0.3, 0.2]);
    assert!(!app.get_crop_draw_armed(), "the release put it down");
    // One shot: the next drag inside moves the crop just drawn.
    crop_at(&app, [0.3, 0.3, 0.3, 0.2]);
    let press = at(&app, base, (0.45, 0.4));
    drag(&app, &[press, (press.0 + 40.0, press.1)]);
    let scale = app.window().scale_factor();
    crop_is(&app, [0.3 + 40.0 * scale / SW, 0.3, 0.3, 0.2]);
}

#[test]
fn draw_then_a_click_puts_it_down_and_leaves_the_crop() {
    let app = window(1);
    let base = full_frame_setup(&app);
    let zoomed = Rc::new(RefCell::new(false));
    let counted = zoomed.clone();
    app.on_toggle_zoom(move |_, _| *counted.borrow_mut() = true);
    click_draw(&app);
    let p = at(&app, base, (0.5, 0.5));
    crate::testing::click(&app, p.0, p.1);
    assert!(!app.get_crop_draw_armed());
    assert!(
        !*zoomed.borrow(),
        "the click that put Draw down did not zoom"
    );
    crop_is(&app, [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn escape_puts_draw_down() {
    let app = window(1);
    let base = full_frame_setup(&app);
    click_draw(&app);
    assert!(app.get_crop_draw_armed());
    // The keys are the window's again once the pointer is on the
    // picture: the button clicked last holds them until then, and
    // the disabled handles let the picture's area see the hover.
    let p = at(&app, base, (0.5, 0.5));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(p.0, p.1),
        });
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(!app.get_crop_draw_armed());
    assert!(app.get_crop_mode(), "Escape spent on Draw, not crop mode");
    drag(
        &app,
        &[at(&app, base, (0.3, 0.3)), at(&app, base, (0.6, 0.5))],
    );
    crop_is(&app, [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn leaving_crop_mode_puts_draw_down() {
    let app = window(1);
    let _base = full_frame_setup(&app);
    // By the section's own button.
    click_draw(&app);
    let (at, size) = crate::testing::by_id(&app, "CropSection::crop-done-button");
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert!(!app.get_crop_mode());
    assert!(!app.get_crop_draw_armed());
    // From outside the section (the tab, culling): put down by the
    // next event the window handles.
    click_draw(&app);
    assert!(app.get_crop_mode(), "Draw brings crop mode with it");
    assert!(app.get_crop_draw_armed());
    app.set_crop_mode(false);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    assert!(!app.get_crop_draw_armed());
}

#[test]
fn alt_and_a_drag_inside_the_crop_draws_without_the_button() {
    let app = window(1);
    let base = full_frame_setup(&app);
    let alt: slint::SharedString = slint::platform::Key::Alt.into();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: alt.clone() });
    drag(
        &app,
        &[at(&app, base, (0.3, 0.3)), at(&app, base, (0.6, 0.5))],
    );
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: alt });
    crop_is(&app, [0.3, 0.3, 0.3, 0.2]);
    assert!(!app.get_crop_draw_armed());
    // Alt let go: a drag inside moves again.
    crop_at(&app, [0.3, 0.3, 0.3, 0.2]);
    let press = at(&app, base, (0.45, 0.4));
    drag(&app, &[press, (press.0 + 40.0, press.1)]);
    let scale = app.window().scale_factor();
    crop_is(&app, [0.3 + 40.0 * scale / SW, 0.3, 0.3, 0.2]);
}

#[test]
fn a_crop_drawn_with_draw_holds_the_aspect() {
    let app = window(1);
    let base = full_frame_setup(&app);
    app.set_aspect_name("3:2".into());
    click_draw(&app);
    drag(
        &app,
        &[at(&app, base, (0.2, 0.2)), at(&app, base, (0.5, 0.7))],
    );
    let (w, h) = (app.get_geo_crop_w() * SW, app.get_geo_crop_h() * SH);
    assert!(
        w < 0.99 * SW,
        "a fresh crop, not the whole frame: {w} by {h}"
    );
    assert!((w / h - 1.5).abs() < 0.02, "{w} by {h} is not 3:2");
}

/// The frame is measured as it is selected, culled or turned, so
/// an edit normally reaches the panel already brought up to
/// date. Where nothing can say which way up the frame is — no
/// develop yet, no thumbnail, a file the metadata read will not
/// answer for — it arrives still waiting, with a `portrait` flag
/// that means what version 3 meant by it. Nothing must refit the
/// crop to that reading: it stays exactly as it was written
/// until something can measure the frame.
#[test]
fn an_edit_still_waiting_on_its_frame_is_never_refitted() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    // The whole plane of an upright frame, under an aspect the
    // unmigrated flag reads as landscape.
    let stored = r#"{"version":3,"geometry":{"portrait":true,
            "aspect":{"kind":"original"},
            "crop":{"x":0.0,"y":0.0,"w":1.0,"h":1.0}}}"#;
    let waiting = greycard_edit::Edit::from_json(stored).expect("an older sidecar reads");
    assert!(waiting.needs_frame());
    state.borrow_mut().develop.source_size = (4000, 6000);

    // One move of the panel, as the Crop tab makes it: the edit
    // on show, the geometry on the controls, then whatever was
    // touched, then the callback the controls invoke.
    let moved = |edit: &greycard_edit::Edit, angle: f32, aspect: &str| {
        state.borrow_mut().develop.edit = edit.clone();
        show_geometry(&edit.geometry, &app);
        app.set_geo_angle(angle);
        app.set_aspect_name(aspect.into());
        app.invoke_geometry_changed();
        (app.get_geo_crop_w(), app.get_geo_crop_h())
    };

    // A square asked for is the change that bites: on a settled
    // edit it takes the crop down to the plane's width.
    assert_eq!(
        moved(&waiting, 0.0, "1:1"),
        (1.0, 1.0),
        "the aspect list re-cropped it"
    );
    // And the angle, which is the slider the bug was reported
    // through, leaves it alone too.
    assert_eq!(
        moved(&waiting, 3.0, "Original"),
        (1.0, 1.0),
        "the angle re-cropped it"
    );

    // The same edit once the frame has been measured: the flag
    // is brought up to date and the square is taken, which is
    // what says the callback and the refit were reached at all.
    let mut settled = waiting;
    settled.migrate_with_frame(true);
    assert!(!settled.needs_frame() && !settled.geometry.portrait);
    let (w, h) = moved(&settled, 0.0, "1:1");
    assert!(
        (w - 1.0).abs() < 1e-3 && (h - 4000.0 / 6000.0).abs() < 1e-3,
        "a square of an upright plane is {w} by {h} of it"
    );
}

/// A refit before the frame's size is known leaves the crop as it
/// is: the window is between a switch and the develop's landing.
#[test]
fn a_refit_on_an_unknown_frame_size_changes_nothing() {
    let app = window(1);
    let geometry = greycard_edit::geometry::Geometry {
        angle: 3.0,
        ..Default::default()
    };
    show_geometry(&geometry, &app);
    refit_crop(&app, 0.0, 0.0, true, None);
    assert!(!app.get_geo_has_crop(), "a crop was fitted into nothing");
    assert_eq!(app.get_crop_kept_area(), 0.0);
}

/// What the old build wrote for "pick Original, then Turn left"
/// on a landscape frame: turns 1, the flag ticked, the whole
/// plane cropped. It still renders on load, because the stored
/// crop fits; what would have re-cropped it is the next refit —
/// the aspect list, the Portrait toggle, the angle, either
/// perspective slider — which used to find the shape wrong and
/// quietly take 4000x2667 out of a 4000x6000 plane. Migrated,
/// the refit leaves it alone.
#[test]
fn a_turned_original_from_an_older_sidecar_is_not_re_cropped() {
    let app = window(1);
    let (sw, sh) = (6000.0f32, 4000.0f32);
    let mut edit = greycard_edit::Edit::from_json(
        r#"{"version":3,"geometry":{"turns":1,"portrait":true,
               "aspect":{"kind":"original"},
               "crop":{"x":0.0,"y":0.0,"w":1.0,"h":1.0}}}"#,
    )
    .expect("an older sidecar reads");
    assert!(edit.needs_frame(), "it waits for the frame");
    // The frame is landscape; its plane, turned once, is upright.
    edit.migrate_with_frame(false);
    assert!(!edit.geometry.portrait);

    show_geometry(&edit.geometry, &app);
    refit_crop(&app, sw, sh, true, None);
    let (w, h) = (app.get_geo_crop_w(), app.get_geo_crop_h());
    assert!(
        (w - 1.0).abs() < 1e-4 && (h - 1.0).abs() < 1e-4,
        "the whole plane became {w} by {h} of it"
    );
    // And it is still the plane's own shape, on end.
    let (pw, ph) = edit.geometry.plane_size(sw, sh);
    let ratio = edit
        .geometry
        .aspect
        .ratio(pw, ph, app.get_portrait())
        .unwrap();
    assert!((ratio - pw / ph).abs() < 1e-6 && ratio < 1.0, "{ratio}");
}

/// A frame shot on end, 5464 by 8192 on the screen: picking
/// "Original" from the aspect list has to crop it portrait. It
/// went straight to landscape, because the ratio was read as a
/// landscape one and turned by a flag that starts false.
#[test]
fn original_on_an_upright_frame_crops_it_upright() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (5464, 8192);
    app.set_aspect_name("Original".into());
    assert!(!app.get_portrait());
    app.invoke_geometry_changed();
    assert!(app.get_geo_has_crop());
    let (sw, sh) = (5464.0, 8192.0);
    let (w, h) = (app.get_geo_crop_w() * sw, app.get_geo_crop_h() * sh);
    assert!(h > w, "{w} by {h} is not upright");
    // "Original" is the whole frame, so it is the whole frame.
    assert!((w - sw).abs() < 1.0 && (h - sh).abs() < 1.0, "{w} by {h}");
    // And the Portrait toggle still turns it, as it does a
    // named ratio.
    app.set_portrait(true);
    app.invoke_geometry_changed();
    let (w, h) = (app.get_geo_crop_w() * sw, app.get_geo_crop_h() * sh);
    assert!(w > h, "{w} by {h} is not on its side");
}

/// The crop as the panel holds it, in plane pixels of a source
/// `sw` by `sh` with no turn: left, top, width, height.
fn crop_px(app: &App, sw: f32, sh: f32) -> [f32; 4] {
    [
        app.get_geo_crop_x() * sw,
        app.get_geo_crop_y() * sh,
        app.get_geo_crop_w() * sw,
        app.get_geo_crop_h() * sh,
    ]
}

/// An aspect picked from the list, as the Crop tab picks it.
fn pick(app: &App, name: &str) {
    app.set_aspect_name(name.into());
    app.invoke_geometry_changed();
}

/// The orientation button, clicked where it is drawn: the crop stood
/// up, or laid down. Greyed, the click does nothing.
fn click_portrait(app: &App) {
    crate::testing::click_id(app, "CropSection::portrait-toggle");
}

/// The pointer resting on the orientation button: the window's tip
/// then.
fn orientation_tip(app: &App) -> String {
    use slint::platform::WindowEvent;
    crate::testing::settle(app);
    let (at, size) = crate::testing::by_id(app, "CropSection::portrait-toggle");
    let middle = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: middle });
    slint::platform::update_timers_and_animations();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(800));
    slint::platform::update_timers_and_animations();
    let tip = app.get_tip_text().to_string();
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    slint::platform::update_timers_and_animations();
    tip
}

/// The orientation button takes the keys: clicked, it holds the focus,
/// and Space or Return flips it as a click does.
#[test]
fn the_orientation_button_is_flipped_from_the_keys() {
    let app = window(1);
    let (_state, _worker) = retouch_state(&app);
    app.set_panel_tab("Crop".into());
    pick(&app, "3:2");
    assert!(!app.get_portrait());
    click_portrait(&app);
    assert!(app.get_portrait(), "the click stood it up");
    crate::testing::press(&app, " ");
    assert!(!app.get_portrait(), "Space laid it down");
    crate::testing::press(&app, slint::platform::Key::Return);
    assert!(app.get_portrait(), "Return stood it up");
}

/// A frame shot on end, 4000 by 6000 as it is developed: a named
/// ratio picked on it is tall, with the switch on to say so. It
/// went straight to landscape, the switch read false until it
/// was flipped by hand.
#[test]
fn a_ratio_picked_on_a_tall_frame_is_tall_with_the_switch_on() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    let (sw, sh) = (4000.0, 6000.0);
    state.borrow_mut().develop.source_size = (4000, 6000);
    app.set_panel_tab("Crop".into());
    assert!(!app.get_portrait());

    pick(&app, "3:2");
    assert!(app.get_portrait(), "the switch took the frame's way up");
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!((h / w - 1.5).abs() < 1e-3, "{w} by {h} is not a tall 3:2");
    // A 3:2 frame on end is its own tall 3:2.
    assert!((w - sw).abs() < 1.0 && (h - sh).abs() < 1.0, "{w} by {h}");

    // Another ratio over it keeps the switch, either way it is.
    pick(&app, "4:3");
    assert!(app.get_portrait());
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!((h / w - 4.0 / 3.0).abs() < 1e-3, "{w} by {h}");
    click_portrait(&app);
    assert!(!app.get_portrait(), "the click reached the switch");
    pick(&app, "16:9");
    assert!(!app.get_portrait(), "a ratio over a ratio kept the switch");
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!((w / h - 16.0 / 9.0).abs() < 1e-3, "{w} by {h}");

    // "Original" is the frame's own shape whatever the switch
    // said, and reads tall; a ratio after it takes the frame's
    // way up again.
    click_portrait(&app);
    assert!(app.get_portrait());
    pick(&app, "Original");
    assert!(app.get_portrait_shown() && !app.get_portrait());
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!(
        (h / w - 1.5).abs() < 1e-3,
        "{w} by {h} is not the frame's shape"
    );
    pick(&app, "5:4");
    assert!(app.get_portrait());

    // Reset puts the switch off and the aspect free.
    app.invoke_geometry_reset();
    assert!(!app.get_portrait() && app.get_aspect_name() == "Free");
    pick(&app, "5:4");
    assert!(app.get_portrait(), "after a reset a ratio is a fresh pick");

    // A landscape frame takes the switch off.
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (6000, 4000);
    app.set_portrait(true);
    pick(&app, "3:2");
    assert!(!app.get_portrait());
}

/// Every toggle of the switch took the crop down to the last
/// one's shorter side, so the crop shrank toggle by toggle.
/// Toggled twice it is the crop it was; a tall crop of a wide
/// frame, which cannot be as large as the wide one, still turns
/// back to the wide one in full.
#[test]
fn toggling_the_switch_twice_gives_back_the_crop() {
    for (source, start) in [
        ((4000u32, 6000u32), None),
        ((6000, 4000), None),
        // A small crop drawn off the middle, that fits both ways.
        (
            (6000, 4000),
            Some(Crop {
                x: 0.1,
                y: 0.2,
                w: 0.3,
                h: 0.3,
            }),
        ),
    ] {
        let app = window(1);
        let (state, _worker) = retouch_state(&app);
        state.borrow_mut().develop.source_size = source;
        let (sw, sh) = (source.0 as f32, source.1 as f32);
        app.set_panel_tab("Crop".into());
        if let Some(c) = start {
            super::set_crop(&app, Some(c));
        }
        pick(&app, "3:2");
        let first = crop_px(&app, sw, sh);
        let area = first[2] * first[3];
        for round in 0..3 {
            click_portrait(&app);
            let turned = crop_px(&app, sw, sh);
            assert!(
                (turned[2] / turned[3] - first[3] / first[2]).abs() < 1e-3,
                "{source:?} round {round}: {turned:?} is not {first:?} turned"
            );
            assert!(
                turned[2] * turned[3] <= area * 1.0001,
                "{source:?} round {round}: grew"
            );
            click_portrait(&app);
            let back = [
                app.get_geo_crop_x(),
                app.get_geo_crop_y(),
                app.get_geo_crop_w(),
                app.get_geo_crop_h(),
            ];
            let want = [first[0] / sw, first[1] / sh, first[2] / sw, first[3] / sh];
            assert!(
                back.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4),
                "{source:?} round {round}: {back:?} is not {want:?}"
            );
        }
    }

    // Where the turned shape fits, it keeps the area exactly:
    // a 3:2 crop at the middle of a 3:2 frame on end, half its
    // width, turned wide.
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (4000, 6000);
    app.set_panel_tab("Crop".into());
    pick(&app, "3:2");
    super::set_crop(
        &app,
        Some(Crop {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        }),
    );
    click_portrait(&app);
    let [_, _, w, h] = crop_px(&app, 4000.0, 6000.0);
    assert!(
        (w - 3000.0).abs() < 1.0 && (h - 2000.0).abs() < 1.0,
        "{w} by {h}"
    );

    // And a turn of the picture still never grows it: the crop
    // left by the turn is no wider and no taller than before.
    let before = crop_px(&app, 4000.0, 6000.0);
    app.set_geo_angle(8.0);
    app.invoke_geometry_changed();
    let after = crop_px(&app, 4000.0, 6000.0);
    assert!(
        after[2] <= before[2] + 1e-2 && after[3] <= before[3] + 1e-2,
        "{after:?} grew past {before:?}"
    );
    app.set_geo_angle(0.0);
    app.invoke_geometry_changed();
    let level = crop_px(&app, 4000.0, 6000.0);
    assert!(
        level[2] <= after[2] + 1e-2 && level[3] <= after[3] + 1e-2,
        "leveling again grew it: {level:?} past {after:?}"
    );
}

/// A develop that lands tall, at the size the engine's own
/// orientation step gives a 6000 by 4000 sensor tagged
/// orientation 8, with 3:2 picked: the outline on the viewport
/// stands tall, the way the picture under it does.
#[test]
fn a_tall_develop_shows_a_tall_crop_outline_on_screen() {
    use greycard_core::develop::orient;
    use greycard_core::image::WorkingImage;
    use greycard_core::raw::Orientation;
    let app = window(4);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(4));
    app.invoke_select(1);
    // The engine's own orientation step, on a sensor of the
    // frame's shape, says what size the develop lands at.
    let tag = Orientation::from_exif(8).expect("8 is a tag");
    let upright = orient(WorkingImage::new(6, 4), tag);
    let size = (upright.width as u32 * 1000, upright.height as u32 * 1000);
    assert_eq!(size, (4000, 6000));
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::Developed {
            generation,
            turn: 0,
            kind: crate::finish::Source::SCENE,
            image: crate::worker::Developed::Halves(std::sync::Arc::new(crate::worker::Halves {
                width: size.0,
                height: size.1,
                pixels: Vec::new(),
            })),
            guide: std::sync::Arc::new(crate::finish::Guide::NONE),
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
    // What the render does with a develop that has landed.
    {
        let mut st = state.borrow_mut();
        st.develop.pending.take().expect("the develop landed");
        st.develop.source_size = st.develop.shown_size;
        crate::panel::viewport::settle_source_size(&mut st);
        assert_eq!(st.develop.source_size, (4000, 6000));
    }
    app.set_crop_mode(true);
    app.set_panel_tab("Crop".into());
    pick(&app, "3:2");
    assert!(app.get_portrait());
    crate::panel::viewport::show_crop_on_view(&state.borrow(), &app, &super::read_geometry(&app));
    let (w, h) = (app.get_crop_width(), app.get_crop_height());
    assert!(
        w > 0.0 && (h / w - 1.5).abs() < 1e-2,
        "{w} by {h} on screen"
    );
    // Flipped, it lies on its side on the screen too.
    click_portrait(&app);
    crate::panel::viewport::show_crop_on_view(&state.borrow(), &app, &super::read_geometry(&app));
    let (w, h) = (app.get_crop_width(), app.get_crop_height());
    assert!(
        h > 0.0 && (w / h - 1.5).abs() < 1e-2,
        "{w} by {h} on screen"
    );
    // The Navigator previews the crop: the same 3:2 box, in fractions
    // of the 4000 by 6000 picture, inside it.
    let (x, y, nw, nh) = (
        app.get_nav_crop_x(),
        app.get_nav_crop_y(),
        app.get_nav_crop_w(),
        app.get_nav_crop_h(),
    );
    assert!(
        ((nw * 4000.0) / (nh * 6000.0) - 1.5).abs() < 1e-2,
        "{x} {y} {nw} {nh}"
    );
    assert!(x >= -1e-4 && y >= -1e-4 && x + nw <= 1.0001 && y + nh <= 1.0001);
}

/// The Portrait switch says whether the crop is tall, under
/// "Original" too, where the stored flag means "the other way
/// from the frame": on a tall frame the two read opposite, and
/// the panel maps one to the other. Nothing stored changes
/// meaning, so an edit saved under "Original" with the flag on
/// opens as it was, wide, with the switch reading off.
#[test]
fn the_switch_reads_tall_under_original_as_under_a_ratio() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    let (sw, sh) = (4000.0, 6000.0);
    state.borrow_mut().develop.source_size = (4000, 6000);
    app.set_panel_tab("Crop".into());

    pick(&app, "Original");
    assert!(app.get_portrait_shown(), "a tall frame's own shape is tall");
    assert!(!app.get_portrait(), "and the stored flag is off for it");
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!((w - sw).abs() < 1.0 && (h - sh).abs() < 1.0, "{w} by {h}");

    click_portrait(&app);
    assert!(!app.get_portrait_shown(), "the click turned the switch off");
    assert!(app.get_portrait(), "by turning the stored flag on");
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!((w / h - 1.5).abs() < 1e-3, "{w} by {h} is not wide");

    // A named ratio on the same frame: tall is the flag on.
    pick(&app, "3:2");
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!(h > w && app.get_portrait_shown() && app.get_portrait());

    // A sidecar saved under "Original", flag on: wide on a tall
    // frame, as it rendered when it was saved.
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (4000, 6000);
    app.set_panel_tab("Crop".into());
    let stored = Crop {
        x: 0.0,
        y: (1.0 - 4000.0 / 1.5 / 6000.0) / 2.0,
        w: 1.0,
        h: 4000.0 / 1.5 / 6000.0,
    };
    let geometry = crate::Geometry {
        aspect: crate::Aspect::Original,
        portrait: true,
        crop: Some(stored),
        ..Default::default()
    };
    show_geometry(&geometry, &app);
    crate::panel::viewport::show_source_shape(&state.borrow(), &app);
    assert!(!app.get_portrait_shown() && app.get_portrait());
    assert_eq!(
        super::read_geometry(&app),
        geometry,
        "opening it changed it"
    );
    // A move that is not a pick leaves both alone.
    app.invoke_geometry_changed();
    assert_eq!(super::read_geometry(&app), geometry);
    assert!(!app.get_portrait_shown());
}

/// The custom box asks on every key. "16:" reads as no ratio at
/// all, and taken for a pick of Free it made the "16:9" a key
/// later a fresh pick, which set the switch to the frame's way up
/// over the one the user had set by hand.
#[test]
fn a_custom_ratio_typed_key_by_key_keeps_a_switch_set_by_hand() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (4000, 6000);
    app.set_panel_tab("Crop".into());
    pick(&app, "3:2");
    assert!(app.get_portrait());
    click_portrait(&app);
    assert!(!app.get_portrait(), "set wide by hand");
    app.set_aspect_custom("".into());
    pick(&app, "Custom");
    for typed in ["1", "16", "16:", "16:9"] {
        app.set_aspect_custom(typed.into());
        app.invoke_geometry_changed();
        assert!(!app.get_portrait(), "{typed:?} set the switch aside");
    }
    let [_, _, w, h] = crop_px(&app, 4000.0, 6000.0);
    assert!((w / h - 16.0 / 9.0).abs() < 1e-3, "{w} by {h}");
}
/// The user's case: a frame upright from the camera's tag alone,
/// the aspect Free and no crop. Nothing reads the switch under
/// Free, so it is off and greyed, and a click changes neither the
/// flag nor the crop. A click used to flip a flag nothing read and
/// pin the whole frame as a crop, so the switch read on over the
/// same picture and the next click read off.
#[test]
fn the_switch_is_off_and_still_under_free() {
    let app = window(4);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(4));
    app.invoke_select(1);
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::Developed {
            generation,
            turn: 0,
            kind: crate::finish::Source::SCENE,
            image: crate::worker::Developed::Halves(std::sync::Arc::new(crate::worker::Halves {
                width: 4000,
                height: 6000,
                pixels: Vec::new(),
            })),
            guide: std::sync::Arc::new(crate::finish::Guide::NONE),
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
    {
        let mut st = state.borrow_mut();
        st.develop.pending.take().expect("the develop landed");
        st.develop.source_size = st.develop.shown_size;
        crate::panel::viewport::settle_source_size(&mut st);
        crate::panel::viewport::show_source_shape(&st, &app);
    }
    app.set_crop_mode(true);
    app.set_panel_tab("Crop".into());
    assert_eq!(app.get_aspect_name(), "Free");
    assert!(!app.get_geo_has_crop());
    let before = super::read_geometry(&app);
    for _ in 0..2 {
        click_portrait(&app);
        assert_eq!(
            super::read_geometry(&app),
            before,
            "a click under Free moved it"
        );
        assert!(!app.get_portrait_shown());
        let g = super::read_geometry(&app);
        let c = g.effective_crop(4000.0, 6000.0, None);
        assert!(
            c.h * 6000.0 > c.w * 4000.0,
            "the whole tall frame went wide"
        );
    }
    assert!(!app.get_portrait_live(), "the switch is live under Free");
    // Live again under a ratio, and a click there is a click.
    pick(&app, "3:2");
    assert!(app.get_portrait_live() && app.get_portrait_shown());
    click_portrait(&app);
    assert!(!app.get_portrait_shown());
    let [_, _, w, h] = crop_px(&app, 4000.0, 6000.0);
    assert!((w / h - 1.5).abs() < 1e-3, "{w} by {h} is not wide");
    // A Crop-tab quarter turn lays the tall develop on its side
    // once: the develop does not carry the edit's turns, so the
    // plane is wide and "Original" on it reads off.
    app.invoke_geometry_turned(1);
    pick(&app, "Original");
    assert!(!app.get_plane_tall() && !app.get_portrait_shown());
    let g = super::read_geometry(&app);
    let c = g.effective_crop(4000.0, 6000.0, None);
    let (pw, ph) = g.plane_size(4000.0, 6000.0);
    assert!(
        c.w * pw > c.h * ph,
        "a turned tall frame's own shape is wide"
    );
}

/// A frame of the window's folder opened, as a click on its cell
/// opens it, with its develop landed: `sw` by `sh`, and the
/// crop mode as it was.
fn open_frame(app: &App, state: &Rc<crate::Shared>, i: i32, (sw, sh): (u32, u32)) {
    app.invoke_select(i);
    let mut st = state.borrow_mut();
    st.develop.source_size = (sw, sh);
    super::start_landed(&mut st, app);
}

/// The Crop button, as the Crop tab's own: crop mode on.
fn press_crop(app: &App) {
    app.set_crop_mode(true);
    app.invoke_crop_toggled();
}

/// The Done button: crop mode off.
fn press_done(app: &App) {
    app.set_crop_mode(false);
    app.invoke_crop_toggled();
}

/// The Settings sheet's Aspect row, chosen.
fn choose_start(app: &App, name: &str) {
    app.set_crop_start(name.into());
    app.invoke_crop_start_changed();
}

/// The crop's starting aspect, each of the Settings sheet's three:
/// a frame with no crop of its own opens its crop under it when
/// the Crop button is pressed, and a frame whose sidecar holds a
/// crop keeps that crop and its aspect whichever is chosen.
#[test]
fn the_crop_opens_under_the_starting_aspect() {
    let app = window(8);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(8));
    app.set_panel_tab("Crop".into());
    let kept = Crop {
        x: 0.1,
        y: 0.2,
        w: 0.5,
        h: 0.3,
    };
    {
        let mut st = state.borrow_mut();
        {
            let mut e = st.sidecars[7].current().clone();
            e.geometry.crop = Some(kept);
            st.sidecars[7].record(e);
        }
        {
            let mut e = st.sidecars[7].current().clone();
            e.geometry.aspect = crate::Aspect::Ratio { w: 16.0, h: 9.0 };
            st.sidecars[7].record(e);
        }
    }
    let wide = (6000, 4000);
    let tall = (4000, 6000);

    // Original, the default: the frame's own shape, the switch
    // off for it on a tall frame as on a wide one, and no crop
    // laid down until one is drawn.
    assert_eq!(app.get_crop_start(), "Original");
    open_frame(&app, &state, 0, wide);
    assert_eq!(
        app.get_aspect_name(),
        "Free",
        "nothing before the crop opens"
    );
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "Original");
    assert!(!app.get_portrait() && !app.get_geo_has_crop());
    // A corner dragged keeps the frame's shape.
    let g = super::read_geometry(&app);
    let (pw, ph) = g.plane_size(6000.0, 4000.0);
    assert_eq!(g.aspect.ratio(pw, ph, g.portrait), Some(1.5));
    press_done(&app);
    open_frame(&app, &state, 1, tall);
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "Original");
    assert!(!app.get_portrait());
    press_done(&app);

    // A frame cropped already keeps its own.
    open_frame(&app, &state, 7, wide);
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "16:9");
    assert_eq!(super::read_geometry(&app).crop, Some(kept));
    press_done(&app);

    // Free: as before the setting, any shape.
    choose_start(&app, "Free");
    open_frame(&app, &state, 2, wide);
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "Free");
    assert!(!app.get_geo_has_crop());

    // Last used: nothing picked yet is Free; a pick from the list
    // on one frame is where the next uncropped one opens, the
    // switch the way that frame stands.
    choose_start(&app, "Last used");
    open_frame(&app, &state, 3, wide);
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "Free");
    pick(&app, "3:2");
    press_done(&app);
    open_frame(&app, &state, 4, tall);
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "3:2");
    assert!(app.get_portrait(), "a tall frame's 3:2 is tall");
    // A custom ratio typed is a pick too.
    app.set_aspect_custom("7:3".into());
    pick(&app, "Custom");
    press_done(&app);
    open_frame(&app, &state, 5, wide);
    press_crop(&app);
    assert_eq!(
        (app.get_aspect_name(), app.get_aspect_custom()),
        ("Custom".into(), "7:3".into())
    );
    press_done(&app);
    // And the cropped frame still keeps its own.
    open_frame(&app, &state, 7, wide);
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "16:9");
    assert_eq!(super::read_geometry(&app).crop, Some(kept));
}

/// A frame opened with crop mode still on, moving through a shoot
/// cropping each: it takes the starting aspect once its develop
/// has said which way up it stands; and once only, so a Free
/// picked on it stands.
#[test]
fn a_frame_opened_while_cropping_opens_under_the_starting_aspect() {
    let app = window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.set_panel_tab("Crop".into());
    choose_start(&app, "Last used");
    open_frame(&app, &state, 0, (6000, 4000));
    press_crop(&app);
    pick(&app, "1:1");
    open_frame(&app, &state, 1, (4000, 6000));
    assert!(app.get_crop_mode());
    assert_eq!(app.get_aspect_name(), "1:1");
    pick(&app, "Free");
    super::start_landed(&mut state.borrow_mut(), &app);
    assert_eq!(
        app.get_aspect_name(),
        "Free",
        "laid once, not on every develop"
    );
}

/// The choice and the last aspect picked are kept in the settings
/// file as they change, and a run started afresh on that file
/// opens the crop where the last one left off.
#[test]
fn the_starting_aspect_and_the_last_pick_outlive_the_session() {
    let dir = crate::testing::scratch_dir("crop-start");
    let file = dir.join("settings.json");
    {
        let app = window(2);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
        state.borrow_mut().window.settings_file = Some(file.clone());
        app.set_panel_tab("Crop".into());
        choose_start(&app, "Last used");
        open_frame(&app, &state, 0, (6000, 4000));
        press_crop(&app);
        pick(&app, "4:3");
    }
    let kept = crate::settings::Settings::load_from(&file);
    assert_eq!(
        (kept.crop_start.as_str(), kept.crop_last.as_str()),
        ("Last used", "4:3")
    );

    // The next run, as its launch reads the file.
    let app = window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    super::take_settings(&mut state.borrow_mut(), &kept);
    app.set_panel_tab("Crop".into());
    open_frame(&app, &state, 1, (6000, 4000));
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "4:3");
    assert!(!app.get_portrait());
    // The sheet shows the choice kept.
    app.invoke_settings_asked();
    assert_eq!(app.get_crop_start(), "Last used");
    crate::testing::remove_dir_retry(&dir);
}

/// Last used with the Portrait switch turned against the frame: a
/// 4:5 stood up on a wide frame opens tall on the next wide frame
/// and on a tall one, kept across a run; turned back the frame's own
/// way, it follows each frame again.
#[test]
fn last_used_keeps_the_portrait_switch_turned_against_the_frame() {
    let dir = crate::testing::scratch_dir("crop-last-portrait");
    let file = dir.join("settings.json");
    let (wide, tall) = ((6000, 4000), (4000, 6000));
    {
        let app = window(4);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(4));
        state.borrow_mut().window.settings_file = Some(file.clone());
        app.set_panel_tab("Crop".into());
        choose_start(&app, "Last used");
        open_frame(&app, &state, 0, wide);
        press_crop(&app);
        pick(&app, "5:4");
        assert!(!app.get_portrait(), "a wide frame's 5:4 is wide");
        click_portrait(&app);
        assert!(app.get_portrait(), "stood up by hand");
        press_done(&app);
        open_frame(&app, &state, 1, wide);
        press_crop(&app);
        assert_eq!(app.get_aspect_name(), "5:4");
        assert!(app.get_portrait(), "the next wide frame opens tall");
        press_done(&app);
        open_frame(&app, &state, 2, tall);
        press_crop(&app);
        assert!(app.get_portrait(), "and a tall frame too");
        press_done(&app);
    }
    let kept = crate::settings::Settings::load_from(&file);
    assert_eq!(kept.crop_last_portrait, Some(true));

    // The next run, as its launch reads the file.
    let app = window(4);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(4));
    state.borrow_mut().window.settings_file = Some(file.clone());
    super::take_settings(&mut state.borrow_mut(), &kept);
    app.set_panel_tab("Crop".into());
    open_frame(&app, &state, 0, wide);
    press_crop(&app);
    assert!(app.get_portrait(), "kept across the run");
    // Laid back down, the frame's own way: each frame's way again.
    click_portrait(&app);
    assert!(!app.get_portrait());
    press_done(&app);
    assert_eq!(state.borrow().develop.crop_last_portrait, None);
    open_frame(&app, &state, 1, tall);
    press_crop(&app);
    assert!(app.get_portrait(), "a tall frame's 5:4 is tall");
    press_done(&app);
    open_frame(&app, &state, 2, wide);
    press_crop(&app);
    assert!(!app.get_portrait(), "a wide frame's 5:4 is wide");
    drop(app);
    assert_eq!(
        crate::settings::Settings::load_from(&file).crop_last_portrait,
        None
    );
    crate::testing::remove_dir_retry(&dir);
}

/// The sidecars' rest, past the save's wait.
fn rest() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
}

/// The bottom right handle dragged up and in, as a hand on it.
fn drag_corner(app: &App) {
    app.invoke_crop_pressed(4);
    app.invoke_crop_dragged(4, -40.0, -20.0);
    app.invoke_crop_released();
}

/// The 3:2 frame an OM System body records of its 4:3 sensor, and
/// the band it is of a 5184 by 3888 develop.
fn camera_three_two() -> greycard_core::raw::CameraFrame {
    use greycard_core::raw::{CameraFrame, Orientation, Rect};
    CameraFrame {
        area: Rect {
            x: 8,
            y: 8,
            width: 5184,
            height: 3888,
        },
        frame: Rect {
            x: 8,
            y: 224,
            width: 5184,
            height: 3456,
        },
        orientation: Orientation::Normal,
    }
}

/// Frame `i` opened as its develop lands, the camera having framed
/// `camera` of it: the develop drawn is the frame's own.
fn open_framed(
    app: &App,
    state: &Rc<crate::Shared>,
    i: i32,
    size: (u32, u32),
    camera: greycard_core::raw::CameraFrame,
) {
    app.invoke_select(i);
    let mut st = state.borrow_mut();
    st.develop.source_size = size;
    st.develop.shown_size = size;
    st.develop.shown_turn = Some((i as usize, 0));
    st.develop.drawn_camera = Some((camera, camera.orientation));
    super::start_landed(&mut st, app);
}

fn ratio_of(c: &Crop, (w, h): (f32, f32)) -> f32 {
    (c.w * w) / (c.h * h)
}

/// A frame the camera framed at 3:2 of its 4:3 sensor, with no crop
/// of its own: the crop in force is the camera's frame; Crop opens
/// on it under Original, which holds its 3:2; Done untouched stores
/// nothing; a drag stores a 3:2 crop as any drag does; Reset is no
/// crop again, the camera's frame; and 4:3 picked reaches the whole
/// sensor, stored.
#[test]
fn a_frame_the_camera_framed_crops_from_the_cameras_frame() {
    let dir = crate::testing::scratch_dir("crop-camera-frame");
    let raw = dir.join("P0000001.ORF");
    std::fs::write(&raw, b"not a raw").unwrap();
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, vec![raw.clone()]);
    state.borrow_mut().window.write_sidecars = true;
    app.set_panel_tab("Crop".into());
    let size = (5184.0f32, 3888.0f32);
    open_framed(&app, &state, 0, (5184, 3888), camera_three_two());
    state.borrow_mut().develop.zoom = 1.0;
    let in_force = |state: &Rc<crate::Shared>| {
        let st = state.borrow();
        let camera = crate::panel::viewport::camera_crop(&st);
        super::read_geometry(&app).effective_crop(size.0, size.1, camera)
    };
    let band = in_force(&state);
    assert!((ratio_of(&band, size) - 1.5).abs() < 1e-3, "{band:?}");
    assert!(
        (band.y - 216.0 / 3888.0).abs() < 1e-5 && band.w == 1.0,
        "{band:?}"
    );
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "Original", "on the panel");
    assert_eq!(
        in_force(&state),
        band,
        "the box opens on the camera's frame"
    );
    rest();
    press_done(&app);
    rest();
    {
        let st = state.borrow();
        assert_eq!(
            st.develop.edit,
            greycard_edit::Edit::default(),
            "nothing stored"
        );
        assert!(st.sidecars[0].history.is_empty(), "no step");
        assert!(
            !crate::panel::cull::crop_stored(&st, 0),
            "stands in cut to the camera's frame"
        );
    }
    press_crop(&app);
    drag_corner(&app);
    rest();
    {
        let st = state.borrow();
        let geometry = &st.sidecars[0].current().geometry;
        let c = geometry.crop.expect("the drag made a crop");
        assert!(
            (ratio_of(&c, size) - 1.5).abs() < 1e-3,
            "Original holds the camera's 3:2: {c:?}"
        );
        assert!(
            c.y >= band.y - 1e-4 && c.y + c.h <= band.y + band.h + 1e-4,
            "{c:?}"
        );
    }
    // Reset: no crop, the camera's frame again.
    app.invoke_geometry_reset();
    rest();
    assert!(!app.get_geo_has_crop());
    assert_eq!(in_force(&state), band);
    // The whole sensor, by 4:3 picked: a crop stored, all of it.
    pick(&app, "4:3");
    rest();
    let st = state.borrow();
    let c = st.sidecars[0]
        .current()
        .geometry
        .crop
        .expect("4:3 stores a crop");
    assert!(c.x.abs() < 1e-4 && c.y.abs() < 1e-4, "{c:?}");
    assert!(
        (c.w - 1.0).abs() < 1e-4 && (c.h - 1.0).abs() < 1e-4,
        "{c:?}"
    );
    // A crop of its own: the camera's picture stands in whole.
    assert!(crate::panel::cull::crop_stored(&st, 0));
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// Original over no crop is the whole frame, so opening the crop
/// under it stores nothing: no edit, no step, no sidecar, until a
/// drag takes the aspect into the edit.
#[test]
fn opening_the_crop_under_original_stores_nothing() {
    let dir = crate::testing::scratch_dir("crop-original-nothing");
    let raw = dir.join("IMG_0001.CR3");
    std::fs::write(&raw, b"not a raw").unwrap();
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, vec![raw.clone()]);
    state.borrow_mut().window.write_sidecars = true;
    app.set_panel_tab("Crop".into());
    open_frame(&app, &state, 0, (6000, 4000));
    state.borrow_mut().develop.zoom = 1.0;
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "Original", "on the panel");
    rest();
    press_done(&app);
    rest();
    {
        let st = state.borrow();
        let stored = super::super::edit::read_edit(&app, &st.develop.edit, None);
        assert_eq!(stored, greycard_edit::Edit::default(), "the edit untouched");
        assert_eq!(st.develop.edit, greycard_edit::Edit::default());
        assert!(st.sidecars[0].history.is_empty(), "no step");
    }
    assert!(
        !greycard_edit::Sidecar::path_for(&raw).exists(),
        "no sidecar written"
    );
    // The first drag is the user's: the aspect goes in with it.
    press_crop(&app);
    drag_corner(&app);
    rest();
    let st = state.borrow();
    // As saved: the drag's step on the frame's line.
    let geometry = &st.sidecars[0].current().geometry;
    assert_eq!(geometry.aspect, crate::Aspect::Original);
    let c = geometry.crop.expect("the drag made a crop");
    assert!(
        ((c.w * 6000.0) / (c.h * 4000.0) - 1.5).abs() < 1e-3,
        "held to the frame's shape: {c:?}"
    );
    assert_eq!(st.sidecars[0].history.len(), 1);
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// Moving on to another frame with the crop open under Last used
/// at 1:1: the next frame shows 1:1 on the panel and is not
/// cropped until a drag there takes it.
#[test]
fn a_frame_arrived_at_while_cropping_is_not_cropped_until_touched() {
    let app = window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.set_panel_tab("Crop".into());
    choose_start(&app, "Last used");
    open_frame(&app, &state, 0, (6000, 4000));
    state.borrow_mut().develop.zoom = 1.0;
    press_crop(&app);
    pick(&app, "1:1");
    rest();
    open_frame(&app, &state, 1, (6000, 4000));
    state.borrow_mut().develop.zoom = 1.0;
    assert!(app.get_crop_mode());
    assert_eq!(app.get_aspect_name(), "1:1", "held on the panel");
    rest();
    {
        let st = state.borrow();
        let stored = super::super::edit::read_edit(&app, &st.develop.edit, None);
        assert_eq!(stored.geometry, crate::Geometry::default(), "not cropped");
        assert!(st.sidecars[1].history.is_empty());
    }
    // The box drawn is the held aspect's, as the list says: the
    // viewport draws the panel's geometry while it is held.
    assert!(app.get_aspect_held());
    let shown = super::read_geometry(&app).effective_crop(6000.0, 4000.0, None);
    assert!(
        ((shown.w * 6000.0) / (shown.h * 4000.0) - 1.0).abs() < 1e-3,
        "the box on show is a square: {shown:?}"
    );
    drag_corner(&app);
    rest();
    let st = state.borrow();
    let geometry = &st.sidecars[1].current().geometry;
    assert_eq!(geometry.aspect, crate::Aspect::Ratio { w: 1.0, h: 1.0 });
    let c = geometry.crop.expect("the drag made a crop");
    assert!(
        ((c.w * 6000.0) / (c.h * 4000.0) - 1.0).abs() < 1e-3,
        "a square: {c:?}"
    );
    assert_eq!(st.sidecars[1].history.len(), 1);
}

/// Straighten levels the frame through the level's own path: the
/// turn the found line asks, one step of history; a second press
/// on the leveled frame changes nothing, and undo takes it back.
#[test]
fn straighten_levels_the_dominant_line_once() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let (w, h) = (600usize, 400usize);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (w as u32, h as u32);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.shown_turn = Some((0, crate::panel::edit::current_turn(&st)));
    }
    // A horizon 3 degrees counter-clockwise, y down: dark below.
    let (s, c) = 3.0f32.to_radians().sin_cos();
    let picture: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 - 300.0, (i / w) as f32 - 200.0);
            let v = 0.05 + 0.35 / (1.0 + (-(x * s + y * c) / 0.7).exp());
            [v; 3]
        })
        .collect();
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    wait();
    let steps = state.borrow().sidecars[0].history.len();
    let press = || {
        super::STRAIGHTEN_PICTURE.with(|p| *p.borrow_mut() = Some((picture.clone(), w)));
        app.invoke_straightened();
        wait();
    };
    press();
    let first = app.get_geo_angle();
    assert!((first + 3.0).abs() < 0.1, "{first}");
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
    press();
    assert!((app.get_geo_angle() - first).abs() < 0.1);
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
    app.invoke_undo();
    assert_eq!(app.get_geo_angle(), 0.0);
    // A picture with no line in it: nothing moves.
    super::STRAIGHTEN_PICTURE.with(|p| *p.borrow_mut() = Some((vec![[0.2; 3]; w * h], w)));
    app.invoke_straightened();
    wait();
    assert_eq!(app.get_geo_angle(), 0.0);
}

/// A search that panics on its thread lets Auto level go: a press
/// while a search holds it does nothing, and the next press after the
/// panic levels the frame.
#[test]
fn a_search_that_panics_leaves_auto_level_working() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let (w, h) = (600usize, 400usize);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (w as u32, h as u32);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.shown_turn = Some((0, crate::panel::edit::current_turn(&st)));
    }
    let (s, c) = 3.0f32.to_radians().sin_cos();
    let picture: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 - 300.0, (i / w) as f32 - 200.0);
            let v = 0.05 + 0.35 / (1.0 + (-(x * s + y * c) / 0.7).exp());
            [v; 3]
        })
        .collect();
    let press = || {
        super::STRAIGHTEN_PICTURE.with(|p| *p.borrow_mut() = Some((picture.clone(), w)));
        app.invoke_straightened();
    };
    super::STRAIGHTEN_PICTURE.with(|p| *p.borrow_mut() = Some((picture.clone(), w)));
    let read = super::straighten_read(&state.borrow()).expect("a picture to read");
    let busy = super::Straightening::take().expect("no search under way");
    // Held: a press waits.
    press();
    assert_eq!(app.get_geo_angle(), 0.0);
    super::STRAIGHTEN_PICTURE.with(|p| p.borrow_mut().take());
    let searched = std::thread::spawn(move || {
        let _land = super::straighten_job(busy, read, |_| panic!("the search failed"));
    })
    .join();
    assert!(searched.is_err(), "the search panicked");
    press();
    let angle = app.get_geo_angle();
    assert!((angle + 3.0).abs() < 0.1, "the next press levels: {angle}");
}

/// Under a keystone a line's angle on the screen depends on where
/// it is: Straighten levels the line where it lies, a quarter of
/// the way down here, not a line through the middle.
#[test]
fn straighten_levels_the_line_where_it_lies() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let (w, h) = (600usize, 400usize);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (w as u32, h as u32);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.shown_turn = Some((0, crate::panel::edit::current_turn(&st)));
    }
    app.set_geo_horizontal(10.0);
    // A horizon 2 degrees counter-clockwise a quarter of the way down.
    let (s, c) = 2.0f32.to_radians().sin_cos();
    let picture: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 - 300.0, (i / w) as f32 - 100.0);
            let v = 0.05 + 0.35 / (1.0 + (-(x * s + y * c) / 0.7).exp());
            [v; 3]
        })
        .collect();
    let press = || {
        super::STRAIGHTEN_PICTURE.with(|p| *p.borrow_mut() = Some((picture.clone(), w)));
        app.invoke_straightened();
    };
    press();
    let geometry = super::read_geometry(&app);
    let at = |x: f32| geometry.to_plane((300.0 + x * c, 100.0 - x * s), w as f32, h as f32);
    let (a, b) = (at(-150.0), at(150.0));
    let shown = (a.1 - b.1).atan2(b.0 - a.0).to_degrees();
    assert!(
        shown.abs() < 0.1,
        "{shown} on screen, at {}",
        app.get_geo_angle()
    );
    let first = app.get_geo_angle();
    press();
    assert!((app.get_geo_angle() - first).abs() < 0.1);
}

/// Auto perspective reads the picture's upright and level lines and
/// sets what made them lean: a facade's uprights and courses drawn
/// through a turn of 2 and a vertical tilt of 12 stand true again. A
/// second press changes nothing, and a picture with no lines sets
/// nothing and says so.
#[test]
fn auto_perspective_stands_a_facade_up() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let (w, h) = (600usize, 400usize);
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (w as u32, h as u32);
        st.develop.shown_size = (w as u32, h as u32);
        st.develop.shown_turn = Some((0, crate::panel::edit::current_turn(&st)));
    }
    let leaning = greycard_edit::geometry::Geometry {
        angle: 2.0,
        vertical: 12.0,
        ..Default::default()
    };
    let (fw, fh) = (w as f32, h as f32);
    // Lines straight on the plane, taken to the source.
    let mut lines = Vec::new();
    for x in [90.0, 210.0, 390.0, 510.0] {
        lines.push([(x, 20.0), (x, 380.0)]);
    }
    for y in [60.0, 200.0, 340.0] {
        lines.push([(20.0, y), (580.0, y)]);
    }
    let lines: Vec<[(f32, f32); 2]> = lines
        .iter()
        .map(|l| l.map(|p| leaning.to_source(p, fw, fh)))
        .collect();
    // Dark bars three pixels wide on a light ground.
    let picture: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let mut v = 0.6f32;
            for [(x0, y0), (x1, y1)] in &lines {
                let (dx, dy) = (x1 - x0, y1 - y0);
                let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                let d = (x - x0 - t * dx).hypot(y - y0 - t * dy);
                v -= 0.5 / (1.0 + ((d - 1.5) / 0.4).exp());
            }
            [v.max(0.02); 3]
        })
        .collect();
    let wait = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ))
    };
    wait();
    let steps = state.borrow().sidecars[0].history.len();
    let press = |picture: Vec<[f32; 3]>| {
        super::STRAIGHTEN_PICTURE.with(|p| *p.borrow_mut() = Some((picture, w)));
        app.invoke_perspective_auto();
        wait();
    };
    press(picture.clone());
    let got = [
        app.get_geo_angle(),
        app.get_geo_vertical(),
        app.get_geo_horizontal(),
        app.get_geo_shear(),
    ];
    for (got, want) in got.iter().zip([2.0, 12.0, 0.0, 0.0]) {
        assert!((got - want).abs() < 0.3, "{got:?}, not {want}");
    }
    // The uprights stand on one plane x, end to end.
    let geometry = super::read_geometry(&app);
    for [a, b] in &lines[..4] {
        let (a, b) = (geometry.to_plane(*a, fw, fh), geometry.to_plane(*b, fw, fh));
        assert!((a.0 - b.0).abs() < 1.5, "{a:?} {b:?}");
    }
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
    press(picture);
    assert_eq!(state.borrow().sidecars[0].history.len(), steps + 1);
    app.invoke_undo();
    assert_eq!(app.get_geo_vertical(), 0.0);
    press(vec![[0.2; 3]; w * h]);
    assert_eq!(app.get_geo_vertical(), 0.0);
    assert!(
        app.get_status().starts_with("perspective not set"),
        "{}",
        app.get_status()
    );
}

/// A crop the view's whole width has its side handles at the view's
/// edges, and one its whole height its bottom handle over the strip's
/// bar. Nothing lies over them, so a press there is the handle's.
#[test]
fn a_crops_edge_handles_take_their_presses() {
    let app = window(1);
    let (_state, _worker) = retouch_state(&app);
    let view = ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen");
    let (base, size) = (view.absolute_position(), view.size());
    app.set_crop_mode(true);
    app.set_crop_left(0.0);
    app.set_crop_top(size.height / 2.0 - 100.0);
    app.set_crop_width(size.width);
    app.set_crop_height(200.0);
    let pressed = Rc::new(RefCell::new(Vec::new()));
    {
        let pressed = pressed.clone();
        app.on_crop_pressed(move |i| pressed.borrow_mut().push(i));
    }
    let mid = base.y + size.height / 2.0;
    for (x, id) in [(base.x + size.width - 5.0, 3), (base.x + 5.0, 7)] {
        pressed.borrow_mut().clear();
        crate::testing::click(&app, x, mid);
        assert_eq!(*pressed.borrow(), [id], "the side handle at {x}");
    }
    assert!(!app.get_left_hidden());
    // A crop the view's whole height: its bottom handle is unobstructed
    // because the filmstrip collapse control sits in StripBar (and the
    // expand handle sits below the viewport).
    app.set_crop_left(size.width / 2.0 - 100.0);
    app.set_crop_top(0.0);
    app.set_crop_width(200.0);
    app.set_crop_height(size.height);
    pressed.borrow_mut().clear();
    crate::testing::click(&app, base.x + size.width / 2.0, base.y + size.height - 5.0);
    assert_eq!(*pressed.borrow(), [5], "the bottom handle");
    assert!(!app.get_strip_hidden());
    crate::testing::click_id(&app, "StripBar::strip-collapse");
    assert!(app.get_strip_hidden(), "the strip bar hides the strip");
    crate::testing::click_id(&app, "App::bottom-strip");
    assert!(!app.get_strip_hidden(), "the bottom handle restores it");
}

/// One frame of a 4:3 source, sidecars written, in the Crop tab
/// under the starting aspect `start` with `last` the last pick.
fn four_three(
    name: &str,
    start: &str,
    last: &str,
) -> (
    App,
    Rc<crate::Shared>,
    std::path::PathBuf,
    crate::testing::Scratch,
) {
    let dir = crate::testing::scratch_dir(name);
    let raw = dir.join("P1010001.ORF");
    std::fs::write(&raw, b"not a raw").unwrap();
    let other = dir.join("P1010002.ORF");
    std::fs::write(&other, b"not a raw").unwrap();
    let app = window(2);
    let (state, _worker) = crate::testing::state_for(&app, vec![raw.clone(), other]);
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.develop.crop_last = last.to_string();
    }
    app.set_panel_tab("Crop".into());
    choose_start(&app, start);
    (app, state, raw, dir)
}

/// A 4:3 frame opened with the Crop button under Last used at 3:2,
/// then Done with nothing dragged: the edit stores the 3:2 crop the
/// box showed, so the screen, the export, the kept pictures, and
/// the export sheet's size are all 3:2. It stored the aspect alone,
/// which the screen framed and the export did not.
#[test]
fn a_ratio_opened_with_the_crop_button_stores_the_crop_it_shows() {
    let (app, state, raw, dir) = four_three("crop-taken-stored", "Last used", "3:2");
    open_frame(&app, &state, 0, (4000, 3000));
    press_crop(&app);
    assert_eq!(app.get_aspect_name(), "3:2");
    assert!(!app.get_aspect_held());
    press_done(&app);
    rest();
    {
        let st = state.borrow();
        let stored = &st.sidecars[0].current().geometry;
        assert_eq!(stored.aspect, crate::Aspect::Ratio { w: 3.0, h: 2.0 });
        let c = stored.crop.expect("the crop the box showed");
        assert!(
            ((c.w * 4000.0) / (c.h * 3000.0) - 1.5).abs() < 1e-3,
            "3:2: {c:?}"
        );
        assert_eq!(st.sidecars[0].history.len(), 1, "one step");
        // The screen draws the panel's edit's frame, as the render
        // step does, and the export sheet's size is the same frame.
        let shown = super::super::edit::read_edit(&app, &st.develop.edit, None)
            .geometry
            .frame(4000.0, 3000.0, None)
            .size;
        assert_eq!(shown, (4000.0, 2667.0));
        let export = greycard_engine::stages::framed_size((4000, 3000), stored, None);
        assert_eq!(export, (4000, 2667));
        let (tw, th) = greycard_engine::edited_pictures::fitted_size((4000, 3000), stored, None);
        assert!(
            (tw as f32 / th as f32 - 1.5).abs() < 0.01,
            "the kept picture: {tw}x{th}"
        );
    }
    let saved = greycard_edit::Sidecar::load_as_file(&raw)
        .unwrap()
        .expect("a sidecar written");
    assert_eq!(
        saved.current().geometry,
        state.borrow().sidecars[0].current().geometry
    );
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// The Crop button pressed under Last used at 3:2 before the
/// frame's develop has said its size, and Done pressed or not: the
/// crop is fitted when the develop lands, as it would have been,
/// and stored. A crop the user drew in the meantime stands.
#[test]
fn a_ratio_taken_before_the_develop_lands_is_fitted_when_it_does() {
    for done_first in [false, true] {
        let (app, state, _raw, dir) = four_three("crop-taken-early", "Last used", "3:2");
        app.invoke_select(0);
        assert_eq!(state.borrow().develop.source_size, (0, 0));
        press_crop(&app);
        assert_eq!(app.get_aspect_name(), "3:2");
        assert!(!app.get_geo_has_crop(), "no size to fit to yet");
        if done_first {
            press_done(&app);
        }
        {
            let mut st = state.borrow_mut();
            st.develop.source_size = (4000, 3000);
            super::start_landed(&mut st, &app);
        }
        assert!(app.get_geo_has_crop(), "done first {done_first}");
        rest();
        let st = state.borrow();
        let stored = &st.sidecars[0].current().geometry;
        let c = stored.crop.expect("the fitted crop stored");
        assert!(
            ((c.w * 4000.0) / (c.h * 3000.0) - 1.5).abs() < 1e-3,
            "3:2: {c:?}"
        );
        assert_eq!(st.sidecars[0].history.len(), 1, "one step");
        assert!(st.develop.crop_fit_due.is_none());
        drop(st);
        drop(app);
        crate::testing::remove_scratch(state, &dir);
    }
    // A crop drawn before the develop lands is the user's.
    let (app, state, _raw, dir) = four_three("crop-taken-early-drawn", "Last used", "3:2");
    app.invoke_select(0);
    press_crop(&app);
    let drawn = Crop {
        x: 0.1,
        y: 0.1,
        w: 0.3,
        h: 0.2,
    };
    super::set_crop(&app, Some(drawn));
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (4000, 3000);
        super::start_landed(&mut st, &app);
    }
    assert_eq!(super::read_geometry(&app).crop, Some(drawn));
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// A late fit that lands after the save's wait is a second step, and
/// both are named as the Crop button's one step is: "Crop", by what
/// moved, with no words of their own.
#[test]
fn a_late_fit_after_the_save_is_named_as_the_crop_buttons_step() {
    let named = |line: &greycard_edit::Sidecar| -> Vec<(Option<String>, String)> {
        let mut states: Vec<_> = line
            .history
            .iter()
            .map(|s| (s.label().map(String::from), s.edit().clone()))
            .collect();
        states.push((
            line.current_label().map(String::from),
            line.current().clone(),
        ));
        states
            .windows(2)
            .map(|w| {
                let label = w[1].0.clone();
                let said = greycard_edit::history::describe_step(
                    &w[0].1,
                    &w[1].1,
                    label.as_deref(),
                    &line.snapshots,
                );
                (label, said)
            })
            .collect()
    };
    // The Crop button with the size known: one step.
    let (app, state, _raw, dir) = four_three("crop-named-now", "Last used", "3:2");
    open_frame(&app, &state, 0, (4000, 3000));
    press_crop(&app);
    rest();
    let now = named(&state.borrow().sidecars[0]);
    assert_eq!(now, [(None, "Crop".to_string())]);
    drop(app);
    crate::testing::remove_scratch(state, &dir);

    // Before the develop, and it lands after the save: two steps,
    // each as that one.
    let (app, state, _raw, dir) = four_three("crop-named-late", "Last used", "3:2");
    app.invoke_select(0);
    press_crop(&app);
    rest();
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (4000, 3000);
        super::start_landed(&mut st, &app);
    }
    rest();
    let late = named(&state.borrow().sidecars[0]);
    assert_eq!(late, [now[0].clone(), now[0].clone()]);
    assert!(state.borrow().sidecars[0].current().geometry.crop.is_some());
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// The Crop button pressed on frame A before its develop lands, then
/// Cull entered, moved on to frame B, and left: B's develop landing
/// fits nothing onto B, which keeps no crop, no step and no sidecar.
/// B holds an aspect over no crop of its own (as 0.11.0 wrote one),
/// the edit a fit would take for A's.
#[test]
fn a_late_fit_due_on_one_frame_is_not_made_on_another() {
    let (app, state, raw, dir) = four_three("crop-late-other", "Last used", "3:2");
    let other = raw.with_file_name("P1010002.ORF");
    {
        let mut e = state.borrow_mut().sidecars[1].current().clone();
        e.geometry.aspect = crate::Aspect::Ratio { w: 3.0, h: 2.0 };
        state.borrow_mut().sidecars[1].record(e);
    }
    let steps = state.borrow().sidecars[1].history.len();
    app.invoke_select(0);
    press_crop(&app);
    assert!(state.borrow().develop.crop_fit_due.is_some());
    crate::testing::cull_toggled(&app);
    app.invoke_select(1);
    app.invoke_cull_leave();
    assert_eq!(state.borrow().current, Some(1));
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (4000, 3000);
        super::start_landed(&mut st, &app);
    }
    rest();
    let st = state.borrow();
    assert!(st.develop.crop_fit_due.is_none(), "let go");
    assert!(!app.get_geo_has_crop());
    assert_eq!(st.sidecars[1].current().geometry.crop, None);
    assert_eq!(st.sidecars[1].history.len(), steps, "no step on B");
    assert!(!greycard_edit::Sidecar::path_for(&other).exists());
    drop(st);
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// Crop and Done under Original or Free, and on a frame arrived at
/// with the crop open under any start, store nothing: no step, no
/// sidecar, the whole frame on screen and in the export.
#[test]
fn crop_and_done_with_nothing_taken_stores_nothing() {
    for (start, arrived) in [
        ("Original", false),
        ("Original", true),
        ("Free", false),
        ("Free", true),
        ("Last used", true),
    ] {
        let (app, state, raw, dir) = four_three("crop-nothing-taken", start, "3:2");
        if arrived {
            open_frame(&app, &state, 1, (4000, 3000));
            press_crop(&app);
            open_frame(&app, &state, 0, (4000, 3000));
        } else {
            open_frame(&app, &state, 0, (4000, 3000));
            press_crop(&app);
        }
        press_done(&app);
        rest();
        {
            let st = state.borrow();
            let stored = super::super::edit::read_edit(&app, &st.develop.edit, None);
            assert_eq!(stored, greycard_edit::Edit::default(), "{start} {arrived}");
            assert!(st.sidecars[0].history.is_empty(), "{start} {arrived}");
            assert_eq!(
                stored.geometry.frame(4000.0, 3000.0, None).size,
                (4000.0, 3000.0),
                "{start} {arrived}"
            );
        }
        assert!(
            !greycard_edit::Sidecar::path_for(&raw).exists(),
            "{start} {arrived}: no sidecar"
        );
        drop(app);
        crate::testing::remove_scratch(state, &dir);
    }
}

/// A window on the Crop tab with a frame open, and what keeps it
/// wired.
fn crop_tab() -> (App, Rc<crate::Shared>, Rc<crate::worker::Worker>) {
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Crop".into());
    crate::testing::settle(&app);
    (app, state, worker)
}

/// How many alignment grids lie over the picture, once the layout
/// has caught up.
fn grids(app: &App) -> usize {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    ElementHandle::find_by_element_id(app, "Viewport::align-grid").count()
}

/// Mocked time `ms` on, the timers run every tenth of a second of
/// it, as a running window runs them.
fn wait(ms: u64) {
    for _ in 0..ms / 100 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        slint::platform::update_timers_and_animations();
    }
}

type Value = fn(&App) -> f32;

/// The panel slider with the element id `id` turned one notch of
/// the wheel up. A click on its track's middle first, where its
/// handle rests near zero, gives it the wheel and moves nothing.
fn wheel(app: &App, id: &str, value: Value) {
    use slint::platform::WindowEvent;
    let (at, size) = crate::testing::by_id(app, id);
    let from = at.x + app.global::<crate::LabelColumn>().get_width();
    let to = at.x + size.width - 60.0;
    let position = slint::LogicalPosition::new((from + to) / 2.0, at.y + size.height / 2.0);
    let before = value(app);
    crate::testing::click(app, position.x, position.y);
    assert_eq!(value(app), before, "{id}: the click moved it");
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position,
        delta_x: 0.0,
        delta_y: 120.0,
    });
    assert!(value(app) > before, "{id}: the wheel set it");
}

/// Each of the Crop tab's turn sliders, Angle, Vertical, Horizontal,
/// Stretch, and Shear, lays the grid over the picture while the wheel
/// sets it, and the grid goes once the slider rests.
#[test]
fn a_turn_slider_set_lays_the_grid_until_it_rests() {
    let (app, _state, _worker) = crop_tab();
    let sliders = [
        ("RotateSection::angle", App::get_geo_angle as Value),
        ("PerspectiveSection::vertical", App::get_geo_vertical),
        ("PerspectiveSection::horizontal", App::get_geo_horizontal),
        ("PerspectiveSection::stretch", App::get_geo_stretch),
        ("PerspectiveSection::shear", App::get_geo_shear),
    ];
    for (id, value) in sliders {
        assert_eq!(grids(&app), 0, "{id}: no grid before the slider moves");
        wheel(&app, id, value);
        assert_eq!(grids(&app), 1, "{id}: the grid while it moves");
        // A whole interval with no step lets it go.
        wait(2500);
        assert_eq!(grids(&app), 0, "{id}: the grid goes when it rests");
        crate::testing::press(&app, slint::platform::Key::Escape);
    }
}

/// The Strength slider shows the frame's strength; the wheel sets the
/// geometry's and lays the grid until the slider rests, and Reset all
/// puts it back at full.
#[test]
fn the_strength_slider_sets_the_geometry_and_lays_the_grid() {
    use greycard_edit::geometry::FULL_STRENGTH;
    let (app, _state, _worker) = crop_tab();
    let mut g = super::read_geometry(&app);
    assert_eq!(g.strength, FULL_STRENGTH, "a new edit's");
    g.vertical = 15.0;
    g.strength = 50.0;
    super::show_geometry(&g, &app);
    assert_eq!(app.get_geo_strength(), 50.0);
    let id = "PerspectiveSection::strength";
    wheel(&app, id, App::get_geo_strength);
    assert_eq!(grids(&app), 1, "the grid while it moves");
    let read = super::read_geometry(&app);
    assert!(
        read.strength > 50.0 && read.strength <= FULL_STRENGTH && read.vertical == 15.0,
        "{read:?}"
    );
    wait(2500);
    assert_eq!(grids(&app), 0, "the grid goes when it rests");
    app.invoke_geometry_reset();
    assert_eq!(super::read_geometry(&app).strength, FULL_STRENGTH);
}

/// The Desqueeze row: a squeeze picked goes on the geometry, one typed
/// in the Custom box too, a crop held to a ratio is that ratio on the
/// picture desqueezed, and Reset all takes it off. With
/// `GREYCARD_DESQUEEZE_CAPTURE_DIR` set, pictures of it go there.
#[test]
fn the_desqueeze_row_sets_the_geometry() {
    use greycard_edit::geometry::{Aspect, Crop, MAX_DESQUEEZE, SQUEEZES};
    crate::testing::drawing_backend();
    let (app, state, _worker) = crop_tab();
    state.borrow_mut().develop.source_size = (6000, 4000);
    let capture = |name: &str| {
        crate::testing::settle(&app);
        if let Some(dir) = std::env::var_os("GREYCARD_DESQUEEZE_CAPTURE_DIR") {
            let s = app.window().take_snapshot().expect("a drawing backend");
            image::RgbaImage::from_raw(s.width(), s.height(), s.as_bytes().to_vec())
                .expect("a whole frame")
                .save(std::path::PathBuf::from(dir).join(format!("{name}.png")))
                .expect("saving the capture");
        }
    };
    let by = |app: &App| super::read_geometry(app).desqueeze;
    assert_eq!((by(&app), app.get_desqueeze_name().as_str()), (1.0, "Off"));
    // Every squeeze the list offers, by the name the list has for it.
    for f in SQUEEZES {
        app.set_desqueeze_name(f.to_string().into());
        app.invoke_desqueeze_picked();
        assert_eq!(by(&app), f);
        let g = super::read_geometry(&app);
        assert!(g.crop.is_none(), "no crop made of it");
        super::show_geometry(&g, &app);
        assert_eq!(app.get_desqueeze_name(), f.to_string().as_str());
    }
    capture("picked");
    // Custom starts from the number in force and moves nothing.
    app.set_desqueeze_name("Custom".into());
    app.invoke_desqueeze_picked();
    assert_eq!((by(&app), app.get_desqueeze_custom().as_str()), (2.0, "2"));
    crate::testing::settle(&app);
    let (p, size) = crate::testing::by_id(&app, "PerspectiveSection::custom-desqueeze-field");
    crate::testing::click(&app, p.x + size.width / 2.0, p.y + size.height / 2.0);
    for _ in 0..4 {
        crate::testing::press(&app, slint::platform::Key::Backspace);
    }
    crate::testing::type_text(&app, "1.6");
    assert_eq!(by(&app), 2.0, "not until it is accepted");
    crate::testing::press(&app, slint::platform::Key::Return);
    assert_eq!(by(&app), 1.6);
    capture("custom");
    let g = super::read_geometry(&app);
    super::show_geometry(&g, &app);
    assert_eq!(app.get_desqueeze_name(), "Custom");
    // What is no squeeze leaves the one in force.
    for text in ["", "wide", "0.5", "9", "NaN", "inf"] {
        app.set_desqueeze_custom(text.into());
        app.invoke_desqueeze_typed();
        assert_eq!(
            (by(&app), app.get_desqueeze_custom().as_str()),
            (1.6, "1.6"),
            "{text}"
        );
    }
    assert_eq!(super::typed_desqueeze(" 1,33× "), Some(1.33));
    assert_eq!(super::typed_desqueeze("3"), Some(MAX_DESQUEEZE));
    // A square held to on the squeezed frame is a square on the wide one,
    // as large a share of the picture; and back, the crop it was.
    let mut square = greycard_edit::Geometry {
        crop: Some(Crop::of([0.25, 0.125, 0.5, 0.75])),
        aspect: Aspect::Ratio { w: 1.0, h: 1.0 },
        ..Default::default()
    };
    super::show_geometry(&square, &app);
    app.set_desqueeze_name("2".into());
    app.invoke_desqueeze_picked();
    let c = super::read_geometry(&app).crop.unwrap();
    assert!((c.w * 12000.0 - c.h * 4000.0).abs() < 2.0, "{c:?}");
    app.set_desqueeze_name("Off".into());
    app.invoke_desqueeze_picked();
    let c = super::read_geometry(&app).crop.unwrap();
    assert!(
        (c.w - 0.5).abs() < 1e-3 && (c.h - 0.75).abs() < 1e-3,
        "{c:?}"
    );
    // A free crop stands where it was on the picture.
    square.aspect = Aspect::Free;
    super::show_geometry(&square, &app);
    app.set_desqueeze_name("1.5".into());
    app.invoke_desqueeze_picked();
    assert_eq!(super::read_geometry(&app).crop, square.crop);
    app.invoke_geometry_reset();
    assert_eq!((by(&app), app.get_desqueeze_name().as_str()), (1.0, "Off"));
}

/// A squeeze picked is one step of the history, taken back and brought
/// again with its row.
#[test]
fn a_desqueeze_picked_is_one_step_to_undo() {
    let (app, state, _worker) = crop_tab();
    state.borrow_mut().develop.source_size = (6000, 4000);
    let states = |state: &Rc<crate::Shared>| state.borrow().line(0).unwrap().states();
    let before = states(&state);
    app.set_desqueeze_name("1.33".into());
    app.invoke_desqueeze_picked();
    wait(2000);
    crate::panel::edit::record_panel(&mut state.borrow_mut(), &app);
    assert_eq!(states(&state), before + 1);
    app.invoke_undo();
    assert_eq!(super::read_geometry(&app).desqueeze, 1.0);
    assert_eq!(app.get_desqueeze_name(), "Off");
    app.invoke_redo();
    assert_eq!(super::read_geometry(&app).desqueeze, 1.33);
    assert_eq!(app.get_desqueeze_name(), "1.33");
}

/// One perspective slider resting while another still moves leaves
/// the grid on; it goes when both rest.
#[test]
fn the_grid_stays_while_either_perspective_slider_moves() {
    let (app, _state, _worker) = crop_tab();
    let pairs = [
        (
            (
                "PerspectiveSection::vertical",
                App::get_geo_vertical as Value,
            ),
            (
                "PerspectiveSection::horizontal",
                App::get_geo_horizontal as Value,
            ),
        ),
        (
            ("PerspectiveSection::shear", App::get_geo_shear),
            ("PerspectiveSection::stretch", App::get_geo_stretch),
        ),
    ];
    for ((first, first_value), (second, second_value)) in pairs {
        wheel(&app, first, first_value);
        wait(1500);
        wheel(&app, second, second_value);
        assert_eq!(grids(&app), 1);
        // The first has rested by now, the second not yet.
        wait(1000);
        assert_eq!(grids(&app), 1, "the grid while {second} moves");
        wait(2500);
        assert_eq!(grids(&app), 0, "the grid goes when both rest");
        crate::testing::press(&app, slint::platform::Key::Escape);
    }
}

/// A slider dropped while it moves, its timer with it, leaves no
/// grid behind: the Crop tab left, the panel put away, its own
/// section dragged to another place, or the sections' order set
/// anew (a reset), each before the slider rests.
#[test]
fn a_turn_slider_dropped_mid_move_leaves_no_grid() {
    // Each takes the name of the section that holds the slider.
    type Step = fn(&App, &str);
    let drag: Step = |app, section| {
        let order: Vec<String> = slint::Model::iter(&app.get_crop_order())
            .map(|n| n.to_string())
            .collect();
        let from = order.iter().position(|n| n == section).unwrap();
        // To the top, or from the top to the end.
        let slot = if from == 0 { order.len() } else { 0 };
        assert!(super::super::order::moved(
            app,
            "crop",
            from,
            slot,
            from + 1
        ));
    };
    let reset: Step = |app, _| {
        let mut order: Vec<slint::SharedString> =
            slint::Model::iter(&app.get_crop_order()).collect();
        order.reverse();
        app.set_crop_order(slint::ModelRc::new(slint::VecModel::from(order)));
    };
    // The last field: the viewport's own binding drops the grid
    // with no change handler run yet, as it does for the tab and
    // the panel.
    let leaves: [(&str, Step, Step, bool); 4] = [
        (
            "another tab",
            |app, _| app.set_panel_tab("Develop".into()),
            |app, _| app.set_panel_tab("Crop".into()),
            true,
        ),
        (
            "the panel put away",
            |app, _| app.set_right_hidden(true),
            |app, _| app.set_right_hidden(false),
            true,
        ),
        ("its section dragged", drag, |_, _| {}, false),
        ("the order set anew", reset, |_, _| {}, false),
    ];
    let (app, _state, _worker) = crop_tab();
    for (how, leave, back, bound) in leaves {
        for (id, value, section) in [
            (
                "RotateSection::angle",
                App::get_geo_angle as Value,
                "rotate",
            ),
            (
                "PerspectiveSection::vertical",
                App::get_geo_vertical,
                "perspective",
            ),
        ] {
            wheel(&app, id, value);
            assert_eq!(grids(&app), 1, "{how}, {id}: the grid while it moves");
            leave(&app, section);
            // Before any event runs the window's change handlers.
            if bound {
                assert_eq!(
                    ElementHandle::find_by_element_id(&app, "Viewport::align-grid").count(),
                    0,
                    "{how}, {id}: the grid before the handlers"
                );
            }
            crate::testing::settle(&app);
            assert_eq!(grids(&app), 0, "{how}, {id}: the grid at once");
            wait(2500);
            assert_eq!(grids(&app), 0, "{how}, {id}: the grid after");
            back(&app, section);
            crate::testing::settle(&app);
            assert_eq!(grids(&app), 0, "{how}, {id}: the grid back on Crop");
            assert!(
                !app.get_angle_moving() && !app.get_perspective_moving(),
                "{how}, {id}: a flag left on"
            );
            crate::testing::press(&app, slint::platform::Key::Escape);
        }
    }
}

/// The handles taken away mid-drag, by the camera's JPEG standing in
/// or by the Original key, end the drag as a release would: the held
/// handle is gone and hears no release, so the drop is said once, with
/// the handles, and nothing is left waiting on it.
#[test]
fn a_crop_drag_the_camera_jpeg_ends_is_dropped_once() {
    handles_leave_mid_drag("placeholder");
}

/// [`a_crop_drag_the_camera_jpeg_ends_is_dropped_once`] under the
/// Original key.
#[test]
fn a_crop_drag_the_original_ends_is_dropped_once() {
    handles_leave_mid_drag("original");
}

fn handles_leave_mid_drag(trigger: &str) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let app = window(1);
    let (_state, _worker) = retouch_state(&app);
    let view = ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen");
    let (base, size) = (view.absolute_position(), view.size());
    app.set_crop_mode(true);
    app.set_crop_left(size.width / 2.0 - 100.0);
    app.set_crop_top(0.0);
    app.set_crop_width(200.0);
    let start = size.height - 100.0;
    app.set_crop_height(start);
    let pressed = Rc::new(RefCell::new(0));
    let released = Rc::new(RefCell::new(0));
    {
        let pressed = pressed.clone();
        app.on_crop_pressed(move |_| *pressed.borrow_mut() += 1);
    }
    {
        let released = released.clone();
        app.on_crop_released(move || *released.borrow_mut() += 1);
    }
    app.on_crop_dragged(|_, _, _| {});
    let gone = |on: bool| match trigger {
        "placeholder" => app.set_placeholder(on),
        _ => app.set_original_on(on),
    };
    let at = slint::LogicalPosition::new(base.x + size.width / 2.0, base.y + start);
    let button = PointerEventButton::Left;
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button,
    });
    assert_eq!(*pressed.borrow(), 1, "{trigger}: the bottom handle held");
    gone(true);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button,
    });
    gone(false);
    assert_eq!(
        *released.borrow(),
        1,
        "{trigger}: the drag ended once, with the handles"
    );
}

/// A frame of 6000 by 4000 open and developed, its develop's retouch a
/// Fill at `at` (in the picture's widths), in crop mode.
fn filled_frame(at: [f32; 2]) -> (App, Rc<crate::Shared>, Rc<crate::worker::Worker>) {
    let app = window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.set_panel_tab("Crop".into());
    open_frame(&app, &state, 0, (6000, 4000));
    state
        .borrow_mut()
        .develop
        .edit
        .retouch
        .patches
        .push(greycard_edit::retouch::Patch {
            id: 1,
            method: greycard_edit::retouch::Method::Fill,
            points: vec![at],
            radius: 0.03,
            feather: 0.0,
            ..Default::default()
        });
    press_crop(&app);
    // Whatever opening the crop asked has gone out.
    develop_rest();
    (app, state, worker)
}

/// The develop's wait, past.
fn develop_rest() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::DEBOUNCE_MS + 50,
    ));
}

fn generation(state: &Rc<crate::Shared>) -> u64 {
    state.borrow().develop.generation
}

/// A crop released over a Fill's window asks for one develop, which
/// makes the Fill again with what the crop now hides left out of its
/// hole's surround, said as any develop is; the develop's geometry is
/// the panel's. Along the drag nothing is asked.
#[test]
fn a_crop_released_over_a_fill_develops_once() {
    let (app, state, _worker) = filled_frame([0.97, 0.3]);
    let before = generation(&state);
    app.invoke_crop_pressed(4);
    app.invoke_crop_dragged(4, -40.0, -20.0);
    app.invoke_crop_dragged(4, -60.0, -30.0);
    develop_rest();
    assert_eq!(generation(&state), before, "nothing along the drag");
    app.invoke_crop_released();
    develop_rest();
    assert_eq!(generation(&state), before + 1, "one develop at the release");
    assert_eq!(app.get_status(), "developing...");
    assert_eq!(
        state.borrow().develop.edit.geometry,
        super::read_geometry(&app),
        "the develop's geometry is the panel's"
    );
    // Asked again with nothing moved: nothing new to see.
    app.invoke_view_changed();
    develop_rest();
    assert_eq!(generation(&state), before + 1);
}

/// The Custom aspect typed with no Enter, then the crop dragged over a
/// Fill: the press takes no focus, but the typing is over
/// there, and the release asks for one develop; along the drag,
/// nothing.
#[test]
fn a_crop_dragged_after_an_aspect_typed_develops_at_the_release() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (app, state, _worker) = filled_frame([0.97, 0.3]);
    app.set_aspect_name("Custom".into());
    crate::testing::settle(&app);
    let (field, fsize) = crate::testing::by_id(&app, "CropSection::custom-aspect-field");
    crate::testing::click(
        &app,
        field.x + fsize.width / 2.0,
        field.y + fsize.height / 2.0,
    );
    for _ in 0..8 {
        crate::testing::press(&app, slint::platform::Key::Backspace);
    }
    crate::testing::type_text(&app, "3:2");
    wait(600);
    let before = generation(&state);
    assert!(app.get_aspect_typing(), "typed, not accepted");

    // The crop's body, dragged.
    let base = ElementHandle::find_by_element_type_name(&app, "Viewport")
        .next()
        .expect("the viewport is on screen")
        .absolute_position();
    let x = base.x + app.get_crop_left() + app.get_crop_width() / 2.0;
    let y = base.y + app.get_crop_top() + app.get_crop_height() / 2.0;
    let p = |d: f32| slint::LogicalPosition::new(x + d, y);
    let button = PointerEventButton::Left;
    let crop = super::read_geometry(&app).crop;
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: p(0.0) });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: p(0.0),
        button,
    });
    for d in [10.0, 40.0, 80.0] {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: p(d) });
        wait(600);
        assert_eq!(generation(&state), before, "nothing along the drag");
    }
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: p(80.0),
        button,
    });
    assert_ne!(super::read_geometry(&app).crop, crop, "the drag moved it");
    assert!(!app.get_aspect_typing(), "the typing is over");
    wait(600);
    assert_eq!(generation(&state), before + 1, "one at the release");
}

/// A crop that reaches no Fill's window asks for nothing: the shader
/// draws the geometry, as before.
#[test]
fn a_crop_away_from_every_fill_develops_nothing() {
    let (app, state, _worker) = filled_frame([0.5, 0.3]);
    let before = generation(&state);
    drag_corner(&app);
    develop_rest();
    assert_eq!(generation(&state), before);
}

/// The geometry's sliders and the Custom aspect ask for a Fill's
/// develop once their change is over, never along it: the Angle held
/// and paused past the develop's wait asks nothing and its release one;
/// wheel steps a debounce apart ask one, after the last, once the
/// slider rests; the Custom aspect typed asks nothing until Enter, then
/// one. The Fill sits in the top right corner, which the fitted crop
/// of a turned picture leaves out.
#[test]
fn a_geometry_control_develops_a_fill_once_its_change_is_over() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (app, state, _worker) = crop_tab();
    {
        let mut st = state.borrow_mut();
        st.develop.source_size = (6000, 4000);
        super::start_landed(&mut st, &app);
        st.develop
            .edit
            .retouch
            .patches
            .push(greycard_edit::retouch::Patch {
                id: 1,
                method: greycard_edit::retouch::Method::Fill,
                points: vec![[0.97, 0.02]],
                radius: 0.03,
                feather: 0.0,
                ..Default::default()
            });
    }
    let id = "RotateSection::angle";
    let (at, size) = crate::testing::by_id(&app, id);
    let from = at.x + app.global::<crate::LabelColumn>().get_width();
    let to = at.x + size.width - 60.0;
    let x = (from + to) / 2.0;
    let button = PointerEventButton::Left;
    let before = generation(&state);

    // Three wheel steps, each past the develop's wait: one, after the
    // slider rests.
    for step in 1..=3 {
        wheel(&app, id, App::get_geo_angle);
        wait(400);
        assert_eq!(generation(&state), before, "wheel step {step}: nothing yet");
    }
    wait(2500);
    assert_eq!(generation(&state), before + 1, "one once the wheel rests");

    // Held, moved, paused past the develop's wait, moved again. The
    // slider is looked up again: the panel is longer than its view, and
    // the wheel may have scrolled it.
    let (place, size) = crate::testing::by_id(&app, id);
    let y = place.y + size.height / 2.0;
    let at = |x: f32| slint::LogicalPosition::new(x, y);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(x),
        button,
    });
    let turned = app.get_geo_angle();
    for step in 1..=3 {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: at(x + step as f32 * 4.0),
        });
        wait(600);
        assert_eq!(generation(&state), before + 1, "held, step {step}: nothing");
    }
    assert!(app.get_geo_angle() != turned, "the drag turned it");
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(x + 12.0),
        button,
    });
    wait(600);
    assert_eq!(generation(&state), before + 2, "one at the release");

    // The Custom aspect, typed: nothing until Enter.
    app.set_aspect_name("Custom".into());
    crate::testing::settle(&app);
    let (field, fsize) = crate::testing::by_id(&app, "CropSection::custom-aspect-field");
    crate::testing::click(
        &app,
        field.x + fsize.width / 2.0,
        field.y + fsize.height / 2.0,
    );
    for _ in 0..8 {
        crate::testing::press(&app, slint::platform::Key::Backspace);
    }
    crate::testing::type_text(&app, "2:1");
    wait(600);
    assert_eq!(generation(&state), before + 2, "nothing while typed");
    crate::testing::press(&app, slint::platform::Key::Return);
    wait(600);
    assert_eq!(generation(&state), before + 3, "one at Enter");
}

/// An undo across a crop change over a Fill, as a preset's or a
/// paste's crop, goes through the same settling of the panel: it
/// develops where the Fill sees otherwise, and not where it does not.
#[test]
fn an_undo_across_a_crop_over_a_fill_develops() {
    let (app, state, worker) = filled_frame([0.97, 0.3]);
    let crop_at = |w: f32| greycard_edit::Geometry {
        crop: Some(Crop {
            x: 0.0,
            y: 0.0,
            w,
            h: 1.0,
        }),
        ..Default::default()
    };
    let settle_to = |g: greycard_edit::Geometry| {
        let mut st = state.borrow_mut();
        let mut edit = st.develop.edit.clone();
        edit.geometry = g;
        st.line_mut(0).expect("the open frame's line").record(edit);
        crate::panel::history::take_current_settled(&mut st, &app, &worker);
    };
    let before = generation(&state);
    settle_to(crop_at(0.95));
    assert_eq!(
        generation(&state),
        before + 1,
        "the crop hides the Fill's edge"
    );
    settle_to(crop_at(0.95));
    assert_eq!(generation(&state), before + 1, "the same crop again");
    // No crop: the outline no longer reaches the Fill, which sees
    // otherwise again.
    settle_to(greycard_edit::Geometry::default());
    assert_eq!(generation(&state), before + 2);
}

/// The orientation button says what a click turns the picked ratio
/// into, by the ratio, and under Free and 1:1 it is greyed and says
/// why.
#[test]
fn the_orientation_row_says_what_it_does() {
    let app = window(1);
    let (_state, _worker) = retouch_state(&app);
    app.set_panel_tab("Crop".into());
    let tip = orientation_tip;
    pick(&app, "Free");
    assert_eq!(tip(&app), "Pick a ratio to turn it upright");
    pick(&app, "1:1");
    assert!(
        !app.get_portrait_live(),
        "a square is the same either way up"
    );
    assert_eq!(tip(&app), "A square is the same either way up");
    pick(&app, "5:4");
    assert_eq!(tip(&app), "Stands 5:4 up as 4:5");
    click_portrait(&app);
    assert_eq!(tip(&app), "Lays 4:5 down as 5:4");
    pick(&app, "7:5");
    assert_eq!(tip(&app), "Lays 5:7 down as 7:5");
    click_portrait(&app);
    assert_eq!(tip(&app), "Stands 7:5 up as 5:7");
    pick(&app, "Custom");
    assert_eq!(tip(&app), "Stands the crop up, or lays it down");
}

/// Under 1:1 the switch is greyed, so a flag left on there said
/// nothing and a ratio picked after it came up tall. Picking 1:1
/// clears it, one step with the aspect: one undo gives back the
/// tall 4:5.
#[test]
fn picking_a_square_clears_portrait() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let (sw, sh) = (6000.0, 4000.0);
    state.borrow_mut().develop.source_size = (6000, 4000);
    app.set_panel_tab("Crop".into());
    pick(&app, "5:4");
    click_portrait(&app);
    assert!(app.get_portrait(), "4:5");
    rest();
    pick(&app, "1:1");
    assert!(!app.get_portrait(), "a square holds no way up");
    rest();
    app.invoke_undo();
    assert_eq!(app.get_aspect_name(), "5:4");
    assert!(app.get_portrait(), "one undo gives back 4:5");
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!((h / w - 1.25).abs() < 1e-3, "{w} by {h} is not 4:5");

    pick(&app, "1:1");
    pick(&app, "3:2");
    assert!(!app.get_portrait() && !app.get_portrait_shown());
    let [_, _, w, h] = crop_px(&app, sw, sh);
    assert!((w / h - 1.5).abs() < 1e-3, "{w} by {h} is not a wide 3:2");
}

/// A sidecar saved with 1:1 and the flag on, from before the switch
/// was greyed under a square: opened and saved with nothing changed,
/// its bytes are as they were; a ratio picked over it comes up wide.
#[test]
fn a_square_saved_with_portrait_on_reads_as_off() {
    use greycard_edit::{Edit, Sidecar};
    let dir = crate::testing::scratch_dir("crop-square-portrait");
    let raw = dir.join("P1010001.ORF");
    std::fs::write(&raw, b"not a raw").unwrap();
    let mut edit = Edit::default();
    edit.geometry.aspect = crate::Aspect::Ratio { w: 1.0, h: 1.0 };
    edit.geometry.portrait = true;
    edit.geometry.crop = Some(Crop {
        x: 0.25,
        y: 0.125,
        w: 0.5,
        h: 0.75,
    });
    let mut kept = Sidecar::default();
    kept.record(edit);
    kept.save(&raw).unwrap();
    let bytes = std::fs::read(Sidecar::path_for(&raw)).unwrap();

    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, vec![raw.clone()]);
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.sidecars[0] = Sidecar::load_as_file(&raw).unwrap().unwrap();
    }
    app.set_panel_tab("Crop".into());
    open_frame(&app, &state, 0, (6000, 4000));
    assert_eq!(app.get_aspect_name(), "1:1");
    assert!(!app.get_portrait_shown(), "the switch reads off");
    rest();
    {
        let mut st = state.borrow_mut();
        let edit = super::super::edit::read_edit(&app, &st.develop.edit, st.develop.target);
        super::super::edit::save_edit(&mut st, edit);
    }
    rest();
    assert!(
        std::fs::read(Sidecar::path_for(&raw)).unwrap() == bytes,
        "rewritten by opening it"
    );

    pick(&app, "3:2");
    assert!(!app.get_portrait() && !app.get_portrait_shown());
    let [_, _, w, h] = crop_px(&app, 6000.0, 4000.0);
    assert!((w / h - 1.5).abs() < 1e-3, "{w} by {h} is not a wide 3:2");
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// An edit that holds 5:7 (w 5, h 7), typed in the Custom box before
/// 7:5 was listed: it shows as Custom 5:7 and reads back unchanged,
/// so its crop and its sidecar stay as they were.
#[test]
fn a_typed_five_seven_stays_custom() {
    let app = window(1);
    let (_state, _worker) = retouch_state(&app);
    let geometry = greycard_edit::Geometry {
        aspect: crate::Aspect::Ratio { w: 5.0, h: 7.0 },
        portrait: true,
        crop: Some(Crop {
            x: 0.2,
            y: 0.0,
            w: 0.4,
            h: 1.0,
        }),
        ..Default::default()
    };
    show_geometry(&geometry, &app);
    assert_eq!(
        (app.get_aspect_name(), app.get_aspect_custom()),
        ("Custom".into(), "5:7".into())
    );
    assert_eq!(super::read_geometry(&app), geometry);
}

/// A ratio typed in the custom box and accepted joins the list,
/// latest first, and is chosen from it, with the box away; it is
/// kept in the settings file; a preset typed is that preset; a
/// ratio the box cannot read joins nothing; and a run started on the
/// file shows the list as it was.
#[test]
fn a_typed_ratio_joins_the_list_and_outlives_the_session() {
    use greycard_edit::geometry::Aspect;
    use slint::Model;
    let dir = crate::testing::scratch_dir("crop-saved");
    let file = dir.join("settings.json");
    let keys = |app: &App| -> Vec<String> {
        app.get_aspect_keys()
            .iter()
            .map(|k| k.to_string())
            .collect()
    };
    let type_in = |app: &App, text: &str| {
        pick(app, "Custom");
        app.set_aspect_custom(text.into());
        app.invoke_custom_accepted();
    };
    {
        let app = window(2);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
        state.borrow_mut().window.settings_file = Some(file.clone());
        super::show_aspects(&app, &[]);
        app.set_panel_tab("Crop".into());
        assert_eq!(keys(&app).last().map(String::as_str), Some("Custom"));
        let plain = keys(&app).len();

        type_in(&app, "7:3");
        assert_eq!(app.get_aspect_name(), "7:3");
        assert_eq!(keys(&app).len(), plain + 1);
        assert_eq!(keys(&app)[plain - 1], "7:3", "before Custom");
        assert_eq!(app.invoke_aspect_index_of("7:3".into()), plain as i32 - 1);
        assert_eq!(app.invoke_aspect_index_of("Custom".into()), plain as i32);
        let ratio = super::read_geometry(&app).aspect;
        assert_eq!(ratio, Aspect::Ratio { w: 7.0, h: 3.0 });

        type_in(&app, "2.5/1");
        type_in(&app, "7:3");
        assert_eq!(
            &keys(&app)[plain - 1..plain + 2],
            ["7:3", "2.5:1", "Custom"]
        );

        type_in(&app, "16:9");
        assert_eq!(app.get_aspect_name(), "16:9", "a preset stays a preset");
        assert_eq!(keys(&app).len(), plain + 2);

        type_in(&app, "nonsense");
        assert_eq!(app.get_aspect_name(), "Custom", "unread, nothing kept");
        assert_eq!(keys(&app).len(), plain + 2);
    }
    let kept = crate::settings::Settings::load_from(&file);
    assert_eq!(kept.crop_saved_aspects, ["7:3", "2.5:1"]);

    // The next run.
    let app = window(2);
    super::show_aspects(&app, &kept.crop_saved_aspects);
    let keys: Vec<String> = app
        .get_aspect_keys()
        .iter()
        .map(|k| k.to_string())
        .collect();
    assert_eq!(&keys[keys.len() - 3..], ["7:3", "2.5:1", "Custom"]);
    // A frame whose crop holds a ratio in the list shows that entry.
    super::show_geometry(
        &greycard_edit::geometry::Geometry {
            aspect: Aspect::Ratio { w: 2.5, h: 1.0 },
            ..Default::default()
        },
        &app,
    );
    assert_eq!(app.get_aspect_name(), "2.5:1");
    // And one not in it shows Custom, with its ratio in the box.
    super::show_geometry(
        &greycard_edit::geometry::Geometry {
            aspect: Aspect::Ratio { w: 9.0, h: 4.0 },
            ..Default::default()
        },
        &app,
    );
    assert_eq!(app.get_aspect_name(), "Custom");
    assert_eq!(app.get_aspect_custom(), "9:4");
    crate::testing::remove_dir_retry(&dir);
}

/// A ratio typed in a shape the list already has (6:4, 1.5, or 2:3 for
/// 3:2; 14:6 or 3:7 for a kept 7:3) is chosen as that entry, not kept
/// again: the crop lays any ratio down, so each is the same crop.
#[test]
fn a_typed_ratio_of_a_listed_shape_picks_that_entry() {
    use slint::Model;
    let app = window(2);
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    super::show_aspects(&app, &[]);
    let plain = app.get_aspect_keys().row_count();
    let type_in = |text: &str| {
        pick(&app, "Custom");
        app.set_aspect_custom(text.into());
        app.invoke_custom_accepted();
        app.get_aspect_name().to_string()
    };
    for typed in ["6:4", "1.5", "2:3", "3/2"] {
        assert_eq!(type_in(typed), "3:2", "{typed}");
    }
    assert_eq!(type_in("2:2"), "1:1");
    assert_eq!(type_in("7:3"), "7:3");
    for typed in ["14:6", "3:7"] {
        assert_eq!(type_in(typed), "7:3", "{typed}");
    }
    assert_eq!(app.get_aspect_keys().row_count(), plain + 1);
}

/// A geometry turned ten degrees with the whole plane as its crop, its
/// corners past the turned picture, the crop let past the edge or not.
fn past_the_edge(past_edge: bool) -> greycard_edit::Geometry {
    greycard_edit::Geometry {
        angle: 10.0,
        crop: Some(greycard_edit::geometry::Crop::of([0.0, 0.0, 1.0, 1.0])),
        past_edge,
        ..greycard_edit::Geometry::default()
    }
}

/// The crop as the panel holds it, fractions of the plane.
fn crop_of(app: &App) -> [f32; 4] {
    [
        app.get_geo_crop_x(),
        app.get_geo_crop_y(),
        app.get_geo_crop_w(),
        app.get_geo_crop_h(),
    ]
}

/// A crop let past the picture's edge stays where it was put when the
/// Angle and a perspective slider move, and is the frame as set; held
/// on the picture, the same crop is not the frame, which is the largest
/// that fits. The panel reads the switch back into the edit.
#[test]
fn a_free_crop_stays_when_the_angle_moves() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (6000, 4000);
    let (sw, sh) = (6000.0f32, 4000.0f32);
    let whole = greycard_edit::geometry::Crop::of([0.0, 0.0, 1.0, 1.0]);
    show_geometry(&past_the_edge(true), &app);
    assert!(app.get_geo_past_edge());
    assert!(super::read_geometry(&app).past_edge);
    for (angle, vertical) in [(14.0, 0.0), (-8.0, 0.0), (12.0, 6.0)] {
        app.set_geo_angle(angle);
        app.set_geo_vertical(vertical);
        app.invoke_geometry_changed();
        assert_eq!(crop_of(&app), [0.0, 0.0, 1.0, 1.0], "{angle} {vertical}");
        let g = super::read_geometry(&app);
        assert_eq!(g.effective_crop(sw, sh, None), whole, "{angle} {vertical}");
    }
    // Held on the picture, the frame under the same move is one that
    // fits it.
    show_geometry(&past_the_edge(false), &app);
    assert!(!app.get_geo_past_edge());
    app.set_geo_angle(14.0);
    app.invoke_geometry_changed();
    let g = super::read_geometry(&app);
    assert!(!g.past_edge);
    let frame = g.effective_crop(sw, sh, None);
    assert!(g.fits(&frame, sw, sh));
    assert!(frame.w < 0.95 && frame.h < 0.95, "{frame:?}");
}

/// The switch turned off draws the stored crop in onto the picture
/// about its own center, at its own shape, no bigger; turned on again
/// with the crop untouched, it puts the crop back where it was, and a
/// crop moved in between stays where it was moved to.
#[test]
fn switching_it_off_draws_the_crop_in_about_its_own_center() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (6000, 4000);
    let (sw, sh) = (6000.0f32, 4000.0f32);
    let mut g = past_the_edge(true);
    let stored = greycard_edit::geometry::Crop::of([0.3, 0.02, 0.6, 0.5]);
    g.crop = Some(stored);
    assert!(!g.fits(&stored, sw, sh) && g.holds(&stored, sw, sh));
    show_geometry(&g, &app);

    app.set_geo_past_edge(false);
    app.invoke_past_edge_toggled();
    let held = super::read_geometry(&app);
    let drawn = held.crop.unwrap();
    assert!(!held.past_edge && held.fits(&drawn, sw, sh));
    assert!(drawn.w <= stored.w + 1e-6 && drawn.h <= stored.h + 1e-6);
    let (a, b) = (drawn.center(), stored.center());
    assert!(
        (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4,
        "{drawn:?}"
    );
    assert!((drawn.w / drawn.h - stored.w / stored.h).abs() < 1e-3);

    app.set_geo_past_edge(true);
    app.invoke_past_edge_toggled();
    assert_eq!(super::read_geometry(&app).crop, Some(stored));

    // Off, the crop moved, on: the move is kept.
    app.set_geo_past_edge(false);
    app.invoke_past_edge_toggled();
    app.set_geo_crop_w(app.get_geo_crop_w() * 0.5);
    let moved = super::read_geometry(&app).crop;
    app.set_geo_past_edge(true);
    app.invoke_past_edge_toggled();
    assert_eq!(super::read_geometry(&app).crop, moved);
}

/// A new shape picked for a crop let past the edge keeps its center
/// and about its area, and may pass the edge as the crop did.
#[test]
fn a_new_shape_keeps_a_free_crops_center_and_area() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (6000, 4000);
    let (sw, sh) = (6000.0f32, 4000.0f32);
    show_geometry(&past_the_edge(true), &app);
    pick(&app, "1:1");
    let g = super::read_geometry(&app);
    let c = g.crop.unwrap();
    assert!(g.past_edge && g.holds(&c, sw, sh));
    let (w, h) = (c.w * sw, c.h * sh);
    assert!((w / h - 1.0).abs() < 0.01, "{w} by {h}");
    let center = c.center();
    assert!((center.0 - 0.5).abs() < 1e-3 && (center.1 - 0.5).abs() < 1e-3);
    // Larger than any square on the turned picture about its center.
    let on = g.largest_fit((0.5, 0.5), 1.0, sw, sh);
    assert!(c.w > on.w * 1.02, "{c:?} {on:?}");
    assert!(!g.fits(&c, sw, sh));
}

/// Reset all holds the crop on the picture again.
#[test]
fn reset_all_turns_the_switch_off() {
    let app = window(1);
    let (state, _worker) = retouch_state(&app);
    state.borrow_mut().develop.source_size = (6000, 4000);
    show_geometry(&past_the_edge(true), &app);
    app.invoke_geometry_reset();
    assert!(!app.get_geo_past_edge());
    assert_eq!(
        super::read_geometry(&app),
        greycard_edit::Geometry::default()
    );
}

/// A list in the panel keeps no keys once it closes: after a pick, or
/// Escape, a digit is not the list's letter, Space does not open it
/// again and an arrow steps the frame.
#[test]
fn the_panels_lists_hand_the_keys_back() {
    use slint::platform::Key;
    use std::cell::Cell;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1200.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    super::show_aspects(&app, &[]);
    app.set_panel_tab("Crop".into());
    let steps = Rc::new(Cell::new(0));
    let counted = steps.clone();
    app.on_step(move |by, _| counted.set(counted.get() + by));
    let after_the_list = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
    };
    let list_up = || crate::testing::count_labeled(&app, "16:9");

    // A pick from the keys.
    crate::testing::click_id(&app, "CropSection::aspect-box");
    assert_eq!(list_up(), 1, "the list is up");
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::press(&app, Key::Return);
    after_the_list();
    assert_eq!(list_up(), 0, "the list is away");
    let picked = app.get_aspect_name();
    assert_ne!(picked, "Free", "a row was picked");
    crate::testing::press(&app, "1");
    crate::testing::press(&app, "5");
    assert_eq!(app.get_aspect_name(), picked, "a digit picks no aspect");
    crate::testing::press(&app, " ");
    crate::testing::press(&app, Key::Return);
    assert_eq!(list_up(), 0, "Space and Return are not the list's");
    crate::testing::press(&app, Key::RightArrow);
    assert_eq!(steps.get(), 1, "Right is the window's");

    // Put away with Escape: the same.
    crate::testing::click_id(&app, "CropSection::aspect-box");
    assert_eq!(list_up(), 1, "the list is up");
    crate::testing::press(&app, Key::Escape);
    after_the_list();
    assert_eq!(list_up(), 0, "the list is away");
    crate::testing::press(&app, "1");
    assert_eq!(app.get_aspect_name(), picked, "a digit picks no aspect");
    crate::testing::press(&app, " ");
    assert_eq!(list_up(), 0, "Space is not the list's");
    crate::testing::press(&app, Key::RightArrow);
    assert_eq!(steps.get(), 2, "Right is the window's");
}
