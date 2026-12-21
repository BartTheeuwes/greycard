//! The film data in Settings' Models category and in the Film tab's
//! FILM section while the data is not here: its line as a model's
//! (what it is, its licenses, its source, its size, and where it
//! stands), its Download, and its download's row on the jobs list,
//! which its Stop ends (`greycard_engine::film_fetch`). Both places
//! show the one line and press the one Download ([`fetch`]); nothing
//! else fetches it. The one download is the pack and the black and
//! white profiles (`film_fetch::ENTRIES`); the data is here only with
//! both ([`here`]), so a pack read without the profiles is offered the
//! download again, for what is missing, while its stocks act. Once
//! anything lands the pack is read again on the worker's side, and the
//! FILM section's controls take the offer's place as at a start with
//! the data there (`panel::film::install`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_engine::film_fetch;
use greycard_engine::film_fetch::FileLicense;

use crate::panel::models::{brief, not_fetched, size_words};
use crate::{App, ModelLine, State, tr};

/// The film data's download, as it stands.
#[derive(Debug, Default)]
pub(crate) struct FilmFetch {
    /// The download under way: its stop, and how far, in percent.
    pub(crate) coming: Option<(Arc<AtomicBool>, u8)>,
    /// The last download's failure, in brief.
    pub(crate) failed: Option<String>,
    /// A download landed whole this session.
    pub(crate) landed: bool,
    /// The pack was read when the download under way was asked for.
    pub(crate) had_pack: bool,
    /// What a test sent the worker, in place of the worker.
    #[cfg(test)]
    pub(crate) sent: usize,
}

/// Whether the data can be offered: every file's license known and a
/// source to fetch it from. A test may say not.
fn offerable() -> bool {
    #[cfg(test)]
    if NOT_OFFERED.with(std::cell::Cell::get) {
        return false;
    }
    film_fetch::offerable()
}

/// The pack as the engine has read it, never waiting. A test may hand
/// in its own.
fn loaded() -> Option<Arc<greycard_engine::film::Pack>> {
    #[cfg(test)]
    if let Some(read) = READ.with(|r| r.borrow().clone()) {
        return read;
    }
    greycard_engine::film::pack_if_loaded()
}

/// Whether the film data is all here: a download of it landed whole,
/// or the pack as read holds every entry (`film_fetch::complete`). A
/// pack read without the black and white profiles is not.
fn here(st: &State) -> bool {
    st.sheets.film.landed || film_fetch::complete(loaded().as_deref())
}

#[cfg(test)]
thread_local! {
    /// The data taken as not offerable, for a test on this thread.
    static NOT_OFFERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The pack as read, for a test on this thread, over the engine's.
    static READ: std::cell::RefCell<Option<Option<Arc<greycard_engine::film::Pack>>>> =
        const { std::cell::RefCell::new(None) };
}

/// The name the line and the jobs list give the data: its own, less
/// its author's.
fn short() -> &'static str {
    film_fetch::ENTRY
        .name
        .split(" (")
        .next()
        .unwrap_or(film_fetch::ENTRY.name)
}

/// The licenses for the line: the profiles', then the rest's, saying
/// when it is the repository's rather than the files' own.
fn licenses() -> String {
    match film_fetch::licenses() {
        (Some(FileLicense::Known(profiles)), Some(FileLicense::Repository(rest))) => {
            // Settings, Models: the film data's licenses. The first is
            // the film and paper profiles' own; the second is the
            // license of the repository the other files sit in, which
            // state none of their own
            tr!(
                "Profiles {profiles}; the rest under the repository's {rest}",
                profiles = profiles.name,
                rest = rest.name
            )
        }
        (a, b) => [a, b]
            .into_iter()
            .flatten()
            .filter_map(|l| l.license())
            .map(|l| l.name)
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// A size as a model's line gives it, to a tenth under a megabyte so the
/// black and white profiles alone are not "0 MB".
fn size_of(bytes: u64) -> String {
    if bytes < 950_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else {
        size_words(bytes)
    }
}

/// Megabytes for the status line: whole, or to a tenth when the
/// download is under one.
fn mb(bytes: u64, total: u64) -> String {
    if total < 950_000 {
        format!("{:.1}", bytes as f64 / 1e6)
    } else {
        ((bytes + 500_000) / 1_000_000).to_string()
    }
}

/// Where the data stands, in the words a model's line uses.
fn status(st: &State) -> String {
    let f = &st.sheets.film;
    if let Some((_, pct)) = &f.coming {
        return tr!("downloading {pct}%", pct = pct);
    }
    if here(st) {
        return tr!("in the store");
    }
    match &f.failed {
        Some(why) => tr!("failed: {why}", why = why),
        None => not_fetched(),
    }
}

/// The film data's line and its Download as they stand: shown with the
/// models' (`models::show`), and in the FILM section while the data is
/// not here, once the start's read of the store has answered
/// (`film-offered`, set from `film::install`). No line and no offer for
/// data that is not offered.
pub(crate) fn show(st: &State, app: &App) {
    if !offerable() {
        app.set_film_data_line(ModelLine::default());
        app.set_film_offered(false);
        return;
    }
    let host = film_fetch::host().unwrap_or_default();
    app.set_film_data_line(ModelLine {
        section: String::new().into(),
        name: film_fetch::ENTRY.name.into(),
        // Settings, Models: what the film data is, and the site it
        // comes from
        purpose: tr!(
            "Film and paper stocks for the Film section, from {host}",
            host = host
        )
        .into(),
        license: licenses().into(),
        size: size_of(film_fetch::bytes_wanted(loaded().as_deref())).into(),
        status: status(st).into(),
    });
    // Film section, while the film data is not here: what the data
    // is, and the site it comes from
    app.set_film_data_panel_purpose(tr!("Film and paper stocks, from {host}", host = host).into());
    app.set_film_data_fetch_label(tr!("Download").into());
    let had = here(st);
    // Not before the start's read of the store has answered, which may
    // find the data there.
    let read = greycard_engine::film::pack_read();
    app.set_film_data_fetch_enabled(read && !had && st.sheets.film.coming.is_none());
    app.set_film_offered(read);
}

/// The Download pressed: the data fetched on the worker's side, its
/// row on the jobs list as soon as it is asked for.
pub(crate) fn fetch(st: &mut State, app: &App) {
    if st.sheets.film.coming.is_some() || !offerable() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    st.sheets.film.coming = Some((stop.clone(), 0));
    st.sheets.film.failed = None;
    st.sheets.film.had_pack = loaded().is_some();
    tracing::info!(
        "film: downloading {} ({}) from {}",
        film_fetch::ENTRY.id,
        size_words(film_fetch::bytes()),
        film_fetch::host().unwrap_or_default()
    );
    if st.work.jobs.running_of(crate::jobs::Kind::Film).is_none() {
        st.work.jobs.start_work(
            // Jobs list: a model or runtime's download, by its name
            tr!("Download {}", short()),
            0,
            crate::jobs::Kind::Film,
            true,
        );
    }
    st.work.jobs.show(app);
    send(st, stop);
    show(st, app);
}

#[cfg(not(test))]
fn send(_st: &mut State, stop: Arc<AtomicBool>) {
    crate::WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(crate::worker::Job::FetchFilm { stop });
        }
    });
}

/// A test has no business with the network: the fetch is noted.
#[cfg(test)]
fn send(st: &mut State, _stop: Arc<AtomicBool>) {
    st.sheets.film.sent += 1;
}

/// The row's Stop: the download ends within a read, and says so as it
/// lands.
pub(crate) fn stop(st: &mut State, app: &App) {
    if let Some((stop, _)) = &st.sheets.film.coming {
        stop.store(true, Ordering::Relaxed);
        if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Film) {
            st.work.jobs.stopping(id);
            st.work.jobs.show(app);
        }
    }
}

/// The data coming: its line and its row by percent, and the status
/// line in MB as a model's.
pub(crate) fn progress(st: &mut State, app: &App, done: u64, total: u64) {
    let Some((_, was)) = &mut st.sheets.film.coming else {
        return;
    };
    let pct = ((done * 100 + total.max(1) / 2) / total.max(1)).min(99) as u8;
    if pct != *was {
        *was = pct;
        if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Film) {
            st.work
                .jobs
                .progress_of(id, pct as usize, 100, format!("{pct}%"));
            st.work.jobs.show(app);
        }
        show(st, app);
    }
    app.set_status(
        tr!(
            "downloading {name}: {done} of {total} MB",
            name = short(),
            // Rounded as the line's size is ([`size_of`]).
            done = mb(done, total),
            total = mb(total, total)
        )
        .into(),
    );
}

/// The download over: `failed` with why, or stopped, or not. Landed,
/// the FILM section is offered.
pub(crate) fn landed(st: &mut State, app: &App, failed: Option<&str>, stopped: bool) {
    st.sheets.film.coming = None;
    let id = st.work.jobs.running_of(crate::jobs::Kind::Film);
    // The pack came and the black and white profiles did not: the
    // pack's stocks act, and the download is offered again for the rest.
    if failed.is_some() && !st.sheets.film.had_pack && loaded().is_some() {
        tracing::info!("film: the pack is here, the black and white profiles are not");
        st.sheets.film.had_pack = true;
        arrived(st, app);
    }
    let line = match failed {
        None => {
            tracing::info!("film: the data is here");
            st.sheets.film.landed = true;
            crate::panel::plate::say_done(st, app, tr!("{name} is ready", name = short()));
            arrived(st, app);
            tr!("{} downloaded", short())
        }
        Some(_) if stopped => {
            tracing::info!("film: the download was stopped; nothing of the part under way kept");
            // The status bar's "downloading" ends with it.
            app.set_status("".into());
            not_fetched()
        }
        Some(message) => {
            tracing::error!("film: the data could not be fetched: {message}");
            st.sheets.film.failed = Some(brief(message));
            if let Some(id) = id {
                st.work.jobs.mark_failed(id);
            }
            let line = tr!("{} did not download: {}", short(), brief(message));
            app.set_status(line.clone().into());
            line
        }
    };
    if let Some(id) = id {
        st.work.jobs.finish(id, stopped && failed.is_some(), line);
        st.work.jobs.show(app);
    }
    show(st, app);
}

/// A pack newly read after a download: the FILM section offered from
/// it, keys moved, and the open frame's film developed again.
fn arrived(st: &mut State, app: &App) {
    crate::panel::film::install(app);
    // Pictures kept under the film-off keys of films that now act.
    crate::edited::film_moved(st);
    // The open frame's film, developed without it, develops again: once
    // the state is let go.
    if st.develop.edit.film.acts() {
        let app = slint::ComponentHandle::as_weak(app);
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(app) = app.upgrade() {
                app.invoke_develop_changed();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::deliver::deliver;
    use crate::worker::Outcome;
    use slint::Model as _;

    fn window() -> (App, std::rc::Rc<crate::Shared>) {
        // The start's read of the store, which a test's window does not
        // make: the test's cache holds no film data.
        greycard_engine::film::pack();
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        (app, state)
    }

    /// The line says what the data is, its two licenses (the
    /// repository's said as such), where it comes from, its size, and
    /// that it is not here; Download can be pressed.
    #[test]
    fn the_line_offers_the_data_with_its_licenses_and_source() {
        let (app, state) = window();
        show(&state.borrow(), &app);
        let line = app.get_film_data_line();
        assert_eq!(line.name, "spektrafilm (Andrea Volpato)");
        assert_eq!(
            line.license,
            "Profiles CC BY-SA 4.0; the rest under the repository's GPL-3.0-or-later"
        );
        assert!(
            line.purpose.ends_with("raw.githubusercontent.com"),
            "{}",
            line.purpose
        );
        assert_eq!(line.size, "13 MB");
        assert_eq!(line.status, not_fetched());
        assert_eq!(app.get_film_data_fetch_label(), tr!("Download"));
        assert!(app.get_film_data_fetch_enabled());
        // Shown with the models' lines.
        app.set_film_data_line(ModelLine::default());
        crate::panel::models::show(&mut state.borrow_mut(), &app);
        assert_eq!(app.get_film_data_line().size, "13 MB");
    }

    /// Download sends one fetch and puts a row on the jobs list with a
    /// Stop; the row and the line move by percent; landed, the row says
    /// so, the line says it is in the store, and Download is done with.
    #[test]
    fn a_download_is_a_row_that_lands() {
        let (app, state) = window();
        {
            let mut st = state.borrow_mut();
            fetch(&mut st, &app);
            fetch(&mut st, &app);
            assert_eq!(st.sheets.film.sent, 1, "one fetch at a time");
        }
        let row = |app: &App| app.get_jobs().row_data(0).expect("a row");
        assert_eq!(row(&app).phase, "running");
        assert!(row(&app).can_stop);
        assert_eq!(row(&app).progress, -1.0);
        assert!(!app.get_film_data_fetch_enabled());
        let total = film_fetch::bytes();
        deliver(
            &app,
            Outcome::FilmFetching {
                done: total / 2,
                total,
            },
        );
        assert!(row(&app).line.ends_with('%'), "{}", row(&app).line);
        assert_eq!(
            app.get_film_data_line().status,
            tr!("downloading {pct}%", pct = 50)
        );
        deliver(&app, Outcome::FilmFetched);
        assert_eq!(row(&app).phase, "done");
        assert_eq!(app.get_film_data_line().status, tr!("in the store"));
        assert!(!app.get_film_data_fetch_enabled());
        assert!(state.borrow().sheets.film.coming.is_none());
    }

    /// The data landed on an open raw whose edit carries a film: the
    /// open frame develops again (its last develop was without the
    /// film), and once the pack is offered to the window, as `install`
    /// offers the one the download read, the FILM section is there
    /// without a restart.
    #[test]
    fn a_film_waiting_on_the_data_develops_when_it_lands() {
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        app.set_raw_input(true);
        {
            let mut st = state.borrow_mut();
            st.develop.edit.film.enabled = true;
            st.develop.edit.film.negative = "test_film".into();
            st.develop.edit.film.paper = "test_paper".into();
            crate::panel::film::show(&app, &st.develop.edit.film);
        }
        app.set_panel_tab("Film".into());
        let section = |app: &App| {
            crate::testing::settle(app);
            crate::testing::count_id(app, "FilmSection::root") > 0
        };
        assert!(!section(&app));
        let before = state.borrow().develop.generation;
        deliver(&app, Outcome::FilmFetched);
        for _ in 0..20 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
            slint::platform::update_timers_and_animations();
        }
        assert!(
            state.borrow().develop.generation > before,
            "the open frame developed again"
        );
        crate::panel::film::offer(&app, greycard_engine::film::made_pack());
        assert!(section(&app), "the section without a restart");
    }

    /// The row's Stop sets the download's stop; its landing, stopped,
    /// ends the row stopped, not failed, and Download can be pressed
    /// again.
    #[test]
    fn the_rows_stop_stops_the_download() {
        let (app, state) = window();
        fetch(&mut state.borrow_mut(), &app);
        let total = film_fetch::bytes();
        deliver(
            &app,
            Outcome::FilmFetching {
                done: total / 3,
                total,
            },
        );
        assert!(!app.get_status().is_empty());
        let id = app.get_jobs().row_data(0).unwrap().id;
        app.invoke_job_stopped(id);
        let stop = state
            .borrow()
            .sheets
            .film
            .coming
            .as_ref()
            .unwrap()
            .0
            .clone();
        assert!(stop.load(Ordering::Relaxed));
        deliver(
            &app,
            Outcome::FilmFetchFailed {
                message: "stopped".into(),
                stopped: true,
            },
        );
        let row = app.get_jobs().row_data(0).unwrap();
        assert_eq!(row.phase, "stopped");
        assert!(!app.get_jobs_failed());
        assert_eq!(app.get_film_data_line().status, not_fetched());
        assert_eq!(app.get_status(), "", "no download said once stopped");
        assert!(app.get_film_data_fetch_enabled());
    }

    /// A download that fails ends its row failed with why, and the
    /// line says it failed; Download can be pressed again.
    #[test]
    fn a_failed_download_says_why() {
        let (app, state) = window();
        fetch(&mut state.borrow_mut(), &app);
        deliver(
            &app,
            Outcome::FilmFetchFailed {
                message: "fetching x: no network".into(),
                stopped: false,
            },
        );
        let row = app.get_jobs().row_data(0).unwrap();
        assert_eq!(row.phase, "failed");
        assert!(row.line.contains("no network"), "{}", row.line);
        assert!(app.get_film_data_line().status.contains("no network"));
        assert!(app.get_film_data_fetch_enabled());
        fetch(&mut state.borrow_mut(), &app);
        assert_eq!(state.borrow().sheets.film.sent, 2);
    }

    /// `f` with the pack as read taken to be `read`, on this thread.
    fn with_read<R>(read: Option<Arc<greycard_engine::film::Pack>>, f: impl FnOnce() -> R) -> R {
        READ.with(|r| *r.borrow_mut() = Some(read));
        let out = f();
        READ.with(|r| *r.borrow_mut() = None);
        out
    }

    /// A pack with every entry's files among its hashes, as one read
    /// with the black and white profiles has them.
    fn whole_pack() -> Arc<greycard_engine::film::Pack> {
        read_with(film_fetch::ENTRIES.len())
    }

    /// A pack with the first `n` entries' files among its hashes.
    fn read_with(n: usize) -> Arc<greycard_engine::film::Pack> {
        let mut pack = (*greycard_engine::film::made_pack()).clone();
        for entry in film_fetch::ENTRIES.iter().take(n) {
            for f in entry.files {
                pack.hashes.insert(f.path.into(), f.sha256.into());
            }
        }
        Arc::new(pack)
    }

    /// The pack read without the black and white profiles is not the
    /// data here: the line says not downloaded and Download can be
    /// pressed, for the rest. Read with them, it is in the store.
    #[test]
    fn a_pack_without_the_black_and_white_profiles_is_offered_again() {
        let (app, state) = window();
        with_read(Some(read_with(1)), || {
            show(&state.borrow(), &app);
            assert_eq!(app.get_film_data_line().status, not_fetched());
            assert!(app.get_film_data_fetch_enabled());
            // The rest's size, not the whole's.
            assert_eq!(app.get_film_data_line().size, "0.9 MB");
            fetch(&mut state.borrow_mut(), &app);
            assert_eq!(state.borrow().sheets.film.sent, 1);
        });
        deliver(&app, Outcome::FilmFetched);
        with_read(Some(whole_pack()), || {
            show(&state.borrow(), &app);
            assert_eq!(app.get_film_data_line().status, tr!("in the store"));
            assert!(!app.get_film_data_fetch_enabled());
            assert_eq!(app.get_film_data_line().size, "13 MB");
        });
        state.borrow_mut().sheets.film.landed = false;
        with_read(Some(whole_pack()), || {
            show(&state.borrow(), &app);
            assert_eq!(app.get_film_data_line().status, tr!("in the store"));
            assert!(!app.get_film_data_fetch_enabled());
        });
    }

    /// The pack came and the black and white profiles failed: the
    /// download ends failed, saying why, the pack is taken as arrived
    /// (once), and Download can be pressed again for the rest.
    #[test]
    fn a_download_whose_second_part_fails_keeps_the_first() {
        let (app, state) = window();
        with_read(None, || fetch(&mut state.borrow_mut(), &app));
        assert!(!state.borrow().sheets.film.had_pack);
        with_read(Some(greycard_engine::film::made_pack()), || {
            deliver(
                &app,
                Outcome::FilmFetchFailed {
                    message: "fetching profiles/kodak_trix.json: no network".into(),
                    stopped: false,
                },
            );
            let row = app.get_jobs().row_data(0).unwrap();
            assert_eq!(row.phase, "failed");
            assert!(state.borrow().sheets.film.had_pack, "the pack arrived");
            assert!(!state.borrow().sheets.film.landed);
            assert!(app.get_film_data_line().status.contains("no network"));
            assert!(app.get_film_data_fetch_enabled());
            fetch(&mut state.borrow_mut(), &app);
            assert_eq!(state.borrow().sheets.film.sent, 2);
            assert!(state.borrow().sheets.film.had_pack);
        });
    }

    /// The Models category's Download, found by its id and clicked,
    /// asks for the data once.
    #[test]
    fn the_settings_button_asks_for_the_data() {
        use slint::ComponentHandle as _;
        let (app, state) = window();
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 4000.0));
        app.set_settings_category("Models".into());
        app.invoke_settings_asked();
        crate::testing::settle(&app);
        assert_eq!(
            crate::testing::count_id(&app, "SettingsSheet::film-data-button"),
            1
        );
        crate::testing::click_id(&app, "SettingsSheet::film-data-button");
        crate::testing::settle(&app);
        assert_eq!(state.borrow().sheets.film.sent, 1);
        assert!(!app.get_film_data_fetch_enabled());
    }

    /// An open raw on the Film tab, the data not here and the start's
    /// read of the store answered, as `film::install` shows it.
    fn on_the_film_tab() -> (App, std::rc::Rc<crate::Shared>) {
        use slint::ComponentHandle as _;
        greycard_engine::film::pack();
        let app = crate::testing::window(1);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 4000.0));
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        app.set_raw_input(true);
        app.set_collapsed_film(false);
        show(&state.borrow(), &app);
        app.set_panel_tab("Film".into());
        crate::testing::settle(&app);
        (app, state)
    }

    fn built(app: &App, id: &str) -> bool {
        crate::testing::count_id(app, &format!("FilmSection::{id}")) > 0
    }

    fn in_place(app: &App) -> String {
        crate::testing::label_of(app, "FilmSection::film-fetch-status")
    }

    /// Without the data the Film tab and its strip button are there,
    /// and the FILM section offers the download in the controls'
    /// place, with Settings' line (name, what it is, licenses, size,
    /// where it stands). Its Download is Settings' own: one fetch, one
    /// row on the jobs list, Settings' button resting with it. The
    /// download's percent shows in place; landed and the pack offered,
    /// as `install` offers it, the controls take the offer's place.
    #[test]
    fn the_film_tab_offers_the_download_and_becomes_the_controls() {
        let (app, state) = on_the_film_tab();
        assert!(app.get_film_offered());
        assert!(
            crate::testing::keyed(&app, "StripIcon::root", "film").is_some(),
            "the tab's button without the data"
        );
        assert!(built(&app, "film-fetch-button"));
        assert!(!built(&app, "film-exposure-slider"));
        assert_eq!(
            crate::testing::label_of(&app, "FilmSection::film-fetch-button"),
            tr!("Download")
        );
        let line = app.get_film_data_line();
        assert!(line.license.contains("CC BY-SA 4.0"), "{}", line.license);
        assert_eq!(in_place(&app), format!("13 MB · {}", not_fetched()));
        assert_eq!(
            app.get_film_data_panel_purpose(),
            tr!(
                "Film and paper stocks, from {host}",
                host = film_fetch::host().unwrap_or_default()
            )
        );
        let button = i_slint_backend_testing::ElementHandle::find_by_element_id(
            &app,
            "FilmSection::film-fetch-button",
        )
        .next()
        .expect("the button");
        assert_eq!(
            button.accessible_description().unwrap_or_default(),
            line.name
        );

        crate::testing::click_id(&app, "FilmSection::film-fetch-button");
        crate::testing::settle(&app);
        assert_eq!(state.borrow().sheets.film.sent, 1);
        let row = app.get_jobs().row_data(0).expect("a row");
        assert_eq!(row.phase, "running");
        assert!(row.can_stop);
        assert!(!app.get_film_data_fetch_enabled(), "both Downloads rest");

        let total = film_fetch::bytes();
        deliver(
            &app,
            Outcome::FilmFetching {
                done: total / 2,
                total,
            },
        );
        assert_eq!(
            in_place(&app),
            format!("13 MB · {}", tr!("downloading {pct}%", pct = 50))
        );
        // The status bar rounds as the line's size does.
        let mb = |b: u64| (b + 500_000) / 1_000_000;
        assert_eq!(line.size, format!("{} MB", mb(total)));
        assert_eq!(
            app.get_status(),
            tr!(
                "downloading {name}: {done} of {total} MB",
                name = short(),
                done = mb(total / 2),
                total = mb(total)
            )
        );

        deliver(&app, Outcome::FilmFetched);
        crate::panel::film::offer(&app, greycard_engine::film::made_pack());
        crate::testing::settle(&app);
        assert!(
            built(&app, "film-exposure-slider"),
            "the controls, no restart"
        );
        assert!(!built(&app, "film-fetch-button"));
        assert_eq!(app.get_panel_tab(), "Film");
    }

    /// A failed download says so in place, briefly, and Download can
    /// be pressed again; the rest of why is the log's.
    #[test]
    fn a_failed_download_says_so_in_the_section() {
        let (app, state) = on_the_film_tab();
        crate::testing::click_id(&app, "FilmSection::film-fetch-button");
        deliver(
            &app,
            Outcome::FilmFetchFailed {
                message: "fetching x: no network".into(),
                stopped: false,
            },
        );
        crate::testing::settle(&app);
        assert_eq!(
            in_place(&app),
            format!("13 MB · {}", tr!("failed: {why}", why = "no network"))
        );
        assert!(!in_place(&app).contains("fetching x"));
        assert!(app.get_film_data_fetch_enabled());
        crate::testing::click_id(&app, "FilmSection::film-fetch-button");
        assert_eq!(state.borrow().sheets.film.sent, 2);
    }

    /// The start's read of the store answered with no data: the window
    /// is told as `film::install`'s closure tells it, and the Film tab's
    /// FILM section offers the download.
    #[test]
    fn the_starts_read_offers_the_download() {
        greycard_engine::film::pack();
        let app = crate::testing::window(1);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        app.set_raw_input(true);
        app.set_panel_tab("Film".into());
        assert!(!app.get_film_offered());
        assert_eq!(crate::testing::count_id(&app, "FilmSection::root"), 0);
        crate::panel::film::answered(&app, None, false);
        assert!(app.get_film_offered());
        assert_eq!(app.get_film_data_line().size, "13 MB");
        crate::testing::settle(&app);
        assert_eq!(crate::testing::count_id(&app, "FilmSection::root"), 1);
    }

    /// Data that cannot be offered (a license unstated, nowhere to
    /// fetch it from) has neither offer nor FILM section; the tab stays,
    /// for the NEGATIVE section.
    #[test]
    fn data_not_offered_keeps_the_film_section_away() {
        NOT_OFFERED.with(|n| n.set(true));
        let (app, state) = on_the_film_tab();
        assert!(!app.get_film_offered());
        assert_eq!(app.get_film_data_line().name, "");
        assert!(crate::testing::keyed(&app, "StripIcon::root", "film").is_some());
        assert_eq!(crate::testing::count_id(&app, "FilmSection::root"), 0);
        assert_eq!(crate::testing::count_id(&app, "NegativeSection::root"), 1);
        assert!(!built(&app, "film-fetch-button"));
        assert!(!built(&app, "film-exposure-slider"));
        fetch(&mut state.borrow_mut(), &app);
        assert_eq!(state.borrow().sheets.film.sent, 0);
        NOT_OFFERED.with(|n| n.set(false));
    }

    /// The offer in Settings, its download under way, and the Film
    /// tab before, during, and after the data lands, for the owner's eye,
    /// drawn by Slint's software renderer. Run with
    /// `GREYCARD_FILM_DATA_CAPTURES=DIR` and `--ignored`. No network:
    /// the landing is the worker's outcome, and the section's menus
    /// are filled as `panel::film::install` fills them from a pack.
    #[test]
    #[ignore]
    fn capture_the_film_data_offer() {
        use slint::ComponentHandle as _;
        let Some(dir) = std::env::var_os("GREYCARD_FILM_DATA_CAPTURES") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::testing::drawing_backend();
        greycard_engine::film::pack();
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        show(&state.borrow(), &app);
        let shot = |app: &App, name: &str, w: f32, h: f32| {
            app.window().set_size(slint::LogicalSize::new(w, h));
            for _ in 0..8 {
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
                crate::testing::settle(app);
            }
            let s = app.window().take_snapshot().expect("a drawing backend");
            image::RgbaImage::from_raw(s.width(), s.height(), s.as_bytes().to_vec())
                .unwrap()
                .save(dir.join(format!("{name}.png")))
                .unwrap();
        };
        app.set_panel_tab("Film".into());
        app.set_raw_input(true);
        app.set_collapsed_film(false);
        shot(&app, "3-film-tab-before", 1600.0, 1800.0);
        app.set_settings_category("Models".into());
        app.invoke_settings_asked();
        shot(&app, "1-settings-offer", 1600.0, 2600.0);
        app.invoke_film_data_fetch();
        let total = film_fetch::bytes();
        deliver(
            &app,
            Outcome::FilmFetching {
                done: total * 2 / 5,
                total,
            },
        );
        shot(&app, "2-settings-downloading", 1600.0, 2600.0);
        app.set_settings_open(false);
        app.set_jobs_shown(true);
        shot(&app, "2-jobs-downloading", 1600.0, 1000.0);
        app.set_jobs_shown(false);
        shot(&app, "3-film-tab-downloading", 1600.0, 1800.0);
        deliver(&app, Outcome::FilmFetched);
        app.invoke_settings_asked();
        shot(&app, "2-settings-landed", 1600.0, 2600.0);
        app.set_settings_open(false);
        let menu = |items: &[(&str, &str)]| {
            slint::ModelRc::new(slint::VecModel::from(
                items
                    .iter()
                    .map(|(k, l)| crate::MenuOption {
                        key: (*k).into(),
                        label: (*l).into(),
                        head: false,
                    })
                    .collect::<Vec<_>>(),
            ))
        };
        app.set_film_negatives(menu(&[("kodak_portra_400", "Kodak Portra 400")]));
        app.set_film_papers(menu(&[("kodak_portra_endura", "Kodak Portra Endura")]));
        app.set_film_negative_name("Kodak Portra 400".into());
        app.set_film_paper_name("Kodak Portra Endura".into());
        app.set_film_known(true);
        app.set_film_available(true);
        shot(&app, "4-film-tab-after", 1600.0, 1800.0);
    }
}
