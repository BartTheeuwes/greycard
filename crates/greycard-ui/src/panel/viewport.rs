use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::tr;
use greycard_core::color::{WhitePoint, resolve_white_balance};
use greycard_core::develop::defringe;
use greycard_edit::curve::Channel;
use greycard_edit::geometry::Geometry;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::panel::color::{
    open_is_picture, preview_white, show_mixer_band, store_mixer_band, white_profile,
};
use crate::panel::crop::read_geometry;
use crate::panel::cull::{control_over_frame, leave_cull};
use crate::panel::curve::{
    current_channel, curve_points, draw_curve, parametric_mode, picked_point, select_point,
    set_curve_points, show_selected,
};
use crate::panel::edit::{current_turn, read_edit, schedule_save};
use crate::panel::startup::{FILE, SYSTEM, monitor_note, monitor_settings};
use crate::render::Renderer;
use crate::worker::{Developed, WhiteBase, Worker};
use crate::{
    App, ScopeMark, Shared, State, chooser, cull, display, export, finish, owners, placeholder,
    scope, zoom,
};

/// The size of the source the viewport draws the open frame's edit
/// on, and the quarter turns clockwise it reads the picture on the
/// GPU through to get there.
///
/// The picture is the open frame's develop once it has landed, and
/// until then the develop still on the GPU (`placeholder::drawn_source`).
/// A frame turned since its develop landed is drawn from that develop
/// turned, at once, rather than a second later when the develop at
/// the new turn lands: its size stands on end with the turn, and the
/// shader reads the texture through the turn it has yet to catch up
/// with, so the crop, the masks and the picture under them agree
/// from the frame the key was pressed on.
///
/// While the develop on the GPU is the open frame's own, its size
/// turned by the lag is the size, whatever `source_size` was last
/// told: a turn from the culling loupe over a selection, or one
/// between a develop's delivery and its frame, would otherwise leave
/// the two a quarter apart.
pub(crate) fn drawn_picture(st: &State) -> ((u32, u32), u8) {
    match own_develop(st) {
        Some(lag) => (placeholder::turned_size(st.develop.shown_size, lag), lag),
        None => (
            placeholder::drawn_source(st.develop.source_size, st.develop.shown_size),
            0,
        ),
    }
}

/// What the viewport finishes the picture on the GPU as, a raw's
/// scene or a picture already rendered: that picture's own kind,
/// which until the open frame's develop lands is the last frame's,
/// whatever the open frame is. The scopes, the clipping lamps and
/// the readout under the pointer read the same view, and the
/// droppers sample the same picture.
pub(crate) fn drawn_kind(st: &State) -> finish::Source {
    st.develop.drawn_kind
}

/// A develop going up, on the frame that draws it first: its kind
/// becomes the drawn picture's ([`drawn_kind`]), and its picture goes
/// onto the GPU with its guide and its planes when there is a GPU.
/// Both are done here and nowhere else.
pub(crate) fn picture_up(develop: &mut owners::Develop, landed: &crate::panel::deliver::Landed) {
    develop.drawn_kind = landed.kind;
    develop.drawn_guide = landed.guide.clone();
    develop.drawn_generation = landed.generation;
    develop.drawn_planes = landed.planes.clone();
    let Some(renderer) = develop.renderer.as_mut() else {
        return;
    };
    let up = match &landed.image {
        Developed::Halves(halves) => renderer.upload_shared(halves),
        Developed::Texture(texture) => {
            match landed.full {
                Some(full) => renderer.set_source_sized(texture.clone(), full),
                None => renderer.set_source(texture.clone()),
            }
            true
        }
        // A held slider's, drawn over the frame of the develop it is
        // reduced from, so nothing of the view moves.
        Developed::Reduced { texture, full } => {
            renderer.set_source_sized(texture.clone(), *full);
            true
        }
    };
    // A card with no room for the picture even reduced took the one
    // before down too and shows none: no guide or planes to go with it,
    // and the opening note is not told a picture went up.
    if !up {
        return;
    }
    crate::open_note::put_up();
    renderer.set_guide(&landed.guide);
    renderer.set_detail(landed.planes.as_ref());
}

/// The camera's frame on the develop the viewport draws
/// ([`drawn_picture`]) at the turn it is drawn at, as fractions of it
/// (`stages::Facts::camera`): what an edit with no crop is framed to.
/// None for a frame whose camera framed all of it, and for a picture
/// that is not a develop (the camera's picture standing in comes cut).
/// `source_size` is the same picture once the open frame's develop has
/// landed, so the panel measures the crop by this too.
pub(crate) fn camera_crop(st: &State) -> Option<greycard_edit::geometry::Crop> {
    let (frame, tag) = st.develop.drawn_camera?;
    let (_, turn) = st.develop.shown_turn?;
    let lag = own_develop(st).unwrap_or(0);
    let at = tag.turned(i32::from((turn + lag) % 4));
    Some(greycard_edit::geometry::Crop::of(frame.oriented(at)))
}

/// The camera's frame of a raw as its develop is framed by
/// (`stages::Facts::camera`, which says whether it applies), with the
/// tag the develop turns the raw by.
pub(crate) fn camera_of_frame(
    frame: &greycard_core::raw::RawFrame,
) -> Option<(
    greycard_core::raw::CameraFrame,
    greycard_core::raw::Orientation,
)> {
    greycard_engine::stages::Facts::raw(frame, 0).camera()?;
    Some((frame.shot.camera_frame?, frame.orientation))
}

/// Where the camera focused on a raw, with the tag the develop turns
/// the raw by.
pub(crate) fn focus_of_frame(
    frame: &greycard_core::raw::RawFrame,
) -> Option<(
    greycard_core::raw::FocusPoint,
    greycard_core::raw::Orientation,
)> {
    Some((frame.shot.focus_point?, frame.orientation))
}

/// Where the camera focused on the picture the viewport draws, in
/// `develop.center`'s units: the culling loupe's camera picture by its
/// own units (`cull::loupe_focus_center`), the develop by the panel's
/// geometry ([`focus_center`]). In Compare, uses the active frame's
/// focus point and other tiles follow. Returns `None` for compare views
/// outside Cull.
pub(crate) fn focus_target(st: &State, app: &App) -> Option<(f32, f32)> {
    if compared(st) > 1 && st.culling.cull.is_none() {
        None
    } else if crate::panel::cull::loupe_draws(st) {
        crate::panel::cull::loupe_focus_center(st, app)
    } else {
        focus_center(st, app)
    }
}

/// A focus point known only after the zoom key took the frame from fit
/// to its zoom about the middle: the view goes to the point if it is
/// still that frame, at that zoom, about the middle, as the key left
/// it; a pan, a zoom, or another frame since leaves it be. Called after
/// each draw lays the frame out, which re-centers a picture of a new
/// size.
pub(crate) fn focus_arrived(st: &mut State, app: &App) {
    let Some(pending) = st.develop.focus_pending.clone() else {
        return;
    };
    // With the zoom kept between frames, pressed before the frame's own
    // picture was drawn: waited for while the view on its way to it is
    // as the key left it.
    if let Some(a) = st.current.and_then(|c| arriving_for(st, c)) {
        let middle = (a.at.0 - 0.5).abs() < 1e-4 && (a.at.1 - 0.5).abs() < 1e-4;
        if a.frame != pending.frame || (a.zoom - pending.level).abs() > 1e-3 || !middle {
            st.develop.focus_pending = None;
        }
        return;
    }
    let (iw, ih) = st.develop.image_size;
    let (cx, cy) = st.develop.center;
    let middle = (cx - iw as f32 / 2.0).abs() < 0.5 && (cy - ih as f32 / 2.0).abs() < 0.5;
    let same = st.current.and_then(|c| st.key_of(c)).as_ref() == Some(&pending.frame);
    let culling = st.culling.cull.is_some();
    if !same
        || (st.develop.zoom - pending.level).abs() > 1e-3
        || !middle
        || culling != pending.culling
    {
        st.develop.focus_pending = None;
        return;
    }
    if let Some(center) = focus_target(st, app) {
        tracing::info!(
            "zoom key: {}:1 on the camera's focus point, come in since",
            pending.level
        );
        st.develop.focus_pending = None;
        st.develop.center = center;
        app.window().request_redraw();
    } else if focus_answered(st) {
        // The source has said, and it gave no point the view can take:
        // nothing comes for this press.
        st.develop.focus_pending = None;
    }
}

/// The develop's frame on show, as the render lays it out each frame:
/// the source it is of, the quarter turns the develop on the GPU lags
/// the open frame by, and the frame (the crop, or the turned source's
/// bounds while cropping).
pub(crate) struct OnShow {
    pub(crate) source: (f32, f32),
    pub(crate) lag: u8,
    pub(crate) frame: greycard_edit::geometry::Frame,
}

/// The frame on show under `edit` (the edit the view draws; `panel`
/// the panel's), laid out: the picture's size as an export writes it
/// goes to the sheet, a frame of a new size is centered unless a zoomed
/// view carries its point across a change of geometry
/// ([`carried_center`]), and a develop that replaces a picture standing
/// in for it takes on the zoom chosen there (`cull::stood_view`) about
/// the same place in the picture. With the zoom kept between frames, a
/// frame's develop that no stand-in went before takes the view carried
/// from the frame left ([`leaving`]).
///
/// The picture is this frame's develop once it has landed, and until
/// then the one still on the GPU, which `edit` is the held one for. A
/// select clears this frame's size, and reading it here would draw
/// whatever is on screen into a one-pixel frame, the canvas over the
/// whole viewport. A frame turned since is drawn turned from that
/// develop ([`drawn_picture`]).
pub(crate) fn frame_on_show(
    st: &mut State,
    app: &App,
    edit: &greycard_edit::Edit,
    panel: &greycard_edit::Edit,
) -> OnShow {
    let ((dw, dh), lag) = drawn_picture(st);
    let (sw, sh) = (dw as f32, dh as f32);
    // An edit with no crop on a frame the camera framed is framed to
    // the camera's frame, as its export.
    let camera = camera_crop(st);
    let frame = if app.get_crop_mode() {
        edit.geometry.bounds(sw, sh)
    } else {
        edit.geometry.frame(sw, sh, camera)
    };
    // The picture's size as an export writes it, for the sheet's
    // arithmetic.
    let exported = panel.geometry.frame(sw, sh, camera).size;
    app.set_frame_width(exported.0 as i32);
    app.set_frame_height(exported.1 as i32);
    let size = (frame.size.0 as u32, frame.size.1 as u32);
    // Only onto the develop it was noted for, of the open frame: a
    // frame chosen since clears it (`browser::current_moved`), and a
    // picture held from another frame is not this one's.
    let stood = st
        .develop
        .stood_view
        .take()
        .filter(|v| v.generation == st.develop.drawn_generation && own_develop(st).is_some());
    let of = st.develop.shown_turn.and_then(|(c, _)| {
        let cell = st.cells.get(c)?;
        Some((st.files.get(cell.file)?.clone(), cell.version.clone()))
    });
    // The develop drawn stands at the turn it was made at, and the
    // lag turns it on to the open frame's.
    let turn = st.develop.shown_turn.map_or(0, |(_, t)| (t + lag) % 4);
    let laid = owners::Laid {
        of,
        geometry: edit.geometry.clone(),
        source: (sw, sh),
        turn,
        frame,
    };
    let before = st.develop.laid.replace(laid.clone());
    // A zoomed view of the picture laid out last, under another
    // geometry or frame: the same point of the picture stays in the
    // middle. A view asked to fit, or re-centered (a size of none),
    // is centered below as it always was.
    let carried = before
        .filter(|_| st.develop.zoom > 0.0 && st.develop.image_size != (0, 0))
        .and_then(|before| carried_center(&before, &laid, st.develop.center));
    // The view carried from the frame left, with the zoom kept between
    // frames: on this frame's own develop, where no stand-in took it
    // (a stand-in laid out takes it first, `cull::lay_out_current`).
    let arrived = take_arriving(st, &laid.of, frame.size);
    if let Some(stood) = stood {
        let (zoom, center) = stood_onto(&stood, &edit.geometry, (sw, sh), &frame, camera);
        st.develop.image_size = size;
        st.develop.zoom = zoom;
        st.develop.center = center;
    } else if let Some(center) = arrived.or(carried) {
        st.develop.image_size = size;
        st.develop.center = center;
    } else if size != st.develop.image_size {
        st.develop.image_size = size;
        st.develop.center = (frame.size.0 / 2.0, frame.size.1 / 2.0);
    }
    st.develop.centered_in = size;
    OnShow {
        source: (sw, sh),
        lag,
        frame,
    }
}

/// The view's `center`, a point of the frame `before` laid out, as a
/// point of the frame `now` laid out of the same source: through the
/// plane to the source under the geometry it was drawn under, and back
/// under the one in force, so a turn, a keystone, a mirror, or a crop
/// refitted about it leaves the same place of the picture in the
/// middle. The frame's own turn between the two turns the source
/// under them ([`turned_point`]), so the picture turns about the
/// view's center. A point the new frame leaves out is held at its
/// edge. None for another frame's develop, or none drawn (a stand-in),
/// another size of source, or a point that does not come back finite
/// (past a keystone's horizon), which is laid out as a new frame is;
/// the center as it was where nothing changed, so a frame drawn again
/// does not drift. The culling loupe's frames go through it as well
/// (`cull::lay_out_current`), their turns in the geometry over a
/// source that does not turn.
pub(crate) fn carried_center(
    before: &owners::Laid,
    now: &owners::Laid,
    center: (f32, f32),
) -> Option<(f32, f32)> {
    let quarters = (now.turn + 4 - before.turn % 4) % 4;
    let turned = if quarters % 2 == 1 {
        (before.source.1, before.source.0)
    } else {
        before.source
    };
    if before.of.is_none() || before.of != now.of || turned != now.source {
        return None;
    }
    if before == now {
        return Some(center);
    }
    let plane = (
        before.frame.origin.0 + center.0,
        before.frame.origin.1 + center.1,
    );
    let (bw, bh) = before.source;
    let source = before.geometry.to_source(plane, bw, bh);
    let source = turned_point(source, before.source, quarters);
    let (sw, sh) = now.source;
    let (px, py) = now.geometry.to_plane(source, sw, sh);
    let (x, y) = (px - now.frame.origin.0, py - now.frame.origin.1);
    (x.is_finite() && y.is_finite()).then(|| {
        (
            x.clamp(0.0, now.frame.size.0),
            y.clamp(0.0, now.frame.size.1),
        )
    })
}

/// The frame `to` about to be chosen, with the Settings switch to keep
/// the zoom between frames: the view on the frame left, while zoomed,
/// is carried to `to` (`Develop::arriving`), at `to`'s own place if it
/// has one, and noted as the place of the frame left
/// (`Develop::places`) if it was moved by hand there.
/// Nothing at a fit, in a compare of two or four, or with the switch
/// off, where a frame opens as it always has: fitted in Develop, and
/// in Cull's loupe at the zoom and center it had.
pub(crate) fn leaving(st: &mut State, app: &App, to: usize) {
    if Some(to) == st.current {
        return;
    }
    st.develop.readouts.clear();
    app.set_rgb_readouts(ModelRc::default());
    let comparing = st.culling.cull.as_ref().is_some_and(|c| c.compare > 1);
    let left = if app.get_keep_zoom() && !comparing {
        view_left(st)
    } else {
        None
    };
    st.develop.arriving = left.and_then(|(zoom, free, at)| {
        let frame = st.key_of(to)?;
        let at = st.develop.places.get(&frame).copied().unwrap_or(at);
        Some(owners::Arriving {
            frame,
            zoom,
            free,
            at,
        })
    });
    // Its camera picture, standing in, takes the zoom as the develop
    // will, once its full-size copy is in (`cull::stand_in_most`).
    st.develop.carried_stand_in = st
        .develop
        .arriving
        .as_ref()
        .map(|a| (a.frame.clone(), a.zoom));
    st.develop.placed = None;
}

/// The zoom on the open frame, whether it was free, and the place as
/// fractions of the frame laid out; none at a fit. The place is noted
/// as the frame's own only where the view was moved by hand on it
/// (`Develop::placed`): a frame passed through at the view carried to
/// it has none, so it opens at the place carried the next time too. A
/// frame chosen and left before its picture was laid out passes on the
/// view on its way to it, as moved by hand meanwhile.
fn view_left(st: &mut State) -> Option<(f32, bool, (f32, f32))> {
    let from = st.current?;
    let key = st.key_of(from)?;
    let placed = st.develop.placed.as_ref() == Some(&key);
    if let Some(a) = st.develop.arriving.as_ref().filter(|a| a.frame == key) {
        let left = (a.zoom, a.free, a.at);
        if placed {
            st.develop.places.insert(key, left.2);
        }
        return Some(left);
    }
    if st.develop.zoom <= 0.0 {
        return None;
    }
    // The loupe's picture in Cull, or standing in for a develop, is
    // laid out by the loupe (`cull::lay_out_current`); a develop by
    // the render (`frame_on_show`).
    let loupe = st.culling.cull.is_some() || crate::panel::cull::standing_in(st) == Some(from);
    let laid = if loupe {
        st.culling.laid.as_ref()
    } else {
        st.develop.laid.as_ref()
    }
    .filter(|l| is_frame(&l.of, &key));
    // A size of none waits to re-center the next layout, as after a
    // develop of a new size not laid out yet: the center is still a
    // point of the frame laid out last.
    let size = match st.develop.image_size {
        (iw, ih) if iw > 0 && ih > 0 => Some((iw as f32, ih as f32)),
        _ => laid.map(|l| l.frame.size),
    };
    if let (Some(_), Some((iw, ih))) = (laid, size)
        && iw > 0.0
        && ih > 0.0
    {
        let (cx, cy) = st.develop.center;
        let at = ((cx / iw).clamp(0.0, 1.0), (cy / ih).clamp(0.0, 1.0));
        if placed {
            st.develop.places.insert(key, at);
        }
        return Some((st.develop.zoom, st.develop.zoom_free, at));
    }
    None
}

/// Whether a frame laid out (`Laid::of`) is the frame `key` names.
fn is_frame(
    of: &Option<(PathBuf, Option<std::sync::Arc<str>>)>,
    key: &crate::versions::Key,
) -> bool {
    of.as_ref()
        .is_some_and(|(path, version)| *path == key.path && *version == key.version)
}

/// The view carried to `cell` (`leaving`), while it is the frame it
/// was carried to.
pub(crate) fn arriving_for(st: &State, cell: usize) -> Option<&owners::Arriving> {
    let key = st.key_of(cell)?;
    st.develop.arriving.as_ref().filter(|a| a.frame == key)
}

/// The view carried to the open frame, taken as its picture `of` is
/// first laid out at `size`: the zoom goes in, and the place comes back
/// as a point of the frame. None for another frame's picture, a
/// picture held from the frame before or standing in for it, which
/// leaves the view waiting for the frame's own.
pub(crate) fn take_arriving(
    st: &mut State,
    of: &Option<(PathBuf, Option<std::sync::Arc<str>>)>,
    size: (f32, f32),
) -> Option<(f32, f32)> {
    let open = st.current.and_then(|c| st.key_of(c))?;
    let arriving = st.develop.arriving.as_ref()?;
    if arriving.frame != open || !is_frame(of, &arriving.frame) {
        return None;
    }
    let arriving = st.develop.arriving.take()?;
    st.develop.zoom = arriving.zoom;
    st.develop.zoom_free = arriving.free;
    Some((arriving.at.0 * size.0, arriving.at.1 * size.1))
}

/// How the view was moved, for [`view_taken`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Moved {
    /// By hand, the center from here: a pan, or a zoom about a point.
    From((f32, f32)),
    /// By hand, to a place of the picture on screen whatever it was at:
    /// the navigator, the focus point.
    To,
    /// By hand, to a fit.
    Fit,
    /// By what is left of a scroll begun on the frame before, the
    /// center from here: no choice of a place on this frame.
    Glide((f32, f32)),
}

/// The size of the picture on screen, which the view's center is a
/// point of: the size laid out last while `image_size` is cleared to
/// center the next picture. None before any is laid out: the empty
/// view is one pixel.
fn view_size(st: &State) -> Option<(f32, f32)> {
    [st.develop.image_size, st.develop.centered_in]
        .into_iter()
        .find(|(w, h)| *w > 1 && *h > 1)
        .map(|(w, h)| (w as f32, h as f32))
}

/// The view was moved (a zoom, a fit, a pan) on the frame chosen, called
/// once it has: by hand, the frame's place is its own from here
/// (`view_left`). With the zoom kept between frames, a move made before
/// the frame's own picture is laid out is made on the picture of the
/// frame before, still on screen, and moves the view on its way to the
/// frame by as much: a pan goes on from the frame's own place, not from
/// the one the other frame is seen at. The zoom is then the one carried.
/// A fit arrives fitted.
pub(crate) fn view_taken(st: &mut State, app: &App, moved: Moved) {
    let key = st.current.and_then(|c| st.key_of(c));
    if !matches!(moved, Moved::Glide(_)) {
        st.develop.placed = key.clone();
    }
    let carried = st.develop.arriving.take();
    let comparing = st.culling.cull.as_ref().is_some_and(|c| c.compare > 1);
    let Some(frame) = key.filter(|_| app.get_keep_zoom() && !comparing) else {
        return;
    };
    if moved == Moved::Fit || (carried.is_none() && own_picture_laid(st, &frame)) {
        return;
    }
    // With no develop landed yet there is no picture to hold, and the
    // view is fitted until the frame's own is in
    // (`browser::open::hold_outgoing`): no fit asked for, and the zoom
    // carried stands.
    let (zoom, free) = match &carried {
        _ if st.develop.zoom > 0.0 => (st.develop.zoom, st.develop.zoom_free),
        Some(a) => (a.zoom, a.free),
        None => return,
    };
    let (cx, cy) = st.develop.center;
    let at = match (view_size(st), carried, moved) {
        (Some((w, h)), Some(a), Moved::From((x, y)) | Moved::Glide((x, y))) => {
            (a.at.0 + (cx - x) / w, a.at.1 + (cy - y) / h)
        }
        // The view fitted for want of a picture to hold shows no place.
        (_, Some(a), _) if st.develop.zoom <= 0.0 => a.at,
        (Some((w, h)), ..) => (cx / w, cy / h),
        (None, carried, _) => carried.map_or((0.5, 0.5), |a| a.at),
    };
    st.develop.carried_stand_in = Some((frame.clone(), zoom));
    st.develop.arriving = Some(owners::Arriving {
        frame,
        zoom,
        free,
        at: (at.0.clamp(0.0, 1.0), at.1.clamp(0.0, 1.0)),
    });
}

/// How long the touchpad rests between two scrolls: events nearer than
/// this are one scroll, its glide after the fingers left included.
const SCROLL_REST: std::time::Duration = std::time::Duration::from_millis(150);

/// A touchpad's pan at `now`: whether it is the rest of a scroll begun
/// on another frame than the open one.
fn scroll_glides(st: &mut State, now: std::time::Instant) -> bool {
    let open = st.current.and_then(|c| st.key_of(c));
    let began = match st.develop.scrolled.take() {
        Some((last, frame)) if now.saturating_duration_since(last) < SCROLL_REST => frame,
        _ => open.clone(),
    };
    let glides = began != open;
    st.develop.scrolled = Some((now, began));
    glides
}

/// With the zoom kept between frames, whether the camera picture of
/// another frame still stands in for the open one: the focus point it
/// has is not the open frame's.
fn another_stands_in(st: &State, app: &App) -> bool {
    app.get_keep_zoom()
        && st.culling.cull.is_none()
        && crate::panel::cull::standing_in(st).is_some_and(|f| Some(f) != st.current)
}

/// Whether the picture on screen is the open frame's own, `key`'s,
/// laid out: the loupe's in Cull or standing in, else its develop.
fn own_picture_laid(st: &State, key: &crate::versions::Key) -> bool {
    if st.culling.cull.is_some() || crate::panel::cull::standing_in(st) == st.current {
        st.develop.image_size != (0, 0)
            && st
                .culling
                .laid
                .as_ref()
                .is_some_and(|l| is_frame(&l.of, key))
    } else {
        own_develop(st).is_some()
    }
}

/// The Settings switch to keep the zoom between frames turned off, or
/// the crop opened or closed: the view on its way to the frame chosen
/// is dropped, and its camera picture standing in is held to its own
/// pixels.
pub(crate) fn view_not_carried(st: &mut State) {
    st.develop.arriving = None;
    st.develop.carried_stand_in = None;
}

/// A point of a source `w` by `h` on the same source turned `quarters`
/// quarter turns clockwise: the continuous form of the shader's
/// `texel_at` (`render::texel_of`), read the other way.
fn turned_point((x, y): (f32, f32), (w, h): (f32, f32), quarters: u8) -> (f32, f32) {
    match quarters % 4 {
        1 => (h - y, x),
        2 => (w - x, h - y),
        3 => (y, w - x),
        _ => (x, y),
    }
}

/// A view on a picture standing in, as the zoom and center of the
/// develop's `frame` (of a source `sw` by `sh` under `geometry`,
/// `camera` its camera's frame) on the same place in the picture. A
/// named level (a key, a click to 1:1, the zoom menu) stays that level
/// of the develop; a free zoom (the wheel, a pinch) keeps its scale on
/// screen. The stand-in may be another size than the develop, and the
/// camera's JPEG all of the sensor where the edit crops.
fn stood_onto(
    stood: &crate::owners::StoodView,
    geometry: &Geometry,
    (sw, sh): (f32, f32),
    frame: &greycard_edit::geometry::Frame,
    camera: Option<greycard_edit::geometry::Crop>,
) -> (f32, (f32, f32)) {
    use crate::owners::Stood;
    let (fx, fy) = stood.at;
    let (center, width) = match stood.shows {
        Stood::Frame => ((fx * frame.size.0, fy * frame.size.1), frame.size.0),
        Stood::Camera { cut } => {
            // The camera's picture is the source turned and mirrored
            // as the frame is, cut to the camera's frame or not, and
            // nothing else: the point through it to the source, and
            // through the edit's geometry to its frame.
            let plain = Geometry {
                turns: geometry.turns,
                flip: geometry.flip,
                ..Geometry::default()
            };
            let whole = plain.frame(sw, sh, camera.filter(|_| cut));
            let on = (
                whole.origin.0 + fx * whole.size.0,
                whole.origin.1 + fy * whole.size.1,
            );
            let source = plain.to_source(on, sw, sh);
            let r = geometry.to_plane(source, sw, sh);
            ((r.0 - frame.origin.0, r.1 - frame.origin.1), whole.size.0)
        }
    };
    let center = (
        center.0.clamp(0.0, frame.size.0),
        center.1.clamp(0.0, frame.size.1),
    );
    let zoom = if stood.named {
        stood.zoom
    } else {
        stood.zoom * stood.width / width.max(1.0)
    };
    (zoom, center)
}

/// Whether the picture the viewport draws has said where its camera
/// focused, a point or none: the loupe's picture in hand with its
/// file's head read (or of a file no read can find a point in), the
/// develop the open frame's own. Until then a key's press waits.
pub(crate) fn focus_answered(st: &State) -> bool {
    if compared(st) > 1 && st.culling.cull.is_none() {
        true
    } else if crate::panel::cull::loupe_draws(st) {
        crate::panel::cull::loupe_focus_answered(st)
    } else {
        own_develop(st).is_some()
    }
}

/// Where the camera focused, as the image pixel a view centered on it
/// holds at its center (`develop.center`'s units): the point on the
/// develop the viewport draws, turned as [`camera_crop`] turns the
/// camera's frame, taken through the panel's geometry as a click is
/// ([`view_to_source`] backward). None in a compare view, while the
/// picture drawn is not the open frame's own develop, for a frame
/// whose camera does not say, and for a point the crop leaves out.
pub(crate) fn focus_center(st: &State, app: &App) -> Option<(f32, f32)> {
    if compared(st) > 1 || !source_known(st) {
        return None;
    }
    let lag = own_develop(st)?;
    let (point, tag) = st.develop.drawn_focus?;
    let (_, turn) = st.develop.shown_turn?;
    let (u, v) = point.center(tag.turned(i32::from((turn + lag) % 4)));
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let geometry = read_geometry(app);
    let frame = if app.get_crop_mode() {
        geometry.bounds(sw, sh)
    } else {
        geometry.frame(sw, sh, camera_crop(st))
    };
    let r = geometry.to_plane((u * sw, v * sh), sw, sh);
    let at = (r.0 - frame.origin.0, r.1 - frame.origin.1);
    let (fw, fh) = frame.size;
    ((0.0..=fw).contains(&at.0) && (0.0..=fh).contains(&at.1)).then_some(at)
}

/// The turn the develop on the GPU lags the open frame by, when that
/// develop is the open frame's own; none for another frame's.
pub(crate) fn own_develop(st: &State) -> Option<u8> {
    let shown = st
        .develop
        .shown_turn
        .filter(|_| st.develop.held.is_none())?;
    (Some(shown.0) == st.current)
        .then(|| placeholder::lagging_turn(Some(shown), st.current, current_turn(st)))
}

/// Why a neutral set no white.
#[derive(Debug, PartialEq)]
pub(crate) enum NeutralMiss {
    /// The picture on the GPU is not the open frame's develop yet: a
    /// frame was chosen and its develop has not landed.
    Waiting,
    /// No camera profile to read the white through.
    NoProfile,
    /// The pixel names no white: a channel at nothing.
    NoWhite,
    /// The white would not resolve to a temperature.
    Unresolved(String),
}

impl NeutralMiss {
    /// The status line's words, for the Neutral dropper or for Auto.
    pub(crate) fn said(&self, auto: bool) -> String {
        let what = if auto {
            tr!("auto white balance")
        } else {
            tr!("white balance")
        };
        match self {
            Self::Waiting => tr!("{what}: wait for the develop", what = what),
            Self::NoProfile => tr!("{what}: no camera profile for this frame", what = what),
            Self::NoWhite if auto => tr!("{what}: nothing neutral to read", what = what),
            Self::NoWhite => tr!("nothing to read there"),
            Self::Unresolved(e) => tr!("{what}: {why}", what = what, why = e),
        }
    }
}

/// The white balance the picture on the GPU was developed at, when
/// that picture is the open frame's own develop; `Waiting` in the
/// moment between choosing a frame and its develop landing, when the
/// texture and the base are still the last frame's, and while the
/// profile it was developed through is being read here.
fn own_white(st: &mut State) -> Result<WhiteBase, NeutralMiss> {
    if !crate::panel::color::profile_in_hand(st) {
        return Err(NeutralMiss::Waiting);
    }
    own_develop(st)
        .and(st.develop.base_white)
        .ok_or(NeutralMiss::Waiting)
}

/// Temperature and tint from a pixel of the developed picture that
/// should be grey: what the Neutral dropper and the Auto button both
/// come to. `px` is in the working space at the white the picture was
/// developed at, as [`sample_view_at`] reads it; the white it names goes
/// to the panel, As shot off, and the develop follows, one step of
/// the history. On a miss nothing moves, and the caller says why.
pub(crate) fn white_from_neutral(
    mut st: crate::shared::HeldMut<'_>,
    app: &App,
    px: [f32; 3],
) -> Result<(), NeutralMiss> {
    let base = own_white(&mut st)?;
    if let Some((own, shown)) = base.picture {
        if open_is_picture(&st) {
            return picture_from_neutral(st, app, px, own, shown);
        }
        // A converting raw Negative: the white stage on the
        // positive left its own and shown lights here, but the
        // panel's sliders are a raw's kelvin, not a picture's
        // offset. The light that makes the patch grey is the
        // Custom white to store.
        let light = greycard_edit::white::picture_neutral(px, shown).ok_or(NeutralMiss::NoWhite)?;
        if st.develop.target.is_some() && app.get_panel_tab() == "Masks" {
            let Some((temperature, tint)) =
                crate::panel::color::local_from_light(&mut st, app, light)
            else {
                return Err(NeutralMiss::NoWhite);
            };
            app.set_local_wb_on(true);
            app.set_local_wb_kept(true);
            app.set_local_temperature(temperature);
            app.set_local_tint(tint);
            drop(st);
            app.invoke_stop_placing();
            app.invoke_view_changed();
            return Ok(());
        }
        app.set_as_shot(false);
        app.set_temperature((light.cct as f32).clamp(2000.0, 12000.0));
        app.set_tint((light.duv as f32).clamp(-0.05, 0.05));
        drop(st);
        app.invoke_stop_placing();
        app.invoke_develop_changed();
        return Ok(());
    }
    // Through the profile the develop used, not the file's own: a
    // neutral read through other matrices comes back as another
    // temperature, and the patch the user clicked would not go
    // neutral.
    let profile = white_profile(&mut st).ok_or(NeutralMiss::NoProfile)?;
    let (frame, _) = st.develop.frame.as_ref().ok_or(NeutralMiss::NoProfile)?;
    let gains = greycard_core::color::neutral_gains(px, base.gains, base.matrix)
        .ok_or(NeutralMiss::NoWhite)?;
    let wb =
        resolve_white_balance(frame, &profile, WhitePoint::Coefficients(gains)).map_err(|e| {
            tracing::warn!("white balance from a neutral: {e}");
            NeutralMiss::Unresolved(e.to_string())
        })?;
    let tt = wb.temp_tint;
    // On a mask's own white balance: the white that makes the patch
    // grey is the light there, the same answer whatever the global
    // says. Under the mask at full weight the patch is then grey. With
    // Follow global on, it is stored as that light less the global's.
    if st.develop.target.is_some() && app.get_panel_tab() == "Masks" {
        let Some((temperature, tint)) = crate::panel::color::local_from_light(&mut st, app, tt)
        else {
            return Err(NeutralMiss::NoWhite);
        };
        app.set_local_wb_on(true);
        app.set_local_wb_kept(true);
        app.set_local_temperature(temperature);
        app.set_local_tint(tint);
        drop(st);
        app.invoke_stop_placing();
        app.invoke_view_changed();
        return Ok(());
    }
    app.set_as_shot(false);
    app.set_temperature((tt.cct as f32).clamp(2000.0, 12000.0));
    app.set_tint((tt.duv as f32).clamp(-0.05, 0.05));
    drop(st);
    app.invoke_stop_placing();
    app.invoke_develop_changed();
    Ok(())
}

/// [`white_from_neutral`] on a picture: the light that makes the pixel
/// grey from the one it was shown at, stored as the offset from the
/// picture's own white (`own`), on the global or under a mask, where
/// it is an offset from the global's and Follow global is not offered.
fn picture_from_neutral(
    mut st: crate::shared::HeldMut<'_>,
    app: &App,
    px: [f32; 3],
    own: greycard_core::TempTint,
    shown: greycard_core::TempTint,
) -> Result<(), NeutralMiss> {
    let light = greycard_edit::white::picture_neutral(px, shown).ok_or(NeutralMiss::NoWhite)?;
    if st.develop.target.is_some() && app.get_panel_tab() == "Masks" {
        app.set_local_wb_relative(true);
        let Some((mired, tint)) = crate::panel::color::local_from_light(&mut st, app, light) else {
            return Err(NeutralMiss::NoWhite);
        };
        app.set_local_wb_on(true);
        app.set_local_wb_kept(true);
        app.set_local_temperature(mired);
        app.set_local_tint(tint);
        drop(st);
        app.invoke_stop_placing();
        app.invoke_view_changed();
        return Ok(());
    }
    let (mired, tint) = greycard_edit::white::offset_to(light, own);
    app.set_as_shot(false);
    app.set_temperature(mired as f32);
    app.set_tint(tint as f32);
    drop(st);
    app.invoke_stop_placing();
    app.invoke_develop_changed();
    Ok(())
}

/// How wide a grid of the developed picture the Auto white balance
/// reads: the scopes' width, enough to average and quick to bring back.
const AUTO_WHITE_ACROSS: u32 = 512;

/// What the Auto white balance says when the picture has too little
/// that is neither clipped nor black to read a white from.
pub(crate) fn auto_white_too_little() -> String {
    tr!("auto white balance: not enough of the picture to read")
}

#[cfg(test)]
thread_local! {
    /// The picture the Auto white balance reads in a test, which has
    /// no GPU to read one back from, and its width.
    pub(crate) static AUTO_WHITE_GRID: std::cell::RefCell<Option<(Vec<[f32; 3]>, usize)>> =
        const { std::cell::RefCell::new(None) };
}

/// The whole developed picture, small, in the working space at the
/// white it was developed at, and how many points across: what the
/// Auto white balance and the Light section's Auto read. Under a film
/// it is the scene printed ([`finish::BeforeFilm`]): the white acts on
/// that, and a print's colors are the film's.
fn auto_white_grid(st: &State) -> Option<(Vec<[f32; 3]>, usize)> {
    if matches!(drawn_kind(st), finish::Source::Film(_)) {
        let before = st.develop.drawn_guide.before_film.as_ref()?;
        let (grid, across) = before.grid();
        return Some((grid.to_vec(), across));
    }
    #[cfg(test)]
    if let Some(grid) = AUTO_WHITE_GRID.with(|g| g.borrow_mut().take()) {
        return Some(grid);
    }
    let started = std::time::Instant::now();
    let grid = match st.develop.renderer.as_ref()?.sample_grid(AUTO_WHITE_ACROSS) {
        Ok(grid) => grid,
        Err(e) => {
            tracing::warn!("auto white balance: {e:#}");
            None
        }
    };
    tracing::debug!(
        "auto white balance: read the picture in {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    grid
}

/// The Auto button: the white [`greycard_core::color::auto_neutral`]
/// reads off the whole picture, against the camera's as-shot white,
/// set the way the Neutral dropper sets the one it is shown.
pub(crate) fn auto_white(mut st: crate::shared::HeldMut<'_>, app: &App) {
    let found = (|| {
        let base = own_white(&mut st)?;
        if let Some((own, shown)) = base.picture {
            return auto_picture(&st, base.clip, own, shown);
        }
        let profile = white_profile(&mut st).ok_or(NeutralMiss::NoProfile)?;
        let (frame, _) = st.develop.frame.as_ref().ok_or(NeutralMiss::NoProfile)?;
        let as_shot = resolve_white_balance(frame, &profile, WhitePoint::AsShot)
            .map_err(|e| NeutralMiss::Unresolved(e.to_string()))?
            .coefficients_f32();
        let (grid, width) = auto_white_grid(&st).ok_or(NeutralMiss::Waiting)?;
        Ok(greycard_core::color::auto_neutral(
            &grid,
            width,
            base.gains,
            base.matrix,
            base.clip,
            as_shot,
        ))
    })();
    let miss = match found {
        Ok(Some(px)) => match white_from_neutral(st, app, px) {
            Ok(()) => return,
            Err(miss) => miss,
        },
        Ok(None) => {
            app.set_status(auto_white_too_little().into());
            return;
        }
        Err(miss) => miss,
    };
    app.set_status(miss.said(true).into());
}

/// The Auto white balance's read of a picture, as a pixel as shown: the
/// grid taken back to the picture's own white first, so the prior is
/// its own white wherever the sliders stand and a second press finds
/// what the first did, then grey-world as on a raw with no gains and
/// no matrix, and the answer brought forward to the light shown.
fn auto_picture(
    st: &State,
    clip: f32,
    own: greycard_core::TempTint,
    shown: greycard_core::TempTint,
) -> Result<Option<[f32; 3]>, NeutralMiss> {
    const IDENTITY: greycard_core::color::Matrix3 =
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (back, forward) = match (
        greycard_edit::white::adaptation(shown, own),
        greycard_edit::white::adaptation(own, shown),
    ) {
        (Some(b), Some(f)) => (b, f),
        _ => return Err(NeutralMiss::NoWhite),
    };
    let (grid, width) = auto_white_grid(st).ok_or(NeutralMiss::Waiting)?;
    let grid: Vec<[f32; 3]> = grid
        .iter()
        .map(|px| greycard_core::color::apply3(&back, *px))
        .collect();
    Ok(
        greycard_core::color::auto_neutral(&grid, width, [1.0; 3], IDENTITY, clip, [1.0; 3])
            .map(|px| greycard_core::color::apply3(&forward, px)),
    )
}

/// The Light section's Auto: the Light section's exposure and its four
/// tone sliders set from the open frame's own histogram
/// ([`greycard_edit::auto`]), read off the same grid of the developed
/// picture the Auto white balance reads, so nothing is developed again;
/// under a film, off the scene it printed ([`finish::BeforeFilm`]).
/// One step of the history, under the button's name; only those five
/// sliders change, and pressing it again changes nothing. A raw's
/// develop only, and only once it is up: a miss is logged, not said.
pub(crate) fn auto_light(st: &mut State, app: &App, worker: &Worker) {
    if crate::panel::queue_view::refused(st, "auto light") {
        return;
    }
    let Some(c) = st.current else {
        return;
    };
    // A panel still showing a stand-in is never recorded as a state,
    // as a preset's is not.
    if st.culling.cull.is_none()
        && let Some(why) = crate::rows::not_kept(st, c)
    {
        app.set_status(why.into());
        return;
    }
    if st.culling.cull.is_some() || own_develop(st).is_none() {
        tracing::info!("auto light: the open frame's develop is not up yet");
        return;
    }
    // Any change shows the edit again, this one too, even where Auto then
    // waits for the edit's own print.
    crate::panel::original::off(st, app, false);
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    if !draws_the_edits_film(st, &edit) {
        return;
    }
    let set = match drawn_kind(st) {
        kind @ finish::Source::Scene(_) => {
            let Some((grid, _)) = auto_white_grid(st) else {
                tracing::info!("auto light: the picture could not be read");
                return;
            };
            let kind = kind.lifted(&edit);
            let baseline = kind.baseline(&edit.light);
            let headroom = kind.auto_headroom(&st.develop.drawn_guide);
            let histogram = greycard_edit::auto::Histogram::of_pixels(&grid);
            let set = greycard_edit::auto::auto_light_kept(&histogram, baseline, headroom);
            tracing::info!(
                "auto light: middle {:+.2}, 0.5/50/99.5% {:+.2} {:+.2} {:+.2} stops, baseline {baseline:.2}, headroom {:.2}: {set:?}",
                histogram.trimmed_mean(0.1, 0.9),
                histogram.quantile(0.005),
                histogram.quantile(0.5),
                histogram.quantile(0.995),
                kind.headroom(),
            );
            set
        }
        // What is drawn is the print: Auto reads the scene it was made
        // of, which came with it.
        finish::Source::Film(print) => {
            let before = st.develop.drawn_guide.before_film.as_ref();
            let Some(set) = before.and_then(|b| b.auto_light(print, &edit)) else {
                tracing::info!("auto light: no raw's scene under the film");
                return;
            };
            tracing::info!("auto light: over a film's print: {set:?}");
            set
        }
        finish::Source::Display => {
            tracing::info!("auto light: not a raw");
            return;
        }
    };
    let mut auto = edit.clone();
    auto.light = set.applied(&edit.light);
    if auto == edit {
        return;
    }
    if let Some(edit) = crate::panel::edit::panel_state(st, edit)
        && let Some(mut line) = st.line_mut(c)
    {
        line.record(edit);
    }
    if let Some(mut line) = st.line_mut(c) {
        line.record_as(auto, Some(greycard_edit::history::AUTO_LIGHT.to_string()));
    }
    crate::panel::history::take_current(st, app, worker);
}

/// Whether the picture drawn is on the film `edit` asks for, or on none
/// as it asks for none, so what Auto reads of it is what its sliders
/// act on; logged where it is not: a film just switched, or changed,
/// whose develop has not landed, or the Original's scene under it.
fn draws_the_edits_film(st: &State, edit: &greycard_edit::Edit) -> bool {
    let drawn = match drawn_kind(st) {
        // No Auto either way, which the caller says.
        finish::Source::Display => return true,
        finish::Source::Scene(_) => None,
        finish::Source::Film(_) => match &st.develop.drawn_guide.before_film {
            Some(before) => Some(before.stock()),
            None => return true,
        },
    };
    let asked = greycard_engine::film::stock_here(&edit.film);
    let same = asked.as_ref().map(Option::as_ref) == Some(drawn);
    if !same {
        tracing::info!("auto light: the edit's film is not the drawn picture's yet");
    }
    same
}

/// `source_size` brought to the size the open frame is drawn at, for
/// everything that measures the edit by it (the crop, the masks, the
/// droppers): after a turn, a select in culling, culling left, and a
/// develop's frame.
pub(crate) fn settle_source_size(st: &mut State) {
    if let Some(lag) = own_develop(st) {
        st.develop.source_size = placeholder::turned_size(st.develop.shown_size, lag);
    }
}

/// Whether the picture the crop is measured on stands taller than
/// wide, for the Portrait switch (`portrait-shown` in the window),
/// which under "Original" reads the stored flag against it: the
/// picture as the viewport draws it ([`drawn_picture`]).
pub(crate) fn show_source_shape(st: &State, app: &App) {
    let ((w, h), _) = drawn_picture(st);
    // The camera's frame's shape where it framed one: what Original
    // holds there.
    let (w, h) = Geometry::default().own_shape(w as f32, h as f32, camera_crop(st));
    let tall = h > w;
    if app.get_source_tall() != tall {
        app.set_source_tall(tall);
    }
}

/// The crop's box and its marks put where the view now shows the
/// frame, as a zoom or a pan lands. The frame's draw places them too
/// (`startup`), but by then the window has settled what it repaints,
/// so on that alone they trail the picture by a frame.
pub(crate) fn crop_follows_view(st: &State, app: &App) {
    if !source_known(st) {
        return;
    }
    let geometry = read_geometry(app);
    if app.get_crop_mode() || geometry.past_edge {
        show_crop_on_view(st, app, &geometry);
    }
}

/// The crop's rectangle on the view while cropping, for the overlay:
/// `geometry`'s crop, on the picture as the viewport draws it
/// ([`drawn_picture`]) and through the same mapping, so the outline
/// stands on the screen exactly as the crop will cut the picture
/// under it.
pub(crate) fn show_crop_on_view(st: &State, app: &App, geometry: &Geometry) {
    let ((dw, dh), _) = drawn_picture(st);
    let (sw, sh) = (dw as f32, dh as f32);
    // The view shows the bounds while cropping and the frame itself
    // otherwise (`frame_on_show`); the crop is placed on either, so a
    // frame let past the picture's edge can mark where it is past it
    // outside crop mode too.
    let frame = if app.get_crop_mode() {
        geometry.bounds(sw, sh)
    } else {
        geometry.frame(sw, sh, camera_crop(st))
    };
    let scale = app.window().scale_factor();
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let zoom = effective_zoom(st, vw, vh);
    let center = drawn_center(st, vw, vh);
    let c = geometry.effective_crop(sw, sh, camera_crop(st));
    let (pw, ph) = geometry.plane_size(sw, sh);
    let to_view = |fx: f32, fy: f32| {
        (
            ((fx - frame.origin.0 - center.0) * zoom + vw as f32 / 2.0) / scale,
            ((fy - frame.origin.1 - center.1) * zoom + vh as f32 / 2.0) / scale,
        )
    };
    let (l, t) = to_view(c.x * pw, c.y * ph);
    let (r, b) = to_view((c.x + c.w) * pw, (c.y + c.h) * ph);
    app.set_crop_left(l);
    app.set_crop_top(t);
    app.set_crop_width(r - l);
    app.set_crop_height(b - t);
    let (fw, fh) = (frame.size.0.max(1.0), frame.size.1.max(1.0));
    app.set_nav_crop_x((c.x * pw - frame.origin.0) / fw);
    app.set_nav_crop_y((c.y * ph - frame.origin.1) / fh);
    app.set_nav_crop_w(c.w * pw / fw);
    app.set_nav_crop_h(c.h * ph / fh);
    // Which handles and what of each side stand off the picture is a
    // matter of the crop on its picture alone, the same at any zoom and
    // wherever the view is panned: worked out when one of those has
    // changed, and not again for a view that only moved.
    /// What the marks were last worked out for: the geometry, the crop
    /// shown, and the source's size.
    type Marked = (Geometry, greycard_edit::geometry::Crop, (f32, f32));
    thread_local! {
        static MARKED: std::cell::RefCell<Option<Marked>> =
            const { std::cell::RefCell::new(None) };
    }
    let key = (geometry.clone(), c, (sw, sh));
    let filled =
        app.get_crop_handles_out().row_count() == 8 && app.get_crop_sides_on().row_count() == 8;
    if filled && MARKED.with_borrow(|m| m.as_ref() == Some(&key)) {
        return;
    }
    MARKED.set(Some(key));
    // Each handle that stands off the picture, in the handles' order
    // round the crop from its top left: only a crop let past the edge
    // has any.
    let out: Vec<bool> = [
        (0.0, 0.0),
        (0.5, 0.0),
        (1.0, 0.0),
        (1.0, 0.5),
        (1.0, 1.0),
        (0.5, 1.0),
        (0.0, 1.0),
        (0.0, 0.5),
    ]
    .into_iter()
    .map(|(fx, fy): (f32, f32)| {
        let p = ((c.x + fx * c.w) * pw, (c.y + fy * c.h) * ph);
        let s = geometry.to_source(p, sw, sh);
        geometry.past_edge
            && (!geometry.in_front(p, sw, sh)
                || s.0 < -0.5
                || s.1 < -0.5
                || s.0 > sw + 0.5
                || s.1 > sh + 0.5)
    })
    .collect();
    let shown: Vec<bool> = slint::Model::iter(&app.get_crop_handles_out()).collect();
    if shown != out {
        app.set_crop_handles_out(slint::ModelRc::new(slint::VecModel::from(out)));
    }
    // The stretch of each side on the picture, start and end as
    // fractions of the side: one piece, the picture being convex, and
    // exact (`Geometry::on_source`), half a pixel past the edge
    // counting as on it. A side wholly off it has none.
    let (x0, y0) = (c.x * pw, c.y * ph);
    let (x1, y1) = ((c.x + c.w) * pw, (c.y + c.h) * ph);
    let stretch = |from: (f32, f32), to: (f32, f32)| -> [f32; 2] {
        geometry
            .on_source(from, to, sw, sh, 0.5)
            .map_or([0.0, 0.0], |(a, b)| [a, b])
    };
    let sides: Vec<f32> = if geometry.past_edge {
        [
            stretch((x0, y0), (x1, y0)),
            stretch((x0, y1), (x1, y1)),
            stretch((x0, y0), (x0, y1)),
            stretch((x1, y0), (x1, y1)),
        ]
        .concat()
    } else {
        [0.0, 1.0].repeat(4)
    };
    let shown: Vec<f32> = slint::Model::iter(&app.get_crop_sides_on()).collect();
    if shown != sides {
        app.set_crop_sides_on(slint::ModelRc::new(slint::VecModel::from(sides)));
    }
}

/// What a dropper's press chose, to move with the drag after it.
pub(crate) enum Picking {
    /// A point on a curve: which, its y when pressed, and the press's
    /// y on the view.
    Curve {
        channel: Channel,
        index: usize,
        y0: f32,
        at: f32,
    },
    /// A band of the mixer: its hue and saturation when pressed, and
    /// the press on the view.
    Mixer {
        band: usize,
        hue0: f32,
        sat0: f32,
        at: (f32, f32),
    },
}

/// Whether the dropper `kind` reads the scene from before a film, so
/// the picture is developed with Film off while it is out
/// (`edit_to_develop`): Neutral, the picture's own and a mask's, whose
/// white goes on before the film too, a Color mask's, which reads its
/// hue there, and the defringe's.
pub(crate) fn dropper_before_film(kind: &str) -> bool {
    matches!(kind, "Defringe" | "White" | "Range")
}

/// Whether the dropper `kind` samples a develop of its own, not the
/// picture the edit asks for: the defringe's and the negative's always,
/// Neutral and a Color mask's with Film on.
fn dropper_develops(st: &State, kind: &str) -> bool {
    kind == "Defringe"
        || kind == "Negative"
        || (st.develop.edit.film.enabled && dropper_before_film(kind))
}

/// The dropper in hand put down, with its hint; whether a develop is
/// due: the defringe's or the negative's pass, or the film Neutral or a
/// Color mask's dropper had off, wants its develop back. Part of the one way a tool
/// on the picture is put down (`mask::put_down`), and by itself where
/// only the dropper goes: a tab its button is not on, or another frame
/// letting go of the mask it was a mask's.
#[must_use]
pub(crate) fn dropper_down(st: &mut State, app: &App) -> bool {
    st.develop.picking = None;
    let kind = app.get_picking();
    if kind.is_empty() {
        return false;
    }
    app.set_picking("".into());
    crate::panel::deliver::drop_hint(app, st);
    dropper_develops(st, &kind)
}

/// Whether the dropper `kind`'s button is on the panel's `tab`, with a
/// mask chosen (`masked`) or the global look. A dropper whose button
/// is gone goes down, as a shape does off the Masks tab and a repair
/// tool off the Retouch tab.
pub(crate) fn dropper_on_tab(kind: &str, tab: &str, masked: bool) -> bool {
    match kind {
        "White" | "Curve" | "Mixer" => tab == "Develop" || (tab == "Masks" && masked),
        "Defringe" => tab == "Develop",
        "Negative" => tab == "Film",
        "Focus" | "Vignette" => tab == "Effects",
        "Range" => tab == "Masks" && masked,
        _ => false,
    }
}

/// The dropper put down if its button is no longer on the panel, for
/// the tab and the mask chosen now ([`dropper_on_tab`]); whether a
/// develop is due ([`dropper_down`]).
#[must_use]
pub(crate) fn dropper_off_panel(st: &mut State, app: &App) -> bool {
    let picking = app.get_picking();
    !picking.is_empty()
        && !dropper_on_tab(&picking, &app.get_panel_tab(), st.develop.target.is_some())
        && dropper_down(st, app)
}

/// How far a drag on the view goes, in logical pixels, for a curve
/// point's whole height, the mixer's whole saturation, and its hue
/// from one end to the other.
pub(crate) const PICK_DRAG: f32 = 200.0;

/// The shortest Oklab chroma deviation the defringe's dropper will
/// read a hue off. Below it the click is on a flat color, where the
/// direction is noise; the frames' own mean deviation is an order
/// above this, and a box average is shorter than a pixel's.
pub(crate) const DEFRINGE_PICK_FLOOR: f32 = 1.0e-4;

/// Whether the picture a dropper samples is the open frame's own
/// develop, up on the GPU. Not while the last frame's develop is held
/// up waiting for this one's, nor while a camera picture stands in
/// over the develop, nor between a develop's delivery and the frame
/// that takes it up: the texture is another frame's then, or not
/// what is on screen, and the open frame's size, which the view's
/// mapping reads, is cleared on a select until its develop is up.
pub(crate) fn dropper_reads_develop(st: &State) -> bool {
    own_develop(st).is_some()
        && st.develop.pending.is_none()
        && crate::panel::cull::standing_in(st).is_none()
}

/// Whether a dropper whose read needs its own develop may sample
/// now: the picture on the GPU is the develop the open frame's edit
/// currently asks for, not an earlier one. The Negative and
/// Defringe droppers read the scan with the conversion off, which
/// the pick asked for when it was taken up; until that develop
/// lands, the texture is the converted picture the dropper must
/// not read — a pick in that window is how a C-41 base came back
/// blue-highest. Nor while another develop is still asked for and
/// not yet sent: the debounce holds it back, and the generation
/// has not risen for it yet. Nor where no develop could be asked
/// for at all, which would leave the gate open on a picture no
/// dropper's develop ever made. The Neutral dropper and a Color mask's
/// are two of them with Film on, whose print they must not read. The other droppers
/// read the picture on screen, so any develop of the frame is the
/// right one for them.
pub(crate) fn dropper_develop_current(st: &State, kind: &str) -> bool {
    if !dropper_develops(st, kind) {
        return true;
    }
    st.develop.drawn_generation == st.develop.generation
        && !st.develop.debounce.running()
        && crate::panel::edit::develops_here(st)
}

/// What the status line says to a dropper pressed before the open
/// frame's develop is up; the Neutral dropper's words are its
/// [`NeutralMiss::Waiting`]'s.
pub(crate) fn waiting_said(kind: &str) -> String {
    let what = match kind {
        // A tool waiting: 'white balance: wait for the develop'
        "White" => tr!("white balance"),
        "Curve" => tr!("curve"),
        "Range" => tr!("color range"),
        "Defringe" => tr!("defringe"),
        "Focus" => tr!("Lens blur"),
        "Negative" => tr!("negative"),
        "Vignette" => tr!("Vignette"),
        _ => tr!("color mixer"),
    };
    tr!("{what}: wait for the develop", what = what)
}

/// The hint the status line shows for a dropper in hand, which says so
/// when it has the edit's Film off.
pub(crate) fn picking_hint(st: &State, kind: &str) -> String {
    let film_off = st.develop.edit.film.enabled && dropper_before_film(kind);
    match kind {
        "White" if film_off => {
            tr!("Film is off while picking; click something neutral; Esc to finish")
        }
        "Defringe" if film_off => {
            tr!(
                "defringe and Film are off while picking; zoom to 1:1 and click a fringe; Esc to finish"
            )
        }
        "White" => tr!("click something neutral; Esc to finish"),
        "Curve" => tr!("click a tone to add a point, drag up or down to move it; Esc to finish"),
        "Range" if film_off => {
            tr!(
                "Film is off while picking; click a color to center the mask's hue on it; Esc to finish"
            )
        }
        "Range" => tr!("click a color to center the mask's hue on it; Esc to finish"),
        "Defringe" => {
            tr!("defringe is off while picking; zoom to 1:1 and click a fringe; Esc to finish")
        }
        "Focus" => tr!("Pick focus"),
        "Negative" => tr!("click clear unexposed film; Esc to finish"),
        "Vignette" => tr!("Pick center"),
        _ => {
            tr!(
                "click a color for its band, drag up or down for saturation, sideways for hue; Esc to finish"
            )
        }
    }
}

/// The history step a film base sample is recorded as.
const SAMPLE_BASE_LABEL: &str = "Sample film base";

/// Whether the open frame's size is known, which the view's mapping
/// needs: until its first develop lands it has none, and the crop's
/// fit on a source of no size is 0/0 (its aspect, its keystone), so a
/// straightened frame maps every point to NaN. An outline drawn
/// through that panics in the renderer's tessellator; it waits.
pub(crate) fn source_known(st: &State) -> bool {
    st.develop.source_size.0 > 0 && st.develop.source_size.1 > 0
}

/// The open frame's height over its width, its size known.
pub(crate) fn source_aspect(st: &State) -> f32 {
    st.develop.source_size.1 as f32 / st.develop.source_size.0 as f32
}

pub(crate) fn source_to_view(st: &State, app: &App, u: f32, v: f32) -> (f32, f32) {
    ViewMap::of(st, app).to_view(u, v)
}

/// What the view shows of the open frame's picture at `zoom`: the
/// bounds of the view's corners on the source, as fractions of its
/// sides, which the geometry's map takes straight lines to straight
/// lines for; none for a compare view, a picture held from another
/// frame, or no source yet. The worker's next develop sharpens that
/// first (`worker::Seen`).
pub(crate) fn seen(st: &State, app: &App, zoom: f32) -> Option<crate::worker::Seen> {
    if compared(st) > 1 || !source_known(st) || st.develop.held.is_some() || zoom <= 0.0 {
        return None;
    }
    let scale = app.window().scale_factor();
    let (vw, vh) = (
        app.get_view_width().max(1) as f32 / scale,
        app.get_view_height().max(1) as f32 / scale,
    );
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let mut rect = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for (x, y) in [(0.0, 0.0), (vw, 0.0), (0.0, vh), (vw, vh)] {
        // The masks' units: the source's width over both axes.
        let (u, v) = view_to_source(st, app, x, y);
        let (u, v) = (u, v * sw / sh);
        rect = [
            rect[0].min(u),
            rect[1].min(v),
            rect[2].max(u),
            rect[3].max(v),
        ];
    }
    if !rect.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(crate::worker::Seen {
        rect: rect.map(|v| v.clamp(0.0, 1.0)),
        zoom,
    })
}

/// The picture on screen is a first round whose settle is still to
/// land: not the edit's at rest.
pub(crate) fn settling(st: &State) -> bool {
    st.develop.settle_for == Some(st.develop.generation)
}

/// [`seen`], told to `worker` when it has changed.
pub(crate) fn tell_seen(st: &mut State, app: &App, zoom: f32, worker: &Worker) {
    let now = seen(st, app, zoom);
    if st.develop.seen_told == now {
        return;
    }
    st.develop.seen_told = now;
    worker.set_seen(now);
}

/// The view's mapping of the picture's units, read from the panel
/// once and applied to as many points as a frame has.
pub(crate) struct ViewMap {
    scale: f32,
    view: (f32, f32),
    zoom: f32,
    source: (f32, f32),
    geometry: Geometry,
    origin: (f32, f32),
    center: (f32, f32),
}

impl ViewMap {
    pub(crate) fn of(st: &State, app: &App) -> Self {
        let (vw, vh) = (
            app.get_view_width().max(1) as u32,
            app.get_view_height().max(1) as u32,
        );
        let (sw, sh) = (
            st.develop.source_size.0 as f32,
            st.develop.source_size.1 as f32,
        );
        let geometry = read_geometry(app);
        let frame = if app.get_crop_mode() {
            geometry.bounds(sw, sh)
        } else {
            geometry.frame(sw, sh, camera_crop(st))
        };
        Self {
            scale: app.window().scale_factor(),
            view: (vw as f32, vh as f32),
            zoom: effective_zoom(st, vw, vh),
            source: (sw, sh),
            geometry,
            origin: frame.origin,
            center: drawn_center(st, vw, vh),
        }
    }

    /// A point in the masks' units on the view, logical pixels.
    pub(crate) fn to_view(&self, u: f32, v: f32) -> (f32, f32) {
        let (sw, sh) = self.source;
        let r = self.geometry.to_plane((u * sw, v * sw), sw, sh);
        (
            ((r.0 - self.origin.0 - self.center.0) * self.zoom + self.view.0 / 2.0) / self.scale,
            ((r.1 - self.origin.1 - self.center.1) * self.zoom + self.view.1 / 2.0) / self.scale,
        )
    }

    /// A direction `d` at `at`, both in the masks' units, as the view
    /// shows it there: its length only up to a positive factor. A
    /// keystone turns directions differently from place to place.
    pub(crate) fn direction_on_view(&self, at: (f32, f32), d: (f32, f32)) -> (f32, f32) {
        let (sw, sh) = self.source;
        let j = self.geometry.plane_jacobian((at.0 * sw, at.1 * sw), sw, sh);
        (j[0][0] * d.0 + j[0][1] * d.1, j[1][0] * d.0 + j[1][1] * d.1)
    }

    /// The direction at `at`, in the masks' units, that the view shows
    /// as `d`: [`Self::direction_on_view`] undone, up to a positive
    /// factor. None where the map folds the plane flat.
    pub(crate) fn direction_in_source(&self, at: (f32, f32), d: (f32, f32)) -> Option<(f32, f32)> {
        let (sw, sh) = self.source;
        let j = self.geometry.plane_jacobian((at.0 * sw, at.1 * sw), sw, sh);
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let s = det.signum();
        Some((
            s * (j[1][1] * d.0 - j[0][1] * d.1),
            s * (j[0][0] * d.1 - j[1][0] * d.0),
        ))
    }
}

/// A point of the view (logical pixels) in the masks' units: the
/// source position under it, over the source's width.
pub(crate) fn view_to_source(st: &State, app: &App, x: f32, y: f32) -> (f32, f32) {
    let scale = app.window().scale_factor();
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let zoom = effective_zoom(st, vw, vh);
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let geometry = read_geometry(app);
    let frame = if app.get_crop_mode() {
        geometry.bounds(sw, sh)
    } else {
        geometry.frame(sw, sh, camera_crop(st))
    };
    let center = drawn_center(st, vw, vh);
    let r = (
        (x * scale - vw as f32 / 2.0) / zoom + center.0 + frame.origin.0,
        (y * scale - vh as f32 / 2.0) / zoom + center.1 + frame.origin.1,
    );
    let at = geometry.to_source(r, sw, sh);
    (at.0 / sw, at.1 / sw)
}

/// Whether a point of the view (logical pixels) lies on the picture
/// as shown, the crop's frame (or the whole plane in crop mode), not
/// on the grey around it.
pub(crate) fn view_on_picture(st: &State, app: &App, x: f32, y: f32) -> bool {
    let source = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let ((fx, fy), (fw, fh)) = view_in_frame(st, app, x, y, source, &read_geometry(app));
    (0.0..=fw).contains(&fx) && (0.0..=fh).contains(&fy)
}

/// Whether a point of the view (logical pixels) lies on the picture
/// as the pan and the zoom place it, not on the canvas round it: what
/// a drag needs under its press to pan. A compare view's tiles each
/// place their own frame, so every point there counts as on one, and
/// so does every point once a drag has carried the whole picture off
/// the view, so the next drag can bring it back. It reads
/// `image_size`, not the source and the panel's geometry as
/// [`view_on_picture`] does, because that is the drawn picture's
/// frame, whatever a peek or a held picture shows.
pub(crate) fn picture_at(st: &State, app: &App, x: f32, y: f32) -> bool {
    if compared(st) > 1 {
        return true;
    }
    let scale = app.window().scale_factor();
    let view = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let zoom = effective_zoom(st, view.0, view.1);
    let (center, image) = (drawn_center(st, view.0, view.1), st.develop.image_size);
    !zoom::in_view(view, zoom, center, image)
        || zoom::on_picture((x * scale, y * scale), view, zoom, center, image)
}

/// A point of the view (logical pixels) on the picture as shown, as
/// fractions of the frame's width and height, which is how the
/// scopes' analysis picture covers it, and the frame's size in its
/// pixels; `None` off the picture, and while the picture on the GPU
/// is not the open frame's own develop (a held one, or another
/// frame's), whose frame the scopes measure by an edit the panel no
/// longer shows.
pub(crate) fn view_to_frame(
    st: &State,
    app: &App,
    x: f32,
    y: f32,
) -> Option<((f32, f32), (f32, f32))> {
    own_develop(st)?;
    // The picture and the edit the frame's notifier draws and
    // analyzes by: the drawn picture, turned as it is drawn, under
    // the peeked edit or the panel's. The held one is excluded above.
    let ((dw, dh), _) = drawn_picture(st);
    let geometry = match &st.develop.peek {
        Some(peek) => peek.geometry.clone(),
        None => read_geometry(app),
    };
    let ((fx, fy), (fw, fh)) = view_in_frame(st, app, x, y, (dw as f32, dh as f32), &geometry);
    let (u, v) = (fx / fw, fy / fh);
    ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then_some(((u, v), (fw, fh)))
}

/// A point of the view (logical pixels) in the frame's pixels from
/// its top left, and the frame's size, for a picture of `(sw, sh)`
/// under `geometry`.
fn view_in_frame(
    st: &State,
    app: &App,
    x: f32,
    y: f32,
    (sw, sh): (f32, f32),
    geometry: &Geometry,
) -> ((f32, f32), (f32, f32)) {
    let scale = app.window().scale_factor();
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let zoom = effective_zoom(st, vw, vh);
    let frame = if app.get_crop_mode() {
        geometry.bounds(sw, sh)
    } else {
        geometry.frame(sw, sh, camera_crop(st))
    };
    let center = drawn_center(st, vw, vh);
    let at = (
        (x * scale - vw as f32 / 2.0) / zoom + center.0,
        (y * scale - vh as f32 / 2.0) / zoom + center.1,
    );
    (at, frame.size)
}

/// The center the develop's view is drawn about in a view of `vw` by
/// `vh` physical pixels: `develop.center` moved as the renderer moves
/// it (`magnify::grid_center`), so the source position under each
/// target pixel, the center plus the frame's origin as last laid out,
/// is on the target's pixel grid, and a pointer is mapped to the
/// picture pixel drawn under it, never its neighbor. `develop.center`
/// itself stays where the pan left it, so a slow drag still adds up.
///
/// The center as it is wherever the viewport draws something other
/// than the develop: the compare view, whose tiles each place their
/// own frame; the culling loupe; and the camera's picture standing in
/// for a develop in Develop (`cull::loupe_draws` covers it), which is
/// drawn from a copy at its own scale, in its own tile, at a zoom held
/// to the copy's 1:1 (`cull::tile_view`, `cull::stand_in_most`). Its
/// drawn center is that copy's grid, not the develop's, and mapping
/// through it would repeat the loupe's layout here. The raw center is
/// off from the drawn one by under half a physical pixel, and the
/// develop that lands in its place is mapped through its own.
pub(crate) fn drawn_center(st: &State, vw: u32, vh: u32) -> (f32, f32) {
    if compared(st) > 1 || crate::panel::cull::loupe_draws(st) {
        return st.develop.center;
    }
    let origin = st
        .develop
        .laid
        .as_ref()
        .map_or((0.0, 0.0), |l| l.frame.origin);
    greycard_viewport::render::magnify::grid_center(
        st.develop.center,
        origin,
        effective_zoom(st, vw, vh),
        (0, 0, vw, vh),
    )
}

/// The center a zoom from `old` to `new` leaves, the point `p` from
/// the view's (or its tile's) middle, physical pixels, held. About a
/// pointer it is the drawn center ([`drawn_center`]) that is moved, so
/// the frame pixel drawn under the pointer comes back under it, but
/// for the new center's own put on the grid (under half a target
/// pixel); the center a drag left can be half a frame pixel off it,
/// which a zoom in from the fit multiplies. About the middle (the z and
/// space keys) the center stays as it is, which `focus_arrived` and
/// the loupe read as the middle the key left.
pub(crate) fn zoomed_center(
    st: &State,
    (vw, vh): (u32, u32),
    old: f32,
    new: f32,
    (px, py): (f32, f32),
) -> (f32, f32) {
    let middle = px.abs() < 1e-2 && py.abs() < 1e-2;
    let from = if middle {
        st.develop.center
    } else {
        drawn_center(st, vw, vh)
    };
    (from.0 + px / old - px / new, from.1 + py / old - py / new)
}

#[cfg(test)]
thread_local! {
    /// The analysis picture the readout under the pointer reads in a
    /// test, which has no GPU to read one back from, with the coverage
    /// in the alpha.
    pub(crate) static HOVER_PICTURE: std::cell::RefCell<Option<greycard_viewport::Rgba8>> =
        const { std::cell::RefCell::new(None) };
}

/// [`Renderer::analyzed_at`] for the state.
fn analyzed_at(st: &State, u: f32, v: f32, radius: f32) -> Option<scope::Reading> {
    #[cfg(test)]
    if let Some(read) = HOVER_PICTURE.with(|p| {
        p.borrow().as_ref().map(|p| {
            scope::under_pointer(&p.pixels, p.width as usize, p.height as usize, u, v, radius)
        })
    }) {
        return read;
    }
    st.develop.renderer.as_ref()?.analyzed_at(u, v, radius)
}

/// The scope's sampling area at a view position, in frame fractions.
fn scope_sample_at(st: &State, app: &App, x: f32, y: f32) -> Option<(f32, f32, f32)> {
    let ((u, v), (fw, _)) = view_to_frame(st, app, x, y)?;
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let radius =
        HOVER_REACH * app.window().scale_factor() / effective_zoom(st, vw, vh) / fw.max(1.0);
    Some((u, v, radius))
}

/// A point in the source at the frame's turn when it was pinned.
pub(crate) struct Readout {
    at: (f32, f32),
    turn: u8,
    color: Option<[f32; 3]>,
}

fn readout_point(point: &Readout, turn: u8) -> (f32, f32) {
    match (turn % 4 + 4 - point.turn % 4) % 4 {
        1 => (1.0 - point.at.1, point.at.0),
        2 => (1.0 - point.at.0, 1.0 - point.at.1),
        3 => (point.at.1, 1.0 - point.at.0),
        _ => point.at,
    }
}

fn can_add_readout(st: &State, app: &App, x: f32, y: f32) -> bool {
    !(app.get_cull_mode()
        || app.get_placeholder()
        || app.get_original_on()
        || st.develop.peek.is_some()
        || own_develop(st) != Some(0)
        || !source_known(st)
        || on_original_half(app, x)
        || view_to_frame(st, app, x, y).is_none())
}

/// Whether a view point (logical pixels) is left of the split's
/// divider, on the Original, whose values a pin does not read: the
/// view hides a pin there, and none is put or dragged there.
fn on_original_half(app: &App, x: f32) -> bool {
    app.get_beside_on()
        && app.get_beside_split()
        && app.get_beside_ready()
        && x < app.get_view_width() as f32 / app.window().scale_factor() * app.get_beside_at()
}

fn add_readout(st: &mut State, app: &App, x: f32, y: f32) {
    if !can_add_readout(st, app, x, y) {
        tracing::warn!("cannot add an RGB readout until the photo's develop is shown");
        return;
    }
    let (u, v) = view_to_source(st, app, x, y);
    let (w, h) = st.develop.source_size;
    let at = (u, v * w as f32 / h as f32);
    if !at.0.is_finite() || !at.1.is_finite() {
        tracing::warn!("cannot add an RGB readout at a non-finite photo position");
        return;
    }
    st.develop.readouts.push(Readout {
        at,
        turn: current_turn(st),
        color: None,
    });
    show_readouts(st, app);
    app.window().request_redraw();
}

fn move_readout(st: &mut State, app: &App, id: i32, x: f32, y: f32) {
    let Ok(i) = usize::try_from(id) else {
        tracing::warn!(id, "cannot move an RGB readout with an invalid id");
        return;
    };
    if i >= st.develop.readouts.len() || !x.is_finite() || !y.is_finite() {
        tracing::warn!(
            id,
            x,
            y,
            "cannot move an RGB readout to an invalid position"
        );
        return;
    }
    let scale = app.window().scale_factor();
    if !(0.0..app.get_view_width() as f32 / scale).contains(&x)
        || !(0.0..app.get_view_height() as f32 / scale).contains(&y)
        || !can_add_readout(st, app, x, y)
    {
        return;
    }
    let (u, v) = view_to_source(st, app, x, y);
    let (w, h) = st.develop.source_size;
    let at = (u, v * w as f32 / h as f32);
    if !at.0.is_finite() || !at.1.is_finite() {
        tracing::warn!("cannot move an RGB readout to a non-finite photo position");
        return;
    }
    let turn = current_turn(st);
    let point = &mut st.develop.readouts[i];
    point.at = at;
    point.turn = turn;
    point.color = None;
    show_readouts(st, app);
    app.window().request_redraw();
}

/// Refresh the overlay from the same analysis picture the scopes use.
pub(crate) fn show_readouts(st: &mut State, app: &App) {
    let visible = !app.get_culling()
        && !app.get_placeholder()
        && st.develop.peek.is_none()
        && own_develop(st) == Some(0)
        && source_known(st);
    let mut rows = Vec::new();
    if visible && !st.develop.readouts.is_empty() {
        let turn = current_turn(st);
        let (w, h) = st.develop.source_size;
        let map = ViewMap::of(st, app);
        let scale = app.window().scale_factor();
        let (vw, vh) = (
            app.get_view_width() as f32 / scale,
            app.get_view_height() as f32 / scale,
        );
        for i in 0..st.develop.readouts.len() {
            let (u, v) = readout_point(&st.develop.readouts[i], turn);
            let (x, y) = map.to_view(u, v * h as f32 / w as f32);
            if !(0.0..vw).contains(&x) || !(0.0..vh).contains(&y) {
                continue;
            }
            let Some((fx, fy, radius)) = scope_sample_at(st, app, x, y) else {
                continue;
            };
            if let Some(reading) = analyzed_at(st, fx, fy, radius) {
                st.develop.readouts[i].color = Some(reading.color);
            }
            let color = st.develop.readouts[i].color;
            let value = |v: Option<f32>| -> slint::SharedString {
                v.map_or_else(|| "--".into(), |v| scope::level(v).to_string().into())
            };
            rows.push(crate::RgbReadout {
                id: i as i32,
                x,
                y,
                red: value(color.map(|c| c[0])),
                green: value(color.map(|c| c[1])),
                blue: value(color.map(|c| c[2])),
                luma: value(color.map(scope::luma)),
                luma_only: st.develop.readouts_luma_only,
            });
        }
    }
    let shown = app.get_rgb_readouts();
    let same = shown.row_count() == rows.len()
        && rows.iter().enumerate().all(|(i, row)| {
            shown.row_data(i).is_some_and(|old| {
                old.id == row.id
                    && old.x == row.x
                    && old.y == row.y
                    && old.red == row.red
                    && old.green == row.green
                    && old.blue == row.blue
                    && old.luma == row.luma
                    && old.luma_only == row.luma_only
            })
        });
    if !same {
        match shown.as_any().downcast_ref::<VecModel<crate::RgbReadout>>() {
            Some(model) if model.row_count() == rows.len() => {
                for (i, row) in rows.into_iter().enumerate() {
                    model.set_row_data(i, row);
                }
            }
            _ => app.set_rgb_readouts(ModelRc::new(VecModel::from(rows))),
        }
    }
}

/// The color under the pointer on the scopes: its marks and its
/// levels, read from the analysis picture the scopes binned, so each
/// mark sits on the trace it is part of. None off the picture, in
/// culling, where there are no scopes, while the camera's JPEG stands
/// in for a develop, which they do not describe, or before the first
/// analysis.
pub(crate) fn show_hover(st: &mut State, app: &App) {
    let at = st
        .develop
        .hover
        .filter(|_| !app.get_culling() && !app.get_placeholder())
        .and_then(|(x, y)| scope_sample_at(st, app, x, y));
    let reading = at.and_then(|(u, v, radius)| analyzed_at(st, u, v, radius));
    let Some(reading) = reading else {
        // On the open frame's own develop, its analysis not back yet:
        // a re-develop of this frame just landed and dropped the last
        // one's pixels. What is shown on this scope stays until the
        // new picture lands, rather than blink off and come back
        // without the glide.
        if at.is_some()
            && st
                .develop
                .hover_shown
                .is_some_and(|(scope, _)| scope == st.develop.scope)
        {
            return;
        }
        st.develop.hover_shown = None;
        if !app.get_scope_readout().is_empty() || app.get_scope_marks().row_count() > 0 {
            app.set_scope_readout("".into());
            app.set_scope_marks(ModelRc::default());
        }
        return;
    };
    // A move within the same reading, or the two reports of one
    // diagonal move, changes nothing on the scope.
    let shown = (st.develop.scope, reading);
    if st.develop.hover_shown == Some(shown) {
        return;
    }
    st.develop.hover_shown = Some(shown);
    let vector_zoom = if app.get_vector_zoom() { 2.0 } else { 1.0 };
    let marks: Vec<ScopeMark> =
        scope::marks_with_zoom(st.develop.scope, reading.color, reading.across, vector_zoom)
            .into_iter()
            .map(|m| ScopeMark {
                x: m.x,
                y: m.y,
                channel: m.channel as i32,
            })
            .collect();
    // The same rows moved where there are as many, so the marks glide
    // to the next color (the `.slint` side animates them) rather than
    // being made anew at it.
    let shown = app.get_scope_marks();
    match shown.as_any().downcast_ref::<VecModel<ScopeMark>>() {
        Some(rows) if rows.row_count() == marks.len() => {
            for (i, m) in marks.into_iter().enumerate() {
                rows.set_row_data(i, m);
            }
        }
        _ => app.set_scope_marks(ModelRc::new(VecModel::from(marks))),
    }
    app.set_scope_readout(scope::readout(reading.color).into());
    // Outside the scopes' selection the pixel is on no trace: its
    // marks show faded where it would be, against the selection's.
    app.set_scope_marks_outside(!reading.selected);
}

/// How far about the pointer or a pin the readout reads, logical pixels.
const HOVER_REACH: f32 = 3.0;

/// The pointer left the view: the color under it comes off the
/// scope, now, or a frame's time later while the state is borrowed
/// now: a delay, not the loop's next turn, so a nested event loop
/// holding the borrow does not spin it.
fn hover_left(state: Rc<Shared>, app_weak: slint::Weak<App>) {
    let Some(app) = app_weak.upgrade() else {
        return;
    };
    if let Ok(mut st) = state.try_borrow_mut() {
        st.develop.hover = None;
        show_hover(&mut st, &app);
        return;
    }
    slint::Timer::single_shot(std::time::Duration::from_millis(16), move || {
        hover_left(state, app_weak)
    });
}

/// A point of the view (logical pixels) in the crop's own units:
/// fractions of the leveled plane, the same a handle's drag reads and
/// writes. Where `view_to_source` goes on to the source through the
/// perspective and the turn, this stops a step earlier, at the plane
/// a fresh crop is drawn on.
pub(crate) fn view_to_plane(st: &State, app: &App, x: f32, y: f32) -> (f32, f32) {
    let scale = app.window().scale_factor();
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let zoom = effective_zoom(st, vw, vh);
    let (sw, sh) = (
        st.develop.source_size.0 as f32,
        st.develop.source_size.1 as f32,
    );
    let geometry = read_geometry(app);
    let frame = if app.get_crop_mode() {
        geometry.bounds(sw, sh)
    } else {
        geometry.frame(sw, sh, camera_crop(st))
    };
    let (pw, ph) = geometry.plane_size(sw, sh);
    let center = drawn_center(st, vw, vh);
    let r = (
        (x * scale - vw as f32 / 2.0) / zoom + center.0 + frame.origin.0,
        (y * scale - vh as f32 / 2.0) / zoom + center.1 + frame.origin.1,
    );
    (r.0 / pw, r.1 / ph)
}

/// The color pick's sample sizes, the viewport's.
pub(crate) use greycard_viewport::render::{SAMPLE_SIZES, sample_reach, sample_size};

/// The developed picture under a point of the view (logical pixels):
/// the mean of the square of `reach` pixels each way about it, in the
/// working space at the white it was developed at; `None` off the
/// picture or without one. The droppers' usual reach is two, a 5x5;
/// the color pick's is chosen, and the defringe's dropper takes its
/// local mean over a wider one.
pub(crate) fn sample_view_at(
    st: &State,
    app: &App,
    x: f32,
    y: f32,
    reach: u32,
) -> Option<[f32; 3]> {
    let (u, v) = view_to_source(st, app, x, y);
    let sw = st.develop.source_size.0 as f32;
    let (px, py) = ((u * sw).round() as i64, (v * sw).round() as i64);
    let (size, lag) = drawn_picture(st);
    if px < 0 || py < 0 || px >= i64::from(size.0) || py >= i64::from(size.1) {
        return None;
    }
    // The texture may still be the develop at the turn before; the
    // pixel is read where it holds this one.
    let (px, py) = placeholder::texel_of((px, py), size, lag);
    match st.develop.renderer.as_ref()?.sample(px, py, reach) {
        Ok(sample) => sample,
        Err(e) => {
            tracing::warn!("pick: {e:#}");
            None
        }
    }
}

/// A sampled pixel taken to the panel's white and through the
/// panel's look to the stages the droppers read.
pub(crate) fn pick_stages(st: &mut State, app: &App, px: [f32; 3]) -> finish::Picked {
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    pick_through(st, app, px, &edit)
}

/// What a wheel's pick reads: [`pick_stages`] with the grading and
/// the tint out, the rest of the look in. A second pick on a cast the
/// wheel already pushes still answers the cast's hue, not the pushed
/// one, so the pick does not chase itself. The hue, and the Oklab
/// chroma there for a wheel at nothing to take its amount from.
pub(crate) fn wheel_pick(st: &mut State, app: &App, px: [f32; 3]) -> (f32, f32) {
    let edit = greycard_edit::Edit {
        grading: Default::default(),
        tint: greycard_edit::Tint::OFF,
        ..read_edit(app, &st.develop.edit, st.develop.target)
    };
    let picked = pick_through(st, app, px, &edit);
    (picked.shown_hue, picked.shown_chroma)
}

fn pick_through(
    st: &mut State,
    app: &App,
    px: [f32; 3],
    edit: &greycard_edit::Edit,
) -> finish::Picked {
    let key = (app.get_as_shot(), app.get_temperature(), app.get_tint());
    let m = preview_white(st, key);
    let px: [f32; 3] = std::array::from_fn(|r| m[r][0] * px[0] + m[r][1] * px[1] + m[r][2] * px[2]);
    finish::pick(
        px,
        &edit.light.effective(),
        &edit.acting_mixer(),
        &edit.color,
        &edit.bw,
        &edit.tint,
        &edit.curves.bake_with(&edit.grading),
        drawn_kind(st).lifted(edit),
        edit.display_curve,
        crate::panel::startup::profile_tone(st, edit).as_ref(),
        st.develop.drawn_guide.frame_range(),
    )
}

/// The Navigator's Fit or Fill and the level a click zooms to, as the
/// settings file has them; the third button starts at the click's. A
/// file without one (one from before it) keeps the window's 1:1, so a
/// click on the picture zooms to 1:1 as it did.
pub(crate) fn show_zoom_prefs(app: &App, remembered: &crate::settings::Settings) {
    app.set_fit_pref(if remembered.zoom_fill { "fill" } else { "fit" }.into());
    if let Some(z) = remembered.user_zoom.filter(|z| z.is_finite() && *z > 0.0) {
        let z = z.clamp(0.02, 16.0);
        app.set_click_zoom(z);
        app.set_user_zoom(z);
    }
}

/// Whether the default view (`zoom == 0`) currently fills the viewport.
/// Compare view and crop mode always stay on Fit.
pub(crate) fn fills(st: &State) -> bool {
    st.develop.fill && compared(st) <= 1 && !st.develop.crop_mode
}

/// Reports the glide destination during an active glide so intermediate frames
/// do not overwrite the saved custom zoom.
pub(crate) fn zoom_mode(st: &State, vw: u32, vh: u32) -> (&'static str, f32) {
    let (asked, zoom) = match st.develop.zoom_glide {
        Some(g) => (g.asked, g.to.0),
        None => (st.develop.zoom, effective_zoom(st, vw, vh)),
    };
    if asked <= 0.0 {
        return (if fills(st) { "fill" } else { "fit" }, zoom);
    }
    let mode = if (asked - 1.0).abs() < 1e-4 {
        "100"
    } else {
        "custom"
    };
    (mode, zoom)
}

pub(crate) fn show_zoom_mode(st: &State, app: &App, vw: u32, vh: u32) {
    let (mode, level) = zoom_mode(st, vw, vh);
    if app.get_zoom_mode() != mode {
        app.set_zoom_mode(mode.into());
    }
    if (app.get_zoom_level() - level).abs() > 1e-5 {
        app.set_zoom_level(level);
    }
    if mode == "custom" && (app.get_user_zoom() - level).abs() > 1e-5 {
        app.set_user_zoom(level);
    }
}

/// The zoom in words for the panel: fitted, filled, or a percentage of 1:1.
pub(crate) fn zoom_label(zoom: f32, fill: bool) -> slint::SharedString {
    if zoom > 0.0 {
        format!("{}%", (zoom * 100.0).round() as i32).into()
    } else if fill {
        tr!("zoom" => "Fill").into()
    } else {
        tr!("zoom" => "Fit").into()
    }
}

/// The canvas's shade after one of its keys, and the shade the white
/// and black keys go back to: `key` 0 the next shade round (black,
/// the greys, white, black again), letting go of the one to go back
/// to; 1 white, 2 black, and the same key again back to the shade
/// before. One to the other (white, then black) still goes back to
/// the shade before both; again with none to go back to, as on a
/// white chosen by hand, goes to mid grey.
pub(crate) fn canvas_keyed(choice: i32, back: Option<i32>, key: i32) -> (i32, Option<i32>) {
    const MID_GREY: i32 = 2;
    let last = crate::render::CANVAS_NAMES.len() as i32 - 1;
    let choice = choice.clamp(0, last);
    let target = match key {
        1 => last,
        2 => 0,
        _ => return ((choice + 1) % (last + 1), None),
    };
    if choice == target {
        (back.unwrap_or(MID_GREY), None)
    } else {
        (target, back.or(Some(choice)))
    }
}

/// [`zoom::effective`] for the state: the zoom it holds, the cell
/// the compare view gives, the mat on one frame alone, and the size
/// of the picture on the GPU.
///
/// A zoom on the camera's picture standing in is the zoom it is drawn
/// at (`drawn_zoom`), so the pointer's arithmetic (the pan, a click on
/// the picture) is of what is on screen.
pub(crate) fn effective_zoom(st: &State, vw: u32, vh: u32) -> f32 {
    drawn_zoom(st, chosen_zoom(st, vw, vh), vw, vh)
}

thread_local! {
    pub(crate) static GLIDES: std::cell::Cell<bool> = const { std::cell::Cell::new(!cfg!(test)) };
}

pub(crate) fn view_now(st: &State, app: &App) -> (f32, (f32, f32)) {
    let (vw, vh) = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    (effective_zoom(st, vw, vh), st.develop.center)
}

pub(crate) fn glide_from(st: &mut State, app: &App, from: (f32, (f32, f32))) {
    st.develop.zoom_glide = None;
    let to = view_now(st, app);
    if !GLIDES.with(std::cell::Cell::get) || from == to || from.0 <= 0.0 || to.0 <= 0.0 {
        return;
    }
    st.develop.zoom_glide = Some(crate::owners::ZoomGlide {
        from,
        to,
        asked: st.develop.zoom,
        started: std::time::Instant::now(),
        last: from,
    });
    st.develop.zoom = from.0;
    st.develop.center = from.1;
    app.window().request_redraw();
}

pub(crate) fn glide_step(st: &mut State, app: &App) {
    glide_step_at(st, app, std::time::Instant::now());
}

pub(crate) fn glide_step_at(st: &mut State, app: &App, now: std::time::Instant) {
    let Some(mut glide) = st.develop.zoom_glide else {
        return;
    };
    if (st.develop.zoom, st.develop.center) != glide.last {
        st.develop.zoom_glide = None;
        return;
    }
    let t = now.saturating_duration_since(glide.started).as_secs_f32() / zoom::GLIDE.as_secs_f32();
    if t >= 1.0 {
        st.develop.zoom = glide.asked;
        st.develop.center = glide.to.1;
        st.develop.zoom_glide = None;
        crop_follows_view(st, app);
        return;
    }
    let (z, c) = zoom::between(glide.from, glide.to, t);
    st.develop.zoom = z;
    st.develop.center = c;
    glide.last = (z, c);
    st.develop.zoom_glide = Some(glide);
    crop_follows_view(st, app);
    app.window().request_redraw();
}

/// The zoom chosen, as `effective_zoom` but never held: what the
/// develop lands at, and what a zoom about the cursor steps from.
pub(crate) fn chosen_zoom(st: &State, vw: u32, vh: u32) -> f32 {
    if st.develop.zoom <= 0.0 && fills(st) {
        let (iw, ih) = st.develop.image_size;
        if iw == 0 || ih == 0 {
            return 1.0;
        }
        return zoom::fill(zoom_cell(st, vw, vh), (iw, ih)).clamp(0.02, 16.0);
    }
    zoom::effective(
        st.develop.zoom,
        zoom_cell(st, vw, vh),
        st.develop.image_size,
    )
}

/// The view's cell, matted on one frame alone.
fn zoom_cell(st: &State, vw: u32, vh: u32) -> (u32, u32) {
    let cell = view_cell(st, vw, vh);
    if st.develop.mat && tiles_up(st) <= 1 {
        zoom::matted(cell)
    } else {
        cell
    }
}

/// `zoom` as drawn: while the camera's picture stands in for the
/// develop, held to its own 1:1 (`cull::stand_in_most`) or the fit,
/// whichever is larger, so a zoom in never draws it smaller than the
/// fit; as it is otherwise, and below that.
pub(crate) fn drawn_zoom(st: &State, zoom: f32, vw: u32, vh: u32) -> f32 {
    match crate::panel::cull::stand_in_most(st) {
        Some(most) if st.develop.zoom > 0.0 => {
            let fit = zoom::effective(0.0, zoom_cell(st, vw, vh), st.develop.image_size);
            zoom.min(most.max(fit))
        }
        _ => zoom,
    }
}

/// A wheel's step from `zoom` by `factor` (1.25 in, 0.8 out) with the
/// actual pixels switch on: a step in past 160% goes to the next whole
/// zoom (2, 3, 4, ...), where the picture's pixels are drawn, and a
/// step out from past 200% to the whole zoom below; up to 160% and
/// out from 200%, the ordinary step. A zoom a hair off a whole one
/// counts as it.
pub(crate) fn whole_step(zoom: f32, factor: f32) -> f32 {
    const NEAR: f32 = 1e-3;
    let next = zoom * factor;
    if factor > 1.0 && zoom >= 2.0 - NEAR {
        (zoom + NEAR).floor() + 1.0
    } else if factor > 1.0 && next > 1.6 + NEAR {
        2.0
    } else if factor < 1.0 && zoom > 2.0 + NEAR {
        ((zoom - NEAR).ceil() - 1.0).max(2.0)
    } else {
        next
    }
}

/// Whether a zoom's factor is a wheel's click or a key's step, which
/// the actual pixels switch takes through whole zooms; anything else
/// is a pinch's, free.
fn a_step(factor: f32) -> bool {
    (factor - 1.25).abs() < 1e-4 || (factor - 0.8).abs() < 1e-4
}

/// How many frames the compare view is showing, 1 for none.
fn compared(st: &State) -> usize {
    st.culling
        .cull
        .as_ref()
        .or(st.culling.hold.as_ref())
        .map_or(1, |c| c.compare)
}

/// How many tiles the compare view draws: fewer than it was asked for
/// where fewer frames are shown.
fn tiles_up(st: &State) -> usize {
    match st.culling.cull.as_ref() {
        Some(cull) if cull.compare > 1 => cull.rows(&st.views.shown).len().max(1),
        _ => 1,
    }
}

/// [`zoom::cell`] for the state: the room of one tile of those drawn.
pub(crate) fn view_cell(st: &State, vw: u32, vh: u32) -> (u32, u32) {
    zoom::cell(vw, vh, tiles_up(st))
}

/// The output the export sheet's color space `key` names, for the
/// viewport: read again only when the key changes, since the display is
/// synced every frame and a profile file is looked at on disk. A key
/// naming no space or a file that does not serve is shown in sRGB, and
/// the log says so once.
fn shown_output(key: &str) -> export::Output {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(String, export::Output)>> =
            const { std::cell::RefCell::new(None) };
    }
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some((k, output)) = last.as_ref()
            && k == key
        {
            return output.clone();
        }
        let output = match export::Output::from_key(key) {
            Some(export::Output::Unusable { path, why }) => {
                tracing::warn!(
                    "the viewport shows sRGB: the export profile {} does not serve: {why}",
                    path.display()
                );
                export::Space::Srgb.into()
            }
            Some(output) => output,
            None => {
                tracing::warn!("the viewport shows sRGB: no color space is called {key:?}");
                export::Space::Srgb.into()
            }
        };
        *last = Some((key.to_string(), output.clone()));
        output
    })
}

/// Linear sRGB to the primaries the develop's scopes read in, the
/// export sheet's as the viewport shows them, rows; `None` for sRGB
/// itself, whose encoded values the camera's JPEG already holds.
pub(crate) fn srgb_to_output(app: &App) -> Option<[[f32; 3]; 3]> {
    use greycard_core::color::{invert3, mul3};
    let to = shown_output(app.get_export_space().as_str())
        .in_color()
        .matrix();
    let m = mul3(to, invert3(export::Space::Srgb.matrix())?);
    let identity = (0..3).all(|r| (0..3).all(|c| (m[r][c] - f32::from(r == c)).abs() < 1e-4));
    (!identity).then_some(m)
}

/// The monitor's table on the renderer, for the panel's output
/// space, its proof and its monitor, rebuilt when any of them moved.
pub(crate) fn sync_display(
    lut_for: &mut Option<(
        export::Output,
        Option<display::Proof>,
        display::MonitorProfile,
    )>,
    encoded_lut_for: &mut Option<display::MonitorProfile>,
    monitors: &[display::Monitor],
    app: &App,
    renderer: &mut Renderer,
) {
    // The output space is the export sheet's, and the table takes it
    // to the monitor, through the proof when one is on. The
    // monitor's profile is the panel's.
    // A grey space is shown in color, in the sRGB its picture is
    // finished in before it is taken to one channel.
    // A profile loaded from a file is shown as it exports: its matrix,
    // and its colorants under the finish's curve in the table.
    let space = shown_output(app.get_export_space().as_str()).in_color();
    renderer.set_output(space.matrix());
    let proof = app.get_proofing().then(|| proof_settings(app)).flatten();
    let (monitor, from) = monitor_settings(app, monitors);
    let key = (space.clone(), proof.clone(), monitor.clone());
    if lut_for.as_ref() != Some(&key) {
        if lut_for.as_ref().map(|k| &k.2) != Some(&monitor) {
            app.set_display_note(monitor_note(&monitor, &from).into());
        }
        let srgb = display::MonitorProfile::Srgb;
        let lut = display::Lut3d::build(space.clone(), &monitor, proof.as_ref())
            .or_else(|e| {
                tracing::warn!("proof: {e:#}");
                display::Lut3d::build(space.clone(), &monitor, None)
            })
            .or_else(|e| {
                tracing::warn!("monitor profile: {e:#}");
                display::Lut3d::build(space.clone(), &srgb, None)
            })
            .unwrap_or_else(|e| {
                tracing::warn!("display table: {e:#}");
                display::Lut3d::identity()
            });
        renderer.set_display_lut(&lut);
        *lut_for = Some(key);
    }
    // The encoded path's table: the camera's JPEG is sRGB whatever
    // the export sheet's space, and a proof is a look at one export,
    // so neither reaches it; the monitor's profile alone.
    if encoded_lut_for.as_ref() != Some(&monitor) {
        let lut = display::Lut3d::build(export::Space::Srgb, &monitor, None).unwrap_or_else(|e| {
            tracing::warn!("monitor profile for the camera's JPEG: {e:#}");
            display::Lut3d::identity()
        });
        renderer.set_encoded_lut(&lut);
        *encoded_lut_for = Some(monitor);
    }
}

/// An ICC profile from the desktop's chooser, opening beside the
/// current one or where profiles are kept; `apply` takes the choice
/// on the event loop.
pub(crate) fn choose_icc(
    app: &App,
    title: impl Into<String>,
    current: PathBuf,
    apply: impl Fn(&App, PathBuf) + Send + 'static,
) {
    let start = current
        .parent()
        .filter(|p| p.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| {
            // Where each platform keeps its profiles, the user's own
            // first.
            let home = dirs::home_dir()?;
            let folders: &[PathBuf] = if cfg!(target_os = "macos") {
                &[
                    home.join("Library/ColorSync/Profiles"),
                    PathBuf::from("/Library/ColorSync/Profiles"),
                ]
            } else if cfg!(windows) {
                &[PathBuf::from(r"C:\Windows\System32\spool\drivers\color")]
            } else {
                &[
                    home.join(".local/share/icc"),
                    PathBuf::from("/usr/share/color/icc"),
                ]
            };
            folders.iter().find(|p| p.is_dir()).cloned().or(Some(home))
        })
        .unwrap_or_else(|| PathBuf::from("/"));
    let app_weak = app.as_weak();
    chooser::choose_open(
        title,
        start,
        // The file chooser's filter name for profiles
        (tr!("ICC profiles"), vec!["*.icc".into(), "*.icm".into()]),
        move |chosen| {
            let _ = slint::invoke_from_event_loop(move || {
                let Some(app) = app_weak.upgrade() else {
                    return;
                };
                match chosen {
                    Ok(Some(path)) => {
                        apply(&app, path);
                        app.window().request_redraw();
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!("ICC profile chooser: {e:#}");
                        app.set_status(chooser::chooser_failed(&e).into());
                    }
                }
            });
        },
    );
}

/// The monitor's profile as the settings keep it: "System", a
/// standard's name, or the file's path; a file not yet chosen is
/// System again.
pub(crate) fn display_key(app: &App) -> String {
    let choice = app.get_display_profile();
    if choice.as_str() == FILE {
        let file = app.get_display_file();
        if file.is_empty() {
            SYSTEM.to_string()
        } else {
            file.to_string()
        }
    } else {
        choice.to_string()
    }
}

/// The proof's profile file, and with it the file's stem, which the
/// badge on the picture names it by.
pub(crate) fn set_proof_file(app: &App, file: &str) {
    app.set_proof_file(file.into());
    let stem = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    app.set_proof_file_stem(stem.into());
}

/// The soft proof as the panel has it, or none while its profile is
/// a file not yet chosen.
pub(crate) fn proof_settings(app: &App) -> Option<display::Proof> {
    let choice = app.get_proof_profile();
    let profile = if choice.as_str() == "File" {
        let file = app.get_proof_file();
        if file.is_empty() {
            return None;
        }
        display::ProofProfile::File(PathBuf::from(file.as_str()))
    } else {
        display::ProofProfile::Space(export::Space::from_name(choice.as_str())?)
    };
    Some(display::Proof {
        profile,
        intent: display::ProofIntent::from_name(app.get_proof_intent().as_str())
            .unwrap_or_default(),
        warn: app.get_gamut_warning(),
    })
}

/// The row of the frame whose tile is at `at` in Compare, in a view of
/// `size`, both in physical pixels: none between the tiles, or with one
/// picture up. As many tiles as were drawn: a set of four at the end of
/// a short folder is fewer.
fn compare_row_at(st: &State, size: (u32, u32), at: (f32, f32)) -> Option<usize> {
    let cull = st.culling.cull.as_ref().filter(|c| c.compare > 1)?;
    let rows = cull.rows(&st.views.shown);
    let tile = cull::tile_at(size.0, size.1, rows.len(), at.0, at.1)?;
    rows.get(tile).copied()
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    // A develop slider let go: the rest that records its drag starts
    // over from the release.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.global::<crate::SliderHold>().on_released(move || {
            if let Some(app) = app_weak.upgrade() {
                crate::panel::edit::slider_released(&mut state.borrow_mut(), &app, &worker);
            }
        });
    }
    // A change the shader handles: redraw, and remember it.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_view_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // A look control reached in culling: out of it, and the
            // frame develops so the control has a picture to act on.
            if st.culling.cull.is_some() {
                let with = control_over_frame(&mut st, &app);
                leave_cull(&mut st, &app, &worker, with);
                return;
            }
            // The Exposure where the develop reads it (the film spends
            // it on the negative, and the finish puts none on the
            // print; a Bloom's threshold): a develop control then, as
            // the film's own Exposure is, Light's switch with it. The
            // Exposure alone is asked about: a mask's Detail asks for
            // its planes below. Asked before the Original is put away,
            // which would develop the edit before the move. A mask's
            // Exposure and white balance under a film are asked of on
            // the frame drawn next (`edit::film_light_when_due`), as
            // its shape and the vignette are.
            let light = greycard_edit::Light {
                enabled: app.get_light_enabled(),
                exposure: app.get_exposure(),
                ..st.develop.edit.light
            };
            if st.develop.target.is_none()
                && light.effective().exposure != st.develop.edit.light.effective().exposure
            {
                let mut moved = st.develop.edit.clone();
                moved.light = light;
                if !crate::panel::history::same_develop(&moved, &st.develop.edit)
                    && !crate::panel::beside::develops_alike(&st, &app, &moved, &st.develop.edit)
                {
                    crate::panel::mask::look_edited(&mut st, &app);
                    crate::panel::look_preview::panel_moved(&st, &app);
                    drop(st);
                    app.invoke_develop_changed();
                    return;
                }
            }
            crate::panel::cull::leave_developed(&mut st, &app);
            crate::panel::original::off(&mut st, &app, false);
            // A look control drawn by the shader alone (Exposure, the
            // tone sliders, the output sharpen, a mask's look): the
            // preview is redrawn on the card at every move, and the
            // worker's background work stands aside for it.
            crate::panel::edit::moving(&worker, crate::panel::drag::Shown::Next);
            crate::panel::mask::look_edited(&mut st, &app);
            crate::panel::look_preview::panel_moved(&st, &app);
            // A mask's Detail that needs a plane the develop has not
            // made: the panel's edit is the develop's, once the
            // pointer has rested, as a develop slider's is.
            if crate::panel::mask::detail_asks(&mut st, &app) {
                st.develop.edit = read_edit(&app, &st.develop.edit, st.develop.target);
                crate::panel::edit::develop_soon(
                    &mut st,
                    state.clone(),
                    worker.clone(),
                    app.as_weak(),
                );
                return;
            }
            // A geometry change that shows a Fill otherwise, its crop
            // over the Fill's window moved: the develop's geometry is
            // the panel's and the Fill is made again, once the change
            // has rested; the picture on show stays until it lands.
            // Asked at a change's end (a release, a control), never
            // along a drag: a crop's handles call no `view_changed` until
            // let go, and a slider held or an aspect being typed waits
            // for `geometry-settled`.
            let geometry = read_geometry(&app);
            if !crate::panel::crop::geometry_held(&app)
                && (crate::panel::crop::fills_see_otherwise(&st, &geometry)
                    || crate::panel::crop::negative_auto_sees_otherwise(&st, &geometry))
            {
                st.develop.edit.geometry = geometry;
                crate::panel::edit::develop_soon(
                    &mut st,
                    state.clone(),
                    worker.clone(),
                    app.as_weak(),
                );
                return;
            }
            app.window().request_redraw();
            schedule_save(&mut st, app.as_weak());
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_compare_row_at(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return -1;
            };
            let scale = app.window().scale_factor();
            let size = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            compare_row_at(&state.borrow(), size, (x * scale, y * scale))
                .map_or(-1, |row| row as i32)
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_readout_can_add(move |x, y| {
            app_weak
                .upgrade()
                .is_some_and(|app| can_add_readout(&state.borrow(), &app, x, y))
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_readout_add(move |x, y| {
            if let Some(app) = app_weak.upgrade() {
                add_readout(&mut state.borrow_mut(), &app, x, y);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_readout_move(move |id, x, y| {
            if let Some(app) = app_weak.upgrade() {
                move_readout(&mut state.borrow_mut(), &app, id, x, y);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_readout_toggle_luma(move || {
            if let Some(app) = app_weak.upgrade() {
                let mut st = state.borrow_mut();
                st.develop.readouts_luma_only = !st.develop.readouts_luma_only;
                show_readouts(&mut st, &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_readout_remove(move |id| {
            if let Some(app) = app_weak.upgrade() {
                let mut st = state.borrow_mut();
                if let Ok(i) = usize::try_from(id)
                    && i < st.develop.readouts.len()
                {
                    st.develop.readouts.remove(i);
                    show_readouts(&mut st, &app);
                }
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_readout_remove_all(move || {
            if let Some(app) = app_weak.upgrade() {
                let mut st = state.borrow_mut();
                st.develop.readouts.clear();
                show_readouts(&mut st, &app);
            }
        });
    }
    // The scope the panel shows. The bins are taken again for it, so
    // the picture arrives with the next read back.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_scope_changed(move |name| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if let Some(chosen) = scope::Scope::from_name(name.as_str()) {
                let mut st = state.borrow_mut();
                st.develop.scope = chosen;
                show_hover(&mut st, &app);
                app.window().request_redraw();
            }
        });
    }
    // The head unfolded: the scopes it did not draw while folded, from
    // the bins last read.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_head_unfolded(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if let Some(renderer) = state.borrow_mut().develop.renderer.as_mut() {
                renderer.show_scopes_again();
            }
            app.window().request_redraw();
        });
    }
    // The pointer over the view: the color under it, on the scope.
    // Slint reports it as a change, after the event that made it; a
    // borrow held then (a test dispatching events with the state in
    // hand) skips one move rather than panicking. A leave is not
    // skipped, or the readout would stand with the pointer gone: it
    // is tried again from the event loop.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_view_hovered(move |on, x, y| {
            if !on {
                hover_left(state.clone(), app_weak.clone());
            } else if let Some(app) = app_weak.upgrade()
                && let Ok(mut st) = state.try_borrow_mut()
            {
                st.develop.hover = Some((x, y));
                show_hover(&mut st, &app);
            }
        });
    }
    // The clipping warnings, the proof and the scopes' selection
    // toggle are the panel's; a change is a frame.
    {
        let app_weak = app.as_weak();
        app.on_scope_selection_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                app.window().request_redraw();
            }
        });
        let (state_here, app_weak) = (state.clone(), app.as_weak());
        app.on_vector_zoom_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                let mut st = state_here.borrow_mut();
                show_hover(&mut st, &app);
                app.window().request_redraw();
            }
        });
        let app_weak = app.as_weak();
        app.on_warn_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                app.window().request_redraw();
            }
        });
        let app_weak = app.as_weak();
        app.on_alt_view_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                app.window().request_redraw();
            }
        });
        let app_weak = app.as_weak();
        app.on_proof_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                app.window().request_redraw();
            }
        });
        // A profile file for the proof, from the desktop's chooser.
        let app_weak = app.as_weak();
        app.on_choose_proof_file(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let current = PathBuf::from(app.get_proof_file().as_str());
            choose_icc(&app, tr!("Proof profile"), current, |app, path| {
                set_proof_file(app, &path.to_string_lossy());
                app.set_proof_profile(FILE.into());
                app.set_proofing(true);
            });
        });
        // The monitor's profile, chosen here or by the window moving to
        // another monitor: a change is a table and a frame, and on a
        // Mac the interface's re-encoding before that frame's clear.
        let app_weak = app.as_weak();
        let state_here = state.clone();
        app.on_display_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                // Borrowed already only inside a frame or another
                // callback, which reads the choice for itself.
                if let Ok(mut st) = state_here.try_borrow_mut() {
                    crate::panel::startup::follow_monitor(&app, &mut st.develop.monitors);
                }
                #[cfg(target_os = "macos")]
                crate::layer_space::prepare(&app, &state_here.borrow().develop.monitors);
                app.window().request_redraw();
            }
        });
        let app_weak = app.as_weak();
        app.on_choose_display_file(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let current = PathBuf::from(app.get_display_file().as_str());
            choose_icc(&app, tr!("Monitor profile"), current, |app, path| {
                app.set_display_file(path.to_string_lossy().as_ref().into());
                app.set_display_profile(FILE.into());
                #[cfg(target_os = "macos")]
                app.invoke_display_changed();
            });
        });
        // The canvas's color: a frame, the Rectangle behind the
        // viewport following it at once through `canvas-colors`.
        // A shade chosen by hand lets go of the one a key would go
        // back to.
        let app_weak = app.as_weak();
        app.on_canvas_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                app.set_canvas_back(-1);
                app.window().request_redraw();
            }
        });
        // The canvas's keys (`canvas_keyed`).
        let app_weak = app.as_weak();
        app.on_canvas_key(move |key| {
            if let Some(app) = app_weak.upgrade() {
                let back = Some(app.get_canvas_back()).filter(|b| *b >= 0);
                let (choice, back) = canvas_keyed(app.get_canvas_choice(), back, key);
                app.set_canvas_choice(choice);
                app.set_canvas_back(back.unwrap_or(-1));
                app.window().request_redraw();
            }
        });
    }
    // The Light section's Auto: the light sliders from the picture.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_light_auto(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            auto_light(&mut state.borrow_mut(), &app, &worker);
        });
    }
    // The Auto white balance: the white read off the whole picture.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_wb_auto(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            // No white tints a monochrome frame: nothing to read.
            if crate::panel::color::white_refused(&state.borrow(), &app) {
                return;
            }
            auto_white(state.borrow_mut(), &app);
        });
    }
    // The droppers: a button puts one in hand, or takes it back; a
    // press on the view reads the developed picture there, a drag
    // moves what the press chose, a release records it.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_pick_started(move |kind| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            // The white's dropper does not apply to a monochrome
            // frame: nothing is put down or taken up.
            if kind == "White" && crate::panel::color::white_refused(&state.borrow(), &app) {
                return;
            }
            let same = app.get_picking() == kind;
            app.invoke_stop_placing();
            if !same {
                app.set_picking(kind.clone());
                {
                    let st = state.borrow();
                    let d = &st.develop;
                    crate::panel::curve::dropper_over(&st, &app, &d.edit, d.target);
                }
                let hint = picking_hint(&state.borrow(), kind.as_str());
                crate::panel::deliver::show_hint(&app, &mut state.borrow_mut(), &hint);
                // The defringe's dropper wants the pass's input on
                // screen, not its output, and the negative's wants
                // the scan with the conversion off; with Film on,
                // Neutral and a Color mask's want the scene: see
                // `edit_to_develop`.
                let develops = dropper_develops(&state.borrow(), kind.as_str());
                if develops {
                    // That develop goes at once, not after the
                    // sliders' rest: the pick a moment later must
                    // read it, not the picture on screen.
                    state.borrow_mut().develop.send_now = true;
                    app.invoke_develop_changed();
                }
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_pick_pressed(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let picking = app.get_picking();
            // The white's dropper reads nothing on a monochrome frame.
            if picking == "White" && crate::panel::color::white_refused(&st, &app) {
                return;
            }
            if !dropper_reads_develop(&st)
                || !dropper_develop_current(&st, picking.as_str())
                || !crate::panel::color::profile_in_hand(&mut st)
            {
                crate::panel::deliver::show_hint(&app, &mut st, &waiting_said(picking.as_str()));
                return;
            }
            // Pick focus reads the lens blur's map, not the picture: the
            // Focus set, the tool put down.
            if picking == "Focus" {
                if !crate::panel::lens_blur::pick_focus(&st, &app, x, y) {
                    if let Some(words) = crate::panel::lens_blur::pick_missed(&st) {
                        crate::panel::deliver::show_hint(&app, &mut st, &words);
                    }
                    return;
                }
                drop(st);
                app.invoke_stop_placing();
                app.invoke_develop_changed();
                return;
            }
            // Pick center takes the place, not the picture there: the
            // vignette centered on it, the tool put down. A press off
            // the picture leaves it in hand.
            if picking == "Vignette" {
                let Some(((u, v), _)) = view_to_frame(&st, &app, x, y) else {
                    return;
                };
                tracing::info!("vignette center at ({u:.3}, {v:.3}) of the frame");
                app.set_vignette_center_x(u);
                app.set_vignette_center_y(v);
                drop(st);
                app.invoke_stop_placing();
                app.invoke_view_changed();
                return;
            }
            // The color pick's square is the size chosen beside it;
            // every other dropper's the usual 5x5.
            let reach = if picking == "Range" {
                sample_reach(app.get_range_sample())
            } else {
                2
            };
            let Some(px) = sample_view_at(&st, &app, x, y, reach) else {
                return;
            };
            match picking.as_str() {
                "White" => {
                    if let Err(miss) = white_from_neutral(st, &app, px) {
                        app.set_status(miss.said(false).into());
                    }
                }
                "Curve" => {
                    // A point-curve tool: not while the parametric
                    // curve is showing, where there is no point to see.
                    if parametric_mode(&app) {
                        return;
                    }
                    // The pixel at the panel's white, through the
                    // panel's look to where the curve reads it: past
                    // the curves ahead of it, where its tone stands in
                    // the editor's histogram.
                    let picked = pick_stages(&mut st, &app, px);
                    let channel = current_channel(&app);
                    let value = crate::panel::curve::picked_tone(
                        &crate::panel::curve::panel_curves(&app),
                        channel,
                        &picked,
                    );
                    let mut points = curve_points(&app, channel);
                    let index = picked_point(&mut points, value);
                    st.develop.picking = Some(Picking::Curve {
                        channel,
                        index,
                        y0: points[index][1],
                        at: y,
                    });
                    st.develop.curve_drag = Some(index);
                    set_curve_points(&app, channel, &points);
                    select_point(&app, Some(index));
                    app.set_curve_image(draw_curve(&app, crate::panel::curve::backdrop(&app, &st.develop)));
                    app.window().request_redraw();
                }
                "Defringe" => {
                    // The pass gates on the direction a pixel's chroma
                    // departs from its neighborhood's; the dropper
                    // reads that same quantity here, the point against
                    // a wider box around it, and hands the hue to
                    // whichever window is nearer. The two boxes are
                    // flat where the pass takes a Gaussian, and the
                    // outer one is a couple of pixels wider than the
                    // pass's averaging window; neither changes which
                    // way the deviation points, which is all that is
                    // read off it. No white or look between: the
                    // defringe runs on the base, and the base is what
                    // the sample is. The base is developed with the
                    // pass off while this dropper is out, so what is
                    // sampled is the pass's input; see
                    // `edit_to_develop`.
                    let radius = app
                        .get_lens_defringe_radius()
                        .clamp(defringe::MIN_RADIUS, defringe::MAX_RADIUS);
                    let reach = (2.0 * radius).ceil() as u32 + 1;
                    let Some(mean) = sample_view_at(&st, &app, x, y, reach) else {
                        return;
                    };
                    let Some(hue) = defringe::deviation_hue(px, mean, DEFRINGE_PICK_FLOOR) else {
                        app.set_status(
                            tr!("no fringe there: that color does not depart from its neighbors'")
                                .into(),
                        );
                        return;
                    };
                    if defringe::nearer_window(
                        hue,
                        app.get_lens_defringe_purple_center(),
                        app.get_lens_defringe_green_center(),
                    ) {
                        app.set_lens_defringe_purple_center(hue);
                    } else {
                        app.set_lens_defringe_green_center(hue);
                    }
                    // No word about it: the Center slider has moved,
                    // and it carries the number. The move changes no
                    // pixel — the pass is off while this dropper is
                    // out — so it asks for no develop: a pick after
                    // this one reads the same picture, and a develop
                    // in between would only make it wait for the
                    // same pixels. The move is still recorded, so
                    // the sidecar keeps it.
                    crate::panel::edit::schedule_save(&mut st, app.as_weak());
                }
                "Negative" => {
                    // The base is the clear film's, read off the scan
                    // with the conversion off: see `edit_to_develop`.
                    // The sample is the 41x41 mean `sample_view_at`
                    // reads at reach 20, not the median the conversion
                    // would want: the viewport sampler reads a mean,
                    // and a median needs an engine measurement that
                    // does not exist yet.
                    let Some(base) = sample_view_at(&st, &app, x, y, 20) else {
                        return;
                    };
                    // A move on the panel the save has yet to record
                    // is a step first, as a preset over it records
                    // it; the sample itself is a step of its own,
                    // under its name.
                    crate::panel::edit::record_panel(&mut st, &app);
                    app.set_negative_base_r(base[0]);
                    app.set_negative_base_g(base[1]);
                    app.set_negative_base_b(base[2]);
                    app.set_negative_base_source("sampled".into());
                    app.set_negative_base_color(
                        crate::panel::edit::negative_base_swatch(base),
                    );
                    let edit = read_edit(&app, &st.develop.edit, st.develop.target);
                    if let Some(c) = st.current
                        && let Some(edit) = crate::panel::edit::panel_state(&mut st, edit)
                        && let Some(mut line) = st.line_mut(c)
                    {
                        line.record_as(edit, Some(SAMPLE_BASE_LABEL.to_string()));
                    }
                    drop(st);
                    app.invoke_stop_placing();
                    app.invoke_develop_changed();
                }
                "Range" => {
                    // The color range's hue from the picture before any
                    // look, as the mask reads it (`finish::sample`), at
                    // the panel's white; the dropper's square, 5x5 or
                    // wider as chosen, is the mean the mask reads a hue
                    // from, near enough.
                    let key = (app.get_as_shot(), app.get_temperature(), app.get_tint());
                    let m = preview_white(&mut st, key);
                    let px: [f32; 3] =
                        std::array::from_fn(|r| m[r][0] * px[0] + m[r][1] * px[1] + m[r][2] * px[2]);
                    let edit = read_edit(&app, &st.develop.edit, st.develop.target);
                    let s = finish::sample(px, None, edit.light.effective().exposure);
                    app.set_range_hue(s.hue());
                    // Under the floor the hue is the pixel's noise, and
                    // the window would not take it in anyway: say so.
                    let floor = app.get_range_chroma();
                    let said = if s.chroma() < floor {
                        tr!(
                            "that color is nearly grey (chroma {chroma}, under the floor's {floor}): lower Chroma to take it in",
                            chroma = format!("{:.1}", s.chroma() * 100.0),
                            floor = format!("{:.1}", floor * 100.0)
                        )
                    } else {
                        String::new()
                    };
                    // With Film on its develop follows, sent at once so
                    // that it carries the word: its landing would take
                    // it off the line.
                    let develops = dropper_develops(&st, "Range");
                    st.develop.send_now = develops;
                    drop(st);
                    app.invoke_view_changed();
                    app.invoke_stop_placing();
                    app.set_status(said.as_str().into());
                    if develops && !said.is_empty() {
                        crate::panel::plate::stash(
                            &mut state.borrow_mut(),
                            crate::panel::plate::Said::Stays(said),
                        );
                    }
                }
                "Mixer" => {
                    let picked = pick_stages(&mut st, &app, px);
                    let (band, _) = finish::nearest_band(picked.hue);
                    app.set_mixer_band(band as i32);
                    show_mixer_band(&app);
                    st.develop.picking = Some(Picking::Mixer {
                        band,
                        hue0: app.get_mixer_hue(),
                        sat0: app.get_mixer_saturation(),
                        at: (x, y),
                    });
                    app.window().request_redraw();
                }
                _ => {}
            }
        });
    }
    // A Ctrl-click on the picture with a wheel in hand: the wheel's
    // hue from the color there, as the picture shows it, sampled as
    // the color pick samples; with Shift, the complement.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_wheel_pick(move |x, y, complement| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let hand = app.get_wheel_hand();
            let mut st = state.borrow_mut();
            if hand < 0
                || !dropper_reads_develop(&st)
                || !crate::panel::color::profile_in_hand(&mut st)
            {
                return;
            }
            let reach = sample_reach(app.get_range_sample());
            let Some(px) = sample_view_at(&st, &app, x, y, reach) else {
                return;
            };
            let (hue, chroma) = wheel_pick(&mut st, &app, px);
            drop(st);
            let hue = if complement { hue + 180.0 } else { hue };
            crate::panel::color::set_hand_hue(&app, hand, hue, chroma);
        });
    }
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_pick_dragged(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let st = state.borrow();
            match st.develop.picking {
                Some(Picking::Curve {
                    channel,
                    index,
                    y0,
                    at,
                }) => {
                    let mut points = curve_points(&app, channel);
                    if index >= points.len() {
                        return;
                    }
                    points[index][1] = (y0 + (at - y) / PICK_DRAG).clamp(0.0, 1.0);
                    set_curve_points(&app, channel, &points);
                    show_selected(&app);
                    app.set_curve_image(draw_curve(
                        &app,
                        crate::panel::curve::backdrop(&app, &st.develop),
                    ));
                }
                Some(Picking::Mixer {
                    band,
                    hue0,
                    sat0,
                    at,
                }) => {
                    app.set_mixer_band(band as i32);
                    app.set_mixer_hue((hue0 + (x - at.0) / PICK_DRAG * 60.0).clamp(-30.0, 30.0));
                    app.set_mixer_saturation(
                        (sat0 + (at.1 - y) / PICK_DRAG * 2.0).clamp(-1.0, 1.0),
                    );
                    store_mixer_band(&app);
                }
                None => return,
            }
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_pick_released(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let Some(picked) = st.develop.picking.take() else {
                return;
            };
            st.develop.curve_drag = None;
            drop(st);
            app.invoke_view_changed();
            // The mixer's dropper is one pick, as the white's is: the
            // press chose the band, the drag moved it, and the release
            // puts the dropper down. The curve's stays in hand, a
            // point a click, until Esc or its button.
            if matches!(picked, Picking::Mixer { .. }) {
                app.invoke_stop_placing();
            }
        });
    }
    // Zoom about the cursor.
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_zoom(move |factor, x, y| {
            // No change at all (Ctrl and a sideways scroll, a gesture
            // that only rotates) keeps a fit a fit rather than pinning
            // it to the zoom the fit happens to be.
            if factor == 1.0 {
                return;
            }
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let mut st = state.borrow_mut();
            let scale = app.window().scale_factor();
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            // A camera picture standing in may be drawn under the level
            // chosen (`drawn_zoom`). In, the step and the anchor are the
            // level chosen's, the develop's, so the place converges and
            // the point first aimed at lands under the cursor; out, they
            // are what is drawn, so the first click out shows. Either
            // way the anchor is the zoom stepped from, as for a picture
            // drawn at the level chosen.
            let chosen = chosen_zoom(&st, vw, vh);
            let level = if factor < 1.0 {
                chosen.min(effective_zoom(&st, vw, vh))
            } else {
                chosen
            };
            let old = level;
            let new = if a_step(factor) && app.get_actual_pixels() {
                whole_step(level, factor)
            } else {
                level * factor
            }
            .clamp(0.02, 16.0);
            // A step to a whole zoom is that level, on every tile of
            // Compare, as if it were picked: its pixels are shown.
            let whole = a_step(factor)
                && app.get_actual_pixels()
                && new > 0.999
                && (new - new.round()).abs() < 1e-3;
            let new = if whole { new.round() } else { new };
            // The image pixel under the cursor stays under the cursor,
            // in the compare view the one in the tile it is over: as
            // many tiles as the frame drew.
            let tiles = st
                .culling
                .cull
                .as_ref()
                .filter(|c| c.compare > 1)
                .map_or(1, |c| c.rows(&st.views.shown).len());
            let (px, py) = zoom::offset_in_tile(vw, vh, tiles, (x * scale, y * scale));
            let from = st.develop.center;
            st.develop.center = zoomed_center(&st, (vw, vh), old, new, (px, py));
            st.develop.zoom = new;
            st.develop.zoom_free = !whole;
            st.develop.zoom_back = None;
            view_taken(&mut st, &app, Moved::From(from));
            crop_follows_view(&st, &app);
            app.window().request_redraw();
        });
    }
    // Zoom to a level with the image pixel at a point held; a click
    // goes to 1:1 there or back to fit; space and z do the same about
    // the view's center, at 1:1 and 3:1.
    {
        let outer = state.clone();
        let (state, app_weak) = (outer.clone(), app.as_weak());
        let zoom_to = move |level: f32, x: f32, y: f32| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let from = view_now(&st, &app);
            st.develop.zoom_back = None;
            let mut moved = Moved::From(st.develop.center);
            if level <= 0.0 {
                moved = Moved::Fit;
                st.develop.zoom = 0.0;
                let (iw, ih) = st.develop.image_size;
                st.develop.center = (iw as f32 / 2.0, ih as f32 / 2.0);
            } else {
                let scale = app.window().scale_factor();
                let (vw, vh) = (
                    app.get_view_width().max(1) as u32,
                    app.get_view_height().max(1) as u32,
                );
                // The point under the cursor on screen goes under it at
                // the level chosen, which a stand-in is drawn under.
                let old = effective_zoom(&st, vw, vh);
                let (px, py) = (x * scale - vw as f32 / 2.0, y * scale - vh as f32 / 2.0);
                st.develop.center = zoomed_center(&st, (vw, vh), old, level, (px, py));
                st.develop.zoom = level;
                st.develop.zoom_free = false;
            }
            view_taken(&mut st, &app, moved);
            glide_from(&mut st, &app, from);
            crop_follows_view(&st, &app);
            app.window().request_redraw();
        };
        app.on_zoom_to(zoom_to.clone());
        let state = outer.clone();
        let zoom_to2 = zoom_to.clone();
        let app_weak = app.as_weak();
        app.on_toggle_zoom(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            // The touch area covers the letterbox too: a click beside
            // the picture is nobody's.
            let st = state.borrow();
            let scale = app.window().scale_factor();
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            // In Compare, clicking an unselected tile selects it. Clicking
            // the active tile's picture toggles zoom at that point (other
            // tiles follow unless Shift is held), reusing the single-frame
            // path below.
            let in_compare = st.culling.cull.as_ref().is_some_and(|c| c.compare > 1);
            let (point, cell, center, zoom_x, zoom_y) = if in_compare {
                let at = (x * scale, y * scale);
                let Some(row) = compare_row_at(&st, (vw, vh), at) else {
                    return;
                };
                if row as i32 != app.get_selected() {
                    drop(st);
                    app.invoke_select(row as i32);
                    return;
                }
                let (px, py) = zoom::offset_in_tile(vw, vh, tiles_up(&st), at);
                let (cw, ch) = view_cell(&st, vw, vh);
                // `zoom_to` takes logical coordinates relative to the full viewport.
                let at = |p: f32, v: u32| (v as f32 / 2.0 + p) / scale;
                (
                    (cw as f32 / 2.0 + px, ch as f32 / 2.0 + py),
                    (cw, ch),
                    st.develop.center,
                    at(px, vw),
                    at(py, vh),
                )
            } else {
                (
                    (x * scale, y * scale),
                    (vw, vh),
                    drawn_center(&st, vw, vh),
                    x,
                    y,
                )
            };
            let (iw, ih) = st.develop.image_size;
            if iw == 0 || ih == 0 {
                return;
            }
            if !zoom::on_picture(point, cell, effective_zoom(&st, vw, vh), center, (iw, ih)) {
                return;
            }
            let fitted = st.develop.zoom == 0.0;
            let target = app.get_click_zoom().clamp(0.02, 16.0);
            drop(st);
            zoom_to2(if fitted { target } else { 0.0 }, zoom_x, zoom_y);
        });
        // A middle click: 200% at the point, and at 200% back to the
        // zoom and the place it came from, or to fit when that was
        // another picture's. Disabled over the canvas and in Compare,
        // where only left-click zooms.
        let (state, app_weak) = (outer.clone(), app.as_weak());
        let zoom_to3 = zoom_to.clone();
        app.on_toggle_zoom_200(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let scale = app.window().scale_factor();
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            if compared(&st) > 1 {
                return;
            }
            let (iw, ih) = st.develop.image_size;
            if iw == 0 || ih == 0 {
                return;
            }
            // Through the center the picture is drawn about, as
            // `picture_at` tests a press.
            let zoom = effective_zoom(&st, vw, vh);
            if !zoom::on_picture(
                (x * scale, y * scale),
                (vw, vh),
                zoom,
                drawn_center(&st, vw, vh),
                (iw, ih),
            ) {
                return;
            }
            let frame = st.current.and_then(|c| st.key_of(c)).map(|k| (k, (iw, ih)));
            if (st.develop.zoom - 2.0).abs() < 1e-3 {
                // Kept only while nothing else has moved the zoom; a
                // pan at 200% keeps it, as the look round is the point.
                match st.develop.zoom_back.take() {
                    Some(back) if back.frame == frame => {
                        tracing::info!("middle click: back from 200% to {}", back.zoom);
                        st.develop.zoom = back.zoom;
                        st.develop.zoom_free = back.free;
                        // By as much as the way there moved it, where
                        // the frame's own picture is still to come.
                        let from = std::mem::replace(&mut st.develop.center, back.center);
                        view_taken(&mut st, &app, Moved::From(from));
                        crop_follows_view(&st, &app);
                        app.window().request_redraw();
                    }
                    _ => {
                        tracing::info!("middle click: back from 200% to fit");
                        drop(st);
                        zoom_to3(0.0, x, y);
                    }
                }
            } else {
                let back = crate::owners::ZoomBack {
                    frame,
                    zoom: st.develop.zoom,
                    free: st.develop.zoom_free,
                    center: st.develop.center,
                };
                tracing::info!("middle click: 200% from {}", st.develop.zoom);
                drop(st);
                zoom_to3(2.0, x, y);
                state.borrow_mut().develop.zoom_back = Some(back);
            }
        });
        let (state, app_weak) = (outer.clone(), app.as_weak());
        app.on_mat_key(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            st.develop.mat = !st.develop.mat;
            crop_follows_view(&st, &app);
            app.window().request_redraw();
        });
        // A focus point read off the window's thread redraws it, so a
        // key's zoom waiting on it goes there (`focus_arrived`).
        let app_weak = app.as_weak();
        crate::focus_points::set_wake(move || {
            let _ = app_weak.upgrade_in_event_loop(|app| app.window().request_redraw());
        });
        let (state, app_weak) = (outer.clone(), app.as_weak());
        app.on_zoom_key(move |level| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let at_level = (state.borrow().develop.zoom - level).abs() < 1e-3;
            // From fit, the key's zoom goes to where the camera focused,
            // when it says; from any other zoom it is about the middle,
            // keeping the place. A point not known yet is waited for.
            {
                let mut st = state.borrow_mut();
                st.develop.focus_pending = None;
                if st.develop.zoom <= 0.0 {
                    // With the zoom kept between frames, only from the
                    // open frame's own picture as drawn: the point is in
                    // its pixels, and the one of a frame still standing
                    // in is not this one's.
                    let own = !app.get_keep_zoom()
                        || compared(&st) > 1
                        || st
                            .current
                            .and_then(|c| st.key_of(c))
                            .is_some_and(|key| own_picture_laid(&st, &key));
                    if own && let Some(center) = focus_target(&st, &app) {
                        tracing::info!("zoom key: {level}:1 on the camera's focus point");
                        st.develop.zoom_back = None;
                        st.develop.zoom = level;
                        st.develop.zoom_free = false;
                        st.develop.center = center;
                        view_taken(&mut st, &app, Moved::To);
                        crop_follows_view(&st, &app);
                        app.window().request_redraw();
                        return;
                    }
                    // Wait only while the picture has not answered, not
                    // after it returned none.
                    if !own || !focus_answered(&st) {
                        let culling = st.culling.cull.is_some();
                        st.develop.focus_pending =
                            st.current.and_then(|c| st.key_of(c)).map(|frame| {
                                crate::owners::FocusPending {
                                    frame,
                                    level,
                                    culling,
                                }
                            });
                    }
                    // A loupe picture from the local previews read
                    // nothing of the file: its head is read now, one
                    // read a path; with none to be had, no wait.
                    if !another_stands_in(&st, &app)
                        && st.develop.focus_pending.is_some()
                        && crate::panel::cull::loupe_draws(&st)
                        && let Some(path) = crate::panel::cull::loupe_focus_owed(&st)
                        && !crate::focus_points::read_then(path)
                    {
                        st.develop.focus_pending = None;
                    }
                }
            }
            let scale = app.window().scale_factor();
            let (cx, cy) = (
                app.get_view_width().max(1) as f32 / 2.0 / scale,
                app.get_view_height().max(1) as f32 / 2.0 / scale,
            );
            zoom_to(if at_level { 0.0 } else { level }, cx, cy);
        });
    }
    // The navigator: a press or drag puts that point of the frame at
    // the view's center, kept within the frame while it is larger
    // than the view. Retarget an active glide rather than interrupting it
    // on a quick second click.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_navigate(move |fx, fy| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            let glide = st.develop.zoom_glide;
            let zoom = glide.map_or_else(|| effective_zoom(&st, vw, vh), |g| g.to.0);
            let (cw, ch) = view_cell(&st, vw, vh);
            let Some((fw, fh)) = view_size(&st) else {
                return;
            };
            let (shown_w, shown_h) = (cw as f32 / zoom, ch as f32 / zoom);
            let place = |f: f32, frame: f32, shown: f32| {
                if shown >= frame {
                    frame / 2.0
                } else {
                    (f * frame).clamp(shown / 2.0, frame - shown / 2.0)
                }
            };
            let center = (place(fx, fw, shown_w), place(fy, fh, shown_h));
            match glide {
                Some(g) => {
                    st.develop.zoom_glide = Some(crate::owners::ZoomGlide {
                        from: g.last,
                        to: (g.to.0, center),
                        started: std::time::Instant::now(),
                        ..g
                    });
                }
                None => {
                    st.develop.center = center;
                    view_taken(&mut st, &app, Moved::To);
                }
            }
            crop_follows_view(&st, &app);
            app.window().request_redraw();
        });
    }
    // Only a drag that starts on the picture pans it; one that starts
    // on the canvas round it does nothing. Asked while a callback
    // holds the state, it says yes, as every point did before.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_picture_at(move |x, y| {
            let Some(app) = app_weak.upgrade() else {
                return true;
            };
            state
                .try_borrow()
                .map_or(true, |st| picture_at(&st, &app, x, y))
        });
    }
    // Drag to pan.
    {
        let (state, app_weak, worker) = (state.clone(), app.as_weak(), worker.clone());
        app.on_pan(move |dx, dy| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            crate::panel::edit::drawing(&worker);
            let mut st = state.borrow_mut();
            let scale = app.window().scale_factor();
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            let zoom = effective_zoom(&st, vw, vh);
            let from = st.develop.center;
            st.develop.center.0 -= dx * scale / zoom;
            st.develop.center.1 -= dy * scale / zoom;
            view_taken(&mut st, &app, Moved::From(from));
            crop_follows_view(&st, &app);
            app.window().request_redraw();
        });
    }
    // A touchpad's scroll pans as a drag does, but held to the frame:
    // a stream of small deltas would otherwise carry the picture off
    // the view, and where it fits there is nothing to move.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_wheel_pan(move |dx, dy| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let glides = scroll_glides(&mut st, std::time::Instant::now());
            let scale = app.window().scale_factor();
            let (vw, vh) = (
                app.get_view_width().max(1) as u32,
                app.get_view_height().max(1) as u32,
            );
            let at = effective_zoom(&st, vw, vh);
            let (cw, ch) = view_cell(&st, vw, vh);
            let Some((fw, fh)) = view_size(&st) else {
                return;
            };
            // Following Compare tiles pan by the same fraction of their
            // own size, so allow panning to the edges of the largest
            // following tile.
            let (mw, mh) = crate::panel::cull::largest_following(&st, &app).unwrap_or((fw, fh));
            let shown = (
                zoom::shown_among(cw as f32 / at, fw, mw),
                zoom::shown_among(ch as f32 / at, fh, mh),
            );
            let center = (
                zoom::wheel_pan(st.develop.center.0, dx * scale / at, shown.0, fw),
                zoom::wheel_pan(st.develop.center.1, dy * scale / at, shown.1, fh),
            );
            if center != st.develop.center {
                let from = std::mem::replace(&mut st.develop.center, center);
                let moved = if glides {
                    Moved::Glide(from)
                } else {
                    Moved::From(from)
                };
                view_taken(&mut st, &app, moved);
                crop_follows_view(&st, &app);
                app.window().request_redraw();
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_reset_view(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let from = view_now(&st, &app);
            if st.develop.fill {
                st.develop.fill = false;
                crate::panel::prefs::keep(&st, |s| s.zoom_fill = false);
            }
            if app.get_fit_pref() != "fit" {
                app.set_fit_pref("fit".into());
            }
            st.develop.zoom = 0.0;
            st.develop.zoom_back = None;
            let (iw, ih) = st.develop.image_size;
            st.develop.center = (iw as f32 / 2.0, ih as f32 / 2.0);
            view_taken(&mut st, &app, Moved::Fit);
            glide_from(&mut st, &app, from);
            crop_follows_view(&st, &app);
            app.window().request_redraw();
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_zoom_at(move |fx, fy, level| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let from = {
                let mut st = state.borrow_mut();
                let from = view_now(&st, &app);
                st.develop.zoom_glide = None;
                st.develop.zoom = level.clamp(0.02, 16.0);
                st.develop.zoom_free = false;
                st.develop.zoom_back = None;
                from
            };
            app.invoke_navigate(fx, fy);
            let mut st = state.borrow_mut();
            glide_from(&mut st, &app, from);
            crop_follows_view(&st, &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_zoom_fill(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let from = view_now(&st, &app);
            if !st.develop.fill {
                st.develop.fill = true;
                crate::panel::prefs::keep(&st, |s| s.zoom_fill = true);
            }
            if app.get_fit_pref() != "fill" {
                app.set_fit_pref("fill".into());
            }
            st.develop.zoom = 0.0;
            st.develop.zoom_back = None;
            let (iw, ih) = st.develop.image_size;
            st.develop.center = (iw as f32 / 2.0, ih as f32 / 2.0);
            view_taken(&mut st, &app, Moved::Fit);
            glide_from(&mut st, &app, from);
            crop_follows_view(&st, &app);
            app.window().request_redraw();
        });
    }
}

#[cfg(test)]
pub(crate) mod tests;
