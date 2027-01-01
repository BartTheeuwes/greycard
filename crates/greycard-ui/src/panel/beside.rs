//! Before and after beside each other (issue 339): the open frame's
//! Original drawn next to its edit in Develop, side by side or split by
//! a divider the user drags, both at one zoom and one pan.
//!
//! The Original is the backslash's (`original`): the frame's start
//! under the edit's geometry, its picture developed once a frame, turn,
//! and lens drawing and kept there, whichever key asked for it first,
//! and let go by the backslash's rules. What is this view's own is
//! showing it beside the edit rather than in its place: a second
//! renderer, a sibling of the viewport's, that the kept picture goes up
//! on; asking for the develop without cancelling the edit's, once the
//! edit's own is all in, under a generation of its own ([`GENERATIONS`])
//! so it neither waits on nor stales the edit's; and each frame drawing
//! the Original through the edit's own view with the Original's look in
//! place of the edit's, so the zoom, the pan, the crop, and the canvas
//! cannot drift apart. The viewport draws the crop, the turn, and the
//! straighten itself, and only the lens's drawing is in the develop.
//!
//! While the Original is on its way the edit's status line says
//! "Original" and runs its bar, as for the backslash; the view shows
//! once it is drawn. The window lays the two out (`app.slint`): side by
//! side, the viewport takes the right half and the Original the left, at
//! the same size; split, the Original is drawn over the viewport left of
//! the divider. Everything else the viewport draws over the picture
//! stays the edit's. The view is kept across frames and not across runs.

use std::rc::Rc;

use greycard_core::color::Matrix3;
use greycard_edit::Edit;
use slint::ComponentHandle;

use crate::panel::by_name;
use crate::panel::color::{self, WhiteKey, white_key};
use crate::panel::deliver::Landed;
use crate::panel::edit::{current_turn, develop_of, develops_here, edit_to_develop};
use crate::panel::original;
use crate::render::{Renderer, View};
use crate::worker::{Developed, Job, Worker};
use crate::{App, Shared, State, display, export, finish, tr};

/// The generations the Original's develops are asked under: past any
/// the edit's develops reach, so one is never taken for the other.
pub(crate) const GENERATIONS: u64 = 1 << 62;

/// Whether the status line says the backslash's word, "Original":
/// while the Original is on its way, the line's bar running, as the
/// backslash's does over the edit; split, while the view shows, too,
/// the plate sitting over the Original's side; else not, side by side
/// the Original's pane carrying the word on its own plate (`BesidePane`)
/// and the edit's half its status line as ever, and with no view a
/// failure's words left on the line.
pub(crate) fn word(app: &App) -> Option<String> {
    (app.get_beside_busy() || app.get_beside_split() && app.get_beside_ready()).then(original::word)
}

/// The status line says the word where [`word`] has it, through the
/// backslash's own ([`original::Word`]).
fn show_word(b: &mut Beside, app: &App) {
    if word(app).is_some() {
        b.word.say(app);
    } else {
        b.word.unsay(app);
    }
}

/// The edit's develop landed and wrote its words on the status line,
/// or a finished action's word went down to the line under it
/// (`plate`), under the word: they are what the word covers from now
/// on, not the line it first covered (the open's "decoding..."), and
/// where they are none the word goes back over them.
pub(crate) fn edit_said(st: &mut State, app: &App) {
    let b = &mut st.develop.beside;
    b.word.written_over();
    if app.get_status().is_empty() {
        show_word(b, app);
    }
}

/// The view and its second renderer.
#[derive(Default)]
pub(crate) struct Beside {
    /// The view is on: kept across frames, so the next frame's
    /// Original is asked for as its edit's develop lands.
    pub(crate) on: bool,
    /// The renderer the Original is drawn on, made from the viewport's
    /// the first time an Original goes up on it.
    renderer: Option<Renderer>,
    /// What the renderer's display tables were built for, as the
    /// viewport's are (`viewport::sync_display`).
    lut_for: Option<(
        export::Output,
        Option<display::Proof>,
        display::MonitorProfile,
    )>,
    encoded_lut_for: Option<display::MonitorProfile>,
    /// The Original kept (`original::kept`) the renderer holds, by what
    /// it is of.
    up: Option<Of>,
    /// The develop asked for and not yet in: its generation, what it is
    /// of, the edit's develop on screen when it was asked, and the
    /// Original's edit it was asked of.
    asked: Option<(u64, Of, u64, Edit)>,
    /// The last generation asked under: kept when the view goes off,
    /// so an aside still on its way from before is never taken for one
    /// asked after.
    last: u64,
    /// The matrix the Original is drawn through ([`color::white_from`]),
    /// and the Original, the white, and the profile it names that it was
    /// made for.
    matrix: Option<(Of, WhiteKey, greycard_edit::camera::ProfileChoice, Matrix3)>,
    /// The look and the profile's curve the Original is drawn with, and
    /// what they were read for: the frame (whose own tone curve the
    /// profile's may be), its picture's kind, and its start, before the
    /// edit's geometry, which neither reads.
    look: Option<((crate::versions::Key, finish::Source, Edit), Look)>,
    /// The window holds a picture of the Original of the frame, turn,
    /// and lens drawing on show. Kept across Y off while the frame is
    /// open, so Y again shows it at once; cleared wherever the Original
    /// kept goes.
    shown: bool,
    /// The view has shown an Original since Y: it stays laid out while
    /// the next one is on its way (another frame, turn, or lens
    /// drawing), its pane the canvas, rather than give the edit the
    /// whole width and take it back.
    laid_out: bool,
    /// The status line under the backslash's word.
    word: original::Word,
    /// The Original let go for a removal the card was short of
    /// ([`card_took`]): not asked for again while the frame, turn, and
    /// lens drawing are these.
    let_go: Option<Of>,
    /// An aside of this that failed: not asked for again, so a frame
    /// the develop cannot make does not loop.
    failed: Option<Of>,
    /// The edit's develop of this generation failed: no Original is
    /// coming over it, and the bar stops, until another develop is asked.
    stalled: Option<u64>,
    /// An Original went on screen since a timing run last looked
    /// ([`take_landed`]).
    landed: bool,
    /// When Y was pressed, until the Original is on screen: for the
    /// log's line of how long that took.
    pressed: Option<std::time::Instant>,
}

/// What an Original is of: the frame, the turn, and the lens's drawing
/// of it, the only part of the geometry the develop itself makes.
#[derive(Clone, PartialEq)]
struct Of {
    frame: crate::versions::Key,
    turn: u8,
    lens: greycard_edit::lens::Lens,
}

/// The Original's look, read once a frame's start.
struct Look {
    tone: Option<greycard_render::profile_tone::ProfileTone>,
    look: Option<greycard_core::lut::Look>,
}

/// Y: the view on, or off. Only in Develop, over the open frame's own
/// develop.
pub(crate) fn key(st: &mut State, app: &App) {
    if st.develop.beside.on {
        off(st, app);
        return;
    }
    if st.culling.cull.is_some() || !develops_here(st) {
        return;
    }
    let b = &mut st.develop.beside;
    b.on = true;
    b.pressed = Some(std::time::Instant::now());
    app.set_beside_on(true);
    app.set_beside_label(original::word().into());
    // The Original in hand shows at once; else the bar runs from the
    // press, as the backslash's runs from its press.
    let busy = busy(st);
    app.set_beside_busy(busy);
    app.set_beside_ready(st.develop.beside.shown);
    show_word(&mut st.develop.beside, app);
    app.window().request_redraw();
}

/// The view off, and the status line it covered put back. Its renderer
/// and the window's picture of the Original are kept while the frame is
/// open, as the backslash keeps its picture, so Y again on the same
/// frame shows it at once; [`left_frame`] lets them go.
pub(crate) fn off(st: &mut State, app: &App) {
    app.set_beside_on(false);
    let b = &mut st.develop.beside;
    b.on = false;
    b.asked = None;
    b.pressed = None;
    b.landed = false;
    // Y again asks for what a card's loan or a failure stopped.
    b.let_go = None;
    b.failed = None;
    b.laid_out = false;
    b.word.unsay(app);
    app.set_beside_ready(false);
    app.set_beside_busy(false);
    app.window().request_redraw();
}

/// Shift+Y switched the layout: the status line's word follows.
pub(crate) fn layout_changed(st: &mut State, app: &App) {
    if st.develop.beside.on {
        show_word(&mut st.develop.beside, app);
    }
}

/// The Original kept went, as the backslash's rules let it go
/// (`original::drop_picture`, `original::rewritten`): the view's
/// picture of it goes too, and it is asked for again by the same rules.
pub(crate) fn forget_original(st: &mut State) {
    let b = &mut st.develop.beside;
    b.up = None;
    b.shown = false;
    b.look = None;
    b.matrix = None;
    b.asked = None;
    b.failed = None;
    b.let_go = None;
}

/// The card took the Original kept back (`original::let_go_for_card`,
/// which says its bytes): the renderer it was up on goes with it, and
/// it is not asked for again for the same frame, turn, and lens drawing
/// until Y is pressed again, so the loan keeps what it freed.
pub(crate) fn card_took(st: &mut State) {
    let up = st.develop.beside.up.take();
    let_renderer_go(st);
    let b = &mut st.develop.beside;
    if let Some(of) = up {
        b.let_go = Some(of);
    }
    b.look = None;
    b.matrix = None;
}

/// The view's renderer let go, and what was up on it. The window's
/// rendering teardown lets it go with the viewport's: left for the
/// state's own drop, as the thread's storage is torn down at exit, its
/// queue drops after wgpu's storage has, and the process aborts.
pub(crate) fn let_renderer_go(st: &mut State) {
    let b = &mut st.develop.beside;
    b.renderer = None;
    b.up = None;
    b.shown = false;
    b.lut_for = None;
    b.encoded_lut_for = None;
}

/// Whether the Original is on its way: the view on, no Original of the
/// frame on show, and one still to come, as the backslash's bar runs
/// until its own is up. None comes for a frame that does not develop
/// here (an offline one, one standing in), without a renderer to draw
/// it on, after its develop failed or the card took it back, or over an
/// edit's develop that failed; the bar does not run for those.
fn busy(st: &State) -> bool {
    let b = &st.develop.beside;
    b.on && !b.shown
        && develops_here(st)
        && st.develop.renderer.is_some()
        && b.failed.is_none()
        && b.let_go.is_none()
        && b.stalled != Some(st.develop.generation)
}

/// The edit's develop of `generation` failed: no Original comes over it,
/// so the bar does not run for it, the view on now or later; the status
/// line says the failure, as the edit's landing put it.
pub(crate) fn edit_failed(st: &mut State, app: &App, generation: u64) {
    // Kept with the view off too: Y on over it after brings no bar.
    st.develop.beside.stalled = Some(generation);
    if app.get_beside_busy() {
        app.set_beside_busy(false);
    }
}

/// The frame is left, or Cull drawn: an Original asked for of it is let
/// go; with the view off, its renderer goes too, the texture it held
/// with it, as the backslash's kept picture goes (`original::forget`).
/// With it on, the renderer stays for the next frame's Original. The
/// window's picture goes with [`let_picture_go`].
pub(crate) fn left_frame(st: &mut State) {
    let b = &mut st.develop.beside;
    // An aside of the frame left, still on its way, is not that frame's
    // to keep once it lands.
    b.asked = None;
    b.look = None;
    b.matrix = None;
    if !b.on {
        let_renderer_go(st);
    }
}

/// The Original's edit for the open frame under `edit`'s geometry, the
/// backslash's (`original::under_geometry` of `original::start_of`),
/// and what its picture is of.
fn original_under(st: &mut State, edit: &Edit) -> Option<(Edit, Of)> {
    let c = st.current?;
    let frame = st.key_of(c)?;
    let turn = current_turn(st) % 4;
    let under = original::under_geometry(original::start_of(st)?, edit);
    let of = Of {
        frame,
        turn,
        lens: under.lens.clone(),
    };
    Some((under, of))
}

/// The Original kept of `of`, as a landing hands one over.
fn in_hand(st: &State, of: &Of) -> Option<Landed> {
    original::kept(st, &of.frame, of.turn, &of.lens)
}

/// Once a frame, while the view is on, with the panel's `edit`: where no
/// Original of the frame, turn, and lens drawing is kept, one is asked
/// for once the edit's own develop is all in (`edit_picture_whole`), so
/// the aside gives up none of its rounds and cancels nothing of the
/// edit's. One asked for and lost to the edit's develop that took its
/// place in the worker's slot is asked for again once that develop is
/// in. Where the edit's develop is the Original's, it is kept as the
/// Original with nothing developed.
pub(crate) fn ask(st: &mut State, app: &App, edit: &Edit, worker: &Worker) {
    if !st.develop.beside.on || st.culling.cull.is_some() || !develops_here(st) {
        return;
    }
    // A history row under the pointer, or the last frame's picture held
    // up, is not the panel's edit: it asks once the panel's is on show.
    if st.develop.peek.is_some() || st.develop.held.is_some() {
        return;
    }
    let Some((under, of)) = original_under(st, edit) else {
        return;
    };
    let b = &st.develop.beside;
    if in_hand(st, &of).is_some()
        || b.let_go.as_ref() == Some(&of)
        || b.failed.as_ref() == Some(&of)
    {
        return;
    }
    let drawn = st.develop.drawn_generation;
    if let Some((_, asked_of, at, _)) = &b.asked
        && *asked_of == of
        && *at == drawn
    {
        return;
    }
    if crate::panel::viewport::own_develop(st).is_none() || !original::edit_picture_whole(st) {
        return;
    }
    // Where the edit develops the very picture the Original does, and
    // differs only in what the viewport draws over it (the light, the
    // color, the curves, a look), the edit's develop on screen is the
    // Original's: kept as it is, with nothing developed.
    if let Some(shared) = edits_develop_if_alike(st, app, edit, &under) {
        tracing::info!("before and after: the edit's develop is the Original's, taken up");
        keep(st, app, &of, under, &shared);
        return;
    }
    let b = &mut st.develop.beside;
    b.last = b.last.max(GENERATIONS) + 1;
    let generation = b.last;
    b.asked = Some((generation, of.clone(), drawn, under.clone()));
    worker.send(Job::DevelopAside {
        edit: edit_to_develop(app, &under),
        generation,
        turn: of.turn,
        of: develop_of(st),
    });
}

/// The edit's develop on screen, as a landing hands one over, where it is
/// the Original's too ([`develops_alike`]). Only while the edit's
/// picture is all of its develop, which [`ask`] has seen.
fn edits_develop_if_alike(st: &State, app: &App, edit: &Edit, original: &Edit) -> Option<Landed> {
    if !develops_alike(st, app, edit, original) {
        return None;
    }
    let renderer = st.develop.renderer.as_ref()?;
    Some(Landed {
        image: Developed::Texture(renderer.developed()?.clone()),
        kind: st.develop.drawn_kind,
        guide: st.develop.drawn_guide.clone(),
        planes: st.develop.drawn_planes.clone(),
        white: st.develop.base_white?,
        generation: 0,
        full: renderer.developed_size(),
    })
}

/// Whether `edit` and `original` develop the same picture of the open
/// frame: `stages::same_develop` on a raw's facts, the window's own test
/// on a picture's, and their lens settings one, which the engine's test
/// cannot see without the lens database. The backslash asks it too.
pub(crate) fn develops_alike(st: &State, app: &App, edit: &Edit, original: &Edit) -> bool {
    let (a, b) = (edit_to_develop(app, edit), edit_to_develop(app, original));
    if a.lens != b.lens {
        return false;
    }
    match st.develop.frame.as_ref() {
        Some((frame, _)) => {
            let facts = greycard_engine::stages::Facts::raw(frame, current_turn(st));
            // The film's stage as far as it is known now: the window
            // never waits on the film's pack or on a grey match.
            // A film stage it cannot make so is not alike.
            greycard_engine::film::without_waiting(|| {
                greycard_engine::stages::same_develop(&a, &b, &facts, None)
            })
            .unwrap_or(false)
        }
        None => crate::panel::history::same_develop(&a, &b),
    }
}

/// Whether a develop of `generation` is one of the view's
/// ([`GENERATIONS`]), which [`landed`] takes and nothing else does.
pub(crate) fn is_ours(generation: u64) -> bool {
    generation > GENERATIONS
}

/// The view's develop of `generation` failed, `message` saying why:
/// not asked for again for the same frame, turn, and lens drawing, and
/// the status line says so, as it does for the edit's.
pub(crate) fn failed(st: &mut State, app: &App, generation: u64, message: &str) {
    let b = &mut st.develop.beside;
    let Some((_, of, ..)) = b.asked.take_if(|(g, ..)| *g == generation) else {
        return;
    };
    if b.on {
        b.failed = Some(of);
        app.set_status(tr!("failed: {message}", message = message).into());
    }
}

/// The view's develop of `generation` is delivered: the one asked for
/// last is kept as the frame's Original; an older one, or one landing
/// after the view went off, is let go.
pub(crate) fn landed(st: &mut State, app: &App, generation: u64, landed: &Landed) {
    let b = &mut st.develop.beside;
    let Some((asked, of, _, under)) = b.asked.take_if(|(g, ..)| *g == generation) else {
        return;
    };
    if !b.on {
        return;
    }
    tracing::info!(
        "before and after: the Original, {}x{}, generation {asked}",
        landed.image.width(),
        landed.image.height()
    );
    keep(st, app, &of, under, landed);
}

/// `landed`, the Original of `of` under the edit `under`, kept as the
/// frame's Original (`original::keep`), for this view and the backslash
/// alike. A develop in memory goes up on the view's renderer to be
/// kept, its texture the one kept; one on the GPU is kept as it is.
/// With no GPU there is nothing to keep, and nothing is shown. A card
/// with no room for it even reduced is taken as the card taking it back
/// ([`card_took`]): nothing kept or shown, and not asked for again until
/// Y is pressed again.
fn keep(st: &mut State, app: &App, of: &Of, under: Edit, landed: &Landed) {
    let size = landed
        .full
        .unwrap_or((landed.image.width(), landed.image.height()));
    let (texture, texture_size) = match &landed.image {
        Developed::Texture(texture) => (texture.clone(), landed.full),
        // A held slider's is the edit's, and never the Original.
        Developed::Reduced { .. } => return,
        Developed::Halves(halves) => {
            let Some(r) = renderer(st) else {
                return;
            };
            let texture = r
                .upload_shared(halves)
                .then(|| r.developed().cloned())
                .flatten();
            let Some(texture) = texture else {
                tracing::warn!(
                    "before and after: no room on the card for the Original's {}x{} picture; none shown until Y again",
                    halves.width,
                    halves.height
                );
                card_took(st);
                st.develop.beside.let_go = Some(of.clone());
                let_image_go(app);
                show_flags(st, app);
                return;
            };
            r.set_guide(&landed.guide);
            r.set_detail(landed.planes.as_ref());
            (texture, r.developed_size())
        }
    };
    if matches!(landed.image, Developed::Halves(_)) {
        st.develop.beside.up = Some(of.clone());
    }
    original::keep(
        st,
        (of.frame.clone(), of.turn),
        under,
        texture,
        texture_size,
        landed,
        size,
    );
    app.window().request_redraw();
}

/// The view's renderer, made from the viewport's the first time.
fn renderer(st: &mut State) -> Option<&mut Renderer> {
    if st.develop.beside.renderer.is_none() {
        let started = std::time::Instant::now();
        let sibling = st.develop.renderer.as_ref().map(Renderer::sibling)?;
        tracing::info!(
            "before and after: the Original's renderer made in {:.0} ms",
            started.elapsed().as_secs_f64() * 1e3
        );
        st.develop.beside.renderer = Some(sibling);
    }
    st.develop.beside.renderer.as_mut()
}

/// Whether a timing run (`--time-clarity` and the others) with the view
/// on is to wait before its first move: while an Original is on its way
/// ([`busy`]), a run would time the view with nothing beside the edit,
/// and the aside would wait behind every move.
pub(crate) fn waits(st: &State) -> bool {
    busy(st)
}

/// Whether an Original went on screen since the last call: the frame a
/// timing run waiting on it ([`waits`]) starts on. On screen, not only
/// in hand: a run asks before the frame's draw, and an Original landed
/// between frames is still on its way to it then.
pub(crate) fn take_landed(st: &mut State) -> bool {
    std::mem::take(&mut st.develop.beside.landed)
}

/// Draw the Original through `view`, the edit's view this frame, at
/// `width` by `height`, matched to the panel's `edit` (a history row
/// under the pointer draws it under its own crop, through `view`, and
/// takes nothing of it): its look in place of the edit's, and nothing of
/// the edit's masks. Then the window's flags: the view laid out once an
/// Original is drawn, and while the next is on its way after one was;
/// the bar while one is on its way.
pub(crate) fn draw(st: &mut State, app: &App, edit: &Edit, view: &View, width: u32, height: u32) {
    if !st.develop.beside.on {
        return;
    }
    draw_original(st, app, edit, view, width, height);
    show_flags(st, app);
}

/// The frame is left, by a step or for Cull ([`left_frame`]): the
/// window's picture of its Original goes now, not at the next frame's
/// first draw, which can wait on its develop while the camera's picture
/// stands in for the edit, nor never, with the view off. With the view
/// on, it stays laid out, its bar running, as [`draw`] has it while the
/// next Original is on its way.
pub(crate) fn let_picture_go(st: &mut State, app: &App) {
    let b = &mut st.develop.beside;
    let shown = std::mem::take(&mut b.shown);
    let_image_go(app);
    if b.on && shown {
        show_flags(st, app);
    }
}

/// The window's image of the Original let go, the render target it holds
/// with it, where it holds one.
fn let_image_go(app: &App) {
    if app.get_beside_texture().size().width > 0 {
        app.set_beside_texture(slint::Image::default());
    }
}

/// The window's flags from where the Original is: the view laid out once
/// an Original is drawn, and while the next is on its way after one
/// was; the bar while one is on its way.
fn show_flags(st: &mut State, app: &App) {
    let busy = busy(st);
    let b = &mut st.develop.beside;
    b.laid_out |= b.shown;
    // Shown, or the next on its way after one was: the view laid out.
    let ready = b.shown || b.laid_out && busy;
    if app.get_beside_ready() != ready || app.get_beside_busy() != busy {
        app.set_beside_ready(ready);
        app.set_beside_busy(busy);
        // The status line's word follows the Original's coming.
        show_word(b, app);
        // Set while a frame is drawn: the window is asked for the next,
        // or an idle one would show the change only with the Original.
        app.window().request_redraw();
    }
}

/// [`draw`]'s picture: the Original kept of the frame, turn, and lens
/// drawing on show, the same size as the edit's develop drawn at no
/// lag; else none.
fn draw_original(st: &mut State, app: &App, edit: &Edit, view: &View, width: u32, height: u32) {
    let current = original_under(st, edit);
    let hand = current.as_ref().and_then(|(_, of)| in_hand(st, of));
    let fits = hand.as_ref().is_some_and(|h| {
        h.full.unwrap_or((h.image.width(), h.image.height())) == st.develop.shown_size
            && crate::panel::viewport::own_develop(st) == Some(0)
            && st.culling.cull.is_none()
    });
    let (Some((under, of)), Some(hand), true) = (current, hand, fits) else {
        st.develop.beside.shown = false;
        let_image_go(app);
        return;
    };
    // The kept Original up on the view's renderer, where it is not yet.
    if st.develop.beside.up.as_ref() != Some(&of) {
        let Some(renderer) = renderer(st) else {
            return;
        };
        if let Developed::Texture(texture) = &hand.image {
            match hand.full {
                Some(full) => renderer.set_source_sized(texture.clone(), full),
                None => renderer.set_source(texture.clone()),
            }
        }
        renderer.set_guide(&hand.guide);
        renderer.set_detail(hand.planes.as_ref());
        st.develop.beside.up = Some(of.clone());
    }
    let key = white_key(&under.white_balance);
    // The Original's own profile, which it was developed through; the
    // edit may name another.
    let profile = &under.camera.profile;
    let matrix = match &st.develop.beside.matrix {
        Some((o, k, p, m)) if *o == of && *k == key && p == profile => *m,
        _ => {
            // Still being read: the Original is on its way until it is.
            let Some(read) = color::original_profile(st, profile) else {
                st.develop.beside.shown = false;
                let_image_go(app);
                return;
            };
            let through = color::through(st, read);
            let m = color::white_from(st, through, key, Some(hand.white));
            st.develop.beside.matrix = Some((of.clone(), key, profile.clone(), m));
            m
        }
    };
    let start = original::start_of(st);
    if let Some(start) = start {
        let read_for = (of.frame.clone(), hand.kind, start);
        if st.develop.beside.look.as_ref().map(|(k, _)| k) != Some(&read_for) {
            let Some(look) = read_look(st, &read_for.2, hand.kind) else {
                st.develop.beside.shown = false;
                let_image_go(app);
                return;
            };
            st.develop.beside.look = Some((read_for, look));
        }
    }
    let monitors = &st.develop.monitors;
    let b = &mut st.develop.beside;
    let Some(renderer) = b.renderer.as_mut() else {
        return;
    };
    crate::panel::viewport::sync_display(
        &mut b.lut_for,
        &mut b.encoded_lut_for,
        monitors,
        app,
        renderer,
    );
    let Some((_, look)) = &b.look else {
        return;
    };
    renderer.set_look(look.look.as_ref());
    let original = original_view(view, &under, hand.kind, look.tone.clone(), matrix);
    let (texture, drew) = renderer.render(width, height, &original);
    if drew || !b.shown {
        b.landed |= !b.shown;
        b.shown = true;
        app.set_beside_texture(slint::Image::try_from(texture).expect("the texture imports"));
    }
    // On screen, whether drawn now or in hand at the press, which then
    // draws nothing new.
    if let Some(at) = b.pressed.take() {
        tracing::info!(
            "before and after: on screen {:.0} ms after Y",
            at.elapsed().as_secs_f64() * 1e3
        );
    }
}

/// The Original's look, read from its edit as the viewport reads the
/// edit's: the profile's own curve and the look table, the table
/// skipped under the curve as the export skips it. `None` while either
/// is being read off this thread.
fn read_look(st: &mut State, edit: &Edit, kind: finish::Source) -> Option<Look> {
    let profile = color::original_profile(st, &edit.camera.profile);
    // Both asked for before either is waited on.
    let look = by_name::look(
        st,
        |st| &mut st.develop.by_name.original_look,
        &edit.look_lut,
        edit.display_curve,
    );
    let (profile, look) = (profile?, look?);
    let frame = st.develop.frame.as_ref().map(|(f, _)| f);
    let own_curve = frame.and_then(|f| f.own_curve().or_else(|| f.own_tone_curve()));
    let tone = greycard_render::profile_tone::ProfileTone::of(
        edit,
        &greycard_edit::ForFrame {
            stores: &by_name::InHand(profile),
            own_curve,
        },
    );
    let look = crate::panel::startup::look_shown(look, tone.as_ref(), kind);
    Some(Look { tone, look })
}

/// The table or the profile the Original was drawn through was from
/// before its file changed: made again at the next draw.
pub(crate) fn look_replaced(st: &mut State) {
    st.develop.beside.look = None;
    st.develop.beside.matrix = None;
}

/// The edit's `view` with the Original's look in place of the edit's:
/// the same zoom, center, geometry, frame, canvas, and warnings; no
/// masks, no mask painted, no sharpen's mask; and `white`, the matrix
/// from the white the Original was developed at to its own, made as the
/// edit's is ([`color::white_from`]).
fn original_view(
    view: &View,
    original: &Edit,
    kind: finish::Source,
    tone: Option<greycard_render::profile_tone::ProfileTone>,
    white: Matrix3,
) -> View {
    let look = View::with_look(original);
    View {
        light: look.light,
        mixer: look.mixer,
        color: look.color,
        bw: look.bw,
        tint: look.tint,
        curves: look.curves,
        display_curve: look.display_curve,
        vignette: look.vignette,
        grain: look.grain,
        output_sharpen: look.output_sharpen,
        white,
        locals: Vec::new(),
        show_mask: None,
        show_sharpen: false,
        mask_alone: false,
        weigh_by: None,
        source: kind.lifted(original),
        profile_tone: tone,
        source_turn: 0,
        // A fill is the edit's: the Original's corners are empty.
        past: crate::render::PastEdge::Empty,
        ..view.clone()
    }
}

/// Whether the view keeps a renderer, for a test.
#[cfg(test)]
pub(crate) fn kept_by_test(st: &State) -> bool {
    st.develop.beside.renderer.is_some()
}

/// The view on, with its renderer made, as a test has it.
#[cfg(test)]
pub(crate) fn renderer_by_test(st: &mut State) {
    st.develop.beside.on = true;
    renderer(st);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    // The Original's pane's word, whichever way the view comes on.
    app.set_beside_label(original::word().into());
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_beside_key(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            key(&mut state.borrow_mut(), &app);
        });
    }
    let (state, app_weak) = (state.clone(), app.as_weak());
    app.on_beside_layout(move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        layout_changed(&mut state.borrow_mut(), &app);
    });
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use greycard_edit::geometry::Crop;
    use slint::ComponentHandle;

    use super::*;
    use crate::panel::edit::read_edit;
    use slint::platform::{Key, WindowEvent};

    use crate::testing::{press, window};
    use crate::worker::WhiteBase;

    /// A frame open with its develop up and all in, the panel's edit at
    /// an exposure and a crop.
    fn developed_frame() -> (App, Rc<Shared>, Rc<Worker>) {
        let app = window(2);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
        app.invoke_select(0);
        develop_up(&app, &state);
        app.set_status("Portra 400 onto 2 frames".into());
        (app, state, worker)
    }

    /// The open frame's develop up and all in, the panel's edit at an
    /// exposure and a crop.
    fn develop_up(app: &App, state: &Rc<Shared>) {
        app.set_placeholder(false);
        // The edit's develop in: its own bar stops.
        app.set_busy(false);
        let mut edit = Edit::default();
        edit.light.exposure = 1.0;
        edit.geometry.crop = Some(Crop {
            x: 0.1,
            y: 0.2,
            w: 0.5,
            h: 0.6,
        });
        {
            let mut st = state.borrow_mut();
            st.develop.held = None;
            st.develop.peek = None;
            st.develop.shown_size = (6000, 4000);
            st.develop.source_size = (6000, 4000);
            let c = st.current.expect("a frame open");
            st.develop.shown_turn = Some((c, current_turn(&st)));
            st.develop.image_size = (6000, 4000);
            st.develop.drawn_generation = st.develop.generation;
            st.develop.base_white = Some(WhiteBase::IDENTITY);
            crate::panel::edit::show_edit(&st, &edit, app, None);
            st.develop.edit = edit.clone();
        }
    }

    /// The panel's edit, as the render reads it.
    fn panel(state: &Rc<Shared>, app: &App) -> Edit {
        let st = state.borrow();
        read_edit(app, &st.develop.edit, st.develop.target)
    }

    /// Whether the frame's Original kept (the backslash's and this
    /// view's) is of the frame, turn, and lens drawing on show.
    fn in_hand_now(state: &Rc<Shared>, app: &App) -> bool {
        let edit = panel(state, app);
        let mut st = state.borrow_mut();
        let Some((_, of)) = original_under(&mut st, &edit) else {
            return false;
        };
        in_hand(&st, &of).is_some()
    }

    /// What the render does each frame: the Original asked for, if it
    /// is due.
    fn frame(state: &Rc<Shared>, app: &App, worker: &Worker) {
        let edit = panel(state, app);
        ask(&mut state.borrow_mut(), app, &edit, worker);
    }

    /// The generation the view's develop was asked under, while it is
    /// waited for. (The test's worker takes no job, so the frame's open
    /// is still in its slot, and the aside is folded into it there.)
    fn waiting(state: &Rc<Shared>) -> Option<u64> {
        state
            .borrow()
            .develop
            .beside
            .asked
            .as_ref()
            .map(|(g, ..)| *g)
    }

    /// `f` with `key` held, as a person holds Shift.
    fn with_modifier(app: &App, key: Key, f: impl FnOnce()) {
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        f();
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    }

    /// The develop of `generation` delivered, as the worker would.
    fn deliver(app: &App, generation: u64) {
        crate::panel::deliver::deliver(
            app,
            crate::worker::Outcome::Developed {
                generation,
                turn: 0,
                kind: crate::finish::Source::SCENE,
                image: Developed::Halves(Arc::new(crate::worker::Halves {
                    width: 6000,
                    height: 4000,
                    pixels: Vec::new(),
                })),
                guide: Arc::new(crate::finish::Guide::NONE),
                planes: None,
                white: WhiteBase::IDENTITY,
                seconds: 0.1,
                sharpen: None,
                sources: Vec::new(),
                learned: crate::worker::LearnedReport::Off,
                fills: Default::default(),
                settles: false,
            },
        );
    }

    /// Y shows the view and says so; its Original is asked for under a
    /// generation of its own, and lands beside the edit, not in its
    /// place: the edit's generation and picture stay as they were.
    #[test]
    fn y_asks_for_the_original_and_it_lands_beside_the_edit() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        assert!(app.get_beside_on());
        assert!(state.borrow().develop.beside.on);
        assert_eq!(app.get_beside_label(), "Original", "the backslash's word");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("its develop asked");
        assert!(is_ours(asked));
        let edits = state.borrow().develop.generation;
        assert!(!is_ours(edits));

        deliver_picture(&app, asked);
        {
            let st = state.borrow();
            assert_eq!(st.develop.generation, edits, "the edit's generation");
            assert!(st.develop.pending.is_none(), "nothing in the edit's place");
            assert!(st.develop.beside.asked.is_none());
        }
        assert!(in_hand_now(&state, &app), "kept as the frame's Original");
    }

    /// Asked once: a frame drawn again asks nothing more, nor does a
    /// crop, which the viewport draws over the same develop; a lens
    /// drawing does, since the develop makes it.
    #[test]
    fn the_original_is_developed_again_for_the_lens_not_the_crop() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("asked");
        deliver_picture(&app, asked);
        frame(&state, &app, &worker);
        assert!(state.borrow().develop.beside.asked.is_none(), "once");

        let mut edit = panel(&state, &app);
        edit.geometry.crop = Some(Crop {
            x: 0.0,
            y: 0.0,
            w: 0.3,
            h: 0.3,
        });
        ask(&mut state.borrow_mut(), &app, &edit, &worker);
        assert!(state.borrow().develop.beside.asked.is_none(), "a crop");

        edit.lens.manual = -0.05;
        ask(&mut state.borrow_mut(), &app, &edit, &worker);
        assert!(
            state.borrow().develop.beside.asked.is_some(),
            "a lens drawing"
        );
    }

    /// While the edit's own develop is still on its way, the Original
    /// waits for it, so the aside takes none of its place.
    #[test]
    fn the_original_waits_for_the_edits_develop() {
        let (app, state, worker) = developed_frame();
        press(&app, "y");
        state.borrow_mut().develop.generation += 1;
        frame(&state, &app, &worker);
        assert!(state.borrow().develop.beside.asked.is_none());
        {
            let mut st = state.borrow_mut();
            st.develop.drawn_generation = st.develop.generation;
        }
        frame(&state, &app, &worker);
        assert!(state.borrow().develop.beside.asked.is_some());
    }

    /// An aside lost to the edit's develop that took its slot is asked
    /// for again once that develop is in; the one asked before, should
    /// it land after all, is let go.
    #[test]
    fn an_aside_lost_to_the_edits_develop_is_asked_again() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let first = waiting(&state).expect("asked");
        {
            let mut st = state.borrow_mut();
            st.develop.generation += 1;
            st.develop.drawn_generation = st.develop.generation;
        }
        frame(&state, &app, &worker);
        let second = waiting(&state).expect("asked again");
        assert_ne!(first, second);
        deliver_picture(&app, first);
        assert!(!in_hand_now(&state, &app));
        deliver_picture(&app, second);
        assert!(in_hand_now(&state, &app));
    }

    /// Y again turns it off, lets its picture go, and puts the status
    /// line back; a develop of it landing after is let go.
    #[test]
    fn y_again_turns_it_off() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("asked");
        press(&app, "y");
        assert!(!app.get_beside_on());
        assert!(!state.borrow().develop.beside.on);
        assert_eq!(app.get_status(), "Portra 400 onto 2 frames");
        deliver_picture(&app, asked);
        assert!(!in_hand_now(&state, &app));
        frame(&state, &app, &worker);
        assert!(state.borrow().develop.beside.asked.is_none());
    }

    /// Shift+Y switches the layout, and shows the view when it is off.
    #[test]
    fn shift_y_switches_the_layout() {
        let (app, state, _worker) = developed_frame();
        assert!(!app.get_beside_split());
        let shift_y = || with_modifier(&app, Key::Shift, || press(&app, "Y"));
        shift_y();
        assert!(app.get_beside_split());
        assert!(state.borrow().develop.beside.on, "shown");
        shift_y();
        assert!(!app.get_beside_split());
        assert!(state.borrow().develop.beside.on, "still shown");
    }

    /// The Original is drawn through the edit's view, so the zoom, the
    /// pan, the crop, and the canvas are the edit's; the look is its
    /// own, and nothing of the edit's masks is drawn over it.
    #[test]
    fn the_original_is_drawn_through_the_edits_view() {
        let mut edit = Edit::default();
        edit.light.exposure = 1.5;
        let mut view = View::with_look(&edit);
        view.zoom = 0.37;
        view.center = (1200.0, 800.0);
        view.frame_origin = (10.0, 20.0);
        view.frame_size = (3000.0, 2000.0);
        view.canvas = [0.2, 0.2, 0.2];
        view.show_mask = Some(0);
        view.show_sharpen = true;
        view.past = crate::render::PastEdge::Filled;
        view.white = [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let white = [[1.1, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.9]];
        let original = original_view(&view, &Edit::default(), finish::Source::SCENE, None, white);
        assert_eq!(original.zoom, view.zoom);
        assert_eq!(original.center, view.center);
        assert_eq!(original.frame_origin, view.frame_origin);
        assert_eq!(original.frame_size, view.frame_size);
        assert_eq!(original.canvas, view.canvas);
        assert_eq!(original.light.exposure, 0.0);
        assert_eq!(original.white, white, "its own white's matrix");
        assert_eq!(original.show_mask, None);
        assert!(!original.show_sharpen);
        assert!(original.locals.is_empty());
        assert_eq!(original.past, crate::render::PastEdge::Empty);
    }

    /// A tool on the picture, or another view, turns the view off; Y
    /// with a tool in hand does not turn it on.
    #[test]
    fn a_tool_or_another_view_turns_it_off() {
        let (app, state, _worker) = developed_frame();
        let on = |state: &Rc<Shared>| state.borrow().develop.beside.on;
        type Set = fn(&App, bool);
        let crop: Set = |app, v| app.set_crop_mode(v);
        let brush: Set = |app, v| app.set_placing(if v { "Brush" } else { "" }.into());
        let heal: Set = |app, v| app.set_retouch_mode(if v { "Heal" } else { "" }.into());
        let dropper: Set = |app, v| app.set_picking(if v { "White" } else { "" }.into());
        let grid: Set = |app, v| app.set_grid_open(v);
        for (name, set) in [
            ("crop", crop),
            ("brush", brush),
            ("heal", heal),
            ("dropper", dropper),
            ("grid", grid),
        ] {
            press(&app, "y");
            assert!(on(&state), "{name}: on");
            set(&app, true);
            // The window's change handlers run.
            slint::platform::update_timers_and_animations();
            assert!(!on(&state), "{name}: turns it off");
            assert!(!app.get_beside_on(), "{name}");
            press(&app, "y");
            assert!(!on(&state), "{name}: Y does nothing meanwhile");
            set(&app, false);
            slint::platform::update_timers_and_animations();
        }
        press(&app, "y");
        assert!(on(&state), "back once the tool is put down");
    }

    /// Let go for the card, the Original is not asked for again for the
    /// same frame, turn, and lens drawing; Y off and on asks again.
    #[test]
    fn let_go_for_the_card_it_waits_for_y() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("asked");
        deliver_picture(&app, asked);
        draw_a_frame(&state, &app);
        crate::panel::original::let_go_for_card(&mut state.borrow_mut(), None, false);
        assert!(!in_hand_now(&state, &app));
        assert!(!kept_by_test(&state.borrow()), "its renderer let go");
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_none(), "not asked again");
        press(&app, "y");
        press(&app, "y");
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_some(), "Y asks again");
    }

    /// A card with no room for the Original even reduced: nothing kept
    /// or shown, no bar, its renderer let go, and not asked for again
    /// until Y is pressed again, as when the card takes it back.
    #[test]
    fn no_room_on_the_card_for_the_original_waits_for_y() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("asked");
        renderer(&mut state.borrow_mut())
            .expect("its renderer")
            .refuse_uploads_from(Some(1));
        deliver_picture(&app, asked);
        assert!(!in_hand_now(&state, &app), "not kept");
        assert!(!kept_by_test(&state.borrow()), "its renderer let go");
        assert!(!app.get_beside_busy(), "no bar");
        draw_a_frame(&state, &app);
        assert!(!app.get_beside_ready() && !app.get_beside_busy());
        assert_eq!(app.get_beside_texture().size().width, 0, "nothing shown");
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_none(), "not asked again");
        press(&app, "y");
        press(&app, "y");
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_some(), "Y asks again");
    }

    /// Y off and on again starts no generation over: an aside asked for
    /// before, landing after, is let go, not shown as the new one.
    #[test]
    fn an_aside_from_before_y_off_is_not_taken_after_y_on() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let before = waiting(&state).expect("asked");
        press(&app, "y");
        press(&app, "y");
        frame(&state, &app, &worker);
        let after = waiting(&state).expect("asked again");
        assert!(after > before, "{after} after {before}");
        deliver_picture(&app, before);
        assert!(!in_hand_now(&state, &app));
        deliver_picture(&app, after);
        assert!(in_hand_now(&state, &app));
    }

    /// A failed aside is said on the status line and not asked for
    /// again for the same frame, turn, and lens drawing.
    #[test]
    fn a_failed_aside_is_said_and_not_asked_again() {
        let (app, state, worker) = developed_frame();
        press(&app, "y");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("asked");
        crate::panel::deliver::deliver(
            &app,
            crate::worker::Outcome::Failed {
                generation: asked,
                message: "no such frame".into(),
            },
        );
        assert_eq!(app.get_status(), "failed: no such frame");
        assert!(waiting(&state).is_none());
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_none(), "not asked again");
        assert!(state.borrow().develop.beside.on, "the view stays on");
    }

    /// The edit's develop landing leaves the view on with its Original,
    /// asks no other, and the status line keeps the view's word where
    /// the landing has nothing else to say.
    #[test]
    fn the_edits_develop_landing_keeps_the_view() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        // Split, where the status line carries the view's word.
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("asked"));
        let edits = {
            let mut st = state.borrow_mut();
            st.develop.generation += 1;
            st.develop.generation
        };
        deliver_picture(&app, edits);
        assert!(state.borrow().develop.beside.on);
        assert!(app.get_beside_on());
        assert!(in_hand_now(&state, &app));
        assert_eq!(app.get_status(), "Original");
        crate::panel::startup::land_pending(&mut state.borrow_mut(), &app);
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_none(), "the Original is the same");
    }

    /// A step to the next frame lets the Original drawn go at once,
    /// before anything of the next frame is drawn: the pane is left
    /// empty and laid out, its bar running, not the frame left's
    /// Original beside the next frame's picture.
    #[test]
    fn a_step_lets_the_original_drawn_go_at_once() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        original_up(&app, &state, &worker);
        assert!(app.get_beside_texture().size().width > 0);
        app.invoke_select(1);
        assert_eq!(
            app.get_beside_texture().size().width,
            0,
            "nothing of the frame left"
        );
        assert!(app.get_beside_ready(), "still laid out");
        assert!(app.get_beside_busy(), "the next one on its way");
    }

    /// A frame that does not develop here (offline, or standing in for
    /// one still being read) has no Original coming: no bar, and the
    /// status line its own.
    #[test]
    fn a_frame_that_does_not_develop_here_brings_no_bar() {
        let (app, state, _worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        assert!(app.get_beside_busy(), "on its way");
        {
            let mut st = state.borrow_mut();
            let c = st.current.expect("a frame");
            st.views.panel_stand_in = st.path_at(c).cloned();
        }
        draw_a_frame(&state, &app);
        assert!(!app.get_beside_busy(), "nothing coming");
        assert!(!app.get_beside_ready(), "nothing laid out for it");
        assert_eq!(app.get_status(), "Portra 400 onto 2 frames");
    }

    /// Shift+Y where the view cannot come on switches nothing unseen:
    /// the layout stays as it was for the next Y.
    #[test]
    fn shift_y_where_the_view_cannot_come_on_keeps_the_layout() {
        let (app, state, _worker) = developed_frame();
        {
            let mut st = state.borrow_mut();
            let c = st.current.expect("a frame");
            st.views.panel_stand_in = st.path_at(c).cloned();
        }
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        assert!(!app.get_beside_on());
        assert!(!app.get_beside_split(), "the layout as it was");
    }

    /// The window's picture of the Original goes wherever the Original
    /// does: drawn no more once the card took it back, and with the
    /// view off, when the frame is left.
    #[test]
    fn the_windows_picture_goes_with_the_original() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        original_up(&app, &state, &worker);
        crate::panel::original::let_go_for_card(&mut state.borrow_mut(), None, false);
        draw_a_frame(&state, &app);
        assert_eq!(app.get_beside_texture().size().width, 0, "the card took it");
        press(&app, "y");
        press(&app, "y");
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("asked again"));
        draw_a_frame(&state, &app);
        assert!(app.get_beside_texture().size().width > 0);
        press(&app, "y");
        assert!(
            app.get_beside_texture().size().width > 0,
            "kept across Y off"
        );
        app.invoke_select(1);
        assert_eq!(app.get_beside_texture().size().width, 0, "the frame left");
    }

    /// Y over an Original in hand shows it at once: the log's time of
    /// it is taken at the next frame, which draws nothing new, and not
    /// left for the next Original drawn.
    #[test]
    fn y_over_an_original_in_hand_is_on_screen_at_the_next_frame() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("asked"));
        draw_a_frame(&state, &app);
        assert!(state.borrow().develop.beside.pressed.is_none());
        press(&app, "y");
        press(&app, "y");
        draw_a_frame(&state, &app);
        assert!(
            state.borrow().develop.beside.pressed.is_none(),
            "the press's time not left for a later Original"
        );
    }

    /// A timing run waiting on the Original starts on the frame after it
    /// went on screen, not on one where it is in hand and not yet drawn:
    /// that frame still waits, and would leave the run nothing to start
    /// it.
    #[test]
    fn a_timing_run_starts_once_the_original_is_on_screen() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("asked"));
        assert!(!take_landed(&mut state.borrow_mut()), "in hand, not drawn");
        draw_a_frame(&state, &app);
        let mut st = state.borrow_mut();
        assert!(!waits(&st));
        assert!(take_landed(&mut st), "on screen");
        assert!(!take_landed(&mut st), "once");
    }

    /// The edit's landing writes the status line under the word: once
    /// the Original is up, the line is the landing's, not the open's
    /// "decoding..." the word first covered.
    #[test]
    fn the_word_puts_back_the_landings_line_not_the_opens() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        app.set_status("decoding...".into());
        press(&app, "y");
        assert_eq!(app.get_status(), "Original");
        let edits = {
            let mut st = state.borrow_mut();
            st.develop.generation += 1;
            st.develop.generation
        };
        deliver_picture(&app, edits);
        assert_eq!(app.get_status(), "Original", "still on its way");
        crate::panel::startup::land_pending(&mut state.borrow_mut(), &app);
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("asked"));
        draw_a_frame(&state, &app);
        assert!(app.get_beside_ready());
        assert_eq!(app.get_status(), "", "the landing's line");
    }

    /// A history row under the pointer has its own lens drawing: no
    /// Original is asked for it.
    #[test]
    fn a_history_row_under_the_pointer_asks_nothing() {
        let (app, state, worker) = developed_frame();
        press(&app, "y");
        frame(&state, &app, &worker);
        deliver(&app, waiting(&state).expect("asked"));
        let mut row = panel(&state, &app);
        row.lens.manual = -0.05;
        state.borrow_mut().develop.peek = Some(row.clone());
        ask(&mut state.borrow_mut(), &app, &row, &worker);
        assert!(waiting(&state).is_none());
    }

    /// The next frame, the view still on, asks for its own Original.
    #[test]
    fn the_next_frame_asks_for_its_own_original() {
        let (app, state, worker) = developed_frame();
        press(&app, "y");
        frame(&state, &app, &worker);
        let first = waiting(&state).expect("asked");
        deliver(&app, first);
        app.invoke_select(1);
        develop_up(&app, &state);
        assert!(state.borrow().develop.beside.on, "kept across frames");
        frame(&state, &app, &worker);
        let next = waiting(&state).expect("its own asked");
        assert_ne!(next, first);
    }

    /// Side by side, the Original's pane is the viewport's size, with
    /// the compare view's gap between; split, the viewport has the
    /// width back.
    #[test]
    fn side_by_side_the_two_are_one_size() {
        use i_slint_backend_testing::ElementHandle;
        let (app, _state, _worker) = developed_frame();
        // The edit's picture up and the Original's not yet: the halves
        // are one size all the same, not each the size of its picture.
        let picture = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(3000, 2000);
        app.set_texture(slint::Image::from_rgba8(picture));
        let element = |id: &str| ElementHandle::find_by_element_id(&app, id).next();
        let whole = element("App::view").expect("the viewport").size().width;
        press(&app, "y");
        // The Original in hand: the view shows.
        app.set_beside_ready(true);
        crate::testing::settle(&app);
        let pane = element("App::beside-pane").expect("the Original's pane");
        let view = element("App::view").expect("the viewport");
        assert_eq!(pane.size(), view.size(), "one size");
        let gap = view.absolute_position().x - (pane.absolute_position().x + pane.size().width);
        assert!((gap - 4.0).abs() < 0.01, "a gap of {gap}");
        assert!((pane.size().width * 2.0 + gap - whole).abs() < 0.5);
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        crate::testing::settle(&app);
        assert!(element("App::beside-pane").is_none(), "split: no pane");
        assert_eq!(element("App::view").unwrap().size().width, whole);
    }

    /// The Original's pane draws it at the render's own pixels from its
    /// top left, never filled to a pane the row left a pixel narrower
    /// than the viewport, which would resample it.
    #[test]
    fn the_pane_draws_the_original_at_its_own_pixels() {
        use i_slint_backend_testing::ElementHandle;
        let (app, _state, _worker) = developed_frame();
        press(&app, "y");
        let render = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(101, 51);
        app.set_beside_texture(slint::Image::from_rgba8(render));
        app.set_beside_ready(true);
        crate::testing::settle(&app);
        let scale = app.window().scale_factor();
        let picture = ElementHandle::find_by_element_id(&app, "BesidePane::picture")
            .next()
            .expect("the Original's picture");
        assert_eq!(
            picture.size(),
            slint::LogicalSize::new(101.0 / scale, 51.0 / scale)
        );
        let pane = ElementHandle::find_by_element_id(&app, "App::beside-pane")
            .next()
            .expect("the pane");
        assert_eq!(picture.absolute_position(), pane.absolute_position());
    }

    /// The edit's view and the Original's, both of one edit, drawn on
    /// the two renderers from one picture.
    fn two_draws(
        edit: &Edit,
        tweak: impl Fn(&mut View),
    ) -> Option<(image::RgbaImage, image::RgbaImage)> {
        use crate::panel::startup::{Drawn, develop_view};
        use greycard_core::image::WorkingImage;
        let (device, queue) = greycard_viewport::testing::device("the two draws")?;
        let app = window(1);
        let (w, h) = (96usize, 64usize);
        let data = greycard_viewport::testing::ramp(w, h)
            .into_iter()
            .flatten()
            .collect();
        let picture = WorkingImage::from_data(w, h, data).expect("its size");
        let halves = greycard_render::halves::Halves::from_image(&picture, None);
        let mut edits = Renderer::new(&device, &queue);
        edits.upload(&halves);
        let mut originals = edits.sibling();
        originals.upload(&halves);
        // A white the two get from one arithmetic (`color::white_from`).
        let white = [[1.02, 0.01, 0.0], [0.0, 0.99, 0.0], [0.0, 0.0, 1.03]];
        let mut view = develop_view(
            &app,
            edit,
            Drawn {
                zoom: 1.5,
                center: (48.0, 32.0),
                target: None,
                source: (w as f32, h as f32),
                frame: greycard_edit::geometry::Frame {
                    origin: (0.0, 0.0),
                    size: (w as f32, h as f32),
                },
                white,
                locals: Vec::new(),
                kind: finish::Source::SCENE,
                tone: None,
                lag: 0,
                past: Default::default(),
            },
        );
        tweak(&mut view);
        let original = original_view(&view, edit, finish::Source::SCENE, None, white);
        let (a, _) = edits.render(120, 80, &view);
        let (b, _) = originals.render(120, 80, &original);
        let (a, b) = (
            edits.read_back(&a).expect("read back"),
            originals.read_back(&b).expect("read back"),
        );
        Some((a, b))
    }

    /// The before and after view's promise, on the draw's side: where
    /// the edit changes nothing, the Original drawn on its renderer
    /// through its view is the edit's draw to the byte, with the
    /// clipping warnings and peaking on too.
    #[test]
    fn where_the_edit_changes_nothing_the_two_draws_are_one() {
        let edit = Edit::default();
        let Some((a, b)) = two_draws(&edit, |_| {}) else {
            return;
        };
        assert!(a == b, "the two draws differ");
        let Some((a, b)) = two_draws(&edit, |v| {
            v.warn = crate::render::Warn {
                shadows: true,
                highlights: true,
            };
            v.peaking = Some([0.2, 1.0, 0.1]);
        }) else {
            return;
        };
        assert!(a == b, "the two draws differ under the warnings");
        // And where it does change something, they differ.
        let mut brighter = Edit::default();
        brighter.light.exposure = 1.0;
        let Some((a, _)) = two_draws(&brighter, |_| {}) else {
            return;
        };
        assert!(a != b, "an exposure the edit's alone");
    }

    /// A slider's move is the edit's alone: the Original's view does not
    /// change, so its renderer, which draws again only for a new view
    /// (`Renderer::render`), draws nothing, and the slider runs as it
    /// does with the view closed.
    #[test]
    fn a_sliders_move_redraws_nothing_of_the_original() {
        let original = Edit::default();
        let white = View::blank().white;
        let mut view = View::with_look(&Edit::default());
        view.zoom = 0.5;
        let still = original_view(&view, &original, finish::Source::SCENE, None, white);
        for nudge in [
            |v: &mut View| v.light.exposure = 0.7,
            |v: &mut View| v.light.tone.contrast = 0.3,
            |v: &mut View| v.color.saturation = 0.2,
            |v: &mut View| v.curves.shaded = true,
            |v: &mut View| v.vignette.amount = -0.5,
            |v: &mut View| v.show_mask = Some(0),
            |v: &mut View| v.white = [[1.2, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.8]],
        ] {
            let mut moved = view.clone();
            nudge(&mut moved);
            assert!(
                original_view(&moved, &original, finish::Source::SCENE, None, white) == still,
                "a slider's move changed the Original's view"
            );
        }
    }

    /// The frame's develop up on a renderer of a device of the test's:
    /// the viewport's picture, as the window has it with a GPU.
    fn on_a_device(state: &Rc<Shared>) -> Option<impl Drop> {
        use greycard_core::image::WorkingImage;
        let (device, queue) = greycard_viewport::testing::device("the edit's develop shared")?;
        let (w, h) = (96usize, 64usize);
        let data = greycard_viewport::testing::ramp(w, h)
            .into_iter()
            .flatten()
            .collect();
        let picture = WorkingImage::from_data(w, h, data).expect("its size");
        let mut renderer = Renderer::new(&device, &queue);
        renderer.upload(&greycard_render::halves::Halves::from_image(&picture, None));
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(renderer);
        st.develop.shown_size = (96, 64);
        st.develop.source_size = (96, 64);
        st.develop.image_size = (96, 64);
        // The renderers go before the thread's storage does.
        struct Unset(Rc<Shared>);
        impl Drop for Unset {
            fn drop(&mut self) {
                if let Ok(mut st) = self.0.try_borrow_mut() {
                    st.develop.beside.renderer = None;
                    st.develop.renderer = None;
                }
            }
        }
        Some(Unset(state.clone()))
    }

    /// The window's rendering teardown lets both renderers go, the
    /// view's with the viewport's: one left in the state is dropped with
    /// the thread's storage, and the process aborts at exit.
    #[test]
    fn the_rendering_teardown_lets_both_renderers_go() {
        let (_app, state, _worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        let mut st = state.borrow_mut();
        assert!(renderer(&mut st).is_some(), "the view's renderer is made");
        crate::panel::startup::rendering_torn_down(&mut st);
        assert!(st.develop.renderer.is_none(), "the viewport's");
        assert!(st.develop.beside.renderer.is_none(), "the view's");
    }

    /// An edit of the light alone develops the Original's very picture:
    /// Y takes the edit's develop on screen up as the Original, with
    /// nothing developed, so it shows at once.
    #[test]
    fn an_edit_of_the_light_alone_shares_its_develop() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        press(&app, "y");
        frame(&state, &app, &worker);
        assert!(
            state.borrow().develop.beside.asked.is_none(),
            "nothing developed"
        );
        assert!(in_hand_now(&state, &app), "the Original kept");
        draw_a_frame(&state, &app);
        let st = state.borrow();
        let viewports = st.develop.renderer.as_ref().unwrap().developed().cloned();
        let originals = st
            .develop
            .beside
            .renderer
            .as_ref()
            .unwrap()
            .developed()
            .cloned();
        assert!(viewports.is_some() && viewports == originals, "one texture");
    }

    /// An edit that develops another picture (a sharpen of its own) has
    /// the Original developed aside.
    #[test]
    fn an_edit_of_the_develop_has_the_original_developed() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        {
            let mut st = state.borrow_mut();
            let mut edit = st.develop.edit.clone();
            edit.sharpen.enabled = true;
            edit.sharpen.iterations += 5;
            crate::panel::edit::show_edit(&st, &edit, &app, None);
            st.develop.edit = edit;
        }
        press(&app, "y");
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_some(), "developed aside");
    }

    /// The develop of `generation` delivered with a picture the size the
    /// device's renderer was given, as the worker would.
    fn deliver_picture(app: &App, generation: u64) {
        deliver_picture_at(app, generation, WhiteBase::IDENTITY);
    }

    /// [`deliver_picture`], developed at `white`.
    fn deliver_picture_at(app: &App, generation: u64, white: WhiteBase) {
        use greycard_core::image::WorkingImage;
        let (w, h) = (96usize, 64usize);
        // In colors: a grey stays grey through any profile.
        let data = greycard_viewport::testing::ramp(w, h)
            .into_iter()
            .enumerate()
            .flat_map(|(i, [r, g, b])| match i / w % 3 {
                0 => [r, g * 0.5, b * 0.3],
                1 => [r * 0.4, g, b * 0.5],
                _ => [r * 0.4, g * 0.6, b],
            })
            .collect();
        let picture = WorkingImage::from_data(w, h, data).expect("its size");
        crate::panel::deliver::deliver(
            app,
            crate::worker::Outcome::Developed {
                generation,
                turn: 0,
                kind: crate::finish::Source::SCENE,
                image: Developed::Halves(Arc::new(greycard_render::halves::Halves::from_image(
                    &picture, None,
                ))),
                guide: Arc::new(crate::finish::Guide::NONE),
                planes: None,
                white,
                seconds: 0.1,
                sharpen: None,
                sources: Vec::new(),
                learned: crate::worker::LearnedReport::Off,
                fills: Default::default(),
                settles: false,
            },
        );
    }

    /// The panel's edit with a sharpen of its own: another develop than
    /// the Original's.
    fn sharpened(app: &App, state: &Rc<Shared>) {
        let mut st = state.borrow_mut();
        let mut edit = st.develop.edit.clone();
        edit.sharpen.enabled = true;
        edit.sharpen.iterations += 5;
        crate::panel::edit::show_edit(&st, &edit, app, None);
        st.develop.edit = edit;
    }

    /// As the backslash: while the Original is on its way the edit's
    /// status line says "Original" and runs its bar, in either layout,
    /// and the view shows once it is in hand. Then side by side the
    /// Original's pane carries the word and the status line is put back;
    /// split, the status line keeps it. Y off puts it back.
    #[test]
    fn the_original_is_named_as_the_backslash_names_it() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        assert_eq!(app.get_status(), "Original", "on its way");
        assert!(app.get_beside_busy());
        assert_eq!(app.get_beside_label(), "Original");
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("developed aside"));
        let edit = panel(&state, &app);
        draw(
            &mut state.borrow_mut(),
            &app,
            &edit,
            &View::blank(),
            120,
            80,
        );
        assert!(!app.get_beside_busy(), "in hand");
        assert_eq!(app.get_status(), "Portra 400 onto 2 frames", "side by side");
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        assert_eq!(app.get_status(), "Original", "split");
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        assert_eq!(app.get_status(), "Portra 400 onto 2 frames");
        press(&app, "y");
        assert_eq!(app.get_status(), "Portra 400 onto 2 frames");
    }

    /// The view on and its Original drawn, split.
    fn split_and_drawn(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
        sharpened(app, state);
        press(app, "y");
        frame(state, app, worker);
        deliver_picture(app, waiting(state).expect("developed aside"));
        draw_a_frame(state, app);
        with_modifier(app, Key::Shift, || press(app, "Y"));
        assert_eq!(app.get_status(), "Original", "split");
    }

    /// Past the time a finished action's toast stays up (`toast`).
    fn past_the_fade() {
        i_slint_backend_testing::mock_elapsed_time(
            crate::toast::UP + std::time::Duration::from_millis(100),
        );
        slint::platform::update_timers_and_animations();
    }

    /// A finished action's word over the split view is a toast, and
    /// the status line keeps the view's word, not an empty line. Side
    /// by side, it keeps the edit's line.
    #[test]
    fn a_finished_word_leaves_the_views_word_up() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        split_and_drawn(&app, &state, &worker);
        crate::panel::plate::say_done(&mut state.borrow_mut(), &app, "preset saved");
        assert_eq!(state.borrow().window.toasts.texts(), ["preset saved"]);
        assert_eq!(app.get_status(), "Original", "split");
        past_the_fade();
        assert_eq!(app.get_status(), "Original", "split");
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        assert_eq!(app.get_status(), "", "side by side, the edit's line");
        crate::panel::plate::say_done(&mut state.borrow_mut(), &app, "preset saved");
        assert_eq!(app.get_status(), "", "side by side");
        past_the_fade();
        assert_eq!(app.get_status(), "", "side by side");
        crate::STATE.with(|s| *s.borrow_mut() = None);
    }

    /// The edit's landing with a finished action's word ("applied"):
    /// the word is a toast, and the split view's word is over the
    /// line the develop left, which says nothing.
    #[test]
    fn a_landings_finished_word_leaves_the_views_word_up() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        split_and_drawn(&app, &state, &worker);
        let edits = {
            let mut st = state.borrow_mut();
            st.develop.generation += 1;
            let said = crate::panel::plate::Said::Done("Muted Slide applied".into());
            crate::panel::plate::stash(&mut st, said);
            st.develop.generation
        };
        deliver_picture(&app, edits);
        assert_eq!(
            state.borrow().window.toasts.texts(),
            ["Muted Slide applied"]
        );
        assert_eq!(app.get_status(), "Original");
        past_the_fade();
        assert_eq!(app.get_status(), "Original");
        crate::STATE.with(|s| *s.borrow_mut() = None);
    }

    /// An undo takes a finished word's toast down, and the split
    /// view's word stays.
    #[test]
    fn a_finished_word_taken_down_leaves_the_word() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        split_and_drawn(&app, &state, &worker);
        let mut st = state.borrow_mut();
        crate::panel::plate::say_done(&mut st, &app, "preset saved");
        crate::panel::plate::take_down(&mut st, &app);
        assert!(st.window.toasts.texts().is_empty());
        assert_eq!(app.get_status(), "Original");
        drop(st);
        crate::STATE.with(|s| *s.borrow_mut() = None);
    }

    /// The bar runs while the Original is on its way, and stops with the
    /// view.
    #[test]
    fn the_bar_runs_while_the_original_is_on_its_way() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        // From the press, as the backslash's bar: before any frame is
        // drawn, which an idle window draws no more of until the
        // Original lands.
        assert!(app.get_beside_busy(), "from the press");
        frame(&state, &app, &worker);
        assert!(busy(&state.borrow()));
        // A frame drawn: the window's flag the bar reads is up, in
        // either layout, until the view goes.
        let draw_a_frame = |state: &Rc<Shared>| {
            let edit = panel(state, &app);
            draw(
                &mut state.borrow_mut(),
                &app,
                &edit,
                &View::blank(),
                120,
                80,
            );
        };
        draw_a_frame(&state);
        assert!(app.get_beside_busy(), "side by side");
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        draw_a_frame(&state);
        assert!(app.get_beside_busy(), "split");
        press(&app, "y");
        assert!(!busy(&state.borrow()));
        assert!(!app.get_beside_busy());
    }

    /// One Original a frame for both keys: Y's, developed, is the
    /// backslash's, which then develops nothing.
    #[test]
    fn ys_original_is_the_backslashs() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("developed aside"));
        press(&app, "y");
        press(&app, "\\");
        let st = state.borrow();
        assert!(st.develop.original.on);
        assert_eq!(st.develop.original.asked, None, "nothing developed");
    }

    /// And the backslash's is Y's.
    #[test]
    fn the_backslashs_original_is_ys() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "\\");
        let asked = state.borrow().develop.original.asked.expect("developed");
        deliver_picture(&app, asked);
        crate::panel::startup::land_pending(&mut state.borrow_mut(), &app);
        press(&app, "\\");
        {
            // The edit's develop up again, all in.
            let mut st = state.borrow_mut();
            st.develop.pending = None;
            st.develop.drawn_generation = st.develop.generation;
        }
        press(&app, "y");
        frame(&state, &app, &worker);
        assert!(
            state.borrow().develop.beside.asked.is_none(),
            "nothing developed"
        );
        assert!(in_hand_now(&state, &app));
    }

    /// An edit of the light alone: the backslash, too, takes the edit's
    /// develop as the Original's and develops nothing.
    #[test]
    fn the_backslash_shares_the_edits_develop_too() {
        let (app, state, _worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        press(&app, "\\");
        let st = state.borrow();
        assert!(st.develop.original.on);
        assert_eq!(st.develop.original.asked, None, "nothing developed");
    }

    /// Where the backslash's Original kept goes (a profile or a look
    /// moved, a model arrived, the file read again), the view's goes
    /// with it and is asked for again.
    #[test]
    fn the_original_goes_where_the_backslashs_goes() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("asked"));
        assert!(in_hand_now(&state, &app));
        crate::panel::original::drop_picture(&mut state.borrow_mut());
        assert!(!in_hand_now(&state, &app));
        frame(&state, &app, &worker);
        assert!(waiting(&state).is_some(), "asked again");
    }

    /// The backslash in the view leaves it, rather than turn the edit's
    /// half into a second Original.
    #[test]
    fn the_backslash_leaves_the_view() {
        let (app, state, _worker) = developed_frame();
        press(&app, "y");
        assert!(app.get_beside_on());
        press(&app, "\\");
        assert!(!app.get_beside_on());
        assert!(!state.borrow().develop.beside.on);
        assert!(!state.borrow().develop.original.on, "no Original in place");
        assert!(!app.get_original_on());
        // And on its own, the backslash is the backslash again.
        press(&app, "\\");
        assert!(state.borrow().develop.original.on);
    }

    /// A frame drawn with the view on, through a blank view.
    fn draw_a_frame(state: &Rc<Shared>, app: &App) {
        let edit = panel(state, app);
        draw(&mut state.borrow_mut(), app, &edit, &View::blank(), 120, 80);
    }

    /// Y and the Original up and drawn, on a device: the view ready.
    fn original_up(app: &App, state: &Rc<Shared>, worker: &Worker) {
        sharpened(app, state);
        press(app, "y");
        frame(state, app, worker);
        deliver_picture(app, waiting(state).expect("developed aside"));
        draw_a_frame(state, app);
        assert!(app.get_beside_ready(), "the Original up");
    }

    /// A raw edited through a DCP: beside the edit, the Original is
    /// drawn through the file's own profile, which it was developed
    /// through, and the edit through the DCP still.
    #[test]
    fn the_original_is_drawn_through_its_own_profile() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        let own = crate::testing::edited_through_a_dcp(&app, &state);
        // No file of the DCP is on disk for the develops to tell apart.
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("developed aside");
        deliver_picture_at(&app, asked, own);
        draw_a_frame(&state, &app);
        assert!(app.get_beside_ready(), "the Original up");
        let original = state.borrow().develop.beside.matrix.as_ref().unwrap().3;
        assert!(
            crate::testing::is_identity(&original),
            "the Original through the edit's profile: {original:?}"
        );
        let edit = crate::panel::picture::white_shown(&mut state.borrow_mut(), &app).1;
        assert!(crate::testing::is_identity(&edit), "the edit: {edit:?}");
    }

    /// The Original's pixels do not depend on the profile the edit names,
    /// by the backslash or by Y: edited through a DCP or through the
    /// file's own, it is one picture.
    #[test]
    fn the_original_is_one_picture_whatever_the_edits_profile() {
        let shot = |key: &str, dcp: bool| {
            let (app, state, worker) = developed_frame();
            let _unset = on_a_device(&state)?;
            let own = crate::testing::edited_through_a_dcp(&app, &state);
            if !dcp {
                let mut st = state.borrow_mut();
                let mut edit = st.develop.edit.clone();
                edit.camera.profile = greycard_edit::camera::ProfileChoice::Embedded;
                crate::panel::edit::show_edit(&st, &edit, &app, None);
                st.develop.edit = edit;
                st.develop.white_profile = None;
                st.develop.base_white = Some(own);
            }
            sharpened(&app, &state);
            press(&app, key);
            let split = key == "y";
            let asked = if split {
                frame(&state, &app, &worker);
                waiting(&state)
            } else {
                state.borrow().develop.original.asked
            };
            deliver_picture_at(&app, asked.expect("developed aside"), own);
            if split {
                draw_a_frame(&state, &app);
            } else {
                crate::panel::startup::land_pending(&mut state.borrow_mut(), &app);
            }
            let mut st = state.borrow_mut();
            let white = if split {
                st.develop.beside.matrix.as_ref().expect("drawn").3
            } else {
                assert!(original::shown(&st).is_some(), "the Original up");
                crate::panel::picture::white_shown(&mut st, &app).1
            };
            let (w, h) = st.develop.shown_size;
            let mut view = View::blank();
            view.zoom = 120.0 / w as f32;
            view.center = (w as f32 / 2.0, h as f32 / 2.0);
            view.plane = (w as f32, h as f32);
            view.frame_size = view.plane;
            view.white = white;
            let renderer = if split {
                st.develop.beside.renderer.as_mut()
            } else {
                st.develop.renderer.as_mut()
            }
            .expect("made");
            let (target, _) = renderer.render(120, 80, &view);
            Some(renderer.read_back(&target).expect("read back"))
        };
        let Some(plain) = shot("\\", false) else {
            return;
        };
        let colors: std::collections::HashSet<_> = plain.pixels().map(|p| p.0).collect();
        assert!(colors.len() > 50, "a picture: {} colors", colors.len());
        // One device a shot, so a rounding apart is none.
        let apart = |other: Option<image::RgbaImage>| {
            let other = other.expect("a device");
            let pairs = plain.as_raw().iter().zip(other.as_raw());
            pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap()
        };
        assert!(apart(shot("\\", true)) <= 1, "the backslash, under a DCP");
        assert!(apart(shot("y", false)) <= 1, "Y");
        assert!(apart(shot("y", true)) <= 1, "Y, under a DCP");
    }

    /// The edit's own develop failing: no Original comes over it, so the
    /// bar stops, the failure stays on the status line, and the view
    /// shows nothing it does not have.
    #[test]
    fn a_failed_develop_of_the_edit_stops_the_bar() {
        let (app, state, _worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        assert!(app.get_beside_busy());
        let generation = state.borrow().develop.generation;
        crate::panel::deliver::deliver(
            &app,
            crate::worker::Outcome::Failed {
                generation,
                message: "unreadable".into(),
            },
        );
        draw_a_frame(&state, &app);
        assert!(!app.get_beside_busy(), "the bar stops");
        assert!(!app.get_beside_ready(), "no empty view");
        assert_eq!(app.get_status(), "failed: unreadable");
    }

    /// A failed aside, or one let go for the card: no view of an Original
    /// that is not there, and no bar for one that is not coming.
    #[test]
    fn no_empty_view_after_a_failure_or_a_loan() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let asked = waiting(&state).expect("asked");
        crate::panel::deliver::deliver(
            &app,
            crate::worker::Outcome::Failed {
                generation: asked,
                message: "no such frame".into(),
            },
        );
        draw_a_frame(&state, &app);
        assert!(!app.get_beside_ready() && !app.get_beside_busy(), "failed");
        press(&app, "y");
        press(&app, "y");
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("asked again"));
        draw_a_frame(&state, &app);
        assert!(app.get_beside_ready());
        crate::panel::original::let_go_for_card(&mut state.borrow_mut(), None, false);
        draw_a_frame(&state, &app);
        assert!(!app.get_beside_ready() && !app.get_beside_busy(), "let go");
    }

    /// Y again on a frame whose Original is in hand shows it at once:
    /// no bar, no word on the status line, no frame of the edit alone.
    #[test]
    fn y_again_shows_the_original_at_once() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        original_up(&app, &state, &worker);
        press(&app, "y");
        press(&app, "y");
        assert!(app.get_beside_ready(), "at once");
        assert!(!app.get_beside_busy());
        assert_eq!(app.get_status(), "Portra 400 onto 2 frames");
    }

    /// A history row under the pointer with another lens drawing leaves
    /// the Original up, matched to the panel's edit, not the row's.
    #[test]
    fn a_history_row_under_the_pointer_leaves_the_view() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        original_up(&app, &state, &worker);
        let mut row = panel(&state, &app);
        row.lens.manual = -0.05;
        state.borrow_mut().develop.peek = Some(row);
        draw_a_frame(&state, &app);
        assert!(app.get_beside_ready(), "still up");
        assert!(!app.get_beside_busy(), "no bar");
    }

    /// The feedback while the Original builds is the backslash's, and it
    /// is on screen, not only asked for: the edit's status line says
    /// "Original" with its bar laid out, the edit alone, no empty pane;
    /// once the Original is drawn, the bar goes and the pane shows.
    #[test]
    fn the_status_lines_bar_runs_over_the_edit_while_the_original_builds() {
        use i_slint_backend_testing::ElementHandle;
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        let element = |id: &str| ElementHandle::find_by_element_id(&app, id).next();
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        draw_a_frame(&state, &app);
        crate::testing::settle(&app);
        assert_eq!(app.get_status(), "Original");
        assert!(element("Viewport::busy-bar").is_some(), "the bar on screen");
        assert!(element("App::beside-pane").is_none(), "the edit alone");
        deliver_picture(&app, waiting(&state).expect("developed aside"));
        draw_a_frame(&state, &app);
        crate::testing::settle(&app);
        assert!(element("Viewport::busy-bar").is_none(), "the bar gone");
        assert!(element("App::beside-pane").is_some(), "the view shown");
        assert_eq!(app.get_status(), "Portra 400 onto 2 frames");
    }

    /// The edit's own develop failed, before Y or between two: Y brings
    /// no bar for an Original that cannot come over it, and the failure
    /// stays on the status line.
    #[test]
    fn a_failed_develop_of_the_edit_brings_no_bar_on_y() {
        let (app, state, _worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        let generation = state.borrow().develop.generation;
        crate::panel::deliver::deliver(
            &app,
            crate::worker::Outcome::Failed {
                generation,
                message: "unreadable".into(),
            },
        );
        press(&app, "y");
        draw_a_frame(&state, &app);
        assert!(!app.get_beside_busy(), "no bar after a failure before Y");
        assert_eq!(app.get_status(), "failed: unreadable");
        press(&app, "y");
        press(&app, "y");
        draw_a_frame(&state, &app);
        assert!(!app.get_beside_busy(), "nor after Y off and on");
        assert_eq!(app.get_status(), "failed: unreadable");
    }

    /// The Original's look is read for the frame it is of: the next
    /// frame, its start the same, has its own read.
    #[test]
    fn the_originals_look_is_read_for_its_frame() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        original_up(&app, &state, &worker);
        let read_for = |state: &Rc<Shared>| {
            let st = state.borrow();
            st.develop
                .beside
                .look
                .as_ref()
                .map(|((frame, ..), _)| frame.clone())
        };
        assert_eq!(read_for(&state), state.borrow().key_of(0));
        app.invoke_select(1);
        develop_up(&app, &state);
        {
            // The device's picture's size, as `on_a_device` has it.
            let mut st = state.borrow_mut();
            st.develop.shown_size = (96, 64);
            st.develop.source_size = (96, 64);
            st.develop.image_size = (96, 64);
        }
        sharpened(&app, &state);
        frame(&state, &app, &worker);
        deliver_picture(&app, waiting(&state).expect("its own asked"));
        draw_a_frame(&state, &app);
        assert_eq!(read_for(&state), state.borrow().key_of(1));
    }

    /// An Original asked for of a frame left, landing after, is not kept
    /// for the frame on show, nor kept at all.
    #[test]
    fn a_frame_lefts_original_landing_after_is_let_go() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        frame(&state, &app, &worker);
        let left = waiting(&state).expect("asked");
        app.invoke_select(1);
        assert!(waiting(&state).is_none(), "let go with the frame");
        deliver_picture(&app, left);
        assert_eq!(
            crate::panel::original::kept_by_test(&state.borrow()),
            (false, false),
            "nothing kept"
        );
    }

    /// Cull draws no develop: the view goes off, and its renderer and
    /// the Original on it with it.
    #[test]
    fn cull_lets_the_views_renderer_go() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        original_up(&app, &state, &worker);
        assert!(kept_by_test(&state.borrow()));
        crate::panel::cull::enter_cull(&mut state.borrow_mut(), &app, 1);
        assert!(!app.get_beside_on());
        assert!(!kept_by_test(&state.borrow()), "its renderer let go");
    }

    /// Once shown, the view stays laid out while the next Original is on
    /// its way (here a lens drawing's): its pane the canvas, the edit's
    /// status line saying "Original" with its bar, no jump to the edit
    /// alone and back.
    #[test]
    fn the_view_stays_laid_out_while_the_next_original_builds() {
        let (app, state, worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        original_up(&app, &state, &worker);
        {
            let mut st = state.borrow_mut();
            let mut edit = st.develop.edit.clone();
            edit.lens.manual = -0.05;
            crate::panel::edit::show_edit(&st, &edit, &app, None);
            st.develop.edit = edit;
        }
        draw_a_frame(&state, &app);
        assert!(app.get_beside_busy(), "the next on its way");
        assert!(app.get_beside_ready(), "still laid out");
        assert_eq!(app.get_status(), "Original");
    }

    /// A timing run waits only for an Original that is coming: not over
    /// an edit's develop that failed.
    #[test]
    fn a_timing_run_waits_only_for_an_original_coming() {
        let (app, state, _worker) = developed_frame();
        let Some(_unset) = on_a_device(&state) else {
            return;
        };
        sharpened(&app, &state);
        press(&app, "y");
        assert!(waits(&state.borrow()), "on its way");
        let generation = state.borrow().develop.generation;
        crate::panel::deliver::deliver(
            &app,
            crate::worker::Outcome::Failed {
                generation,
                message: "unreadable".into(),
            },
        );
        assert!(!waits(&state.borrow()), "none coming");
    }

    /// Shift+Y with a tool in hand switches nothing unseen.
    #[test]
    fn shift_y_with_a_tool_in_hand_switches_nothing() {
        let (app, _state, _worker) = developed_frame();
        app.set_crop_mode(true);
        slint::platform::update_timers_and_animations();
        with_modifier(&app, Key::Shift, || press(&app, "Y"));
        assert!(!app.get_beside_split());
        assert!(!app.get_beside_on());
    }

    /// The keys are on the sheet, and may be bound to others.
    #[test]
    fn the_keys_are_on_the_sheet() {
        let line = |action| {
            crate::keys::TABLE
                .iter()
                .flat_map(|g| g.lines.iter())
                .find(|b| b.action == Some(action))
                .expect("the line")
        };
        assert_eq!(line("before-after").chords, &["Y"]);
        assert_eq!(
            line("before-after").does,
            "Show the original beside the edit, and back"
        );
        assert_eq!(line("before-after-layout").chords, &["Shift+Y"]);
        assert_eq!(line("before-after-layout").does, "Side by side or split");
    }

    /// The Original's look table is read off the window's thread, and the
    /// Original is not drawn until it is in.
    #[test]
    fn the_original_waits_for_its_table_and_the_window_does_not() {
        use greycard_edit::look::{LookLut, LutChoice};
        let here = crate::testing::LooksHere::new("beside");
        here.put("Grey");
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        let edit = Edit {
            look_lut: LookLut {
                enabled: true,
                lut: LutChoice::Named("Grey".into()),
                strength: 1.0,
            },
            ..Edit::default()
        };
        let kind = finish::Source::default();
        let touched = greycard_edit_io::disk::touches_here();
        assert!(read_look(&mut state.borrow_mut(), &edit, kind).is_none());
        while state.borrow().develop.by_name.out() {
            crate::panel::assets::land_next(&state, &app);
        }
        let look = read_look(&mut state.borrow_mut(), &edit, kind).expect("in");
        assert!(look.look.is_some());
        assert_eq!(greycard_edit_io::disk::touches_here(), touched);
    }
}
