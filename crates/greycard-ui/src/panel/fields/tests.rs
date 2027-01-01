use std::path::PathBuf;

use greycard_edit::meta::Text;
use slint::Model;
use slint::platform::Key;

use super::*;
use crate::panel::browser::show_set;
use crate::testing::{self, count_id, folder, press, state_for, type_text, window};

/// Info open on the first of `files`, tall enough that nothing of the
/// section is scrolled out of view.
fn info(files: Vec<PathBuf>) -> (App, Rc<Shared>, Rc<Worker>) {
    let app = window(files.len());
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 2400.0));
    let (state, worker) = state_for(&app, files);
    app.invoke_select(0);
    app.set_panel_tab("Info".into());
    app.set_collapsed_metadata(false);
    testing::settle(&app);
    (app, state, worker)
}

fn exif(app: &App) -> Vec<(String, String)> {
    (app.global::<MetaFields>().get_exif().iter())
        .map(|r| (r.name.to_string(), r.value.to_string()))
        .collect()
}

fn click(app: &App, id: &str) {
    let (at, size) = testing::by_id(app, id);
    testing::click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// The menu picked by hand: each choice shows its own fields and no
/// others, and sends what was typed first.
#[test]
fn the_fields_menu_shows_its_fields_and_sends_what_was_typed() {
    let (app, state, _worker) = info(folder(1));
    let there = |id: &str| count_id(&app, &format!("MetaSection::{id}"));

    assert_eq!((there("title-field"), there("author-field")), (1, 0));
    click(&app, "MetaSection::title-field");
    type_text(&app, "Dusk");
    for (at, key, words, credit) in [
        (1, "exif", 0, 0),
        (2, "iptc", 1, 1),
        (3, "exif-iptc", 1, 1),
        (0, "default", 1, 0),
    ] {
        testing::by_id(&app, "MetaSection::fields-row");
        click(&app, "ChoiceRow::button");
        testing::settle(&app);
        testing::menu_entries(&app)[at].invoke_accessible_default_action();
        testing::settle(&app);
        testing::settle(&app);
        assert_eq!(app.global::<MetaFields>().get_shown(), key);
        for (id, n) in [
            ("title-field", words),
            ("keyword-field", words),
            ("country-field", words),
            ("author-field", credit),
            ("website-field", credit),
            ("status-row", credit),
        ] {
            assert_eq!(there(id), n, "{id} under {key}");
        }
        assert_eq!(state.borrow().sidecars[0].meta.title, "Dusk", "sent");
    }
    // One a later build knows and this one does not is the default.
    set(&app, "getty");
    assert_eq!(app.global::<MetaFields>().get_shown(), "default");
}

/// The credit typed by hand goes on every frame selected, is no step of
/// the edit, and undo takes back one field at a time. Frames that differ
/// read Mixed, their status with them.
#[test]
fn the_credit_is_typed_on_every_frame_selected() {
    let (app, state, worker) = info(folder(2));
    state.borrow_mut().views.picked = vec![0, 1];
    show_set(&mut state.borrow_mut(), &app);
    set(&app, "iptc");
    testing::settle(&app);
    testing::settle(&app);
    let steps = state.borrow().line(0).map(|l| l.history.len());
    let typed = [
        ("author", Text::Author, "Åsa; Jo"),
        ("copyright", Text::Copyright, "© Åsa"),
        ("usage-terms", Text::UsageTerms, "One use"),
        ("rights-url", Text::RightsUrl, "example.com/terms"),
        ("email", Text::Email, "asa@example.com"),
        ("website", Text::Website, "example.com"),
    ];
    for (id, _, text) in typed {
        click(&app, &format!("MetaSection::{id}-field"));
        type_text(&app, text);
        press(&app, Key::Return);
    }
    app.global::<MetaFields>()
        .invoke_status_picked("copyrighted".into());
    for i in 0..2 {
        let st = state.borrow();
        let meta = &st.sidecars[i].meta;
        for (_, field, text) in typed {
            assert_eq!(meta.text(field), text, "{field:?} of {i}");
        }
        assert_eq!(meta.credit.creator, ["Åsa", "Jo"]);
        assert_eq!(meta.credit.status, CopyrightStatus::Copyrighted);
        assert_eq!(meta.rating, 0, "typed, not rated");
    }
    assert_eq!(state.borrow().line(0).map(|l| l.history.len()), steps);
    assert_eq!(app.global::<MetaFields>().get_status(), "copyrighted");

    crate::panel::cull::enter_cull(&mut state.borrow_mut(), &app, 0);
    app.invoke_undo();
    app.invoke_undo();
    for i in 0..2 {
        let st = state.borrow();
        let credit = &st.sidecars[i].meta.credit;
        assert_eq!(credit.status, CopyrightStatus::Unknown);
        assert_eq!((&*credit.website, &*credit.email), ("", "asa@example.com"));
    }

    state.borrow_mut().sidecars[1].meta.credit = Default::default();
    state.borrow_mut().sidecars[1].meta.credit.status = CopyrightStatus::PublicDomain;
    state.borrow_mut().views.picked = vec![0, 1];
    crate::panel::browser::show_frame_tags(&state.borrow(), &app);
    assert_eq!(app.global::<MetaFields>().get_status(), "");
    assert!(app.get_frame_texts_mixed().author);
    // The read-only lines of the default fields say the frames' own.
    assert_eq!(app.get_frame_author(), "Mixed");
    state.borrow_mut().views.picked = vec![0];
    crate::panel::position::show(&state.borrow(), &app);
    assert_eq!(app.get_frame_author(), "Åsa; Jo");
    assert_eq!(app.get_frame_copyright(), "© Åsa");
    drop(worker);
}

/// The EXIF is the index's, a line for each thing the files say, Mixed
/// where they differ, and read only while the menu shows it.
#[test]
fn the_exif_says_what_the_files_do_and_mixed_where_they_differ() {
    use greycard_library::fixture::{R5, write_frame_by, write_frame_set};
    let dir = testing::scratch_dir("metadata-exif");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let files = vec![dir.join("a.tif"), dir.join("b.tif")];
    write_frame_set(&files[0], &R5, 1);
    write_frame_by(&files[1], &R5, 2, "Zoë", "© Zoë");
    let db = dir.join("index").join("library.sqlite");
    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_folder(&dir, &mut |_| {}).unwrap();
    drop(writer);
    let (app, state, _worker) = info(files);
    state.borrow_mut().views.index_reader =
        Some(greycard_library::Library::open_read_only(&db).unwrap());
    crate::library::refresh_ids(&mut state.borrow_mut());
    crate::panel::position::show(&state.borrow(), &app);
    assert!(exif(&app).is_empty(), "not asked for");

    let fields = app.global::<MetaFields>();
    fields.invoke_picked("exif".into());
    let row = |name: &str, value: &str| (name.to_string(), value.to_string());
    assert_eq!(
        exif(&app),
        [
            row("Camera", "Canon EOS R5"),
            row("Lens", "RF 35mm F1.4L VCM"),
            row("Focal length", "35 mm"),
            row("Aperture", "f/2"),
            row("Shutter speed", "1/2500 s"),
            row("ISO", "100"),
            row("Exposure mode", "Aperture priority"),
            row("Exposure compensation", "-0.7 EV"),
            row("Metering", "Pattern"),
            row("White balance", "Daylight"),
            row("Flash", "Did not fire"),
            row("Capture time", "2024-08-24 15:32:39"),
        ]
    );
    testing::settle(&app);
    assert_eq!(count_id(&app, "ExifLine::value-text"), 12);

    // Both: what they share, and Mixed where one says something else or
    // nothing.
    state.borrow_mut().sidecars[1].meta.time_shift = 60;
    state.borrow_mut().views.picked = vec![0, 1];
    crate::panel::position::show(&state.borrow(), &app);
    let said = exif(&app);
    let value = |name: &str| {
        (said.iter().find(|(n, _)| n == name)).map_or("nothing", |(_, value)| value.as_str())
    };
    assert_eq!(value("Camera"), "Canon EOS R5");
    assert_eq!(value("Metering"), "Mixed");
    assert_eq!(value("Capture time"), "Mixed");
    assert_eq!(value("Author"), "Mixed");
    assert_eq!(value("Position"), "nothing");

    // The frame's own author is IPTC's: the EXIF stays the file's.
    state.borrow_mut().sidecars[1]
        .meta
        .set_text(Text::Author, "Jo");
    app.invoke_select(1);
    crate::panel::position::show(&state.borrow(), &app);
    assert_eq!(
        exif(&app).last_chunk::<2>(),
        Some(&[row("Author", "Zoë"), row("Copyright", "© Zoë")])
    );
    assert_eq!(app.get_frame_author(), "Jo", "the default's line");
    assert_eq!(app.get_frame_copyright(), "© Zoë", "each by itself");
    fields.invoke_picked("default".into());
    assert!(exif(&app).is_empty());
    testing::remove_scratch(state, &dir);
}
