use std::path::Path;
use std::rc::Rc;

use greycard_core::CameraProfile;
use greycard_core::color::{Matrix3, resolve_white_balance};
use greycard_edit::grading::{Grading, Range, Wheel};
use greycard_edit::harmony::{Harmony, Rule};
use greycard_edit::mixer::BANDS;
use greycard_edit::{Edit, LocalWhite, Tint, WhiteBalance, WhiteShift};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::panel::by_name;
use crate::panel::viewport::NeutralMiss;
use crate::worker::{WhiteBase, Worker};
use crate::{App, Shared, State, finish, wheel};

/// The panel's white balance key for an edit's white balance.
pub(crate) fn white_key(wb: &WhiteBalance) -> WhiteKey {
    match *wb {
        WhiteBalance::AsShot => (true, 0.0, 0.0),
        WhiteBalance::Custom { temperature, tint } => (false, temperature as f32, tint as f32),
        // A picture's sliders are its offset, mired and Duv.
        WhiteBalance::Offset { mired, tint } => (false, mired as f32, tint as f32),
    }
}

/// Eight band values from the panel's model, short ones padded.
pub(crate) fn band_values(model: ModelRc<f32>) -> [f32; BANDS] {
    let mut out = [0.0; BANDS];
    for (i, v) in model.iter().take(BANDS).enumerate() {
        out[i] = v;
    }
    out
}

pub(crate) fn band_model(values: &[f32; BANDS]) -> ModelRc<f32> {
    ModelRc::new(VecModel::from(values.to_vec()))
}

/// Put the chosen band's values on the mixer's sliders.
/// The sliders' values into the chosen band's place in the arrays.
pub(crate) fn store_mixer_band(app: &App) {
    let band = (app.get_mixer_band().max(0) as usize).min(BANDS - 1);
    let mut hue = band_values(app.get_mixer_hues());
    let mut sat = band_values(app.get_mixer_saturations());
    let mut lum = band_values(app.get_mixer_luminances());
    hue[band] = app.get_mixer_hue();
    sat[band] = app.get_mixer_saturation();
    lum[band] = app.get_mixer_luminance();
    app.set_mixer_hues(band_model(&hue));
    app.set_mixer_saturations(band_model(&sat));
    app.set_mixer_luminances(band_model(&lum));
}

/// The chosen band's weight onto the black and white's slider, and
/// the filter its weights are onto the row of filters.
pub(crate) fn show_bw_band(app: &App) {
    let weights = band_values(app.get_bw_weights());
    let band = (app.get_bw_band().max(0) as usize).min(BANDS - 1);
    app.set_bw_weight(weights[band]);
    // The filter is the shape of the weights alone, so the strength
    // is left out of this: the row says Red while the slider says
    // how much of it.
    let bw = greycard_edit::BlackWhite {
        enabled: app.get_bw_enabled(),
        weights,
        ..greycard_edit::BlackWhite::OFF
    };
    app.set_bw_filter(bw.filter().map(|f| f.name()).unwrap_or("").into());
}

pub(crate) fn show_mixer_band(app: &App) {
    let band = (app.get_mixer_band().max(0) as usize).min(BANDS - 1);
    app.set_mixer_hue(band_values(app.get_mixer_hues())[band]);
    app.set_mixer_saturation(band_values(app.get_mixer_saturations())[band]);
    app.set_mixer_luminance(band_values(app.get_mixer_luminances())[band]);
}

/// The wheels' three values as the panel holds them.
pub(crate) fn grade_values(model: ModelRc<f32>) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (i, v) in model.iter().take(3).enumerate() {
        out[i] = v;
    }
    out
}

pub(crate) fn grade_model(values: &[f32; 3]) -> ModelRc<f32> {
    ModelRc::new(VecModel::from(values.to_vec()))
}

/// Put the chosen wheel's values on the grading's sliders.
pub(crate) fn show_grade_range(app: &App) {
    let i = (app.get_grade_range().max(0) as usize).min(2);
    app.set_grade_hue(grade_values(app.get_grade_hues())[i]);
    app.set_grade_saturation(grade_values(app.get_grade_saturations())[i]);
}

/// Make wheel `i` the sliders' wheel: its values onto them, and the
/// wheels redrawn, which is also what puts an enlarged one at its
/// size.
pub(crate) fn choose_grade_range(app: &App, i: usize) {
    app.set_grade_range(i.min(2) as i32);
    show_grade_range(app);
    draw_wheels(app);
    app.window().request_redraw();
}

/// The grading wheel `hand` is, `wheel-hand`'s 0 to 2.
fn range_of(hand: i32) -> Range {
    Range::from_index(hand.max(0) as usize).unwrap_or(Range::Highlights)
}

/// `wheel-hand` for the tint's ring; 0 to 2 are the grading wheels.
pub(crate) const TINT_HAND: i32 = 3;

/// Which of a wheel's two numbers its drag keeps, by the keys held:
/// Shift the hue, Ctrl (⌘ on a Mac, which Slint reports as Control)
/// the amount, and Shift when both are down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Hold {
    #[default]
    Free,
    Hue,
    Amount,
}

impl Hold {
    pub(crate) fn of(shift: bool, control: bool) -> Self {
        if shift {
            Hold::Hue
        } else if control {
            Hold::Amount
        } else {
            Hold::Free
        }
    }
}

/// A wheel's hue and amount after a press or a drag at `(x, y)`,
/// from `(hue0, amount0)`, the wheel's when the hold began under one
/// and as it stands under none: Shift's hold keeps the hue and reads
/// the amount along its ray (nothing at the center and past it),
/// Ctrl's keeps the amount, and a free drag takes both from the
/// pointer (the hue kept at the center, where there is none to read).
pub(crate) fn held_pick(x: f32, y: f32, hold: Hold, (hue0, amount0): (f32, f32)) -> (f32, f32) {
    if hold == Hold::Hue {
        return (hue0, wheel::pick_along(x, y, hue0));
    }
    let (hue, amount) = wheel::pick(x, y);
    match hold {
        Hold::Amount => (hue.unwrap_or(hue0), amount0),
        _ => (hue.unwrap_or(hue0), amount),
    }
}

/// A drag in a wheel, from its press to its release: the wheel
/// (`wheel-hand`'s numbering), the hold its keys make, the wheel's
/// hue and amount when that hold began, and where the pointer last
/// was. The keys are read at the press, at every move, and at every
/// key that goes down or up in between, so a hold can begin or end
/// at any point of the drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WheelDrag {
    pub(crate) hand: i32,
    hold: Hold,
    from: (f32, f32),
    at: (f32, f32),
}

impl WheelDrag {
    /// A press in wheel `hand` at `at`, the wheel at `now`.
    pub(crate) fn press(hand: i32, hold: Hold, now: (f32, f32), at: (f32, f32)) -> Self {
        WheelDrag {
            hand,
            hold,
            from: now,
            at,
        }
    }

    /// The keys as they stand, the wheel at `now`: a hold taken up
    /// keeps the hue or the amount the wheel has at that moment, not
    /// the press's, so the point does not jump back; one let go of
    /// frees the point. Whether the hold changed, for the caller to
    /// put the point where the pointer now says without waiting for
    /// it to move.
    pub(crate) fn keys(&mut self, hold: Hold, now: (f32, f32)) -> bool {
        if hold == self.hold {
            return false;
        }
        self.hold = hold;
        self.from = now;
        true
    }

    /// The wheel's hue and amount with the pointer at `at`, the wheel
    /// at `now`.
    pub(crate) fn point(&mut self, at: (f32, f32), now: (f32, f32)) -> (f32, f32) {
        self.at = at;
        let from = if self.hold == Hold::Free {
            now
        } else {
            self.from
        };
        held_pick(at.0, at.1, self.hold, from)
    }

    /// Where the pointer last was.
    pub(crate) fn at(&self) -> (f32, f32) {
        self.at
    }

    pub(crate) fn hold(&self) -> Hold {
        self.hold
    }
}

/// Wheel `hand`'s hue and amount as the panel holds them.
fn hand_values(app: &App, hand: i32) -> (f32, f32) {
    if hand == TINT_HAND {
        return (app.get_tint_hue(), app.get_tint_amount());
    }
    let i = (hand.max(0) as usize).min(2);
    (
        grade_values(app.get_grade_hues())[i],
        grade_values(app.get_grade_saturations())[i],
    )
}

/// Clamp a physical pixel width reported by Slint to a valid backdrop
/// dimension, falling back before layout or in headless tests.
fn wheel_px(raw: f32, fallback: usize) -> usize {
    let n = raw.round() as usize;
    if n >= 16 { n.min(2048) } else { fallback }
}

/// Wheel `hand`'s picture, physical pixels across, as it is drawn now.
fn hand_size(app: &App, hand: i32) -> usize {
    if hand == TINT_HAND {
        wheel_px(app.get_tint_ring_px(), RING)
    } else if app.get_grade_big() == hand {
        wheel_px(app.get_grade_big_px(), WHEEL_BIG)
    } else {
        wheel_px(app.get_grade_small_px(), WHEEL_SMALL)
    }
}

/// The drag's wheel set from the pointer at `at`, redrawn, and its
/// guide put on the panel.
fn drag_to(app: &App, d: &mut WheelDrag, at: (f32, f32)) {
    let (hue, amount) = d.point(at, hand_values(app, d.hand));
    if d.hand == TINT_HAND {
        app.set_tint_hue(hue);
        app.set_tint_amount(amount);
        show_tint(app);
        app.window().request_redraw();
    } else {
        let range = range_of(d.hand);
        change_wheels(app, |g| {
            g.turn(range, hue);
            g.wheel_mut(range).saturation = amount;
        });
        choose_grade_range(app, range.index());
    }
    app.set_wheel_guide(wheel_guide(d.hold(), (hue, amount), hand_size(app, d.hand)));
}

/// A move in the drag's wheel, with the keys as the move carries them.
/// The drag, if it is wheel `hand`'s and that wheel is still in hand.
/// A wheel put down mid-drag (Esc, another section's control, or the
/// panel shown another edit: another frame, another target, an undo)
/// ends the drag and its hold there, the guide with them: its values
/// are no longer what the drag began from. Slint passes a move or a
/// key on only from a wheel whose own press is held, so a drag whose
/// wheel went away with a view change is never read either; the next
/// press replaces it.
fn live_drag(app: &App, drag: &std::cell::Cell<Option<WheelDrag>>, hand: i32) -> Option<WheelDrag> {
    let d = drag.get()?;
    if d.hand == hand && app.get_wheel_hand() == hand {
        return Some(d);
    }
    drag_released(app, drag);
    None
}

fn drag_moved(
    app: &App,
    drag: &std::cell::Cell<Option<WheelDrag>>,
    hand: i32,
    at: (f32, f32),
    hold: Hold,
) {
    let Some(mut d) = live_drag(app, drag, hand) else {
        return;
    };
    d.keys(hold, hand_values(app, d.hand));
    drag_to(app, &mut d, at);
    drag.set(Some(d));
}

/// A key gone down or up in a drag: a changed hold takes effect with
/// the pointer where it is, no move needed.
fn drag_keys(app: &App, drag: &std::cell::Cell<Option<WheelDrag>>, hand: i32, hold: Hold) {
    let Some(mut d) = live_drag(app, drag, hand) else {
        return;
    };
    if d.keys(hold, hand_values(app, d.hand)) {
        let at = d.at();
        drag_to(app, &mut d, at);
    }
    drag.set(Some(d));
}

/// The drag over, and its guide gone.
fn drag_released(app: &App, drag: &std::cell::Cell<Option<WheelDrag>>) {
    drag.set(None);
    app.set_wheel_guide(crate::WheelGuide::default());
}

/// The guide a held drag draws in a wheel `n` pixels across whose hue
/// and amount are `(hue, amount)`: under Shift, the hue's line from
/// the center to the rim; under Ctrl, the circle the amount's radius
/// draws; none for a free drag. In the picture's coordinates, 0 to 1
/// across and down, on [`hue_circle_backdrop`]'s center and radius.
/// `WheelMarker` sits above the guide, so neither breaks for the
/// marker.
pub(crate) fn wheel_guide(hold: Hold, (hue, amount): (f32, f32), n: usize) -> crate::WheelGuide {
    let n = n as f32;
    // The picture's center and rim, its pixels' centers at (i + 0.5) / n.
    let rim = 0.5 - 1.0 / n;
    let (mx, my) = wheel::place(hue, amount);
    // The marker's distance from the center.
    let t = (2.0 * mx - 1.0).hypot(2.0 * my - 1.0) * rim;
    let (s, c) = hue.to_radians().sin_cos();
    let at = |d: f32| (0.5 + d * c, 0.5 - d * s);
    match hold {
        Hold::Free => crate::WheelGuide::default(),
        Hold::Hue => {
            let (x0, y0) = at(0.0);
            let (x1, y1) = at(rim);
            crate::WheelGuide {
                kind: 1,
                x0,
                y0,
                x1,
                y1,
                r: 0.0,
            }
        }
        Hold::Amount => crate::WheelGuide {
            kind: 2,
            r: if amount > 0.0 { t } else { 0.0 },
            ..Default::default()
        },
    }
}

/// `edit` without the section of the wheel `hand`: its grading, or
/// its tint, in the global look and every mask's.
pub(crate) fn without_wheel(mut edit: Edit, hand: i32) -> Edit {
    let clear = |grading: &mut Grading, tint: &mut Tint| {
        if hand == TINT_HAND {
            *tint = Tint::default();
        } else {
            *grading = Grading::default();
        }
    };
    clear(&mut edit.grading, &mut edit.tint);
    for a in &mut edit.adjustments {
        clear(&mut a.look.grading, &mut a.look.tint);
    }
    edit
}

/// Wheel `hand` taken in hand by a press in it: ringed, and the rest
/// of the panel's edit kept to tell when another section moves.
fn take_wheel(st: &mut State, app: &App, hand: i32) {
    let edit = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
    st.develop.wheel_rest = Some(without_wheel(edit, hand));
    app.set_wheel_hand(hand);
}

/// The wheel in hand put down if a control outside its section has
/// moved the panel's edit since it was taken.
pub(crate) fn keep_wheel(st: &mut State, app: &App) {
    let hand = app.get_wheel_hand();
    if hand < 0 {
        return;
    }
    let edit = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
    if st.develop.wheel_rest.as_ref() != Some(&without_wheel(edit, hand)) {
        app.set_wheel_hand(-1);
        st.develop.wheel_rest = None;
    }
}

/// The Oklab chroma a pick onto a wheel at nothing reads as the
/// wheel's whole amount.
const PICK_CHROMA: f32 = 0.1;

/// A wheel's amount after a pick of a color of Oklab `chroma`: its
/// own, or with none to keep, the color's chroma over
/// [`PICK_CHROMA`], so a pick onto an empty wheel shows.
fn picked_amount(amount: f32, chroma: f32) -> f32 {
    if amount > 0.0 {
        amount
    } else {
        (chroma / PICK_CHROMA).clamp(0.0, 1.0)
    }
}

/// The wheel in hand turned to `hue` at its own amount, as a pick
/// from the picture sets it, or at an amount from the picked color's
/// `chroma` if it had none: one change, one step of the history.
pub(crate) fn set_hand_hue(app: &App, hand: i32, hue: f32, chroma: f32) {
    let hue = hue.rem_euclid(360.0);
    if hand == TINT_HAND {
        app.set_tint_hue(hue);
        app.set_tint_amount(picked_amount(app.get_tint_amount(), chroma));
        show_tint(app);
    } else {
        let range = range_of(hand);
        change_wheels(app, |g| {
            g.turn(range, hue);
            let w = g.wheel_mut(range);
            w.saturation = picked_amount(w.saturation, chroma);
        });
        choose_grade_range(app, range.index());
    }
    app.invoke_view_changed();
}

/// The tint as the panel shows it: the section's switch, the hue
/// round the circle and the amount held to its ends, which is what
/// everything downstream of the two sliders wants.
pub(crate) fn panel_tint(app: &App) -> Tint {
    Tint {
        enabled: app.get_tint_enabled(),
        ..Tint::new(
            app.get_tint_hue().rem_euclid(360.0),
            app.get_tint_amount().clamp(0.0, 1.0),
        )
    }
}

/// The tint's ring, its swatch and its Hue reading: the ring's marker
/// where the two sliders put it, a square of what a mid grey becomes
/// under the tint as it is set, which is the tint's whole effect, and
/// the hue to a tenth of a degree, which is finer than Slint's own
/// rounding says. With the switch off the swatch still shows the tint
/// the sliders hold, dimmed with the ring, as a switched-off section's
/// controls keep their values.
pub(crate) fn show_tint(app: &App) {
    let tint = Tint {
        enabled: true,
        ..panel_tint(app)
    };
    let [a, b] = tint.applied(greycard_edit::tint::MID_LIGHTNESS, 0.0, 0.0);
    let c = finish::oklab_to_srgb([greycard_edit::tint::MID_LIGHTNESS, a, b])
        .map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
    app.set_tint_color(slint::Color::from_rgb_u8(c[0], c[1], c[2]));
    app.set_tint_hue_text(format!("{:.1}\u{b0}", tint.hue).into());
    let keep = backdrop_sizes(app);
    let n = keep[2];
    if app.get_tint_image().size().width != n as u32 {
        app.set_tint_image(hue_circle_backdrop(n, &keep));
    }
    app.set_tint_marker(wheel_marker(tint.hue, tint.amount, n));
}

/// The grading as the panel shows it.
pub(crate) fn read_grading(app: &App) -> Grading {
    let hues = grade_values(app.get_grade_hues());
    let sats = grade_values(app.get_grade_saturations());
    let mut grading = Grading {
        enabled: app.get_grading_enabled(),
        balance: app.get_grade_balance().clamp(-1.0, 1.0),
        harmony: read_harmony(app),
        ..Grading::default()
    };
    for range in Range::ALL {
        *grading.wheel_mut(range) = Wheel {
            hue: hues[range.index()],
            saturation: sats[range.index()],
        };
    }
    grading
}

/// The harmony as the panel holds it.
fn read_harmony(app: &App) -> Option<Harmony> {
    let h = app.get_grade_harmony();
    Some(Harmony {
        rule: Rule::from_name(&h.rule)?,
        anchor: range_of(h.anchor),
        swapped: h.swapped,
    })
}

/// The harmony menu's key for no rule.
const NO_RULE: &str = "off";

/// The wheels and the harmony of `grading` onto the panel, and what
/// follows from the harmony for its controls.
fn put_wheels(app: &App, grading: &Grading) {
    let place = |r: Range| r.index() as i32;
    app.set_grade_hues(grade_model(&grading.hues()));
    app.set_grade_saturations(grade_model(
        &Range::ALL.map(|r| grading.wheel(r).saturation),
    ));
    app.set_grade_harmony(match grading.harmony {
        Some(h) => {
            let [first, second] = h.others();
            crate::GradeHarmony {
                rule: h.rule.name().into(),
                anchor: place(h.anchor),
                swapped: h.swapped,
                swaps: h.rule.swaps(),
                first: place(first),
                second: place(second),
                free: h.free().map_or(-1, place),
            }
        }
        None => crate::GradeHarmony {
            rule: NO_RULE.into(),
            free: -1,
            ..Default::default()
        },
    });
}

/// A change to the wheels by [`Grading`]'s own ways, which keep a
/// harmony's wheels together: every hue the panel sets goes through
/// here.
fn change_wheels(app: &App, change: impl FnOnce(&mut Grading)) {
    let mut grading = read_grading(app);
    change(&mut grading);
    put_wheels(app, &grading);
}

/// The grading onto the panel, whole: an edit shown, or a reset.
pub(crate) fn show_grading(app: &App, grading: &Grading) {
    app.set_grading_enabled(grading.enabled);
    app.set_grade_balance(grading.balance);
    put_wheels(app, grading);
    show_grade_range(app);
    draw_wheels(app);
}

/// A linked wheel's offset from the anchor as the panel writes it: a
/// sign and whole degrees, none on a hue the same as the anchor's.
fn offset_words(offset: f32) -> String {
    match offset {
        o if o > 0.0 => format!("+{o:.0}\u{b0}"),
        o if o < 0.0 => format!("\u{2212}{:.0}\u{b0}", -o),
        _ => "0\u{b0}".into(),
    }
}

/// How far out a linked wheel's tick runs, of the rim's radius.
const TICK: [f32; 2] = [0.8, 0.94];

/// Wheel `range` of `grading` as its harmony has it, in a wheel `n`
/// pixels across: its offset, and the tick at its hue just inside the
/// rim, on [`wheel_guide`]'s coordinates. Nothing on a free wheel.
pub(crate) fn wheel_link(grading: &Grading, range: Range, n: usize) -> crate::WheelLink {
    let Some((h, offset)) = grading
        .harmony
        .and_then(|h| h.offset(range).map(|o| (h, o)))
    else {
        return crate::WheelLink::default();
    };
    let rim = 0.5 - 1.0 / n as f32;
    let (s, c) = grading.wheel(range).hue.to_radians().sin_cos();
    let [(x0, y0), (x1, y1)] = TICK.map(|t| (0.5 + t * rim * c, 0.5 - t * rim * s));
    crate::WheelLink {
        linked: true,
        anchor: range == h.anchor,
        offset: offset_words(offset).into(),
        x0,
        y0,
        x1,
        y1,
    }
}

/// Update the three wheels' vector markers and their harmony's ticks
/// and offsets, and populate or resize their cached backdrops when the
/// enlarged wheel or display size changes.
pub(crate) fn draw_wheels(app: &App) {
    let grading = read_grading(app);
    let big = app.get_grade_big();
    let keep = backdrop_sizes(app);
    let [small_px, big_px, _] = keep;
    let sizes: [usize; 3] = [0, 1, 2].map(|i| if big == i { big_px } else { small_px });
    let existing = app.get_grade_images();
    let needs_images = existing.row_count() != 3
        || (0..3).any(|i| {
            existing
                .row_data(i)
                .is_none_or(|img| img.size().width != sizes[i] as u32)
        });
    if needs_images {
        let images: Vec<slint::Image> = sizes
            .iter()
            .map(|&n| hue_circle_backdrop(n, &keep))
            .collect();
        app.set_grade_images(ModelRc::new(VecModel::from(images)));
    }
    let markers: Vec<crate::WheelPoint> = Range::ALL
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let w = grading.wheel(*r);
            wheel_marker(w.hue, w.saturation, sizes[i])
        })
        .collect();
    app.set_grade_markers(ModelRc::new(VecModel::from(markers)));
    let links: Vec<crate::WheelLink> = Range::ALL
        .iter()
        .map(|&r| wheel_link(&grading, r, sizes[r.index()]))
        .collect();
    app.set_grade_links(ModelRc::new(VecModel::from(links)));
}

/// Fallback backdrop widths before layout or in headless tests.
/// Once laid out, each wheel is rasterized at its own physical pixel
/// width (`CurveEditor::resized`), so 1x edges stay smooth without
/// downscaling and 2x stays crisp.
pub(crate) const WHEEL_SMALL: usize = 96;

pub(crate) const WHEEL_BIG: usize = 256;

pub(crate) const RING: usize = 176;

/// The Oklab lightness and chroma a hue circle is painted at, the
/// grading wheels' and the tint ring's rim: the same numbers the
/// `hue-circle` gradient on the Hue sliders' tracks was worked out
/// at, so a ring and its slider name the same color at a hue.
pub(crate) const CIRCLE_LIGHTNESS: f32 = 0.72;

pub(crate) const CIRCLE_CHROMA: f32 = 0.13;

/// Where a hue and a strength put the vector marker in normalized 0..1
/// widget coordinates (y down), matching the hue circle's rim.
pub(crate) fn wheel_marker(hue: f32, strength: f32, n: usize) -> crate::WheelPoint {
    let rim = 0.5 - 1.0 / n as f32;
    let (mx, my) = wheel::place(hue, strength);
    crate::WheelPoint {
        x: 0.5 + (2.0 * mx - 1.0) * rim,
        y: 0.5 - (2.0 * my - 1.0) * rim,
    }
}

/// How long a wheel's width stands still before its backdrop is
/// redrawn at it (`wheel-resized`).
pub(crate) const RESIZE_SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

thread_local! {
    /// The backdrops drawn, by size: only the sizes the panel lays out
    /// now ([`backdrop_sizes`]), so a resize leaves none behind.
    static BACKDROPS: std::cell::RefCell<
        std::collections::HashMap<usize, slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    > = Default::default();
}

/// The backdrop sizes the panel lays out now: the row's wheels, the
/// enlarged wheel, and the tint ring.
fn backdrop_sizes(app: &App) -> [usize; 3] {
    [
        wheel_px(app.get_grade_small_px(), WHEEL_SMALL),
        wheel_px(app.get_grade_big_px(), WHEEL_BIG),
        wheel_px(app.get_tint_ring_px(), RING),
    ]
}

/// A cached hue circle backdrop of `n` pixels across: Oklab's hues
/// around, chroma outward to the sliders' own, at one lightness, with
/// an anti-aliased outer edge and no marker baked in. The cache keeps
/// `n` and the sizes in `keep`, and drops the rest.
pub(crate) fn hue_circle_backdrop(n: usize, keep: &[usize]) -> slint::Image {
    BACKDROPS.with_borrow_mut(|map| {
        map.retain(|k, _| *k == n || keep.contains(k));
        let buf = map.entry(n).or_insert_with(|| render_hue_circle(n));
        slint::Image::from_rgba8(buf.clone())
    })
}

/// Rasterize the static Oklab hue circle backdrop (`n` pixels across).
/// `GREYCARD_UI_WHEEL=FILE` dumps the backdrop (without the marker)
/// once per newly rasterized size.
fn render_hue_circle(n: usize) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    let radius = n as f32 / 2.0 - 1.0;
    let center = (n as f32 - 1.0) / 2.0;
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(n as u32, n as u32);
    let px = buf.make_mut_slice();
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - center, center - y as f32);
            let d = (dx * dx + dy * dy).sqrt();
            let alpha = ((radius - d) + 0.5).clamp(0.0, 1.0);
            let chroma = CIRCLE_CHROMA * (d / radius).min(1.0);
            let (a, b) = if d > 0.0 {
                (chroma * dx / d, chroma * dy / d)
            } else {
                (0.0, 0.0)
            };
            let rgb =
                finish::oklab_to_srgb([CIRCLE_LIGHTNESS, a, b]).map(|v| (v * 255.0).round() as u8);
            px[y * n + x] = slint::Rgba8Pixel {
                r: rgb[0],
                g: rgb[1],
                b: rgb[2],
                a: (alpha * 255.0).round() as u8,
            };
        }
    }
    if let Some(path) = std::env::var_os("GREYCARD_UI_WHEEL")
        && let Some(img) = image::RgbaImage::from_raw(n as u32, n as u32, buf.as_bytes().to_vec())
        && let Err(e) = img.save(&path)
    {
        tracing::warn!("wheel {}: {e}", Path::new(&path).display());
    }
    buf
}

/// The panel's white balance: as shot, temperature, tint.
pub(crate) type WhiteKey = (bool, f32, f32);

/// The camera profile the panel's edit is converted through
/// ([`through`]): what its temperature and tint are read by, also
/// while the frame's Original shows.
pub(crate) fn white_profile(st: &mut State) -> Option<CameraProfile> {
    kept_profile(st, false)
}

/// The camera profile the picture on the GPU is drawn through: the
/// frame's Original's while that shows, else the edit's.
fn drawn_profile(st: &mut State) -> Option<CameraProfile> {
    kept_profile(st, true)
}

/// The edit's profile, or with `drawn` the Original's while it shows.
/// While the one named is being read off this thread, `None`, or with
/// `drawn` the last one in hand, which the draw may stand on and no
/// value may be made from.
///
/// Resolved once per choice and kept. The preview matrices were built
/// through whichever profile was in hand, so a change throws them
/// away; the picture on the GPU is left alone, since the develop that
/// follows the change replaces it and brings its own base.
fn kept_profile(st: &mut State, drawn: bool) -> Option<CameraProfile> {
    let camera = match crate::panel::original::shown(st).filter(|_| drawn) {
        Some(original) => &original.camera,
        None => &st.develop.edit.camera,
    };
    let had = st.develop.white_profile.as_ref();
    if had.is_none_or(|(had, _)| had != camera.profile.name()) {
        let choice = camera.profile.clone();
        let original = drawn && crate::panel::original::shown(st).is_some();
        let read = if original {
            original_profile(st, &choice)
        } else {
            edit_profile(st, &choice)
        };
        let Some(read) = read else {
            let stands = st.develop.white_profile.as_ref().filter(|_| drawn);
            return stands.map(|(_, p)| p.clone());
        };
        let profile = through(st, read);
        st.develop.white_profile = profile.map(|p| (choice.name().to_string(), p));
        st.develop.white_cache = None;
    }
    st.develop.white_profile.as_ref().map(|(_, p)| p.clone())
}

type Read = Option<std::sync::Arc<greycard_core::color::Profile>>;

/// The profile the edit's camera section names, or `None` while it is
/// being read (`by_name::profile`).
fn edit_profile(st: &mut State, choice: &greycard_edit::camera::ProfileChoice) -> Option<Read> {
    by_name::profile(st, |st| &mut st.develop.by_name.profile, choice)
}

/// [`edit_profile`] for the frame's Original.
pub(crate) fn original_profile(
    st: &mut State,
    choice: &greycard_edit::camera::ProfileChoice,
) -> Option<Read> {
    by_name::profile(st, |st| &mut st.develop.by_name.original_profile, choice)
}

/// Whether the profile the panel's values are read by is in hand: not
/// while it is being read. Of a picture, which has none, always.
pub(crate) fn profile_in_hand(st: &mut State) -> bool {
    if open_is_picture(st) {
        return true;
    }
    let choice = st.develop.edit.camera.profile.clone();
    let had = st.develop.white_profile.as_ref();
    had.is_some_and(|(had, _)| had == choice.name()) || edit_profile(st, &choice).is_some()
}

/// The profile the open frame is converted through: the DCP read, else
/// the file's own.
pub(crate) fn through(st: &State, read: Read) -> Option<CameraProfile> {
    read.map(|p| p.camera.clone())
        .or_else(|| st.develop.frame.as_ref().map(|(_, p)| (**p).clone()))
}

/// The working-space matrix that takes the image on the GPU from the
/// white balance it was developed at to the panel's: the panel's camera
/// to working matrix, the ratio of the gains, and the inverse of the
/// base's. Exact for the matrix and the gains; the demosaic and the
/// highlights saw the old gains, which is what the develop that follows
/// corrects.
pub(crate) fn preview_white(st: &mut State, panel: WhiteKey) -> Matrix3 {
    if open_is_picture(st) {
        return white_from(st, None, panel, st.develop.base_white);
    }
    // Before the cache: resolving the profile is what notices a change
    // of profile, and that empties the cache.
    let Some(profile) = drawn_profile(st) else {
        return IDENTITY;
    };
    if let Some((key, m)) = st.develop.white_cache
        && key == panel
    {
        return m;
    }
    let m = white_from(st, Some(profile), panel, st.develop.base_white);
    st.develop.white_cache = Some((panel, m));
    m
}

const IDENTITY: Matrix3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The matrix the viewport draws a develop through, made at the white
/// `base` and, a raw's, converted through `profile`, to show the white
/// `panel` names: the edit's develop's ([`preview_white`]), and the
/// Original's beside it (`beside`), one arithmetic for both, so where
/// the two are of one white the two matrices are one to the bit.
pub(crate) fn white_from(
    st: &State,
    profile: Option<CameraProfile>,
    panel: WhiteKey,
    base: Option<WhiteBase>,
) -> Matrix3 {
    // A converting Negative: the scan developed at As shot and the
    // panel's white balance is a stage on the positive, so the
    // preview is that stage's adaptation from the light the
    // positive stands at to the one the sliders name, as a
    // picture's is. The camera gains' matrix would preview a
    // white balance on the scan, backwards through the conversion.
    if !open_is_picture(st)
        && let Some(base) = base
        && base.picture.is_some()
        && let Some(own) = base.temp_tint
    {
        let shown = base.picture.map_or(own, |(_, light)| light);
        let light = match panel_white(panel, false) {
            WhiteBalance::Custom { temperature, tint } => greycard_core::TempTint {
                cct: temperature,
                duv: tint,
            },
            _ => own,
        };
        return greycard_edit::white::adaptation(shown, light).unwrap_or(IDENTITY);
    }
    // A picture, by its name: from the light it was developed at to
    // the one the sliders name, with no profile in it; nothing until
    // its own develop has said what that light was.
    if open_is_picture(st) {
        return base
            .and_then(|b| b.picture)
            .and_then(|(own, shown)| {
                greycard_edit::white::picture_light(&panel_white(panel, true), own)
                    .and_then(|light| greycard_edit::white::adaptation(shown, light))
            })
            .unwrap_or(IDENTITY);
    }
    let Some(profile) = profile else {
        return IDENTITY;
    };
    let (Some(base), Some((frame, _))) = (base, st.develop.frame.as_ref()) else {
        return IDENTITY;
    };
    let white = panel_white(panel, false);
    match resolve_white_balance(frame, &profile, white.white_point()) {
        // The arithmetic a mask's own white balance is made with too,
        // so the preview and a local cannot read one white two ways.
        // The matrix to a resolved white reads no temperature; the
        // base's stands in where it has none.
        Ok(wb) => match WhiteShift::from_parts(
            profile,
            base.gains,
            base.matrix,
            base.temp_tint.unwrap_or(wb.temp_tint),
        )
        .to(&wb)
        {
            Some(m) => m,
            None => {
                // Per frame while a slider moves; the decode warned
                // once about the file already.
                tracing::debug!("preview white balance: the base matrix has no inverse; identity");
                IDENTITY
            }
        },
        Err(e) => {
            tracing::debug!("preview white balance: {e}; identity");
            IDENTITY
        }
    }
}

/// What the masks' own white balances are made matrices from: the
/// white the picture on the GPU was developed at and the profile it
/// was resolved through. `None` for a picture that is not a raw.
///
/// A picture held up while the next frame's develop is on its way
/// keeps what its own masks were made from (`Develop::shown_white`):
/// the frame and its profile are the next one's by then, and its
/// masks would otherwise flash back to the global's white.
///
/// The white a mask's offset is from is the panel's, `panel`, not the
/// develop's: while the global's slider moves ahead of the develop, a
/// mask that follows it moves with the rest of the picture rather
/// than holding still until the develop lands. Once it lands the two
/// are one white.
pub(crate) fn local_white_shift(st: &mut State, panel: WhiteKey) -> Option<WhiteShift> {
    if st.develop.held.is_some() {
        return st.develop.shown_white.clone();
    }
    let global = global_white(st, panel, drawn_profile);
    // A converting raw Negative's positive stands at a white
    // stage's light, as a picture's does: its masks' white
    // balances are adaptations from the global light, not camera
    // gains on the scan.
    if !open_is_picture(st) && st.develop.base_white.is_some_and(|b| b.picture.is_some()) {
        let shift = global.map(WhiteShift::picture);
        st.develop.shown_white = shift.clone();
        return shift;
    }
    if open_is_picture(st) {
        let shift = picture_own(st).and(global).map(WhiteShift::picture);
        st.develop.shown_white = shift.clone();
        return shift;
    }
    let monochrome = st
        .develop
        .frame
        .as_ref()
        .is_some_and(|(f, _)| f.layout == greycard_core::raw::SensorLayout::Monochrome);
    let shift = match (drawn_profile(st), st.develop.base_white) {
        (_, Some(base)) if monochrome => base
            .temp_tint
            .map(|own| WhiteShift::neutral(global.unwrap_or(own))),
        (Some(profile), Some(base)) => base.temp_tint.map(|own| {
            WhiteShift::from_parts(profile, base.gains, base.matrix, global.unwrap_or(own))
        }),
        _ => None,
    };
    st.develop.shown_white = shift.clone();
    shift
}

/// The global white balance as a temperature and tint, As shot
/// resolved to the kelvin and Duv the camera's gains mean: where a
/// mask's own starts when it is turned on, so nothing jumps.
pub(crate) fn global_temp_tint(st: &mut State, panel: WhiteKey) -> Option<(f32, f32)> {
    global_white(st, panel, white_profile).map(|tt| (tt.cct as f32, tt.duv as f32))
}

/// [`global_temp_tint`] at full precision: As shot as the develop
/// resolves it, so a mask's offset at the develop's own white is from
/// that white to the last bit. A raw's As shot is read by the profile
/// `through` gives: the panel's, or the drawn picture's.
fn global_white(
    st: &mut State,
    panel: WhiteKey,
    through: fn(&mut State) -> Option<CameraProfile>,
) -> Option<greycard_core::TempTint> {
    if open_is_picture(st) {
        let own = picture_own(st)?;
        return greycard_edit::white::picture_light(&panel_white(panel, true), own);
    }
    let (as_shot, temperature, tint) = panel;
    if !as_shot {
        return Some(greycard_core::TempTint {
            cct: temperature as f64,
            duv: tint as f64,
        });
    }
    let profile = through(st)?;
    let (frame, _) = st.develop.frame.as_ref()?;
    greycard_core::color::as_shot_temp_tint(frame, &profile).ok()
}

/// The panel's mask white balance: on, the light its sliders name, or
/// with Follow global on the offset they name, the Temperature slider
/// then in mired; switched off, that kept; and off with none kept,
/// following the global.
pub(crate) fn panel_local_white(app: &App) -> LocalWhite {
    let (temperature, tint) = (
        app.get_local_temperature() as f64,
        app.get_local_tint() as f64,
    );
    match (
        app.get_local_wb_on(),
        app.get_local_wb_kept(),
        app.get_local_wb_relative(),
    ) {
        (true, _, false) => LocalWhite::Absolute { temperature, tint },
        (true, _, true) => LocalWhite::Relative {
            mired: temperature,
            tint,
        },
        (false, true, false) => LocalWhite::Kept { temperature, tint },
        (false, true, true) => LocalWhite::KeptRelative {
            mired: temperature,
            tint,
        },
        (false, false, _) => LocalWhite::Off,
    }
}

/// The panel's global white as the temperature and tint a mask's
/// offset is from.
fn panel_global(st: &mut State, app: &App) -> Option<greycard_core::TempTint> {
    let key = (app.get_as_shot(), app.get_temperature(), app.get_tint());
    global_white(st, key, white_profile)
}

/// A mask's sliders at the global's white: its temperature and tint
/// held to their range, or as an offset, none. None without a global
/// to read (a raw whose As shot is not yet known).
fn at_global(st: &mut State, app: &App) -> Option<(f32, f32)> {
    if app.get_local_wb_relative() {
        return Some((0.0, 0.0));
    }
    let key = (app.get_as_shot(), app.get_temperature(), app.get_tint());
    global_temp_tint(st, key)
        .map(|(temperature, tint)| (temperature.clamp(2000.0, 12000.0), tint.clamp(-0.05, 0.05)))
}

/// Where a mask's sliders start that hold no light of their own:
/// [`at_global`], or where they stand without a global.
fn start_at_global(st: &mut State, app: &App) {
    // A picture's mask names no light: its white is an offset from the
    // picture's, and Follow global is not offered.
    if app.get_picture_open() {
        app.set_local_wb_relative(true);
    }
    if let Some((temperature, tint)) = at_global(st, app) {
        app.set_local_temperature(temperature);
        app.set_local_tint(tint);
    }
}

/// The light a Neutral pick names for a mask, as the panel stores it:
/// the light, or with Follow global on, the light less the global's.
pub(crate) fn local_from_light(
    st: &mut State,
    app: &App,
    light: greycard_core::TempTint,
) -> Option<(f32, f32)> {
    let named = LocalWhite::Absolute {
        temperature: light.cct,
        tint: light.duv,
    };
    // Held to the range first, so the offset is from the light the
    // sliders would show, not from one past it.
    let named = named.clamped();
    let stored = if app.get_local_wb_relative() {
        named.to_relative(panel_global(st, app)?)
    } else {
        named
    };
    match stored.clamped() {
        LocalWhite::Absolute { temperature, tint }
        | LocalWhite::Relative {
            mired: temperature,
            tint,
        } => Some((temperature as f32, tint as f32)),
        _ => None,
    }
}

/// The sliders' temperature and tint once `which` ("temperature" or
/// "tint") is put back to `home`'s, the other kept; none for a name
/// that is neither. The global's home is the camera's white, a mask's
/// the global's.
pub(crate) fn slider_reset(panel: (f32, f32), home: (f32, f32), which: &str) -> Option<(f32, f32)> {
    match which {
        "temperature" => Some((home.0, panel.1)),
        "tint" => Some((panel.0, home.1)),
        _ => None,
    }
}

/// The panel's global white balance. On a `picture` the sliders are an
/// offset from its own white, mired and Duv, and none is As shot.
pub(crate) fn panel_white((as_shot, temperature, tint): WhiteKey, picture: bool) -> WhiteBalance {
    if as_shot {
        WhiteBalance::AsShot
    } else if picture {
        WhiteBalance::offset_of(temperature as f64, tint as f64)
    } else {
        WhiteBalance::Custom {
            temperature: temperature as f64,
            tint: tint as f64,
        }
    }
}

/// Whether the open file is a picture that is not a raw, by its name:
/// known the moment it is chosen, where what its decode says lands
/// later.
pub(crate) fn open_is_picture(st: &State) -> bool {
    st.current
        .and_then(|c| st.path_at(c))
        .is_some_and(|p| greycard_core::picture::is_picture_path(p))
}

/// Whether the open file is a monochrome sensor's, as far as the
/// session knows: its decode said so, now or on an earlier open. One
/// not yet decoded is taken for a color frame until its decode lands.
pub(crate) fn open_is_monochrome(st: &State) -> bool {
    st.current
        .and_then(|c| st.path_at(c))
        .is_some_and(|p| st.develop.monochromes.contains(p))
}

/// The open frame decoded (`st.develop.frame`): whether it is a
/// monochrome sensor's, kept for the session and put on the panel,
/// where the white balance rests on one (the window puts the white's
/// dropper down as it does). The edit's white is left as it is.
pub(crate) fn learn_monochrome(st: &mut State, app: &App) {
    let monochrome = st
        .develop
        .frame
        .as_ref()
        .is_some_and(|(f, _)| f.layout == greycard_core::raw::SensorLayout::Monochrome);
    if let Some(path) = st.current.and_then(|c| st.path_at(c)).cloned() {
        if monochrome {
            st.develop.monochromes.insert(path);
        } else {
            st.develop.monochromes.remove(&path);
        }
    }
    app.set_monochrome_open(monochrome);
}

/// Whether a change to the white is refused: on a monochrome frame no
/// white tints the picture, and the edit keeps the one it holds. One
/// that reached the panel anyway is taken back, the edit's whites shown
/// again, so nothing reads it into the edit.
pub(crate) fn white_refused(st: &State, app: &App) -> bool {
    if !app.get_monochrome_open() {
        return false;
    }
    let edit = &st.develop.edit;
    crate::panel::edit::show_white(st, edit, app);
    if st.develop.target.is_some() {
        let local = edit.target_look(st.develop.target).white_balance;
        crate::panel::edit::show_local_white(local, app);
    }
    true
}

/// The open picture's own white, the one its offset is from, once its
/// develop has said it; none for a raw.
pub(crate) fn picture_own(st: &State) -> Option<greycard_core::TempTint> {
    if !open_is_picture(st) {
        return None;
    }
    st.develop
        .base_white
        .and_then(|b| b.picture)
        .map(|(own, _)| own)
}

/// As shot's switch, the panel already showing where it went: on, the
/// sliders' custom white remembered for the open frame and the camera's
/// put on them; off, the remembered white given back, if it is this
/// frame's. A raw's camera white is a kelvin and Duv, a picture's the
/// offset of none; the rule is one.
fn as_shot_switched(st: &mut State, app: &App) {
    let key = st.current.and_then(|c| st.key_of(c));
    if app.get_as_shot() {
        st.develop.before_as_shot = key.map(|k| (k, (app.get_temperature(), app.get_tint())));
        if let Some((temperature, tint)) = st.develop.as_shot_white {
            app.set_temperature(temperature);
            app.set_tint(tint);
        }
    } else if let Some((owner, (temperature, tint))) = st.develop.before_as_shot.take()
        && key.as_ref() == Some(&owner)
    {
        app.set_temperature(temperature);
        app.set_tint(tint);
    }
}

/// The white As shot replaced, forgotten: the white was set some other
/// way (a slider, Auto, the Neutral dropper, an undo or redo, a reset, a
/// preset, a paste or a sync), so switching As shot off has nothing to
/// give back. Another frame opened forgets it too.
pub(crate) fn forget_before_as_shot(st: &mut State) {
    st.develop.before_as_shot = None;
}

/// The white balance presets on Auto's menu, in its order, for a camera
/// whose file carries none of its own ([`camera_preset`]): the key the
/// menu passes back (its English words; the menu shows them
/// translated) and the light it names in the global sliders' own
/// terms, kelvin and Duv, the scale As shot reads a camera's gains
/// into. The daylights are the CIE D-series at those temperatures,
/// which sit about 0.003 above the Planckian locus; Tungsten is CIE
/// illuminant A (2856 K, on the locus); Fluorescent and Flash are
/// Adobe's presets, whose tint of +21 is 0.007 at the DNG SDK's 3000
/// tint units a unit of uv, and whose +10 on the daylights is the
/// same 0.003 the D-series has.
pub(crate) const WHITE_PRESETS: [(&str, f32, f32); 6] = [
    ("Daylight", 5500.0, 0.003),
    ("Cloudy", 6500.0, 0.003),
    ("Shade", 7500.0, 0.003),
    ("Tungsten", 2850.0, 0.0),
    ("Fluorescent", 3800.0, 0.007),
    ("Flash", 5500.0, 0.0),
];

/// A preset's temperature and tint, by its key: the open camera's own
/// where its file carries them ([`camera_preset`]), else the light of
/// [`WHITE_PRESETS`]. `None` for a key that is no preset; `Waiting`
/// while the camera's may be on the way, so a pick never lands on the
/// one light or the other by how soon it was made.
pub(crate) fn white_preset(st: &mut State, key: &str) -> Option<Result<(f32, f32), NeutralMiss>> {
    let &(_, temperature, tint) = WHITE_PRESETS.iter().find(|(k, ..)| *k == key)?;
    Some(camera_preset(st, key).map(|own| own.unwrap_or((temperature, tint))))
}

/// The open frame's camera's own light for a preset, from the gains its
/// maker note keeps for it, read through the profile the edit is
/// converted through, as the Neutral dropper reads its own: the develop
/// then multiplies by the camera's gains. `None` where the file carries
/// none.
fn camera_preset(st: &mut State, key: &str) -> Result<Option<(f32, f32)>, NeutralMiss> {
    // Until its decode lands the frame in hand is the last one's.
    if st.develop.as_shot_white.is_none() {
        let may = st
            .current
            .and_then(|c| st.path_at(c))
            .is_some_and(|p| greycard_core::decode::may_have_camera_whites(p));
        return if may {
            Err(NeutralMiss::Waiting)
        } else {
            Ok(None)
        };
    }
    let own = st.develop.frame.as_ref().and_then(|(frame, _)| {
        let whites = &frame.shot.camera_whites;
        match key {
            "Daylight" => whites.daylight,
            "Cloudy" => whites.cloudy,
            "Shade" => whites.shade,
            "Tungsten" => whites.tungsten,
            "Fluorescent" => whites.fluorescent,
            "Flash" => whites.flash,
            _ => None,
        }
    });
    let Some(gains) = own else {
        return Ok(None);
    };
    if !profile_in_hand(st) {
        return Err(NeutralMiss::Waiting);
    }
    let profile = white_profile(st).ok_or(NeutralMiss::NoProfile)?;
    match greycard_core::color::temp_tint_of_gains(&profile, gains) {
        Ok(light) => {
            let (cct, duv) = (light.cct as f32, light.duv as f32);
            tracing::debug!("white balance: the camera's own {key}, {cct:.0} K, Duv {duv:+.4}");
            Ok(Some((cct.clamp(2000.0, 12000.0), duv.clamp(-0.05, 0.05))))
        }
        Err(e) => {
            tracing::warn!("white balance: the camera's own {key}: {e}; the fixed light instead");
            Ok(None)
        }
    }
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, _worker: &Rc<Worker>) {
    // As shot switched on the panel: on, the custom white it replaces
    // is remembered and the sliders show the camera's white again; off,
    // the remembered white comes back, or with none the sliders stay
    // at the camera's. Either way the picture develops as a slider's
    // move does, one step. Moving a slider turns it off on the panel's
    // side, in the same change, so the move is one step, and gives
    // nothing back (`forget_before_as_shot`).
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_as_shot_toggled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if white_refused(&state.borrow(), &app) {
                return;
            }
            as_shot_switched(&mut state.borrow_mut(), &app);
            app.invoke_develop_changed();
        });
    }
    // A preset from Auto's menu: the sliders at the light it names
    // and As shot off, in one change, so it is one step, as Auto's is.
    // A raw's only: a picture's sliders are an offset from its own
    // white, which no preset's light is read against.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_wb_preset(move |key| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if app.get_picture_open() || white_refused(&state.borrow(), &app) {
                return;
            }
            let light = white_preset(&mut state.borrow_mut(), key.as_str());
            let (temperature, tint) = match light {
                Some(Ok(light)) => light,
                Some(Err(miss)) => {
                    app.set_status(miss.said(false).into());
                    return;
                }
                None => {
                    tracing::warn!("white balance: no preset {key:?}");
                    return;
                }
            };
            app.set_as_shot(false);
            app.set_temperature(temperature);
            app.set_tint(tint);
            app.invoke_stop_placing();
            app.invoke_develop_changed();
        });
    }
    // A double-click on Temperature or Tint: that slider alone back
    // to the camera's value, the other left where it stands, and
    // nothing else: As shot is left as it is, off after a move, even
    // when both sliders then stand at the camera's values. Turning As
    // shot on is what puts both back. One step, as a move is.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_wb_slider_reset(move |which| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if white_refused(&state.borrow(), &app) {
                return;
            }
            let Some(camera) = state.borrow().develop.as_shot_white else {
                return;
            };
            let panel = (app.get_temperature(), app.get_tint());
            let Some((temperature, tint)) = slider_reset(panel, camera, which.as_str()) else {
                return;
            };
            app.set_temperature(temperature);
            app.set_tint(tint);
            app.invoke_develop_changed();
        });
    }
    // A mask's own white balance switched. Off, the sliders keep the
    // light they name, as every switched-off section keeps its values,
    // so the switch compares the two. On, that light comes back; with
    // none kept (a mask new) it starts where the global
    // stands, As shot read as the kelvin and Duv it means, so the
    // picture under the mask holds still until a slider moves.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_local_wb_toggled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if white_refused(&state.borrow(), &app) {
                return;
            }
            if app.get_local_wb_on() {
                // Where it starts is read by the profile: not before that
                // is in.
                if !app.get_local_wb_kept() && !profile_in_hand(&mut state.borrow_mut()) {
                    app.set_local_wb_on(false);
                    let miss = NeutralMiss::Waiting;
                    app.set_status(miss.said(false).into());
                    return;
                }
                if !app.get_local_wb_kept() {
                    start_at_global(&mut state.borrow_mut(), &app);
                }
                app.set_local_wb_kept(true);
            }
            app.invoke_view_changed();
        });
    }
    // A double-click on a mask's Temperature or Tint: that slider
    // alone back to where the global's white puts it (`at_global`):
    // the global's own value as a light, none as an offset. The other
    // slider, the switch, and Follow global are left as they are. One
    // step, as a move is. Switched off, the sliders take no hand, so
    // nothing; without a global to read, nothing, as a switch on with
    // none leaves them where they stand.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_local_wb_slider_reset(move |which| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if white_refused(&state.borrow(), &app) || !app.get_local_wb_on() {
                return;
            }
            let Some(global) = at_global(&mut state.borrow_mut(), &app) else {
                return;
            };
            let panel = (app.get_local_temperature(), app.get_local_tint());
            let Some((temperature, tint)) = slider_reset(panel, global, which.as_str()) else {
                return;
            };
            app.set_local_temperature(temperature);
            app.set_local_tint(tint);
            app.invoke_view_changed();
        });
    }
    // Follow global switched: the sliders' numbers change meaning, so
    // they are turned into the other at the global's white as it
    // stands, the offset from it or the light it makes, and the
    // picture under the mask holds still. Without a global to take
    // them from (not a raw), the switch goes back.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_local_wb_relative_toggled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if white_refused(&state.borrow(), &app) {
                return;
            }
            let relative = app.get_local_wb_relative();
            let Some(global) = panel_global(&mut state.borrow_mut(), &app) else {
                app.set_local_wb_relative(!relative);
                return;
            };
            let (temperature, tint) = (
                app.get_local_temperature() as f64,
                app.get_local_tint() as f64,
            );
            let moved = if relative {
                LocalWhite::Absolute { temperature, tint }.to_relative(global)
            } else {
                LocalWhite::Relative {
                    mired: temperature,
                    tint,
                }
                .to_absolute(global)
            };
            if let LocalWhite::Absolute { temperature, tint }
            | LocalWhite::Relative {
                mired: temperature,
                tint,
            } = moved.clamped()
            {
                app.set_local_temperature(temperature as f32);
                app.set_local_tint(tint as f32);
            }
            app.invoke_view_changed();
        });
    }
    // The color mixer: the sliders show the chosen band; a change on
    // them goes into that band's place in the arrays.
    {
        let app_weak = app.as_weak();
        app.on_mixer_band_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                show_mixer_band(&app);
            }
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_mixer_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            store_mixer_band(&app);
            app.invoke_view_changed();
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_mixer_reset(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let zero = [0.0; BANDS];
            app.set_mixer_hues(band_model(&zero));
            app.set_mixer_saturations(band_model(&zero));
            app.set_mixer_luminances(band_model(&zero));
            show_mixer_band(&app);
            app.invoke_view_changed();
        });
    }
    // Black and white: the swatch picks the band, the slider is that
    // band's weight, and a filter lays a whole set of weights over
    // them.
    {
        let app_weak = app.as_weak();
        app.on_bw_band_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                show_bw_band(&app);
            }
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_bw_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut weights = band_values(app.get_bw_weights());
            let band = (app.get_bw_band().max(0) as usize).min(BANDS - 1);
            weights[band] = app.get_bw_weight();
            app.set_bw_weights(band_model(&weights));
            show_bw_band(&app);
            app.invoke_view_changed();
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_bw_filter_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let filter = greycard_edit::bw::Filter::from_name(app.get_bw_filter().as_str())
                .unwrap_or(greycard_edit::bw::Filter::None);
            app.set_bw_weights(band_model(&filter.weights()));
            // A filter is a choice of conversion, so it turns the
            // section on rather than sitting there doing nothing.
            app.set_bw_enabled(true);
            show_bw_band(&app);
            app.invoke_view_changed();
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_bw_reset(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.set_bw_weights(band_model(&[0.0; BANDS]));
            app.set_bw_strength(1.0);
            show_bw_band(&app);
            app.invoke_view_changed();
        });
    }
    // Color grading: the sliders act on the chosen wheel. A press or
    // a drag in a wheel chooses it and sets its hue and strength from
    // the pointer; release records the edit. The press takes the
    // wheel in hand. Shift keeps the wheel's hue and Ctrl its
    // strength for as long as either is held, taken up or let go of
    // at the press, at a move, or at the key itself (`grade-keys`).
    // One drag at a time, the grading's or the tint's.
    let drag: Rc<std::cell::Cell<Option<WheelDrag>>> = Rc::default();
    // The hues before each of the last two presses in a wheel, the
    // older first: a double click's own two, which it undoes.
    let pressed: Rc<std::cell::Cell<[Option<[f32; 3]>; 2]>> = Rc::default();
    {
        let (state, app_weak, drag) = (state.clone(), app.as_weak(), drag.clone());
        let pressed = pressed.clone();
        app.on_grade_press(move |i, x, y, shift, control| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let w = (i.max(0) as usize).min(2) as i32;
            let mut d = WheelDrag::press(w, Hold::of(shift, control), hand_values(&app, w), (x, y));
            take_wheel(&mut state.borrow_mut(), &app, w);
            pressed.set([pressed.get()[1], Some(read_grading(&app).hues())]);
            drag_to(&app, &mut d, (x, y));
            drag.set(Some(d));
        });
    }
    {
        let (app_weak, drag) = (app.as_weak(), drag.clone());
        app.on_grade_move(move |i, x, y, shift, control| {
            if let Some(app) = app_weak.upgrade() {
                let i = (i.max(0) as usize).min(2) as i32;
                drag_moved(&app, &drag, i, (x, y), Hold::of(shift, control));
            }
        });
    }
    {
        let (app_weak, drag) = (app.as_weak(), drag.clone());
        app.on_grade_keys(move |i, shift, control| {
            if let Some(app) = app_weak.upgrade() {
                let i = (i.max(0) as usize).min(2) as i32;
                drag_keys(&app, &drag, i, Hold::of(shift, control));
            }
        });
    }
    // A wheel's name: enlarging or shrinking it chooses it too, and
    // moves nothing in it, since nothing in it was touched.
    {
        let app_weak = app.as_weak();
        app.on_grade_chose(move |i| {
            if let Some(app) = app_weak.upgrade() {
                choose_grade_range(&app, (i.max(0) as usize).min(2));
            }
        });
    }
    {
        let (app_weak, drag) = (app.as_weak(), drag.clone());
        app.on_grade_release(move || {
            if let Some(app) = app_weak.upgrade() {
                drag_released(&app, &drag);
                app.invoke_view_changed();
            }
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_grade_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let range = range_of(app.get_grade_range());
            change_wheels(&app, |g| {
                g.turn(range, app.get_grade_hue().rem_euclid(360.0));
                g.wheel_mut(range).saturation = app.get_grade_saturation().clamp(0.0, 1.0);
            });
            draw_wheels(&app);
            app.invoke_view_changed();
        });
    }
    // A wheel put back to nothing. In a harmony that is its strength
    // alone, and the hues are put back to what they were before the
    // double click's first press, which turned every linked wheel to
    // the pointer.
    {
        let (app_weak, pressed) = (app.as_weak(), pressed.clone());
        app.on_grade_double(move |i| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let range = range_of(i);
            let before = pressed.take()[0];
            change_wheels(&app, |g| {
                if g.harmony.is_some_and(|h| h.links(range))
                    && let Some(hues) = before
                {
                    for r in Range::ALL {
                        g.wheel_mut(r).hue = hues[r.index()];
                    }
                }
                g.clear(range);
            });
            choose_grade_range(&app, range.index());
            app.invoke_view_changed();
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_grade_reset(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            // All of it but the section's switch.
            show_grading(
                &app,
                &Grading {
                    enabled: app.get_grading_enabled(),
                    ..Grading::default()
                },
            );
            app.invoke_view_changed();
        });
    }
    // The harmony: a rule chosen links the wheels from the one the
    // sliders act on, the anchor until a rule is chosen again.
    {
        let app_weak = app.as_weak();
        app.on_grade_rule(move |name| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let anchor = range_of(app.get_grade_range());
            change_wheels(&app, |g| g.harmonize(Rule::from_name(&name), anchor));
            show_grade_range(&app);
            draw_wheels(&app);
            app.invoke_view_changed();
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_grade_swap(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            change_wheels(&app, Grading::swap);
            show_grade_range(&app);
            draw_wheels(&app);
            app.invoke_view_changed();
        });
    }
    // A drag of the panel's edge reports a new width at every pixel:
    // the backdrops are redrawn once the width has stood still for
    // `RESIZE_SETTLE`, the last ones shown scaled meanwhile.
    {
        let app_weak = app.as_weak();
        let settle = slint::Timer::default();
        app.on_wheel_resized(move || {
            let app_weak = app_weak.clone();
            settle.start(slint::TimerMode::SingleShot, RESIZE_SETTLE, move || {
                let Some(app) = app_weak.upgrade() else {
                    return;
                };
                if app.get_grade_images().row_count() > 0 {
                    draw_wheels(&app);
                }
                if app.get_tint_image().size().width > 0 {
                    show_tint(&app);
                }
            });
        });
    }
    // The tint: a hue and an amount, off at nothing, the last thing
    // the Oklab pass does. The swatch follows the sliders.
    {
        let app_weak = app.as_weak();
        app.on_tint_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            show_tint(&app);
            app.invoke_view_changed();
        });
    }
    // The ring: angle is the hue, distance from the center is the
    // amount, and a drag says both at once. The picture follows the
    // pointer; release is the one history entry the drag leaves, as
    // a grading wheel's is. A double click is Reset: off.
    // Shift and Ctrl hold the hue or the amount as the wheels' do.
    {
        let (state, app_weak, drag) = (state.clone(), app.as_weak(), drag.clone());
        app.on_tint_press(move |x, y, shift, control| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut d = WheelDrag::press(
                TINT_HAND,
                Hold::of(shift, control),
                hand_values(&app, TINT_HAND),
                (x, y),
            );
            take_wheel(&mut state.borrow_mut(), &app, TINT_HAND);
            drag_to(&app, &mut d, (x, y));
            drag.set(Some(d));
        });
    }
    {
        let (app_weak, drag) = (app.as_weak(), drag.clone());
        app.on_tint_move(move |x, y, shift, control| {
            if let Some(app) = app_weak.upgrade() {
                drag_moved(&app, &drag, TINT_HAND, (x, y), Hold::of(shift, control));
            }
        });
    }
    {
        let (app_weak, drag) = (app.as_weak(), drag.clone());
        app.on_tint_keys(move |shift, control| {
            if let Some(app) = app_weak.upgrade() {
                drag_keys(&app, &drag, TINT_HAND, Hold::of(shift, control));
            }
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_tint_release(move || {
            if let Some(app) = app_weak.upgrade() {
                drag_released(&app, &drag);
                app.invoke_view_changed();
            }
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_tint_reset(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.set_tint_hue(0.0);
            app.set_tint_amount(0.0);
            show_tint(&app);
            app.invoke_view_changed();
        });
    }
}

#[cfg(test)]
mod tests;
