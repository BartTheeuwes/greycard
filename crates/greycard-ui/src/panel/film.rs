//! The FILM section: the film simulation's switch, its two stocks (the
//! paper standing down for a slide, which is scanned), the filter in
//! front of the lens, the film's format, its Exposure, and how much of
//! its halation and its grain, the grain's luma and chroma apart where
//! they are split, between the panel and the edit
//! (`greycard_edit::Film`, the engine's `film`).
//!
//! The section's controls show only where the film data is on this
//! machine, read on a thread at start ([`install`]); without it the
//! section offers its download (`panel::film_data`). An edit records its stocks
//! and the grey match of the pair at its first change ([`read`]), so a
//! later change of the defaults never moves it. A stock the data lacks
//! (a sidecar from elsewhere) is kept, named by its id, and the picture
//! renders without the film; the display curve and the look then act
//! as ever (`film-known`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use greycard_edit::{Film, FilmFormat, LensFilter};
use greycard_engine::film::{self, Pack};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::{App, MenuOption, STATE, State};

/// A pairing: the negative's id and the paper's.
type Pair = (String, String);
/// A file and the size it develops at, none until known.
type PanelFrame = (PathBuf, Option<(u32, u32)>);

thread_local! {
    /// The pack the window offers the section from, once read
    /// ([`offer`]): the window's own, so the window never waits on the
    /// engine's read of it.
    static PACK: RefCell<Option<Arc<Pack>>> = const { RefCell::new(None) };
    /// The grey matches the window has asked for and not had back, by
    /// pairing, each with the thread's answer to come.
    static ASKED: RefCell<HashMap<Pair, Receiver<Result<f32, String>>>> =
        RefCell::new(HashMap::new());
    /// The panel's file and the size it develops at, once known
    /// ([`panel_frame`]): what a first switch-on picks the format by.
    static FRAME: RefCell<Option<PanelFrame>> = const { RefCell::new(None) };
    /// The timer that looks for the answers while any is out.
    static LOOKS: slint::Timer = slint::Timer::default();
}

/// How often the window looks for a match's answer.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(30);

/// Read the film data on a thread nothing waits for, then offer the
/// section and its menus ([`offer`]), or, with no data, its download
/// (`film_data::show`).
pub(crate) fn install(app: &App) {
    let app = app.as_weak();
    std::thread::spawn(move || {
        let pack = film::pack();
        // Keys the window made while the read was out (salted, keyed as
        // neither film on nor off) are read again now it has answered.
        let salted = film::take_salted();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = app.upgrade() {
                answered(&app, pack, salted);
            }
        });
    });
}

/// The start's read of the film data answered, on the window's thread:
/// keys made while it was out read again, and the section offered from
/// the pack, or its download offered without one.
pub(crate) fn answered(app: &App, pack: Option<Arc<Pack>>, salted: bool) {
    let state = STATE.with(|s| s.borrow().clone());
    if salted
        && let Some(state) = &state
        && let Ok(mut st) = state.try_borrow_mut()
    {
        crate::edited::film_moved(&mut st);
    }
    if let Some(pack) = pack {
        offer(app, pack);
    }
    match state.as_ref().map(|s| s.try_borrow()) {
        Some(Ok(st)) => crate::panel::film_data::show(&st, app),
        Some(Err(_)) => {
            tracing::warn!("film: the state was busy as the data's read answered; no offer shown")
        }
        None => {}
    }
}

/// The pack the window offers the section from, once [`offer`]ed.
fn pack_here() -> Option<Arc<Pack>> {
    PACK.with(|p| p.borrow().clone())
}

/// Offer the section from `pack`: its menus, and the open frame's
/// stocks named.
pub(crate) fn offer(app: &App, pack: Arc<Pack>) {
    app.set_film_negatives(ModelRc::new(VecModel::from(options(&film::films(&pack)))));
    app.set_film_papers(ModelRc::new(VecModel::from(options(&film::papers(&pack)))));
    PACK.with(|p| *p.borrow_mut() = Some(pack));
    app.set_film_available(true);
    show_stocks(app, &current(app));
}

/// A stock menu's lines: the stocks by group (`film::grouped`), each
/// group under a heading where the menu has more than one; a heading
/// is a line nothing picks.
fn options(stocks: &[film::Stock]) -> Vec<MenuOption> {
    let groups = film::grouped(stocks);
    let headed = groups.len() > 1;
    let mut out = Vec::new();
    for (kind, group) in groups {
        if headed {
            out.push(MenuOption {
                key: SharedString::new(),
                label: heading(kind).into(),
                head: true,
            });
        }
        out.extend(group.into_iter().map(|s| MenuOption {
            key: s.id.into(),
            label: s.name.into(),
            head: false,
        }));
    }
    out
}

/// The heading over a group of stocks in the film and paper menus.
fn heading(kind: film::Kind) -> String {
    use film::Kind;
    match kind {
        // Film tab: a heading in the film stock menu over the color negative films
        Kind::ColorNegative => crate::tr!("COLOR NEGATIVE"),
        // Film tab: a heading in the film stock menu over the slide films
        Kind::Slide => crate::tr!("SLIDE"),
        // Film tab: a heading in the paper menu over the color papers
        Kind::Paper => crate::tr!("PAPER"),
        // Film tab: a heading in the paper menu over the color print films
        Kind::PrintFilm => crate::tr!("PRINT FILM"),
        // Film tab: a heading in the film stock and paper menus over the black and white stocks
        Kind::BlackAndWhite => crate::tr!("BLACK AND WHITE"),
    }
}

/// The film as the panel holds it now, its base the edit's.
fn current(app: &App) -> Film {
    let base = STATE
        .with(|s| s.borrow().clone())
        .and_then(|s| s.try_borrow().ok().map(|st| st.develop.edit.film.base));
    Film {
        enabled: app.get_film_enabled(),
        negative: app.get_film_negative().into(),
        paper: app.get_film_paper().into(),
        base: base.flatten(),
        ..Film::default()
    }
}

/// Whether `film` stands as `start` has it: nothing for the section's
/// reset to do, and no dot for its tool. Both off is that, whatever
/// each keeps: switched on once, an edit keeps the stocks and the base
/// recorded then for the next switch-on, and off they render nothing.
pub(crate) fn stands_as(film: &Film, start: &Film) -> bool {
    film == start || !(film.enabled || start.enabled)
}

/// `film` on the panel.
pub(crate) fn show(app: &App, film: &Film) {
    app.set_film_enabled(film.enabled);
    app.set_film_exposure(film.exposure);
    app.set_film_halation(film.halation_held());
    app.set_film_grain(film.grain_held());
    app.set_film_grain_split(film.grain_color_held().is_some());
    app.set_film_grain_chroma(film.grain_color_held().unwrap_or(film.grain_held()));
    app.set_film_filter(film.filter.name().into());
    app.set_film_format(film.format.name().into());
    show_stocks(app, film);
}

/// The stocks of `film` on the panel, by their names, and whether the
/// develop can print them (`film-known`): the data has both, and the
/// pair has a base recorded or a grey match that did not fail. A stock
/// not chosen yet shows what a switch-on picks.
pub(crate) fn show_stocks(app: &App, film: &Film) {
    app.set_film_negative(SharedString::from(film.negative.as_str()));
    app.set_film_paper(SharedString::from(film.paper.as_str()));
    let Some(pack) = pack_here() else {
        return;
    };
    let negative = if film.negative.is_empty() {
        film::default_negative(&pack).unwrap_or_default()
    } else {
        film.negative.clone()
    };
    let paper = if film.paper.is_empty() {
        film::default_paper(&pack, &negative).unwrap_or_default()
    } else {
        film.paper.clone()
    };
    app.set_film_negative_name(film::name_of(&pack, &negative).into());
    let scanned = film::scans(&pack, &negative);
    app.set_film_scanned(scanned);
    app.set_film_one_color(film::one_color(&pack, &negative, &paper));
    app.set_film_paper_name(film::name_of(&pack, &paper).into());
    let matched = film.base_held().is_some()
        || !matches!(film::base_known(&pack, &negative, &paper), Some(Err(_)));
    app.set_film_known(
        film::offers(&pack, &negative) && (scanned || film::offers(&pack, &paper)) && matched,
    );
}

/// The panel is cell `c`'s, or no file's: the frame a first switch-on of
/// the film picks its format by.
pub(crate) fn panel_frame(st: &State, c: Option<usize>) {
    let frame = c.and_then(|c| st.path_at(c)).map(|p| {
        let size = crate::panel::browser::known_raw_size(st, p);
        (p.clone(), size)
    });
    FRAME.with(|f| *f.borrow_mut() = frame);
}

/// The format the panel's frame picks by its size, 35 mm where its file
/// will not say. A size the open has not said yet is read from the
/// file's header here, once: it is wanted for the switch just pressed.
fn picked_format() -> FilmFormat {
    FRAME.with(|f| {
        let mut f = f.borrow_mut();
        let Some((path, size)) = f.as_mut() else {
            return FilmFormat::default();
        };
        if size.is_none() {
            *size = crate::preset_fit::raw_size(path);
        }
        size.map_or_else(FilmFormat::default, film::format_for)
    })
}

/// The film as the panel holds it, over `base`'s: `base` itself where
/// nothing moved, so opening a frame records nothing. The first change
/// names the stocks a switch-on picks where none is named yet; a pair
/// newly chosen, or one with no base, takes the grey match's stops for
/// it where the match is found already, and none where it is not: the
/// match is asked of a thread of its own ([`ask`]), never made here,
/// and written into the edit when it comes back ([`landed`]); the
/// develop matches the pair itself meanwhile. The menus offer only the
/// data's stocks. With the stocks goes the format the picture's size
/// picks, on the panel at once so that the next read has it too.
pub(crate) fn read(app: &App, base: &Film) -> Film {
    let mut f = Film {
        enabled: app.get_film_enabled(),
        negative: app.get_film_negative().into(),
        paper: app.get_film_paper().into(),
        base: base.base,
        exposure: crate::panel::edit::read_at(app.get_film_exposure(), base.exposure, 100.0),
        filter: LensFilter::from_name(&app.get_film_filter()),
        format: FilmFormat::from_name(&app.get_film_format()),
        ..base.clone()
    };
    // An amount not moved keeps the form the edit has it in, a file's
    // written by hand among them, so opening a frame records nothing.
    let read_at = crate::panel::edit::read_at;
    let halation = read_at(app.get_film_halation(), base.halation_held(), 100.0);
    if halation != base.halation_held() {
        f.set_halation(halation);
    }
    let grain = read_at(app.get_film_grain(), base.grain_held(), 100.0);
    if grain != base.grain_held() {
        f.set_grain(grain);
    }
    let was = base.grain_color_held();
    let color = app.get_film_grain_split().then(|| {
        read_at(
            app.get_film_grain_chroma(),
            was.unwrap_or(base.grain_held()),
            100.0,
        )
    });
    if color != was {
        f.set_grain_color(color);
    }
    if f == *base {
        return f;
    }
    let Some(pack) = pack_here() else {
        return f;
    };
    if !base.chosen() && f.format == FilmFormat::default() {
        f.format = picked_format();
        app.set_film_format(f.format.name().into());
    }
    if f.negative.is_empty() {
        f.negative = film::default_negative(&pack).unwrap_or_default();
    }
    if f.paper.is_empty() {
        f.paper = film::default_paper(&pack, &f.negative).unwrap_or_default();
    }
    let moved = f.negative != base.negative || f.paper != base.paper;
    if !f.negative.is_empty() && !f.paper.is_empty() && (moved || f.base.is_none()) {
        f.base = match film::base_known(&pack, &f.negative, &f.paper) {
            Some(Ok(b)) => Some(b),
            Some(Err(_)) => None,
            None => {
                ask(app, &pack, &f.negative, &f.paper);
                None
            }
        };
    }
    f
}

/// Whether the panel's step is to wait for a match still out: the
/// edit's film acts with no base, and its pair's match was asked for.
/// The save holds its step until it comes back, so the base lands in
/// the step of the change that asked for it, not in one of its own.
pub(crate) fn waits(film: &Film) -> bool {
    film.acts()
        && film.base.is_none()
        && ASKED.with(|a| {
            a.borrow()
                .contains_key(&(film.negative.clone(), film.paper.clone()))
        })
}

/// Ask a thread of its own for the grey match of `negative` on `paper`,
/// once while it is out; [`landed`] takes the answer on the window's
/// thread.
fn ask(app: &App, pack: &Arc<Pack>, negative: &str, paper: &str) {
    let pair = (negative.to_string(), paper.to_string());
    if ASKED.with(|a| a.borrow().contains_key(&pair)) {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let (pack, (n, p)) = (pack.clone(), pair.clone());
    std::thread::spawn(move || {
        let found = std::panic::catch_unwind(|| film::base_for(&pack, &n, &p))
            .unwrap_or_else(|_| Err("the match panicked".into()));
        let _ = tx.send(found);
        #[cfg(test)]
        SENT.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((pack.id(), n, p));
    });
    ASKED.with(|a| a.borrow_mut().insert(pair, rx));
    let app = app.as_weak();
    LOOKS.with(|t| {
        if !t.running() {
            t.start(slint::TimerMode::Repeated, LOOK_EVERY, move || {
                if let Some(app) = app.upgrade() {
                    look(&app);
                }
            });
        }
    });
}

/// Each match whose answer [`ask`]'s thread has sent, by the pack's id
/// and the pairing: what a test waits on before it runs the timers.
#[cfg(test)]
static SENT: std::sync::Mutex<Vec<(String, String, String)>> = std::sync::Mutex::new(Vec::new());

/// The answers come back so far, each [`landed`]; the timer stopped
/// once none is out.
fn look(app: &App) {
    let back: Vec<(Pair, Result<f32, String>)> = ASKED.with(|a| {
        let mut a = a.borrow_mut();
        let mut back = Vec::new();
        a.retain(|pair, rx| match rx.try_recv() {
            Ok(found) => {
                back.push((pair.clone(), found));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                back.push((pair.clone(), Err("no answer".into())));
                false
            }
        });
        if a.is_empty() {
            LOOKS.with(slint::Timer::stop);
        }
        back
    });
    for (pair, found) in back {
        landed(app, &pair, found);
    }
}

/// A pair's match back: written into the edit in hand where its film is
/// that pair with no base and its step is still to be recorded (the
/// save waits on it, [`waits`]); else left for the next change of the
/// film to take ([`read`]). Either way the panel says whether the pair
/// prints.
///
/// The step is still to be recorded while the save timer runs, or
/// while the frame's current state is not the panel's film: a save
/// whose time came in the same pass of the timers as this look is no
/// longer running, though its callback is still to come (Slint marks
/// every timer due in a pass stopped before it calls any), and asked
/// only of the timer, the base was let go and the step recorded
/// without it.
fn landed(app: &App, (negative, paper): &Pair, found: Result<f32, String>) {
    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    let Ok(mut st) = state.try_borrow_mut() else {
        return;
    };
    let unrecorded = st.develop.save_timer.running()
        || st
            .current
            .and_then(|c| st.line(c))
            .is_some_and(|l| l.current().film != st.develop.edit.film);
    if let Ok(b) = found
        && unrecorded
    {
        // Into the panel as the last change left it too: a change since
        // that moves another setting records that one's step, which the
        // base is of, and not the change's own.
        crate::panel::edit::landed_under_panel(&mut st, |e| {
            if e.film.negative == *negative && e.film.paper == *paper && e.film.base.is_none() {
                e.film.base = Some(b);
            }
        });
    }
    show_stocks(app, &st.develop.edit.film.clone());
}

#[cfg(test)]
mod tests;
