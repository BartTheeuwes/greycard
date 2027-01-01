use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use slint::platform::Key;

use crate::i18n::text;
use crate::panel::deliver::{ASKED, CHOSEN, read_sheet, show_presets_picker, show_sheet};
use crate::sheet::{ExportPreset, MARK_TEXT, Sheet};
use crate::testing::{all_by_id, count_id, keyed, menu_entries, press, settle};
use crate::{App, Shared, export, export_menu, settings};

/// Open the Export menu by clicking the top bar button.
fn open(app: &App) {
    crate::testing::click_id(app, "TopBar::export-button");
    settle(app);
}

fn button(app: &App) -> ElementHandle {
    all_by_id(app, "TopBar::export-button").remove(0)
}

/// Visible menu row keys in top-to-bottom order. A preset's is its name
/// after "preset:".
fn rows(app: &App) -> Vec<String> {
    menu_entries(app)
        .iter()
        .map(|r| crate::testing::key_of(r).unwrap_or_default())
        .collect()
}

/// Menu title and section headings in top-to-bottom order.
fn heads(app: &App) -> Vec<String> {
    let mut found: Vec<ElementHandle> =
        ElementHandle::find_by_element_type_name(app, "PopHead").collect();
    found.sort_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y));
    found
        .iter()
        .map(|h| h.accessible_label().unwrap_or_default().to_string())
        .collect()
}

fn row(app: &App, key: &str) -> ElementHandle {
    menu_entries(app)
        .into_iter()
        .find(|r| crate::testing::key_of(r).as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no row {key:?}"))
}

fn words(app: &App, key: &str) -> String {
    row(app, key)
        .accessible_label()
        .unwrap_or_default()
        .to_string()
}

fn line(app: &App, key: &str) -> String {
    row(app, key)
        .accessible_description()
        .unwrap_or_default()
        .to_string()
}

fn pick(app: &App, key: &str) {
    row(app, key).invoke_accessible_default_action();
    settle(app);
}

fn preset(name: &str, sheet: Sheet) -> ExportPreset {
    ExportPreset {
        name: name.into(),
        sheet,
    }
}

/// A sheet that asks the menu for its folder.
fn in_folder() -> Sheet {
    Sheet {
        place: crate::sheet::IN_FOLDER.into(),
        ..Sheet::default()
    }
}

/// Five presets, as the design's example has them.
fn five() -> Vec<ExportPreset> {
    vec![
        preset(
            "Web 2048",
            Sheet {
                size: "2048".into(),
                mark: MARK_TEXT.into(),
                mark_text: "me".into(),
                ..in_folder()
            },
        ),
        preset(
            "Client proofs",
            Sheet {
                quality: 85.0,
                size: "1024".into(),
                subfolder: "proofs".into(),
                place: crate::sheet::BESIDE.into(),
                ..in_folder()
            },
        ),
        preset(
            "Print",
            Sheet {
                format: "TIFF 16-bit".into(),
                border: true,
                ..in_folder()
            },
        ),
        preset(
            "Archive",
            Sheet {
                format: "TIFF 16-bit".into(),
                space: "Adobe RGB".into(),
                ..in_folder()
            },
        ),
        preset(
            "Instagram",
            Sheet {
                quality: 90.0,
                size: "Custom".into(),
                custom: "1080".into(),
                ..in_folder()
            },
        ),
    ]
}

fn picture(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([(x * 5) as u8, (y * 7) as u8, ((x + y) * 3) as u8])
    })
    .save(path)
    .unwrap();
}

/// Set up a window with one test image, a scratch settings file, and an output folder.
fn with_a_picture(app: &App, dir: &Path) -> (Rc<Shared>, PathBuf, PathBuf) {
    let source = dir.join("shoot").join("frame.png");
    picture(&source);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let file = dir.join("greycard").join("settings.json");
    settings::Settings::default().save_to(&file);
    let (state, _worker) = crate::testing::state_for(app, vec![source]);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.window.settings_file = Some(file.clone());
    }
    app.set_selected(0);
    ASKED.with(|a| a.borrow_mut().take());
    CHOSEN.with(|c| c.borrow_mut().take());
    (state, file, out)
}

fn wait_for(file: &Path) {
    let start = Instant::now();
    while !file.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{} written",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn set_over(app: &App, state: &Rc<Shared>) {
    state.borrow_mut().work.exporting = None;
    app.set_export_running(false);
    slint::platform::update_timers_and_animations();
}

#[test]
fn the_button_is_dimmed_when_no_export_can_start() {
    let app = crate::testing::window(3);
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    settle(&app);
    let (at, size) = crate::testing::by_id(&app, "TopBar::export-button");
    let (help, help_size) = crate::testing::by_id(&app, "TopBar::help");
    assert!(at.x + size.width <= help.x, "left of Help");
    assert_eq!(size, help_size, "a strip's icon");
    assert_eq!(crate::testing::words_of(&button(&app)), text("Export"));
    assert_eq!(
        button(&app).accessible_description().as_deref(),
        Some(""),
        "no key on its card"
    );

    app.set_selected(-1);
    assert_eq!(button(&app).accessible_enabled(), Some(false), "no frame");
    open(&app);
    assert!(rows(&app).is_empty(), "a dimmed button opens nothing");

    app.set_selected(0);
    assert_eq!(button(&app).accessible_enabled(), Some(true));
    app.set_export_open(true);
    assert_eq!(button(&app).accessible_enabled(), Some(false), "the dialog");
    app.set_export_open(false);
    app.set_busy(true);
    assert_eq!(button(&app).accessible_enabled(), Some(false), "developing");
    app.set_busy(false);
    app.set_export_running(true);
    assert_eq!(button(&app).accessible_enabled(), Some(false), "exporting");
    app.set_export_running(false);
    app.set_export_queue_busy(true);
    assert_eq!(button(&app).accessible_enabled(), Some(false), "the queue");
    app.set_export_queue_busy(false);
    assert_eq!(button(&app).accessible_enabled(), Some(true));
    app.set_culling(true);
    settle(&app);
    assert_eq!(button(&app).accessible_enabled(), Some(true), "culling");
    app.set_culling(false);
    settle(&app);

    assert_eq!(button(&app).accessible_checkable(), Some(false));
    assert_eq!(button(&app).accessible_expanded(), Some(false));
    open(&app);
    assert!(!rows(&app).is_empty());
    assert_eq!(
        button(&app).accessible_expanded(),
        Some(true),
        "expanded while menu is open"
    );
    // Starting an export closes the open menu.
    app.set_export_running(true);
    settle(&app);
    assert!(rows(&app).is_empty(), "closed when button dims");
}

/// The set now under way, once every frame of it is written whole: a
/// file is there before all of it is ([`wait_for`]), and is read here.
fn exported(state: &Rc<Shared>, frames: usize) {
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.total, frames);
    let start = Instant::now();
    loop {
        let t = set.tally();
        assert!(t.failed.is_empty(), "{:?}", t.failed);
        if t.exported == frames {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "{t:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The mean of the picture at `file`, 0 to 255.
fn mean(file: &Path) -> f64 {
    let picture = image::open(file).unwrap().to_rgb8();
    let sum: u64 = picture.as_raw().iter().map(|&v| u64::from(v)).sum();
    sum as f64 / picture.as_raw().len() as f64
}

/// Export from the Loupe on the camera's JPEG, from Compare, and from
/// the grid gone back to from there: the button and Ctrl+E work in each,
/// and what is written is the frame the selection is on, under its own
/// saved edit. The panel, which holds the frame developed last, has no
/// say.
#[test]
fn export_works_in_the_loupe_in_compare_and_back_in_the_grid() {
    let app = crate::testing::window(3);
    let dir = crate::testing::scratch_dir("export-menu-culling");
    let files: Vec<PathBuf> = ["bright.png", "dark.png", "middle.png"]
        .iter()
        .map(|n| dir.join("shoot").join(n))
        .collect();
    files.iter().for_each(|f| picture(f));
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let file = dir.join("greycard").join("settings.json");
    settings::Settings {
        exported: true,
        ..settings::Settings::default()
    }
    .save_to(&file);
    let (state, _worker) = crate::testing::state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.window.settings_file = Some(file);
        st.work.export_last_folder = Some(out.clone());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
        for (sidecar, exposure) in st.sidecars.iter_mut().zip([3.0, -5.0, -1.0]) {
            let mut edit = sidecar.current().clone();
            edit.light.exposure = exposure;
            sidecar.record(edit);
        }
    }
    app.set_export_format("PNG".into());
    // The bright frame developed, its edit on the panel.
    app.invoke_select(0);
    app.set_busy(false);
    settle(&app);
    assert_eq!(app.get_exposure(), 3.0);

    // Into the Loupe on the camera's JPEG, and on to the dark frame.
    crate::testing::open_loupe(&app);
    app.invoke_select(1);
    settle(&app);
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(app.get_exposure(), 3.0, "the panel is the bright one's");
    let (dark, middle) = (0.0..40.0, 40.0..100.0);
    let export = |frame: usize, name: &str, of: &std::ops::Range<f64>, place: &str| {
        assert!(app.get_culling(), "{place}: the camera's JPEG");
        assert!(!app.get_busy(), "{place}");
        assert_eq!(state.borrow().current, Some(frame), "{place}");
        assert_eq!(button(&app).accessible_enabled(), Some(true), "{place}");
        crate::testing::press_ctrl(&app, "e");
        exported(&state, 1);
        let mean = mean(&out.join(name));
        assert!(of.contains(&mean), "{place}: its own edit's, not {mean}");
        set_over(&app, &state);
        settle(&app);
    };
    assert!(!app.get_grid_open());
    export(1, "dark.png", &dark, "the Loupe");

    press(&app, "r");
    settle(&app);
    assert_eq!(app.get_library_view(), "compare");
    // Compare opens the candidate, the frame after the pinned one: it
    // is what goes, under its own edit and neither of the others'.
    export(2, "middle.png", &middle, "Compare as it opens");
    // Back to the pinned dark frame.
    press(&app, "\\");
    settle(&app);
    export(1, "dark-1.png", &dark, "Compare, the pinned frame");

    press(&app, "g");
    settle(&app);
    assert!(app.get_grid_open());
    export(1, "dark-2.png", &dark, "the grid");

    // Both frames chosen there: each under its own.
    state.borrow_mut().views.picked = vec![0, 1];
    crate::testing::press_ctrl(&app, "e");
    exported(&state, 2);
    assert!(mean(&out.join("bright.png")) > 120.0);
    assert!(dark.contains(&mean(&out.join("dark-3.png"))));
    set_over(&app, &state);

    // The menu and the dialog's own key open there too.
    open(&app);
    assert!(!rows(&app).is_empty(), "the menu");
    pick(&app, "dialog");
    assert!(app.get_export_open(), "the dialog");
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn the_menu_lists_its_rows_for_each_state() {
    let app = crate::testing::window(3);
    let dir = crate::testing::scratch_dir("export-menu-rows");
    let file = dir.join("greycard").join("settings.json");
    settings::Settings::default().save_to(&file);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.window.settings_file = Some(file.clone());
        st.work.export_last_folder = Some(dir.join("web"));
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    app.set_selected(0);
    settle(&app);

    // Before the first export, and no presets.
    open(&app);
    assert_eq!(rows(&app), ["dialog", "small", "full"]);
    assert_eq!(
        heads(&app),
        [text("Export").to_uppercase(), text("QUICK EXPORT")]
    );
    assert_eq!(words(&app, "dialog"), text("Export..."));
    assert_eq!(words(&app, "small"), text("Small JPEG"));
    assert_eq!(words(&app, "full"), text("Full-size JPEG"));
    assert_eq!(line(&app, "dialog"), text("Choose format, size, and more"));
    assert_eq!(line(&app, "small"), "JPEG, quality 92 · 2048 px");
    assert_eq!(line(&app, "full"), "JPEG, quality 92 · Full size");
    let mac = cfg!(target_os = "macos");
    assert_eq!(
        app.global::<crate::ExportMenuState>().get_dialog_key(),
        crate::keys::platform(&crate::keys::bound_now("export"), mac)
    );
    assert_eq!(
        app.global::<crate::ExportMenuState>().get_last_key(),
        crate::keys::platform(&crate::keys::bound_now("export-again"), mac)
    );
    press(&app, Key::Escape);
    settle(&app);
    assert!(rows(&app).is_empty(), "shut by Esc");

    // An export has gone out from the dialog: Ctrl+E's row, saying
    // what the dialog holds and the folder's last part.
    settings::Settings::change_at(&file, |s| s.exported = true);
    app.set_set_count(3);
    open(&app);
    assert_eq!(rows(&app), ["dialog", "last", "small", "full"]);
    assert_eq!(
        heads(&app),
        [
            crate::tr!("Export {n} frame" | "Export {n} frames" % 3).to_uppercase(),
            text("QUICK EXPORT")
        ]
    );
    assert_eq!(heads(&app)[0], "EXPORT 3 FRAMES");
    assert_eq!(words(&app, "last"), text("Export with the last settings"));
    assert_eq!(line(&app, "last"), "JPEG, quality 92 · Full size · web");
    press(&app, Key::Escape);
    settle(&app);
    app.set_set_count(1);

    // Two presets: both listed, by name, and no More presets.
    let all = five();
    state.borrow_mut().work.export_presets = vec![all[0].clone(), all[2].clone()];
    open(&app);
    assert_eq!(
        rows(&app),
        [
            "dialog",
            "last",
            "small",
            "full",
            "preset:Print",
            "preset:Web 2048"
        ]
    );
    assert_eq!(
        heads(&app),
        [
            text("Export").to_uppercase(),
            text("QUICK EXPORT"),
            text("PRESETS")
        ]
    );
    assert_eq!(
        line(&app, "preset:Web 2048"),
        "JPEG, quality 92 · 2048 px · Watermark"
    );
    assert_eq!(
        line(&app, "preset:Print"),
        "TIFF 16-bit · Full size · Border"
    );
    press(&app, Key::Escape);
    settle(&app);

    // Five: the two used last first, one more by name, and the rest
    // under More presets.
    state.borrow_mut().work.export_presets = all.clone();
    settings::Settings::change_at(&file, |s| {
        s.export_recent_presets = vec!["Web 2048".into(), "Client proofs".into()];
    });
    open(&app);
    assert_eq!(
        rows(&app)[4..],
        [
            "preset:Web 2048",
            "preset:Client proofs",
            "preset:Archive",
            "more"
        ]
    );
    assert_eq!(words(&app, "more"), text("More presets"));
    assert_eq!(
        line(&app, "preset:Client proofs"),
        "JPEG, quality 85 · 1024 px · proofs, next to each original"
    );
    assert_eq!(
        line(&app, "preset:Archive"),
        "TIFF 16-bit · Full size · Adobe RGB"
    );
    assert_eq!(count_id(&app, "TopBar::export-more-preset"), 0, "shut");
    crate::testing::open_submenu(&app, &text("More presets"));
    let more: Vec<String> = all_by_id(&app, "TopBar::export-more-preset")
        .iter()
        .map(|r| r.accessible_label().unwrap_or_default().to_string())
        .collect();
    assert_eq!(more, ["Instagram", "Print"]);
    assert_eq!(
        keyed(&app, "TopBar::export-more-preset", "preset:Instagram")
            .and_then(|r| r.accessible_description())
            .as_deref(),
        Some("JPEG, quality 90 · 1080 px")
    );
    press(&app, Key::Escape);
    settle(&app);
    assert!(rows(&app).is_empty(), "Esc shuts both");

    // The dialog on a preset as saved: Ctrl+E's row names it. Edited,
    // or with none, it says the format and size. With a subfolder it
    // says that in the folder's place.
    show_sheet(&app, &all[0].sheet);
    show_presets_picker(&app, &all, Some("Web 2048"));
    open(&app);
    assert_eq!(line(&app, "last"), "Web 2048 · web");
    press(&app, Key::Escape);
    settle(&app);
    app.set_export_quality(70.0);
    show_presets_picker(&app, &all, Some("Web 2048"));
    app.set_export_subfolder("small".into());
    open(&app);
    let into = Path::new("web").join("small");
    assert_eq!(
        line(&app, "last"),
        format!("JPEG, quality 70 · 2048 px · {}", into.display())
    );
    press(&app, Key::Escape);
    settle(&app);
    app.set_export_place(crate::sheet::BESIDE.into());
    open(&app);
    assert_eq!(
        line(&app, "last"),
        "JPEG, quality 70 · 2048 px · small, next to each original"
    );
    press(&app, Key::Escape);
    settle(&app);

    // A key moved in Settings is the row's.
    let mut saved = std::collections::BTreeMap::new();
    saved.insert("export-again".to_string(), "Ctrl+J".to_string());
    crate::keys::load(&app, &saved);
    open(&app);
    assert_eq!(
        app.global::<crate::ExportMenuState>().get_last_key(),
        crate::keys::platform("Ctrl+J", mac)
    );
    press(&app, Key::Escape);
    settle(&app);
    crate::keys::load(&app, &Default::default());
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn the_two_commands_do_what_their_keys_do() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-commands");
    let (state, file, out) = with_a_picture(&app, &dir);
    state.borrow_mut().work.export_last_folder = Some(out.clone());
    app.set_export_place(crate::sheet::IN_FOLDER.into());
    settle(&app);

    open(&app);
    pick(&app, "dialog");
    assert!(app.get_export_open(), "the dialog");
    assert!(rows(&app).is_empty(), "the menu shut");
    assert!(state.borrow().work.exporting.is_none());
    app.set_export_open(false);
    settle(&app);

    settings::Settings::change_at(&file, |s| s.exported = true);
    app.set_export_format("PNG".into());
    open(&app);
    pick(&app, "last");
    assert!(!app.get_export_open(), "no dialog");
    assert!(ASKED.with(|a| a.borrow().is_none()), "no chooser");
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.folder.as_deref(), Some(out.as_path()));
    assert_eq!(set.settings.format, export::Format::Png, "the dialog's");
    wait_for(&out.join("frame.png"));
    set_over(&app, &state);
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn a_quick_export_asks_for_the_folder_and_leaves_the_dialog_alone() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-quick");
    let (state, file, out) = with_a_picture(&app, &dir);
    // The dialog as the user left it: a preset, edited since.
    let presets = five();
    state.borrow_mut().work.export_presets = presets.clone();
    show_sheet(&app, &presets[3].sheet);
    show_presets_picker(&app, &presets, Some("Archive"));
    app.set_export_quality(55.0);
    app.set_export_name("{name}-x".into());
    let before = read_sheet(&app);
    settle(&app);

    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(out.clone())));
    open(&app);
    pick(&app, "small");
    assert!(rows(&app).is_empty(), "the menu shut");
    assert_eq!(
        ASKED.with(|a| a.borrow_mut().take()),
        Some(dir.join("shoot")),
        "the chooser, on the photo's own folder before any export"
    );
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .unwrap_or_else(|| panic!("no set: {}", app.get_status()));
    assert_eq!(set.total, 1);
    assert_eq!(set.folder.as_deref(), Some(out.as_path()));
    assert_eq!(set.sub, None);
    assert_eq!(set.settings.format, export::Format::Jpeg);
    assert_eq!(set.settings.quality, 92);
    assert_eq!(set.settings.long_edge, Some(2048));
    assert_eq!(set.preset, None);
    assert_eq!(set.on_exists, export::OnExists::default());
    wait_for(&out.join("frame.jpg"));
    set_over(&app, &state);

    assert_eq!(read_sheet(&app), before, "the dialog's fields");
    assert_eq!(app.get_export_preset(), "Archive");
    assert!(!app.get_export_open());
    assert_eq!(
        state.borrow().work.export_last_folder.as_deref(),
        Some(out.as_path())
    );
    let kept = settings::Settings::load_from(&file);
    assert_eq!(kept.export_last_folder, out.to_string_lossy());
    assert!(!kept.exported, "Ctrl+E still opens the dialog");
    assert!(kept.export_recent_presets.is_empty());

    // Full-size JPEG: the next chooser opens on the folder picked. A
    // file of that name is there, and the defaults' If it exists adds
    // a number, asking nothing.
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(out.clone())));
    open(&app);
    pick(&app, "full");
    assert_eq!(ASKED.with(|a| a.borrow_mut().take()), Some(out.clone()));
    assert!(!app.get_overwrite_open());
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.settings.long_edge, None, "the picture's own size");
    assert_eq!(set.settings, export_menu::full().settings());
    wait_for(&out.join("frame-1.jpg"));
    set_over(&app, &state);
    assert_eq!(read_sheet(&app), before);
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn a_chooser_canceled_exports_nothing() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-cancel");
    let (state, file, out) = with_a_picture(&app, &dir);
    state.borrow_mut().work.export_presets = five();
    state.borrow_mut().work.export_last_folder = Some(out.clone());
    app.set_export_place(crate::sheet::IN_FOLDER.into());
    settle(&app);
    for row in ["small", "full", "preset:Archive"] {
        // No answer set: the chooser is canceled.
        open(&app);
        pick(&app, row);
        assert_eq!(
            ASKED.with(|a| a.borrow_mut().take()),
            Some(out.clone()),
            "{row}"
        );
        let st = state.borrow();
        assert!(st.work.exporting.is_none(), "{row}");
        assert!(!st.work.export_choosing, "{row}");
        assert_eq!(st.work.export_last_folder.as_deref(), Some(out.as_path()));
        assert_eq!(crate::testing::toast(&app), "export canceled", "{row}");
        assert!(!app.get_export_open(), "{row}");
    }
    assert_eq!(
        std::fs::read_dir(&out).unwrap().count(),
        0,
        "nothing written"
    );
    let kept = settings::Settings::load_from(&file);
    assert!(kept.export_recent_presets.is_empty(), "no preset exported");
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn a_preset_exports_and_goes_first_among_the_recent() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-presets");
    let (state, file, out) = with_a_picture(&app, &dir);
    let presets = five();
    state.borrow_mut().work.export_presets = presets.clone();
    let before = read_sheet(&app);
    let chosen = app.get_export_preset();
    let recent = || settings::Settings::load_from(&file).export_recent_presets;
    settle(&app);

    open(&app);
    assert_eq!(
        rows(&app)[3..],
        [
            "preset:Archive",
            "preset:Client proofs",
            "preset:Instagram",
            "more"
        ],
        "by name, none used yet"
    );
    pick(&app, "preset:Client proofs");
    assert!(ASKED.with(|a| a.borrow().is_none()), "no chooser");
    {
        let st = state.borrow();
        assert!(!st.work.export_choosing);
        let set = st.work.exporting.as_ref().expect("a set, at once");
        assert_eq!(set.folder, None);
        assert_eq!(set.sub.as_deref(), Some(Path::new("proofs")));
        assert_eq!(set.preset.as_deref(), Some("Client proofs"));
        assert_eq!(set.settings.quality, 85);
        assert_eq!(set.settings.long_edge, Some(1024));
    }
    wait_for(&dir.join("shoot").join("proofs").join("frame.jpg"));
    set_over(&app, &state);
    assert_eq!(recent(), ["Client proofs"]);
    assert_eq!(read_sheet(&app), before, "the dialog's fields");
    assert_eq!(app.get_export_preset(), chosen, "and its preset");

    // One with no subfolder: the chooser, then the set under its name.
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(out.clone())));
    open(&app);
    assert_eq!(
        rows(&app)[3..],
        [
            "preset:Client proofs",
            "preset:Archive",
            "preset:Instagram",
            "more"
        ],
        "the one used, then by name"
    );
    crate::testing::open_submenu(&app, &text("More presets"));
    keyed(&app, "TopBar::export-more-preset", "preset:Web 2048")
        .expect("under More presets")
        .invoke_accessible_default_action();
    settle(&app);
    assert!(rows(&app).is_empty(), "both menus shut");
    assert_eq!(
        ASKED.with(|a| a.borrow_mut().take()),
        Some(dir.join("shoot"))
    );
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.folder.as_deref(), Some(out.as_path()));
    assert_eq!(set.preset.as_deref(), Some("Web 2048"));
    assert!(set.settings.watermark.is_some(), "the preset's mark");
    wait_for(&out.join("frame.jpg"));
    set_over(&app, &state);
    assert_eq!(recent(), ["Web 2048", "Client proofs"]);
    assert_eq!(read_sheet(&app), before);

    // From the dialog, under a preset as saved: first of the recent
    // too. Edited, the sheet is no preset and the list stays.
    // The name is there by now, so a number is added.
    show_sheet(&app, &presets[4].sheet);
    show_presets_picker(&app, &presets, Some("Instagram"));
    app.invoke_export();
    assert!(state.borrow().work.exporting.is_some());
    wait_for(&out.join("frame-1.jpg"));
    set_over(&app, &state);
    assert_eq!(recent(), ["Instagram", "Web 2048", "Client proofs"]);
    settings::Settings::change_at(&file, |s| {
        s.export_recent_presets = vec!["Web 2048".into(), "Client proofs".into()];
    });
    app.set_export_quality(40.0);
    show_presets_picker(&app, &presets, Some("Instagram"));
    app.invoke_export();
    wait_for(&out.join("frame-2.jpg"));
    set_over(&app, &state);
    assert_eq!(recent(), ["Web 2048", "Client proofs"], "no preset's");

    // A preset deleted: gone from the menu, its place filled by name.
    state
        .borrow_mut()
        .work
        .export_presets
        .retain(|p| p.name != "Web 2048");
    // The dialog has exported by now, so its row is in the menu too.
    open(&app);
    assert_eq!(
        rows(&app)[4..],
        [
            "preset:Client proofs",
            "preset:Archive",
            "preset:Instagram",
            "more"
        ]
    );
    press(&app, Key::Escape);
    settle(&app);
    crate::testing::remove_scratch(state, &dir);
}

/// A preset whose subfolder is made in the Output folder asks for that
/// folder first, as one with no subfolder does, and exports into the
/// subfolder there.
#[test]
fn a_preset_with_a_subfolder_in_the_output_folder_asks_for_the_folder() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-sub-in-folder");
    let (state, _file, out) = with_a_picture(&app, &dir);
    let sheet = Sheet {
        subfolder: "proofs".into(),
        place: crate::sheet::IN_FOLDER.into(),
        ..Sheet::default()
    };
    state.borrow_mut().work.export_presets = vec![preset("Proofs", sheet.clone())];
    settle(&app);
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(out.clone())));
    open(&app);
    assert_eq!(
        line(&app, "preset:Proofs"),
        "JPEG, quality 92 · Full size · proofs, in the Output folder"
    );
    pick(&app, "preset:Proofs");
    assert_eq!(
        ASKED.with(|a| a.borrow_mut().take()),
        Some(dir.join("shoot"))
    );
    wait_for(&out.join("proofs").join("frame.jpg"));
    set_over(&app, &state);
    assert!(!dir.join("shoot").join("proofs").exists());

    // Presets from before the place was kept: with no subfolder the
    // folder is asked for still, and with one it is beside each original.
    let old = |json: &str| serde_json::from_str::<Sheet>(json).unwrap();
    state.borrow_mut().work.export_presets = vec![
        preset("Old", old("{}")),
        preset("Old web", old(r#"{"export_subfolder":"web"}"#)),
        preset("Beside", Sheet::default()),
    ];
    open(&app);
    assert_eq!(line(&app, "preset:Old"), "JPEG, quality 92 · Full size");
    assert_eq!(
        line(&app, "preset:Beside"),
        "JPEG, quality 92 · Full size · Beside each original"
    );
    pick(&app, "preset:Old");
    assert_eq!(ASKED.with(|a| a.borrow_mut().take()), Some(out.clone()));
    open(&app);
    pick(&app, "preset:Old web");
    assert!(ASKED.with(|a| a.borrow().is_none()), "no chooser");
    wait_for(&dir.join("shoot").join("web").join("frame.jpg"));
    set_over(&app, &state);

    // The dialog on it: Ctrl+E's row names the folder and the subfolder.
    show_sheet(&app, &sheet);
    let (_, place) = super::last_line(&state.borrow(), &app);
    assert_eq!(Path::new(&place), Path::new("out").join("proofs"));
    crate::testing::remove_scratch(state, &dir);
}

/// A menu export refused, for its own settings or for the folder
/// picked: said on the status bar, nothing written or remembered, and
/// the dialog shut with its unsaved fields as they were, so Ctrl+E
/// sends those, never the menu's.
#[test]
fn a_menu_export_that_cannot_run_leaves_the_dialog_as_it_was() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-refused");
    let (state, file, out) = with_a_picture(&app, &dir);
    let unmarked = Sheet {
        size: "1024".into(),
        mark: MARK_TEXT.into(),
        mark_text: "  ".into(),
        ..Sheet::default()
    };
    // Three, so the menu lists each.
    let presets = vec![
        five().remove(3),
        preset("Signed", unmarked),
        preset("Print", in_folder()),
    ];
    state.borrow_mut().work.export_presets = presets.clone();
    // The dialog as the user left it, a preset edited since, after an
    // earlier export from it: Ctrl+E sends it with no sheet.
    show_sheet(&app, &presets[0].sheet);
    show_presets_picker(&app, &presets, Some("Archive"));
    app.set_export_quality(55.0);
    app.set_export_format("PNG".into());
    settings::Settings::change_at(&file, |s| s.exported = true);
    state.borrow_mut().work.export_last_folder = Some(out.clone());
    app.set_export_place(crate::sheet::IN_FOLDER.into());
    settle(&app);
    let before = read_sheet(&app);
    let chosen = app.get_export_preset();
    let edited = app.get_export_preset_edited();
    assert!(edited, "the preset edited");
    let as_it_was = |what: &str| {
        assert!(!app.get_export_open(), "{what}: no dialog");
        assert!(
            app.get_status().starts_with("not exported: "),
            "{what}: {}",
            app.get_status()
        );
        assert!(state.borrow().work.exporting.is_none(), "{what}");
        assert!(!state.borrow().work.export_choosing, "{what}");
        assert_eq!(read_sheet(&app), before, "{what}: the dialog's fields");
        assert_eq!(app.get_export_preset(), chosen, "{what}: its preset");
        assert_eq!(app.get_export_preset_edited(), edited, "{what}");
        assert!(
            settings::Settings::load_from(&file)
                .export_recent_presets
                .is_empty(),
            "{what}: no recent preset"
        );
    };

    // Its own settings: refused before any folder is asked for.
    open(&app);
    pick(&app, "preset:Signed");
    assert!(ASKED.with(|a| a.borrow().is_none()), "no folder asked for");
    as_it_was("a mark with no text");

    // The folder picked is not there: never made.
    let gone = dir.join("unplugged");
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(gone.clone())));
    open(&app);
    pick(&app, "preset:Print");
    assert!(ASKED.with(|a| a.borrow_mut().take()).is_some());
    assert_eq!(
        app.get_status(),
        format!("not exported: {} is not there", gone.display())
    );
    as_it_was("a folder gone");
    assert!(!gone.exists(), "never made");
    assert_eq!(
        state.borrow().work.export_last_folder.as_deref(),
        Some(out.as_path()),
        "the last folder kept"
    );

    // Ctrl+E then sends the dialog's settings.
    crate::testing::press_ctrl(&app, "e");
    assert!(!app.get_export_open(), "no dialog");
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .unwrap_or_else(|| panic!("no set: {}", app.get_status()));
    assert_eq!(set.settings, before.settings(), "the dialog's settings");
    assert_eq!(set.folder.as_deref(), Some(out.as_path()));
    wait_for(&out.join("frame.png"));
    set_over(&app, &state);
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn presets_named_dialog_or_last_still_export_as_presets() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-collision");
    let (state, _file, _out) = with_a_picture(&app, &dir);
    state.borrow_mut().work.export_presets = vec![
        preset(
            "dialog",
            Sheet {
                subfolder: "from-dialog-preset".into(),
                ..Sheet::default()
            },
        ),
        preset(
            "last",
            Sheet {
                subfolder: "from-last-preset".into(),
                ..Sheet::default()
            },
        ),
    ];
    settle(&app);

    open(&app);
    pick(&app, "preset:dialog");
    assert!(
        !app.get_export_open(),
        "must export preset, not open dialog"
    );
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("preset export");
    assert_eq!(set.preset.as_deref(), Some("dialog"));
    wait_for(
        &dir.join("shoot")
            .join("from-dialog-preset")
            .join("frame.jpg"),
    );
    set_over(&app, &state);

    open(&app);
    pick(&app, "preset:last");
    assert!(!app.get_export_open(), "must export preset, not run Ctrl+E");
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("preset export");
    assert_eq!(set.preset.as_deref(), Some("last"));
    wait_for(&dir.join("shoot").join("from-last-preset").join("frame.jpg"));
    set_over(&app, &state);
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn the_keys_move_over_the_headings_and_open_more_presets() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-menu-keys");
    let (state, _file, out) = with_a_picture(&app, &dir);
    state.borrow_mut().work.export_presets = five();
    state.borrow_mut().work.export_last_folder = Some(out.clone());
    app.set_export_place(crate::sheet::IN_FOLDER.into());
    settle(&app);

    // Down past the title: Export...
    open(&app);
    press(&app, Key::DownArrow);
    settle(&app);
    press(&app, Key::Return);
    settle(&app);
    assert!(app.get_export_open(), "Export..., the first row");
    app.set_export_open(false);
    settle(&app);

    // Down again, past the separator and QUICK EXPORT: Small JPEG,
    // whose chooser is asked (and canceled).
    open(&app);
    press(&app, Key::DownArrow);
    settle(&app);
    press(&app, Key::DownArrow);
    settle(&app);
    press(&app, Key::Return);
    settle(&app);
    assert!(!app.get_export_open());
    assert_eq!(ASKED.with(|a| a.borrow_mut().take()), Some(out.clone()));
    assert_eq!(crate::testing::toast(&app), "export canceled");

    // Up from the top: More presets, the last row. Right opens it,
    // Left shuts it and Esc shuts the menu.
    open(&app);
    press(&app, Key::UpArrow);
    settle(&app);
    press(&app, Key::RightArrow);
    settle(&app);
    assert_eq!(count_id(&app, "TopBar::export-more-preset"), 2, "open");
    press(&app, Key::LeftArrow);
    settle(&app);
    assert_eq!(count_id(&app, "TopBar::export-more-preset"), 0, "shut");
    assert!(!rows(&app).is_empty(), "the menu still up");
    // Up from More presets, past no heading: the third preset.
    press(&app, Key::UpArrow);
    settle(&app);
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(out.clone())));
    press(&app, Key::Return);
    settle(&app);
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.preset.as_deref(), Some("Instagram"));
    wait_for(&out.join("frame.jpg"));
    set_over(&app, &state);
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn the_menu_sits_under_the_bar_and_scrolls_in_a_short_window() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().current = Some(0);
    state.borrow_mut().work.export_presets = five();
    app.set_selected(0);
    let card = |app: &App| {
        let rows = menu_entries(app);
        let first = rows.first().expect("rows");
        (first.absolute_position(), first.size())
    };
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    settle(&app);
    open(&app);
    let (at, size) = card(&app);
    assert!(at.y >= app.get_top_h(), "under the bar");
    assert!(
        at.x + size.width <= 1500.0 - 8.0,
        "inside the window's right"
    );
    assert!(at.x + size.width >= 1500.0 - 20.0, "at its right end");
    assert!(size.width <= 340.0);
    let last = menu_entries(&app).pop().unwrap();
    assert!(last.absolute_position().y + last.size().height <= 950.0);
    press(&app, Key::Escape);
    settle(&app);

    // A row past the window's foot is cut off whole, and is not found
    // until the keys scroll to it.
    app.window().set_size(slint::LogicalSize::new(900.0, 260.0));
    settle(&app);
    open(&app);
    let found = rows(&app);
    assert_eq!(found[0], "dialog");
    assert!(
        !found.contains(&"more".to_string()),
        "out of sight: {found:?}"
    );
    press(&app, Key::UpArrow);
    settle(&app);
    let last = row(&app, "more");
    let foot = last.absolute_position().y + last.size().height;
    assert!(foot <= 260.0, "scrolled into view, its foot at {foot}");
    assert!(
        !rows(&app).contains(&"dialog".to_string()),
        "the first row scrolled away"
    );
    press(&app, Key::Escape);
    settle(&app);
}

/// Tab reaches the Export button from the Develop panel, as it did
/// the panel's own Export...; Return and Space then open its menu.
#[test]
fn tab_reaches_the_button_and_return_or_space_opens_the_menu() {
    use crate::testing;
    let app = testing::window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0 + testing::STRIP_BAR));
    let (state, _worker) = testing::state_for(&app, testing::folder(3));
    app.invoke_select(0);
    // The develop done: a dimmed button takes no keys.
    app.set_busy(false);
    settle(&app);
    assert_eq!(button(&app).accessible_enabled(), Some(true));
    let reach = |app: &App| {
        let (x, y) = testing::slider_label(app, "LightSection::exposure");
        testing::click(app, x, y);
        for _ in 0..400 {
            if app.get_export_button_focused() {
                return;
            }
            press(app, Key::Tab);
        }
        panic!("Tab never reached the Export button");
    };
    let keys: [slint::SharedString; 2] = [Key::Return.into(), " ".into()];
    for key in keys {
        reach(&app);
        assert!(rows(&app).is_empty(), "{key:?}: no menu yet");
        press(&app, key.clone());
        settle(&app);
        assert_eq!(rows(&app)[..3], ["dialog", "small", "full"], "{key:?}");
        assert!(button(&app).accessible_expanded().unwrap_or_default());
        press(&app, Key::Escape);
        settle(&app);
        assert!(rows(&app).is_empty(), "{key:?}: shut");
    }
    drop(state);
}
