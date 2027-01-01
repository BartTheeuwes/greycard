//! A preset renamed from its menu, and a save under a name in use.

use greycard_edit::{Edit, Preset, Section};
use slint::platform::{Key, PointerEventButton};

use super::*;
use crate::panel::assets::{OFF_THREAD, land_next};
use crate::testing::{
    Scratch, click_id, count_id, count_menu_entries, downs_to, label_of, press, settle, type_text,
};

const RENAME: &str = "Rename...";
const TAKEN: &str = "PresetSheet::taken";
const ERROR: &str = "CollectionSheet::sheet-error";

fn light(name: &str, ev: f32) -> Preset {
    let mut edit = Edit::default();
    edit.light.exposure = ev;
    Preset::from_edit(name, &edit, &[Section::Light])
}

/// A window over a store of its own and a settings file, a frame open.
struct Desk {
    app: App,
    state: Rc<Shared>,
    _worker: Rc<crate::worker::Worker>,
    store: Store,
    settings: PathBuf,
    _dir: Scratch,
}

impl Desk {
    fn new(tag: &str, presets: &[(Option<&str>, &str)]) -> Self {
        let app = crate::testing::window(1);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 1200.0));
        let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        let dir = crate::testing::scratch_dir(tag);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::at(dir.join("presets"));
        for (group, name) in presets {
            let file = format!("{}.gcp", preset::slug(name));
            let path = store.group_dir(*group).join(file);
            light(name, 0.3).save_to(&path).unwrap();
        }
        let settings = dir.join("settings.json");
        {
            let mut st = state.borrow_mut();
            st.develop.preset_store = Some(store.clone());
            st.window.settings_file = Some(settings.clone());
        }
        refresh_presets(&mut state.borrow_mut(), &app);
        settle(&app);
        Self {
            app,
            state,
            _worker: worker,
            store,
            settings,
            _dir: dir,
        }
    }

    fn at(&self, name: &str) -> i32 {
        let st = self.state.borrow();
        let at = st
            .develop
            .presets
            .iter()
            .position(|e| e.preset.name == name);
        at.unwrap_or_else(|| panic!("no {name}")) as i32
    }

    fn names(&self) -> Vec<String> {
        let presets = self.store.list();
        presets.into_iter().map(|e| e.preset.name).collect()
    }

    /// The menu of `name`'s row up.
    fn menu(&self, name: &str) {
        let row = crate::testing::all_by_id(&self.app, "PresetsSection::preset-row")
            .into_iter()
            .find(|r| r.accessible_label().as_deref() == Some(name))
            .expect("the preset's row");
        row.mock_single_click(PointerEventButton::Right);
        settle(&self.app);
    }

    /// The sheet up over `name` by its menu, the keys in the field and
    /// the name there chosen.
    fn rename(&self, name: &str) {
        self.menu(name);
        let title = crate::i18n::text(RENAME);
        for _ in 0..downs_to(&self.app, &title, "the preset's menu") {
            press(&self.app, Key::DownArrow);
        }
        press(&self.app, Key::Return);
        settle(&self.app);
        assert!(self.app.get_preset_group_sheet_open());
    }

    fn kept(&self) -> settings::Settings {
        settings::Settings::load_from(&self.settings)
    }
}

/// Rename... on a preset's menu asks for the name, Enter renames the
/// file in its group off the window's thread, the sheet taking nothing
/// meanwhile, and the list shows the new name.
#[test]
fn a_preset_is_renamed_from_its_menu() {
    let desk = Desk::new("preset-rename", &[(Some("Film"), "Portra"), (None, "Zed")]);
    let app = &desk.app;
    desk.rename("Portra");
    assert_eq!(app.get_preset_group_sheet_name(), "Portra");
    type_text(app, "Gold / 200");
    assert_eq!(app.get_preset_group_sheet_name(), "Gold / 200");
    OFF_THREAD.set(true);
    press(app, Key::Return);
    assert!(app.get_preset_group_sheet_working());
    press(app, Key::Escape);
    assert!(app.get_preset_group_sheet_open(), "up until it lands");
    app.invoke_preset_group_sheet_done();
    land_next(&desk.state, app);
    OFF_THREAD.set(false);
    assert!(!app.get_preset_group_sheet_open());
    assert_eq!(desk.names(), ["Zed", "Gold / 200"]);
    assert!(desk.store.dir().join("Film").join("gold-200.gcp").is_file());
    assert!(!desk.store.dir().join("Film").join("portra.gcp").exists());
    let shown: Vec<String> = app
        .get_preset_names()
        .iter()
        .map(|n| n.to_string())
        .collect();
    assert_eq!(shown, ["Zed", "Gold / 200"]);
    // The keys are the window's again.
    settle(app);
    press(app, "g");
    assert!(app.get_grid_open());
}

/// A name another preset has, in any group and any case, is refused as
/// it is typed and leaves Rename off; the preset's own is not, and a
/// change of case alone goes through.
#[test]
fn a_taken_name_is_refused_as_it_is_typed_and_case_is_not() {
    let desk = Desk::new(
        "preset-rename-taken",
        &[(None, "warm"), (Some("Film"), "Portra")],
    );
    let app = &desk.app;
    desk.rename("warm");
    type_text(app, "portra");
    assert_eq!(
        label_of(app, ERROR),
        "Another preset is already named \"Portra\"."
    );
    press(app, Key::Return);
    assert!(app.get_preset_group_sheet_open());
    app.invoke_preset_group_sheet_done();
    assert_eq!(desk.names(), ["warm", "Portra"], "nothing done");
    press(app, "2");
    assert_eq!(count_id(app, ERROR), 0);
    app.set_preset_group_sheet_name("  ".into());
    app.invoke_preset_group_sheet_done();
    assert!(app.get_preset_group_sheet_open(), "a blank name keeps it");
    app.set_preset_group_sheet_name("Warm".into());
    app.invoke_preset_group_sheet_edited("Warm".into());
    assert_eq!(count_id(app, ERROR), 0);
    app.invoke_preset_group_sheet_done();
    assert!(!app.get_preset_group_sheet_open());
    assert_eq!(desk.names(), ["Warm", "Portra"]);
}

/// A name taken on the disk since the list was read is refused by the
/// rename itself, on the sheet, and so is a preset that is gone.
#[test]
fn what_changed_under_the_sheet_is_said_on_it() {
    let desk = Desk::new("preset-rename-since", &[(None, "Warm")]);
    let app = &desk.app;
    desk.store.save(&light("Cool", 0.1)).unwrap();
    app.invoke_preset_rename(desk.at("Warm"));
    app.set_preset_group_sheet_name("Cool".into());
    app.invoke_preset_group_sheet_done();
    assert!(app.get_preset_group_sheet_open());
    assert!(!app.get_preset_group_sheet_working());
    assert_eq!(
        app.get_preset_group_sheet_note(),
        "Another preset is already named \"Cool\"."
    );
    std::fs::remove_file(desk.store.dir().join("warm.gcp")).unwrap();
    app.set_preset_group_sheet_name("Gold".into());
    app.invoke_preset_group_sheet_done();
    assert_eq!(
        app.get_preset_group_sheet_note(),
        "warm is no longer in the list"
    );
    assert_eq!(desk.names(), ["Cool"]);
}

/// A preset greycard ships has no Rename on its menu, and one of the
/// user's has; a shipped one saved over is the user's.
#[test]
fn a_shipped_preset_has_no_rename() {
    let desk = Desk::new("preset-rename-shipped", &[(None, "Mine")]);
    let app = &desk.app;
    desk.store.seed();
    refresh_presets(&mut desk.state.borrow_mut(), app);
    settle(app);
    let offered = |name: &str| {
        desk.menu(name);
        assert_eq!(count_menu_entries(app, "Move to group"), 1);
        let n = count_menu_entries(app, RENAME);
        press(app, Key::Escape);
        settle(app);
        n
    };
    assert_eq!(offered("Mine"), 1);
    assert_eq!(offered("Classic Silver"), 0);
    app.invoke_preset_rename(desk.at("Classic Silver"));
    assert!(!app.get_preset_group_sheet_open());
    desk.store.save(&light("Classic Silver", 0.2)).unwrap();
    refresh_presets(&mut desk.state.borrow_mut(), app);
    assert_eq!(offered("Classic Silver"), 1);
}

/// The star, the default preset, and the import's preset go along; a
/// history step keeps the name it was laid under. The star holds though
/// the list is read again before the rename lands.
#[test]
fn what_names_a_preset_follows_its_rename() {
    let desk = Desk::new(
        "preset-rename-follow",
        &[(Some("Film"), "Portra"), (None, "Zed")],
    );
    let (app, state) = (&desk.app, &desk.state);
    app.invoke_preset_favorite_toggled(desk.at("Portra"));
    crate::panel::prefs::set_default_preset(&mut state.borrow_mut(), "Film/portra.gcp".into());
    app.set_import_preset("Portra".into());
    settings::Settings::change_at(&desk.settings, |kept| {
        kept.import.preset = "Portra".into();
    });
    app.invoke_preset_applied(desk.at("Portra"));
    settle(app);
    let step = || {
        app.get_history_rows()
            .iter()
            .any(|r| r.name == "Preset: Portra")
    };
    assert!(step());

    app.invoke_preset_rename(desk.at("Portra"));
    app.set_preset_group_sheet_name("Gold".into());
    OFF_THREAD.set(true);
    app.invoke_preset_group_sheet_done();
    // Another reading of the list, once the file has its new name.
    let to = desk.store.dir().join("Film").join("gold.gcp");
    let started = std::time::Instant::now();
    while !to.is_file() && started.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    refresh_presets(&mut state.borrow_mut(), app);
    land_next(state, app);
    OFF_THREAD.set(false);

    let kept = desk.kept();
    assert_eq!(kept.preset_favorites, ["Film/gold.gcp"]);
    assert_eq!(state.borrow().develop.preset_favorites, ["Film/gold.gcp"]);
    // Kept in the settings by `prefs::keep`, which writes none in a test.
    assert_eq!(state.borrow().window.default_preset, "Film/gold.gcp");
    assert_eq!(kept.import.preset, "Gold");
    assert_eq!(app.get_import_preset(), "Gold");
    assert!(step(), "the history is a record");

    // Another's rename moves none of them.
    app.invoke_preset_rename(desk.at("Zed"));
    app.set_preset_group_sheet_name("Zeta".into());
    app.invoke_preset_group_sheet_done();
    let kept = desk.kept();
    assert_eq!(kept.preset_favorites, ["Film/gold.gcp"]);
    assert_eq!(state.borrow().window.default_preset, "Film/gold.gcp");
    assert_eq!(kept.import.preset, "Gold");
}

/// Under a name a preset has, the save sheet says so and its button is
/// Replace; Enter goes to the button, and only answering that writes
/// over the preset, in the file it is in.
#[test]
fn a_save_over_a_preset_asks_first() {
    let desk = Desk::new("preset-save-asks", &[(Some("Film"), "Portra")]);
    let app = &desk.app;
    let text = crate::i18n::text;
    let exposure = || {
        let found = desk.store.find("Portra").unwrap();
        found.preset.edit.light.exposure
    };
    app.set_import_preset("Portra".into());
    app.set_exposure(0.7);
    app.invoke_preset_save_open();
    settle(app);
    assert_eq!(label_of(app, "PresetSheet::save"), text("Save"));
    type_text(app, "portra");
    assert_eq!(
        label_of(app, TAKEN),
        "Another preset is already named \"Portra\"."
    );
    assert_eq!(label_of(app, "PresetSheet::save"), text("Replace"));
    // A name past it is free again.
    press(app, "x");
    assert_eq!(count_id(app, TAKEN), 0);
    assert_eq!(label_of(app, "PresetSheet::save"), text("Save"));
    press(app, Key::Backspace);
    press(app, Key::Return);
    assert!(app.get_preset_open(), "Enter in the field only asks");
    assert_eq!(exposure(), 0.3);
    press(app, Key::Return);
    assert!(!app.get_preset_open(), "and on Replace answers");
    assert_eq!(exposure(), 0.7);
    assert_eq!(desk.names(), ["portra"]);
    assert_eq!(app.get_import_preset(), "portra", "the import's still");
    assert_eq!(
        desk.store.key_of(&desk.store.list()[0].path).as_deref(),
        Some("Film/portra.gcp")
    );
}

/// A preset the list does not have yet, saved by another window, is
/// asked about too, once; a free name saves at once.
#[test]
fn a_save_asks_about_a_preset_saved_elsewhere_since() {
    let desk = Desk::new("preset-save-since", &[]);
    let app = &desk.app;
    app.set_exposure(0.7);
    desk.store.save(&light("Warm", 0.3)).unwrap();
    app.invoke_preset_save_open();
    settle(app);
    type_text(app, "Warm");
    assert_eq!(count_id(app, TAKEN), 0);
    click_id(app, "PresetSheet::save");
    assert!(app.get_preset_open());
    assert_eq!(count_id(app, TAKEN), 1);
    let exposure = || desk.store.list()[0].preset.edit.light.exposure;
    assert_eq!(exposure(), 0.3);
    click_id(app, "PresetSheet::save");
    assert!(!app.get_preset_open());
    assert_eq!(exposure(), 0.7);

    app.invoke_preset_save_open();
    settle(app);
    assert_eq!(count_id(app, TAKEN), 0, "a new sheet starts clear");
    type_text(app, "Cool");
    press(app, Key::Return);
    assert!(!app.get_preset_open());
    assert_eq!(desk.names(), ["Cool", "Warm"]);
}
