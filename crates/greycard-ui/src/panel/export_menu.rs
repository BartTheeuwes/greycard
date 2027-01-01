//! Top bar Export menu: populates menu rows on open and dispatches quick
//! export and preset actions.
//!
//! "Export..." and "Export with the last settings" are handled directly in
//! `app.slint` via the same functions as their keyboard shortcuts. Quick
//! exports and presets run through `deliver::With::Menu` with their own
//! `Sheet`, leaving the Export dialog's live fields untouched.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::panel::browser::chosen_frames;
use crate::panel::deliver::{self, MenuSheet, With};
use crate::sheet::{self, Sheet};
use crate::worker::Worker;
use crate::{
    App, ExportMenuRow, ExportMenuState, STATE, Shared, State, WORKER, chooser, export_menu,
    settings, tr,
};

const SMALL: &str = "small";
const FULL: &str = "full";

fn leaf(folder: &Path) -> String {
    folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.display().to_string())
}

fn recent(st: &State) -> Vec<String> {
    st.window
        .settings_file
        .as_deref()
        .map(|path| settings::Settings::load_from(path).export_recent_presets)
        .unwrap_or_default()
}

fn row(id: &str, name: &str, sheet: &Sheet) -> ExportMenuRow {
    ExportMenuRow {
        id: id.into(),
        name: name.into(),
        detail: export_menu::line(sheet).into(),
        place: export_menu::place(sheet).unwrap_or_default().into(),
    }
}

/// Subtitle `(detail, place)` for "Export with the last settings", derived
/// from the Export dialog's current fields.
pub(crate) fn last_line(st: &State, app: &App) -> (String, String) {
    let sheet = deliver::read_sheet(app);
    let detail =
        deliver::preset_in_use(app).unwrap_or_else(|| export_menu::format_and_size(&sheet));
    let sub = sheet.subfolder().ok().flatten();
    let place = match (deliver::output_folder(st, &sheet), sub) {
        (Some(folder), Some(sub)) => Path::new(&leaf(&folder)).join(sub).display().to_string(),
        (Some(folder), None) => leaf(&folder),
        (None, sub) => export_menu::beside_said(sub.as_deref()),
    };
    (detail, place)
}

/// Populate the Export menu's rows and key hints just before the popover opens.
pub(crate) fn show(st: &State, app: &App) {
    let menu = app.global::<ExportMenuState>();
    let mac = cfg!(target_os = "macos");
    let key = |action: &str| crate::keys::platform(&crate::keys::bound_now(action), mac);
    menu.set_dialog_key(key("export").into());
    menu.set_last_key(key("export-again").into());
    let before = deliver::exported_before(st);
    menu.set_last(before);
    let (detail, place) = if before {
        last_line(st, app)
    } else {
        Default::default()
    };
    menu.set_last_detail(detail.into());
    menu.set_last_place(place.into());
    menu.set_quick(ModelRc::new(VecModel::from(vec![
        // Export menu: JPEG with 2048 px long edge
        row(SMALL, &tr!("Small JPEG"), &export_menu::small()),
        // Export menu: JPEG at original size
        row(FULL, &tr!("Full-size JPEG"), &export_menu::full()),
    ])));
    let (first, more) = export_menu::listed(&st.work.export_presets, &recent(st));
    let rows = |list: Vec<&sheet::ExportPreset>| {
        let rows: Vec<ExportMenuRow> = list
            .iter()
            .map(|p| row(&p.name, &p.name, &p.sheet))
            .collect();
        ModelRc::new(VecModel::from(rows))
    };
    menu.set_presets(rows(first));
    menu.set_more(rows(more));
}

/// Export the selection with `sheet` (either a quick export or, when `name` is
/// `Some`, a saved preset).
///
/// Validates the sheet up front so an invalid preset is refused before any
/// folder is asked for. Presets that go beside each original export at
/// once; otherwise the folder chooser opens first, and the folder chosen
/// is remembered once it is known to take files.
fn picked(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, sheet: Sheet, name: Option<String>) {
    let (start, pressed, paths) = {
        let st = state.borrow();
        if st.work.exporting.is_some() || st.work.export_choosing {
            return;
        }
        // Snapshot the current selection now so changes while the chooser is
        // open do not alter which frames get exported.
        let Some(c) = st.current else {
            return;
        };
        let (Some(pressed), Some(raw)) = (st.key_of(c), st.path_at(c)) else {
            return;
        };
        let paths: Vec<crate::versions::Key> = chosen_frames(&st)
            .into_iter()
            .filter_map(|c| st.key_of(c))
            .collect();
        (deliver::sheet_folder(&st, raw), pressed, paths)
    };
    let menu = Box::new(MenuSheet {
        sheet,
        preset: name,
    });
    if let Some(why) = deliver::sheet_problem(&menu.sheet) {
        deliver::refuse(app, true, &why);
        return;
    }
    let beside = !menu.sheet.takes_folder();
    let go = move |state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, folder: Option<PathBuf>| {
        let with = With::Menu { menu, folder };
        crate::rows::request(
            state,
            app,
            worker,
            paths,
            crate::rows::Scope::Line,
            crate::rows::Request::Export,
            Box::new(move |state, app, _, at| {
                let frames: Vec<usize> = at.into_iter().flatten().collect();
                deliver::export_frames_with(state, app, &pressed, &frames, with);
            }),
        );
    };
    if beside {
        go(state, app, worker, None);
        return;
    }
    // Supersede any pending folder check from an earlier export attempt.
    let overtaken = {
        let mut st = state.borrow_mut();
        st.work.export_checks += 1;
        st.work.export_choosing = true;
        st.work.export_looking.take()
    };
    deliver::say_on_the_way(
        &mut state.borrow_mut(),
        app,
        tr!("choosing the folder exports go to..."),
    );
    deliver::ask_folder(app, start, move |app, chosen| {
        let (Some(state), Some(worker)) = (
            STATE.with(|s| s.borrow().clone()),
            WORKER.with(|w| w.borrow().clone()),
        ) else {
            return;
        };
        state.borrow_mut().work.export_choosing = false;
        if let Some(waiting) = &overtaken {
            tracing::info!(
                "the export waiting on {} was not started",
                waiting.display()
            );
        }
        match chosen {
            Ok(Some(folder)) => {
                // Remembered once it is known to take files.
                go(&state, app, &worker, Some(folder));
            }
            Ok(None) => {
                let mut st = state.borrow_mut();
                st.work.export_said = None;
                crate::panel::plate::say_done(&mut st, app, tr!("export canceled"));
            }
            Err(e) => {
                tracing::warn!("folder chooser: {e:#}");
                state.borrow_mut().work.export_said = None;
                app.set_status(chooser::chooser_failed(&e).into());
            }
        }
    });
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.global::<ExportMenuState>().on_opening(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            // Skip refresh if triggered re-entrantly while state is mutably borrowed.
            if let Ok(st) = state.try_borrow() {
                show(&st, &app);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.global::<ExportMenuState>().on_quick_picked(move |id| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let sheet = match id.as_str() {
                SMALL => export_menu::small(),
                FULL => export_menu::full(),
                _ => return,
            };
            picked(&state, &app, &worker, sheet, None);
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.global::<ExportMenuState>()
            .on_preset_picked(move |name| {
                let Some(app) = app_weak.upgrade() else {
                    return;
                };
                // Ignore if the preset was deleted after the menu opened.
                let found = sheet::find(&state.borrow().work.export_presets, &name)
                    .map(|p| (p.sheet.clone(), p.name.clone()));
                if let Some((sheet, name)) = found {
                    picked(&state, &app, &worker, sheet, Some(name));
                }
            });
    }
}

#[cfg(test)]
mod tests;
