use std::rc::Rc;

use crate::tr;
use greycard_edit::curve::Channel;
use greycard_edit::mask::Shape;
use greycard_edit::{
    BaseSource, Color, Curves, Demosaic, Edit, Grain, Learned, Light, LocalWhite, Look, Mixer,
    Negative, NegativeKind, Vignette, WhiteBalance,
};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::panel::assets::{show_looks, show_profiles};
use crate::panel::color::{
    band_model, band_values, panel_tint, panel_white, read_grading, show_bw_band, show_grading,
    show_mixer_band, show_tint,
};
use crate::panel::crop::{read_geometry, show_geometry};
use crate::panel::cull::{control_over_frame, leave_cull};
use crate::panel::curve::{
    current_channel, curve_points, draw_curve, panel_parametric, select_point, set_curve_points,
    set_panel_parametric, unless_unmoved,
};
use crate::panel::drag::Shown;
use crate::panel::history::show_history;
use crate::panel::mask::{
    component_invert, component_names, component_on, heading_name, show_component,
};
use crate::panel::retouch::show_patches;
use crate::worker::{Job, Worker};
use crate::{App, STATE, Shared, State, WORKER};

/// The edit the worker should develop right now. Normally the edit
/// itself; but a tool in hand may need the picture to show something
/// else while it is out, and the defringe's dropper does. It reads
/// the very fringes the pass takes out, so with the pass on there is
/// nothing left at the click to read a hue off — the residual is
/// usually under [`DEFRINGE_PICK_FLOOR`] — and the button is dead
/// with the defringe off, so there would be no state in which a hue
/// could be picked at all. While the dropper is out the picture is
/// developed with the defringe off, which is both what the user needs
/// to see to aim and what the pass itself takes as its input. The
/// edit is not touched: only what is sent to the worker.
pub(crate) fn edit_to_develop(app: &App, edit: &Edit) -> Edit {
    let mut shown = edit.clone();
    if app.get_picking() == "Defringe" {
        shown.lens.defringe = false;
    }
    // The white, the picture's and a mask's, a Color mask's hue, and
    // the defringe are of the scene, and a film prints it: their
    // droppers read it from before the film.
    if crate::panel::viewport::dropper_before_film(&app.get_picking()) {
        shown.film.enabled = false;
    }
    // The negative's dropper reads the clear film off the scan, so
    // with the conversion on there is no clear film left to read:
    // while it is out the picture is developed with the conversion
    // off, which is both what the user needs to see to aim and what
    // the conversion itself takes as its input. At As shot white,
    // as the conversion develops the scan: the panel's white
    // balance acts on the positive, so a base sampled at it would
    // be stale the moment the slider moved.
    if app.get_picking() == "Negative" {
        shown.negative.enabled = false;
        shown.white_balance = WhiteBalance::AsShot;
        // And without what acts on the positive after the stage:
        // the defringe, the retouch, the Detail section, the lens
        // blur, the effects, the sharpen, and the Film simulation
        // would move the sampled base off the transmittance the
        // stage receives.
        shown.lens.defringe = false;
        shown.retouch.enabled = false;
        shown.detail.enabled = false;
        shown.lens_blur.enabled = false;
        shown.effects.bloom.enabled = false;
        shown.effects.halation.enabled = false;
        shown.effects.diffusion.enabled = false;
        shown.sharpen.enabled = false;
        shown.film.enabled = false;
    }
    shown
}

/// The frame a develop sent now is for, the one current: what lets the
/// worker fold it into an open of that frame still waiting
/// (`worker::Job::Develop::of`).
pub(crate) fn develop_of(st: &State) -> Option<crate::worker::DevelopOf> {
    let c = st.current?;
    Some((st.path_at(c)?.clone(), st.cells.get(c)?.version.clone()))
}

/// Whether a develop may be asked for the frame chosen: the frame of the
/// last open sent to the worker in this visit, under the path it was
/// sent by (`open_sent`), which the worker holds, is opening, or failed
/// to open and answers so (`worker::handle::holds`). So the worker is
/// never asked a develop it declines, which nothing would answer. Not a
/// frame whose panel stands in from its row (a pick still reading its
/// sidecar, a frame under an offline root, one whose read was given up
/// on), whose file the worker was never sent: its develop would be made
/// from the file in hand, another frame's. Nor a frame whose file moved
/// since its open, until it is opened again under its new path
/// (`browser::reopen_moved`). Nor with no frame chosen.
pub(crate) fn develops_here(st: &State) -> bool {
    st.current.is_some_and(|c| {
        let path = st.path_at(c);
        crate::rows::is_loaded(st, c)
            && st.views.panel_stand_in.as_ref() != path
            && st
                .develop
                .open_sent
                .as_ref()
                .is_some_and(|(_, (sent, _))| Some(sent) == path)
    })
}

/// The open frame's quarter turns, for a job the worker develops:
/// the turn is beside the edit on the sidecar, not in it, so every
/// develop has to carry it.
pub(crate) fn current_turn(st: &State) -> u8 {
    // A frame of the export queue turns as it was queued.
    if let Some(f) = st.views.queued_open {
        return f.turn;
    }
    st.current
        .and_then(|c| st.sidecar_at(c))
        .map_or(0, |s| s.turn)
}

/// How long the controls must rest before a develop starts, but for a
/// held develop slider's ([`develop_held`]) and a section's switch with
/// no develop in flight ([`only_a_switch`]).
pub(crate) const DEBOUNCE_MS: u64 = 300;

/// The slider a timing run moves: `--time-sharpen` the sharpen's
/// radius, `--time-clarity` the Detail section's Clarity,
/// `--time-dehaze` its Dehaze, and `--time-texture` its Texture with
/// the Dehaze held on, which is the move that pays for both.
#[derive(Clone, Copy)]
enum Timed {
    Sharpen,
    Clarity,
    Dehaze,
    Texture,
}

/// The moves left, when the last was sent, and the milliseconds each
/// took to its frame.
pub(crate) type Timing = (u32, Option<std::time::Instant>, Vec<f64>);

/// `--time-sharpen` and the other timing runs, on each frame that brought
/// a new picture: the time since the last move was sent, then the
/// next move (the slider between two fixed values, its section on)
/// sent straight to the worker, past the debounce; after the last,
/// the mean on the log and the terminal, and the editor quits.
pub(crate) fn time_moves(st: &mut State, app: &App) {
    time_move(st, app, Timed::Sharpen);
    time_move(st, app, Timed::Clarity);
    time_move(st, app, Timed::Dehaze);
    time_move(st, app, Timed::Texture);
}

fn time_move(st: &mut State, app: &App, which: Timed) {
    // With the before and after view on, the first move waits for the
    // Original beside the edit.
    let waits = crate::panel::beside::waits(st);
    let (name, timing) = match which {
        Timed::Sharpen => ("sharpen", &mut st.launch.time_sharpen),
        Timed::Clarity => ("clarity", &mut st.launch.time_clarity),
        Timed::Dehaze => ("dehaze", &mut st.launch.time_dehaze),
        Timed::Texture => ("texture", &mut st.launch.time_texture),
    };
    let Some((left, sent, samples)) = timing.as_mut() else {
        return;
    };
    if waits && sent.is_none() && samples.is_empty() {
        return;
    }
    if let Some(at) = sent.take() {
        let ms = at.elapsed().as_secs_f64() * 1e3;
        tracing::info!("{name} move to frame: {ms:.1} ms");
        samples.push(ms);
    }
    if *left == 0 {
        let n = samples.len().max(1) as f64;
        let mean = samples.iter().sum::<f64>() / n;
        let min = samples.iter().copied().fold(f64::INFINITY, f64::min);
        let max = samples.iter().copied().fold(0.0, f64::max);
        let line = format!(
            "{name} move to frame over {} moves: mean {mean:.1} ms, min {min:.1}, max {max:.1}",
            samples.len()
        );
        tracing::info!("{line}");
        eprintln!("{line}");
        *timing = None;
        let _ = slint::quit_event_loop();
        return;
    }
    *left -= 1;
    let low = left.is_multiple_of(2);
    // `GREYCARD_TIME_MOVE_GAP_MS` rests the slider this long before each
    // move, for measuring a move after a pause.
    let gap = std::env::var("GREYCARD_TIME_MOVE_GAP_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if gap == 0 {
        send_move(st, app, which, low);
        return;
    }
    let app_weak = app.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(gap), move || {
        if let (Some(app), Some(state)) = (app_weak.upgrade(), STATE.with(|s| s.borrow().clone())) {
            send_move(&mut state.borrow_mut(), &app, which, low);
        }
    });
}

/// A timed run's next move of `which`, to its `low` value or its high,
/// sent straight to the worker and its moment noted.
fn send_move(st: &mut State, app: &App, which: Timed, low: bool) {
    if !develops_here(st) {
        return;
    }
    let timing = match which {
        Timed::Sharpen => &mut st.launch.time_sharpen,
        Timed::Clarity => &mut st.launch.time_clarity,
        Timed::Dehaze => &mut st.launch.time_dehaze,
        Timed::Texture => &mut st.launch.time_texture,
    };
    if let Some((_, sent, _)) = timing.as_mut() {
        *sent = Some(std::time::Instant::now());
    }
    match which {
        Timed::Sharpen => {
            st.develop.edit.sharpen.enabled = true;
            st.develop.edit.sharpen.auto_radius = false;
            st.develop.edit.sharpen.radius = if low { 0.6 } else { 1.0 };
        }
        Timed::Clarity => {
            st.develop.edit.detail.enabled = true;
            st.develop.edit.detail.clarity = if low { 0.3 } else { 0.6 };
        }
        Timed::Dehaze => {
            st.develop.edit.detail.enabled = true;
            st.develop.edit.detail.dehaze = if low { 0.3 } else { 0.6 };
        }
        Timed::Texture => {
            st.develop.edit.detail.enabled = true;
            st.develop.edit.detail.dehaze = 0.5;
            st.develop.edit.detail.texture = if low { 0.3 } else { 0.6 };
        }
    }
    st.develop.generation += 1;
    app.set_busy(true);
    let job = Job::Develop {
        edit: edit_to_develop(app, &st.develop.edit),
        generation: st.develop.generation,
        turn: current_turn(st),
        of: develop_of(st),
    };
    WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(job);
        }
    });
}

/// A control on the frame moved, its preview drawn at once where the
/// viewport draws it and its develop to come: the worker's background
/// work stands aside, and the drag is timed for the log, the move first
/// on the frame `shown` says.
pub(crate) fn moving(worker: &Worker, shown: Shown) {
    worker.window_at_work();
    crate::panel::drag::moved(std::time::Instant::now(), shown);
}

/// The window draws on the card at every move of a drag that changes
/// no develop control (a crop's handles, a stroke, a shape's handles,
/// a curve point or a picked color dragged, a pan, a zoom): the
/// worker's background work stands aside as for a slider, and nothing
/// is timed, the log's drag line being a slider's.
pub(crate) fn drawing(worker: &Worker) {
    worker.window_at_work();
}

/// How long they must rest before the sidecar is written.
pub(crate) const SAVE_MS: u64 = 800;

/// Whether the panel's change to the frame on screen is refused: what
/// is placed on its state waits on a shape nothing can measure (§724),
/// and no step is recorded on it. The panel is put back to the state,
/// so it never shows one that is not the frame's, and the change is
/// neither developed nor saved; the log says why.
pub(crate) fn refused_waiting(st: &mut State, app: &App) -> bool {
    if st.culling.cull.is_some() {
        return false;
    }
    // The wait cleared since the panel took the copy: the panel takes
    // the state as measured, and the change made over the old copy
    // goes with it.
    if crate::panel::browser::panel_settled(st, app) {
        return true;
    }
    let Some(c) = st.current else {
        return false;
    };
    if !crate::rows::panel_is_frames(st, c) {
        return false;
    }
    // A newer build's sidecar is read-only (§724): put back as a wait's.
    let read_only = st.sidecar_at(c).is_some_and(|s| s.read_only());
    let Some(edit) = st
        .line(c)
        .filter(|l| read_only || l.current_waits())
        .map(|l| l.current().clone())
    else {
        return false;
    };
    if read_edit(app, &st.develop.edit, st.develop.target) == edit {
        return false;
    }
    if read_only {
        tracing::warn!(
            "{}: read-only (a newer greycard made it), so the change was not kept",
            crate::panel::browser::file_name(st.path_of(c))
        );
    } else {
        tracing::warn!(
            "{}: nothing can measure the frame, so the change was not kept",
            crate::panel::browser::file_name(st.path_of(c))
        );
    }
    let target = crate::panel::mask::target_after(st, &edit);
    st.develop.target = target;
    show_edit(st, &edit, app, target);
    st.develop.edit = edit;
    if read_only {
        crate::panel::browser::say_newer(st);
    } else {
        crate::panel::browser::say_read_only(st, app, c);
    }
    true
}

/// A develop slider let go: the rest that records its drag starts
/// over from the release, so a drag is one step however long it was
/// held still, and a double-click's jump and reset still fall into
/// one. Nothing when no save is due, so a click that moved nothing
/// records nothing. A move still waiting on the develop in flight is
/// where the slider was let go: it is sent now, and the develop of the
/// older value gives way to it. So is the develop in full of a drag
/// drawn reduced ([`full_owed`]), whether or not a move waits; any
/// other drag's last develop is the picture already. Under a film the
/// reduced print of where it was let go lands first, and the one in full
/// follows its answer ([`last_print_due`]).
pub(crate) fn slider_released(st: &mut State, app: &App, worker: &Worker) {
    if st.develop.save_timer.running() {
        st.develop.save_timer.restart();
    }
    st.develop.held_reduced.said = None;
    if last_print_due(st) {
        if move_waits(st) {
            let by = st.develop.held_reduced.by;
            send_develop_as(st, app, worker, Sending::Held(by));
        }
    } else if move_waits(st) || full_owed(st) {
        send_develop(st, app, worker);
    }
}

/// Whether a drag's reduced print is still to land, under a film at fit.
/// It is let land, of the drag's last move, before the whole print is
/// asked for: it stays up while that is made, where the worker would
/// else make a quick one with a weaker grain
/// (`greycard_engine::worker`'s `held::print_up`).
fn last_print_due(st: &State) -> bool {
    in_flight(st) && full_owed(st) && st.develop.edit.film.acts() && st.develop.zoom == 0.0
}

/// Whether the edit's last develop sent was a held slider's reduced one
/// and none in full has been since: the picture on screen, or on its
/// way there, is not the edit's, and one has to follow.
pub(crate) fn full_owed(st: &State) -> bool {
    st.develop.held_reduced.owed == Some(st.develop.generation)
}

/// The develop in full owed, sent where the drag will not send it or
/// the reduced picture no longer serves: its slider gone with no release
/// heard (a tab switched under it), or the view zoomed in while it is
/// held. Asked as a tab changes and on every frame.
pub(crate) fn full_when_due(st: &mut State, app: &App, worker: &Worker) {
    let held = app.global::<crate::SliderHold>().get_held();
    let due = !held && !last_print_due(st) || st.develop.zoom > 0.0;
    if full_owed(st) && st.culling.cull.is_none() && due {
        if !held {
            st.develop.held_reduced.said = None;
        }
        send_develop(st, app, worker);
    }
}

/// The film printed again where the light it takes is no longer the
/// one its last develop was sent with ([`greycard_edit::FilmLight`]): a
/// mask's Exposure or white balance, its shape or Opacity, the vignette,
/// or the frame it is cut by moved, by whatever control or tool; or a
/// mask the print went without was made since. One print at a time, as a
/// held slider's develops are. `panel` is the edit as the panel shows
/// it, and only it is asked of: not a row's under the pointer, nor the
/// Original. Asked on every frame.
pub(crate) fn film_light_when_due(st: &mut State, app: &App, worker: &Worker, panel: &Edit) {
    if !st.develop.drawn_kind.is_film()
        || st.culling.cull.is_some()
        || st.develop.held.is_some()
        || st.develop.original.on
        || st.develop.peek.is_some()
        // A crop being dragged is asked of once it is let go, as a Fill
        // it shows otherwise is.
        || crate::panel::crop::geometry_held(app)
    {
        return;
    }
    let light = edit_to_develop(app, panel).film_light();
    let moved = !worker.film_light_sent(light.as_ref());
    if !moved && (!st.develop.film_mask_landed || in_flight(st)) {
        return;
    }
    st.develop.edit = panel.clone();
    // In full: a reduction still said is another slider's, let go, and
    // so is its pause.
    st.develop.held_reduced.by = None;
    st.develop.held_reduced.paused = false;
    moving(worker, Shown::After(st.develop.generation));
    if in_flight(st) {
        st.develop.live = Some((st.develop.generation, true));
    } else {
        st.develop.film_mask_landed = false;
        // Along a slider's drag in short submissions, as any held
        // slider's develop.
        let how = if app.global::<crate::SliderHold>().get_held() {
            Sending::Held(None)
        } else {
            Sending::Whole
        };
        send_develop_as(st, app, worker, how);
    }
}

/// The slider held under the pointer is gone with what it showed (a
/// tab or a frame left with it held, culling entered): no hold
/// stands, so the rest records again. A target switched keeps it: the
/// same slider is under the pointer, editing the new target.
pub(crate) fn hold_dropped(app: &App) {
    app.global::<crate::SliderHold>().set_held(false);
}

/// The window's left button let go, or its focus lost
/// (`side_buttons`): any hold ends as its slider's release would, even
/// a slider that went with a sheet or a tab and will never hear it.
/// After Slint's own routing of a release, so a slider that hears it
/// has ended the hold itself, its last move made, and nothing is left
/// to end here.
pub(crate) fn hold_ends(app: &App) {
    let hold = app.global::<crate::SliderHold>();
    if hold.get_held() {
        hold.set_held(false);
        hold.invoke_released();
    }
}

/// Write the current file's sidecar once the panel has rested; and,
/// before that, the steps owed by changes that moved another setting
/// than the next one did ([`step_a_setting`]). A slider still
/// held keeps the timer going, so nothing is recorded mid-drag: its
/// release starts the rest over ([`slider_released`]), and anything
/// that saves a due change first (a frame left, an undo) still finds
/// it due.
pub(crate) fn schedule_save(st: &mut State, app_weak: slint::Weak<App>) {
    // The history's Reset to Original follows the panel at once, not
    // the step the timer records; and a wheel or the curve's dropper
    // in hand is put down by a control of another section.
    if let Some(app) = app_weak.upgrade() {
        if refused_waiting(st, &app) {
            return;
        }
        let panel = read_edit(&app, &st.develop.edit, st.develop.target);
        crate::panel::reset::show_panel_resettable(st, &app, &panel);
        crate::panel::color::keep_wheel(st, &app);
        crate::panel::curve::keep_dropper(st, &app, &panel);
        // Timed for the log, only while it takes debug: the clock is not
        // read otherwise.
        let timed = tracing::enabled!(tracing::Level::DEBUG).then(std::time::Instant::now);
        step_a_setting(st, panel);
        if let Some(at) = timed {
            st.develop.checked.push(at.elapsed().as_secs_f64() * 1e3);
        }
    }
    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    st.develop.save_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(SAVE_MS),
        move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if app.global::<crate::SliderHold>().get_held() {
                st.develop.save_timer.restart();
                return;
            }
            log_checked(&mut st);
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            match rest_waits(&st, &edit) {
                // The answer saves what is left.
                Some(RestWait::Shape) => return,
                Some(RestWait::Film) => {
                    st.develop.save_timer.restart();
                    return;
                }
                None => {}
            }
            if save_edit_rested(&mut st, edit)
                && let Some(c) = st.current
                && let Some(why) = crate::rows::not_kept(&st, c)
            {
                // The panel moved over the default standing in for a
                // frame whose sidecar is not in (its root offline, its
                // read still out or given up on): said, since nothing
                // of it is kept.
                app.set_status(why.into());
            }
            show_history(&st, &app);
        },
    );
}

/// The changes since the last rest, timed in [`schedule_save`], summed
/// up in the log at debug: how long each took to find the settings it
/// moved ([`step_a_setting`]), and what the panel was editing, a mask
/// with its brush strokes counted, since a mask's shapes are what that
/// costs most on. For a tester to time a heavy mask with `-vv`.
fn log_checked(st: &mut State) {
    let mut ms = std::mem::take(&mut st.develop.checked);
    if ms.is_empty() {
        return;
    }
    ms.sort_by(f64::total_cmp);
    let (n, median, max) = (ms.len(), ms[ms.len() / 2], ms[ms.len() - 1]);
    let on = match st
        .develop
        .target
        .and_then(|i| st.develop.edit.adjustments.get(i))
    {
        Some(a) => {
            let strokes: usize = a
                .mask
                .components
                .iter()
                .map(|c| match &c.shape {
                    greycard_edit::mask::Shape::Brush { strokes } => strokes.len(),
                    _ => 0,
                })
                .sum();
            format!("mask #{}, {strokes} strokes", a.id)
        }
        None => "global".to_string(),
    };
    let changes = if n == 1 { "change" } else { "changes" };
    tracing::debug!(
        "history: settings moved checked in {median:.2} ms median, {max:.2} ms max, \
         over {n} {changes}; {on}"
    );
}

/// What a step of the panel waits on before it is recorded, by the
/// save's rest, or owed when the next change moves another setting
/// ([`step_a_setting`]).
enum RestWait {
    /// A shape waiting on its download's answer is no step yet:
    /// declined it goes again (`mask::drop_fresh`), and an undo must
    /// not bring it back.
    Shape,
    /// A film's grey match still out: the step waits for it, so the
    /// base it brings is in this step and not the next.
    Film,
}

/// What `edit`, the panel's, waits on before it is a step, if anything.
fn rest_waits(st: &State, edit: &Edit) -> Option<RestWait> {
    if st.develop.fresh_learned.is_some() && st.sheets.fetch.is_some() {
        Some(RestWait::Shape)
    } else if crate::panel::film::waits(&edit.film) {
        Some(RestWait::Film)
    } else {
        None
    }
}

/// Something worked out off the panel and landed after the change that
/// asked for it (a film's grey match, the learned denoiser's blend from
/// the ISO, a repair's chosen source, an export's lens seed): `f` put
/// into the panel's edit, and into the panel as the last change left it
/// and each step owed ([`Moving`]), so that a step recorded for an
/// earlier change has it, and the next setting's step does not bring it
/// in.
pub(crate) fn landed_under_panel(st: &mut State, f: impl Fn(&mut Edit)) {
    f(&mut st.develop.edit);
    if let Some(m) = st.develop.moving.as_mut() {
        f(&mut m.edit);
        m.owed.iter_mut().for_each(&f);
    }
}

/// Where a frame's line stands: the frame, the id of its current
/// state, how many states it has and which is current.
type Spot = (usize, Option<String>, usize, usize);

/// Where frame `c`'s line stands.
fn spot(st: &State, c: usize) -> Spot {
    match st.line(c) {
        Some(l) => (
            c,
            l.current_id().map(str::to_string),
            l.states(),
            l.position(),
        ),
        None => (c, None, 0, 0),
    }
}

/// The panel as a change to it left it ([`step_a_setting`]).
pub(crate) struct Moving {
    /// The panel's edit after the change.
    edit: Edit,
    /// The settings the change moved.
    settings: Vec<greycard_edit::setting::Setting>,
    /// Where the frame's line stood when the change was made. A record,
    /// an undo, a click in the history, or another frame since, and
    /// what the panel was is no step to make: an undo back to the state
    /// the change was made over (its record of the panel first) leaves
    /// the id as it was, and the count not.
    on: Spot,
    /// The steps owed, oldest first: the panel as each change left it
    /// that the next one moved another setting from. Recorded before
    /// the panel is, by whatever records it next ([`record_owed`]): the
    /// save's rest, or an undo, a click, a frame left.
    owed: Vec<Edit>,
}

/// One step a setting: when a change to the panel, `panel` as it left
/// it, moves a setting the change before it did not (nor one holding
/// it, nor one it holds: a white balance's mode moved, then its
/// temperature, is one), the panel as that change left it is a step
/// owed, recorded before the panel is, as the rest would have recorded
/// it. So the Exposure and then the Contrast, moved within [`SAVE_MS`]
/// of each other, are two steps and not one; a slider dragged, the same
/// setting at every move, is still one, and a change that moves several
/// at once (a section's reset, Auto, a picked white) is one too. Not
/// while the panel as the change before left it waits on what the
/// save's rest waits on ([`rest_waits`]): a film's match or a shape's
/// download still out, the two changes are one step.
///
/// Owed, not recorded here: a record makes the state's id from its
/// whole JSON, which for a mask of many brush strokes is tens of
/// milliseconds, and here is a hand still on the controls.
fn step_a_setting(st: &mut State, panel: Edit) {
    let Some(c) = st.current else {
        st.develop.moving = None;
        return;
    };
    let before = st.develop.moving.take().filter(|m| m.on == spot(st, c));
    let (settings, owed) = match before {
        Some(m) => {
            let settings = greycard_edit::setting::moved(&m.edit, &panel);
            if settings.is_empty() {
                st.develop.moving = Some(m);
                return;
            }
            // What the change before left differs from the step it
            // would follow, the last owed or the line's current.
            let news = match m.owed.last() {
                Some(last) => *last != m.edit,
                None => st.line(c).is_some_and(|l| *l.current() != m.edit),
            };
            let same = settings
                .iter()
                .all(|s| m.settings.iter().any(|p| p.meets(s)));
            let Moving { edit, mut owed, .. } = m;
            // What the save's rest waits on, this waits on too: the
            // change before and this one are then one step, recorded
            // when the wait is over, as the rest would have recorded
            // them.
            if !same && news && rest_waits(st, &edit).is_none() {
                owed.push(edit);
            }
            (settings, owed)
        }
        // The first change since the last step: what it moved from
        // that step.
        None => match st.line(c) {
            Some(l) => (
                greycard_edit::setting::moved(l.current(), &panel),
                Vec::new(),
            ),
            None => (Vec::new(), Vec::new()),
        },
    };
    st.develop.moving = Some(Moving {
        edit: panel,
        settings,
        on: spot(st, c),
        owed,
    });
}

/// The steps owed ([`Moving::owed`]) recorded on the current frame's
/// line, oldest first, as the save's rest records the panel: what
/// records the panel does this first ([`panel_state`]). Let go instead
/// where the line has moved since they were owed (another frame, a step
/// recorded or undone, the sidecar read again), in culling, or while
/// the panel is not the frame's own: the panel's step then holds what
/// they moved, as it did before one step a setting.
fn record_owed(st: &mut State) {
    let Some(m) = st.develop.moving.as_mut() else {
        return;
    };
    if m.owed.is_empty() {
        return;
    }
    let owed = std::mem::take(&mut m.owed);
    let on = m.on.clone();
    let Some(c) = st.current else {
        return;
    };
    if st.culling.cull.is_some() || spot(st, c) != on || !crate::rows::panel_is_frames(st, c) {
        return;
    }
    let held = held_edits(st);
    for mut edit in owed {
        // An unpainted Quick Brush's mask is no state, here as in a save.
        crate::panel::mask::discard_empty_brush(&mut edit);
        if let Some(edit) = overrides_ended(st, edit)
            && let Some(mut line) = st.line_mut(c)
        {
            let _ = line.record_rested(edit, &held);
        }
    }
}

/// The panel's `edit`, as the state every action that records the
/// panel first records (a save, an undo, a history click, a snapshot,
/// a preset or a paste over it): `edit` itself, or None while the
/// panel still shows the command line's overrides unmoved.
///
/// `--develop-temperature` and `--exposure` put an edit on the panel
/// that is not the frame's (see [`crate::panel::startup::Overrides`]),
/// and it is never recorded as a state of its own: until the panel
/// moves off it, there is nothing of the panel's to record, and an
/// undo, a click or a preset goes from the sidecar's own current
/// state. The first edit that differs from it ends that, one-shot:
/// the flag goes and the new edit is recorded on top of the sidecar's
/// current state like any other, the override's values that are still
/// on the panel with it, as they would be for anything the user did
/// over what the panel showed. So does anything that puts one of the
/// sidecar's states on the panel instead (`take_current`), and leaving
/// the frame (`open_row`). After that, the override's values are
/// values like any others, and saved as such.
///
/// The steps the panel owes ([`record_owed`]) are recorded first, so
/// whatever records the panel records them before it.
pub(crate) fn panel_state(st: &mut State, edit: Edit) -> Option<Edit> {
    record_owed(st);
    overrides_ended(st, edit)
}

/// [`panel_state`] without the steps owed: `edit`, or None while it is
/// the command line's overrides unmoved.
fn overrides_ended(st: &mut State, edit: Edit) -> Option<Edit> {
    let Some(c) = st.current else {
        return Some(edit);
    };
    match &st.launch.overridden {
        Some((file, shown)) if file == st.path_of(c) && *shown == edit => None,
        Some(_) => {
            st.launch.overridden = None;
            Some(edit)
        }
        None => Some(edit),
    }
}

/// Record what the panel holds as the current file's state, before an
/// action that goes on from it (an undo, a history click, a snapshot,
/// a preset or a paste over it), without writing the sidecar; true
/// when that was news to the history. Nothing while the panel is the
/// command line's overrides unmoved ([`panel_state`]), or in culling.
///
/// A Quick Brush's settings moved alone are no news to the history, so
/// they are written here: the caller writes only what it is told of.
pub(crate) fn record_panel(st: &mut State, app: &App) -> bool {
    // Never in culling, for the reason `save_edit` gives.
    if st.culling.cull.is_some() {
        return false;
    }
    let Some(c) = st.current else {
        return false;
    };
    if !crate::rows::panel_is_frames(st, c) {
        return false;
    }
    let mut edit = read_edit(app, &st.develop.edit, st.develop.target);
    crate::panel::mask::discard_empty_brush(&mut edit);
    // The stocks a first change named, on show.
    crate::panel::film::show_stocks(app, &edit.film);
    let at = spot(st, c);
    let (mut recorded, mut brush) = (false, false);
    if let Some(edit) = panel_state(st, edit)
        && let Some(mut line) = st.line_mut(c)
    {
        brush = line.keep_brush_settings(&edit);
        recorded = line.record(edit);
        // On record, so the next change owes nothing for it: after a
        // second move and undo the line stands where it did, and the
        // move undone would read as the panel's own still.
        st.develop.moving = None;
    }
    // A step owed recorded first is news too.
    let news = recorded || spot(st, c) != at;
    if brush && !news {
        crate::sidecars::save_sidecar_if_writable(st, c);
    }
    news
}

/// Record `edit` as the current file's, and write its sidecar if that
/// changed anything; nothing while it is the command line's overrides
/// unmoved ([`panel_state`]), and nothing in culling, where the panel
/// is not the frame's. True when the change was refused because
/// the panel is not the frame's own (its sidecar stands in: its root
/// offline, its read still out or given up on; or the panel still
/// shows the stand-in it had then) and the panel differs from the
/// sidecar in memory: nothing is recorded,
/// since the stand-in cannot be written and the read's landing would
/// replace it whole, and the caller with a status line says why
/// ([`crate::rows::not_kept`]).
pub(crate) fn save_edit(st: &mut State, edit: Edit) -> bool {
    save_edit_with(st, edit, false)
}

/// The edits a job still to finish holds, whatever frame it is of: a
/// set's frames not yet done (an Edit in is a set), an export waiting
/// on a look at its folder or on the chooser, a set the overwrite sheet
/// is asking about, and the export queue's entries. A state one
/// of them is stays in the history at a switch flipped back
/// ([`greycard_edit::Line::record_rested`]), so the job's record has
/// it to land on.
pub(crate) fn held_edits(st: &State) -> Vec<Edit> {
    let work = &st.work;
    work.export_held
        .iter()
        .map(|(_, _, e)| e.clone())
        .chain(
            work.export_gathered
                .iter()
                .filter(|(token, _)| token.strong_count() > 0)
                .map(|(_, e)| e.clone()),
        )
        .chain(
            work.export_pending
                .iter()
                .flat_map(|p| p.frames.iter().map(|f| f.1.clone())),
        )
        .chain(
            work.export_queue
                .iter()
                .flat_map(|q| q.frames.iter().map(|f| f.edit.clone())),
        )
        .collect()
}

/// [`save_edit`] of the panel at rest, the step the save timer makes:
/// a switch flipped back takes its step back instead of adding one
/// ([`greycard_edit::Line::record_rested`]). Only here: the record an
/// Undo, a Redo, or a history click makes of the panel first is a step
/// as any is, so the position the action counts on stands.
fn save_edit_rested(st: &mut State, edit: Edit) -> bool {
    save_edit_with(st, edit, true)
}

fn save_edit_with(st: &mut State, mut edit: Edit, rested: bool) -> bool {
    // In culling the panel is no frame's: it holds the last-developed
    // frame's edit, or the default for a run begun in culling, and the
    // selection moves on without loading it (`cull_select`). The panel
    // was saved on the way in (`enter_cull`, before the mode is set);
    // recorded now, by the quit or a timer still running, it would be
    // written onto whichever frame is current, so nothing is.
    if st.culling.cull.is_some() {
        return false;
    }
    let Some(c) = st.current else {
        return false;
    };
    // Where the line stood before the steps owed, if any, and the
    // panel's: either recorded, the sidecar is written.
    let at = spot(st, c);
    crate::panel::mask::discard_empty_brush(&mut edit);
    let Some(edit) = panel_state(st, edit) else {
        if spot(st, c) != at {
            crate::sidecars::save_sidecar_if_writable(st, c);
        }
        return false;
    };
    if !crate::rows::panel_is_frames(st, c) {
        return st.line(c).is_some_and(|l| *l.current() != edit);
    }
    let held = if rested { held_edits(st) } else { Vec::new() };
    // What a Quick Brush's next stroke is set to is written with the
    // mask, and is no step.
    let mut brush = false;
    let recorded = st.line_mut(c).is_some_and(|mut l| {
        brush = l.keep_brush_settings(&edit);
        if rested {
            l.record_rested(edit, &held)
        } else {
            l.record(edit)
        }
    });
    if !recorded && !brush && spot(st, c) == at {
        return false;
    }
    crate::sidecars::save_sidecar_if_writable(st, c);
    false
}

/// Put the repair sources the engine chose into `st.edit` and into
/// the current file's sidecar, and write it if that changed anything;
/// true when it did. A chosen source is kept beside the states, under
/// its patch, and shown with every state that has the patch (§724); it
/// is never a step, and no state changes: recorded as one, a slow
/// develop that landed after the save made the source a state of its
/// own, and undoing it re-developed the sourceless state, chose the
/// same source, and recorded it again over the redo (issue 7).
/// `sources` are the patches the develop chose for, whole, so a patch
/// moved, resized or replaced under a reused id while it was in
/// flight takes nothing.
pub(crate) fn take_sources(st: &mut State, sources: &[greycard_edit::retouch::Patch]) -> bool {
    if sources.is_empty() {
        return false;
    }
    landed_under_panel(st, |e| {
        e.retouch.take_sources(sources);
    });
    let Some(c) = st.current else {
        return false;
    };
    // The export queue's frame keeps its sidecar as it is.
    if crate::panel::queue_view::frozen(st) {
        return false;
    }
    if !st.line_mut(c).is_some_and(|mut l| l.take_sources(sources)) {
        return false;
    }
    crate::sidecars::save_sidecar_if_writable(st, c);
    true
}

/// The look the panel shows.
pub(crate) fn read_look(app: &App) -> Look {
    let mut light = Light {
        enabled: app.get_light_enabled(),
        exposure: app.get_exposure(),
        ..Light::default()
    };
    light.tone.contrast = app.get_contrast();
    light.tone.highlights = app.get_highlights();
    light.tone.midtones = app.get_midtones();
    light.tone.shadows = app.get_shadows();
    light.tone.whites = app.get_whites();
    light.tone.blacks = app.get_blacks();
    Look {
        light,
        curves: Curves {
            enabled: app.get_curves_enabled(),
            parametric: panel_parametric(app),
            rgb: curve_points(app, Channel::Rgb),
            red: curve_points(app, Channel::Red),
            green: curve_points(app, Channel::Green),
            blue: curve_points(app, Channel::Blue),
            red_green: curve_points(app, Channel::RedGreen),
            blue_yellow: curve_points(app, Channel::BlueYellow),
        },
        mixer: Mixer {
            enabled: app.get_mixer_enabled(),
            hue: band_values(app.get_mixer_hues()),
            saturation: band_values(app.get_mixer_saturations()),
            luminance: band_values(app.get_mixer_luminances()),
        },
        color: Color {
            enabled: app.get_color_enabled(),
            saturation: app.get_saturation(),
            vibrance: app.get_vibrance(),
        },
        grading: read_grading(app),
        tint: panel_tint(app),
        // A mask's alone: the global look's is never read
        // (`Edit::set_look`), and is shown off.
        white_balance: crate::panel::color::panel_local_white(app),
        // A mask's alone too: the picture's Detail is the edit's own
        // (`Edit::set_look`), from the Develop tab's section.
        detail: greycard_edit::Detail {
            enabled: app.get_local_detail_enabled(),
            texture: app.get_local_texture(),
            clarity: app.get_local_clarity(),
            structure: app.get_local_structure(),
            dehaze: app.get_local_dehaze(),
            sharpen: app.get_local_sharpen(),
            output_sharpen: app.get_local_output_sharpen(),
            // The picture's while not moved: none, so a later change of
            // the picture's carries to the mask.
            output_sharpen_radius: app
                .get_local_output_sharpen_radius_own()
                .then(|| app.get_local_output_sharpen_radius()),
            output_sharpen_threshold: app
                .get_local_output_sharpen_threshold_own()
                .then(|| app.get_local_output_sharpen_threshold()),
        },
        // A mask's alone: the picture's grain is the edit's own, from
        // the Develop tab's section.
        grain: greycard_edit::LocalGrain {
            enabled: app.get_local_grain_enabled(),
            amount: app.get_local_grain_amount(),
        },
    }
}

/// The edit as the panel shows it: `base` with the panel's look put
/// on `target`, the panel's word on that adjustment's mask, and the
/// global-only controls.
/// Develop `st.edit` once the pointer has rested, as the develop
/// sliders do.
pub(crate) fn develop_soon(
    st: &mut State,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    app_weak: slint::Weak<App>,
) {
    let Some(app) = app_weak.upgrade() else {
        return;
    };
    // A repair reached in culling: out of it, and the frame develops.
    if st.culling.cull.is_some() {
        leave_cull(st, &app, &worker, None);
        return;
    }
    // In Cull drawn developed the panel is the frame's: the mode ends,
    // and the change develops as it would in Develop.
    crate::panel::cull::leave_developed(st, &app);
    // A frame whose state waits on its shape takes no change.
    if refused_waiting(st, &app) {
        return;
    }
    crate::panel::original::off(st, &app, true);
    moving(&worker, Shown::After(st.develop.generation));
    app.window().request_redraw();
    schedule_save(st, app_weak.clone());
    develop_at_rest(st, state, worker, app_weak);
}

/// Develop `st.edit` once nothing has moved for [`DEBOUNCE_MS`].
fn develop_at_rest(
    st: &mut State,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    app_weak: slint::Weak<App>,
) {
    st.develop.debounce.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(DEBOUNCE_MS),
        move || {
            if let Some(app) = app_weak.upgrade() {
                send_develop(&mut state.borrow_mut(), &app, &worker);
            }
        },
    );
}

/// Develop `st.edit` now, at a new generation, in place of any develop
/// waiting on the rest.
fn send_develop(st: &mut State, app: &App, worker: &Worker) {
    send_develop_as(st, app, worker, Sending::Whole);
}

/// [`send_develop`] for a frame whose edit did not change, only what
/// [`edit_to_develop`] made of it: a dropper put down by a mode that a
/// control's develop would end (Cull drawn developed).
pub(crate) fn develop_again(st: &mut State, app: &App) {
    WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            send_develop(st, app, w);
        }
    });
}

/// How a develop is sent.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Sending {
    /// The edit's own, waited for.
    Whole,
    /// Along the drag of a held slider, in short submissions so that its
    /// handle is drawn between them (`worker::Job::DevelopHeld`):
    /// reduced by a factor, the develop in full owed after it, or in
    /// full.
    Held(Option<u32>),
}

/// [`send_develop`], sent `how`.
fn send_develop_as(st: &mut State, app: &App, worker: &Worker, how: Sending) {
    if !develops_here(st) {
        return;
    }
    st.develop.debounce.stop();
    st.develop.generation += 1;
    st.develop.live = Some((st.develop.generation, false));
    st.develop.held_reduced.owed =
        matches!(how, Sending::Held(Some(_))).then_some(st.develop.generation);
    app.set_status(tr!("developing...").into());
    app.set_busy(true);
    let edit = edit_to_develop(app, &st.develop.edit);
    let generation = st.develop.generation;
    let (turn, of) = (current_turn(st), develop_of(st));
    worker.send(match how {
        Sending::Held(factor) => Job::DevelopHeld {
            edit,
            generation,
            turn,
            of,
            factor,
        },
        Sending::Whole => Job::Develop {
            edit,
            generation,
            turn,
            of,
        },
    });
}

/// Whether the develop [`send_develop`] sent last is still waited on.
/// Anything else that moves the generation on (another frame, an undo,
/// Cull, the Original) ends that, though the develop never answers.
fn in_flight(st: &State) -> bool {
    st.develop
        .live
        .is_some_and(|(sent, _)| sent == st.develop.generation)
}

/// Whether `now` is `was` with another white balance, which the viewport
/// draws.
fn only_the_white(was: &Edit, now: &Edit) -> bool {
    let mut whitened = was.clone();
    whitened.white_balance = now.white_balance.clone();
    was.white_balance != now.white_balance && whitened == *now
}

/// Whether `now` is `was` with a section the engine develops switched
/// on or off. A click is the whole of the change, so its develop is sent
/// at once; one made while a develop is in flight waits for the rest, so
/// a run of clicks asks for one develop at its start and one after it.
fn only_a_switch(was: &Edit, now: &Edit) -> bool {
    let mut switched = was.clone();
    for (to, from) in [
        (&mut switched.noise.enabled, now.noise.enabled),
        (&mut switched.lens.enabled, now.lens.enabled),
        (&mut switched.detail.enabled, now.detail.enabled),
        (&mut switched.sharpen.enabled, now.sharpen.enabled),
        (&mut switched.retouch.enabled, now.retouch.enabled),
        (&mut switched.negative.enabled, now.negative.enabled),
        (&mut switched.film.enabled, now.film.enabled),
        (&mut switched.lens_blur.enabled, now.lens_blur.enabled),
        (
            &mut switched.effects.bloom.enabled,
            now.effects.bloom.enabled,
        ),
        (
            &mut switched.effects.halation.enabled,
            now.effects.halation.enabled,
        ),
        (
            &mut switched.effects.diffusion.enabled,
            now.effects.diffusion.enabled,
        ),
    ] {
        *to = from;
    }
    was != now && switched == *now
}

/// Whether `now` is `was` with another Texture, Clarity, Structure, or
/// Dehaze of the picture's own.
fn only_the_detail(was: &Edit, now: &Edit) -> bool {
    let mut moved = was.clone();
    moved.detail.texture = now.detail.texture;
    moved.detail.clarity = now.detail.clarity;
    moved.detail.structure = now.detail.structure;
    moved.detail.dehaze = now.detail.dehaze;
    was.detail != now.detail && moved == *now
}

/// Whether `now` is `was`, a film's print, with another Exposure, which
/// the film spends, or another of the Effects or of the film's own
/// values.
fn only_the_print(was: &Edit, now: &Edit) -> bool {
    let mut moved = was.clone();
    moved.light.exposure = now.light.exposure;
    moved.effects = now.effects;
    moved.film = now.film.clone();
    was.film.acts() && now.film.acts() && was != now && moved == *now
}

/// What the develop of a held slider's move from `was` is reduced by:
/// Texture, Clarity, Structure, or Dehaze, or under a film what its print
/// is made by, on a view at fit that shows the picture at half its size
/// or under, and an edit nothing of which is drawn over the whole
/// picture's size. None is in full, as every other slider's is, and as
/// these are on a device not trusted with the reduced picture. Said in
/// the log, once a drag, for these.
fn held_by(st: &mut State, was: &Edit) -> Option<u32> {
    let now = &st.develop.edit;
    if !only_the_detail(was, now) && !only_the_print(was, now) {
        return None;
    }
    let seen = st.develop.seen_told.filter(|_| st.develop.zoom == 0.0);
    let by = match greycard_engine::stages::held_purpose(
        &st.develop.edit,
        seen.map(|s| s.zoom),
        !st.develop.held_in_full,
    ) {
        greycard_engine::stages::Purpose::Held(factor) => Some(factor),
        _ => None,
    };
    if st.develop.held_reduced.said != Some(by) {
        st.develop.held_reduced.said = Some(by);
        let (w, h) = st.develop.shown_size;
        let view = match seen {
            Some(s) => format!("{w}x{h} at fit, zoom {:.3}", s.zoom),
            None => format!("{w}x{h}, not at fit"),
        };
        match by {
            Some(k) => tracing::debug!("held slider: k {k}, {view}"),
            None => tracing::debug!("held slider: k 1, developed in full; {view}"),
        }
    }
    by
}

/// A held slider moved the edit on from `was`: developed as it moves,
/// one develop at a time. With one in flight the move waits for its
/// answer ([`develop_answered`]) or the release ([`slider_released`]),
/// and a later move takes its place, since what is sent is `st.edit` as
/// it stands then. One that changed nothing (a drag on past the track's
/// end) is nothing to develop. False for a white balance's, which the
/// viewport draws: it waits on the rest. Under a film a reduced move does
/// not wait for a develop in full, a whole print, sent at a pause
/// ([`print_at_a_pause`]) or by the drag before: that gives way to it.
fn develop_held(st: &mut State, app: &App, worker: &Worker, was: &Edit) -> bool {
    if *was == st.develop.edit {
        return true;
    }
    if only_the_white(was, &st.develop.edit) {
        return false;
    }
    let by = held_by(st, was);
    st.develop.held_reduced.by = by;
    st.develop.held_reduced.paused = false;
    let whole_print = by.is_some() && st.develop.edit.film.acts() && !full_owed(st);
    if in_flight(st) && !whole_print {
        st.develop.live = Some((st.develop.generation, true));
        // A rest begun before the press sends nothing beside it.
        st.develop.debounce.stop();
    } else {
        send_develop_as(st, app, worker, Sending::Held(by));
    }
    true
}

/// The whole print, once a slider held under a film has been still for
/// [`DEBOUNCE_MS`]: at once, or as the reduced develop still in flight
/// lands ([`develop_answered`]). Started over by every move, and nothing
/// for a drag developed in full.
fn print_at_a_pause(
    st: &mut State,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    app_weak: slint::Weak<App>,
) {
    if st.develop.held_reduced.by.is_none() || !st.develop.edit.film.acts() {
        st.develop.held_pause.stop();
        return;
    }
    st.develop.held_pause.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(DEBOUNCE_MS),
        move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = &mut *state.borrow_mut();
            // Let go, or left with its frame or for culling, the drag has
            // had its develop in full, or needs none.
            let held = app.global::<crate::SliderHold>().get_held();
            if !held || !full_owed(st) || st.culling.cull.is_some() {
                return;
            }
            st.develop.held_reduced.paused = true;
            if !in_flight(st) {
                send_develop(st, &app, &worker);
            }
        },
    );
}

/// Whether a held slider's move waits on the develop in flight.
fn move_waits(st: &State) -> bool {
    st.develop.live == Some((st.develop.generation, true))
}

/// The develop of the generation waited on landed or failed: none is in
/// flight, and a move that waited on it is sent. Told at its first
/// answer, the first round's where a settle follows, so the next move's
/// develop has the settle give way rather than wait for it. A reduced
/// one answered with its slider gone, or still for a while under a film
/// ([`print_at_a_pause`]), is followed by the one in full; under a film
/// by the reduced one of the move that waited first ([`last_print_due`]).
pub(crate) fn develop_answered(st: &mut State, app: &App) {
    let waited = move_waits(st);
    st.develop.live = None;
    let held = app.global::<crate::SliderHold>().get_held();
    let paused = st.develop.held_reduced.paused;
    if !(waited || full_owed(st) && (!held || paused)) {
        return;
    }
    let last = waited && st.develop.edit.film.acts();
    let moving = held && !paused;
    let by = (st.develop.held_reduced.by).filter(|_| (moving || last) && st.develop.zoom == 0.0);
    let how = if moving || by.is_some() {
        Sending::Held(by)
    } else {
        Sending::Whole
    };
    if let Some(worker) = WORKER.with(|w| w.borrow().clone()) {
        send_develop_as(st, app, &worker, how);
    }
}

/// The DEMOSAIC menu for `stored`, the edit's choice, on a frame of
/// `mosaic`: that mosaic's methods, and selected the one its develop
/// runs (`Demosaic::resolve`, the engine's resolve). While the mosaic
/// is not known the menu rests with the stored choice and says why,
/// rather than offer another mosaic's methods.
pub(crate) fn show_demosaic(
    mosaic: crate::panel::browser::OpenMosaic,
    stored: Demosaic,
    app: &App,
) {
    let (choices, shown, hint) = demosaic_menu(mosaic, stored);
    app.set_demosaics(ModelRc::new(VecModel::from(
        choices
            .iter()
            .map(|d| slint::SharedString::from(d.name()))
            .collect::<Vec<_>>(),
    )));
    app.set_demosaics_per_row(demosaics_per_row(&choices));
    app.set_demosaic(shown.name().into());
    app.set_demosaic_hint(hint.into());
    app.set_demosaic_stored(stored.name().into());
}

/// The most letters of names one row of the menu takes: at the
/// panel's narrowest a row of 48 (X-Trans's Markesteijns) fills it to
/// the pixel in one font and runs past it in a wider one, so a row is
/// held to 40, a sixth under, and the names wrap onto more rows.
const DEMOSAIC_ROW_LETTERS: usize = 40;

/// The most choices a row of the menu holds: two, so a mosaic's
/// methods pair off in rows alike on Bayer and X-Trans, each blend
/// beside the next, and Bayer's two blends on a row of their own.
const DEMOSAIC_ROW_MOST: usize = 2;

/// How many of `choices` a row of the menu holds: the most, up to
/// [`DEMOSAIC_ROW_MOST`], whose rows, filled in order, each keep to
/// [`DEMOSAIC_ROW_LETTERS`]; 0 when that is all of them, one row.
pub(crate) fn demosaics_per_row(choices: &[Demosaic]) -> i32 {
    let fits = |per: usize| {
        choices
            .chunks(per)
            .all(|row| row.iter().map(|d| d.name().len()).sum::<usize>() <= DEMOSAIC_ROW_LETTERS)
    };
    match (1..=choices.len().min(DEMOSAIC_ROW_MOST))
        .rev()
        .find(|&per| fits(per))
    {
        Some(per) if per < choices.len() => per as i32,
        _ => 0,
    }
}

/// The menu's choices, its selection and its hint for `stored` on a
/// frame of `mosaic`.
pub(crate) fn demosaic_menu(
    mosaic: crate::panel::browser::OpenMosaic,
    stored: Demosaic,
) -> (Vec<Demosaic>, Demosaic, String) {
    use crate::panel::browser::OpenMosaic;
    match mosaic {
        OpenMosaic::Known(m) if !Demosaic::for_kind(m).is_empty() => {
            (Demosaic::for_kind(m), stored.resolve(m), String::new())
        }
        OpenMosaic::Known(_) => (vec![stored], stored, tr!("no demosaic for this mosaic")),
        OpenMosaic::NotMosaic => (vec![stored], stored, tr!("not a mosaic")),
        OpenMosaic::Unreadable => (vec![stored], stored, tr!("the raw could not be read")),
        OpenMosaic::Unknown => (vec![stored], stored, tr!("reading the raw")),
    }
}

/// The edit's choice as the menu leaves it: what the edit stores, which
/// only a pick from the menu changes (`demosaic-picked` in the window
/// sets it); opening a frame or moving another slider never rewrites a
/// choice the menu shows resolved.
pub(crate) fn read_demosaic(app: &App) -> Demosaic {
    Demosaic::from_name(app.get_demosaic_stored().as_str()).unwrap_or_default()
}

/// The highlight fill as the switch leaves it: off, none; on, the
/// version `base` names when it names one (a version this build lacks
/// among them, kept as it is), and otherwise this build's newest. The
/// switch is read whether or not the frame takes the fill, so a frame
/// that does not keeps what was laid on it.
pub(crate) fn read_highlight_fill(app: &App, base: &Edit) -> Option<String> {
    if !app.get_highlight_fill() {
        return None;
    }
    base.highlight_fill.clone().or_else(|| {
        greycard_edit::key::HIGHLIGHT_FILLS
            .last()
            .map(|v| v.to_string())
    })
}

/// The grain's Roughness as the panel holds it, over `base`'s: on the
/// slider's whole steps, as it shows them, so a drag to the pixel that
/// reads 50 is the default exactly (the grain as it was, no floor raised
/// in the file); but `base`'s own where the panel shows the same step,
/// so a value between steps (a hand-written preset's 0.123) is kept as
/// it is by a read that moved nothing, and opening and leaving a frame
/// records no step.
fn read_roughness(shown: f32, base: f32) -> f32 {
    let step = |r: f32| (r * 100.0).round() / 100.0;
    let shown = step(shown);
    if shown == step(base) { base } else { shown }
}

/// A slider's value as the panel holds it, over `base`'s, on the steps
/// it shows (`per` of them to one): `base`'s own where the panel shows
/// the same step, so opening a frame records nothing, else the step.
pub(crate) fn read_at(shown: f32, base: f32, per: f32) -> f32 {
    let step = |r: f32| (r * per).round() / per;
    let shown = step(shown);
    if shown == step(base) { base } else { shown }
}

/// The effects as the panel holds them, over `base`'s, each slider on
/// the steps it shows ([`read_at`]): a drag back to an Amount's zero is
/// no op to the bit, and a value at its default writes nothing.
fn read_effects(app: &App, base: &greycard_edit::Effects) -> greycard_edit::Effects {
    use greycard_edit::effects::{Bloom, Diffusion, Halation};
    // Amounts in hundredths, radii in tenths of a thousandth of the long
    // edge, thresholds in hundredths of a stop, the Hue in degrees.
    let (amount, radius, stops) = (100.0, 10_000.0, 100.0);
    let (b, h, d) = (&base.bloom, &base.halation, &base.diffusion);
    greycard_edit::Effects {
        bloom: Bloom {
            enabled: app.get_bloom_enabled(),
            amount: read_at(app.get_bloom_amount(), b.amount, amount),
            radius: read_at(app.get_bloom_radius(), b.radius, radius),
            threshold: read_at(app.get_bloom_threshold(), b.threshold, stops),
        },
        halation: Halation {
            enabled: app.get_halation_enabled(),
            amount: read_at(app.get_halation_amount(), h.amount, amount),
            radius: read_at(app.get_halation_radius(), h.radius, radius),
            threshold: read_at(app.get_halation_threshold(), h.threshold, stops),
            hue: read_at(app.get_halation_hue(), h.hue, 1.0),
        },
        diffusion: Diffusion {
            enabled: app.get_diffusion_enabled(),
            amount: read_at(app.get_diffusion_amount(), d.amount, amount),
            radius: read_at(app.get_diffusion_radius(), d.radius, radius),
        },
    }
}

/// The lens blur as the panel holds it, over `base`'s, each slider on
/// the hundredths it shows ([`read_at`]); the Focus Auto, or the
/// disparity one less how far the slider says, never below a hundredth.
fn read_lens_blur(app: &App, base: &greycard_edit::LensBlur) -> greycard_edit::LensBlur {
    let per = 100.0;
    let focus = if app.get_lens_blur_auto() {
        None
    } else {
        let far = base.focus.map_or(0.5, |q| 1.0 - q);
        let far = read_at(app.get_lens_blur_far(), far, per).clamp(0.0, 0.99);
        Some(match base.focus {
            Some(q) if (1.0 - q - far).abs() < 1e-6 => q,
            _ => 1.0 - far,
        })
    };
    greycard_edit::LensBlur {
        enabled: app.get_lens_blur_enabled(),
        amount: read_at(app.get_lens_blur_amount(), base.amount, per),
        focus,
        range: read_at(app.get_lens_blur_range(), base.range, per),
        boost: read_at(app.get_lens_blur_boost(), base.boost, per),
        shape: base.shape,
    }
}

pub(crate) fn read_edit(app: &App, base: &Edit, target: Option<usize>) -> Edit {
    let mut edit = base.clone();
    // A curve the panel holds in order that `base` has out of order,
    // and is otherwise the same, is `base`'s: no edit by itself.
    let mut look = read_look(app);
    let was = base.target_look(target);
    for channel in Channel::ALL {
        let read = std::mem::take(look.curves.channel_mut(channel));
        *look.curves.channel_mut(channel) =
            unless_unmoved(channel, read, was.curves.channel(channel));
    }
    edit.set_target_look(target, look);
    if let Some(a) = target.and_then(|i| edit.adjustments.get_mut(i)) {
        let has_shapes = !a.mask.components.is_empty();
        if let Some(brush) = &mut a.quick_brush {
            if has_shapes {
                brush.fresh = false;
            }
            brush.radius = app.get_brush_size().clamp(0.002, 0.5);
            brush.feather = app.get_brush_feather().clamp(0.0, 1.0);
            brush.opacity = app.get_brush_flow().clamp(0.0, 1.0);
            brush.op = greycard_edit::brush::Op::from_name(app.get_brush_op().as_str())
                .unwrap_or_default();
        }
        a.enabled = app.get_adjustment_enabled();
        a.mask.invert = app.get_mask_invert();
        a.mask.refine = app.get_mask_refine().clamp(0.0, 1.0);
        a.opacity = app.get_mask_opacity().clamp(0.0, 1.0);
        let name = app.get_adjustment_name();
        if !name.trim().is_empty() {
            a.name = name.trim().to_string();
        }
        let which = crate::panel::mask::chosen_row(app, &a.mask);
        if let Some(c) = which.and_then(|which| a.mask.components.get_mut(which)) {
            match &mut c.shape {
                Shape::Radial { feather, .. } => {
                    *feather = app.get_mask_feather().clamp(0.0, 1.0);
                }
                // Not held to the slider's range, which the slider and
                // the wheel keep themselves: one past it, from a file,
                // is no edit by being looked at. Moved to where the
                // slider shows 0 (under half its unit, a fiftieth), it
                // is exactly 0: a hair off it would be a curved
                // gradient, which an older build opens read-only.
                Shape::Linear { curvature, .. } => {
                    let moved = app.get_mask_curvature();
                    if moved != *curvature {
                        *curvature = if moved.abs() < 0.01 { 0.0 } else { moved };
                    }
                }
                Shape::Object { fine, .. }
                | Shape::Subject { fine }
                | Shape::Background { fine } => *fine = app.get_mask_fine(),
                _ => {}
            }
            crate::panel::mask::read_range(&mut c.shape, app);
        }
    }
    // Global only, like the vignette and the grain: a mask carries a
    // look and a picture is mono or it is not.
    edit.bw = greycard_edit::BlackWhite {
        enabled: app.get_bw_enabled(),
        weights: band_values(app.get_bw_weights()),
        strength: app
            .get_bw_strength()
            .clamp(0.0, greycard_edit::bw::STRENGTH_MAX),
    };
    // Global only, like the black and white: a picture is a negative
    // or it is not.
    let film_type = NegativeKind::from_name(app.get_negative_film_type().as_str())
        .unwrap_or(NegativeKind::ColorNegative);
    let black = app
        .get_negative_black()
        .clamp(0.0, greycard_edit::negative::DENSITY_CEILING);
    // White stands above Black, whatever the sliders were left at.
    let white = app.get_negative_white().clamp(
        (black + 0.05).min(greycard_edit::negative::DENSITY_CEILING),
        greycard_edit::negative::DENSITY_CEILING,
    );
    // The panel shows one black and one white point, channel 0's.
    // While the sliders stand where they were shown, the stored
    // points stand too: an unlinked or per-channel edit, from a
    // preset part or a sidecar, is not rewritten by an unrelated
    // panel read. Moving a slider makes the points shared.
    let points_stand =
        (black - base.negative.black[0].clamp(0.0, greycard_edit::negative::DENSITY_CEILING)).abs()
            < 1e-6
            && (white
                - base.negative.white[0].clamp(
                    (black + 0.05).min(greycard_edit::negative::DENSITY_CEILING),
                    greycard_edit::negative::DENSITY_CEILING,
                ))
            .abs()
                < 1e-6;
    edit.negative = Negative {
        enabled: app.get_negative_enabled(),
        film_type,
        base: [
            app.get_negative_base_r(),
            app.get_negative_base_g(),
            app.get_negative_base_b(),
        ],
        base_source: match app.get_negative_base_source().as_str() {
            "sampled" => BaseSource::Sampled,
            "manual" => BaseSource::Manual,
            _ => BaseSource::Fallback,
        },
        exposure: app.get_negative_exposure(),
        balance: [
            app.get_negative_balance_r(),
            app.get_negative_balance_g(),
            app.get_negative_balance_b(),
        ],
        black: if points_stand {
            base.negative.black
        } else {
            [black; 3]
        },
        white: if points_stand {
            base.negative.white
        } else {
            [white; 3]
        },
        auto_black_white: app.get_negative_auto_black_white(),
        black_white_linked: if points_stand {
            base.negative.black_white_linked
        } else {
            true
        },
    };
    // The swatch shows what the conversion subtracts, refreshed on
    // every read, so a base typed by hand shows at once instead of
    // waiting for the next frame.
    app.set_negative_base_color(negative_base_swatch(edit.negative.effective_base()));
    // A picture's sliders are an offset, a raw's a light: the kind is
    // the open file's, by its name (`show_edit` sets it), never what the
    // last decode said, which is the last frame's until this one's
    // lands. A white of the other kind (a light on a picture, an offset
    // on a raw), shown as As shot, is left as it was while As shot is
    // on, so opening such a frame writes nothing.
    let picture = app.get_picture_open();
    let foreign = matches!(
        (picture, &base.white_balance),
        (true, WhiteBalance::Custom { .. }) | (false, WhiteBalance::Offset { .. })
    );
    edit.white_balance = if foreign && app.get_as_shot() {
        base.white_balance.clone()
    } else {
        panel_white(
            (app.get_as_shot(), app.get_temperature(), app.get_tint()),
            picture,
        )
    };
    edit.noise.enabled = app.get_noise_enabled();
    edit.noise.profiled = app.get_denoise();
    edit.noise.strength = app.get_denoise_strength();
    edit.noise.learned = Learned::from_name(app.get_denoise_learned().as_str()).unwrap_or_default();
    edit.noise.learned_strength = app.get_denoise_learned_strength();
    edit.noise.learned_chroma_strength = app.get_denoise_learned_chroma_strength();
    edit.lens = greycard_edit::Lens {
        enabled: app.get_lens_enabled(),
        profile: app.get_lens_profile_on(),
        chosen: greycard_edit::LensChoice::from_key(app.get_lens_choice().as_str()),
        distortion: app.get_lens_distortion(),
        chromatic_aberration: app.get_lens_ca(),
        vignetting: app.get_lens_vignetting(),
        manual: app.get_lens_manual(),
        ca_red: app.get_lens_ca_red(),
        ca_blue: app.get_lens_ca_blue(),
        ca_mode: greycard_edit::LensMode::from_key(app.get_lens_ca_mode().as_str()),
        auto_scale: app.get_lens_auto_scale(),
        scale: app.get_lens_scale(),
        defringe: app.get_lens_defringe(),
        defringe_radius: app.get_lens_defringe_radius(),
        defringe_threshold: app.get_lens_defringe_threshold(),
        defringe_purple_center: app.get_lens_defringe_purple_center(),
        defringe_purple_width: app.get_lens_defringe_purple_width(),
        defringe_purple_amount: app.get_lens_defringe_purple_amount(),
        defringe_green_center: app.get_lens_defringe_green_center(),
        defringe_green_width: app.get_lens_defringe_green_width(),
        defringe_green_amount: app.get_lens_defringe_green_amount(),
    };
    edit.geometry = read_geometry(app);
    // A starting aspect held on the panel is not the edit's yet: until
    // the user acts on the crop, the edit keeps its own.
    if app.get_aspect_held() {
        edit.geometry.aspect = base.geometry.aspect;
        edit.geometry.portrait = base.geometry.portrait;
    }
    edit.vignette = Vignette {
        enabled: app.get_vignette_enabled(),
        amount: app.get_vignette_amount(),
        midpoint: app.get_vignette_midpoint(),
        feather: app.get_vignette_feather(),
        roundness: app.get_vignette_roundness(),
        place: greycard_edit::vignette::Place::from_name(app.get_vignette_place().as_str())
            .unwrap_or_default(),
        center: [app.get_vignette_center_x(), app.get_vignette_center_y()],
    };
    edit.grain = Grain {
        enabled: app.get_grain_enabled(),
        amount: app.get_grain_amount(),
        size: app.get_grain_size(),
        roughness: read_roughness(app.get_grain_roughness(), base.grain.roughness),
        kind: greycard_edit::grain::Kind::from_name(app.get_grain_kind().as_str())
            .unwrap_or_default(),
    };
    edit.effects = read_effects(app, &base.effects);
    edit.lens_blur = read_lens_blur(app, &base.lens_blur);
    edit.film = crate::panel::film::read(app, &base.film);
    edit.output_sharpen = greycard_edit::OutputSharpen {
        enabled: app.get_output_sharpen_enabled(),
        amount: app.get_output_sharpen_amount(),
        radius: app.get_output_sharpen_radius(),
        threshold: app.get_output_sharpen_threshold(),
    };
    edit.detail = greycard_edit::Detail {
        enabled: app.get_detail_enabled(),
        texture: app.get_detail_texture(),
        clarity: app.get_detail_clarity(),
        structure: app.get_detail_structure(),
        dehaze: app.get_detail_dehaze(),
        // A mask's alone: the picture's sharpens are their own sections.
        sharpen: 0.0,
        output_sharpen: 0.0,
        output_sharpen_radius: None,
        output_sharpen_threshold: None,
    };
    edit.sharpen.enabled = app.get_sharpen();
    edit.sharpen.auto_radius = app.get_sharpen_auto_radius();
    edit.sharpen.radius = app.get_sharpen_radius();
    edit.sharpen.iterations = app.get_sharpen_iterations().round().max(1.0) as u32;
    edit.sharpen.auto_threshold = app.get_sharpen_auto_threshold();
    edit.sharpen.threshold = app.get_sharpen_threshold();
    edit.demosaic = read_demosaic(app);
    edit.hot_pixels =
        greycard_edit::HotPixels::from_name(app.get_hot_pixels().as_str()).unwrap_or_default();
    edit.highlight_fill = read_highlight_fill(app, base);
    // Global, as the black and white is: the curve under every look.
    edit.display_curve = greycard_edit::DisplayCurve::from_name(app.get_display_curve().as_str())
        .unwrap_or_default();
    let was_embedded = edit.camera.profile.is_embedded();
    edit.camera
        .choose(greycard_edit::camera::ProfileChoice::from_name(
            app.get_camera_profile().as_str(),
        ));
    // Off on the file's own profile, as the edit keeps it, and on a
    // profile with no curve, where the switch is not shown.
    edit.camera.tone_curve = app.get_camera_tone_curve()
        && app.get_camera_profile_has_curve()
        && !edit.camera.profile.is_embedded();
    // On the file's own profile, shown: when the frame carries a full
    // own render (gain table map + tone curve), the switch controls
    // `edit.own_render` (written only where it moved, so an edit that
    // never had the render keeps none). On a DNG with a curve alone,
    // the switch controls `edit.own_tone_curve`.
    if was_embedded && edit.camera.profile.is_embedded() && app.get_camera_profile_has_curve() {
        let on = app.get_camera_tone_curve();
        if app.get_camera_profile_own_render() || base.own_render.is_some() {
            if on != edit.wants_own_render() {
                edit.own_render = Some(on);
            }
        } else {
            edit.own_tone_curve = on;
        }
    }
    edit.look_lut.enabled = app.get_look_enabled();
    edit.look_lut.lut = greycard_edit::look::LutChoice::from_name(app.get_look_name().as_str());
    edit.look_lut.strength = app.get_look_strength().clamp(0.0, 1.0);
    edit.retouch.enabled = app.get_retouch_enabled();
    edit
}

/// The adjustments' names on the panel's list, Global first.
pub(crate) fn show_names(edit: &Edit, app: &App) {
    // The adjustments list: the whole-picture row above the masks
    let mut names = vec![slint::SharedString::from(tr!("Global"))];
    names.extend(
        edit.adjustments
            .iter()
            .map(|a| slint::SharedString::from(a.name.as_str())),
    );
    app.set_adjustment_names(ModelRc::new(VecModel::from(names)));
}

/// The global white balance on the panel, read as the open file's kind
/// by its name. Called from `show_edit`, and again once the frame
/// chosen is the open one (`st.current`), which an open sets after it
/// shows the frame's edit.
pub(crate) fn show_white(st: &State, edit: &Edit, app: &App) {
    // The open file's kind, by its name: what `read_edit` reads the
    // sliders as.
    let picture = crate::panel::color::open_is_picture(st);
    app.set_picture_open(picture);
    app.set_monochrome_open(crate::panel::color::open_is_monochrome(st));
    // A white of the other kind develops as none, so it shows as As shot:
    // a kelvin light on a picture (a paste from before a picture had a
    // white balance of its own), an offset on a raw (a hand edit).
    let foreign = matches!(
        (picture, &edit.white_balance),
        (true, WhiteBalance::Custom { .. }) | (false, WhiteBalance::Offset { .. })
    );
    if foreign {
        said_foreign_white(st, &edit.white_balance);
    }
    // A picture's As shot is the offset of none, known before its decode.
    let camera = st.develop.as_shot_white.or(picture.then_some((0.0, 0.0)));
    match edit.white_balance {
        _ if foreign => {
            app.set_as_shot(true);
            if let Some((temperature, tint)) = camera {
                app.set_temperature(temperature);
                app.set_tint(tint);
            }
        }
        // The sliders show the camera's white under As shot, once the
        // decode has read it; until then they wait for it.
        WhiteBalance::AsShot => {
            app.set_as_shot(true);
            if let Some((temperature, tint)) = camera {
                app.set_temperature(temperature);
                app.set_tint(tint);
            }
        }
        // A picture's offset, mired and Duv on the same sliders.
        WhiteBalance::Custom { temperature, tint }
        | WhiteBalance::Offset {
            mired: temperature,
            tint,
        } => {
            app.set_as_shot(false);
            app.set_temperature(temperature as f32);
            app.set_tint(tint as f32);
        }
    }
}

/// A mask's own white balance on the panel: on, or switched off with
/// its light kept, the sliders show that light; off with none kept,
/// they keep what they last said, and turning it on starts them at the
/// global's (`local-wb-toggled`). Held to the sliders' range, as the
/// finish reads it. Follow global on, they show the offset from the
/// global's.
pub(crate) fn show_local_white(white: LocalWhite, app: &App) {
    let white = white.clamped();
    match white {
        LocalWhite::Absolute { temperature, tint }
        | LocalWhite::Kept { temperature, tint }
        | LocalWhite::Relative {
            mired: temperature,
            tint,
        }
        | LocalWhite::KeptRelative {
            mired: temperature,
            tint,
        } => {
            app.set_local_wb_on(matches!(
                white,
                LocalWhite::Absolute { .. } | LocalWhite::Relative { .. }
            ));
            app.set_local_wb_kept(true);
            app.set_local_wb_relative(white.is_relative());
            app.set_local_temperature(temperature as f32);
            app.set_local_tint(tint as f32);
        }
        LocalWhite::Off => {
            app.set_local_wb_on(false);
            app.set_local_wb_kept(false);
            app.set_local_wb_relative(false);
        }
    }
}

thread_local! {
    /// The file whose white of the other kind was last said in the log,
    /// so a frame shown again and again says it once.
    static SAID_FOREIGN: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The film base as a swatch: the base in linear working space,
/// encoded to sRGB for the panel.
pub(crate) fn negative_base_swatch(base: [f32; 3]) -> slint::Color {
    let encode = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (s.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    slint::Color::from_rgb_u8(encode(base[0]), encode(base[1]), encode(base[2]))
}

/// Says once per file that its white balance is of the other kind and
/// shows as As shot.
fn said_foreign_white(st: &State, wb: &WhiteBalance) {
    let Some(path) = st.current.and_then(|c| st.path_at(c)) else {
        return;
    };
    SAID_FOREIGN.with(|said| {
        let mut said = said.borrow_mut();
        if said.as_deref() != Some(path.as_path()) {
            tracing::info!(
                "{}: its white balance {wb:?} is not one this kind of file takes; shown and developed as As shot",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            *said = Some(path.to_path_buf());
        }
    });
}

/// Put an edit on the panel, its look that of `target`. As-shot
/// temperature and tint arrive with the frame and are filled in then.
pub(crate) fn show_edit(st: &State, edit: &Edit, app: &App, target: Option<usize>) {
    // Another edit on the panel, or another target: no wheel in hand.
    app.set_wheel_hand(-1);
    let look = edit.target_look(target);
    app.set_light_enabled(look.light.enabled);
    app.set_exposure(look.light.exposure);
    app.set_contrast(look.light.tone.contrast);
    app.set_highlights(look.light.tone.highlights);
    app.set_midtones(look.light.tone.midtones);
    app.set_shadows(look.light.tone.shadows);
    app.set_whites(look.light.tone.whites);
    app.set_blacks(look.light.tone.blacks);
    // The adjustments' list, and the target's own controls.
    show_names(edit, app);
    show_patches(st, edit, app);
    let target = target.filter(|&i| i < edit.adjustments.len());
    app.set_target(target.map(|i| i as i32 + 1).unwrap_or(0));
    // A chosen adjustment is edited on the Masks tab.
    if target.is_some() {
        app.set_panel_tab("Masks".into());
    }
    app.set_adjustment_on(ModelRc::new(VecModel::from(
        edit.adjustments
            .iter()
            .map(|a| a.enabled)
            .collect::<Vec<_>>(),
    )));
    if let Some((i, a)) = target.map(|i| (i, &edit.adjustments[i])) {
        app.set_adjustment_enabled(a.enabled);
        app.set_mask_invert(a.mask.invert);
        app.set_mask_refine(a.mask.refine);
        app.set_mask_opacity(a.strength());
        app.set_adjustment_name(a.name.as_str().into());
        app.set_target_name(heading_name(&a.name, i).into());
        app.set_component_names(component_names(&a.mask));
        app.set_component_on(component_on(&a.mask));
        app.set_shape_invert(component_invert(&a.mask));
        show_component(&a.mask, app);
    } else {
        app.set_target_name("".into());
        app.set_has_feather(false);
    }
    show_white(st, edit, app);
    app.set_noise_enabled(edit.noise.enabled);
    app.set_denoise(edit.noise.profiled);
    app.set_denoise_strength(edit.noise.strength);
    app.set_denoise_learned(edit.noise.learned.name().into());
    app.set_denoise_learned_strength(edit.noise.learned_strength);
    app.set_denoise_learned_chroma_strength(edit.noise.learned_chroma_strength);
    app.set_curves_enabled(look.curves.enabled);
    set_panel_parametric(app, &look.curves.parametric);
    // The selected point outlives a showing of the same curve, not an
    // undo or another frame that changes it.
    let shown = curve_points(app, current_channel(app));
    for channel in Channel::ALL {
        set_curve_points(app, channel, look.curves.channel(channel));
    }
    if curve_points(app, current_channel(app)) != shown {
        select_point(app, None);
    }
    // The histogram behind is the last one read, from the state in
    // hand: every caller holds it borrowed, so a second borrow through
    // the thread's handle would find nothing and draw the editor bare
    // until the next analysis, which a switch of target alone does
    // not bring.
    app.set_curve_image(draw_curve(
        app,
        crate::panel::curve::backdrop(app, &st.develop),
    ));
    app.set_lens_enabled(edit.lens.enabled);
    app.set_lens_profile_on(edit.lens.profile);
    crate::panel::assets::show_lens(
        &st.develop.lens,
        &st.develop.lens_options,
        &edit.lens.chosen,
        app,
    );
    app.set_lens_distortion(edit.lens.distortion);
    app.set_lens_ca(edit.lens.chromatic_aberration);
    app.set_lens_vignetting(edit.lens.vignetting);
    app.set_lens_manual(edit.lens.manual);
    app.set_lens_ca_red(edit.lens.ca_red);
    app.set_lens_ca_blue(edit.lens.ca_blue);
    app.set_lens_ca_mode(greycard_edit::LensMode::key(edit.lens.ca_mode).into());
    app.set_lens_auto_scale(edit.lens.auto_scale);
    app.set_lens_scale(edit.lens.scale);
    app.set_lens_defringe(edit.lens.defringe);
    app.set_lens_defringe_radius(edit.lens.defringe_radius);
    app.set_lens_defringe_threshold(edit.lens.defringe_threshold);
    app.set_lens_defringe_purple_center(edit.lens.defringe_purple_center);
    app.set_lens_defringe_purple_width(edit.lens.defringe_purple_width);
    app.set_lens_defringe_purple_amount(edit.lens.defringe_purple_amount);
    app.set_lens_defringe_green_center(edit.lens.defringe_green_center);
    app.set_lens_defringe_green_width(edit.lens.defringe_green_width);
    app.set_lens_defringe_green_amount(edit.lens.defringe_green_amount);
    show_geometry(&edit.geometry, app);
    app.set_vignette_enabled(edit.vignette.enabled);
    app.set_vignette_amount(edit.vignette.amount);
    app.set_vignette_midpoint(edit.vignette.midpoint);
    app.set_vignette_feather(edit.vignette.feather);
    app.set_vignette_roundness(edit.vignette.roundness);
    app.set_vignette_place(edit.vignette.place.name().into());
    app.set_vignette_center_x(edit.vignette.center[0]);
    app.set_vignette_center_y(edit.vignette.center[1]);
    app.set_grain_enabled(edit.grain.enabled);
    app.set_grain_amount(edit.grain.amount);
    app.set_grain_size(edit.grain.size);
    app.set_grain_roughness(edit.grain.roughness);
    app.set_grain_kind(edit.grain.kind.name().into());
    let fx = &edit.effects;
    app.set_bloom_enabled(fx.bloom.enabled);
    app.set_halation_enabled(fx.halation.enabled);
    app.set_diffusion_enabled(fx.diffusion.enabled);
    app.set_bloom_amount(fx.bloom.amount);
    app.set_bloom_radius(fx.bloom.radius);
    app.set_bloom_threshold(fx.bloom.threshold);
    app.set_halation_amount(fx.halation.amount);
    app.set_halation_radius(fx.halation.radius);
    app.set_halation_threshold(fx.halation.threshold);
    app.set_halation_hue(fx.halation.hue);
    app.set_diffusion_amount(fx.diffusion.amount);
    app.set_diffusion_radius(fx.diffusion.radius);
    let lb = &edit.lens_blur;
    app.set_lens_blur_enabled(lb.enabled);
    app.set_lens_blur_amount(lb.amount);
    app.set_lens_blur_auto(lb.focus.is_none());
    if let Some(q) = lb.focus {
        app.set_lens_blur_far(1.0 - q);
    }
    app.set_lens_blur_range(lb.range);
    app.set_lens_blur_boost(lb.boost);
    crate::panel::film::show(app, &edit.film);
    app.set_output_sharpen_enabled(edit.output_sharpen.enabled);
    app.set_output_sharpen_amount(edit.output_sharpen.amount);
    app.set_output_sharpen_radius(edit.output_sharpen.radius);
    app.set_output_sharpen_threshold(edit.output_sharpen.threshold);
    app.set_mixer_enabled(look.mixer.enabled);
    app.set_mixer_hues(band_model(&look.mixer.hue));
    app.set_mixer_saturations(band_model(&look.mixer.saturation));
    app.set_mixer_luminances(band_model(&look.mixer.luminance));
    show_mixer_band(app);
    app.set_color_enabled(look.color.enabled);
    app.set_saturation(look.color.saturation);
    app.set_vibrance(look.color.vibrance);
    app.set_bw_enabled(edit.bw.enabled);
    app.set_bw_weights(band_model(&edit.bw.weights));
    app.set_bw_strength(edit.bw.strength);
    show_bw_band(app);
    app.set_negative_enabled(edit.negative.enabled);
    app.set_negative_film_type(edit.negative.film_type.serialized().into());
    app.set_negative_base_r(edit.negative.base[0]);
    app.set_negative_base_g(edit.negative.base[1]);
    app.set_negative_base_b(edit.negative.base[2]);
    app.set_negative_base_source(edit.negative.base_source.name().into());
    app.set_negative_base_color(negative_base_swatch(edit.negative.effective_base()));
    app.set_negative_exposure(edit.negative.exposure);
    app.set_negative_balance_r(edit.negative.balance[0]);
    app.set_negative_balance_g(edit.negative.balance[1]);
    app.set_negative_balance_b(edit.negative.balance[2]);
    // One pair shared across the channels: the first, which is the
    // pair the panel edits.
    app.set_negative_black(edit.negative.black[0]);
    app.set_negative_white(edit.negative.white[0]);
    app.set_negative_auto_black_white(edit.negative.auto_black_white);
    show_grading(app, &look.grading);
    app.set_tint_enabled(look.tint.enabled);
    app.set_tint_hue(look.tint.hue);
    app.set_tint_amount(look.tint.amount);
    show_tint(app);
    show_local_white(look.white_balance, app);
    // A mask's own Detail; the global look's is the default, never
    // shown, since its section is on the Masks tab alone.
    app.set_local_detail_enabled(look.detail.enabled);
    app.set_local_texture(look.detail.texture);
    app.set_local_clarity(look.detail.clarity);
    app.set_local_structure(look.detail.structure);
    app.set_local_sharpen(look.detail.sharpen);
    app.set_local_output_sharpen(look.detail.output_sharpen);
    // Its own Radius and Threshold, or the picture's shown in their
    // place until moved.
    let own = (
        look.detail.output_sharpen_radius,
        look.detail.output_sharpen_threshold,
    );
    app.set_local_output_sharpen_radius_own(own.0.is_some());
    app.set_local_output_sharpen_radius(own.0.unwrap_or(edit.output_sharpen.radius));
    app.set_local_output_sharpen_threshold_own(own.1.is_some());
    app.set_local_output_sharpen_threshold(own.1.unwrap_or(edit.output_sharpen.threshold));
    app.set_local_dehaze(look.detail.dehaze);
    // And its own Grain, the global look's never shown.
    app.set_local_grain_enabled(look.grain.enabled);
    app.set_local_grain_amount(look.grain.amount);
    app.set_detail_enabled(edit.detail.enabled);
    app.set_detail_texture(edit.detail.texture);
    app.set_detail_clarity(edit.detail.clarity);
    app.set_detail_structure(edit.detail.structure);
    app.set_detail_dehaze(edit.detail.dehaze);
    app.set_sharpen(edit.sharpen.enabled);
    app.set_sharpen_auto_radius(edit.sharpen.auto_radius);
    app.set_sharpen_radius(edit.sharpen.radius);
    app.set_sharpen_iterations(edit.sharpen.iterations as f32);
    app.set_sharpen_auto_threshold(edit.sharpen.auto_threshold);
    app.set_sharpen_threshold(edit.sharpen.threshold);
    show_demosaic(st.open_mosaic(), edit.demosaic, app);
    app.set_hot_pixels(edit.hot_pixels.name().into());
    app.set_highlight_fill(edit.highlight_fill.is_some());
    app.set_display_curve(edit.display_curve.name().into());
    // The list and its warning follow the choice, so an undo or a
    // preset that brings another camera's profile says so at once.
    show_profiles(st, &edit.camera, app);
    app.set_camera_tone_curve(crate::panel::assets::tone_switch(edit));
    // The list, its note and the strength follow the choice, so an
    // undo or a preset that brings a look says so at once.
    show_looks(st, &edit.look_lut, app);
    app.set_retouch_enabled(edit.retouch.enabled);
    // "Use this person on all" only while the shape still has them,
    // under the mask it is in.
    crate::panel::parts_all::shown(st, edit, app);
    // The look as the panel now holds it, the baseline for the next
    // change (see `mask::look_edited`).
    *st.develop.look_seen.borrow_mut() = Some(read_look(app));
    crate::panel::curve::dropper_over(st, app, edit, target);
    // The headers' resets, by this edit against the frame's Original.
    crate::panel::section_reset::show_section_resets(st, app, edit, target);
}

/// The panel's sections that fold, by the names the settings keep
/// them under, with the panel's property for each.
pub(crate) type Fold = (&'static str, fn(&App) -> bool, fn(&App, bool));

pub(crate) const FOLDS: &[Fold] = &[
    ("roots", App::get_collapsed_roots, App::set_collapsed_roots),
    (
        "collections",
        App::get_collapsed_collections,
        App::set_collapsed_collections,
    ),
    ("folders-library", folders_library, set_folders_library),
    ("folders-loupe", folders_loupe, set_folders_loupe),
    (
        "navigator",
        App::get_collapsed_navigator,
        App::set_collapsed_navigator,
    ),
    ("view", App::get_collapsed_view, App::set_collapsed_view),
    (
        "metadata",
        App::get_collapsed_metadata,
        App::set_collapsed_metadata,
    ),
    (
        "snapshots",
        App::get_collapsed_snapshots,
        App::set_collapsed_snapshots,
    ),
    (
        "history",
        App::get_collapsed_history,
        App::set_collapsed_history,
    ),
    (
        "adjustments",
        App::get_collapsed_adjustments,
        App::set_collapsed_adjustments,
    ),
    ("mask", App::get_collapsed_mask, App::set_collapsed_mask),
    (
        "white-balance",
        App::get_collapsed_wb,
        App::set_collapsed_wb,
    ),
    ("light", App::get_collapsed_light, App::set_collapsed_light),
    ("color", App::get_collapsed_color, App::set_collapsed_color),
    (
        "curves",
        App::get_collapsed_curves,
        App::set_collapsed_curves,
    ),
    ("mixer", App::get_collapsed_mixer, App::set_collapsed_mixer),
    (
        "black-and-white",
        App::get_collapsed_bw,
        App::set_collapsed_bw,
    ),
    (
        "negative",
        App::get_collapsed_negative,
        App::set_collapsed_negative,
    ),
    (
        "grading",
        App::get_collapsed_grading,
        App::set_collapsed_grading,
    ),
    ("tint", App::get_collapsed_tint, App::set_collapsed_tint),
    ("noise", App::get_collapsed_noise, App::set_collapsed_noise),
    ("lens", App::get_collapsed_lens, App::set_collapsed_lens),
    (
        "detail",
        App::get_collapsed_detail,
        App::set_collapsed_detail,
    ),
    (
        "sharpen",
        App::get_collapsed_sharpen,
        App::set_collapsed_sharpen,
    ),
    (
        "output-sharpen",
        App::get_collapsed_output_sharpen,
        App::set_collapsed_output_sharpen,
    ),
    (
        "vignette",
        App::get_collapsed_vignette,
        App::set_collapsed_vignette,
    ),
    ("grain", App::get_collapsed_grain, App::set_collapsed_grain),
    ("bloom", App::get_collapsed_bloom, App::set_collapsed_bloom),
    (
        "halation",
        App::get_collapsed_halation,
        App::set_collapsed_halation,
    ),
    (
        "diffusion",
        App::get_collapsed_diffusion,
        App::set_collapsed_diffusion,
    ),
    (
        "lens-blur",
        App::get_collapsed_lens_blur,
        App::set_collapsed_lens_blur,
    ),
    ("film", App::get_collapsed_film, App::set_collapsed_film),
    ("proof", App::get_collapsed_proof, App::set_collapsed_proof),
    (
        "monitor",
        App::get_collapsed_monitor,
        App::set_collapsed_monitor,
    ),
    ("crop", App::get_collapsed_crop, App::set_collapsed_crop),
    (
        "rotate",
        App::get_collapsed_rotate,
        App::set_collapsed_rotate,
    ),
    (
        "perspective",
        App::get_collapsed_perspective,
        App::set_collapsed_perspective,
    ),
    (
        "demosaic",
        App::get_collapsed_demosaic,
        App::set_collapsed_demosaic,
    ),
    (
        "camera",
        App::get_collapsed_camera,
        App::set_collapsed_camera,
    ),
    ("look", App::get_collapsed_look, App::set_collapsed_look),
    (
        "retouch",
        App::get_collapsed_retouch,
        App::set_collapsed_retouch,
    ),
    (
        "presets",
        App::get_collapsed_presets,
        App::set_collapsed_presets,
    ),
];

/// FOLDERS keeps a fold for each view: the section's own is the
/// view's it was last swapped to (on screen once `changed grid-open`
/// has run), and the other view's waits in its own property.
fn folders_library(app: &App) -> bool {
    if app.get_collapsed_folders_is_library() {
        app.get_collapsed_folders()
    } else {
        app.get_collapsed_folders_library()
    }
}

fn set_folders_library(app: &App, folded: bool) {
    app.set_collapsed_folders_library(folded);
    if app.get_collapsed_folders_is_library() {
        app.set_collapsed_folders(folded);
    }
}

fn folders_loupe(app: &App) -> bool {
    if app.get_collapsed_folders_is_library() {
        app.get_collapsed_folders_loupe()
    } else {
        app.get_collapsed_folders()
    }
}

fn set_folders_loupe(app: &App, folded: bool) {
    app.set_collapsed_folders_loupe(folded);
    if !app.get_collapsed_folders_is_library() {
        app.set_collapsed_folders(folded);
    }
}

/// Sections that became several, by their old names: a settings file
/// that folded one, and none of what it became, folds them all. The
/// Crop tab's one GEOMETRY became three; FOLDERS's one fold became one
/// for each view; EFFECTS became BLOOM, HALATION, and DIFFUSION.
pub(crate) const WAS: &[(&str, &[&str])] = &[
    ("geometry", &["crop", "rotate", "perspective"]),
    ("folders", &["folders-library", "folders-loupe"]),
    ("effects", &["bloom", "halation", "diffusion"]),
];

/// Sections that start folded, before any choice is remembered:
/// the Negative section, whose body is tall and whose frames are
/// the exception. Opening one is remembered in `unfolded`, so the
/// choice sticks.
pub(crate) const FOLDED_BY_DEFAULT: &[&str] = &["negative"];

/// Fold the sections the last run left folded, and the ones that
/// start folded unless the last run opened them.
pub(crate) fn show_folds(app: &App, collapsed: &[String], unfolded: &[String]) {
    let has = |name: &str| collapsed.iter().any(|c| c == name);
    let legacy = |name: &str| {
        WAS.iter()
            .any(|(was, now)| now.contains(&name) && has(was) && !now.iter().any(|n| has(n)))
    };
    for (name, _, set) in FOLDS {
        let by_default = FOLDED_BY_DEFAULT.contains(name) && !unfolded.iter().any(|u| u == name);
        set(app, has(name) || legacy(name) || by_default);
    }
}

/// The sections that start folded and stand open now: what the
/// settings keep so opening one sticks.
pub(crate) fn read_unfolded(app: &App) -> Vec<String> {
    FOLDS
        .iter()
        .filter(|(name, get, _)| FOLDED_BY_DEFAULT.contains(name) && !get(app))
        .map(|(name, _, _)| name.to_string())
        .collect()
}

/// The sections folded now, by name.
pub(crate) fn read_folds(app: &App) -> Vec<String> {
    FOLDS
        .iter()
        .filter(|(_, get, _)| get(app))
        .map(|(name, _, _)| name.to_string())
        .collect()
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    // Try again on a card the learned denoiser lost: this card's record
    // taken off, the tiers back in this process, and the frame
    // developed again, as a change on the panel is. A loss after it is
    // put on record again as any is.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_retry_learned(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let root = state
                .borrow()
                .develop
                .store
                .as_ref()
                .map(|s| s.root().to_path_buf());
            crate::ai::forget_learned_off_card(root.as_deref());
            crate::panel::deliver::show_learned_unavailable(&app);
            app.invoke_develop_changed();
        });
    }
    // A change the engine must see: the viewport previews what it can
    // at once, and the develop follows a held slider or a section's
    // switch, or waits until the controls rest.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_develop_changed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            // A custom white on the panel: As shot's switch, if it went
            // off, has given back what it had; a slider, Auto, or the
            // dropper chose a new one. Either way nothing is left to
            // give back.
            if !app.get_as_shot() {
                crate::panel::color::forget_before_as_shot(&mut st);
            }
            // A develop control reached in culling is the way out of
            // it: the frame develops, with that control as set.
            if st.culling.cull.is_some() {
                // The open leaving cull sends is the dropper's
                // develop already; its send-now does not leak into
                // the next ordinary change.
                st.develop.send_now = false;
                let with = control_over_frame(&mut st, &app);
                leave_cull(&mut st, &app, &worker, with);
                return;
            }
            crate::panel::cull::leave_developed(&mut st, &app);
            // A move that puts the Original away has the edit to develop
            // again whether or not it changed it.
            let held = app.global::<crate::SliderHold>().get_held() && !st.develop.original.on;
            crate::panel::original::off(&mut st, &app, true);
            let edit = read_edit(&app, &st.develop.edit, st.develop.target);
            let was = std::mem::replace(&mut st.develop.edit, edit);
            let shown = if only_the_white(&was, &st.develop.edit) {
                Shown::Next
            } else if held && was == st.develop.edit {
                Shown::Never
            } else {
                Shown::After(st.develop.generation)
            };
            moving(&worker, shown);
            // Another lens picked: the line under the picker names it.
            if st.develop.edit.lens.chosen != was.lens.chosen {
                let d = &st.develop;
                crate::panel::assets::show_lens(
                    &d.lens,
                    &d.lens_options,
                    &d.edit.lens.chosen,
                    &app,
                );
            }
            // Another film stock or paper picked: the buttons name it
            // and a slide stands its paper down at once.
            if st.develop.edit.film.negative != was.film.negative
                || st.develop.edit.film.paper != was.film.paper
            {
                crate::panel::film::show_stocks(&app, &st.develop.edit.film);
            }
            app.window().request_redraw();
            schedule_save(&mut st, app.as_weak());
            // A dropper in hand reads the develop its own edit asks
            // for: that develop goes at once, not after the sliders'
            // rest, so a pick a moment later does not read the
            // picture on screen. The timer is stopped first, so a
            // slider's develop still waiting on it does not go
            // again behind this one; its change rides in this
            // develop, the panel read above.
            let send_now = std::mem::take(&mut st.develop.send_now);
            // A section's switch goes at once too, unless a develop is
            // in flight.
            let switched = !in_flight(&st) && only_a_switch(&was, &st.develop.edit);
            if send_now || switched {
                st.develop.debounce.stop();
                send_develop(&mut st, &app, &worker);
            } else if !held || !develop_held(&mut st, &app, &worker, &was) {
                develop_at_rest(&mut st, state.clone(), worker.clone(), app.as_weak());
            } else if was != st.develop.edit {
                print_at_a_pause(&mut st, state.clone(), worker.clone(), app.as_weak());
            }
        });
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fill_open_tests;
#[cfg(test)]
mod fill_tests;
