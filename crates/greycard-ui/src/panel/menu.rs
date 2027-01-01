//! The frame menu: a right-click over a frame in the strip, the grid
//! or the viewport (greycard-slint's `ui/panel/frame-menu.slint`).
//!
//! Which frames it is about is `selection::right_click`'s: a frame in
//! the selection keeps the selection, one outside it is opened first
//! and becomes the selection, as a file manager does. Every item is
//! the code a key already runs: the culling keys' `set_meta` over the
//! selection, Ctrl+C and Ctrl+V's copy and paste (`panel::sync`),
//! Ctrl+Shift+E's export sheet. Only Reveal is new, and it is one
//! command per platform, chosen when the editor is compiled.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use greycard_edit::meta::{self, Change, Flag, Label, Meta};
use slint::ComponentHandle;

use crate::panel::browser::{
    chosen_frames, chosen_keys, file_name, meta_on_frames, meta_on_selection,
};
use crate::worker::Worker;
use crate::{App, Shared, State, selection, tr};

/// What a menu item asks for, as a culling key would: a rating of
/// `value` stars, the flag whose code is `value`, the label whose
/// code is `value` (a toggle over the selection, as the key is; the
/// menu checks the one the selection wears, so a check taken off is
/// what it looks like).
pub(crate) fn menu_change(kind: &str, value: i32) -> Option<Change> {
    match kind {
        "rating" => u8::try_from(value)
            .ok()
            .filter(|&n| n <= meta::STARS)
            .map(Change::Rating),
        "flag" => Flag::ALL
            .into_iter()
            .find(|f| f.code() == value)
            .map(Change::Flag),
        "label" => Label::ALL
            .into_iter()
            .find(|l| l.code() == value)
            .map(Change::Label),
        _ => None,
    }
}

/// The value every one of `values` has, or -1 when they differ (or
/// there are none): what the menu checks.
pub(crate) fn shared(values: impl IntoIterator<Item = i32>) -> i32 {
    let mut values = values.into_iter();
    let Some(first) = values.next() else {
        return -1;
    };
    if values.all(|v| v == first) {
        first
    } else {
        -1
    }
}

/// Explorer's argument for `path` chosen in its folder: "/select,"
/// and the path, quoted, as one argument. Explorer does not take the
/// quoting Rust would put around the whole of it, so the command is
/// given it raw. Pure, and tested on every platform.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn explorer_select(path: &Path) -> String {
    format!("/select,\"{}\"", path.display())
}

/// `path` made absolute against the working directory: a file opened
/// by a relative name has an empty folder, and the file manager would
/// be handed nothing.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The command that shows `path` in the desktop's file
/// manager: the Finder with the file chosen on a Mac, Explorer with it
/// chosen on Windows, and elsewhere the folder through `xdg-open`,
/// which has no way to choose a file in it.
#[cfg(target_os = "macos")]
pub(crate) fn reveal_command(path: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new("open");
    cmd.arg("-R").arg(absolute(path));
    cmd
}

#[cfg(windows)]
pub(crate) fn reveal_command(path: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("explorer");
    cmd.raw_arg(explorer_select(&absolute(path)));
    cmd
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn reveal_command(path: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new("xdg-open");
    let path = absolute(path);
    cmd.arg(path.parent().unwrap_or(Path::new("/")));
    cmd
}

/// The command that shows the folder `path` in the file manager: as
/// [`reveal_command`] has it on a Mac and on Windows, the folder chosen
/// in its own; elsewhere the folder itself opened, since `xdg-open`
/// can choose nothing and its parent is usually the folder on screen.
#[cfg(any(target_os = "macos", windows))]
pub(crate) fn reveal_folder_command(path: &Path) -> std::process::Command {
    reveal_command(path)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn reveal_folder_command(path: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(absolute(path));
    cmd
}

/// The command that opens the folder `path` itself in the file
/// manager, its contents on show, where [`reveal_folder_command`]
/// shows it chosen in its parent.
#[cfg(not(windows))]
pub(crate) fn open_folder_command(path: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    cmd.arg(absolute(path));
    cmd
}

/// Explorer splits its command line on commas, so the path is quoted
/// whole by hand, as [`explorer_select`] does.
#[cfg(windows)]
pub(crate) fn open_folder_command(path: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("explorer");
    cmd.raw_arg(format!("\"{}\"", absolute(path).display()));
    cmd
}

/// Open the folder `path` in the file manager, without waiting on it.
pub(crate) fn open_folder(path: &Path) -> std::io::Result<()> {
    spawn_reveal(path, open_folder_command(path))
}

/// Show `path` in the file manager, without waiting on it.
pub(crate) fn reveal(path: &Path) -> std::io::Result<()> {
    spawn_reveal(path, reveal_command(path))
}

/// Show the folder `path` in the file manager, without waiting on it.
pub(crate) fn reveal_folder(path: &Path) -> std::io::Result<()> {
    spawn_reveal(path, reveal_folder_command(path))
}

fn spawn_reveal(path: &Path, mut cmd: std::process::Command) -> std::io::Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    let path = path.to_path_buf();
    let mut child = crate::adapter::scrub(&mut cmd).spawn()?;
    // Reaped on a thread of its own, so it is not left a zombie and
    // the window never waits on the file manager; a failure is logged.
    std::thread::spawn(move || match child.wait() {
        Ok(status) if !status.success() => {
            tracing::warn!("reveal {}: the file manager said {status}", path.display());
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("reveal {}: {e}", path.display()),
    });
    Ok(())
}

/// Apply a rating or flag click from thumbnail cell `row`.
/// Acts on the whole selection if the cell is part of it, or on that frame alone
/// without changing the selection or active frame. Never auto-advances.
pub(crate) fn cell_meta(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    row: i32,
    kind: &str,
    value: i32,
) {
    let Some(change) = menu_change(kind, value) else {
        return;
    };
    let keys = {
        let st = state.borrow();
        let Some(file) = usize::try_from(row)
            .ok()
            .and_then(|r| st.views.shown.get(r).copied())
        else {
            return;
        };
        match selection::right_click(&st.views.picked, st.current, file) {
            selection::Click::Set(_) => chosen_keys(&st),
            selection::Click::Open(_) => st.key_of(file).into_iter().collect(),
        }
    };
    meta_on_frames(state, app, worker, keys, change, false);
}

/// Settle what a right-click on browser row `row` (-1: the frame on
/// screen, from the viewport) is about, and fill the menu's checks
/// and counts for it.
pub(crate) fn menu_asked(state: &Rc<Shared>, app: &App, row: i32) {
    let file = {
        let st = state.borrow();
        match usize::try_from(row) {
            Ok(r) => st.views.shown.get(r).copied(),
            Err(_) => st.current,
        }
    };
    let Some(file) = file else {
        return;
    };
    let click = {
        let st = state.borrow();
        selection::right_click(&st.views.picked, st.current, file)
    };
    if let selection::Click::Open(_) = click {
        // Opened, and the set collapsed to it, as a plain click does.
        app.invoke_select(row);
    }
    let mut st = state.borrow_mut();
    st.views.menu_file = Some(file);
    show_facts(&mut st, app, file);
}

/// Populate all frame-menu properties for the active selection and right-clicked `file`.
fn show_facts(st: &mut State, app: &App, file: usize) {
    show_bar_facts(st, app, file);
    let frames = chosen_frames(st);
    let metas: Vec<&Meta> = frames
        .iter()
        .filter_map(|&f| st.sidecar_at(f))
        .map(|s| &s.meta)
        .collect();
    app.set_menu_file(
        st.path_at(file)
            .map(|p| file_name(p))
            .unwrap_or_default()
            .into(),
    );
    app.set_menu_version(st.version_name(file).unwrap_or_default().into());
    crate::panel::collections::menu_asked(st);
    app.set_menu_can_meta(!frames.is_empty());
    app.set_menu_count(frames.len().max(1) as i32);
    app.set_menu_paste_count(
        st.sheets
            .clipboard
            .as_ref()
            .map_or(0, |clip| clip.targets(st, &frames).len()) as i32,
    );
    app.set_menu_rating(shared(metas.iter().map(|m| i32::from(m.rating))));
    app.set_menu_flag(shared(metas.iter().map(|m| m.flag.code())));
    app.set_menu_label(shared(metas.iter().map(|m| m.label.code())));
    crate::panel::position::menu_asked(st, app, file, &frames);
    crate::panel::merge::offer(st, app);
    crate::panel::cull::show_back(st, app);
}

/// Populate selection-dependent properties shared by the menu bar and frame menu:
/// history, versions, stacks, Go to folder, archives, and Edit in apps.
fn show_bar_facts(st: &mut State, app: &App, file: usize) {
    app.set_menu_can_clear_history(crate::panel::history::can_clear_history(st, file));
    app.set_menu_can_compress_history(crate::panel::history::can_compress_history(st, file));
    app.set_menu_compare(
        st.file_at(file)
            .is_some_and(|f| crate::panel::versions::compare_set(st, f).0.len() > 1),
    );
    crate::panel::stacks::menu_asked(st, app, file);
    app.set_menu_go_to_folder(crate::panel::go_to_folder::offered(st, file));
    crate::panel::archive::menu_asked(st, app);
    crate::panel::edit_in::menu_for(st, Some(file));
    crate::panel::edit_in::offer(app, &mut st.work.edit_in);
}

/// Refresh menu-bar properties for the active photo. No-op when no photo is open
/// (items already disable via `selected >= 0`).
pub(crate) fn selection_facts(state: &Rc<Shared>, app: &App) {
    let mut st = state.borrow_mut();
    if let Some(file) = st.current {
        show_bar_facts(&mut st, app, file);
        crate::panel::merge::offer(&mut st, app);
    }
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    // A right-click is a Control+click on a Mac, and a Mac's Control
    // is what Slint calls `meta`.
    app.set_ctrl_click_menu(cfg!(target_os = "macos"));
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_frame_menu_asked(move |row| {
            if let Some(app) = app_weak.upgrade() {
                menu_asked(&state, &app, row);
            }
        });
    }
    // Clear any prior right-click target before a menu-bar action runs,
    // since several handlers prefer `views.menu_file` over `st.current`.
    {
        let state = state.clone();
        app.on_bar_aimed(move || state.borrow_mut().views.menu_file = None);
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_bar_facts_asked(move || {
            if let Some(app) = app_weak.upgrade() {
                selection_facts(&state, &app);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_menu_meta(move |kind, value| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if let Some(change) = menu_change(&kind, value) {
                meta_on_selection(&state, &app, &worker, change);
            }
        });
    }
    // Rating or flag click from a thumbnail cell's bottom line.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_cell_meta(move |row, kind, value| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            cell_meta(&state, &app, &worker, row, &kind, value);
        });
    }
    // The menu's Copy: the frame right-clicked, which is not always
    // the frame on screen (another frame of the set).
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_menu_copy(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            match st.views.menu_file.or(st.current) {
                Some(f) => crate::panel::sync::copy_settings_of(&mut st, &app, f),
                None => crate::panel::sync::copy_settings(&mut st, &app),
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_menu_reveal(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let Some(path) = st
                .views
                .menu_file
                .or(st.current)
                .and_then(|f| st.path_at(f))
            else {
                return;
            };
            if let Err(e) = reveal(path) {
                tracing::warn!(
                    "reveal {}: could not start the file manager: {e}",
                    path.display()
                );
                app.set_status(tr!("could not show {}: {e}", file_name(path), e = e).into());
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_menu_go_to_folder_asked(move || {
            if let Some(app) = app_weak.upgrade() {
                crate::panel::go_to_folder::go(&state, &app, &worker);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_menu_move_to_folder(move || {
            if let Some(app) = app_weak.upgrade() {
                crate::panel::move_frames::ask(&app, &state, &worker);
            }
        });
    }
    {
        let state = state.clone();
        app.on_frame_drag_count(move |row| {
            crate::panel::move_frames::drag_count(&state.borrow(), row)
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_frame_dropped_on_folder(move |source_row, folder_row| {
            if let Some(app) = app_weak.upgrade() {
                crate::panel::move_frames::drop_on_folder(
                    &mut state.borrow_mut(),
                    &app,
                    &worker,
                    source_row,
                    folder_row,
                );
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_frame_dropped_on_root(move |source_row, root_path| {
            if let Some(app) = app_weak.upgrade() {
                crate::panel::move_frames::drop_on_root(
                    &mut state.borrow_mut(),
                    &app,
                    &worker,
                    source_row,
                    &root_path,
                );
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_move_confirm_answered(move |ok| {
            if let Some(app) = app_weak.upgrade() {
                crate::panel::move_frames::confirm_answered(
                    &mut state.borrow_mut(),
                    &app,
                    &worker,
                    ok,
                );
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_frame_drag_spring_root(move |root_path| {
            if let Some(app) = app_weak.upgrade() {
                crate::tree::spring_root(
                    &mut state.borrow_mut(),
                    &app,
                    std::path::Path::new(root_path.as_str()),
                );
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_frame_drag_ended(move || {
            if let Some(app) = app_weak.upgrade() {
                crate::tree::clear_spring_root(&mut state.borrow_mut(), &app);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::testing::{folder, state_for, strip_cell, window};
    use greycard_edit::Edit;
    use slint::platform::{PointerEventButton, WindowEvent};

    #[test]
    fn a_menu_item_is_the_change_its_key_makes() {
        for key in ["0", "3", "5", "p", "x", "u", "6", "7", "8", "9"] {
            let want = Change::from_key(key).expect("a key");
            let got = match want {
                Change::Rating(n) => menu_change("rating", i32::from(n)),
                Change::Flag(f) => menu_change("flag", f.code()),
                Change::Label(l) => menu_change("label", l.code()),
                _ => unreachable!("no key types words or shifts a time"),
            };
            assert_eq!(got, Some(want), "{key}");
        }
        // The menu reaches what no key does: purple, and no label.
        assert_eq!(menu_change("label", 5), Some(Change::Label(Label::Purple)));
        assert_eq!(menu_change("label", 0), Some(Change::Label(Label::None)));
        assert_eq!(menu_change("rating", 6), None);
        assert_eq!(menu_change("rating", -1), None);
        assert_eq!(menu_change("flag", 3), None);
        assert_eq!(menu_change("turn", 1), None);
    }

    #[test]
    fn the_checks_are_what_the_whole_selection_shares() {
        assert_eq!(shared([3, 3, 3]), 3);
        assert_eq!(shared([3, 2]), -1);
        assert_eq!(shared([0]), 0);
        assert_eq!(shared([]), -1);
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn reveal_opens_the_folder() {
        let cmd = reveal_command(Path::new("/shoot/day one/IMG_0001.CR3"));
        assert_eq!(cmd.get_program(), "xdg-open");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, [std::ffi::OsStr::new("/shoot/day one")]);
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn a_folders_reveal_opens_the_folder_itself() {
        let cmd = reveal_folder_command(Path::new("/shoot/day one"));
        assert_eq!(cmd.get_program(), "xdg-open");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, [std::ffi::OsStr::new("/shoot/day one")]);
    }

    /// A Settings folder opens as itself, its contents on show, on
    /// every platform.
    #[test]
    fn a_folder_opened_is_the_folder_itself() {
        let dir = std::env::temp_dir().join("greycard caches");
        let cmd = open_folder_command(&dir);
        let program = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(windows) {
            "explorer"
        } else {
            "xdg-open"
        };
        assert_eq!(cmd.get_program(), program);
        // Explorer's is a raw argument, which the test of the program
        // alone covers, as the reveal's does.
        if !cfg!(windows) {
            let args: Vec<_> = cmd.get_args().collect();
            assert_eq!(args, [dir.as_os_str()]);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reveal_chooses_the_file_in_the_finder() {
        let cmd = reveal_command(Path::new("/shoot/day one/IMG_0001.CR3"));
        assert_eq!(cmd.get_program(), "open");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(
            args,
            [
                std::ffi::OsStr::new("-R"),
                std::ffi::OsStr::new("/shoot/day one/IMG_0001.CR3")
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn reveal_chooses_the_file_in_explorer() {
        let cmd = reveal_command(Path::new(r"C:\shoot\IMG_0001.CR3"));
        assert_eq!(cmd.get_program(), "explorer");
    }

    #[test]
    fn explorers_argument_is_one_quoted_select() {
        assert_eq!(
            explorer_select(Path::new("/shoot/day one/IMG_0001.CR3")),
            "/select,\"/shoot/day one/IMG_0001.CR3\""
        );
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn reveal_of_a_relative_name_opens_the_working_folder() {
        let cmd = reveal_command(Path::new("5M0A3021.CR3"));
        let args: Vec<_> = cmd.get_args().collect();
        let here = std::env::current_dir().unwrap();
        assert_eq!(args, [here.as_os_str()]);
    }

    /// A right-click at a point of the window.
    fn right_click(app: &App, x: f32, y: f32) {
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Right;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            app.window().dispatch_event(event);
        }
        // Whatever the menu put up, gone: the next event is the
        // test's own.
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Escape.into(),
        });
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Escape.into(),
        });
    }

    /// Clicking a cell's stars or flags updates the whole selection when the cell is selected,
    /// or only that frame without changing the selection or active frame when it is not.
    #[test]
    fn a_cells_stars_and_flag_set_it_as_the_menu_does() {
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        app.invoke_select(1);
        state.borrow_mut().views.picked = vec![1, 3];
        let metas = |state: &Rc<Shared>| -> Vec<(u8, Flag)> {
            state
                .borrow()
                .sidecars
                .iter()
                .map(|s| (s.meta.rating, s.meta.flag))
                .collect()
        };
        // In the set: the set takes it, and stays.
        app.invoke_cell_meta(3, "flag".into(), 1);
        assert_eq!(chosen_frames(&state.borrow()), vec![1, 3]);
        let got = metas(&state);
        assert_eq!((got[1].1, got[3].1), (Flag::Pick, Flag::Pick));
        // Outside the selection: update only that frame without changing selection.
        app.invoke_cell_meta(4, "rating".into(), 3);
        assert_eq!(state.borrow().current, Some(1));
        assert_eq!(chosen_frames(&state.borrow()), vec![1, 3]);
        let ratings: Vec<u8> = metas(&state).iter().map(|m| m.0).collect();
        assert_eq!(ratings, [0, 0, 0, 0, 3, 0]);
        // Its own rating again takes it off, as the stars send.
        app.invoke_cell_meta(4, "rating".into(), 0);
        assert_eq!(metas(&state)[4].0, 0);
    }

    /// Clicking a cell's stars or flags does not auto-advance, even when auto-advance is enabled;
    /// keyboard shortcuts still advance.
    #[test]
    fn cell_meta_click_does_not_auto_advance() {
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, worker) = state_for(&app, folder(6));
        app.set_grid_open(true);
        app.invoke_select(1);
        state.borrow_mut().culling.cull_move_on = true;
        app.invoke_cell_meta(1, "rating".into(), 2);
        assert_eq!(state.borrow().sidecars[1].meta.rating, 2);
        assert_eq!(state.borrow().current, Some(1), "click should not advance");
        app.invoke_cell_meta(1, "flag".into(), 1);
        assert_eq!(state.borrow().sidecars[1].meta.flag, Flag::Pick);
        assert_eq!(state.borrow().current, Some(1));
        // Keyboard shortcuts still auto-advance.
        meta_on_selection(&state, &app, &worker, Change::Rating(4));
        assert_eq!(
            state.borrow().current,
            Some(2),
            "keyboard shortcut should advance"
        );
    }

    /// An unflagged cell nobody points at still offers Pick and Reject
    /// to a screen reader, in the strip and in the grid: each has a
    /// size, says whether it is on, and sets and clears the flag. A
    /// press where they would show flags nothing.
    #[test]
    fn a_cells_flags_are_reachable_with_no_pointer_over_it() {
        use i_slint_backend_testing::ElementHandle;
        for grid in [false, true] {
            let app = window(6);
            app.window()
                .set_size(slint::LogicalSize::new(1500.0, 950.0));
            let (state, _worker) = state_for(&app, folder(6));
            app.set_grid_open(grid);
            app.invoke_select(0);
            crate::testing::settle(&app);
            let strip_top = 950.0 - app.get_strip_h();
            // The third cell's button, as it stands now.
            let third = |id: &str| {
                let mut found: Vec<_> = ElementHandle::find_by_element_id(&app, id)
                    .filter(|e| (e.absolute_position().y < strip_top) == grid)
                    .collect();
                found.sort_by(|a, b| {
                    let (a, b) = (a.absolute_position(), b.absolute_position());
                    (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap()
                });
                assert!(found.len() > 2, "{id}, grid {grid}: {}", found.len());
                found.swap_remove(2)
            };
            for (id, flag) in [
                ("CellFlag::pick", Flag::Pick),
                ("CellFlag::reject", Flag::Reject),
            ] {
                let button = third(id);
                assert!(button.size().width > 0.0, "{id}, grid {grid}");
                assert_eq!(button.accessible_checkable(), Some(true));
                assert_eq!(button.accessible_checked(), Some(false));
                button.invoke_accessible_default_action();
                assert_eq!(state.borrow().sidecars[2].meta.flag, flag);
                assert_eq!(third(id).accessible_checked(), Some(true));
                third(id).invoke_accessible_default_action();
                assert_eq!(state.borrow().sidecars[2].meta.flag, Flag::None);
            }
            let pick = third("CellFlag::pick");
            let (at, size) = (pick.absolute_position(), pick.size());
            let position =
                slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
            let button = PointerEventButton::Left;
            app.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            app.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            assert_eq!(state.borrow().sidecars[2].meta.flag, Flag::None);
        }
    }

    /// Where the stars need a cell's whole line, the flags are not
    /// drawn under the pointer and take no click, and a screen reader
    /// still reaches them.
    #[test]
    fn flags_that_do_not_fit_stay_reachable_under_the_pointer() {
        use i_slint_backend_testing::ElementHandle;
        for grid in [false, true] {
            let app = window(3);
            app.window()
                .set_size(slint::LogicalSize::new(1500.0, 950.0));
            let (state, _worker) = state_for(&app, folder(3));
            app.set_strip_size(crate::strip::LEAST_PHOTO);
            app.set_grid_cell(96.0);
            crate::cells::set_rows(
                &app,
                (0..3)
                    .map(|i| crate::Thumb {
                        name: "IMG_0000.CR3".into(),
                        // A control too wide to leave the flags room: a
                        // strip's cell holds any stack of a real size.
                        stack: match (i, grid) {
                            (0, true) => 12,
                            (0, false) => 1_000_000,
                            _ => 0,
                        },
                        stack_place: if i == 0 { 1 } else { 0 },
                        stack_open: i == 0,
                        ..Default::default()
                    })
                    .collect(),
            );
            app.set_grid_open(grid);
            crate::testing::settle(&app);
            let strip_top = 950.0 - app.get_strip_h();
            let first = |id: &str| {
                ElementHandle::find_by_element_id(&app, id)
                    .filter(|e| (e.absolute_position().y < strip_top) == grid)
                    .min_by(|a, b| {
                        let (a, b) = (a.absolute_position(), b.absolute_position());
                        (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap()
                    })
                    .unwrap_or_else(|| panic!("{id}, grid {grid}"))
            };
            let (cell, stars, flags) = if grid {
                (
                    "GridSheet::cell",
                    "GridSheet::cell-stars",
                    "GridSheet::cell-flag",
                )
            } else {
                (
                    "Filmstrip::cell",
                    "Filmstrip::cell-stars",
                    "Filmstrip::cell-flag",
                )
            };
            let (at, size) = (first(cell).absolute_position(), first(cell).size());
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(
                    at.x + size.width / 2.0,
                    at.y + size.height / 2.0,
                ),
            });
            slint::platform::update_timers_and_animations();
            // What the cell holds, by its middle.
            let within = |id: &str| {
                ElementHandle::find_by_element_id(&app, id)
                    .find(|e| {
                        let (p, s) = (e.absolute_position(), e.size());
                        let (x, y) = (p.x + s.width / 2.0, p.y + s.height / 2.0);
                        (at.x..at.x + size.width).contains(&x)
                            && (at.y..at.y + size.height).contains(&y)
                    })
                    .unwrap_or_else(|| panic!("{id}, grid {grid}"))
            };
            assert!(within(stars).size().width > 0.0, "grid {grid}: hovered");
            assert_eq!(within(flags).size().width, 0.0, "grid {grid}: none drawn");
            let pick = within("CellFlag::pick");
            assert!(pick.size().width > 0.0);
            pick.invoke_accessible_default_action();
            assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::Pick);
        }
    }

    /// Under the pointer a strip cell's stars show all five, and a click
    /// on the third rates that frame three, as the cell asks.
    #[test]
    fn a_click_on_a_strip_cells_third_star_rates_it_three() {
        use i_slint_backend_testing::ElementHandle;
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        app.invoke_select(0);
        let (cx, cy) = strip_cell(&app, 2);
        let to = |x: f32, y: f32| {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y),
            });
            slint::platform::update_timers_and_animations();
        };
        to(cx, cy);
        // The cell's stars: the one in its column, under the pointer.
        let stars = ElementHandle::find_by_element_id(&app, "Filmstrip::cell-stars")
            .find(|e| {
                let (at, size) = (e.absolute_position(), e.size());
                size.width > 0.0 && at.x <= cx && cx < at.x + 120.0
            })
            .expect("the cell's stars, all five under the pointer");
        let (at, size) = (stars.absolute_position(), stars.size());
        let pitch = size.width / 5.0;
        let (x, y) = (at.x + 2.5 * pitch, at.y + size.height / 2.0);
        to(x, y);
        let button = PointerEventButton::Left;
        let position = slint::LogicalPosition::new(x, y);
        app.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        app.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        assert_eq!(state.borrow().sidecars[2].meta.rating, 3);
        // Selection and active frame stay unchanged.
        assert_eq!(state.borrow().current, Some(0));
        assert_eq!(chosen_frames(&state.borrow()), vec![0]);
    }

    /// Clicking an unselected grid cell's star and pick flag updates that cell without changing selection.
    #[test]
    fn grid_cell_star_and_flag_click_preserves_selection() {
        use i_slint_backend_testing::ElementHandle;
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        app.set_grid_open(true);
        app.invoke_select(0);
        for _ in 0..10 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
            slint::platform::update_timers_and_animations();
        }
        let to = |x: f32, y: f32| {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y),
            });
            slint::platform::update_timers_and_animations();
        };
        let press = |x: f32, y: f32| {
            let (position, button) = (slint::LogicalPosition::new(x, y), PointerEventButton::Left);
            app.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            app.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            slint::platform::update_timers_and_animations();
        };
        // Third cell on the first row (left to right).
        let mut cells: Vec<_> = ElementHandle::find_by_element_id(&app, "GridSheet::cell")
            .filter(|e| e.size().width > 0.0)
            .map(|e| (e.absolute_position(), e.size()))
            .collect();
        cells.sort_by(|a, b| (a.0.y, a.0.x).partial_cmp(&(b.0.y, b.0.x)).unwrap());
        let (at, size) = cells[2];
        let (cx, cy) = (at.x + size.width / 2.0, at.y + size.height / 2.0);
        let within = |id: &str| {
            ElementHandle::find_by_element_id(&app, id)
                .find(|e| {
                    let x = e.absolute_position().x;
                    e.size().width > 0.0 && x >= at.x && x < at.x + size.width
                })
                .unwrap_or_else(|| panic!("{id} in the third cell"))
        };
        to(cx, cy);
        let stars = within("GridSheet::cell-stars");
        let (sa, ss) = (stars.absolute_position(), stars.size());
        let (x, y) = (sa.x + 2.5 * ss.width / 5.0, sa.y + ss.height / 2.0);
        to(x, y);
        press(x, y);
        assert_eq!(state.borrow().sidecars[2].meta.rating, 3);
        assert_eq!(state.borrow().current, Some(0));
        assert_eq!(chosen_frames(&state.borrow()), vec![0]);
        to(cx, cy);
        let flags = within("GridSheet::cell-flag");
        let (fa, fs) = (flags.absolute_position(), flags.size());
        // Pick flag (left half of the two-flag control).
        let (x, y) = (fa.x + fs.width / 4.0, fa.y + fs.height / 2.0);
        to(x, y);
        press(x, y);
        assert_eq!(state.borrow().sidecars[2].meta.flag, Flag::Pick);
        assert_eq!(state.borrow().current, Some(0));
        assert_eq!(chosen_frames(&state.borrow()), vec![0]);
    }

    /// With the frame menu up, a press on a cell's star only closes
    /// the menu, as a press on the cell does. The next one rates.
    #[test]
    fn a_press_on_a_star_that_closes_the_frame_menu_rates_nothing() {
        use i_slint_backend_testing::ElementHandle;
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        app.invoke_select(0);
        let to = |x: f32, y: f32| {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y),
            });
            slint::platform::update_timers_and_animations();
        };
        let press = |x: f32, y: f32, button: PointerEventButton| {
            let position = slint::LogicalPosition::new(x, y);
            app.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            app.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            slint::platform::update_timers_and_animations();
        };
        // The first cell's third star, found with all five under the
        // pointer.
        let (cx, cy) = strip_cell(&app, 0);
        to(cx, cy);
        let stars = ElementHandle::find_by_element_id(&app, "Filmstrip::cell-stars")
            .find(|e| {
                let (at, size) = (e.absolute_position(), e.size());
                size.width > 0.0 && at.x <= cx && cx < at.x + 120.0
            })
            .expect("the cell's stars");
        let (at, size) = (stars.absolute_position(), stars.size());
        let (x, y) = (at.x + 2.5 * size.width / 5.0, at.y + size.height / 2.0);
        // The menu, from a right press on a frame well along the strip.
        let (mx, my) = strip_cell(&app, 4);
        to(mx, my);
        press(mx, my, PointerEventButton::Right);
        assert!(app.get_menu_up(), "the frame menu");
        to(x, y);
        press(x, y, PointerEventButton::Left);
        assert!(!app.get_menu_up(), "the press closed the menu");
        assert_eq!(
            state.borrow().sidecars[0].meta.rating,
            0,
            "and rated nothing"
        );
        to(cx, cy);
        to(x, y);
        press(x, y, PointerEventButton::Left);
        assert_eq!(state.borrow().sidecars[0].meta.rating, 3, "the next rates");
    }

    #[test]
    fn a_right_click_outside_the_set_opens_the_frame_and_inside_keeps_the_set() {
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        app.invoke_select(1);
        {
            let mut st = state.borrow_mut();
            st.views.picked = vec![1, 3];
            st.sidecars[1].meta.rating = 4;
            st.sidecars[3].meta.rating = 4;
            st.sidecars[3].meta.label = Label::Red;
        }
        // Inside the set, on a frame that is not the current one: the
        // set stands, the frame on screen with it, and the menu is
        // about both.
        let (x, y) = strip_cell(&app, 3);
        right_click(&app, x, y);
        assert_eq!(state.borrow().current, Some(1));
        assert_eq!(chosen_frames(&state.borrow()), vec![1, 3]);
        assert_eq!(state.borrow().views.menu_file, Some(3));
        assert_eq!(app.get_menu_count(), 2);
        assert_eq!(app.get_menu_rating(), 4);
        assert_eq!(app.get_menu_flag(), 0);
        assert_eq!(app.get_menu_label(), -1);
        // A rating from the menu reaches the whole set, as the key.
        app.invoke_menu_meta("rating".into(), 2);
        let ratings: Vec<u8> = state
            .borrow()
            .sidecars
            .iter()
            .map(|s| s.meta.rating)
            .collect();
        assert_eq!(ratings, [0, 2, 0, 2, 0, 0]);
        // Outside it: that frame opened, alone.
        let (x, y) = strip_cell(&app, 4);
        right_click(&app, x, y);
        assert_eq!(state.borrow().current, Some(4));
        assert_eq!(chosen_frames(&state.borrow()), vec![4]);
        assert_eq!(app.get_menu_count(), 1);
        assert_eq!(app.get_menu_rating(), 0);
        app.invoke_menu_meta("flag".into(), 1);
        app.invoke_menu_meta("label".into(), 5);
        let st = state.borrow();
        assert_eq!(st.sidecars[4].meta.flag, Flag::Pick);
        assert_eq!(st.sidecars[4].meta.label, Label::Purple);
        assert_eq!(st.sidecars[3].meta.flag, Flag::None);
    }

    /// Menu-bar actions must target the active selection, clearing any
    /// stale `views.menu_file` left by an earlier right-click.
    #[test]
    fn the_bars_items_go_by_the_selection_and_not_the_frame_last_right_clicked() {
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        app.invoke_select(1);
        state.borrow_mut().views.picked = vec![1, 3];
        let (x, y) = strip_cell(&app, 3);
        right_click(&app, x, y);
        assert_eq!(state.borrow().views.menu_file, Some(3));
        assert_eq!(app.get_menu_file(), "IMG_0003.CR3");

        app.invoke_bar_aimed();
        assert_eq!(state.borrow().views.menu_file, None);
        // bar-facts-asked does not set menu_file and leaves frame-menu-only
        // properties untouched.
        app.invoke_bar_facts_asked();
        assert_eq!(state.borrow().views.menu_file, None);
        assert_eq!(app.get_menu_file(), "IMG_0003.CR3");
    }

    /// Verify that an unchanged refresh reuses the Edit in and archive models
    /// instead of triggering a native menu rebuild.
    #[test]
    fn a_bar_refresh_with_nothing_new_keeps_the_menus_models() {
        use slint::Model;
        let app = window(6);
        let (state, _worker) = state_for(&app, folder(6));
        app.invoke_select(1);
        let exe = std::env::current_exe().unwrap();
        state
            .borrow_mut()
            .work
            .edit_in
            .apps
            .push(crate::panel::edit_in::Listed {
                path: exe,
                name: "Tool".into(),
                ..Default::default()
            });
        app.invoke_bar_facts_asked();
        let apps = app.get_edit_in_apps();
        let enabled = app.get_edit_in_enabled();
        let archives = app.get_archive_choices();
        assert_eq!(apps.row_count(), 1);
        app.invoke_bar_facts_asked();
        assert!(app.get_edit_in_apps() == apps);
        assert!(app.get_edit_in_enabled() == enabled);
        assert!(app.get_archive_choices() == archives);
        // An actual change still updates the menu model.
        state.borrow_mut().work.edit_in.apps[0].name = "Other".into();
        app.invoke_bar_facts_asked();
        assert_eq!(app.get_edit_in_apps().row_data(0).unwrap(), "Other");
    }

    #[test]
    fn a_macs_control_click_is_a_right_click_and_not_a_click() {
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        // What `install` sets on a Mac, set here on any platform.
        app.set_ctrl_click_menu(true);
        app.invoke_select(1);
        state.borrow_mut().views.picked = vec![1, 3];
        // A Mac's Control is Slint's `meta`.
        let meta = slint::platform::Key::Meta;
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: meta.into() });
        let (x, y) = strip_cell(&app, 3);
        crate::testing::click(&app, x, y);
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: meta.into() });
        // The menu, over the set: a plain click would have opened
        // frame 3 and collapsed the set to it.
        assert_eq!(state.borrow().views.menu_file, Some(3));
        assert_eq!(state.borrow().current, Some(1));
        assert_eq!(chosen_frames(&state.borrow()), vec![1, 3]);
        // Off (Linux, Windows), the same is a plain click.
        crate::testing::press(&app, slint::platform::Key::Escape);
        app.set_ctrl_click_menu(false);
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: meta.into() });
        crate::testing::click(&app, x, y);
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: meta.into() });
        assert_eq!(state.borrow().current, Some(3));
        assert_eq!(chosen_frames(&state.borrow()), vec![3]);
    }

    #[test]
    fn the_menus_copy_takes_the_frame_right_clicked_and_ctrl_c_the_one_on_screen() {
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let files = folder(6);
        let (state, _worker) = state_for(&app, files.clone());
        {
            let mut st = state.borrow_mut();
            let mut edit = Edit::default();
            edit.light.exposure = 0.9;
            st.sidecars[3].record(edit);
        }
        app.invoke_select(1);
        state.borrow_mut().views.picked = vec![1, 3];
        let (x, y) = strip_cell(&app, 3);
        right_click(&app, x, y);
        assert_eq!(app.get_menu_file(), "IMG_0003.CR3");
        app.invoke_menu_copy();
        {
            let st = state.borrow();
            let clip = st.sheets.clipboard.as_ref().expect("a copy");
            assert_eq!(clip.from.path, files[3]);
            assert_eq!(clip.edit.light.exposure, 0.9);
        }
        // On the frame on screen, the panel's edit, recorded or not.
        app.set_exposure(-0.4);
        let (x, y) = strip_cell(&app, 1);
        right_click(&app, x, y);
        app.invoke_menu_copy();
        assert_eq!(
            state
                .borrow()
                .sheets
                .clipboard
                .as_ref()
                .map(|c| c.edit.light.exposure),
            Some(-0.4)
        );
        // Ctrl+C, after a right-click on another frame: the frame on
        // screen still.
        right_click(&app, strip_cell(&app, 3).0, strip_cell(&app, 3).1);
        app.invoke_copy_asked();
        assert_eq!(
            state
                .borrow()
                .sheets
                .clipboard
                .as_ref()
                .map(|c| c.from.path.clone()),
            Some(files[1].clone())
        );
    }

    #[test]
    fn the_press_that_closes_the_menu_is_not_a_click() {
        let app = window(6);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(6));
        app.invoke_select(1);
        // The menu opened over frame 1, and left open.
        let (x, y) = strip_cell(&app, 1);
        let position = slint::LogicalPosition::new(x, y);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Right,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Right,
            },
        ] {
            app.window().dispatch_event(event);
        }
        assert!(app.get_menu_up(), "the menu took the keys' focus");
        // A left click on frame 4 closes it and opens nothing.
        let (x, y) = strip_cell(&app, 4);
        crate::testing::click(&app, x, y);
        assert_eq!(state.borrow().current, Some(1));
        assert!(!app.get_menu_up(), "and gave it back as it closed");
        // The next one is a click again.
        crate::testing::click(&app, x, y);
        assert_eq!(state.borrow().current, Some(4));
        // Closed by Escape instead: the next click is a click.
        let (x, y) = strip_cell(&app, 2);
        let position = slint::LogicalPosition::new(x, y);
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Right,
        });
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Right,
        });
        assert!(app.get_menu_up());
        assert_eq!(state.borrow().current, Some(2));
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(!app.get_menu_up(), "Escape closed it");
        let (x, y) = strip_cell(&app, 5);
        crate::testing::click(&app, x, y);
        assert_eq!(state.borrow().current, Some(5));
    }

    /// Slint hands the press outside a menu to the menu area's
    /// parent, which for the frame menu is a corner of nothing, and the
    /// release to whatever is under the pointer: the picture must not
    /// read that release as a click and zoom.
    #[test]
    fn the_press_that_closes_the_menu_over_the_picture_does_not_zoom() {
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(3));
        app.invoke_select(0);
        let zooms = Rc::new(RefCell::new(0));
        let counted = zooms.clone();
        app.on_toggle_zoom(move |_, _| *counted.borrow_mut() += 1);
        // The middle of the picture, clear of the panels and the strip.
        let position = slint::LogicalPosition::new(700.0, 400.0);
        crate::testing::click(&app, 700.0, 400.0);
        assert_eq!(*zooms.borrow(), 1, "a plain click zooms");
        for event in [
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Right,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Right,
            },
        ] {
            app.window().dispatch_event(event);
        }
        assert!(app.get_menu_up());
        // Up and left of the press, clear of the menu, which opens
        // down and right of it.
        crate::testing::click(&app, 600.0, 300.0);
        assert!(!app.get_menu_up());
        assert_eq!(*zooms.borrow(), 1, "the closing click did not");
        crate::testing::click(&app, 600.0, 300.0);
        assert_eq!(*zooms.borrow(), 2);
    }

    #[test]
    fn the_menus_export_waits_for_the_develop() {
        let app = window(3);
        let (_state, _worker) = state_for(&app, folder(3));
        app.invoke_select(0);
        app.set_busy(true);
        slint::platform::update_timers_and_animations();
        app.invoke_menu_export();
        assert!(!app.get_export_open());
        assert!(app.get_export_waiting());
        app.set_busy(false);
        slint::platform::update_timers_and_animations();
        assert!(
            app.get_export_open(),
            "the develop landed and the sheet opened"
        );
        assert!(!app.get_export_waiting());
    }

    /// Export... picked from the frame menu: the sheet keeps the keys
    /// past the menu's closing, so Enter exports.
    #[test]
    fn the_menus_export_leaves_the_sheet_the_keys() {
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = state_for(&app, folder(3));
        app.invoke_select(0);
        let exports = Rc::new(RefCell::new(0));
        let seen = exports.clone();
        app.on_export(move || *seen.borrow_mut() += 1);
        // The develop the pick started, landed: the sheet opens now.
        app.set_busy(false);
        let items = || {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
            let title = crate::i18n::text("Export...");
            crate::testing::menu_entries(&app)
                .into_iter()
                .filter(|e| e.accessible_label().as_deref() == Some(title.as_str()))
                .collect::<Vec<_>>()
        };
        let under: Vec<_> = items().iter().map(|e| e.absolute_position()).collect();
        let position = slint::LogicalPosition::new(strip_cell(&app, 0).0, strip_cell(&app, 0).1);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Right,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Right,
            },
        ] {
            app.window().dispatch_event(event);
        }
        assert!(app.get_menu_up());
        let item = items()
            .into_iter()
            .find(|e| !under.contains(&e.absolute_position()))
            .expect("the menu's Export...");
        item.mock_single_click(PointerEventButton::Left);
        assert!(app.get_export_open());
        // Past the menu's own refocus timer.
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
        crate::testing::press(&app, slint::platform::Key::Return);
        assert!(!app.get_export_open());
        assert_eq!(*exports.borrow(), 1);
    }

    #[test]
    fn the_viewport_menu_is_the_frame_on_screen_and_its_set() {
        let app = window(4);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(4));
        app.invoke_select(2);
        state.borrow_mut().views.picked = vec![0, 2];
        app.invoke_frame_menu_asked(-1);
        assert_eq!(state.borrow().current, Some(2));
        assert_eq!(chosen_frames(&state.borrow()), vec![0, 2]);
        assert_eq!(state.borrow().views.menu_file, Some(2));
        assert_eq!(app.get_menu_count(), 2);
    }
}
