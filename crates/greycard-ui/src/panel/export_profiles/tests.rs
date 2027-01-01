use super::*;
use crate::panel::deliver::read_export_settings;

/// An RGB matrix profile built here, described as `words`.
fn matrix_profile(words: &str) -> Vec<u8> {
    use lcms2::{CIExyY, CIExyYTRIPLE, Locale, MLU, Profile, Tag, TagSignature, ToneCurve};
    let point = |x: f64, y: f64| CIExyY { x, y, Y: 1.0 };
    let curves = [1.8, 2.2, 2.4].map(ToneCurve::new);
    let mut profile = Profile::new_rgb(
        &point(0.3457, 0.3585),
        &CIExyYTRIPLE {
            Red: point(0.66, 0.32),
            Green: point(0.20, 0.74),
            Blue: point(0.14, 0.06),
        },
        &[&curves[0], &curves[1], &curves[2]],
    )
    .unwrap();
    let mut description = MLU::new(1);
    description.set_text_ascii(words, Locale::none());
    profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description));
    profile.icc().unwrap()
}

fn grey_profile() -> Vec<u8> {
    let white = lcms2::CIExyY {
        x: 0.3457,
        y: 0.3585,
        Y: 1.0,
    };
    lcms2::Profile::new_gray(&white, &lcms2::ToneCurve::new(2.2))
        .unwrap()
        .icc()
        .unwrap()
}

fn labels(app: &App) -> Vec<String> {
    use slint::Model;
    app.get_export_profile_labels()
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn keys_shown(app: &App) -> Vec<String> {
    use slint::Model;
    app.get_export_profile_keys()
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// The sheet's last entry in the color list loads a profile from the
/// desktop's chooser: the profile is the sheet's space, on a row of
/// its own by its description, the export's, and kept in the settings
/// file. A row is chosen back after another space, a file that is not
/// an RGB matrix profile is refused with a line and changes nothing,
/// and a cancel changes nothing either.
#[test]
fn a_profile_from_a_file_is_the_sheets_space_and_is_offered_again() {
    let app = crate::testing::window(1);
    // Tall enough that none of the sheet's rows is scrolled out of
    // view: one that is cannot be found.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    let dir = crate::testing::scratch_dir("export-profiles");
    let (state, _worker) = crate::testing::state_for(&app, vec![dir.join("a.cr3")]);
    let file = dir.join("greycard").join("settings.json");
    settings::Settings::default().save_to(&file);
    state.borrow_mut().window.settings_file = Some(file.clone());
    app.set_export_open(true);
    let paper = dir.join("paper.icc");
    std::fs::write(&paper, matrix_profile("Test paper")).unwrap();
    let key = paper.to_string_lossy().into_owned();

    // Nothing loaded yet: no rows, and the button.
    assert!(labels(&app).is_empty());
    assert_eq!(
        crate::testing::label_of(&app, "ExportSheet::profile-choose-button"),
        crate::tr!("Add color profile from a file...")
    );
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(paper.clone())));
    crate::testing::click_id(&app, "ExportSheet::profile-choose-button");
    assert!(ASKED.with(|a| a.borrow_mut().take()).is_some());
    assert_eq!(app.get_export_space(), key.as_str());
    assert_eq!(labels(&app), ["Test paper"]);
    assert_eq!(keys_shown(&app), std::slice::from_ref(&key));
    match read_export_settings(&app).space {
        Output::File(p) => assert_eq!(p.description(), "Test paper"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        settings::Settings::load_from(&file).export_profiles,
        std::slice::from_ref(&key)
    );

    // Another space, and the profile's row back.
    crate::testing::click_segment(&app, "ExportSheet::space-row", "sRGB");
    assert_eq!(app.get_export_space(), "sRGB");
    crate::testing::click_segment(&app, "ExportSheet::profile-row", &key);
    assert_eq!(app.get_export_space(), key.as_str());

    // A grey profile: refused in a line, nothing else moved.
    let grey = dir.join("grey.icc");
    std::fs::write(&grey, grey_profile()).unwrap();
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(grey.clone())));
    crate::testing::click_id(&app, "ExportSheet::profile-choose-button");
    assert_eq!(
        app.get_status(),
        crate::tr!(
            "not loaded: {file} is not a profile an export can use",
            file = "grey.icc"
        )
    );
    assert_eq!(app.get_export_space(), key.as_str());
    assert_eq!(labels(&app), ["Test paper"]);

    // A cancel: the same.
    crate::testing::click_id(&app, "ExportSheet::profile-choose-button");
    assert_eq!(app.get_export_space(), key.as_str());
    assert_eq!(
        state.borrow().work.export_profiles,
        std::slice::from_ref(&paper)
    );
    crate::testing::remove_scratch(state, &dir);
}

/// A file chosen whatever its name ends in (none, upper case: a typed
/// name, a chooser showing every file) is the export's space as it is
/// the sheet's, never sRGB in its place; and a name the sheet could not
/// keep (not UTF-8) is refused when it is chosen, with the line.
#[test]
fn a_profile_with_any_name_exports_in_it() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-profiles-names");
    let (state, _worker) = crate::testing::state_for(&app, vec![dir.join("a.cr3")]);
    for name in ["paper", "PAPER.ICC"] {
        let path = dir.join(name);
        std::fs::write(&path, matrix_profile(name)).unwrap();
        chosen(&mut state.borrow_mut(), &app, &path);
        assert_eq!(app.get_export_space(), path.to_string_lossy().as_ref());
        let settings = read_export_settings(&app);
        match &settings.space {
            Output::File(p) => assert_eq!(p.description(), name),
            other => panic!("{name}: {other:?}"),
        }
        assert!(settings.space.check().is_ok());
    }
    // Not on a Mac, whose file system takes no name that is not UTF-8.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    {
        use std::os::unix::ffi::OsStrExt;
        let before = app.get_export_space();
        let odd = dir.join(std::ffi::OsStr::from_bytes(b"pap\xffer.icc"));
        std::fs::write(&odd, matrix_profile("Odd")).unwrap();
        chosen(&mut state.borrow_mut(), &app, &odd);
        assert_eq!(app.get_export_space(), before);
        assert_eq!(
            app.get_status(),
            crate::tr!(
                "not loaded: {file} is not a profile an export can use",
                file = odd.file_name().unwrap().to_string_lossy()
            )
        );
        assert!(!state.borrow().work.export_profiles.contains(&odd));
    }
    crate::testing::remove_scratch(state, &dir);
}

/// The last five loaded are remembered, the latest first and none
/// twice; at the next start one whose file is gone is dropped, with no
/// word in the window.
#[test]
fn the_last_five_are_remembered_and_a_gone_one_dropped() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-profiles-five");
    let (state, _worker) = crate::testing::state_for(&app, vec![dir.join("a.cr3")]);
    let paths: Vec<PathBuf> = (0..7)
        .map(|i| {
            let p = dir.join(format!("p{i}.icc"));
            std::fs::write(&p, matrix_profile(&format!("Paper {i}"))).unwrap();
            p
        })
        .collect();
    for p in &paths {
        chosen(&mut state.borrow_mut(), &app, p);
    }
    // The second again: to the front, not a second time.
    chosen(&mut state.borrow_mut(), &app, &paths[1]);
    let list = state.borrow().work.export_profiles.clone();
    assert_eq!(
        list,
        [&paths[1], &paths[6], &paths[5], &paths[4], &paths[3]].map(|p| p.clone())
    );
    assert_eq!(
        labels(&app),
        ["Paper 1", "Paper 6", "Paper 5", "Paper 4", "Paper 3"]
    );
    // The next start, one of them gone.
    std::fs::remove_file(&paths[5]).unwrap();
    let kept = remembered(&keys(&list));
    assert_eq!(
        kept,
        [&paths[1], &paths[6], &paths[4], &paths[3]].map(|p| p.clone())
    );
    let status = app.get_status();
    state.borrow_mut().work.export_profiles = kept;
    show(&state.borrow(), &app);
    assert_eq!(labels(&app), ["Paper 1", "Paper 6", "Paper 4", "Paper 3"]);
    assert_eq!(app.get_status(), status);
    crate::testing::remove_scratch(state, &dir);
}

/// A preset that names a profile file shows it chosen, on a row before
/// the remembered ones; with the file gone, by its file's name, and the
/// export it asks for refuses it with the reason.
#[test]
fn a_presets_profile_is_on_show_and_a_gone_one_refused() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-profiles-preset");
    let (state, _worker) = crate::testing::state_for(&app, vec![dir.join("a.cr3")]);
    let press = dir.join("press.icc");
    std::fs::write(&press, matrix_profile("Press stock")).unwrap();
    let key = press.to_string_lossy().into_owned();
    state.borrow_mut().work.export_presets = vec![crate::sheet::ExportPreset {
        name: "Press".into(),
        sheet: crate::sheet::Sheet {
            space: key.clone(),
            ..Default::default()
        },
    }];
    app.set_export_open(true);
    app.invoke_export_preset_chosen("Press".into());
    assert_eq!(app.get_export_space(), key.as_str());
    assert_eq!(labels(&app), ["Press stock"]);
    assert!(state.borrow().work.export_profiles.is_empty());
    std::fs::remove_file(&press).unwrap();
    app.invoke_export_preset_chosen("Press".into());
    assert_eq!(labels(&app), ["press.icc"]);
    let err = read_export_settings(&app).space.check().unwrap_err();
    assert!(format!("{err:#}").contains("press.icc"), "{err:#}");
    crate::testing::remove_scratch(state, &dir);
}
