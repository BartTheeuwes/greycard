use std::path::Path;
use std::rc::Rc;

use greycard_edit::Edit;
use greycard_edit::curve::{self, Channel, Curves, Parametric, Point};
use greycard_viewport::render::Tap;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::worker::Worker;
use crate::{App, Shared, State, finish};

pub(crate) fn current_channel(app: &App) -> Channel {
    Channel::from_name(app.get_curve_channel().as_str()).unwrap_or(Channel::Rgb)
}

/// The CURVES section's mode that shows the parametric curve; the
/// other is "Point".
pub(crate) const PARAMETRIC: &str = "Parametric";

pub(crate) fn parametric_mode(app: &App) -> bool {
    app.get_curve_mode().as_str() == PARAMETRIC
}

/// `edit` without the CURVES section, the global look's and every
/// mask's.
fn without_curves(mut edit: Edit) -> Edit {
    edit.curves = Curves::default();
    for a in &mut edit.adjustments {
        a.look.curves = Curves::default();
    }
    edit
}

/// The curve's dropper, if it is in hand, stays there over `edit`, the
/// panel's: the rest of it kept to tell when another section moves.
pub(crate) fn dropper_over(st: &State, app: &App, edit: &Edit, target: Option<usize>) {
    if app.get_picking() == "Curve" {
        let edit = crate::panel::edit::read_edit(app, edit, target);
        *st.develop.curve_rest.borrow_mut() = Some(without_curves(edit));
    }
}

/// The curve's dropper put down if a control outside its section has
/// moved the panel's edit, now `panel`, since it was taken: it stays in
/// hand from pick to pick, and the next click on the picture would add
/// a point nobody meant (issue 938).
pub(crate) fn keep_dropper(st: &mut State, app: &App, panel: &Edit) {
    if app.get_picking() == "Curve"
        && st.develop.curve_rest.borrow().as_ref() != Some(&without_curves(panel.clone()))
    {
        put_dropper_down(st, app);
    }
}

/// The curve's dropper put down, if it is in hand.
pub(crate) fn put_dropper_down(st: &mut State, app: &App) {
    if app.get_picking() == "Curve" {
        // The curve's owes no develop.
        let _ = crate::panel::viewport::dropper_down(st, app);
        *st.develop.curve_rest.borrow_mut() = None;
    }
}

/// The panel's parametric curve.
pub(crate) fn panel_parametric(app: &App) -> Parametric {
    let splits: Vec<f32> = app.get_para_splits().iter().collect();
    let mut p = Parametric {
        highlights: app.get_para_highlights(),
        lights: app.get_para_lights(),
        darks: app.get_para_darks(),
        shadows: app.get_para_shadows(),
        ..Default::default()
    };
    if let Ok(s) = <[f32; 3]>::try_from(splits) {
        p.splits = s;
    }
    p.splits = p.ordered_splits();
    p
}

pub(crate) fn set_panel_parametric(app: &App, p: &Parametric) {
    app.set_para_highlights(p.highlights);
    app.set_para_lights(p.lights);
    app.set_para_darks(p.darks);
    app.set_para_shadows(p.shadows);
    app.set_para_splits(ModelRc::new(VecModel::from(p.ordered_splits().to_vec())));
}

/// The panel's points for a channel.
pub(crate) fn curve_points(app: &App, channel: Channel) -> Vec<Point> {
    let flat: Vec<f32> = match channel {
        Channel::Rgb => app.get_curve_rgb().iter().collect(),
        Channel::Red => app.get_curve_red().iter().collect(),
        Channel::Green => app.get_curve_green().iter().collect(),
        Channel::Blue => app.get_curve_blue().iter().collect(),
        Channel::RedGreen => app.get_curve_red_green().iter().collect(),
        Channel::BlueYellow => app.get_curve_blue_yellow().iter().collect(),
    };
    let points: Vec<Point> = flat.as_chunks::<2>().0.to_vec();
    if points.len() < 2 {
        channel.identity()
    } else {
        points
    }
}

/// `points` as the panel holds them: in order of In, so the first is
/// the black point and the last the white, whatever order a sidecar
/// wrote them in; fewer than two, the channel's line that does
/// nothing, as the spline takes them.
pub(crate) fn shown_points(channel: Channel, points: &[Point]) -> Vec<Point> {
    if points.len() < 2 {
        return channel.identity();
    }
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    sorted
}

/// A channel's points read off the panel, or `was` itself when they
/// are only `was` as the panel shows it: a sidecar's points out of
/// order are put in order on the way in, and that alone is no edit.
pub(crate) fn unless_unmoved(channel: Channel, read: Vec<Point>, was: &[Point]) -> Vec<Point> {
    if read == shown_points(channel, was) {
        was.to_vec()
    } else {
        read
    }
}

/// Put `points` on the panel for `channel`, in order of In.
pub(crate) fn set_curve_points(app: &App, channel: Channel, points: &[Point]) {
    let flat: Vec<f32> = shown_points(channel, points)
        .iter()
        .flat_map(|p| [p[0], p[1]])
        .collect();
    let model = ModelRc::new(VecModel::from(flat));
    match channel {
        Channel::Rgb => app.set_curve_rgb(model),
        Channel::Red => app.set_curve_red(model),
        Channel::Green => app.set_curve_green(model),
        Channel::Blue => app.set_curve_blue(model),
        Channel::RedGreen => app.set_curve_red_green(model),
        Channel::BlueYellow => app.set_curve_blue_yellow(model),
    }
    // `curve_points` reads a channel with no points as its identity.
    // In the order of the panel's channel row, which is `Channel::ALL`'s.
    let edited: Vec<bool> = Channel::ALL
        .into_iter()
        .map(|ch| curve_points(app, ch) != ch.identity())
        .collect();
    // Only on a change: this runs at every move of a drag.
    if app
        .get_channel_curves_edited()
        .iter()
        .ne(edited.iter().copied())
    {
        app.set_channel_curves_edited(ModelRc::new(VecModel::from(edited)));
    }
}

/// Where point `i` of `points` goes when moved to (x, y): every
/// point keeps its order with a gap to its neighbors' In, the ends
/// sliding along their edges, the black point from 0 and the white
/// point to 1, everything past an end taking its Out; Out stays
/// within 0 to 1. A drag and a typed In or Out both land through
/// this.
pub(crate) fn moved_point(points: &[Point], i: usize, x: f32, y: f32) -> Point {
    let last = points.len().saturating_sub(1);
    let lo = if i == 0 {
        0.0
    } else {
        (points[i - 1][0] + curve::MIN_GAP).min(1.0)
    };
    let hi = if i >= last {
        1.0
    } else {
        (points[i + 1][0] - curve::MIN_GAP).max(lo)
    };
    [x.clamp(lo, hi), y.clamp(0.0, 1.0)]
}

/// The point the curve dropper takes for a picked tone `value`, added
/// to `points` (in order of In) when none is near: a tone past an end
/// slid in is that end's, the curve there being its Out; else the
/// nearest point within twice the gap; else a new one on the curve as
/// it is, so the picture holds still until the drag.
pub(crate) fn picked_point(points: &mut Vec<Point>, value: f32) -> usize {
    let last = points.len() - 1;
    if value <= points[0][0] {
        return 0;
    }
    if value >= points[last][0] {
        return last;
    }
    let near = points
        .iter()
        .enumerate()
        .map(|(i, p)| (i, (p[0] - value).abs()))
        .filter(|(_, d)| *d < curve::MIN_GAP * 2.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    near.unwrap_or_else(|| {
        let at = points.partition_point(|p| p[0] < value);
        points.insert(at, [value, curve::evaluate(points, value)]);
        at
    })
}

/// The selected point, if there is one and the current channel has it.
pub(crate) fn selected_point(app: &App) -> Option<usize> {
    let i = usize::try_from(app.get_curve_selected()).ok()?;
    (i < curve_points(app, current_channel(app)).len()).then_some(i)
}

/// The point curve's units in the In and Out fields: 0 to 255.
pub(crate) const FIELD_SCALE: f32 = 255.0;

/// Make `index` the selected point, or none, and show its In and Out.
pub(crate) fn select_point(app: &App, index: Option<usize>) {
    app.set_curve_selected(index.map_or(-1, |i| i as i32));
    show_selected(app);
}

/// The In and Out fields for the selected point, which a move or a
/// typed number has just changed; a selection the channel no longer
/// has is let go.
pub(crate) fn show_selected(app: &App) {
    let points = curve_points(app, current_channel(app));
    match selected_point(app).map(|i| points[i]) {
        Some([x, y]) => {
            app.set_curve_point_in(format!("{}", (x * FIELD_SCALE).round()).into());
            app.set_curve_point_out(format!("{}", (y * FIELD_SCALE).round()).into());
        }
        None => {
            app.set_curve_selected(-1);
            app.set_curve_point_in("".into());
            app.set_curve_point_out("".into());
        }
    }
}

/// The panel's curves for the look it edits, as far as the curve
/// editor's histogram needs them: the switch, the parametric curve,
/// and the tone curves.
pub(crate) fn panel_curves(app: &App) -> Curves {
    let mut curves = Curves {
        enabled: app.get_curves_enabled(),
        parametric: panel_parametric(app),
        ..Curves::default()
    };
    for channel in [Channel::Rgb, Channel::Red, Channel::Green, Channel::Blue] {
        *curves.channel_mut(channel) = curve_points(app, channel);
    }
    curves
}

/// Whether the curve editor is on the panel: the panel up, on a tab
/// that has the CURVES section (Develop, or Masks with a mask
/// chosen), and the section open. Its histogram is taken only then.
pub(crate) fn curves_shown(app: &App) -> bool {
    let tab_has_it = match app.get_shown_tab().as_str() {
        "Develop" => true,
        "Masks" => app.get_target() > 0,
        _ => false,
    };
    tab_has_it && !app.get_collapsed_curves() && !app.get_right_hidden()
}

/// Where in the look the curve editor's histogram is taken for the
/// curve shown: a color curve's past every point curve, the masks'
/// and the global look's; a mask's point curves' before every curve;
/// the global look's past the masks' own.
pub(crate) fn histogram_tap(app: &App, target: Option<usize>) -> Tap {
    if shown_curve(app).is_some_and(|c| c.is_color()) {
        Tap::AfterCurves
    } else if target.is_some() {
        Tap::BeforeCurves
    } else {
        Tap::BeforeGlobalCurves
    }
}

/// The histogram the editor draws behind its curve: the last one read
/// (`develop.bins`), only when it was taken at the tap the curve shown
/// reads ([`histogram_tap`]) and weighed as it is now ([`weighed_by`]).
/// Another tap's is another curve's input, the global editor's behind
/// a mask's, or a point curve's behind a color curve's; another
/// weighing's is another mask's, or a mask's behind the whole frame's;
/// neither is drawn. The one rule for every draw of the editor and the
/// frame loop's.
pub(crate) fn backdrop<'a>(app: &App, develop: &'a crate::owners::Develop) -> Option<&'a [u32]> {
    develop
        .bins
        .as_ref()
        .filter(|(tap, weigh_by, _)| {
            *tap == histogram_tap(app, develop.target) && *weigh_by == weighed_by(app, develop)
        })
        .map(|(_, _, bins)| bins.as_slice())
}

/// The mask the editor's histogram is weighed by, as the frame loop
/// weighs the analyses: the one chosen, when the Mask toggle asks
/// and its mask has something live in it.
fn weighed_by(app: &App, develop: &crate::owners::Develop) -> Option<usize> {
    develop
        .target
        .filter(|&k| {
            k < finish::MAX_LOCALS
                && develop
                    .edit
                    .adjustments
                    .get(k)
                    .is_some_and(|a| !a.mask.is_empty())
        })
        .filter(|_| app.get_scope_selection())
}

/// The curve the editor shows: `None` for the parametric curve, else
/// the point curve's channel.
pub(crate) fn shown_curve(app: &App) -> Option<Channel> {
    (!parametric_mode(app)).then(|| current_channel(app))
}

/// The histogram `curve` takes in, from `bins`, the one before every
/// curve: each channel's counts moved through the curves ahead of it
/// in the order ([`Curves::taken_in`]). A level stands for the span
/// half a level either side of it, as the scopes round a value to its
/// level; its count is spread over the levels that span lands on,
/// in proportion, so a curve that stretches a range leaves no gaps
/// between the levels it spreads them to, and one that squeezes it
/// piles them up. Each tone curve maps one channel to itself, so
/// nothing else is needed. The parametric curve, first, and curves
/// switched off take in the histogram as it is; so do the color
/// curves, whose histogram is taken past every point curve, the
/// masks' and the global look's together (`Tap::AfterCurves`), since
/// those blend by each pixel's weights and no move of one look's
/// curves can stand for them.
pub(crate) fn histogram_taken_in(
    curves: &Curves,
    curve: Option<Channel>,
    bins: &[u32],
) -> Vec<f32> {
    let Some(point) = curve.filter(|c| !c.is_color() && curves.enabled) else {
        return bins.iter().map(|&n| n as f32).collect();
    };
    let mut moved = vec![0.0f32; bins.len()];
    // Where a value lands, in levels.
    let taken = curves.taken_in_by(Some(point));
    let to = |c: usize, e: f32| taken.at(c, e.clamp(0.0, 1.0)).clamp(0.0, 1.0) * 255.0;
    for c in 0..3 {
        for i in 0..256 {
            let n = bins[c * 256 + i] as f32;
            if n == 0.0 {
                continue;
            }
            let (a, b) = (
                to(c, (i as f32 - 0.5) / 255.0),
                to(c, (i as f32 + 0.5) / 255.0),
            );
            let (lo, hi) = (a.min(b), a.max(b));
            let level = |v: f32| ((v + 0.5).floor().max(0.0) as usize).min(255);
            if hi - lo < 1e-3 {
                moved[c * 256 + level((lo + hi) / 2.0)] += n;
                continue;
            }
            for j in level(lo)..=level(hi) {
                let cover = hi.min(j as f32 + 0.5) - lo.max(j as f32 - 0.5);
                if cover > 0.0 {
                    moved[c * 256 + j] += n * cover / (hi - lo);
                }
            }
        }
    }
    moved
}

/// The height the histogram's bars are scaled to: the highest level
/// of `channels` in `inner`, the histogram moved without what clips,
/// leaving out each channel's first and last level, where a curve
/// ahead that clips piles up everything past its end.
pub(crate) fn backdrop_peak(inner: &[f32], channels: &[usize]) -> f32 {
    channels
        .iter()
        .flat_map(|c| inner[c * 256 + 1..c * 256 + 255].iter().copied())
        .fold(1.0f32, f32::max)
}

/// The tone the curve dropper takes for `picked`, where it lands on
/// the editor's backdrop: its own channel's value (or for the master
/// its luminance) moved through the curves ahead of the curve shown,
/// as [`histogram_taken_in`] moves the histogram; for a color curve
/// its lightness past the look's own tone curves.
pub(crate) fn picked_tone(curves: &Curves, channel: Channel, picked: &finish::Picked) -> f32 {
    let at = |c: usize| curves.taken_in(Some(channel), c, picked.encoded[c]);
    match channel {
        Channel::Red => at(0),
        Channel::Green => at(1),
        Channel::Blue => at(2),
        Channel::Rgb => finish::encoded_luma([at(0), at(1), at(2)]),
        Channel::RedGreen | Channel::BlueYellow => picked.lightness,
    }
    .clamp(0.0, 1.0)
}

/// `bins` without the clipped: the first and last level of each
/// channel emptied, so the histogram's height is set by the picture
/// and not by what clips.
fn unclipped(bins: &[u32]) -> Vec<u32> {
    let mut inner = bins.to_vec();
    for c in 0..3 {
        inner[c * 256] = 0;
        inner[c * 256 + 255] = 0;
    }
    inner
}

/// The curve editor's side in physical pixels, and the physical
/// pixels to a logical one: the widget's width as laid out, in
/// physical pixels as the editor reports it (so a move to a screen of
/// another scale draws it again), and the picture lands one to one.
/// Before the editor is first laid out, its side at the panel's
/// default width.
pub(crate) fn curve_raster(app: &App) -> (usize, f32) {
    let scale = app.window().scale_factor().max(0.5);
    let side = match app.get_curve_side() {
        s if s > 0.0 => s,
        _ => 288.0 * scale,
    };
    ((side.round() as usize).clamp(64, 4096), scale)
}

/// The curve editor's picture: a grid, the histogram behind, the
/// diagonal, the channel's curve and its points, at the editor's own
/// size in physical pixels ([`curve_raster`]), y up, every stroke and
/// mark sized in logical pixels so it looks the same at any scale. For
/// a color curve the line that does nothing is the level one through
/// the middle, the ground is tinted toward what each way gives, and
/// the histogram is of lightness. In the parametric mode it is the
/// parametric curve over the master's ground, its splits as lines
/// with a handle at the foot of each, and no points.
///
/// `bins` are the histogram before every curve; each curve is drawn
/// over what it takes in ([`histogram_taken_in`]).
pub(crate) fn draw_curve(app: &App, bins: Option<&[u32]>) -> slint::Image {
    let (n, u) = curve_raster(app);
    let parametric = parametric_mode(app).then(|| panel_parametric(app));
    let channel = if parametric.is_some() {
        Channel::Rgb
    } else {
        current_channel(app)
    };
    let points = curve_points(app, channel);
    let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(n as u32, n as u32);
    let px = buf.make_mut_slice();
    let top = (n - 1) as f32;
    // Blend `rgb` over the pixel at (x, y up) by `alpha`.
    let blend = |px: &mut [slint::Rgb8Pixel], x: usize, y_up: usize, rgb: [u8; 3], alpha: f32| {
        if x < n && y_up < n && alpha > 0.0 {
            let a = alpha.min(1.0);
            let p = &mut px[(n - 1 - y_up) * n + x];
            let mix = |was: u8, to: u8| (was as f32 + (to as f32 - was as f32) * a).round() as u8;
            p.r = mix(p.r, rgb[0]);
            p.g = mix(p.g, rgb[1]);
            p.b = mix(p.b, rgb[2]);
        }
    };
    // A line `width` logical pixels wide at x = `at` (0 to 1) or, with
    // `across`, at that height, its edges anti-aliased.
    let rule = |px: &mut [slint::Rgb8Pixel], at: f32, width: f32, rgb: [u8; 3], across: bool| {
        let (center, half) = (at * top, width * u / 2.0);
        let lo = (center - half - 1.0).floor().max(0.0) as usize;
        let hi = ((center + half + 1.0).ceil() as usize).min(n - 1);
        for k in lo..=hi {
            let a = (half + 0.5 - (k as f32 - center).abs()).clamp(0.0, 1.0);
            for i in 0..n {
                if across {
                    blend(px, i, k, rgb, a);
                } else {
                    blend(px, k, i, rgb, a);
                }
            }
        }
    };
    for p in px.iter_mut() {
        *p = slint::Rgb8Pixel {
            r: 0x14,
            g: 0x14,
            b: 0x14,
        };
    }
    // The tinted ground: the upper tint, the lower tint, and whether
    // they meet along the diagonal and not the middle. A color curve
    // is red or yellow above the middle and green or blue below. A
    // channel's curve is its own color above the diagonal and the
    // opposite below, which is what raising or lowering the curve
    // adds. A channel's tints are what its far corners get.
    let tint_pair: Option<([f32; 3], [f32; 3], bool)> = match channel {
        Channel::RedGreen => Some(([46.0, 8.0, 12.0], [0.0, 36.0, 8.0], false)),
        Channel::BlueYellow => Some(([42.0, 34.0, 0.0], [4.0, 14.0, 52.0], false)),
        Channel::Red => Some(([90.0, 24.0, 24.0], [18.0, 72.0, 78.0], true)),
        Channel::Green => Some(([24.0, 81.0, 30.0], [78.0, 24.0, 78.0], true)),
        Channel::Blue => Some(([27.0, 45.0, 99.0], [81.0, 75.0, 18.0], true)),
        Channel::Rgb => None,
    };
    if let Some((up, down, diagonal)) = tint_pair {
        let mid = top / 2.0;
        for y in 0..n {
            for x in 0..n {
                let (t, w) = if diagonal {
                    let t = (y as f32 - x as f32) / top;
                    (t, t.abs().powf(CHANNEL_TINT_FALLOFF))
                } else {
                    let t = (y as f32 - mid) / mid;
                    (t, t.abs())
                };
                let src = if t > 0.0 { up } else { down };
                let p = &mut px[(n - 1 - y) * n + x];
                p.r = 0x14u8.saturating_add((src[0] * w) as u8);
                p.g = 0x14u8.saturating_add((src[1] * w) as u8);
                p.b = 0x14u8.saturating_add((src[2] * w) as u8);
            }
        }
    }
    // The histogram, dim, behind everything: of what this curve takes
    // in, its height set by what does not clip.
    if let Some(bins) = bins {
        let curves = panel_curves(app);
        let curve = shown_curve(app);
        let shown = histogram_taken_in(&curves, curve, bins);
        let inner = histogram_taken_in(&curves, curve, &unclipped(bins));
        // A bar at a pixel column `height` of the whole (on a square
        // root scale): the whole pixels it fills, and how much of the
        // one above.
        let bar = |height: f32| {
            let hf = height.clamp(0.0, 1.0).sqrt() * n as f32;
            let h = (hf.floor() as usize).min(n);
            (h, if h < n { hf - h as f32 } else { 0.0 })
        };
        // Between the 256 levels at a column: linearly.
        let level_at = |bins: &[f32], c: usize, e: f32| {
            let v = e.clamp(0.0, 1.0) * 255.0;
            let i = (v as usize).min(254);
            let f = v - i as f32;
            bins[c * 256 + i] * (1.0 - f) + bins[c * 256 + i + 1] * f
        };
        // A bar with no color of its own: the ground under it, lighter,
        // so a tinted ground shows through it.
        let lift_bar = |px: &mut [slint::Rgb8Pixel], x: usize, (h, top_cover): (usize, f32)| {
            let add = |p: &mut slint::Rgb8Pixel, by: u8| {
                p.r = p.r.saturating_add(by);
                p.g = p.g.saturating_add(by);
                p.b = p.b.saturating_add(by);
            };
            for y in 0..h {
                add(&mut px[(n - 1 - y) * n + x], HISTOGRAM_LIFT);
            }
            if top_cover > 0.0 {
                add(
                    &mut px[(n - 1 - h) * n + x],
                    (HISTOGRAM_LIFT as f32 * top_cover).round() as u8,
                );
            }
        };
        if channel.is_color() {
            // The lightness histogram: the channels' mean, resampled
            // from the encoded axis to Oklab's L, which for a grey is
            // the cube root of its linear value.
            let column = |bins: &[f32]| -> Vec<f32> {
                (0..n)
                    .map(|j| {
                        let l = j as f32 / top;
                        let e = finish::encode(l * l * l);
                        (0..3).map(|c| level_at(bins, c, e)).sum::<f32>() / 3.0
                    })
                    .collect()
            };
            // Not the ends: the black and the white, where a curve
            // ahead that clips piles everything past it.
            let inner = column(&inner);
            let peak = inner[1..n - 1].iter().copied().fold(1.0f32, f32::max);
            for (x, v) in column(&shown).into_iter().enumerate() {
                lift_bar(px, x, bar(v / peak));
            }
        } else if let Some(c) = match channel {
            Channel::Red => Some(0),
            Channel::Green => Some(1),
            Channel::Blue => Some(2),
            Channel::Rgb | Channel::RedGreen | Channel::BlueYellow => None,
        } {
            // One channel's histogram, on that channel's tinted ground.
            let peak = backdrop_peak(&inner, &[c]);
            for x in 0..n {
                lift_bar(px, x, bar(level_at(&shown, c, x as f32 / top) / peak));
            }
        } else {
            // The three channels' histograms, each in its color.
            let channels: [(usize, [u8; 3]); 3] = [
                (0, [0x3a, 0x2a, 0x2a]),
                (1, [0x2a, 0x3a, 0x2a]),
                (2, [0x2a, 0x2a, 0x3a]),
            ];
            let peak = backdrop_peak(&inner, &[0, 1, 2]);
            for x in 0..n {
                let e = x as f32 / top;
                for (c, color) in &channels {
                    let (h, top_cover) = bar(level_at(&shown, *c, e) / peak);
                    for y in 0..h {
                        let p = &mut px[(n - 1 - y) * n + x];
                        p.r = p.r.max(color[0]);
                        p.g = p.g.max(color[1]);
                        p.b = p.b.max(color[2]);
                    }
                    if top_cover > 0.0 {
                        let p = &mut px[(n - 1 - h) * n + x];
                        let lift = |was: u8, to: u8| {
                            was.max(
                                (was as f32 + to.saturating_sub(was) as f32 * top_cover).round()
                                    as u8,
                            )
                        };
                        p.r = lift(p.r, color[0]);
                        p.g = lift(p.g, color[1]);
                        p.b = lift(p.b, color[2]);
                    }
                }
            }
        }
    }
    // Grid at the quarters, a logical pixel wide, and the line that
    // does nothing: the diagonal, or the level line for a color curve.
    for q in [0.25, 0.5, 0.75] {
        rule(px, q, 1.0, [0x24, 0x24, 0x24], false);
        rule(px, q, 1.0, [0x24, 0x24, 0x24], true);
    }
    if channel.is_color() {
        rule(px, 0.5, 1.0, [0x3a, 0x3a, 0x3a], true);
    } else {
        // A channel curve's histogram lightens the ground on the
        // diagonal to about 0x2c, so its diagonal is the 0x3a of a
        // color curve's level line.
        let grey = match channel {
            Channel::Rgb => 0x2c,
            Channel::Red
            | Channel::Green
            | Channel::Blue
            | Channel::RedGreen
            | Channel::BlueYellow => 0x3a,
        };
        let half = u / 2.0;
        let reach = (half * std::f32::consts::SQRT_2 + 1.5).ceil() as isize;
        for i in 0..n as isize {
            for y in (i - reach).max(0)..=(i + reach).min(n as isize - 1) {
                let d = (y - i).abs() as f32 * std::f32::consts::FRAC_1_SQRT_2;
                blend(
                    px,
                    i as usize,
                    y as usize,
                    [grey; 3],
                    (half + 0.5 - d).clamp(0.0, 1.0),
                );
            }
        }
    }
    // The splits of the parametric curve: a line each, under the
    // curve. Over them, for the region under the pointer, the band the
    // curve can reach with that region's amount alone, from -100 to
    // +100.
    if let Some(p) = &parametric {
        for s in p.ordered_splits() {
            rule(px, s, 1.0, [0x44, 0x44, 0x44], false);
        }
        if app.get_curves_enabled()
            && let Ok(region) = usize::try_from(app.get_para_hover())
            && region < PARA_REGIONS
        {
            let mut p_lo = *p;
            let mut p_hi = *p;
            set_para_amount(&mut p_lo, region, -1.0);
            set_para_amount(&mut p_hi, region, 1.0);
            for x in 0..n {
                let at = x as f32 / top;
                let y0 = (p_lo.at(at) * top).min(p_hi.at(at) * top);
                let y1 = (p_lo.at(at) * top).max(p_hi.at(at) * top);
                if y1 - y0 < 0.5 {
                    continue;
                }
                let lo = y0.floor().max(0.0) as usize;
                let hi = (y1.ceil() as usize).min(n - 1);
                for y in lo..=hi {
                    let yf = y as f32;
                    let cov =
                        ((yf - y0 + 0.5).clamp(0.0, 1.0)).min((y1 - yf + 0.5).clamp(0.0, 1.0));
                    blend(px, x, y, [0xff, 0xff, 0xff], 0.14 * cov);
                }
            }
        }
    }
    // The curve, two logical pixels wide: each pixel near it covered
    // by its distance to the nearer of the two segments joining the
    // samples either side.
    let color = match channel {
        Channel::Red => [0xe8, 0x60, 0x60],
        Channel::Green => [0x60, 0xe0, 0x60],
        Channel::Blue => [0x60, 0x98, 0xf0],
        _ => [0xd8, 0xd8, 0xd8],
    };
    let ys: Vec<f32> = (0..n)
        .map(|x| {
            let at = x as f32 / top;
            let y = match &parametric {
                Some(p) => p.at(at),
                None => curve::evaluate(&points, at),
            };
            y * top
        })
        .collect();
    // From (px, py) to the segment from a to b.
    let to_segment = |a: (f32, f32), b: (f32, f32), p: (f32, f32)| {
        let (vx, vy) = (b.0 - a.0, b.1 - a.1);
        let len2 = vx * vx + vy * vy;
        let t = if len2 > 1e-6 {
            (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        ((p.0 - a.0 - t * vx).powi(2) + (p.1 - a.1 - t * vy).powi(2)).sqrt()
    };
    let half = u;
    let margin = half + 1.5;
    for x in 0..n {
        let here = (x as f32, ys[x]);
        let before = (x > 0).then(|| (x as f32 - 1.0, ys[x - 1]));
        let after = (x + 1 < n).then(|| (x as f32 + 1.0, ys[x + 1]));
        let (lo, hi) = [before, after]
            .into_iter()
            .flatten()
            .fold((here.1, here.1), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
        let lo = (lo - margin).floor().max(0.0) as usize;
        let hi = ((hi + margin).ceil() as usize).min(n - 1);
        for y in lo..=hi {
            let p = (x as f32, y as f32);
            let d = [before, after]
                .into_iter()
                .flatten()
                .map(|q| to_segment(q, here, p))
                .fold((p.1 - here.1).abs(), f32::min);
            blend(px, x, y, color, (half + 0.5 - d).clamp(0.0, 1.0));
        }
    }
    // A disc of `radius` logical pixels about (cx, cy), its rim from
    // `inner` out in `ring`, white within, both edges anti-aliased.
    let disc = |px: &mut [slint::Rgb8Pixel],
                (cx, cy): (f32, f32),
                radius: f32,
                inner: f32,
                ring: [u8; 3]| {
        let reach = (radius + 1.5).ceil() as isize;
        let (ix, iy) = (cx.round() as isize, cy.round() as isize);
        for y in (iy - reach).max(0)..=(iy + reach).min(n as isize - 1) {
            for x in (ix - reach).max(0)..=(ix + reach).min(n as isize - 1) {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                let outer = (radius + 0.5 - d).clamp(0.0, 1.0);
                if outer > 0.0 {
                    let white = (inner + 0.5 - d).clamp(0.0, 1.0);
                    let mix = |r: u8| (r as f32 + (255.0 - r as f32) * white).round() as u8;
                    blend(px, x as usize, y as usize, ring.map(mix), outer);
                }
            }
        }
    };
    if let Some(p) = &parametric {
        // The split handles: a triangle at the foot of each line, its
        // apex up, eight logical pixels high, with a dark rim.
        let height = 8.0 * u;
        let rim = u;
        for split in p.ordered_splits() {
            let cx = split * top;
            for y in 0..=(height.ceil() as usize).min(n - 1) {
                let half = height - y as f32;
                let lo = (cx - half - 1.0).floor().max(0.0) as usize;
                let hi = ((cx + half + 1.0).ceil() as usize).min(n - 1);
                for x in lo..=hi {
                    let side = half - (x as f32 - cx).abs();
                    let cover = (side + 0.5).clamp(0.0, 1.0);
                    let inside = (side - rim + 0.5).min(y as f32 - rim + 0.5).clamp(0.0, 1.0);
                    let shade = (0x14 as f32 + (0xff - 0x14) as f32 * inside).round() as u8;
                    blend(px, x, y, [shade; 3], cover);
                }
            }
        }
    } else {
        // The points: discs eight logical pixels across with a dark
        // rim; the selected one ten across, ringed in the accent two
        // and a half wide, so two whole physical pixels of it at the
        // least between its anti-aliased edges. Each is drawn whole inside
        // the picture, so an end point at a corner, or slid along an
        // edge, shows its whole handle; the press reaches it all the
        // same (`curve::HIT`).
        let selected = selected_point(app);
        let accent = app.global::<crate::Theme>().get_accent();
        let accent = [accent.red(), accent.green(), accent.blue()];
        for (i, p) in points.iter().enumerate() {
            let (radius, ring_width, ring) = if selected == Some(i) {
                (5.0 * u, (2.5 * u).max(2.5), accent)
            } else {
                (4.0 * u, u.max(1.0), [0x14, 0x14, 0x14])
            };
            let inside = |v: f32| (v * top).clamp(radius, top - radius);
            disc(
                px,
                (inside(p[0]), inside(p[1])),
                radius,
                radius - ring_width,
                ring,
            );
        }
    }
    if let Some(path) = std::env::var_os("GREYCARD_UI_CURVE")
        && let Some(img) = image::RgbImage::from_raw(n as u32, n as u32, buf.as_bytes().to_vec())
        && let Err(e) = img.save(&path)
    {
        tracing::warn!("curve {}: {e}", Path::new(&path).display());
    }
    slint::Image::from_rgb8(buf)
}

/// The parametric region `x` is in, by the splits: 0 the shadows,
/// 1 the darks, 2 the lights, 3 the highlights.
pub(crate) fn para_region_at(p: &Parametric, x: f32) -> usize {
    let s = p.ordered_splits();
    if x < s[0] {
        0
    } else if x < s[1] {
        1
    } else if x < s[2] {
        2
    } else {
        3
    }
}

/// A region's amount, by its index as [`para_region_at`] gives it.
pub(crate) fn para_amount(p: &Parametric, region: usize) -> f32 {
    match region {
        0 => p.shadows,
        1 => p.darks,
        2 => p.lights,
        _ => p.highlights,
    }
}

/// Sets a region's amount, kept within its slider's range.
pub(crate) fn set_para_amount(p: &mut Parametric, region: usize, value: f32) {
    let v = value.clamp(-1.0, 1.0);
    match region {
        0 => p.shadows = v,
        1 => p.darks = v,
        2 => p.lights = v,
        _ => p.highlights = v,
    }
}

/// The parametric curve's regions: shadows, darks, lights, highlights.
const PARA_REGIONS: usize = 4;

/// How far up from the foot of the parametric curve a press takes a
/// split, in the curve's own height. Above it a press takes the
/// region.
const SPLIT_HANDLE_Y: f32 = 0.14;

/// The least pointer travel, in the curve's own height, that takes a
/// region's amount from 0 to 100. A region's own travel is `REACH`
/// times its width, and a narrow region's would be a few pixels.
const MIN_DRAG_SPAN: f32 = 0.05;

/// How a channel curve's tint grows with the distance from the
/// diagonal, as a power of it: above 1, the middle of the ground stays
/// near neutral and the color gathers toward the two far corners.
const CHANNEL_TINT_FALLOFF: f32 = 1.6;

/// How much lighter than the ground under it a histogram with no color
/// of its own is drawn.
const HISTOGRAM_LIFT: u8 = 0x1c;

/// A parametric region held on the curve.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParaDrag {
    region: usize,
    /// The pointer's height at the press.
    press_y: f32,
    /// Whether the pointer has cleared the dead zone.
    moving: bool,
    /// The height the amount is measured from, and the amount there:
    /// the dead zone's edge at first, then wherever Shift last went
    /// down or up, so the amount carries on from where it is.
    anchor_y: f32,
    anchor_amount: f32,
    fine: bool,
    /// The pointer's height at the last move.
    last_y: f32,
}

/// How far the pointer moves from a region's press, up or down,
/// before the drag starts, in the curve's own height. Half the
/// sliders' dead zone, since 0 to 100 is about 20 pixels of travel.
fn region_dead_zone(app: &App) -> f32 {
    let side = app.get_curve_side();
    if side > 0.0 {
        let sliders = app.global::<crate::ValueDrag>().get_dead_zone();
        sliders / 2.0 * app.window().scale_factor() / side
    } else {
        0.0
    }
}

/// Shows no region as under the pointer, and draws the curve again if
/// one was.
fn clear_para_hover(app: &App, state: &Rc<Shared>) {
    if app.get_para_hover() != -1 {
        app.set_para_hover(-1);
        app.set_curve_image(draw_curve(app, backdrop(app, &state.borrow().develop)));
    }
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    // The curve editor: press selects or adds a point, drag moves it,
    // release records the edit, a double-click removes a point. On
    // the parametric curve a press at the foot of a split drags the
    // split, and a press anywhere else drags the amount of the region
    // under it. A double-click puts either back.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_press(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if parametric_mode(&app) {
                let p = panel_parametric(&app);
                if y <= SPLIT_HANDLE_Y
                    && let Some(split) = p.nearest_split(x)
                {
                    {
                        let mut st = state.borrow_mut();
                        st.develop.curve_drag = Some(split);
                        st.develop.para_drag = None;
                    }
                    clear_para_hover(&app, &state);
                    return;
                }
                let region = para_region_at(&p, x);
                {
                    let mut st = state.borrow_mut();
                    st.develop.curve_drag = None;
                    st.develop.para_drag = Some(ParaDrag {
                        region,
                        press_y: y,
                        moving: false,
                        anchor_y: y,
                        anchor_amount: para_amount(&p, region),
                        fine: false,
                        last_y: y,
                    });
                }
                // Held as a slider is: the history records the drag
                // once it is let go, and a frame or a tab left with it
                // held drops the hold. Alt shows no clipping view
                // during it.
                app.global::<crate::SliderHold>()
                    .invoke_hold(crate::AltView::None);
                if app.get_para_hover() != region as i32 {
                    app.set_para_hover(region as i32);
                    app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
                }
                return;
            }
            let channel = current_channel(&app);
            let mut points = curve_points(&app, channel);
            let index = match curve::nearest_point(&points, x, y) {
                Some(i) => i,
                None => {
                    let x = x.clamp(0.0, 1.0);
                    // Not on top of another point's x, nor past an
                    // end slid in, where the curve is that end's Out
                    // and a point would be a new end: a press that
                    // neither takes a point nor adds one lets the
                    // selected one go.
                    let (first, last) = (points[0][0], points[points.len() - 1][0]);
                    if x < first
                        || x > last
                        || points.iter().any(|p| (p[0] - x).abs() < curve::MIN_GAP)
                    {
                        select_point(&app, None);
                        app.set_curve_image(draw_curve(
                            &app,
                            backdrop(&app, &state.borrow().develop),
                        ));
                        return;
                    }
                    let at = points.partition_point(|p| p[0] < x);
                    points.insert(at, [x, y.clamp(0.0, 1.0)]);
                    at
                }
            };
            state.borrow_mut().develop.curve_drag = Some(index);
            set_curve_points(&app, channel, &points);
            // Pressed is selected, and stays so after the release.
            select_point(&app, Some(index));
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_curve_move(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            if parametric_mode(&app) {
                let drag = state.borrow().develop.para_drag;
                if let Some(mut drag) = drag {
                    // The hold ended without the release (a frame or
                    // a tab left, the window's focus lost): so has the
                    // drag.
                    if !app.global::<crate::SliderHold>().get_held() {
                        state.borrow_mut().develop.para_drag = None;
                        return;
                    }
                    let mut p = panel_parametric(&app);
                    let fine = app.get_curve_fine();
                    if !drag.moving {
                        let dead = region_dead_zone(&app);
                        if (y - drag.press_y).abs() <= dead {
                            return;
                        }
                        drag.moving = true;
                        drag.anchor_y = drag.press_y + dead.copysign(y - drag.press_y);
                        drag.fine = fine;
                    } else if fine != drag.fine {
                        drag.anchor_y = drag.last_y;
                        drag.anchor_amount = para_amount(&p, drag.region);
                        drag.fine = fine;
                    }
                    drag.last_y = y;
                    state.borrow_mut().develop.para_drag = Some(drag);
                    let s = p.ordered_splits();
                    let edges = [0.0, s[0], s[1], s[2], 1.0];
                    let width = edges[drag.region + 1] - edges[drag.region];
                    let span = (curve::REACH * width).max(MIN_DRAG_SPAN);
                    let gain = if drag.fine {
                        app.global::<crate::ValueDrag>().get_fine_gain()
                    } else {
                        1.0
                    };
                    set_para_amount(
                        &mut p,
                        drag.region,
                        drag.anchor_amount + (y - drag.anchor_y) / span * gain,
                    );
                    if p == panel_parametric(&app) {
                        return;
                    }
                    set_panel_parametric(&app, &p);
                    app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
                    // An edit at every move, as a slider's drag is.
                    app.invoke_view_changed();
                    return;
                }
                let Some(i) = state.borrow().develop.curve_drag else {
                    return;
                };
                let mut p = panel_parametric(&app);
                if i < p.splits.len() {
                    p.set_split(i, x);
                    set_panel_parametric(&app, &p);
                    app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
                    app.window().request_redraw();
                }
                return;
            }
            let Some(i) = state.borrow().develop.curve_drag else {
                return;
            };
            let channel = current_channel(&app);
            let mut points = curve_points(&app, channel);
            if i >= points.len() {
                return;
            }
            points[i] = moved_point(&points, i, x, y);
            set_curve_points(&app, channel, &points);
            show_selected(&app);
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_release(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (point, region) = {
                let mut st = state.borrow_mut();
                (st.develop.curve_drag.take(), st.develop.para_drag.take())
            };
            // A region's moves were edits already, and its release
            // ends the hold.
            if region.is_some() {
                crate::panel::edit::hold_ends(&app);
            }
            if point.is_some() {
                app.invoke_view_changed();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_hover(move |on, x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if !parametric_mode(&app) {
                if app.get_para_hover() != -1 {
                    app.set_para_hover(-1);
                }
                return;
            }
            let st = state.borrow();
            let p = panel_parametric(&app);
            let next = if on && !(y <= SPLIT_HANDLE_Y && p.nearest_split(x).is_some()) {
                para_region_at(&p, x) as i32
            } else {
                -1
            };
            if app.get_para_hover() != next {
                app.set_para_hover(next);
                app.set_curve_image(draw_curve(&app, backdrop(&app, &st.develop)));
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_para_slider_hover(move |region, on| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if !parametric_mode(&app) {
                return;
            }
            let st = state.borrow();
            let next = if on {
                region
            } else if app.get_para_hover() == region {
                -1
            } else {
                return;
            };
            if app.get_para_hover() != next {
                app.set_para_hover(next);
                app.set_curve_image(draw_curve(&app, backdrop(&app, &st.develop)));
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_double(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if parametric_mode(&app) {
                let mut p = panel_parametric(&app);
                if y <= SPLIT_HANDLE_Y
                    && let Some(i) = p.nearest_split(x)
                {
                    p.set_split(i, Parametric::DEFAULT_SPLITS[i]);
                } else {
                    let region = para_region_at(&p, x);
                    set_para_amount(&mut p, region, 0.0);
                }
                {
                    let mut st = state.borrow_mut();
                    st.develop.curve_drag = None;
                    st.develop.para_drag = None;
                }
                set_panel_parametric(&app, &p);
                app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
                app.invoke_view_changed();
                return;
            }
            let channel = current_channel(&app);
            let mut points = curve_points(&app, channel);
            let Some(i) = curve::nearest_point(&points, x, y) else {
                return;
            };
            if i == 0 || i == points.len() - 1 {
                return;
            }
            points.remove(i);
            state.borrow_mut().develop.curve_drag = None;
            set_curve_points(&app, channel, &points);
            select_point(&app, None);
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
            app.invoke_view_changed();
        });
    }
    // A number typed into the selected point's In or Out, 0 to 255:
    // the point moves there as a drag would take it, between its
    // neighbors, and the move is an edit as a drag's release is.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_typed(move |which, typed| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if parametric_mode(&app) {
                return;
            }
            let Some(i) = selected_point(&app) else {
                return;
            };
            let Some(v) = crate::entry::parse(typed.as_str(), FIELD_SCALE, 0.0, 1.0) else {
                return;
            };
            let channel = current_channel(&app);
            let mut points = curve_points(&app, channel);
            let [x, y] = points[i];
            let (x, y) = if which.as_str() == "in" {
                (v, y)
            } else {
                (x, v)
            };
            points[i] = moved_point(&points, i, x, y);
            set_curve_points(&app, channel, &points);
            show_selected(&app);
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_reset(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if parametric_mode(&app) {
                set_panel_parametric(&app, &Parametric::default());
            } else {
                let channel = current_channel(&app);
                set_curve_points(&app, channel, &channel.identity());
            }
            select_point(&app, None);
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_channel_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            select_point(&app, None);
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
        });
    }
    // The other curve: the same picture, drawn for it. The curve
    // dropper is a point-curve tool and its button hides with the
    // points, so one in hand is put down. A slider of the parametric
    // curve is an edit like any other, and its picture follows at
    // once rather than with the next histogram.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_mode_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if parametric_mode(&app) && app.get_picking() == "Curve" {
                app.invoke_pick_started("Curve".into());
            }
            select_point(&app, None);
            // The pointer is on the switch, not on a region.
            app.set_para_hover(-1);
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
        });
    }
    // The editor laid out at another width (the panel dragged, the
    // section shown): its picture again at the new size. The editor's
    // first layout can come while the state is held (a tab chosen from
    // a handler that holds it), so the picture then waits a turn of
    // the event loop.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_curve_resized(move || {
            let redraw = {
                let (state, app_weak) = (state.clone(), app_weak.clone());
                move || {
                    let Some(app) = app_weak.upgrade() else {
                        return false;
                    };
                    let Ok(st) = state.try_borrow() else {
                        return false;
                    };
                    // An editor built again (its tab come back to) was
                    // not there to hear the pointer leave.
                    app.set_para_hover(-1);
                    app.set_curve_image(draw_curve(&app, backdrop(&app, &st.develop)));
                    true
                }
            };
            if !redraw() {
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    redraw();
                });
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_parametric_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.set_curve_image(draw_curve(&app, backdrop(&app, &state.borrow().develop)));
            app.invoke_view_changed();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// The point fields' ids.
    const IN: &str = "CurvesSection::point-in-field";
    const OUT: &str = "CurvesSection::point-out-field";

    /// A point moved, by a drag or a typed number, keeps between its
    /// neighbors' In with a gap to each; the ends slide along their
    /// edges, kept a gap from their one neighbor and inside 0 to 1;
    /// Out keeps to 0 to 1.
    #[test]
    fn a_moved_point_keeps_between_its_neighbors() {
        let points = [[0.0, 0.0], [0.25, 0.3], [0.5, 0.5], [1.0, 1.0]];
        assert_eq!(moved_point(&points, 2, 0.6, 0.7), [0.6, 0.7]);
        assert_eq!(
            moved_point(&points, 2, 0.1, 0.5),
            [0.25 + curve::MIN_GAP, 0.5]
        );
        assert_eq!(
            moved_point(&points, 2, 1.5, 0.5),
            [1.0 - curve::MIN_GAP, 0.5]
        );
        assert_eq!(moved_point(&points, 1, 0.0, 0.3), [curve::MIN_GAP, 0.3]);
        assert_eq!(moved_point(&points, 1, 0.3, 2.0), [0.3, 1.0]);
        assert_eq!(moved_point(&points, 1, 0.3, -1.0), [0.3, 0.0]);
        // The black point slides right along the bottom, up to a gap
        // from its neighbor, and no further left than 0.
        assert_eq!(moved_point(&points, 0, 0.1, 0.0), [0.1, 0.0]);
        assert_eq!(
            moved_point(&points, 0, 0.4, 0.2),
            [0.25 - curve::MIN_GAP, 0.2]
        );
        assert_eq!(moved_point(&points, 0, -0.3, -0.5), [0.0, 0.0]);
        // The white point slides left along the top, down to a gap
        // from its neighbor, and no further right than 1.
        assert_eq!(moved_point(&points, 3, 0.8, 1.0), [0.8, 1.0]);
        assert_eq!(
            moved_point(&points, 3, 0.4, 0.8),
            [0.5 + curve::MIN_GAP, 0.8]
        );
        assert_eq!(moved_point(&points, 3, 1.5, 1.4), [1.0, 1.0]);
        // With nothing between them, each keeps a gap from the other.
        let two = [[0.0, 0.0], [1.0, 1.0]];
        assert_eq!(moved_point(&two, 0, 1.2, 0.0), [1.0 - curve::MIN_GAP, 0.0]);
        assert_eq!(moved_point(&two, 1, -1.0, 1.0), [curve::MIN_GAP, 1.0]);
        // A sidecar's ends nearer than the gap: kept in the box, no
        // panic.
        let close = [[0.0, 0.0], [0.004, 0.5], [1.0, 1.0]];
        assert_eq!(moved_point(&close, 0, 0.5, 0.1), [0.0, 0.1]);
    }

    /// The black point dragged right along the bottom sets where black
    /// begins, and its In reads it; the white point's In typed sets
    /// where white begins, kept a gap from the black point. A press
    /// past an end adds no point there; a double-click does not remove
    /// an end; Reset puts both back at the corners.
    #[test]
    fn the_end_points_slide_along_their_edges() {
        use crate::testing;
        use slint::platform::Key;

        let app = testing::window(1);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.invoke_select(0);
        app.set_curve_mode("Point".into());
        app.set_curve_channel("RGB".into());
        let changes = Rc::new(Cell::new(0));
        {
            let changes = changes.clone();
            app.on_view_changed(move || changes.set(changes.get() + 1));
        }
        let points = || curve_points(&app, Channel::Rgb);
        let type_into = |id: &str, text: &str| {
            let (at, size) = testing::by_id(&app, id);
            testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
            testing::type_text(&app, text);
            testing::press(&app, Key::Return);
        };

        // The black point taken and dragged right along the bottom.
        app.invoke_curve_press(0.0, 0.0);
        assert_eq!(app.get_curve_selected(), 0);
        assert_eq!(app.get_curve_point_in(), "0");
        app.invoke_curve_move(0.2, 0.0);
        app.invoke_curve_release();
        assert_eq!(points(), vec![[0.2, 0.0], [1.0, 1.0]]);
        assert_eq!(app.get_curve_point_in(), "51");
        assert_eq!(app.get_curve_point_out(), "0");
        assert_eq!(changes.get(), 1, "the drag is one change");
        assert_eq!(curve::evaluate(&points(), 0.1), 0.0, "under it is black");

        // A press past the black point adds nothing and lets go.
        app.invoke_curve_press(0.1, 0.5);
        app.invoke_curve_release();
        assert_eq!(points().len(), 2);
        assert_eq!(app.get_curve_selected(), -1);

        // The white point's In typed: it moves left along the top,
        // and no nearer the black point than the gap.
        app.invoke_curve_press(1.0, 1.0);
        app.invoke_curve_release();
        assert_eq!(app.get_curve_selected(), 1);
        type_into(IN, "200");
        assert_eq!(points()[1], [200.0 / 255.0, 1.0]);
        assert_eq!(app.get_curve_point_in(), "200");
        type_into(IN, "10");
        assert_eq!(points()[1][0], 0.2 + curve::MIN_GAP);
        assert_eq!(app.get_curve_point_in(), "54");
        type_into(IN, "200");
        // The drag, the press on the white point, three typed.
        assert_eq!(changes.get(), 5);

        // A press past the white point adds nothing and lets go.
        app.invoke_curve_press(0.9, 0.5);
        app.invoke_curve_release();
        assert_eq!(points().len(), 2);
        assert_eq!(app.get_curve_selected(), -1);
        assert_eq!(changes.get(), 5);

        // A double-click on either end removes neither.
        app.invoke_curve_double(0.2, 0.0);
        app.invoke_curve_double(200.0 / 255.0, 1.0);
        assert_eq!(points(), vec![[0.2, 0.0], [200.0 / 255.0, 1.0]]);
        assert_eq!(changes.get(), 5);

        // Reset: the corners again.
        app.invoke_curve_reset();
        assert_eq!(points(), curve::identity());
        assert_eq!(app.get_curve_selected(), -1);
    }

    /// The dropper on a tone past an end slid in takes that end and
    /// adds nothing; past the white point with a point just inside
    /// it, the white point still; within reach of two points, the
    /// nearer; near none, a new one on the curve.
    #[test]
    fn the_dropper_takes_an_end_for_a_tone_past_it() {
        let mut points = vec![[0.2, 0.0], [0.5, 0.5], [1.0, 1.0]];
        assert_eq!(picked_point(&mut points, 0.1), 0);
        assert_eq!(picked_point(&mut points, 0.0), 0);
        assert_eq!(points.len(), 3);

        let mut points = vec![[0.0, 0.0], [0.785, 0.7], [0.8, 1.0]];
        assert_eq!(picked_point(&mut points, 0.95), 2);
        assert_eq!(picked_point(&mut points, 0.795), 2, "the nearer");
        assert_eq!(picked_point(&mut points, 0.79), 1, "the nearer");
        assert_eq!(points.len(), 3);

        let y = curve::evaluate(&points, 0.4);
        assert_eq!(picked_point(&mut points, 0.4), 1);
        assert_eq!(points, vec![[0.0, 0.0], [0.4, y], [0.785, 0.7], [0.8, 1.0]]);
    }

    /// A sidecar's points out of order: the panel holds them in order,
    /// so the black point is the first and a press between the ends
    /// adds a point; read back unmoved they are the sidecar's as
    /// written, so showing them is no edit; a point added is.
    #[test]
    fn a_curve_out_of_order_is_shown_in_order_and_is_no_edit() {
        use crate::panel::edit::{read_edit, show_edit};
        use crate::testing;

        let app = testing::window(1);
        let (state, _worker) = testing::state_for(&app, testing::folder(1));
        app.invoke_select(0);
        app.set_curve_mode("Point".into());
        app.set_curve_channel("RGB".into());
        let mut edit = state.borrow().develop.edit.clone();
        edit.curves.rgb = vec![[1.0, 1.0], [0.5, 0.6], [0.0, 0.0]];
        show_edit(&state.borrow(), &edit, &app, None);
        let points = || curve_points(&app, Channel::Rgb);
        assert_eq!(points(), vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]]);
        assert_eq!(read_edit(&app, &edit, None), edit, "showing it is no edit");

        app.invoke_curve_press(0.25, 0.3);
        app.invoke_curve_release();
        assert_eq!(points().len(), 4);
        assert_eq!(points()[1], [0.25, 0.3]);
        assert_eq!(
            read_edit(&app, &edit, None).curves.rgb,
            vec![[0.0, 0.0], [0.25, 0.3], [0.5, 0.6], [1.0, 1.0]]
        );
    }

    /// A point pressed is selected and stays so after the release;
    /// its In and Out typed in the window move it, clamped between
    /// its neighbors, and each is one change; it is still selected
    /// after. Escape changes nothing; a press that takes no point and
    /// adds none, or a point deleted, lets the selection go.
    #[test]
    fn a_selected_point_takes_a_typed_in_and_out() {
        use crate::testing;
        use slint::platform::Key;

        let app = testing::window(1);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.invoke_select(0);
        app.set_curve_mode("Point".into());
        app.set_curve_channel("RGB".into());
        let changes = Rc::new(Cell::new(0));
        {
            let changes = changes.clone();
            app.on_view_changed(move || changes.set(changes.get() + 1));
        }
        let points = || curve_points(&app, Channel::Rgb);
        let type_into = |id: &str, text: &str, key: Key| {
            let (at, size) = testing::by_id(&app, id);
            testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
            testing::type_text(&app, text);
            testing::press(&app, key);
        };
        assert_eq!(app.get_curve_selected(), -1);

        app.invoke_curve_press(0.5, 0.5);
        app.invoke_curve_release();
        assert_eq!(points().len(), 3);
        assert_eq!(
            app.get_curve_selected(),
            1,
            "stays selected after the release"
        );
        assert_eq!(app.get_curve_point_in(), "128");
        assert_eq!(app.get_curve_point_out(), "128");
        let after_press = changes.get();

        // Enter on the reading as it was: 128 is not 0.5, and reading
        // it back would move the point. Nothing happens.
        let (at, size) = testing::by_id(&app, IN);
        testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        testing::press(&app, Key::Return);
        assert_eq!(points()[1], [0.5, 0.5]);
        assert_eq!(changes.get(), after_press);

        type_into(OUT, "200", Key::Return);
        assert_eq!(points()[1], [0.5, 200.0 / 255.0]);
        assert_eq!(app.get_curve_selected(), 1, "still selected");
        assert_eq!(app.get_curve_point_out(), "200");
        assert_eq!(changes.get(), after_press + 1, "one change");

        // In past the left neighbor: kept a gap from it.
        type_into(IN, "0", Key::Return);
        assert_eq!(points()[1][0], curve::MIN_GAP);
        assert_eq!(app.get_curve_point_in(), "3");
        assert_eq!(app.get_curve_selected(), 1);
        assert_eq!(changes.get(), after_press + 2);

        // Escape and a non-number: nothing.
        type_into(IN, "100", Key::Escape);
        type_into(OUT, "abc", Key::Return);
        assert_eq!(points()[1], [curve::MIN_GAP, 200.0 / 255.0]);
        assert_eq!(changes.get(), after_press + 2);

        // A field open, then a click on a channel, which takes no
        // focus: the field closes, and a key typed after is the
        // window's, not the field's.
        let meta = Rc::new(Cell::new(0));
        {
            let meta = meta.clone();
            app.on_meta_key(move |k| {
                if k == "5" {
                    meta.set(meta.get() + 1);
                }
                k == "5"
            });
        }
        let (at, size) = testing::by_id(&app, OUT);
        testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        let row = "CurvesSection::channel-row";
        testing::by_id(&app, row);
        let (at, size) = testing::segment(&app, row, "Blue");
        testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert_eq!(app.get_curve_channel(), "Blue");
        testing::press(&app, "5");
        testing::press(&app, Key::Return);
        assert_eq!(meta.get(), 1, "the key reached the window");
        assert_eq!(changes.get(), after_press + 2);
        assert_eq!(app.get_curve_selected(), -1, "a channel changed lets go");
        app.set_curve_channel("RGB".into());
        app.invoke_curve_channel_changed();
        assert_eq!(points()[1], [curve::MIN_GAP, 200.0 / 255.0]);

        // A press on nothing it can add a point at: none selected.
        app.invoke_curve_press(0.005, 0.9);
        app.invoke_curve_release();
        assert_eq!(points().len(), 3);
        assert_eq!(app.get_curve_selected(), -1);
        assert_eq!(app.get_curve_point_in(), "");
        // Selected again, then deleted: none selected.
        app.invoke_curve_press(points()[1][0], points()[1][1]);
        app.invoke_curve_release();
        assert_eq!(app.get_curve_selected(), 1);
        app.invoke_curve_double(points()[1][0], points()[1][1]);
        assert_eq!(points().len(), 2);
        assert_eq!(app.get_curve_selected(), -1);
    }

    fn image_bytes(img: &slint::Image) -> Vec<u8> {
        img.to_rgba8()
            .map(|b| b.as_bytes().to_vec())
            .unwrap_or_default()
    }

    /// A histogram with something in every bin, as the analysis reads
    /// one back: red, green and blue, 256 bins each.
    fn some_bins(lift: u32) -> Vec<u32> {
        (0..768).map(|i| (i % 256) as u32 * lift + 5).collect()
    }

    /// A window on a picture with one mask, of `shape`, and the last
    /// analysis's histogram in hand, a mask's (taken before every
    /// curve); the Masks tab showing, nothing chosen yet.
    fn a_mask_of(shape: &str, bins: &[u32]) -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
        use crate::testing;
        let app = testing::window(1);
        let (state, worker) = testing::state_for(&app, testing::folder(1));
        app.invoke_select(0);
        {
            let mut st = state.borrow_mut();
            st.current = Some(0);
            st.develop.source_size = (1200, 800);
            st.develop.edit.adjustments.push(greycard_edit::Adjustment {
                id: 1,
                name: "Mask 1".into(),
                enabled: true,
                mask: greycard_edit::mask::Mask {
                    components: vec![greycard_edit::mask::Component {
                        shape: greycard_edit::mask::Shape::of_kind(shape),
                        ..Default::default()
                    }],
                    invert: false,
                    ..Default::default()
                },
                look: Default::default(),
                quick_brush: None,
                opacity: 1.0,
            });
            st.develop.bins = Some((Tap::BeforeCurves, None, bins.to_vec()));
        }
        app.set_panel_tab("Masks".into());
        app.invoke_tab_changed("Masks".into());
        app.set_curve_mode("Point".into());
        app.set_curve_channel("RGB".into());
        (app, state, worker)
    }

    /// A mask chosen and its Curves opened: the editor has the last
    /// histogram behind it at once, with no slider or point touched.
    /// Choosing the mask redraws the editor for the mask's curve while
    /// the state is held, and the histogram was read through a second
    /// borrow that found nothing, so the editor stood bare until the
    /// next analysis, which a switch of target alone does not bring.
    /// Back on the global look, that histogram is a mask's input, not
    /// the global curve's, and the editor stands bare until its own.
    #[test]
    fn a_masks_curve_editor_has_its_histogram_when_shown() {
        let frame = some_bins(3);
        let (app, state, _worker) = a_mask_of("Radial", &frame);
        let bare = image_bytes(&draw_curve(&app, None));
        let drawn = image_bytes(&draw_curve(&app, Some(&frame)));
        assert_ne!(bare, drawn, "the histogram draws");

        app.invoke_target_changed(1);
        app.set_collapsed_curves(false);
        assert_eq!(state.borrow().develop.target, Some(0));
        assert_eq!(app.get_target(), 1);
        assert!(!app.get_collapsed_curves());
        assert_eq!(
            image_bytes(&app.get_curve_image()),
            drawn,
            "the mask's curve editor stood without its histogram"
        );

        // The global curve, by the Develop tab: the mask's histogram
        // is not its input.
        app.set_panel_tab("Develop".into());
        app.invoke_tab_changed("Develop".into());
        assert_eq!(state.borrow().develop.target, None);
        assert_eq!(
            image_bytes(&app.get_curve_image()),
            bare,
            "the global curve drawn over the mask's histogram"
        );
    }

    /// Bins of another tap are never drawn, whichever way the editor
    /// comes to another curve: the global look's histogram behind a
    /// mask's curve once the mask is chosen, or a point curve's behind
    /// R/G or B/Y, or theirs behind a point curve, by the channel or
    /// the mode. Back where they were taken, they draw again.
    #[test]
    fn bins_of_another_tap_are_never_drawn_behind_the_curve() {
        let frame = some_bins(3);
        let (app, state, _worker) = a_mask_of("Radial", &frame);
        app.set_panel_tab("Develop".into());
        app.invoke_tab_changed("Develop".into());
        state.borrow_mut().develop.bins = Some((Tap::BeforeGlobalCurves, None, frame.clone()));
        app.invoke_curve_channel_changed();
        let shown = || image_bytes(&app.get_curve_image());
        let drawn = image_bytes(&draw_curve(&app, Some(&frame)));
        assert_eq!(shown(), drawn, "the global curve over its own histogram");

        for color in ["R/G", "B/Y"] {
            app.set_curve_channel(color.into());
            app.invoke_curve_channel_changed();
            assert_eq!(
                shown(),
                image_bytes(&draw_curve(&app, None)),
                "{color} drawn over the point curves' input"
            );
        }
        app.set_curve_channel("RGB".into());
        app.invoke_curve_channel_changed();
        assert_eq!(shown(), drawn, "back on the master");
        state.borrow_mut().develop.bins = Some((Tap::AfterCurves, None, frame.clone()));
        app.invoke_curve_mode_changed();
        assert_eq!(
            shown(),
            image_bytes(&draw_curve(&app, None)),
            "the master drawn over the color curves' input"
        );

        // The global look's histogram, and a mask chosen.
        state.borrow_mut().develop.bins = Some((Tap::BeforeGlobalCurves, None, frame.clone()));
        app.set_panel_tab("Masks".into());
        app.invoke_tab_changed("Masks".into());
        app.invoke_target_changed(1);
        app.set_collapsed_curves(false);
        assert_eq!(state.borrow().develop.target, Some(0));
        assert_eq!(
            shown(),
            image_bytes(&draw_curve(&app, None)),
            "the mask's curve drawn over the global curve's input"
        );
    }

    /// Weighed by the selection, the editor's histogram is the chosen
    /// mask's: one weighed by another mask is not drawn behind the
    /// curve, nor one weighed once the toggle no longer weighs. Back
    /// where it was taken, it draws again.
    #[test]
    fn bins_of_another_weighing_are_never_drawn_behind_the_curve() {
        // A mask of a kind, not a control found by its words.
        let radial = "Radial";
        let frame = some_bins(3);
        let (app, state, _worker) = a_mask_of(radial, &frame);
        {
            let mut st = state.borrow_mut();
            let mut second = st.develop.edit.adjustments[0].clone();
            second.id = 2;
            second.name = "Mask 2".into();
            st.develop.edit.adjustments.push(second);
        }
        app.set_scope_selection(true);
        app.invoke_target_changed(1);
        app.set_collapsed_curves(false);
        // The analysis weighed by the first mask lands.
        let weighed = some_bins(1);
        crate::panel::startup::bins_read(
            &mut state.borrow_mut(),
            &app,
            Tap::BeforeCurves,
            Some(0),
            weighed.clone(),
        );
        let shown = || image_bytes(&app.get_curve_image());
        let drawn = image_bytes(&draw_curve(&app, Some(&weighed)));
        assert_eq!(shown(), drawn, "the first mask's own histogram");

        app.invoke_target_changed(2);
        assert_eq!(state.borrow().develop.target, Some(1));
        assert_eq!(
            shown(),
            image_bytes(&draw_curve(&app, None)),
            "the second mask's curve drawn over the first's weighing"
        );

        app.invoke_target_changed(1);
        assert_eq!(shown(), drawn, "back on the first mask");
        app.set_scope_selection(false);
        assert_eq!(
            backdrop(&app, &state.borrow().develop),
            None,
            "the whole frame's input drawn as the mask's weighing"
        );
    }

    /// While the Original shows, the histogram read is the Original's
    /// picture's, not what the edit's curves take in: the editor keeps
    /// the edit's.
    #[test]
    fn the_originals_histogram_is_never_drawn_behind_the_curve() {
        // A mask of a kind, not a control found by its words.
        let radial = "Radial";
        let frame = some_bins(3);
        let (app, state, _worker) = a_mask_of(radial, &frame);
        app.set_panel_tab("Develop".into());
        app.invoke_tab_changed("Develop".into());
        app.set_collapsed_curves(false);
        crate::panel::startup::bins_read(
            &mut state.borrow_mut(),
            &app,
            Tap::BeforeGlobalCurves,
            None,
            frame.clone(),
        );
        let drawn = image_bytes(&draw_curve(&app, Some(&frame)));
        assert_eq!(image_bytes(&app.get_curve_image()), drawn);

        {
            let mut st = state.borrow_mut();
            st.develop.original.on = true;
            st.develop.original.edit = Some(greycard_edit::Edit::default());
            assert!(crate::panel::original::shown(&st).is_some());
        }
        crate::panel::startup::bins_read(
            &mut state.borrow_mut(),
            &app,
            Tap::BeforeGlobalCurves,
            None,
            some_bins(1),
        );
        assert_eq!(
            image_bytes(&app.get_curve_image()),
            drawn,
            "the edit's curve drawn over the Original's histogram"
        );
        assert_eq!(
            backdrop(&app, &state.borrow().develop),
            Some(frame.as_slice())
        );
    }

    /// A learned mask still being made when its curve editor is shown:
    /// the editor has the picture's histogram meanwhile, the raster's
    /// landing does not take it away, the landing changes the locals
    /// the analysis is keyed on (so a new one is read with no touch),
    /// and that read is what the editor then shows.
    #[test]
    fn a_masks_curve_editor_follows_its_raster_landing() {
        use crate::panel::mask::bake_locals;
        use std::sync::Arc;

        let frame = some_bins(3);
        let (app, state, _worker) = a_mask_of("Sky", &frame);
        app.invoke_target_changed(1);
        app.set_collapsed_curves(false);
        let drawn = image_bytes(&draw_curve(&app, Some(&frame)));
        assert_eq!(image_bytes(&app.get_curve_image()), drawn);

        let locals = |state: &Rc<Shared>| {
            let mut st = state.borrow_mut();
            let st = &mut *st;
            bake_locals(
                &st.develop.edit,
                &mut st.develop.rasters,
                &mut st.develop.learned,
                2.0 / 3.0,
                None,
            )
            .0
        };
        let waiting = locals(&state);
        assert!(waiting[0].rasters[0].is_none(), "the sky is not made yet");

        crate::panel::deliver::deliver(
            &app,
            crate::worker::Outcome::Mask {
                key: (1, 0),
                shape: greycard_edit::mask::Shape::of_kind("Sky"),
                file: None,
                raster: Arc::new(greycard_edit::brush::Raster::from_data(
                    1.0,
                    4,
                    vec![255; 16],
                )),
                provider: Some("CPU"),
                seconds: 0.1,
                note: None,
                part: None,
            },
        );
        assert_eq!(
            image_bytes(&app.get_curve_image()),
            drawn,
            "the raster's landing took the histogram away"
        );
        let landed = locals(&state);
        assert!(landed[0].rasters[0].is_some());
        assert_ne!(waiting, landed, "the analysis would not be read again");

        // The analysis read again, weighed by the sky now there.
        let weighed = some_bins(1);
        crate::panel::startup::bins_read(
            &mut state.borrow_mut(),
            &app,
            Tap::BeforeCurves,
            None,
            weighed.clone(),
        );
        assert_eq!(
            image_bytes(&app.get_curve_image()),
            image_bytes(&draw_curve(&app, Some(&weighed)))
        );
        assert_eq!(
            backdrop(&app, &state.borrow().develop),
            Some(weighed.as_slice())
        );
    }

    /// A histogram of one level a channel: red at `r`, green at `g`,
    /// blue at `b`, `n` pixels each.
    fn spikes(r: usize, g: usize, b: usize, n: u32) -> Vec<u32> {
        let mut bins = vec![0; 768];
        bins[r] += n;
        bins[256 + g] += n;
        bins[512 + b] += n;
        bins
    }

    /// Curves with a parametric curve and a red curve that both move
    /// the middle.
    fn lifted() -> Curves {
        Curves {
            parametric: Parametric {
                darks: 0.6,
                lights: 0.6,
                ..Default::default()
            },
            red: vec![[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]],
            ..Default::default()
        }
    }

    /// The level a channel's counts sit at on the whole: their mean.
    fn mean_level(bins: &[f32], c: usize) -> f32 {
        let row = &bins[c * 256..c * 256 + 256];
        let total: f32 = row.iter().sum();
        row.iter()
            .enumerate()
            .map(|(i, n)| i as f32 * n)
            .sum::<f32>()
            / total
    }

    /// Each curve is drawn over what it takes in: the parametric over
    /// the histogram before every curve; a channel's curve over it
    /// moved by the parametric; the master over it moved by the
    /// parametric and each channel's own curve; the color curves over
    /// it moved by the master as well. Every count is kept, moved to
    /// where the curves before put its level.
    #[test]
    fn each_curve_is_drawn_over_what_it_takes_in() {
        let curves = lifted();
        let before = spikes(128, 128, 128, 7);
        let as_is: Vec<f32> = before.iter().map(|&n| n as f32).collect();
        let at = |curve| histogram_taken_in(&curves, curve, &before);
        assert_eq!(at(None), as_is, "the parametric is first");
        let mid = 128.0 / 255.0;
        let p = curves.parametric.at(mid) * 255.0;
        assert!(p > 132.0, "the parametric lifts the middle: {p}");
        let near =
            |a: f32, b: f32, what: &str| assert!((a - b).abs() < 1.0, "{what}: {a} against {b}");
        for c in [Channel::Red, Channel::Green, Channel::Blue] {
            let shown = at(Some(c));
            let total: f32 = shown.iter().sum();
            assert!((total - 21.0).abs() < 1e-3, "{c:?}: {total} counts");
            for k in 0..3 {
                near(mean_level(&shown, k), p, &format!("{c:?}, channel {k}"));
            }
        }
        let master = at(Some(Channel::Rgb));
        let red = curve::evaluate(&curves.red, p / 255.0) * 255.0;
        near(mean_level(&master, 0), red, "red past its own curve");
        near(mean_level(&master, 1), p, "green's own is the line");
        assert!(mean_level(&master, 0) > mean_level(&master, 1) + 10.0);
        // The color curves' histogram is taken past every point curve
        // already, the masks' with the global look's: it is drawn as
        // it comes.
        assert_eq!(at(Some(Channel::RedGreen)), as_is);
        assert_eq!(at(Some(Channel::BlueYellow)), as_is);
        // Switched off, every curve is over the histogram as it is.
        let off = Curves {
            enabled: false,
            ..lifted()
        };
        for curve in [
            None,
            Some(Channel::Rgb),
            Some(Channel::Red),
            Some(Channel::BlueYellow),
        ] {
            assert_eq!(histogram_taken_in(&off, curve, &before), as_is);
        }
    }

    /// A curve ahead that stretches a range spreads each level over
    /// the levels it lands on, so the histogram behind the next has no
    /// gaps where the stretch is: every level between where the first
    /// and the last of a full histogram land holds something.
    #[test]
    fn a_stretch_ahead_leaves_no_gaps() {
        let curves = lifted();
        let full = vec![100u32; 768];
        let shown = histogram_taken_in(&curves, Some(Channel::Red), &full);
        let to = |v: f32| (curves.parametric.at(v) * 255.0).round() as usize;
        let (lo, hi) = (to(2.0 / 255.0), to(253.0 / 255.0));
        assert!(hi - lo > 200);
        let empty: Vec<usize> = (lo..=hi).filter(|&j| shown[j] <= 0.0).collect();
        assert!(empty.is_empty(), "gaps at {empty:?}");
        let total: f32 = shown[..256].iter().sum();
        assert!((total - 25_600.0).abs() < 0.5, "{total} counts");
    }

    /// The editor's histogram follows the curve shown: a parametric
    /// curve set moves the point curve's backdrop, and a red curve set
    /// moves the master's but not the parametric's.
    #[test]
    fn the_editor_draws_the_histogram_its_curve_takes_in() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        let before = some_bins(2);
        let draw = |mode: &str, channel: &str| {
            app.set_curve_mode(mode.into());
            app.set_curve_channel(channel.into());
            image_bytes(&draw_curve(&app, Some(&before)))
        };
        let plain_red = draw("Point", "Red");
        let plain_parametric = draw(PARAMETRIC, "RGB");
        set_panel_parametric(&app, &lifted().parametric);
        assert_ne!(
            draw("Point", "Red"),
            plain_red,
            "the red curve's ground moved"
        );
        set_panel_parametric(&app, &Parametric::default());
        let plain_master = draw("Point", "RGB");
        set_curve_points(&app, Channel::Red, &lifted().red);
        assert_ne!(
            draw("Point", "RGB"),
            plain_master,
            "the master's ground moved"
        );
        assert_eq!(
            draw(PARAMETRIC, "RGB"),
            plain_parametric,
            "the parametric's did not"
        );
    }

    /// The editor's picture is drawn at the editor's own size: its
    /// width as laid out at the window's scale, a pixel of the picture
    /// to a pixel of the screen, and drawn again at a new width.
    #[test]
    fn the_editor_is_drawn_at_its_own_size() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.set_curve_side(300.0);
        let picture = draw_curve(&app, Some(&some_bins(1)));
        let size = picture.size();
        assert_eq!((size.width, size.height), (300, 300));
        app.set_curve_side(410.0);
        app.invoke_curve_resized();
        let size = app.get_curve_image().size();
        assert_eq!((size.width, size.height), (410, 410));
    }

    /// The editor reports its width in physical pixels: on a screen of
    /// another scale, the same panel reports the new size, and its
    /// picture is drawn again at it.
    #[test]
    fn a_scale_change_draws_the_editor_again_at_its_new_size() {
        use crate::testing;
        let app = testing::window(1);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.invoke_select(0);
        app.set_panel_tab("Develop".into());
        app.set_collapsed_curves(false);
        testing::settle(&app);
        let before = app.get_curve_side();
        assert!(before > 64.0, "laid out at {before}");
        app.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
        testing::settle(&app);
        let after = app.get_curve_side();
        assert!(
            (after - 2.0 * before).abs() < 2.0,
            "{before} physical pixels at 1x, {after} at 2x"
        );
        let size = app.get_curve_image().size();
        assert_eq!(
            size.width,
            after.round() as u32,
            "drawn again at the new size"
        );
    }

    /// A curve ahead that clips piles everything past its end on the
    /// black or the white: the bars keep their height, set by the
    /// levels between. A red curve with its black point slid to 0.3
    /// over a flat histogram, under the master: red's middle bars stand
    /// near green's and blue's, not a tenth of them.
    #[test]
    fn a_curve_ahead_that_clips_leaves_the_bars_their_height() {
        let curves = Curves {
            red: vec![[0.3, 0.0], [1.0, 1.0]],
            ..Default::default()
        };
        let flat = vec![100u32; 768];
        let shown = histogram_taken_in(&curves, Some(Channel::Rgb), &flat);
        let inner = histogram_taken_in(&curves, Some(Channel::Rgb), &unclipped(&flat));
        assert!(inner[0] > 5_000.0, "the black point piles up the shadows");
        let peak = backdrop_peak(&inner, &[0, 1, 2]);
        let mid = shown[128] / peak;
        assert!(mid > 0.6, "red's middle at {mid} of the peak");
        assert!((shown[256 + 128] / peak - 1.0).abs() < 0.05, "green's");
    }

    /// The curve dropper lands where the pixel's tone stands in the
    /// backdrop: on a channel's curve, its value past the parametric;
    /// on the master, the luminance of its values past the parametric
    /// and each channel's own curve. A histogram of that one pixel,
    /// moved as the editor moves it, sits where the dropper puts its
    /// point.
    #[test]
    fn the_dropper_lands_on_its_tone_in_the_backdrop() {
        let curves = lifted();
        let encoded = [0.5, 0.4, 0.3];
        let picked = finish::Picked {
            hue: 0.0,
            encoded,
            luma: finish::encoded_luma(encoded),
            lightness: 0.5,
            shown_hue: 0.0,
            shown_chroma: 0.0,
        };
        let level = |v: f32| (v * 255.0).round() as usize;
        let one = spikes(level(0.5), level(0.4), level(0.3), 1);
        for (c, channel) in [Channel::Red, Channel::Green, Channel::Blue]
            .into_iter()
            .enumerate()
        {
            let tone = picked_tone(&curves, channel, &picked);
            let moved = histogram_taken_in(&curves, Some(channel), &one);
            let at = mean_level(&moved, c);
            assert!(
                (tone * 255.0 - at).abs() < 1.0,
                "{channel:?}: {tone} against the spike at {at}"
            );
            assert!(
                (tone - encoded[c]).abs() > 0.02,
                "{channel:?}: the curves ahead moved it"
            );
        }
        let tone = picked_tone(&curves, Channel::Rgb, &picked);
        let moved = histogram_taken_in(&curves, Some(Channel::Rgb), &one);
        let spikes = [0, 1, 2].map(|c| mean_level(&moved, c) / 255.0);
        let expected = finish::encoded_luma(spikes);
        assert!(
            (tone - expected).abs() < 0.01,
            "the master: {tone} against {expected}"
        );
        assert!(
            (tone - picked.luma).abs() > 0.02,
            "the curves ahead moved it"
        );
    }

    /// The editor's histogram is taken where its curve reads: a color
    /// curve's past every point curve, a mask's point curves before
    /// every curve, the global look's past the masks'.
    #[test]
    fn the_histogram_is_taken_where_the_curve_shown_reads() {
        use crate::testing;
        let app = testing::window(1);
        app.set_curve_mode("Point".into());
        app.set_curve_channel("RGB".into());
        assert_eq!(histogram_tap(&app, None), Tap::BeforeGlobalCurves);
        assert_eq!(histogram_tap(&app, Some(0)), Tap::BeforeCurves);
        app.set_curve_mode(PARAMETRIC.into());
        assert_eq!(histogram_tap(&app, Some(0)), Tap::BeforeCurves);
        app.set_curve_mode("Point".into());
        for color in ["R/G", "B/Y"] {
            app.set_curve_channel(color.into());
            assert_eq!(histogram_tap(&app, None), Tap::AfterCurves);
            assert_eq!(histogram_tap(&app, Some(0)), Tap::AfterCurves);
        }
    }

    /// The points are discs: the black and white points' whole handles
    /// at the corners, white within a dark rim, and the selected point
    /// ringed in the accent at least two pixels wide.
    #[test]
    fn the_points_show_whole_and_the_selected_ring_is_two_pixels() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.set_curve_side(256.0);
        app.set_curve_mode("Point".into());
        app.set_curve_channel("RGB".into());
        set_curve_points(&app, Channel::Rgb, &[[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]]);
        select_point(&app, Some(1));
        let picture = draw_curve(&app, None).to_rgba8().unwrap();
        let (n, scale) = curve_raster(&app);
        let at = |x: usize, y_up: usize| {
            let p = picture.as_slice()[(n - 1 - y_up) * n + x];
            [p.r, p.g, p.b]
        };
        let radius = (4.0 * scale).round() as usize;
        // The black point's center, a radius in from the corner, is
        // white; so is the white point's.
        assert_eq!(at(radius, radius), [0xff; 3], "the black point's handle");
        assert_eq!(
            at(n - 1 - radius, n - 1 - radius),
            [0xff; 3],
            "the white point's"
        );
        // Across the selected point from its center out: white, then
        // the accent, two pixels or more of it all but whole (its edges
        // are anti-aliased into the white and the ground), then not.
        let c = (0.5 * (n - 1) as f32).round() as usize;
        let accent = (0..(8.0 * scale) as usize)
            .filter(|&dx| {
                let [r, _, b] = at(c + dx, c);
                b >= 0xe0 && r <= 0x90
            })
            .count();
        assert_eq!(at(c, c), [0xff; 3], "the selected point's middle");
        assert!(accent >= 2, "{accent} pixels of the accent ring");
        // Under Lambda's orange accent, the ring is orange.
        app.global::<crate::Theme>().set_name("Lambda".into());
        let picture = draw_curve(&app, None).to_rgba8().unwrap();
        let at = |x: usize, y_up: usize| {
            let p = picture.as_slice()[(n - 1 - y_up) * n + x];
            [p.r, p.g, p.b]
        };
        let orange = (0..(8.0 * scale) as usize)
            .filter(|&dx| {
                let [r, _, b] = at(c + dx, c);
                r >= 0xe0 && b <= 0x60
            })
            .count();
        assert!(orange >= 2, "{orange} pixels of Lambda's ring");
    }

    /// The editor's histogram is taken only while the CURVES section
    /// shows: open, on the Develop tab or on Masks with a mask chosen,
    /// the panel up.
    #[test]
    fn the_curves_histogram_is_taken_while_the_section_shows() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.invoke_select(0);
        app.set_panel_tab("Develop".into());
        app.set_collapsed_curves(false);
        assert!(curves_shown(&app));
        app.set_collapsed_curves(true);
        assert!(!curves_shown(&app), "folded");
        app.set_collapsed_curves(false);
        app.set_right_hidden(true);
        assert!(!curves_shown(&app), "the panel put away");
        app.set_right_hidden(false);
        app.set_panel_tab("Masks".into());
        app.set_target(0);
        assert!(!curves_shown(&app), "Masks with no mask chosen");
        app.set_target(1);
        assert!(curves_shown(&app), "a mask's curves");
        app.set_panel_tab("Crop".into());
        assert!(!curves_shown(&app), "Crop");
    }

    /// The clipping lamps read the scopes' own bins, at the export's
    /// end; the curve editor's histogram, taken before the curves,
    /// leaves them alone.
    #[test]
    fn the_clipping_lamps_read_the_scopes_bins_not_the_editors() {
        use crate::testing;
        let app = testing::window(1);
        let (state, _worker) = testing::state_for(&app, testing::folder(1));
        crate::panel::startup::clipping_read(&app, &spikes(0, 128, 255, 5));
        assert!(app.get_clip_shadows_lit() && app.get_clip_highlights_lit());
        crate::panel::startup::bins_read(
            &mut state.borrow_mut(),
            &app,
            Tap::BeforeGlobalCurves,
            None,
            spikes(128, 128, 128, 5),
        );
        assert!(
            app.get_clip_shadows_lit() && app.get_clip_highlights_lit(),
            "the editor's histogram put the lamps out"
        );
    }

    /// A window on a frame with the parametric curve in the editor,
    /// and what keeps it alive.
    fn parametric_editor() -> (App, Rc<Shared>, Rc<Worker>) {
        use crate::testing;
        let app = testing::window(1);
        let (state, worker) = testing::state_for(&app, testing::folder(1));
        app.invoke_select(0);
        app.set_curve_side(256.0);
        app.set_curve_mode(PARAMETRIC.into());
        app.invoke_curve_mode_changed();
        (app, state, worker)
    }

    /// The region dead zone, 2 px, on the 256 px editor
    /// `parametric_editor` makes, in the curve's own height.
    const DEAD: f32 = 2.0 / 256.0;

    /// What Shift leaves of a region's travel.
    const FINE: f32 = 0.1;

    /// A press that slips inside the dead zone is no edit, up or down,
    /// and the drag past it starts from the zone's edge with no jump.
    #[test]
    fn a_region_drag_starts_past_its_dead_zone() {
        let (app, _state, _worker) = parametric_editor();
        let changes = Rc::new(Cell::new(0));
        {
            let changes = changes.clone();
            app.on_view_changed(move || changes.set(changes.get() + 1));
        }
        for slip in [1.0 / 256.0, -1.0 / 256.0, DEAD, -DEAD] {
            app.invoke_curve_press(0.38, 0.5);
            app.invoke_curve_move(0.38, 0.5 + slip);
            app.invoke_curve_release();
            assert_eq!(amounts(&app), [0.0; 4], "a slip of {slip}");
        }
        assert_eq!(changes.get(), 0, "no slip was an edit");
        let span = curve::REACH * 0.25;
        for (to, want) in [(0.5 + 3.0 / 256.0, 1.0), (0.5 - 3.0 / 256.0, -1.0)] {
            app.invoke_curve_press(0.38, 0.5);
            app.invoke_curve_move(0.38, to);
            let got = amounts(&app)[1];
            let pixel = 1.0 / 256.0 / span * want;
            assert!((got - pixel).abs() < 1e-4, "one pixel past: {got}");
            // Back inside the zone, the drag is still on.
            app.invoke_curve_move(0.38, 0.5);
            let got = amounts(&app)[1];
            assert!((got + DEAD / span * want).abs() < 1e-4, "{got}");
            app.invoke_curve_release();
            app.invoke_curve_double(0.38, 0.5);
        }
        // Twice the scale is the same zone: 2 px of the 256 the editor
        // is wide, now 512 physical.
        app.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
        app.set_curve_side(512.0);
        app.invoke_curve_press(0.38, 0.5);
        app.invoke_curve_move(0.38, 0.5 + 1.5 / 256.0);
        assert_eq!(amounts(&app), [0.0; 4], "inside the zone at 2x");
        app.invoke_curve_move(0.38, 0.5 + 3.0 / 256.0);
        let got = amounts(&app)[1];
        assert!((got - 1.0 / 256.0 / span).abs() < 1e-4, "at 2x: {got}");
        app.invoke_curve_release();
    }

    /// Shift moves a region a tenth as far. When Shift changes
    /// mid-drag, the amount carries on from where it is.
    #[test]
    fn shift_makes_a_region_drag_fine() {
        let (app, _state, _worker) = parametric_editor();
        let span = curve::REACH * 0.25;
        let near = |got: f32, want: f32| assert!((got - want).abs() < 1e-4, "{got} for {want}");
        app.set_curve_fine(true);
        app.invoke_curve_press(0.38, 0.5);
        app.invoke_curve_move(0.38, 0.5 + DEAD + 0.03);
        let fine = 0.03 / span * FINE;
        near(amounts(&app)[1], fine);
        app.set_curve_fine(false);
        app.invoke_curve_move(0.38, 0.5 + DEAD + 0.03);
        near(amounts(&app)[1], fine);
        app.invoke_curve_move(0.38, 0.5 + DEAD + 0.04);
        near(amounts(&app)[1], fine + 0.01 / span);
        app.set_curve_fine(true);
        app.invoke_curve_move(0.38, 0.5 + DEAD + 0.05);
        near(amounts(&app)[1], fine + 0.01 / span + 0.01 / span * FINE);
        // Fine again from past the slider's end starts at the end,
        // however far past the pointer went.
        app.set_curve_fine(false);
        app.invoke_curve_move(0.38, 2.0);
        app.invoke_curve_move(0.38, 2.5);
        assert_eq!(amounts(&app)[1], 1.0);
        app.set_curve_fine(true);
        app.invoke_curve_move(0.38, 2.49);
        near(amounts(&app)[1], 1.0 - 0.01 / span * FINE);
        app.invoke_curve_release();
        app.invoke_curve_double(0.38, 0.5);

        // Shift gone down inside the dead zone counts from the start.
        app.set_curve_fine(false);
        app.invoke_curve_press(0.38, 0.5);
        app.invoke_curve_move(0.38, 0.5 + DEAD / 2.0);
        app.set_curve_fine(true);
        app.invoke_curve_move(0.38, 0.5 + DEAD + 0.03);
        near(amounts(&app)[1], fine);
        app.invoke_curve_release();
    }

    /// Shift held on the window reaches a drag on the editor itself.
    #[test]
    fn shift_on_the_window_makes_the_editors_drag_fine() {
        use crate::testing;
        use slint::platform::{Key, PointerEventButton, WindowEvent};
        let (app, _state, _worker) = parametric_editor();
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        testing::settle(&app);
        let (at, size) = testing::by_id(&app, "CurvesSection::editor");
        let from = slint::LogicalPosition::new(at.x + size.width * 0.38, at.y + size.height / 2.0);
        // Up the screen 12 px, well short of the region's range.
        let drag = || {
            let button = PointerEventButton::Left;
            let to = slint::LogicalPosition::new(from.x, from.y - 12.0);
            for event in [
                WindowEvent::PointerMoved { position: from },
                WindowEvent::PointerPressed {
                    position: from,
                    button,
                },
                WindowEvent::PointerMoved { position: to },
            ] {
                app.window().dispatch_event(event);
            }
            let got = (amounts(&app)[1], app.get_curve_fine());
            app.window().dispatch_event(WindowEvent::PointerReleased {
                position: to,
                button,
            });
            app.invoke_curve_double(0.38, 0.5);
            got
        };
        let (plain, fine_off) = drag();
        let shift: slint::SharedString = Key::Shift.into();
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: shift.clone(),
        });
        let (fine, fine_on) = drag();
        // Let go ahead of the assertions: the window's keys must not
        // outlive a failed test.
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: shift });
        assert!(!fine_off && fine_on, "the editor says when Shift is down");
        assert!(plain > 0.1 && plain < 1.0, "a plain drag: {plain}");
        assert!((fine - plain * FINE).abs() < 1e-3, "{fine} of {plain}");
    }

    /// Alt during a region drag shows no clipping view, whichever
    /// slider was held before it.
    #[test]
    fn alt_shows_no_clipping_view_during_a_region_drag() {
        let (app, _state, _worker) = parametric_editor();
        let hold = app.global::<crate::SliderHold>();
        let key = |down: bool| {
            let text = slint::platform::Key::Alt.into();
            app.window().dispatch_event(if down {
                slint::platform::WindowEvent::KeyPressed { text }
            } else {
                slint::platform::WindowEvent::KeyReleased { text }
            });
        };
        hold.invoke_hold(crate::AltView::Shadows);
        key(true);
        assert_eq!(app.get_alt_view(), crate::AltView::Shadows, "the slider's");
        hold.set_held(false);
        app.invoke_curve_press(0.38, 0.5);
        let held = hold.get_held();
        let pressed = app.get_alt_view();
        app.invoke_curve_move(0.38, 0.56);
        let moved = app.get_alt_view();
        app.invoke_curve_release();
        // Let go ahead of the assertions: the window's keys must not
        // outlive a failed test.
        key(false);
        assert!(held, "the region is held");
        assert_eq!(pressed, crate::AltView::None, "at the press");
        assert_eq!(moved, crate::AltView::None, "in the drag");
    }

    /// The four amounts as the panel has them, shadows first.
    fn amounts(app: &App) -> [f32; 4] {
        let p = panel_parametric(app);
        [0, 1, 2, 3].map(|r| para_amount(&p, r))
    }

    /// A press on the parametric curve away from a split's foot takes
    /// the region under it, and the curve there follows the pointer up
    /// and down: the others stay, the amount stops at its slider's end
    /// and comes back the way it went, and a double-click puts it back.
    /// It is held as a slider is until it is let go.
    #[test]
    fn a_drag_on_a_parametric_region_moves_its_amount() {
        let (app, _state, _worker) = parametric_editor();
        for (region, x) in [(0, 0.12), (1, 0.38), (2, 0.62), (3, 0.88)] {
            let before = panel_parametric(&app).at(x);
            let hold = app.global::<crate::SliderHold>();
            app.invoke_curve_press(x, 0.5);
            assert!(hold.get_held(), "region {region}: held from the press");
            app.invoke_curve_move(x, 0.53);
            let now = amounts(&app);
            // A quarter wide, the region's middle moves 0.075 at +100.
            // The travel counts from the dead zone's edge.
            let want = (0.03 - DEAD) / (curve::REACH * 0.25);
            assert!(
                (now[region] - want).abs() < 1e-4,
                "region {region}: {now:?}"
            );
            for (other, amount) in now.into_iter().enumerate() {
                assert!(other == region || amount == 0.0, "region {region}: {now:?}");
            }
            assert!(
                panel_parametric(&app).at(x) > before,
                "region {region}: the curve rose under the pointer"
            );
            app.invoke_curve_move(x, 2.0);
            assert_eq!(amounts(&app)[region], 1.0, "kept to the slider's range");
            app.invoke_curve_move(x, 0.53);
            assert!(
                (amounts(&app)[region] - want).abs() < 1e-4,
                "region {region}: back where the pointer had it"
            );
            app.invoke_curve_move(x, 0.47);
            assert!(amounts(&app)[region] < 0.0, "and down past where it began");
            app.invoke_curve_release();
            assert!(!hold.get_held(), "region {region}: let go");
            app.invoke_curve_double(x, 0.5);
            assert_eq!(amounts(&app), [0.0; 4], "region {region}: put back");
        }
    }

    /// A region drag is an edit at every move, and a press let go
    /// without one is none.
    #[test]
    fn a_region_drag_is_an_edit_at_each_move() {
        let (app, _state, _worker) = parametric_editor();
        let changes = Rc::new(Cell::new(0));
        {
            let changes = changes.clone();
            app.on_view_changed(move || changes.set(changes.get() + 1));
        }
        app.invoke_curve_press(0.38, 0.5);
        app.invoke_curve_release();
        assert_eq!(changes.get(), 0, "a click changes nothing");
        app.invoke_curve_press(0.38, 0.5);
        app.invoke_curve_move(0.38, 0.52);
        app.invoke_curve_move(0.38, 0.52);
        app.invoke_curve_move(0.38, 0.54);
        app.invoke_curve_release();
        assert_eq!(changes.get(), 2, "one for each move that moved it");
    }

    /// A region drag whose hold ended without its release (its frame
    /// or its tab left) moves nothing more.
    #[test]
    fn a_region_drag_ends_with_its_hold() {
        let (app, state, _worker) = parametric_editor();
        app.invoke_curve_press(0.38, 0.5);
        app.invoke_curve_move(0.38, 0.52);
        let had = amounts(&app);
        assert!(had[1] > 0.0);
        crate::panel::edit::hold_dropped(&app);
        app.invoke_curve_move(0.38, 0.56);
        assert_eq!(amounts(&app), had, "the drag went with the hold");
        assert!(state.borrow().develop.para_drag.is_none());
        app.invoke_curve_release();
        assert_eq!(amounts(&app), had);
    }

    /// A narrow region's amount does not run its whole range in a few
    /// pixels: the travel for 100 has a floor.
    #[test]
    fn a_narrow_region_is_no_quicker_than_the_floor() {
        let (app, _state, _worker) = parametric_editor();
        let foot = SPLIT_HANDLE_Y / 2.0;
        app.invoke_curve_press(0.25, foot);
        app.invoke_curve_move(0.0, foot);
        app.invoke_curve_release();
        let width = panel_parametric(&app).ordered_splits()[0];
        assert!(curve::REACH * width < MIN_DRAG_SPAN, "narrow: {width}");
        app.invoke_curve_press(width / 2.0, 0.5);
        app.invoke_curve_move(width / 2.0, 0.5 + DEAD + MIN_DRAG_SPAN / 2.0);
        app.invoke_curve_release();
        assert!((amounts(&app)[0] - 0.5).abs() < 1e-4, "{:?}", amounts(&app));
    }

    /// The panel's own parts: the pointer on a parametric slider shows
    /// its region's name and value on the curve, and off it none.
    #[test]
    fn a_parametric_slider_under_the_pointer_names_its_region() {
        use crate::testing;
        let (app, state, _worker) = parametric_editor();
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        app.set_para_lights(0.4);
        let move_to = |x: f32, y: f32| {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                    position: slint::LogicalPosition::new(x, y),
                });
        };
        let (at, size) = testing::by_id(&app, "CurvesSection::lights-slider");
        move_to(at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert_eq!(app.get_para_hover(), 2);
        // What the region brings in is built on the next event.
        move_to(at.x + size.width / 2.0 + 1.0, at.y + size.height / 2.0);
        // Read where it stands: the helpers that settle the window
        // move the pointer off the slider.
        let words = |id: &str| {
            i_slint_backend_testing::ElementHandle::find_by_element_id(&app, id)
                .next()
                .map(|e| testing::words_of(&e))
        };
        assert_eq!(
            words("CurvesSection::para-name"),
            Some(crate::tr!("Lights").to_string())
        );
        assert_eq!(words("CurvesSection::para-value"), Some("+40".into()));
        move_to(at.x + size.width / 2.0, at.y - 400.0);
        assert_eq!(app.get_para_hover(), -1);
        move_to(at.x + size.width / 2.0 + 1.0, at.y - 400.0);
        assert_eq!(words("CurvesSection::para-name"), None);

        // The tab left with a region shown, and come back to with the
        // pointer elsewhere: none is shown, on the curve or under it.
        app.invoke_curve_hover(true, 0.62, 0.5);
        assert_eq!(app.get_para_hover(), 2);
        for tab in ["Crop", "Develop"] {
            app.set_panel_tab(tab.into());
            app.invoke_tab_changed(tab.into());
            move_to(5.0, 5.0);
            move_to(6.0, 5.0);
        }
        assert_eq!(app.get_para_hover(), -1);
        let drawn = draw_curve(&app, backdrop(&app, &state.borrow().develop));
        let shown = app.get_curve_image();
        assert_eq!(shown.size(), drawn.size());
        assert!(
            image_bytes(&shown) == image_bytes(&drawn),
            "the curve was drawn again without the band"
        );
    }

    /// At a split's foot a press takes the split, and a double-click
    /// there puts it back. Higher up the same line, the press takes
    /// the region.
    #[test]
    fn a_split_is_taken_at_its_foot_and_the_region_above_it() {
        let (app, _state, _worker) = parametric_editor();
        let foot = SPLIT_HANDLE_Y / 2.0;
        app.invoke_curve_press(0.26, foot);
        app.invoke_curve_move(0.32, foot);
        app.invoke_curve_release();
        let p = panel_parametric(&app);
        assert!(
            (p.ordered_splits()[0] - 0.32).abs() < 1e-4,
            "{:?}",
            p.splits
        );
        assert_eq!(amounts(&app), [0.0; 4], "no amount moved");
        // The same line, above the foot: the darks, to its right.
        app.invoke_curve_press(0.33, 0.5);
        app.invoke_curve_move(0.33, 0.6);
        app.invoke_curve_release();
        let p = panel_parametric(&app);
        assert!(
            (p.ordered_splits()[0] - 0.32).abs() < 1e-4,
            "the split stayed"
        );
        assert!(p.darks > 0.0 && p.shadows == 0.0, "{:?}", amounts(&app));
        // A double-click at the foot puts the split back and leaves
        // the amount.
        app.invoke_curve_double(0.32, foot);
        let p = panel_parametric(&app);
        assert_eq!(p.ordered_splits()[0], Parametric::DEFAULT_SPLITS[0]);
        assert!(p.darks > 0.0, "the amount is not the split's to put back");
    }

    /// The region under the pointer, on the curve or on its slider, is
    /// the one shown, with its band: none at a split's foot, none once
    /// the pointer has left, none with the section switched off, and
    /// none on the point curve.
    #[test]
    fn the_region_under_the_pointer_is_shown() {
        let (app, _state, _worker) = parametric_editor();
        let plain = image_bytes(&app.get_curve_image());
        for (region, x) in [(0, 0.12), (1, 0.38), (2, 0.62), (3, 0.88)] {
            app.invoke_curve_hover(true, x, 0.5);
            assert_eq!(app.get_para_hover(), region);
            assert_ne!(
                image_bytes(&app.get_curve_image()),
                plain,
                "region {region}: its band is drawn"
            );
        }
        app.invoke_curve_hover(true, 0.25, SPLIT_HANDLE_Y / 2.0);
        assert_eq!(app.get_para_hover(), -1, "a split's foot is no region");
        assert_eq!(
            image_bytes(&app.get_curve_image()),
            plain,
            "the band is gone"
        );
        app.invoke_curve_hover(true, 0.25, 0.5);
        assert_eq!(app.get_para_hover(), 1, "above the foot it is one again");
        app.invoke_curve_hover(false, 0.0, 0.0);
        assert_eq!(app.get_para_hover(), -1);
        // A slider shows its region, and leaving another slider leaves it shown.
        app.invoke_para_slider_hover(3, true);
        assert_eq!(app.get_para_hover(), 3);
        app.invoke_para_slider_hover(2, false);
        assert_eq!(app.get_para_hover(), 3, "another slider's leaving");
        app.invoke_para_slider_hover(3, false);
        assert_eq!(app.get_para_hover(), -1);
        assert_eq!(image_bytes(&app.get_curve_image()), plain);
        // A press shows the region it takes, and a drag let go away
        // from the editor takes it down.
        app.invoke_curve_press(0.62, 0.5);
        assert_eq!(app.get_para_hover(), 2);
        app.invoke_curve_release();
        app.invoke_curve_hover(false, 0.0, 0.0);
        assert_eq!(app.get_para_hover(), -1);
        // A press at a split's foot takes down a slider's region.
        app.invoke_para_slider_hover(1, true);
        app.invoke_curve_press(0.25, SPLIT_HANDLE_Y / 2.0);
        assert_eq!(app.get_para_hover(), -1);
        app.invoke_curve_release();
        // No band with the section switched off.
        let off = |hover: i32| {
            app.set_para_hover(hover);
            image_bytes(&draw_curve(&app, None))
        };
        app.set_curves_enabled(false);
        assert_eq!(off(2), off(-1));
        app.set_curves_enabled(true);
        // Never on the point curve, from the moment it is chosen.
        app.invoke_curve_hover(true, 0.62, 0.5);
        assert_eq!(app.get_para_hover(), 2);
        app.set_curve_mode("Point".into());
        app.invoke_curve_mode_changed();
        assert_eq!(app.get_para_hover(), -1);
        app.invoke_curve_hover(true, 0.62, 0.5);
        assert_eq!(app.get_para_hover(), -1);
    }

    /// A channel's curve is drawn on its own color above the diagonal
    /// and on the opposite color below. The RGB curve's ground has no
    /// color.
    #[test]
    fn a_channels_curve_is_drawn_on_its_colors() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.set_curve_side(256.0);
        app.set_curve_mode("Point".into());
        // Away from the line, the grid, and the end points.
        let grounds = |channel: &str| {
            app.set_curve_channel(channel.into());
            let picture = draw_curve(&app, None).to_rgb8().unwrap();
            let (n, _) = curve_raster(&app);
            let at = |x: f32, y_up: f32| {
                let (x, y) = ((x * n as f32) as usize, (y_up * n as f32) as usize);
                let p = picture.as_slice()[(n - 1 - y) * n + x];
                [p.r as i32, p.g as i32, p.b as i32]
            };
            (at(0.1, 0.9), at(0.9, 0.1), at(0.3, 0.7))
        };
        // Halfway to the corner the tint is well under half the
        // corner's: it gathers there and leaves the middle near grey.
        let (above, below, halfway) = grounds("Red");
        let tint = |p: [i32; 3]| p[0] - 0x14;
        assert!(
            tint(halfway) > 0 && tint(halfway) * 5 < tint(above) * 2,
            "red at the corner {above:?} and halfway {halfway:?}"
        );

        assert!(
            above[0] > above[1] + 20 && above[0] > above[2] + 20,
            "red: {above:?}"
        );
        assert!(
            below[1] > below[0] + 20 && below[2] > below[0] + 20,
            "cyan: {below:?}"
        );
        let (above, below, _) = grounds("Green");
        assert!(
            above[1] > above[0] + 20 && above[1] > above[2] + 20,
            "green: {above:?}"
        );
        assert!(
            below[0] > below[1] + 20 && below[2] > below[1] + 20,
            "magenta: {below:?}"
        );
        let (above, below, _) = grounds("Blue");
        assert!(
            above[2] > above[0] + 20 && above[2] > above[1] + 20,
            "blue: {above:?}"
        );
        assert!(
            below[0] > below[2] + 20 && below[1] > below[2] + 20,
            "yellow: {below:?}"
        );
        let (above, below, _) = grounds("RGB");
        assert_eq!(above, below);
        assert!(
            above[0] == above[1] && above[1] == above[2],
            "no color: {above:?}"
        );
    }

    /// A channel curve's histogram is that channel's and has no color
    /// of its own, so the tint shows through it: it lifts the ground
    /// under it equally in red, green, and blue. The RGB curve's
    /// histograms keep their colors.
    #[test]
    fn a_channel_curves_histogram_is_its_ground_lighter() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.set_curve_side(256.0);
        app.set_curve_mode("Point".into());
        // Each channel tall in a quarter of its own, the red in the
        // shadows, the green and the blue in the two middle ones, and
        // all three low in the highlights.
        let bins: Vec<u32> = (0..768)
            .map(|i| match (i / 256, i % 256) {
                (_, 192..) => 100,
                (c, level) if level / 64 == c => 1000,
                _ => 0,
            })
            .collect();
        // A place in each tall quarter, near the top, and one low in
        // the highlights: away from the grid, the diagonal, the bars'
        // tops, and the end points.
        let (red, green, blue, high) = ((0.1, 0.9), (0.37, 0.9), (0.62, 0.9), (0.9, 0.1));
        let read = |channel: &str, bins: Option<&[u32]>| {
            app.set_curve_channel(channel.into());
            let picture = draw_curve(&app, bins).to_rgb8().unwrap();
            let (n, _) = curve_raster(&app);
            move |(x, y_up): (f32, f32)| {
                let (x, y) = ((x * n as f32) as usize, (y_up * n as f32) as usize);
                let p = picture.as_slice()[(n - 1 - y) * n + x];
                [p.r as i32, p.g as i32, p.b as i32]
            }
        };
        let lift = HISTOGRAM_LIFT as i32;
        for (channel, own, others) in [
            ("Red", red, [green, blue]),
            ("Green", green, [red, blue]),
            ("Blue", blue, [red, green]),
        ] {
            let (with, without) = (read(channel, Some(&bins)), read(channel, None));
            for place in [own, high] {
                let (lit, ground) = (with(place), without(place));
                assert_eq!(
                    lit,
                    ground.map(|v| v + lift),
                    "{channel} at {place:?}: its ground, lighter"
                );
            }
            for place in others {
                assert_eq!(
                    with(place),
                    without(place),
                    "{channel} at {place:?}: another channel's levels"
                );
            }
        }
        let rgb = read("RGB", Some(&bins));
        let (r, g, b) = (rgb(red), rgb(green), rgb(blue));
        assert!(
            r[0] > r[1] && r[0] > r[2],
            "the red histogram is red: {r:?}"
        );
        assert!(g[1] > g[0] && g[1] > g[2], "the green is green: {g:?}");
        assert!(b[2] > b[0] && b[2] > b[1], "the blue is blue: {b:?}");
    }

    /// The diagonal shows over a channel curve's histogram: lighter
    /// than the lifted ground it crosses. The RGB curve's diagonal is
    /// the darker grey it was.
    #[test]
    fn the_diagonal_shows_over_a_channel_curves_histogram() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.set_curve_side(256.0);
        app.set_curve_mode("Point".into());
        let bins = vec![1000u32; 768];
        // The red level on the diagonal, where the ground has no tint,
        // and beside it, with the curve itself moved off the diagonal.
        let levels = |channel: Channel, bins: Option<&[u32]>| {
            app.set_curve_channel(channel.name().into());
            set_curve_points(&app, channel, &[[0.0, 0.0], [0.4, 0.9], [1.0, 1.0]]);
            let picture = draw_curve(&app, bins).to_rgb8().unwrap();
            let (n, _) = curve_raster(&app);
            let at = |x: usize, y_up: usize| picture.as_slice()[(n - 1 - y_up) * n + x].r as i32;
            (at(n * 2 / 5, n * 2 / 5), at(n * 2 / 5 + 6, n * 2 / 5))
        };
        for channel in [Channel::Red, Channel::Green, Channel::Blue] {
            let (on, beside) = levels(channel, Some(&bins));
            assert!(
                on >= beside + 8,
                "{channel:?}: the diagonal {on} over the histogram {beside}"
            );
        }
        assert_eq!(
            levels(Channel::Rgb, None).0,
            0x2c,
            "the RGB curve's diagonal"
        );
    }

    /// A curve bent off its identity, for a channel of either kind.
    fn bent(ch: Channel) -> Vec<Point> {
        let mut points = ch.identity();
        points.insert(1, [0.5, 0.6]);
        points
    }

    /// The point curve's dots: a channel's is on while its curve is
    /// bent, whatever the others are, and off once it is put back.
    #[test]
    fn a_bent_channel_has_its_dot() {
        let app = crate::testing::window(0);
        let dots = || {
            app.get_channel_curves_edited()
                .iter()
                .collect::<Vec<bool>>()
        };
        assert_eq!(dots(), [false; 6], "none before any curve is set");
        for ch in Channel::ALL {
            set_curve_points(&app, ch, &ch.identity());
        }
        assert_eq!(dots(), [false; 6]);
        let mut want = [false; 6];
        for (at, ch) in Channel::ALL.into_iter().enumerate() {
            set_curve_points(&app, ch, &bent(ch));
            want[at] = true;
            assert_eq!(dots(), want, "{ch:?} bent");
        }
        for (at, ch) in Channel::ALL.into_iter().enumerate() {
            set_curve_points(&app, ch, &ch.identity());
            want[at] = false;
            assert_eq!(dots(), want, "{ch:?} put back");
        }
    }

    /// The channels of the row, left to right: their keys and where
    /// each stands.
    fn channel_row(app: &App) -> Vec<(String, f32, f32)> {
        use crate::testing;
        let names: Vec<&str> = Channel::ALL.iter().map(|ch| ch.name()).collect();
        let mut row: Vec<(String, f32, f32)> = testing::all_by_id(app, "Segmented::seg")
            .iter()
            .filter_map(|e| {
                let key = testing::key_of(e)?;
                names
                    .contains(&key.as_str())
                    .then(|| (key, e.absolute_position().x, e.size().width))
            })
            .collect();
        row.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        row
    }

    /// The dots reach the panel: the channel row stands in the order
    /// the dots are given in, an edited channel is described as Edited
    /// to a screen reader and the others are not, and Point is while
    /// any channel is.
    #[test]
    fn the_channel_row_says_which_curves_are_edited() {
        use crate::testing;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        app.invoke_select(0);
        app.set_curve_mode("Point".into());
        app.invoke_curve_mode_changed();
        testing::by_id(&app, "CurvesSection::channel-row");
        let keys: Vec<String> = channel_row(&app).into_iter().map(|c| c.0).collect();
        let names: Vec<&str> = Channel::ALL.iter().map(|ch| ch.name()).collect();
        assert_eq!(keys, names, "the row's order is the dots'");

        let described = |key: &str| {
            testing::keyed(&app, "Segmented::seg", key)
                .unwrap_or_else(|| panic!("no option {key}"))
                .accessible_description()
                .unwrap_or_default()
                .to_string()
        };
        let edited = crate::tr!("Edited").to_string();
        for key in ["Point", "Parametric", "Red", "Green", "B/Y"] {
            assert_eq!(described(key), "", "{key}: nothing edited yet");
        }
        for ch in [Channel::Green, Channel::BlueYellow] {
            set_curve_points(&app, ch, &bent(ch));
        }
        for key in ["Point", "Green", "B/Y"] {
            assert_eq!(described(key), edited, "{key}");
        }
        for key in ["Parametric", "RGB", "Red", "Blue", "R/G"] {
            assert_eq!(described(key), "", "{key}");
        }
        set_curve_points(&app, Channel::Green, &Channel::Green.identity());
        assert_eq!(described("Green"), "");
        assert_eq!(described("Point"), edited, "B/Y is edited still");
        set_curve_points(&app, Channel::BlueYellow, &Channel::BlueYellow.identity());
        assert_eq!(described("Point"), "");
    }

    /// The dots add nothing to the channel row's width or height, so
    /// it fits a narrow panel as well with them as without, in a
    /// language of long names too: no channel moves or widens when
    /// every dot comes on, and the row ends inside the panel. The row's
    /// dots stand one way together: beside the names, clear of the name
    /// and of the option's end, while the tightest option has 12 px
    /// beside its name, and under the names when it does not.
    #[test]
    fn the_channel_rows_dots_take_no_width() {
        use crate::testing;
        use i_slint_backend_testing::ElementHandle;
        let app = testing::window(1);
        let (_state, _worker) = testing::state_for(&app, testing::folder(1));
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        app.invoke_select(0);
        app.set_curve_mode("Point".into());
        app.invoke_curve_mode_changed();
        let (mut beside, mut under) = (0, 0);
        for tag in ["en", "fr", "nl", "pt_BR", "ja", "pl"] {
            let _language = testing::in_language(tag);
            let mut was_beside = false;
            // Each width's first option's width and whether its dots
            // were under, and the first option's name's width.
            let mut widths: Vec<(f32, f32, bool)> = Vec::new();
            let mut name: Option<f32> = None;
            for width in [280.0, 334.0, 460.0] {
                app.set_right_size(width);
                for ch in Channel::ALL {
                    set_curve_points(&app, ch, &ch.identity());
                }
                let (_, plain_size) = testing::by_id(&app, "CurvesSection::channel-row");
                let plain = channel_row(&app);
                assert_eq!(plain.len(), 6, "{tag} at {width}");
                for ch in Channel::ALL {
                    set_curve_points(&app, ch, &bent(ch));
                }
                // The dots are built on the next event, and a query
                // before that finds nothing.
                testing::settle(&app);
                let (row_at, row_size) = testing::by_id(&app, "CurvesSection::channel-row");
                let dotted = channel_row(&app);
                assert_eq!(dotted, plain, "{tag} at {width}: nothing moved");
                assert!(
                    (row_size.height - plain_size.height).abs() < 0.1,
                    "{tag} at {width}: the row is {} tall with its dots and {} without",
                    row_size.height,
                    plain_size.height
                );

                let view = ElementHandle::find_by_element_id(&app, "App::panel-view")
                    .next()
                    .expect("the panel's view");
                let right = view.absolute_position().x + view.size().width;
                let (_, x, w) = dotted.last().unwrap();
                assert!(
                    x + w <= right + 0.5,
                    "{tag} at {width}: the row ends at {}, past the panel's {right}",
                    x + w
                );
                // The row's own elements, not the Parametric and Point
                // row's above it.
                let in_row = |id: &str| -> Vec<(f32, f32, f32, f32)> {
                    let mut found: Vec<_> = ElementHandle::find_by_element_id(&app, id)
                        .map(|e| (e.absolute_position(), e.size()))
                        .filter(|(at, _)| at.y >= row_at.y && at.y <= row_at.y + row_size.height)
                        .map(|(at, size)| (at.x, at.y, size.width, size.height))
                        .collect();
                    found.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                    found
                };
                // Each name's width at its heavier weight, which is what
                // its option is sized by.
                let dots = in_row("Segmented::dot");
                assert_eq!(dots.len(), 6, "{tag} at {width}: a dot in each channel");
                let middle = row_at.y + row_size.height / 2.0;
                let is_under = dots[0].1 + dots[0].3 / 2.0 > middle + 2.0;
                // The chosen channel is the first, drawn at the weight
                // its option is sized by, and a dot beside it starts
                // 4 px after its name. That gives the name's width, and
                // with it the room beside the name at every width.
                let (_, first_x, first_w) = dotted[0];
                widths.push((width, first_w, is_under));
                if !is_under {
                    name = Some(2.0 * (dots[0].0 - 4.0 - (first_x + first_w / 2.0)));
                }
                for ((left, top, size, _), (key, x, w)) in dots.iter().zip(&dotted) {
                    let (right, center) = (left + size, top + size / 2.0);
                    if is_under {
                        let off = (left + right) / 2.0 - (x + w / 2.0);
                        assert!(
                            off.abs() < 1.0,
                            "{tag} at {width}: {key}'s dot is {off} off its name's middle"
                        );
                        assert!(
                            (size - 4.0).abs() < 0.1
                                && top + size < row_at.y + row_size.height - 0.5,
                            "{tag} at {width}: {key}'s dot is {size} wide and ends at {}, in a \
                             row that ends at {}",
                            top + size,
                            row_at.y + row_size.height
                        );
                    } else {
                        assert!(
                            (size - 5.0).abs() < 0.1 && (center - middle).abs() < 0.5,
                            "{tag} at {width}: {key}'s dot is {size} wide at {center}, off the \
                             row's middle at {middle}"
                        );
                        assert!(
                            right + 2.5 <= x + w,
                            "{tag} at {width}: {key}'s dot ends at {right}, with no clear space \
                             before the option's end at {}",
                            x + w
                        );
                    }
                }
                assert!(
                    !(was_beside && is_under),
                    "{tag} at {width}: the dots went under the names in a wider panel"
                );
                if is_under {
                    under += 1;
                } else {
                    was_beside = true;
                    beside += 1;
                }
            }
            // The row has no margin beside its names, so the room is
            // half of what the option has over its name. A room within
            // a pixel of the line may round either way.
            let Some(name) = name else {
                assert_ne!(tag, "en", "English has room beside its names at 460");
                continue;
            };
            for (width, first_w, is_under) in widths {
                let room = (first_w - name) / 2.0;
                if (room - 12.0).abs() > 1.0 {
                    assert_eq!(
                        is_under,
                        room < 12.0,
                        "{tag} at {width}: each option has {room} beside its name"
                    );
                }
            }
        }
        assert!(
            beside > 0 && under > 0,
            "both ways were seen: {beside} beside, {under} under"
        );
    }
}
