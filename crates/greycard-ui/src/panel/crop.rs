use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::tr;
use greycard_edit::geometry::{
    self, Aspect, Crop, FULL_STRENGTH, FourRefused, Geometry, Guide, GuideStroke, GuideTool,
    Guides, Handle, MAX_ANGLE, MAX_DESQUEEZE, MAX_SHEAR, MAX_STRETCH, MAX_TILT,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::panel::viewport::{
    effective_zoom, source_known, source_to_view, view_to_plane, view_to_source,
};
use crate::worker::Worker;
use crate::{App, Shared, State, placeholder, settings};

pub(crate) mod overlay;

/// Put a geometry on the panel.
pub(crate) fn show_geometry(geometry: &Geometry, app: &App) {
    app.set_aspect_held(false);
    app.set_geo_turns(geometry.turns as i32);
    app.set_geo_flip(geometry.flip);
    app.set_geo_angle(geometry.angle);
    app.set_geo_vertical(geometry.vertical);
    app.set_geo_horizontal(geometry.horizontal);
    app.set_geo_stretch(geometry.stretch);
    app.set_geo_shear(geometry.shear);
    app.set_geo_strength(geometry.strength);
    show_desqueeze(app, geometry.desqueeze);
    set_crop(app, geometry.crop);
    show_aspect(app, geometry.aspect);
    app.set_portrait(geometry.portrait);
    app.set_geo_past_edge(geometry.past_edge);
    app.set_geo_fill_edge(geometry.fill_edge);
    app.set_aspect_fitted(aspect_key(geometry.aspect).into());
}

/// Put a desqueeze on the panel: by its name in the list, or as Custom
/// with its number in the box.
fn show_desqueeze(app: &App, by: f32) {
    let named = if by <= 1.0 {
        "Off".to_string()
    } else if geometry::SQUEEZES.contains(&by) {
        by.to_string()
    } else {
        app.set_desqueeze_custom(by.to_string().into());
        "Custom".to_string()
    };
    app.set_geo_desqueeze(by.max(1.0));
    app.set_desqueeze_name(named.into());
}

/// The panel's desqueeze set to `by`, the crop with it: one held to a
/// ratio is fitted to it again at the share of the picture it had, and
/// a free one, or none, stands.
fn desqueeze_by(app: &App, by: f32) {
    let was = app.get_geo_desqueeze().max(1.0);
    app.set_geo_desqueeze(by);
    if app.get_geo_has_crop() {
        // The kept area is in the plane's pixels, which are now as many
        // times more as the picture is longer.
        app.set_crop_kept_area(app.get_crop_kept_area() * by / was);
        app.invoke_geometry_changed();
    } else {
        app.invoke_view_changed();
    }
}

/// A desqueeze as typed: a number from 1 to the most there is, with a
/// comma for its point where it was typed so, and an `x` or `×` after
/// it passed over. None for what is no such number.
fn typed_desqueeze(text: &str) -> Option<f32> {
    let text = text.trim().trim_end_matches(['x', 'X', '×']).trim_end();
    let by: f32 = text.replace(',', ".").parse().ok()?;
    (1.0..=MAX_DESQUEEZE).contains(&by).then_some(by)
}

/// The guide's kept strokes on the view, two points each: held in
/// source pixels and mapped through the view in force, so a zoom or a
/// pan between two strokes moves the lines with the picture. Each frame
/// calls this, and so does the stroke that keeps or drops a line: a model changed
/// only from the frame's own callback shows a frame late, and nothing
/// asks for that frame on every platform.
pub(crate) fn show_guide_kept(st: &State, app: &App) {
    let strokes = &st.develop.guiding.kept;
    let kept: Vec<crate::Pt> =
        if strokes.is_empty() || app.get_guide_mode().is_empty() || !source_known(st) {
            Vec::new()
        } else {
            let sw = st.develop.source_size.0 as f32;
            strokes
                .iter()
                .flatten()
                .map(|&(x, y)| {
                    let (vx, vy) = source_to_view(st, app, x / sw, y / sw);
                    crate::Pt { x: vx, y: vy }
                })
                .collect()
        };
    crate::panel::startup::sync_rows(&st.develop.guide_kept, kept);
}

/// How many ratios typed in the custom box the list keeps.
const MAX_SAVED_CUSTOM_RATIOS: usize = 8;

/// The built-in names of the aspect list before the saved ratios: Free,
/// Original, and the presets.
const fn count_builtin_ratios() -> usize {
    2 + geometry::PRESETS.len()
}

/// The aspect list on the panel: Free, Original, the presets, the
/// ratios kept from the custom box, then Custom. Each entry has its
/// words and its name, which the edit knows it by; a kept ratio is
/// named by its text.
pub(crate) fn show_aspects(app: &App, saved: &[String]) {
    let mut labels: Vec<slint::SharedString> =
        vec![tr!("Free").into(), tr!("aspect" => "Original").into()];

    let mut keys: Vec<slint::SharedString> = vec!["Free".into(), "Original".into()];
    // Each entry's shape for its picture, none for the first two and
    // for Custom.
    let shape = |aspect: Aspect| match aspect {
        Aspect::Ratio { w, h } if w > 0.0 && h > 0.0 => w / h,
        _ => 0.0,
    };
    let mut shapes: Vec<f32> = vec![0.0, 0.0];

    for (name, aspect) in geometry::PRESETS {
        labels.push(name.into());
        keys.push(name.into());
        shapes.push(shape(aspect));
    }

    for text in saved_clean(saved) {
        shapes.push(shape(Aspect::from_name("Custom", &text)));
        labels.push(text.as_str().into());
        keys.push(text.into());
    }
    labels.push(tr!("Custom").into());
    keys.push("Custom".into());
    shapes.push(0.0);
    app.set_aspect_shapes(ModelRc::new(VecModel::from(shapes)));

    app.set_aspect_labels(ModelRc::new(VecModel::from(labels)));
    app.set_aspect_keys(ModelRc::new(VecModel::from(keys)));
}

/// The kept ratios as the list shows them: each as the box reads it,
/// none a preset or twice, as many as the list keeps. A file edited by
/// hand may hold what the box would not.
fn saved_clean(saved: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in saved {
        if let (_, Some(canonical)) = Aspect::from_name("Custom", text).name()
            && !out.contains(&canonical)
        {
            out.push(canonical);
        }
    }
    out.truncate(MAX_SAVED_CUSTOM_RATIOS);
    out
}

/// The ratios kept in the list now, as the panel shows them.
fn saved_now(app: &App) -> Vec<String> {
    let keys = app.get_aspect_keys();
    let n = keys.row_count();
    (count_builtin_ratios()..n.saturating_sub(1))
        .filter_map(|i| keys.row_data(i))
        .map(|k| k.to_string())
        .collect()
}

/// An aspect on the panel: its name, and its ratio in the custom box.
/// A ratio the list keeps shows under its own entry, the box away.
fn show_aspect(app: &App, aspect: Aspect) {
    let (name, custom) = aspect.name();
    match custom {
        Some(text) if saved_now(app).contains(&text) => app.set_aspect_name(text.into()),
        Some(text) => {
            app.set_aspect_name(name.into());
            app.set_aspect_custom(text.into());
        }
        None => app.set_aspect_name(name.into()),
    }
}

/// A custom ratio typed and accepted, or left: kept in the list, the
/// latest first, and chosen from it. A ratio of a preset's shape (6:4,
/// 1.5, or 2:3 for 3:2, as the crop lays any ratio down) is chosen as
/// that preset, and one of a kept ratio's shape as that entry; one the
/// box cannot read stays as it was.
fn keep_typed(state: &Rc<Shared>, app: &App) {
    if app.get_aspect_name() != "Custom" {
        return;
    }
    let aspect = Aspect::from_name("Custom", app.get_aspect_custom().as_str());
    let shape = |a: Aspect| a.ratio(1.0, 1.0, false);
    let same = |a: Aspect| matches!((shape(a), shape(aspect)), (Some(x), Some(y)) if (x - y).abs() <= 1e-4 * y);
    if let Some((preset, _)) = geometry::PRESETS.iter().find(|(_, a)| same(*a)) {
        app.set_aspect_name((*preset).into());
        return;
    }
    let kept = saved_now(app)
        .into_iter()
        .find(|t| same(Aspect::from_name("Custom", t)));
    let (name, custom) = aspect.name();
    match kept.or(custom) {
        _ if aspect == Aspect::Free => {}
        None => app.set_aspect_name(name.into()),
        Some(text) => {
            let mut saved = saved_now(app);
            saved.retain(|t| *t != text);
            saved.insert(0, text.clone());
            saved.truncate(MAX_SAVED_CUSTOM_RATIOS);
            keep_in_file(&state.borrow(), |s| s.crop_saved_aspects = saved.clone());
            show_aspects(app, &saved);
            app.set_aspect_name(text.into());
        }
    }
}

/// An aspect as one string, for the panel to hold what the crop was
/// last fitted under: the list's name, or "Custom" and its ratio.
pub(crate) fn aspect_key(aspect: Aspect) -> String {
    match aspect.name() {
        (name, None) => name.to_string(),
        (_, Some(custom)) => format!("Custom {custom}"),
    }
}

/// The inverse of [`aspect_key`].
fn aspect_of_key(key: &str) -> Aspect {
    match key.strip_prefix("Custom ") {
        Some(custom) => Aspect::from_name("Custom", custom),
        None => Aspect::from_name(key, ""),
    }
}

/// The aspect the crop opens under on a frame with no crop of its
/// own, as the Settings sheet offers it: the frame's own shape, the
/// aspect last picked from the list (kept across sessions), or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Start {
    #[default]
    Original,
    LastUsed,
    Free,
}

impl Start {
    /// The sheet's words, in the order its row shows them.
    pub(crate) const NAMES: [&str; 3] = ["Original", "Last used", "Free"];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Start::Original => Self::NAMES[0],
            Start::LastUsed => Self::NAMES[1],
            Start::Free => Self::NAMES[2],
        }
    }

    /// The choice a word names; Original, the default, for anything
    /// else (a file from before the setting, or one edited by hand).
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "Last used" => Start::LastUsed,
            "Free" => Start::Free,
            _ => Start::Original,
        }
    }
}

/// The settings file's two, on the state: read at launch.
pub(crate) fn take_settings(st: &mut State, kept: &settings::Settings) {
    st.develop.crop_start = Start::from_name(&kept.crop_start);
    st.develop.crop_last = kept.crop_last.clone();
    st.develop.crop_last_portrait = kept.crop_last_portrait;
}

/// Change the settings file this run writes, now rather than at the
/// close, so a session that never closes cleanly keeps it too; none
/// written by a capture or a batch run, nor by a test that gave no
/// file.
pub(crate) fn keep_in_file(st: &State, change: impl FnOnce(&mut settings::Settings)) {
    if st.window.batch {
        return;
    }
    if let Some(file) = &st.window.settings_file {
        settings::Settings::change_at(file, change);
    }
}

/// The Settings sheet's row chosen.
pub(crate) fn start_chosen(st: &mut State, name: &str) {
    st.develop.crop_start = Start::from_name(name);
    let word = st.develop.crop_start.name().to_string();
    keep_in_file(st, |s| s.crop_start = word);
}

/// An aspect picked from the list or typed in the custom box: what
/// "Last used" opens under from now on, this session and the next.
fn remember_last(st: &mut State, key: String) {
    if st.develop.crop_last == key {
        return;
    }
    st.develop.crop_last = key.clone();
    keep_in_file(st, |s| s.crop_last = key);
}

/// After a ratio picked or the Portrait switch turned: which way up
/// "Last used" lays its ratio from now on. A crop turned against
/// the frame's own way (tall on a wide frame, say) is kept that way
/// up for every frame after; one the frame's own way follows each
/// frame, as a pick alone always did. Free, Original and a square
/// read no switch, so they leave it be.
fn remember_portrait(st: &mut State, app: &App) {
    let geometry = read_geometry(app);
    if !matches!(geometry.aspect, Aspect::Ratio { .. }) || geometry.aspect.is_square() {
        return;
    }
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let camera = crate::panel::viewport::camera_crop(st);
    let (pw, ph) = geometry.own_shape(sw, sh, camera);
    let against = if pw >= 1.0 && ph >= 1.0 {
        geometry.portrait != (ph > pw)
    } else {
        // No size yet to say which way the frame stands: the
        // switch as the hand left it.
        true
    };
    let way = against.then_some(geometry.portrait);
    if st.develop.crop_last_portrait == way {
        return;
    }
    st.develop.crop_last_portrait = way;
    keep_in_file(st, |s| s.crop_last_portrait = way);
}

/// How the starting aspect went on the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Laid {
    /// Not at all: the frame has its own, or the start is Free.
    No,
    /// On the panel alone (`aspect-held`): the edit keeps its own
    /// until the user acts on the crop, so nothing is stored.
    Held,
    /// On the panel and so in the edit: a ratio, which crops.
    Taken,
}

/// The aspect the crop opens under, laid on a frame that has no crop
/// of its own: one never cropped, or reset, which the panel shows as
/// no crop under Free. A frame that holds a crop, or an aspect picked
/// for it, keeps its own. Set as a pick from the list sets it (the
/// Portrait switch the way the frame stands), and the crop left to
/// the aspect.
///
/// Original over no crop is the whole frame, so there is nothing to
/// store: it is held on the panel, and the first drag, draw or pick
/// takes it into the edit. A ratio opened with the Crop button crops
/// the frame, which is what the setting asks; on a frame `arrived`
/// with the crop already open it is held too, so moving through a
/// shoot crops nothing the user has not touched.
pub(crate) fn open_under_start(st: &State, app: &App, arrived: bool) -> Laid {
    let geometry = read_geometry(app);
    if geometry.crop.is_some() || geometry.aspect != Aspect::Free {
        return Laid::No;
    }
    let aspect = match st.develop.crop_start {
        Start::Original => Aspect::Original,
        Start::LastUsed => aspect_of_key(&st.develop.crop_last),
        Start::Free => return Laid::No,
    };
    if aspect == Aspect::Free {
        return Laid::No;
    }
    show_aspect(app, aspect);
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let camera = crate::panel::viewport::camera_crop(st);
    pick_aspect(app, sw, sh, camera);
    // Last used turned against the frame it was set on: that way up
    // here too, whichever way this frame stands.
    if let (Start::LastUsed, Aspect::Ratio { .. }, Some(portrait)) =
        (st.develop.crop_start, aspect, st.develop.crop_last_portrait)
        && !aspect.is_square()
    {
        app.set_portrait(portrait);
    }
    let held = arrived || aspect == Aspect::Original;
    app.set_aspect_held(held);
    if held {
        return Laid::Held;
    }
    // Taken: the crop fitted as a pick from the list fits it, so the
    // edit stores the crop the box shows, not an aspect alone.
    refit_crop(app, sw, sh, !st.develop.edit.needs_frame(), camera);
    Laid::Taken
}

/// A frame opened with crop mode on: its develop has landed and its
/// shape is known, so the starting aspect goes on the panel, once,
/// held there until the user acts on this frame's crop.
///
/// And a ratio taken with the Crop button before the develop landed
/// has its crop fitted now, as it would have been had the size been
/// known, unless the user has acted on the crop since.
pub(crate) fn start_landed(st: &mut State, app: &App) {
    fit_taken(st, app);
    if !std::mem::take(&mut st.develop.crop_start_due) {
        return;
    }
    if app.get_crop_mode() && open_under_start(st, app, true) != Laid::No {
        app.window().request_redraw();
    }
}

/// A frame as the panel shows it: its file and its version, none for
/// the file's own.
pub(crate) type FrameId = (std::path::PathBuf, Option<std::sync::Arc<str>>);

/// The frame on screen, by its file and version.
fn on_screen(st: &State) -> Option<FrameId> {
    let cell = st.cells.get(st.current?)?;
    Some((st.files.get(cell.file)?.clone(), cell.version.clone()))
}

/// The crop of a ratio taken before the frame's size was known, fitted
/// once it is, and kept as the Crop button's own act would have been.
/// Still due, and tried at the next landing, while the size or the
/// frame's way up is not known.
fn fit_taken(st: &mut State, app: &App) {
    let Some(due) = &st.develop.crop_fit_due else {
        return;
    };
    // Due on another frame than the one whose develop landed: the user
    // went on (by the strip, the grid, or culling) before it landed.
    if on_screen(st).as_ref() != Some(due) {
        st.develop.crop_fit_due = None;
        return;
    }
    let geometry = read_geometry(app);
    if app.get_aspect_held() || !geometry.frames_by_aspect() {
        st.develop.crop_fit_due = None;
        return;
    }
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let camera = crate::panel::viewport::camera_crop(st);
    refit_crop(app, sw, sh, !st.develop.edit.needs_frame(), camera);
    if app.get_geo_has_crop() {
        st.develop.crop_fit_due = None;
        app.window().request_redraw();
        crate::panel::edit::schedule_save(st, app.as_weak());
    }
}

/// After the aspect list, the custom box or the Portrait switch:
/// the switch set the way a new aspect asks
/// ([`Geometry::with_aspect`]), against the aspect the crop was
/// fitted under before. Where the switch itself moved, the aspect
/// has not, and the switch stays where the hand put it.
///
/// The custom box asks on every key, and a ratio half typed ("16:")
/// reads as free. That is no pick of Free: were it taken for one,
/// the "16:9" a key later would be a ratio picked over Free and
/// would set aside a switch set by hand. So it is passed over, and
/// the aspect before it stands.
///
/// The aspect it settles on, when it is another than the crop was
/// fitted under: a pick, which "Last used" remembers.
pub(crate) fn pick_aspect(app: &App, sw: f32, sh: f32, camera: Option<Crop>) -> Option<String> {
    let geometry = read_geometry(app);
    if sw >= 1.0 && sh >= 1.0 {
        let (ow, oh) = Geometry {
            turns: 0,
            ..geometry.clone()
        }
        .own_shape(sw, sh, camera);
        app.set_source_tall(oh > ow);
    }
    if geometry.aspect == Aspect::Free && app.get_aspect_name() == "Custom" {
        return None;
    }
    let fitted = app.get_aspect_fitted();
    let was = Geometry {
        aspect: aspect_of_key(fitted.as_str()),
        ..geometry.clone()
    };
    app.set_portrait(was.with_aspect(geometry.aspect, sw, sh, camera).portrait);
    let key = aspect_key(geometry.aspect);
    app.set_aspect_fitted(key.as_str().into());
    (key != fitted.as_str()).then_some(key)
}

/// Every crop the panel takes comes through here, so whatever a
/// change of shape was asked to keep is let go the moment anything
/// else moves the crop.
///
/// A crop taken is the user's act on it (a drag, a draw, a pick, a
/// turn), so a starting aspect held on the panel is the edit's from
/// here.
pub(crate) fn set_crop(app: &App, crop: Option<Crop>) {
    if crop.is_some() {
        app.set_aspect_held(false);
    }
    app.set_crop_kept_area(0.0);
    app.set_geo_has_crop(crop.is_some());
    if let Some(c) = crop {
        app.set_geo_crop_x(c.x);
        app.set_geo_crop_y(c.y);
        app.set_geo_crop_w(c.w);
        app.set_geo_crop_h(c.h);
    }
}

/// After the angle or aspect changed: keep the crop where it is if it
/// still fits and keeps the shape asked; otherwise the largest crop
/// about its center with that shape, no bigger than it was.
///
/// "No bigger" is measured two ways. The same shape that no longer
/// fits (an angle, a keystone) is never wider or taller than it was:
/// a turn of the picture never grows the crop. A new shape (another
/// ratio, or the Portrait switch) keeps the crop's area instead,
/// since capping each side at the old crop's took a wide crop turned
/// tall down to the old height, and the next turn back down again,
/// so every toggle shrank it. Area rather than the longer edge, so
/// that a square picked from 65:24 keeps as much of the picture as
/// the band did rather than growing to the band's length. The area
/// asked for is kept on the panel (`crop-kept-area`) until anything
/// else moves the crop, so a shape the plane cannot hold at that
/// area, fitted smaller, still turns back to the crop it came from:
/// toggling twice is where it started.
///
/// `settled` is `!Edit::needs_frame()` for the edit on the panel, and
/// nothing is touched without it. An edit still waiting on the
/// frame's shape has a `portrait` flag that has not been brought up
/// to date, so the aspect it reports is the one version 3 meant and
/// a refit would crop the picture to it — which is the very thing
/// the schema bump exists to prevent. The frame is measured as it is
/// selected, culled or turned, so this only bites where nothing can
/// say which way up the frame is at all; there the crop stays
/// exactly as it was written until something can.
///
/// It is a parameter rather than a check inside, so that the
/// compiler asks the question at every call rather than trusting
/// each of them to remember.
///
/// `camera` is the camera's frame on the source
/// ([`crate::panel::viewport::camera_crop`]): with no crop stored, the
/// crop in force is that frame, and Original holds its shape.
pub(crate) fn refit_crop(app: &App, sw: f32, sh: f32, settled: bool, camera: Option<Crop>) {
    // The size is not known until the frame's develop lands (a switch
    // zeroes it); a fit into nothing is NaN, which the sidecar wrote
    // as null and then would not read.
    if !settled || sw <= 0.0 || sh <= 0.0 {
        return;
    }
    let geometry = read_geometry(app);
    let current = geometry.effective_crop(sw, sh, camera);
    let (pw, ph) = geometry.plane_size(sw, sh);
    let ratio = geometry.ratio(sw, sh, camera);
    let shape_ok = match ratio {
        None => true,
        Some(r) => ((current.w * pw) / (current.h * ph) / r - 1.0).abs() < 0.01,
    };
    // A crop let past the edge holds where the picture has left it (a
    // turn, a tilt), so it stays where it was put.
    if geometry.holds(&current, sw, sh) && shape_ok && geometry.crop.is_some() {
        return;
    }
    let ratio = ratio.unwrap_or((current.w * pw) / (current.h * ph));
    // A new shape for a crop let past the edge may pass it too; with
    // no crop stored the frame starts on the picture either way.
    let mut fitted = if geometry.crop.is_some() {
        geometry.largest_holding(current.center(), ratio, sw, sh)
    } else {
        geometry.largest_fit(current.center(), ratio, sw, sh)
    };
    if fitted.w < 1e-4 || fitted.h < 1e-4 {
        fitted = geometry.largest_fit((0.5, 0.5), ratio, sw, sh);
    }
    let mut kept = 0.0;
    if geometry.crop.is_some() {
        let shrink = if shape_ok {
            (current.w / fitted.w).min(current.h / fitted.h).min(1.0)
        } else {
            let area = |c: &Crop| c.w * pw * c.h * ph;
            kept = match app.get_crop_kept_area() {
                a if a > 0.0 => a,
                _ => area(&current),
            };
            (kept / area(&fitted)).sqrt().min(1.0)
        };
        let (cx, cy) = fitted.center();
        fitted = Crop {
            x: cx - fitted.w * shrink / 2.0,
            y: cy - fitted.h * shrink / 2.0,
            w: fitted.w * shrink,
            h: fitted.h * shrink,
        };
    }
    if ![fitted.x, fitted.y, fitted.w, fitted.h]
        .iter()
        .all(|v| v.is_finite())
    {
        log::warn!("the crop's refit on a {sw}x{sh} frame was not finite; the crop stands");
        return;
    }
    set_crop(app, Some(fitted));
    app.set_crop_kept_area(kept);
}

/// Level the picture to a line at `drawn` degrees counter-clockwise
/// on the screen, the level's way: the nearer of horizontal and
/// vertical taken, the crop re-fit, the change recorded.
fn level_by(state: &crate::Shared, app: &App, drawn: f32) {
    let geometry = read_geometry(app);
    app.set_geo_angle(geometry.leveled_by(drawn));
    let (sw, sh, settled, camera) = {
        let st = state.borrow();
        (
            st.develop.source_size.0 as f32,
            st.develop.source_size.1 as f32,
            !st.develop.edit.needs_frame(),
            crate::panel::viewport::camera_crop(&st),
        )
    };
    refit_crop(app, sw, sh, settled, camera);
    app.invoke_view_changed();
}

/// The long edge of the grid Auto level asks the GPU for, before the
/// texture's own width rounds it to a whole step: the detector shrinks
/// it by a whole factor to [`LONG_EDGE`] or under, which averages the
/// grid's points into pixels.
///
/// [`LONG_EDGE`]: greycard_core::horizon::LONG_EDGE
const STRAIGHTEN_GRID: u32 = 2 * greycard_core::horizon::LONG_EDGE as u32;

#[cfg(test)]
thread_local! {
    /// The picture Auto level reads in a test, which has no GPU: the
    /// develop's working-space pixels and the width.
    pub(crate) static STRAIGHTEN_PICTURE: std::cell::RefCell<Option<(Vec<[f32; 3]>, usize)>> =
        const { std::cell::RefCell::new(None) };
}

/// The step between the grid's points on the texture, in texels, as
/// [`crate::render::Renderer::sample_grid`] takes it, and the width it
/// is asked for.
fn straighten_step(texture: (u32, u32)) -> (u32, u32) {
    let (w, h) = texture;
    let across = (u64::from(STRAIGHTEN_GRID) * u64::from(w) / u64::from(w.max(h).max(1))) as u32;
    ((w / across.max(1)).max(1), across.max(1))
}

/// The open frame's develop, small, in the working space, and its
/// width, as the GPU holds it: the source before the edit's turn.
fn straighten_picture(st: &State) -> Option<(Vec<[f32; 3]>, usize)> {
    #[cfg(test)]
    if let Some(picture) = STRAIGHTEN_PICTURE.with(|p| p.borrow_mut().take()) {
        return Some(picture);
    }
    let (_, across) = straighten_step(st.develop.shown_size);
    let grid = match st.develop.renderer.as_ref().map(|r| r.sample_grid(across)) {
        Some(Ok(grid)) => grid,
        Some(Err(e)) => {
            tracing::warn!("straighten: {e:#}");
            return None;
        }
        None => None,
    };
    if grid.is_none() {
        tracing::info!("straighten: no picture to read");
    }
    grid
}

/// A point of the texture (texels, continuous) on the picture as the
/// edit is drawn on it: the texture may still be the develop at the
/// turn before, `lag` quarter turns behind (`placeholder::texel_of`
/// the other way).
fn texture_to_source((x, y): (f32, f32), texture: (u32, u32), lag: u8) -> (f32, f32) {
    let (w, h) = (texture.0 as f32, texture.1 as f32);
    match lag % 4 {
        1 => (h - y, x),
        2 => (w - x, h - y),
        3 => (y, w - x),
        _ => (x, y),
    }
}

/// The dominant line of what Auto level read: its luminance in the
/// working space (Rec. 2020), to a perceptual scale so a horizon in
/// shadow counts for what it looks like.
fn straighten_find(read: &StraightenRead) -> Option<greycard_core::horizon::Line> {
    greycard_core::horizon::horizon(&read_gray(read), read.w, read.h)
}

/// The vanishing points of what Auto perspective read, on the same
/// gray as Auto level's line.
fn perspective_find(read: &StraightenRead) -> greycard_core::vanishing::Vanishing {
    greycard_core::vanishing::vanishing(&read_gray(read), read.w, read.h)
}

/// What a search reads: the luminance in the working space (Rec.
/// 2020), to a perceptual scale.
fn read_gray(read: &StraightenRead) -> Vec<f32> {
    read.picture[..read.w * read.h]
        .iter()
        .map(|p| {
            (0.2627 * p[0] + 0.6780 * p[1] + 0.0593 * p[2])
                .max(0.0)
                .cbrt()
        })
        .collect()
}

/// What Straighten read off the GPU, and what it needs to take a line
/// found on it to the screen.
struct StraightenRead {
    /// The develop, a grid of it in the working space, and its width
    /// and height.
    picture: Vec<[f32; 3]>,
    w: usize,
    h: usize,
    /// The texture's size, the quarter turns it lags the open frame
    /// by, and the develop it was: a line found on it is applied only
    /// while that develop is the one shown.
    texture: (u32, u32),
    lag: u8,
    shown: Option<(usize, u8)>,
    started: std::time::Instant,
}

thread_local! {
    /// A Straighten whose line is being found: a second press waits for
    /// it. The window's thread's own, shared with the search's thread
    /// by the [`Straightening`] that holds it.
    static STRAIGHTENING: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
}

/// The search for a line under way: while one is held, a press of
/// Auto level waits. Dropped, it lets go, wherever that is: the line
/// set on the window's thread, a search that panicked, a frame gone
/// before it landed, or a delivery the event loop refused. No path
/// leaves Auto level dead.
struct Straightening(Arc<AtomicBool>);

impl Straightening {
    /// The flag taken, or `None` when a search already holds it.
    fn take() -> Option<Self> {
        STRAIGHTENING.with(|flag| {
            flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .ok()
                .map(|_| Self(flag.clone()))
        })
    }
}

impl Drop for Straightening {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The search for a line on what Straighten read: [`straighten_find`],
/// or a test's.
#[cfg(test)]
type StraightenSearch = fn(&StraightenRead) -> Option<greycard_core::horizon::Line>;

/// Straighten's press: the develop read off the GPU here, its line
/// found on a thread of its own (a few tens of milliseconds), and the
/// level set back here, through the level's own path.
fn straighten(state: &Rc<Shared>, app: &App) {
    search(state, app, "straighten", straighten_find, straighten_apply);
}

/// Auto perspective's press, as Straighten's: the lines' vanishing
/// points found on a thread of their own, the sliders set back here.
fn auto_perspective(state: &Rc<Shared>, app: &App) {
    search(
        state,
        app,
        "auto perspective",
        perspective_find,
        perspective_apply,
    );
}

/// A press of Auto level or Auto perspective: the develop read off the
/// GPU here, `find` run on it on a thread of its own, and `apply` given
/// what it found back here. The two share one flag, so one search runs
/// at a time.
fn search<T: Send + 'static>(
    state: &Rc<Shared>,
    app: &App,
    name: &'static str,
    find: fn(&StraightenRead) -> T,
    apply: fn(&Rc<Shared>, &App, StraightenRead, T),
) {
    let Some(busy) = Straightening::take() else {
        tracing::info!("{name}: already looking");
        return;
    };
    let Some(read) = straighten_read(&state.borrow()) else {
        return;
    };
    #[cfg(test)]
    {
        let _ = name;
        search_job(busy, read, find, apply)(state, app);
    }
    #[cfg(not(test))]
    {
        let app_weak = app.as_weak();
        // A spawn that fails drops the job, and the flag with it.
        let spawned = std::thread::Builder::new()
            .name(name.replace(' ', "-"))
            .spawn(move || {
                let land = search_job(busy, read, find, apply);
                let delivered = slint::invoke_from_event_loop(move || {
                    let (Some(app), Some(state)) = (
                        app_weak.upgrade(),
                        crate::STATE.with(|s| s.borrow().clone()),
                    ) else {
                        return;
                    };
                    land(&state, &app);
                });
                // The closure refused is dropped, and the flag with it.
                if let Err(e) = delivered {
                    tracing::warn!("{name}: {e}");
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("{name}: {e}");
        }
    }
}

/// Straighten's search, on the thread it runs on, and what lands its
/// line on the window's thread.
#[cfg(test)]
fn straighten_job(
    busy: Straightening,
    read: StraightenRead,
    find: StraightenSearch,
) -> impl FnOnce(&Rc<Shared>, &App) + Send {
    search_job(busy, read, find, straighten_apply)
}

/// A search, on the thread it runs on, and what lands what it found on
/// the window's thread. The flag goes with the landing and lets go
/// once that is set, so no second press starts a search between the
/// two; a search that panics drops it on the way out.
fn search_job<T: Send + 'static>(
    busy: Straightening,
    read: StraightenRead,
    find: fn(&StraightenRead) -> T,
    apply: fn(&Rc<Shared>, &App, StraightenRead, T),
) -> impl FnOnce(&Rc<Shared>, &App) + Send {
    let found = find(&read);
    move |state, app| {
        apply(state, app, read, found);
        drop(busy);
    }
}

/// The open frame's develop as Straighten reads it; `None`, logged,
/// with no develop of this frame to read.
fn straighten_read(st: &State) -> Option<StraightenRead> {
    let lag = crate::panel::viewport::own_develop(st);
    let Some(lag) = lag else {
        tracing::info!("straighten: wait for the develop");
        return None;
    };
    let started = std::time::Instant::now();
    let (picture, w) = straighten_picture(st)?;
    let h = picture.len() / w.max(1);
    tracing::debug!(
        "straighten: read {w}x{h} in {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    Some(StraightenRead {
        picture,
        w,
        h,
        texture: st.develop.shown_size,
        lag,
        shown: st.develop.shown_turn,
        started,
    })
}

/// The line found on what [`straighten_read`] read, leveled the way
/// the level levels a line drawn along it; nothing, logged, when there
/// is no line, when the develop shown is no longer the one read, or
/// when the frame is level already.
///
/// The line was found on the develop before the edit's turn, and is
/// taken to the screen through the geometry in force where it lies (a
/// keystone turns a line by where it is): so a frame Straighten has
/// leveled reads level and a second press changes nothing.
fn straighten_apply(
    state: &Rc<Shared>,
    app: &App,
    read: StraightenRead,
    line: Option<greycard_core::horizon::Line>,
) {
    let StraightenRead {
        w,
        h,
        texture,
        lag,
        shown,
        started,
        ..
    } = read;
    tracing::debug!(
        "straighten: done in {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    let Some(line) = line else {
        tracing::info!("straighten: no dominant line");
        return;
    };
    let on_screen = {
        let st = state.borrow();
        let Some(to_source) = grid_to_source(&st, texture, lag, shown) else {
            tracing::info!("straighten: the picture changed while its line was found");
            return;
        };
        let (sw, sh) = (
            st.develop.source_size.0 as f32,
            st.develop.source_size.1 as f32,
        );
        // Two points along the line either side of where it lies, taken
        // to the screen; y runs down.
        let (s, c) = line.angle.to_radians().sin_cos();
        let reach = 0.05 * w.max(h) as f32;
        let (x, y) = line.at;
        let a = to_source((x - reach * c, y + reach * s));
        let b = to_source((x + reach * c, y - reach * s));
        let geometry = read_geometry(app);
        let (a, b) = (geometry.to_plane(a, sw, sh), geometry.to_plane(b, sw, sh));
        let on_screen = (a.1 - b.1).atan2(b.0 - a.0).to_degrees();
        let turn = geometry.leveled_by(on_screen) - geometry.angle;
        tracing::info!(
            "straighten: line at {:.2}° about ({x:.0}, {y:.0}) of the {w}x{h} grid, turning {turn:+.2}°",
            line.angle
        );
        // Already level: the change is not one.
        if turn.abs() < 0.01 {
            return;
        }
        on_screen
    };
    level_by(state, app, on_screen);
}

/// A point of the grid a search read, in the source pixels the edit
/// is measured on: the grid point's texel, then the source. `None`
/// when the develop shown is no longer the one read.
fn grid_to_source(
    st: &State,
    texture: (u32, u32),
    lag: u8,
    shown: Option<(usize, u8)>,
) -> Option<impl Fn((f32, f32)) -> (f32, f32) + use<>> {
    if st.develop.shown_turn != shown || crate::panel::viewport::own_develop(st) != Some(lag) {
        return None;
    }
    let drawn = placeholder::turned_size(texture, lag);
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let (step, _) = straighten_step(texture);
    Some(move |(x, y): (f32, f32)| {
        let texel = (
            (step / 2) as f32 + x * step as f32 + 0.5,
            (step / 2) as f32 + y * step as f32 + 0.5,
        );
        let (u, v) = texture_to_source(texel, texture, lag);
        (
            u * sw / drawn.0.max(1) as f32,
            v * sh / drawn.1.max(1) as f32,
        )
    })
}

/// The vanishing points Auto perspective found, set as the turn, both
/// tilts, and the shear ([`Geometry::auto_perspective`]), the crop
/// re-fit; nothing, and the status line says so, when no family of
/// lines met at a point. The points were found on the develop before
/// the edit's geometry, so a second press changes nothing.
fn perspective_apply(
    state: &Rc<Shared>,
    app: &App,
    read: StraightenRead,
    found: greycard_core::vanishing::Vanishing,
) {
    tracing::debug!(
        "auto perspective: done in {:.1} ms",
        read.started.elapsed().as_secs_f64() * 1000.0
    );
    let (sw, sh, settled, camera, along_x, along_y) = {
        let st = state.borrow();
        let Some(to_source) = grid_to_source(&st, read.texture, read.lag, read.shown) else {
            tracing::info!("auto perspective: the picture changed while its lines were found");
            return;
        };
        // The grid to the source is a turn, a scale, and a shift: taken
        // to homogeneous points as the matrix it is, read off three
        // points far enough apart that the f32 map rounds nothing that
        // matters.
        const FAR: f32 = 1000.0;
        let at = |p| {
            let (x, y) = to_source(p);
            (f64::from(x), f64::from(y))
        };
        let o = at((0.0, 0.0));
        let (ex, ey) = (at((FAR, 0.0)), at((0.0, FAR)));
        let far = f64::from(FAR);
        let ex = ((ex.0 - o.0) / far, (ex.1 - o.1) / far);
        let ey = ((ey.0 - o.0) / far, (ey.1 - o.1) / far);
        let lift = |p: greycard_core::vanishing::Point| {
            let [x, y, z] = p.at;
            [
                ex.0 * x + ey.0 * y + o.0 * z,
                ex.1 * x + ey.1 * y + o.1 * z,
                z,
            ]
        };
        // A quarter turn of the grid swaps which family runs along x.
        let (gx, gy) = (found.along_x.map(lift), found.along_y.map(lift));
        let (along_x, along_y) = if ex.0.abs() >= ex.1.abs() {
            (gx, gy)
        } else {
            (gy, gx)
        };
        (
            st.develop.source_size.0 as f32,
            st.develop.source_size.1 as f32,
            !st.develop.edit.needs_frame(),
            crate::panel::viewport::camera_crop(&st),
            along_x,
            along_y,
        )
    };
    let now = read_geometry(app);
    let Some(got) = now.auto_perspective(along_x, along_y, sw, sh) else {
        tracing::info!("auto perspective: no family of lines meets at a point ({found:?})");
        app.set_status(
            // Perspective section: Auto found nothing to set the perspective by
            tr!("perspective not set: no long straight lines found; trace them with Four lines")
                .into(),
        );
        return;
    };
    tracing::info!(
        "auto perspective: {got:?} from {} level and {} upright lines",
        found.along_x.map_or(0, |p| p.lines),
        found.along_y.map_or(0, |p| p.lines),
    );
    let same = [
        (now.angle, got.angle),
        (now.vertical, got.vertical),
        (now.horizontal, got.horizontal),
        (now.shear, got.shear),
    ]
    .iter()
    .all(|(a, b)| (a - b).abs() < 0.01);
    if same {
        return;
    }
    app.set_geo_angle(got.angle);
    app.set_geo_vertical(got.vertical);
    app.set_geo_horizontal(got.horizontal);
    app.set_geo_shear(got.shear);
    refit_crop(app, sw, sh, settled, camera);
    app.invoke_view_changed();
}

/// What `geometry` shows of the developed picture where it reaches a
/// Fill of `retouch`, as the develop's retouch step takes it
/// (`greycard_engine::shown`): none where it reaches none, or before
/// the frame's develop has said its size. Two geometries whose
/// outlines differ here make some Fill's hole differ.
pub(crate) fn fill_outline(
    st: &State,
    geometry: &Geometry,
    retouch: &greycard_edit::retouch::Retouch,
) -> Option<greycard_engine::shown::Shown> {
    let (w, h) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let camera = crate::panel::viewport::camera_crop(st);
    greycard_engine::shown::Shown::of(geometry, w, h, camera).filter(|s| s.reaches(retouch, w, h))
}

/// Whether a change of the geometry is still in hand: the Angle or a
/// perspective slider held (or stepped by wheel or key within its
/// second), or the Custom aspect being typed. Its develop waits for
/// `geometry-settled`, so a pause along it makes no Fill.
pub(crate) fn geometry_held(app: &App) -> bool {
    app.get_angle_moving() || app.get_perspective_moving() || app.get_aspect_typing()
}

/// Whether the panel's geometry, `now`, shows the Fills of the
/// develop's retouch otherwise than the geometry the develop was last
/// made under: the geometry is the finish's alone, drawn by the shader
/// with no develop, but a Fill's engine is not shown what the crop
/// hides, so a crop change that changes that makes the Fill again.
pub(crate) fn fills_see_otherwise(st: &State, now: &Geometry) -> bool {
    let edit = &st.develop.edit;
    *now != edit.geometry
        && fill_outline(st, now, &edit.retouch) != fill_outline(st, &edit.geometry, &edit.retouch)
}

/// Whether a geometry change moves the Negative conversion's auto
/// points, which measure inside the crop: the geometry is the
/// finish's alone otherwise, but a converting Negative with Auto
/// on develops again when it moves, or the points stand at the
/// old crop's.
pub(crate) fn negative_auto_sees_otherwise(st: &State, now: &Geometry) -> bool {
    let edit = &st.develop.edit;
    let neg = edit.negative.effective();
    *now != edit.geometry
        && !neg.is_off()
        && neg.auto_black_white
        && !matches!(neg.film_type.known(), greycard_edit::NegativeKind::Slide)
}

/// The geometry as the panel shows it.
pub(crate) fn read_geometry(app: &App) -> Geometry {
    Geometry {
        turns: (app.get_geo_turns().rem_euclid(4)) as u8,
        flip: app.get_geo_flip(),
        angle: app.get_geo_angle().clamp(-MAX_ANGLE, MAX_ANGLE),
        vertical: app.get_geo_vertical().clamp(-MAX_TILT, MAX_TILT),
        horizontal: app.get_geo_horizontal().clamp(-MAX_TILT, MAX_TILT),
        stretch: app.get_geo_stretch().clamp(-MAX_STRETCH, MAX_STRETCH),
        shear: app.get_geo_shear().clamp(-MAX_SHEAR, MAX_SHEAR),
        strength: app.get_geo_strength().clamp(0.0, FULL_STRENGTH),
        desqueeze: app.get_geo_desqueeze().clamp(1.0, MAX_DESQUEEZE),
        crop: app.get_geo_has_crop().then(|| Crop {
            x: app.get_geo_crop_x(),
            y: app.get_geo_crop_y(),
            w: app.get_geo_crop_w(),
            h: app.get_geo_crop_h(),
        }),
        aspect: Aspect::from_name(
            app.get_aspect_name().as_str(),
            app.get_aspect_custom().as_str(),
        ),
        portrait: app.get_portrait(),
        past_edge: app.get_geo_past_edge(),
        fill_edge: app.get_geo_fill_edge(),
        decided: false,
    }
}

/// Fit and re-center the viewport on the next frame, drop any crop drag
/// or draw in flight, and clear a deferred starting aspect. Returns
/// whether a drag or draw was in flight.
fn reset_crop_mode_state(st: &mut State, app: &App) -> bool {
    st.develop.crop_mode = app.get_crop_mode();
    st.develop.zoom = 0.0;
    st.develop.image_size = (0, 0); // re-centered on the next frame
    let turning = turn_dropped(st, app);
    let mid_drag = st.develop.crop_drag.take().is_some() | st.develop.crop_draw.take().is_some();
    st.develop.crop_start_due = false;
    mid_drag | turning
}

/// A turn by a drag from off the photo put down mid-drag (crop mode
/// left, culling entered, another frame opened): its release then
/// finds no turn, so the grid and the hold go now. No callback, with
/// the state borrowed: the rest records the turn as it records a
/// slider let go of with its tab. Whether a turn was in flight.
pub(crate) fn turn_dropped(st: &mut State, app: &App) -> bool {
    if st.develop.crop_turn.take().is_none() {
        return false;
    }
    app.set_angle_moving(false);
    crate::panel::edit::hold_dropped(app);
    true
}

/// Whether a point of the view (logical pixels) lies on the photo
/// itself in crop mode: inside the source's outline as the geometry
/// turns, tilts, and stretches it, not in a wedge a turn leaves at the
/// frame's corners, nor on the canvas round it. A drag from there
/// draws a new crop, through the same mapping its anchor takes, and
/// one from anywhere else turns the picture.
fn photo_at(st: &State, app: &App, x: f32, y: f32) -> bool {
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    if sw <= 0.0 || sh <= 0.0 {
        return false;
    }
    let geometry = read_geometry(app);
    let (pw, ph) = geometry.plane_size(sw, sh);
    let at = view_to_plane(st, app, x, y);
    let at = (at.0 * pw, at.1 * ph);
    let (u, v) = geometry.to_source(at, sw, sh);
    geometry.in_front(at, sw, sh) && (0.0..=sw).contains(&u) && (0.0..=sh).contains(&v)
}

/// How near the crop's center, in view pixels, the pointer says
/// nothing of a turn: close in, a few pixels' move swings the bearing
/// through as much as a half turn.
const TURN_DEAD_ZONE: f32 = 24.0;

/// The pointer's bearing about `center`, degrees counter-clockwise on
/// a screen whose y runs down, as [`Geometry::angle`] turns; none
/// within [`TURN_DEAD_ZONE`] of the center.
fn bearing(center: (f32, f32), at: (f32, f32)) -> Option<f32> {
    let (dx, dy) = (at.0 - center.0, at.1 - center.1);
    (dx.hypot(dy) >= TURN_DEAD_ZONE).then(|| (-dy).atan2(dx).to_degrees())
}

/// A turn of the picture by a left drag from off the photo, as in
/// Lightroom: the Angle follows the pointer's sweep about the crop's
/// center. The center is the one on screen at the press, so a view
/// refitted to the turning picture does not move the pivot under the
/// pointer. The angle reached is kept unclamped, so a drag past an end
/// and back comes back where it left, as a slider's does.
/// The bearing is none while the pointer is near the center: the angle
/// holds there, and the bearing is taken afresh where the pointer
/// leaves, so it does not jump.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turn {
    center: (f32, f32),
    bearing: Option<f32>,
    reached: f32,
}

impl Turn {
    /// Pressed at `at` (view pixels) with the picture at `angle`.
    pub(crate) fn new(center: (f32, f32), at: (f32, f32), angle: f32) -> Self {
        Self {
            center,
            bearing: bearing(center, at),
            reached: angle,
        }
    }

    /// The pointer moved to `at`: the sweep since the last move added,
    /// a tenth of it when `fine` (Shift, as on a slider's drag), and
    /// the angle to show, within the slider's range. The sweep is
    /// taken the short way round, so crossing the bearing's seam
    /// behind the center is no jump.
    pub(crate) fn moved(&mut self, at: (f32, f32), fine: bool) -> f32 {
        let now = bearing(self.center, at);
        if let (Some(now), Some(was)) = (now, self.bearing) {
            let swept = (now - was + 540.0).rem_euclid(360.0) - 180.0;
            self.reached += swept * if fine { 0.1 } else { 1.0 };
        }
        self.bearing = now;
        self.reached.clamp(-MAX_ANGLE, MAX_ANGLE)
    }
}

/// Leave crop mode directly while `state` is already mutably borrowed
/// (for instance when opening a frozen frame in the export queue),
/// without invoking Slint callbacks (`crop-toggled` / `view-changed`)
/// that would re-entrantly borrow `state`.
pub(crate) fn leave_crop_mode(st: &mut State, app: &App) {
    if !app.get_crop_mode() {
        return;
    }
    app.set_crop_mode(false);
    app.set_crop_draw_armed(false);
    reset_crop_mode_state(st, app);
    app.window().request_redraw();
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    // Straighten and crop. Entering or leaving crop mode fits the
    // view to what it shows; handles move the crop as it was when
    // pressed; the angle, aspect and portrait re-fit the crop.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_toggled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // Left in the middle of a drag (by R, whose press is not a
            // pointer's): the crop as dragged so far is the edit, as
            // the release would have made it, which now finds nothing.
            let mid_drag = reset_crop_mode_state(&mut st, &app);
            crate::panel::viewport::view_not_carried(&mut st);
            // The crop opens under the starting aspect, on a frame
            // with none of its own; a ratio taken crops it, an aspect
            // held changes nothing stored.
            let laid = if app.get_crop_mode() {
                open_under_start(&st, &app, false)
            } else {
                Laid::No
            };
            // A ratio taken before the develop said the frame's size:
            // its crop is fitted when it does (`start_landed`).
            if laid == Laid::Taken {
                st.develop.crop_fit_due = if app.get_geo_has_crop() {
                    None
                } else {
                    on_screen(&st)
                };
            }
            drop(st);
            if laid == Laid::Taken || mid_drag {
                app.invoke_view_changed();
            }
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_pressed(move |_| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let (sw, sh) = (
                st.develop.source_size.0 as f32,
                st.develop.source_size.1 as f32,
            );
            // From the box on show: under an aspect held, the held
            // aspect's, which the panel's geometry says; with none,
            // the camera's frame where it framed one.
            let camera = crate::panel::viewport::camera_crop(&st);
            st.develop.crop_drag = Some(read_geometry(&app).effective_crop(sw, sh, camera));
        });
    }
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_crop_dragged(move |handle, dx, dy| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let st = state.borrow();
            let (Some(start), Some(handle)) = (st.develop.crop_drag, Handle::from_index(handle))
            else {
                return;
            };
            let (sw, sh) = (
                st.develop.source_size.0 as f32,
                st.develop.source_size.1 as f32,
            );
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            let zoom = effective_zoom(&st, vw, vh);
            let scale = app.window().scale_factor();
            let geometry = read_geometry(&app);
            let (pw, ph) = geometry.plane_size(sw, sh);
            let ratio = geometry.ratio(sw, sh, crate::panel::viewport::camera_crop(&st));
            let moved = geometry.drag_within(
                &start,
                handle,
                dx * scale / zoom / pw,
                dy * scale / zoom / ph,
                ratio,
                (sw, sh),
            );
            set_crop(&app, Some(moved));
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_released(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if state.borrow_mut().develop.crop_drag.take().is_some() {
                app.invoke_view_changed();
            }
        });
    }
    // Read in a binding too (the pointer's shape), so a state held
    // elsewhere is answered rather than waited on.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_photo_at(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return false;
            };
            state.try_borrow().is_ok_and(|st| photo_at(&st, &app, x, y))
        });
    }
    // A drag from the photo outside the crop, or from anywhere with
    // Draw in hand or Alt held: a fresh crop from the press point, drawn
    // to the pointer and held to the aspect in force, exactly as the
    // Slint side only calls this once a drag has cleared a few pixels.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_draw_pressed(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let (sw, sh) = (
                st.develop.source_size.0 as f32,
                st.develop.source_size.1 as f32,
            );
            let raw = view_to_plane(&st, &app, x, y);
            drop(st);
            // Off the source (the letterbox, or a wedge a turn cut
            // away inside the plane's own square): pulled onto it, or
            // no anchor at all and so no draw, rather than a zero-size
            // crop that would wipe out today's.
            let geometry = read_geometry(&app);
            state.borrow_mut().develop.crop_draw = geometry.anchored(raw, sw, sh);
        });
    }
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_crop_draw_dragged(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let st = state.borrow();
            let Some(anchor) = st.develop.crop_draw else {
                return;
            };
            let (sw, sh) = (
                st.develop.source_size.0 as f32,
                st.develop.source_size.1 as f32,
            );
            let to = view_to_plane(&st, &app, x, y);
            let camera = crate::panel::viewport::camera_crop(&st);
            drop(st);
            let geometry = read_geometry(&app);
            let ratio = geometry.ratio(sw, sh, camera);
            let Some(drawn) = geometry.drawn(anchor, to, ratio, sw, sh) else {
                return;
            };
            set_crop(&app, Some(drawn));
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_draw_released(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if state.borrow_mut().develop.crop_draw.take().is_some() {
                app.invoke_view_changed();
            }
        });
    }
    // A left drag from off the photo with no tool in hand turns the
    // picture (`Turn`), by the Angle slider's own path: its value set
    // and `geometry-changed` called, the crop refitted there, the grid
    // on while it moves (`angle-moving`), and the hold a slider's drag
    // takes (`SliderHold`), so the drag is one step however long it
    // rests along the way. The Slint side calls this once the drag has
    // cleared a few pixels, from the press point.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_turn_pressed(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let center = (
                app.get_crop_left() + app.get_crop_width() / 2.0,
                app.get_crop_top() + app.get_crop_height() / 2.0,
            );
            let turn = Turn::new(center, (x, y), app.get_geo_angle());
            app.set_angle_moving(true);
            app.global::<crate::SliderHold>()
                .invoke_hold(crate::AltView::None);
            state.borrow_mut().develop.crop_turn = Some(turn);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_turn_dragged(move |x, y, fine| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let angle = {
                let mut st = state.borrow_mut();
                let Some(turn) = st.develop.crop_turn.as_mut() else {
                    return;
                };
                turn.moved((x, y), fine)
            };
            if angle != app.get_geo_angle() {
                app.set_geo_angle(angle);
                app.invoke_geometry_changed();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_crop_turn_released(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if state.borrow_mut().develop.crop_turn.take().is_none() {
                return;
            }
            app.set_angle_moving(false);
            crate::panel::edit::hold_ends(&app);
            app.invoke_geometry_settled();
        });
    }
    // Where a name stands in the aspect list; Custom's place when the
    // list does not hold it (a ratio the edit has that was never typed
    // here).
    {
        let app_weak = app.as_weak();
        app.on_aspect_index_of(move |name| {
            let Some(app) = app_weak.upgrade() else {
                return -1;
            };
            let keys = app.get_aspect_keys();
            let at = |want: &str| {
                (0..keys.row_count()).find(|i| keys.row_data(*i).is_some_and(|k| k == want))
            };
            at(name.as_str())
                .or_else(|| at("Custom"))
                .map_or(-1, |i| i as i32)
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_portrait_flipped(move || {
            if let Some(app) = app_weak.upgrade() {
                remember_portrait(&mut state.borrow_mut(), &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_custom_accepted(move || {
            if let Some(app) = app_weak.upgrade() {
                keep_typed(&state, &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geometry_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (sw, sh, settled, camera) = {
                let st = state.borrow();
                (
                    st.develop.source_size.0 as f32,
                    st.develop.source_size.1 as f32,
                    !st.develop.edit.needs_frame(),
                    crate::panel::viewport::camera_crop(&st),
                )
            };
            if let Some(picked) = pick_aspect(&app, sw, sh, camera) {
                let mut st = state.borrow_mut();
                remember_last(&mut st, picked);
                remember_portrait(&mut st, &app);
            }
            refit_crop(&app, sw, sh, settled, camera);
            app.invoke_view_changed();
        });
    }
    // A desqueeze picked, or typed in the Custom box: a change of the
    // geometry, which fits a crop held to a ratio again. Custom picked
    // moves nothing, its box starting from the number in force.
    {
        let app_weak = app.as_weak();
        app.on_desqueeze_picked(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let name = app.get_desqueeze_name();
            if name == "Custom" {
                app.set_desqueeze_custom(app.get_geo_desqueeze().to_string().into());
                return;
            }
            desqueeze_by(&app, name.parse().unwrap_or(1.0));
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_desqueeze_typed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let was = app.get_geo_desqueeze();
            let by = typed_desqueeze(app.get_desqueeze_custom().as_str()).unwrap_or(was);
            // What was read, or what is in force when nothing was.
            app.set_desqueeze_custom(by.to_string().into());
            if by != was {
                desqueeze_by(&app, by);
            }
        });
    }
    // The crop let past the picture's edge, or held on it again. Held
    // again, the stored crop is drawn in about its own center
    // (`Geometry::drawn_in`): a refit would start from the crop in
    // force, which with the switch off is already the largest about
    // the plane's center. Let out, nothing moves, but for the crop that
    // was drawn in on the way off and not touched since: that one goes
    // back to where it was, so off and on again loses nothing.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        // The crop the switch last drew in, and what it was before.
        let drawn_from = std::cell::Cell::new(None::<(Crop, Crop)>);
        app.on_past_edge_toggled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (sw, sh, settled) = {
                let st = state.borrow();
                (
                    st.develop.source_size.0 as f32,
                    st.develop.source_size.1 as f32,
                    !st.develop.edit.needs_frame(),
                )
            };
            let geometry = read_geometry(&app);
            let sized = settled && sw > 0.0 && sh > 0.0;
            let remembered = drawn_from.take();
            if let Some(crop) = geometry.crop.filter(|_| sized) {
                if !geometry.past_edge {
                    let drawn = geometry.drawn_in(&crop, sw, sh);
                    if [drawn.x, drawn.y, drawn.w, drawn.h]
                        .iter()
                        .all(|v| v.is_finite())
                    {
                        set_crop(&app, Some(drawn));
                        drawn_from.set(read_geometry(&app).crop.map(|shown| (shown, crop)));
                    }
                } else if let Some((_, was)) =
                    remembered.filter(|(drawn, was)| *drawn == crop && geometry.holds(was, sw, sh))
                {
                    set_crop(&app, Some(was));
                }
            }
            app.invoke_view_changed();
        });
    }
    // What the crop leaves empty past the edge filled, or black again.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_fill_edge_toggled(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if app.get_geo_fill_edge() {
                crate::panel::corners::turned_on(&mut state.borrow_mut(), &app);
            }
            app.invoke_view_changed();
        });
    }
    // A slider let go, an aspect typed and accepted or left: the change
    // is over, and what it does to a Fill may be asked for now
    // (`geometry_held`).
    {
        let app_weak = app.as_weak();
        app.on_geometry_settled(move || {
            if let Some(app) = app_weak.upgrade() {
                app.invoke_view_changed();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geometry_reset(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.set_geo_angle(0.0);
            app.set_geo_vertical(0.0);
            app.set_geo_horizontal(0.0);
            app.set_geo_stretch(0.0);
            app.set_geo_shear(0.0);
            app.set_geo_strength(FULL_STRENGTH);
            show_desqueeze(&app, 1.0);
            app.set_geo_turns(0);
            app.set_geo_flip(false);
            set_crop(&app, None);
            app.set_aspect_held(false);
            app.set_aspect_name("Free".into());
            app.set_aspect_fitted("Free".into());
            app.set_portrait(false);
            app.set_geo_past_edge(false);
            app.set_geo_fill_edge(false);
            app.set_level_mode(false);
            app.set_guide_mode("".into());
            state.borrow_mut().develop.guiding.clear();
            app.invoke_view_changed();
        });
    }
    // Quarter turns and mirrors: the geometry does the bookkeeping, the
    // panel takes the result.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geometry_turned(move |quarters| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (sw, sh, settled, camera) = {
                let st = state.borrow();
                (
                    st.develop.source_size.0 as f32,
                    st.develop.source_size.1 as f32,
                    !st.develop.edit.needs_frame(),
                    crate::panel::viewport::camera_crop(&st),
                )
            };
            // A guide's kept lines were drawn for the way up it was.
            state.borrow_mut().develop.guiding.clear();
            show_geometry(&read_geometry(&app).turned(quarters), &app);
            refit_crop(&app, sw, sh, settled, camera);
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geometry_flipped(move |vertical| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (sw, sh, settled, camera) = {
                let st = state.borrow();
                (
                    st.develop.source_size.0 as f32,
                    st.develop.source_size.1 as f32,
                    !st.develop.edit.needs_frame(),
                    crate::panel::viewport::camera_crop(&st),
                )
            };
            show_geometry(&read_geometry(&app).flipped(vertical), &app);
            refit_crop(&app, sw, sh, settled, camera);
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_level_end(move |x0, y0, x1, y1| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.set_level_mode(false);
            let (dx, dy) = (x1 - x0, y1 - y0);
            if (dx * dx + dy * dy).sqrt() < 8.0 {
                return;
            }
            // Counter-clockwise on the screen is positive; y runs down.
            let drawn = (-dy).atan2(dx).to_degrees();
            level_by(&state, &app, drawn);
        });
    }
    // Straighten: the picture's dominant line, leveled as if it had
    // been drawn with the level.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_straightened(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            straighten(&state, &app);
        });
    }
    // Auto perspective: the picture's upright and level lines, set
    // true as if four of them had been traced.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_perspective_auto(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            auto_perspective(&state, &app);
        });
    }
    // The perspective guide. Each stroke goes to source pixels as it
    // is released, against the view it was drawn on; Rust holds the
    // ones before the last, so which a stroke is is settled in one
    // place. The ends are read through the geometry in force, so the
    // answer does not depend on what the picture has been turned by.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_guide_stroke(move |x0, y0, x1, y1| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let Some(tool) = GuideTool::from_name(app.get_guide_mode().as_str()) else {
                return;
            };
            let (sw, sh, settled, camera, guides) = {
                let mut st = state.borrow_mut();
                let (sw, sh) = (
                    st.develop.source_size.0 as f32,
                    st.develop.source_size.1 as f32,
                );
                let settled = !st.develop.edit.needs_frame();
                if sw < 1.0 || sh < 1.0 {
                    return;
                }
                // `view_to_source` reads in the masks' units, both over
                // the source's width.
                let at = |st: &State, x, y| {
                    let (u, v) = view_to_source(st, &app, x, y);
                    (u * sw, v * sw)
                };
                let ends = [at(&st, x0, y0), at(&st, x1, y1)];
                let camera = crate::panel::viewport::camera_crop(&st);
                let guides = st.develop.guiding.stroke(tool, ends);
                // The line kept, or let go, from this release on.
                show_guide_kept(&st, &app);
                (sw, sh, settled, camera, guides)
            };
            let now = read_geometry(&app);
            // Lines that say nothing (the same line twice, a pair
            // crossing at the center, or four that no turn and shear
            // in range make true) keep the tool in hand, rather than
            // setting a wrong angle silently. Of four, a first two that
            // were good are kept.
            let refuse = |why: String, first: Option<[GuideStroke; 2]>| {
                let mut st = state.borrow_mut();
                match first {
                    Some(pair) => st.develop.guiding.keep_first(pair),
                    None => st.develop.guiding.clear(),
                }
                show_guide_kept(&st, &app);
                app.set_status(why.into());
                app.window().request_redraw();
            };
            let Some(guides) = guides else {
                // Four lines' first two are read as they are drawn,
                // before two more are asked for: of one family or one
                // of each, but not one line twice.
                let pair = match state.borrow().develop.guiding.kept[..] {
                    [a, b] => Some([a, b]),
                    _ => None,
                };
                if pair.is_some_and(|pair| !now.guides_differ(pair, sw, sh)) {
                    refuse(tr!("the guide needs two different lines"), None);
                    return;
                }
                // More to come: this one is drawn from now on.
                app.window().request_redraw();
                return;
            };
            match guides {
                Guides::Pair(axis, [a, b]) => {
                    let Some(got) = now.guided_by(a, b, axis, sw, sh) else {
                        refuse(tr!("the guide needs two different lines"), None);
                        return;
                    };
                    app.set_geo_angle(got.angle);
                    match axis {
                        Guide::Vertical => app.set_geo_vertical(got.tilt),
                        Guide::Horizontal => app.set_geo_horizontal(got.tilt),
                    }
                }
                Guides::Four(lines) => {
                    let got = match now.guided_by_four(lines, sw, sh) {
                        Ok(got) => got,
                        Err(FourRefused::PastLimits) => {
                            refuse(
                                // The Four lines guide, past what Angle or Shear can do.
                                tr!(
                                    "these lines need more rotation or shear than there is; draw two upright ones and two level"
                                ),
                                None,
                            );
                            return;
                        }
                        Err(why) => {
                            let kept = (why == FourRefused::Later).then_some([lines[0], lines[1]]);
                            refuse(tr!("the guide needs two different lines"), kept);
                            return;
                        }
                    };
                    app.set_geo_angle(got.angle);
                    app.set_geo_vertical(got.vertical);
                    app.set_geo_horizontal(got.horizontal);
                    app.set_geo_shear(got.shear);
                }
            }
            app.set_guide_mode("".into());
            state.borrow_mut().develop.guiding.clear();
            refit_crop(&app, sw, sh, settled, camera);
            app.invoke_view_changed();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_guide_dropped(move || {
            state.borrow_mut().develop.guiding.clear();
            if let Some(app) = app_weak.upgrade() {
                app.window().request_redraw();
            }
        });
    }
    overlay::install(app, state);
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod view_tests;
