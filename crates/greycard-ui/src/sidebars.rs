//! Registry of modules and tools displayed in the left module strip and
//! right tool strip. Each entry specifies an id, display name, keymap action id
//! (resolved through the active keymap), and SVG icon.

use slint::{ModelRc, VecModel};

use crate::{App, SidebarEntry, tr};

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) id: &'static str,
    pub(crate) name: fn() -> String,
    pub(crate) action: &'static str,
    pub(crate) icon: &'static [u8],
}

macro_rules! icon {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../greycard-slint/ui/icons/",
            $file
        ))
    };
}

/// Top-level workspaces in the left module strip.
pub(crate) const MODULES: &[Entry] = &[
    Entry {
        id: "library",
        // Module strip: Library workspace (grid and culling loupe)
        name: || tr!("Library"),
        action: "library",
        icon: icon!("grid-2x2.svg"),
    },
    Entry {
        id: "develop",
        // Module strip: Develop workspace
        name: || tr!("Develop"),
        action: "develop",
        icon: icon!("color-rings.svg"),
    },
];

/// Entries pinned to the bottom of the left module strip.
pub(crate) const MODULE_FOOT: &[Entry] = &[Entry {
    id: "settings",
    // Module strip: Settings sheet
    name: || tr!("Settings"),
    action: "settings",
    icon: icon!("settings.svg"),
}];

/// Develop tools in the right tool strip.
pub(crate) const DEVELOP_TOOLS: &[Entry] = &[
    Entry {
        id: "edit",
        // Tool strip: Develop adjustment sections
        name: || tr!("Edit"),
        action: "loupe",
        icon: icon!("sliders-horizontal.svg"),
    },
    Entry {
        id: "crop",
        // Tool strip: Crop, Rotate, and Perspective
        name: || tr!("Crop"),
        action: "crop",
        icon: icon!("crop.svg"),
    },
    Entry {
        id: "masks",
        // Tool strip: Local adjustment masks
        name: || tr!("Masks"),
        action: "masks-panel",
        icon: icon!("circle-dashed.svg"),
    },
    Entry {
        id: "remove",
        // Tool strip: Heal, clone, and fill retouch tools
        name: || tr!("Retouch"),
        action: "remove",
        icon: icon!("eraser.svg"),
    },
    Entry {
        id: "effects",
        // Tool strip: Vignette, Grain, Bloom, Halation, Diffusion, and Lens blur
        name: || tr!("Effects"),
        action: "effects",
        icon: icon!("sparkles.svg"),
    },
    // Drawn on every frame: the tab's Negative section needs neither a
    // raw nor the film's data (`film-shown` gates the FILM section).
    Entry {
        id: "film",
        // Tool strip: the film simulation, a negative printed on a paper
        name: || tr!("Film"),
        action: "film",
        icon: icon!("film.svg"),
    },
];

/// Library's right tool strip: Info, which shows METADATA beside the
/// grid, and VIEW and METADATA beside the Loupe and Compare.
pub(crate) const LIBRARY_TOOLS: &[Entry] = &[Entry {
    id: "info",
    // Tool strip: Info and Metadata sidebar
    name: || tr!("Info"),
    action: "info",
    icon: icon!("info.svg"),
}];

/// Entries pinned to the bottom of Develop's right tool strip.
pub(crate) const DEVELOP_TOOL_FOOT: &[Entry] = LIBRARY_TOOLS;

fn model(entries: &[Entry]) -> ModelRc<SidebarEntry> {
    let mac = cfg!(target_os = "macos");
    let rows: Vec<SidebarEntry> = entries
        .iter()
        .map(|e| SidebarEntry {
            id: e.id.into(),
            name: (e.name)().into(),
            key: match crate::keys::bound_now(e.action) {
                k if k.is_empty() => Default::default(),
                k => crate::keys::platform(&k, mac).into(),
            },
            icon: slint::Image::load_from_svg_data(e.icon).unwrap_or_default(),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// Return which Develop tools have non-default edits, in [`DEVELOP_TOOLS`] order:
/// Crop checks geometry, Masks checks adjustments, Retouch checks patches,
/// Effects checks its sections' fields (every raw and picture default has
/// them at theirs), Film whether the film is on or the Negative section
/// moved from its default, and Edit checks the remaining fields via
/// [`greycard_library::is_untouched`]. All against `start`, the one the
/// frame's line noted (a default preset's, `Sidecar::noted_start`), so a
/// frame nobody edited has no dot; with none, the defaults.
pub(crate) fn tool_dots(
    edit: &greycard_edit::Edit,
    start: Option<&greycard_edit::Edit>,
    path: &std::path::Path,
    iso: Option<Option<u32>>,
) -> Vec<bool> {
    let plain = start.cloned().unwrap_or_default();
    let effects = edit.vignette != plain.vignette
        || edit.grain != plain.grain
        || edit.effects != plain.effects
        || edit.lens_blur != plain.lens_blur;
    let film =
        !crate::panel::film::stands_as(&edit.film, &plain.film) || edit.negative != plain.negative;
    let rest = || {
        let mut rest = edit.clone();
        rest.geometry = Default::default();
        rest.adjustments.clear();
        rest.retouch.patches.clear();
        rest.vignette = plain.vignette;
        rest.grain = plain.grain;
        rest.effects = plain.effects;
        rest.lens_blur = plain.lens_blur;
        rest.film = plain.film.clone();
        rest.negative = plain.negative.clone();
        !greycard_library::is_untouched(&rest, start, path, iso)
    };
    DEVELOP_TOOLS
        .iter()
        .map(|t| match t.id {
            "crop" => edit.geometry != Default::default(),
            "masks" => !edit.adjustments.is_empty(),
            "remove" => !edit.retouch.patches.is_empty(),
            "effects" => effects,
            "film" => film,
            _ => rest(),
        })
        .collect()
}

/// Update the Develop tool strip's edited-indicator dots for the active frame.
pub(crate) fn show_tool_dots(st: &crate::State, app: &App, edit: &greycard_edit::Edit) {
    let dots = match st.current.and_then(|c| Some((c, st.path_at(c)?))) {
        Some((c, path)) => {
            let iso = st
                .file_at(c)
                .and_then(|f| st.from_row.get(f))
                .and_then(|r| r.iso);
            let start = st
                .sidecar_at(c)
                .and_then(|s| s.noted_start(st.version_of(c)));
            tool_dots(edit, start, path, iso)
        }
        None => Vec::new(),
    };
    use slint::Model;
    if app.get_develop_tool_dots().iter().ne(dots.iter().copied()) {
        app.set_develop_tool_dots(ModelRc::new(VecModel::from(dots)));
    }
}

/// Populate the module and tool strip models on the window in the active language.
pub(crate) fn show(app: &App) {
    app.set_module_entries(model(MODULES));
    app.set_module_foot(model(MODULE_FOOT));
    app.set_develop_tools(model(DEVELOP_TOOLS));
    app.set_develop_tool_foot(model(DEVELOP_TOOL_FOOT));
    app.set_library_tools(model(LIBRARY_TOOLS));
    app.set_view_keys(view_keys());
}

/// The keys of Library's view switch as bound now, in its order: the
/// grid, the Loupe, Compare (crop's key, which is Compare's in
/// Library), and the lightbox.
fn view_keys() -> ModelRc<slint::SharedString> {
    let mac = cfg!(target_os = "macos");
    let keys: Vec<slint::SharedString> = ["library", "loupe", "crop", "lightbox"]
        .iter()
        .map(|id| match crate::keys::bound_now(id) {
            k if k.is_empty() => Default::default(),
            k => crate::keys::platform(&k, mac).into(),
        })
        .collect();
    ModelRc::new(VecModel::from(keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tools_tip_follows_its_key() {
        use slint::Model;
        let app = crate::testing::window(1);
        let crop = |app: &App| {
            app.get_develop_tools()
                .iter()
                .find(|e| e.id == "crop")
                .map(|e| e.key.to_string())
                .unwrap_or_default()
        };
        assert_eq!(crop(&app), "C");
        let masks = app
            .get_develop_tools()
            .iter()
            .find(|e| e.id == "masks")
            .map(|e| e.key.to_string());
        assert_eq!(masks.as_deref(), Some("M"), "M opens the Masks panel");
        let moved = std::collections::BTreeMap::from([("crop".to_string(), "K".to_string())]);
        crate::keys::load(&app, &moved);
        assert_eq!(crop(&app), "K");
        crate::keys::load(&app, &Default::default());
        assert_eq!(crop(&app), "C");
    }

    /// The view switch's tips name the keys as bound now: C for
    /// Compare, and the key it is moved to.
    #[test]
    fn the_view_switchs_tips_follow_their_keys() {
        use slint::Model;
        let app = crate::testing::window(1);
        let keys = |app: &App| -> Vec<String> {
            app.get_view_keys().iter().map(|k| k.to_string()).collect()
        };
        assert_eq!(keys(&app), ["G", "E", "C", "L"]);
        let moved = std::collections::BTreeMap::from([("crop".to_string(), "K".to_string())]);
        crate::keys::load(&app, &moved);
        assert_eq!(keys(&app), ["G", "E", "K", "L"]);
        crate::keys::load(&app, &Default::default());
        assert_eq!(keys(&app)[2], "C");
    }

    #[test]
    fn the_strips_open_their_panels_and_the_lit_one_shuts() {
        let app = crate::testing::window(3);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        crate::testing::settle(&app);
        let icon = |id: &str| {
            crate::testing::keyed(&app, "StripIcon::root", id)
                .unwrap_or_else(|| panic!("the {id} icon"))
        };
        assert_eq!(app.get_tool_lit(), "edit");
        icon("crop").invoke_accessible_default_action();
        assert_eq!(app.get_panel_tab(), "Crop");
        assert_eq!(app.get_tool_lit(), "crop");
        icon("crop").invoke_accessible_default_action();
        assert!(app.get_right_hidden(), "clicking the active tool hides it");
        assert_eq!(app.get_tool_lit(), "");
        icon("masks").invoke_accessible_default_action();
        assert!(!app.get_right_hidden());
        assert_eq!(app.get_panel_tab(), "Masks");
        crate::testing::press(&app, "q");
        assert_eq!(app.get_panel_tab(), "Retouch");
        crate::testing::press(&app, "q");
        assert!(app.get_right_hidden(), "Q again hides the panel");
        // Crop hotkey (R) expands a collapsed right sidebar.
        crate::testing::press(&app, "r");
        assert!(!app.get_right_hidden(), "R expands the right sidebar");
        assert_eq!(app.get_panel_tab(), "Crop");
        // M opens the Masks panel and makes no mask, and M again shuts
        // the sidebar, as the strip's Masks button does.
        crate::testing::press(&app, "m");
        assert!(!app.get_right_hidden());
        assert_eq!(app.get_panel_tab(), "Masks");
        assert_eq!(app.get_tool_lit(), "masks");
        assert!(state.borrow().develop.edit.adjustments.is_empty());
        assert_eq!(app.get_placing(), "");
        crate::testing::press(&app, "m");
        assert!(app.get_right_hidden(), "M again hides the panel");
        crate::testing::press(&app, "m");
        assert!(!app.get_right_hidden(), "M expands the right sidebar");
        assert_eq!(app.get_panel_tab(), "Masks");
        // Info sits at the foot of Develop's right strip: the frame's
        // card in the panel head's place, and METADATA under it. The
        // card opens on a click.
        icon("info").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert_eq!(app.get_panel_tab(), "Info");
        assert_eq!(app.get_tool_lit(), "info");
        assert_eq!(crate::testing::count_id(&app, "App::develop-meta"), 1);
        assert_eq!(crate::testing::count_id(&app, "App::head"), 0);
        assert_eq!(crate::testing::count_id(&app, "App::develop-card"), 1);
        assert!(!app.get_info_expanded());
        let (at, size) = crate::testing::by_id(&app, "App::develop-card");
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert!(app.get_info_expanded(), "a click opens the card");
        let effects_y = icon("effects").absolute_position().y;
        let info_y = icon("info").absolute_position().y;
        assert!(
            info_y > effects_y + 100.0,
            "info sits at bottom of right strip: {info_y} vs {effects_y}"
        );
        icon("edit").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert_eq!(app.get_panel_tab(), "Develop");
        assert_eq!(crate::testing::count_id(&app, "App::head"), 1);
        // H is Retouch, as Q is; I is Info, and again puts it away.
        crate::testing::press(&app, "h");
        assert_eq!(app.get_tool_lit(), "remove");
        // Shift+E is Effects, after Retouch on the strip; its icon too.
        crate::testing::press_shift(&app, "E");
        assert_eq!(app.get_panel_tab(), "Effects");
        assert_eq!(app.get_tool_lit(), "effects");
        crate::testing::press_shift(&app, "E");
        assert!(app.get_right_hidden(), "Shift+E again hides the panel");
        icon("effects").invoke_accessible_default_action();
        assert!(!app.get_right_hidden());
        assert_eq!(app.get_panel_tab(), "Effects");
        assert!(
            icon("effects").absolute_position().y > icon("remove").absolute_position().y,
            "Effects under Retouch"
        );
        crate::testing::press(&app, "i");
        assert_eq!(app.get_tool_lit(), "info");
        crate::testing::press(&app, "i");
        assert!(app.get_right_hidden(), "I again hides the panel");
        crate::testing::press(&app, "i");
        assert_eq!(app.get_panel_tab(), "Info");

        // Library, by its icon: the grid, Info beside it closed at first.
        icon("library").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "library");
        assert!(app.get_grid_open());
        assert!(app.get_right_hidden(), "Info beside the grid starts closed");
        icon("info").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert!(app.get_library_right());
        assert_eq!(crate::testing::count_id(&app, "App::library-meta"), 1);
        assert_eq!(crate::testing::count_id(&app, "App::library-card"), 1);
        assert!(app.get_info_expanded(), "the card is as Develop left it");
        crate::testing::press(&app, "i");
        assert!(!app.get_library_right(), "I puts Info away");

        // The Loupe is Library's: its panels are the grid's, under the
        // same Info icon, VIEW and METADATA in the right one, and I is
        // its as the grid's.
        crate::testing::cull_toggled(&app);
        crate::testing::settle(&app);
        assert!(app.get_cull_mode());
        assert_eq!(app.get_workspace(), "library");
        assert!(app.get_right_hidden(), "closed, as I left it in the grid");
        assert_eq!(app.get_tool_lit(), "");
        icon("info").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert!(!app.get_right_hidden());
        assert_eq!(app.get_tool_lit(), "info");
        assert_eq!(app.get_panel_tab(), "Cull");
        assert_eq!(crate::testing::count_id(&app, "App::view-section"), 1);
        assert_eq!(crate::testing::count_id(&app, "App::head"), 1);
        assert_eq!(
            crate::testing::count_id(&app, "App::loupe-card"),
            1,
            "the Loupe's panel is headed by the photo's card"
        );
        crate::testing::press(&app, "i");
        assert!(app.get_right_hidden(), "I puts the Loupe's panel away");
        crate::testing::press(&app, "i");
        assert!(!app.get_right_hidden());
        // Back to the grid: Info as the Loupe left it, open.
        crate::testing::press(&app, "g");
        crate::testing::settle(&app);
        assert!(app.get_grid_open());
        assert!(
            app.get_library_right(),
            "one Info for the grid and the Loupe"
        );
        crate::testing::press(&app, "i");
        assert!(!app.get_library_right());

        // Settings and Help are action triggers, not toggle buttons.
        assert_eq!(icon("settings").accessible_checked(), Some(false));
        let help = crate::testing::keyed(&app, "StripIcon::root", "help").expect("help icon");
        assert_eq!(help.accessible_checked(), Some(false));

        // The lightbox has the whole window: no strips and no top bar,
        // and I lights nothing.
        app.invoke_lightbox_enter();
        crate::testing::settle(&app);
        assert!(app.get_right_hidden());
        assert_eq!(
            (app.get_edge_l(), app.get_edge_r(), app.get_top_h()),
            (0.0, 0.0, 0.0)
        );
        crate::testing::press(&app, "i");
        crate::testing::settle(&app);
        assert!(app.get_right_hidden());
        assert_eq!(app.get_tool_lit(), "");
        app.invoke_lightbox_leave();
        crate::testing::settle(&app);
        assert_eq!(app.get_top_h(), crate::testing::TOP_BAR);

        // Develop, by Ctrl+2. Tab puts the panes away and the strips and
        // the top bar with them, each leaving its handle; Tab again
        // brings all back. Panes put away by hand leave the strips.
        crate::testing::press_ctrl(&app, "2");
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "develop");
        crate::testing::press(&app, slint::platform::Key::Tab);
        crate::testing::settle(&app);
        assert!(app.invoke_picture_only_active());
        // The handles are all that is left of the edges.
        for id in ["App::left-handle", "App::right-handle", "App::top-handle"] {
            assert_eq!(crate::testing::count_id(&app, id), 1, "{id}");
        }
        let (_, handle) = crate::testing::by_id(&app, "App::left-handle");
        assert_eq!(
            (app.get_edge_l(), app.get_edge_r(), app.get_top_h()),
            (handle.width, handle.width, handle.width)
        );
        crate::testing::press(&app, slint::platform::Key::Tab);
        crate::testing::settle(&app);
        assert!(!app.invoke_picture_only_active());
        assert!(!app.get_left_hidden() && !app.get_right_hidden());
        assert!(!app.get_top_hidden() && !app.get_modules_hidden() && !app.get_tools_hidden());
        for key in [
            slint::platform::Key::F6,
            slint::platform::Key::F7,
            slint::platform::Key::F8,
        ] {
            crate::testing::press(&app, key);
        }
        assert!(app.get_left_hidden() && app.get_right_hidden() && app.get_strip_hidden());
        assert!(
            !app.get_top_hidden() && !app.get_modules_hidden() && !app.get_tools_hidden(),
            "put away by hand, the strips stay"
        );
        assert_eq!(app.get_top_h(), crate::testing::TOP_BAR);
        for key in [
            slint::platform::Key::F6,
            slint::platform::Key::F7,
            slint::platform::Key::F8,
        ] {
            crate::testing::press(&app, key);
        }

        // Frozen export-queue Develop frames ignore tool switches and light no edit tool.
        app.set_panel_tab("Develop".into());
        app.set_frozen(true);
        crate::testing::settle(&app);
        assert_eq!(app.get_tool_lit(), "");
        icon("crop").invoke_accessible_default_action();
        crate::testing::press(&app, "i");
        crate::testing::settle(&app);
        assert_eq!(app.get_panel_tab(), "Develop");
        assert_eq!(app.get_tool_lit(), "");
        app.set_frozen(false);
        crate::testing::settle(&app);
    }

    /// Library's right panel is one state for the grid, the Loupe and
    /// Compare, with a first-time default for each: the grid leaves it
    /// closed, the Loupe opens it, and from then on it is as it was
    /// left, a hand's close too, and read back after a restart.
    #[test]
    fn librarys_right_panel_opens_first_in_the_loupe_and_is_one_state() {
        use crate::settings::Settings;
        let opened = |count: usize| {
            let app = crate::testing::window(count);
            let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(count));
            app.invoke_select(0);
            crate::testing::settle(&app);
            (app, state, worker)
        };
        let (app, _state, _worker) = opened(3);
        assert!(!app.get_library_right_set());
        // The grid first: closed, and nothing set by it.
        crate::testing::press_ctrl(&app, "1");
        crate::testing::settle(&app);
        assert!(app.get_grid_open());
        assert!(app.get_right_hidden(), "closed beside the grid at first");
        assert!(!app.get_library_right_set());
        // The Loupe: open, and set.
        crate::testing::press(&app, "e");
        crate::testing::settle(&app);
        assert!(app.get_cull_mode() && !app.get_grid_open());
        assert!(!app.get_right_hidden(), "open in the Loupe at first");
        assert!(app.get_library_right_set());
        // Back to the grid: as the Loupe left it.
        crate::testing::press(&app, "g");
        crate::testing::settle(&app);
        assert!(app.get_library_right(), "still open beside the grid");
        // Closed by hand in the grid: closed in the Loupe and Compare.
        crate::testing::press(&app, "i");
        crate::testing::settle(&app);
        assert!(!app.get_library_right());
        crate::testing::press(&app, "e");
        crate::testing::settle(&app);
        assert!(app.get_right_hidden(), "the close carries to the Loupe");
        crate::testing::press(&app, "c");
        crate::testing::settle(&app);
        assert!(app.get_right_hidden(), "and to Compare");

        // A restart reads it back: closed, and no first-time default.
        let settings = Settings {
            sidebars: crate::panes::folds(&app),
            library_right_set: Some(app.get_library_right_set()),
            ..Settings::default()
        };
        let (again, _state, _worker) = opened(3);
        crate::panes::show_folds(&again, &settings, false);
        assert!(again.get_library_right_set());
        crate::testing::press_ctrl(&again, "1");
        crate::testing::settle(&again);
        crate::testing::press(&again, "e");
        crate::testing::settle(&again);
        assert!(again.get_cull_mode());
        assert!(again.get_right_hidden(), "closed after the restart");

        // Never set: saved as such, the Loupe still opens it the first
        // time after a restart.
        let unset = Settings {
            sidebars: [("library".to_string(), [false, true])].into(),
            library_right_set: Some(false),
            ..Settings::default()
        };
        let (fresh, _state, _worker) = opened(3);
        crate::panes::show_folds(&fresh, &unset, false);
        assert!(!fresh.get_library_right_set());
        crate::testing::press_ctrl(&fresh, "1");
        crate::testing::settle(&fresh);
        crate::testing::press(&fresh, "e");
        crate::testing::settle(&fresh);
        assert!(!fresh.get_right_hidden(), "open the first time");
        // A file from before the key, with a Library fold: set.
        let older = Settings {
            sidebars: [("library".to_string(), [false, true])].into(),
            ..Settings::default()
        };
        assert!(crate::panes::library_right_set(&older));
        assert!(!crate::panes::library_right_set(&Settings::default()));
    }

    /// Each workspace's folds are saved apart and read back: Library's
    /// (its grid's and its Loupe's alike) and Develop's sidebars. A
    /// settings file from before they were saved apart gives each the
    /// one pair it had, except Info beside the grid, which starts
    /// closed.
    #[test]
    fn each_views_folds_are_saved_and_read_back() {
        use crate::settings::Settings;
        let app = crate::testing::window(3);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        crate::testing::settle(&app);
        // Develop: the left pane away.
        crate::testing::press(&app, slint::platform::Key::F7);
        // The grid: Info open.
        crate::testing::press_ctrl(&app, "1");
        crate::testing::settle(&app);
        crate::testing::press(&app, "i");
        // The Loupe: Library's, so its panel away is the grid's Info
        // away.
        crate::testing::cull_toggled(&app);
        crate::testing::settle(&app);
        crate::testing::press(&app, slint::platform::Key::F8);
        let saved = crate::panes::folds(&app);
        assert_eq!(saved["develop"], [true, false]);
        assert_eq!(saved["library"], [false, true]);
        assert!(!saved.contains_key("cull"));

        // Read back into a new window, opened on Develop.
        let again = crate::testing::window(3);
        let settings = Settings {
            sidebars: saved,
            ..Settings::default()
        };
        crate::panes::show_folds(&again, &settings, false);
        assert!(
            again.get_left_hidden() && !again.get_right_hidden(),
            "Develop's"
        );
        assert_eq!(
            (
                again.get_library_layout().hidden.left,
                again.get_library_layout().hidden.right
            ),
            (false, true)
        );
        // `--hide-panels` puts the shown view's away for the run, and
        // saves nothing of it.
        crate::panes::show_folds(&again, &settings, true);
        assert!(again.get_left_hidden() && again.get_right_hidden());
        assert_eq!(crate::panes::folds(&again)["library"], [false, true]);

        // From an older file: the one pair, and Info closed.
        let older = Settings {
            hide_left: true,
            ..Settings::default()
        };
        let old = crate::testing::window(3);
        crate::panes::show_folds(&old, &older, false);
        let read = crate::panes::folds(&old);
        assert_eq!(read["develop"], [true, false]);
        assert_eq!(read["library"], [true, true]);
    }

    /// At the window's least size Develop's right strip still holds
    /// its five tools and Info at its foot, apart, all in the window
    /// (670 by 531 when this was written).
    #[test]
    fn the_develop_strip_fits_at_the_least_window() {
        use slint::ComponentHandle;
        let app = crate::testing::window(3);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        crate::testing::settle(&app);
        let (w, h) = (app.get_least_width(), app.get_least_height());
        app.window().set_size(slint::LogicalSize::new(w, h));
        crate::testing::settle(&app);
        let icon = |id: &str| {
            let e = crate::testing::keyed(&app, "StripIcon::root", id)
                .unwrap_or_else(|| panic!("the {id} icon"));
            (e.absolute_position().y, e.size().height)
        };
        let (effects, size) = icon("effects");
        let (info, _) = icon("info");
        assert!(info >= effects + size, "Info under Effects at {h}");
        assert!(info + size <= h, "Info in the window at {h}");
    }

    /// The Effects tab for the owner's eye, drawn by Slint's software
    /// renderer: its sections at their defaults, Bloom and Halation in
    /// use with Diffusion switched off and the tool's dot lit, every
    /// section folded, and the Edit tab after the move. Run with
    /// `GREYCARD_EFFECTS_CAPTURES=DIR` and `--ignored`.
    #[test]
    #[ignore]
    fn capture_the_effects_tab() {
        use slint::ComponentHandle;
        let Some(dir) = std::env::var_os("GREYCARD_EFFECTS_CAPTURES") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::testing::drawing_backend();
        let app = crate::testing::window(3);
        crate::panel::order::install(&app);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        let shot = |app: &App, name: &str, h: f32| {
            app.window().set_size(slint::LogicalSize::new(1600.0, h));
            app.set_panel_scroll(0.0);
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
        let folds = |folded: bool| {
            for (_, _, set) in crate::panel::edit::FOLDS {
                set(&app, folded);
            }
        };
        folds(false);
        app.set_panel_tab("Effects".into());
        shot(&app, "1-effects-defaults", 1000.0);
        shot(&app, "1-effects-defaults-whole", 2300.0);
        app.set_bloom_amount(0.4);
        app.set_bloom_threshold(-1.0);
        app.set_halation_amount(0.3);
        app.set_halation_hue(30.0);
        app.set_diffusion_amount(0.2);
        app.set_diffusion_enabled(false);
        app.set_collapsed_vignette(true);
        app.set_collapsed_grain(true);
        app.set_collapsed_lens_blur(true);
        app.set_develop_tool_dots(ModelRc::new(VecModel::from(vec![
            false, false, false, false, true,
        ])));
        shot(&app, "2-effects-bloom-halation-diffusion-off", 1000.0);
        folds(true);
        shot(&app, "3-effects-folded", 1000.0);
        folds(false);
        app.set_panel_tab("Develop".into());
        shot(&app, "4-edit-tab-whole", 4000.0);
        folds(true);
        // Slint's software renderer panics on CURVES folded or scrolled
        // part out of view over an open frame; it is left open here.
        app.set_collapsed_curves(false);
        shot(&app, "4-edit-tab-folded", 1000.0);
    }

    #[test]
    fn show_loupe_stays_in_grid_when_no_folder_is_open() {
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_grid_open(true);
        crate::testing::settle(&app);
        crate::testing::press(&app, "e");
        crate::testing::settle(&app);
        assert!(app.get_grid_open(), "no folder open: stay in the grid");
        assert_eq!(app.get_workspace(), "library");
    }

    /// Collapsing the left panel and filmstrip from their headers shows
    /// matching edge handles that restore them when clicked.
    #[test]
    fn the_left_panel_and_the_strip_shut_from_their_heads() {
        let app = crate::testing::window(3);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        crate::testing::settle(&app);
        let count = |id: &str| crate::testing::count_id(&app, id);
        assert_eq!(count("App::left-handle"), 0, "open, no handle");
        assert_eq!(app.get_edge_b(), 0.0, "nor at the foot");
        crate::testing::click_id(&app, "App::left-collapse");
        assert!(app.get_left_hidden());
        assert_eq!(count("App::left-handle"), 1);
        crate::testing::click_id(&app, "App::left-handle");
        assert!(!app.get_left_hidden());
        crate::testing::click_id(&app, "StripBar::strip-collapse");
        assert!(app.get_strip_hidden());
        assert!(app.get_edge_b() > 0.0, "its handle along the foot");
        crate::testing::click_id(&app, "App::left-collapse");
        assert!(app.get_left_hidden());
        let (_, left_size) = crate::testing::by_id(&app, "App::left-handle");
        let (_, bottom_size) = crate::testing::by_id(&app, "App::bottom-strip");
        assert_eq!(
            bottom_size.height, left_size.width,
            "bottom handle height matches left handle width"
        );
        crate::testing::click_id(&app, "App::left-handle");
        assert!(!app.get_left_hidden());
        crate::testing::click_id(&app, "App::bottom-strip");
        assert!(!app.get_strip_hidden());
    }

    /// Library shows the Open folder icon in the left panel head (Develop
    /// does not), and empty ROOTS and COLLECTIONS lists show an empty-state link.
    #[test]
    fn librarys_panel_opens_from_its_head_and_empty_lists_offer_a_step() {
        let app = crate::testing::window(3);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        let count = |id: &str| crate::testing::count_id(&app, id);
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "develop");
        assert_eq!(count("App::left-open"), 0, "none in Develop");
        assert_eq!(count("App::left-collapse"), 1);
        app.invoke_workspace_asked("library".into());
        // No roots, as the roots' pane says when there are none.
        app.set_library_note(crate::tr!("No folders in the library yet").into());
        crate::testing::settle(&app);
        assert_eq!(count("App::left-open"), 1, "the head's icon");
        assert_eq!(
            crate::testing::label_of(&app, "App::left-open"),
            crate::tr!("Open folder...")
        );
        assert_eq!(count("RootsSection::add-link"), 1);
        assert_eq!(count("CollectionsSection::new-link"), 1);
    }

    /// Header `+` menus in PRESETS and COLLECTIONS invoke their callbacks.
    #[test]
    fn the_sections_buttons_are_in_their_add_menus() {
        use slint::ComponentHandle;
        use std::cell::RefCell;
        use std::rc::Rc;
        let app = crate::testing::window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        app.set_set_count(2);
        crate::testing::settle(&app);
        let seen = Rc::new(RefCell::new(Vec::<&str>::new()));
        let s = seen.clone();
        app.on_preset_import(move || s.borrow_mut().push("import"));
        let s = seen.clone();
        app.on_preset_save_open(move || s.borrow_mut().push("save"));
        let s = seen.clone();
        app.on_sync_open_asked(move || s.borrow_mut().push("sync"));
        let s = seen.clone();
        app.on_collection_new(move || s.borrow_mut().push("collection"));
        for entry in [
            "Import preset...",
            "Save current settings as preset...",
            "Sync...",
        ] {
            crate::testing::choose_add(&app, "PresetsSection", entry);
        }
        app.invoke_workspace_asked("library".into());
        crate::testing::settle(&app);
        crate::testing::choose_add(&app, "CollectionsSection", "New collection...");
        assert_eq!(*seen.borrow(), ["import", "save", "sync", "collection"]);
    }

    #[test]
    fn every_entry_has_an_icon_and_a_unique_id() {
        for set in [
            MODULES,
            MODULE_FOOT,
            DEVELOP_TOOLS,
            DEVELOP_TOOL_FOOT,
            LIBRARY_TOOLS,
        ] {
            for e in set {
                assert!(
                    slint::Image::load_from_svg_data(e.icon).is_ok(),
                    "{}'s icon",
                    e.id
                );
            }
            let mut ids: Vec<&str> = set.iter().map(|e| e.id).collect();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), set.len());
        }
    }

    #[test]
    fn a_tools_dot_follows_its_part() {
        use greycard_edit::{Adjustment, Edit, retouch::Patch};
        let raw = std::path::Path::new("a.nef");
        let dots = |e: &Edit| tool_dots(e, None, raw, None);
        let ids: Vec<_> = DEVELOP_TOOLS.iter().map(|t| t.id).collect();
        assert_eq!(ids, ["edit", "crop", "masks", "remove", "effects", "film"]);
        let base = Edit::default();
        assert_eq!(dots(&base), [false; 6]);
        let mut e = base.clone();
        e.light.exposure = 0.5;
        assert_eq!(dots(&e), [true, false, false, false, false, false]);
        let mut e = base.clone();
        e.geometry.angle = 2.0;
        assert_eq!(dots(&e), [false, true, false, false, false, false]);
        let mut e = base.clone();
        e.adjustments.push(Adjustment::default());
        assert_eq!(dots(&e), [false, false, true, false, false, false]);
        let mut e = base.clone();
        e.retouch.patches.push(Patch::default());
        assert_eq!(dots(&e), [false, false, false, true, false, false]);
        // The film lights the Film tab's dot alone while it is on; its
        // stocks named with it off light none.
        let mut e = base.clone();
        e.film.negative = "kodak_portra_400".into();
        e.film.paper = "kodak_portra_endura".into();
        assert_eq!(dots(&e), [false; 6]);
        e.film.enabled = true;
        assert_eq!(dots(&e), [false, false, false, false, false, true]);
        // The Negative section is the Film tab's: switched on, or a
        // setting moved, it lights the Film tab's dot and not Edit's.
        let negatives: [fn(&mut Edit); 2] =
            [|e| e.negative.enabled = true, |e| e.negative.exposure = 0.5];
        for set in negatives {
            let mut e = base.clone();
            set(&mut e);
            assert_eq!(dots(&e), [false, false, false, false, false, true], "{e:?}");
        }
        // The Effects tab's sections light its dot and not Edit's, each
        // of them, a switch as well as a slider.
        let effects: [fn(&mut Edit); 7] = [
            |e| e.vignette.amount = -1.0,
            |e| e.grain.amount = 0.3,
            |e| e.effects.bloom.amount = 0.2,
            |e| e.effects.halation.enabled = false,
            |e| e.effects.diffusion.radius = 0.03,
            |e| e.lens_blur.enabled = true,
            |e| e.grain.enabled = false,
        ];
        for set in effects {
            let mut e = base.clone();
            set(&mut e);
            assert_eq!(dots(&e), [false, false, false, false, true, false], "{e:?}");
        }
        // Against a default preset's start, what the preset set lights
        // nothing, and going back to the default does.
        let mut start = base.clone();
        start.grain.amount = 0.3;
        start.film.enabled = true;
        start.light.exposure = 0.5;
        let mut e = start.clone();
        assert_eq!(tool_dots(&e, Some(&start), raw, None), [false; 6]);
        e.grain.amount = 0.0;
        assert_eq!(
            tool_dots(&e, Some(&start), raw, None),
            [false, false, false, false, true, false]
        );
        assert_eq!(
            tool_dots(&base, Some(&start), raw, None),
            [true, false, false, false, true, true]
        );
        // A picture's default is the effects' default too.
        let jpeg = std::path::Path::new("a.jpg");
        assert_eq!(
            tool_dots(&Edit::for_picture(), None, jpeg, None),
            [false; 6]
        );
    }
}
