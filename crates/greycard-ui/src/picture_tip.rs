//! The words over a frame's picture in the grid, after a rest: its
//! name, and what the library index knows of its taking,
//! the capture time, the body and the lens, and the exposure. They are
//! read as the tip goes up, never for a cell that is only drawn, so a
//! sheet of a thousand frames asks the index nothing until a rest. A
//! frame the index has not reached, or one under a root that is
//! offline, says its name alone (a tester asked for the capture data
//! over a frame in the Library, 2026-12-02).

use std::rc::Rc;

use greycard_core::raw::ShotSummary;

use crate::panel::browser::file_name;
use crate::{App, Shared, State};

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    let state = state.clone();
    app.on_picture_tip(move |row| {
        let Ok(row) = usize::try_from(row) else {
            return "".into();
        };
        // Asked from a pointer's rest, never inside another borrow;
        // a busy state is no answer, and the rest is tried again once
        // the pointer leaves and comes back.
        let Ok(mut st) = state.try_borrow_mut() else {
            return "".into();
        };
        words(&mut st, row).into()
    });
}

/// The tip over row `row`'s picture: empty for a row the list has not.
pub(crate) fn words(st: &mut State, row: usize) -> String {
    let Some(cell) = st.views.shown.get(row).copied() else {
        return String::new();
    };
    let Some(path) = st.path_at(cell) else {
        return String::new();
    };
    let name = file_name(path);
    let version = st.version_name(cell);
    let file = st.file_of(cell);
    let taken = crate::panel::time_shift::time_words(st, file);
    let shot = crate::panel::cull::shot_text(st, file).unwrap_or_default();
    lines(&name, version.as_deref(), &taken, &shot)
}

/// The tip's lines, each left out when it has nothing to say: the
/// file's name with the version's after it, the capture time, the body
/// and lens, the exposure.
fn lines(name: &str, version: Option<&str>, taken: &str, shot: &ShotSummary) -> String {
    let head = match version {
        Some(v) if !v.is_empty() => format!("{name} · {v}"),
        _ => name.to_string(),
    };
    [head.as_str(), taken, &shot.camera, &shot.exposure]
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::mock_elapsed_time;
    use slint::ComponentHandle;
    use slint::platform::WindowEvent;
    use std::path::PathBuf;
    use std::time::Duration;

    use crate::roots::{View, land_sent, open_view};
    use crate::testing::{settle, state_for, window};
    use greycard_library::fixture::{R5, write_frame};

    #[test]
    fn the_lines_leave_out_what_is_not_known() {
        let shot = ShotSummary {
            camera: "Canon EOS R5 · RF35mm F1.4 L VCM".into(),
            exposure: "35 mm · f/2 · 1/2500 s · ISO 100".into(),
        };
        assert_eq!(
            lines("a.CR3", Some("Warm"), "2024-08-24 15:32:39", &shot),
            "a.CR3 · Warm\n2024-08-24 15:32:39\n\
             Canon EOS R5 · RF35mm F1.4 L VCM\n35 mm · f/2 · 1/2500 s · ISO 100"
        );
        assert_eq!(lines("a.CR3", None, "", &ShotSummary::default()), "a.CR3");
        assert_eq!(
            lines("a.CR3", Some(""), "", &shot),
            "a.CR3\nCanon EOS R5 · RF35mm F1.4 L VCM\n35 mm · f/2 · 1/2500 s · ISO 100"
        );
    }

    fn rest(app: &App, (x, y): (f32, f32)) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
        slint::platform::update_timers_and_animations();
        mock_elapsed_time(Duration::from_millis(800));
        slint::platform::update_timers_and_animations();
    }

    fn away(app: &App) {
        rest(app, (2.0, 2.0));
    }

    /// A frame the index holds says, over its picture in the grid, its
    /// name and its taking, and the index is read only on the rest. In
    /// the strip the cell says the name and the time.
    #[test]
    fn a_picture_says_its_capture_data_after_a_rest() {
        let dir = crate::testing::scratch_dir("picture-tip");
        let root = dir.join("photos");
        let shoot = root.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let file = shoot.join("x0.tif");
        write_frame(&file, &R5, 1);
        let db = dir.join("index").join("library.sqlite");
        let mut writer = greycard_library::Library::open(&db).unwrap();
        writer.index_tree(&root, &mut |_| {}).unwrap();
        let app = window(0);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, worker) = state_for(&app, Vec::new());
        {
            let mut st = state.borrow_mut();
            st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
            st.views.library.roots.add(&root).unwrap();
        }
        open_view(&state, &app, &worker, View::Roots(None));
        land_sent(&state, &app, &worker);
        // The frames' ids in the index, as the indexer's next word
        // reads them.
        crate::library::refresh_ids(&mut state.borrow_mut());
        settle(&app);
        let said = words(&mut state.borrow_mut(), 0);
        let mut said_lines = said.lines();
        assert_eq!(said_lines.next(), Some("x0.tif"));
        assert_eq!(said_lines.next(), Some("2024-08-24 15:32:39"));
        let camera = said_lines.next().expect("the body and lens");
        assert!(camera.contains("EOS R5"), "{camera}");
        assert!(camera.contains("RF35mm F1.4 L VCM"), "{camera}");
        let exposure = said_lines.next().expect("the exposure");
        assert!(exposure.contains("ISO 100"), "{exposure}");
        assert!(exposure.contains("1/2500"), "{exposure}");
        assert_eq!(said_lines.next(), None);
        assert_eq!(words(&mut state.borrow_mut(), 1), "", "no such row");

        // In the strip, over the picture: the cell's own words, which
        // name the frame and when it was taken.
        away(&app);
        assert_eq!(app.get_tip_text(), "");
        rest(&app, crate::testing::strip_cell(&app, 0));
        assert_eq!(app.get_tip_text(), "x0.tif\n2024-08-24 15:32:39");
        away(&app);
        assert_eq!(app.get_tip_text(), "", "gone with the pointer");

        // In the grid, over the picture: the cell's middle, below its
        // name.
        app.set_grid_open(true);
        settle(&app);
        let name = *crate::testing::cell_names(&app, "x0.tif")
            .into_iter()
            .filter(|e| e.size().width > 0.0)
            .map(|e| {
                let (at, size) = (e.absolute_position(), e.size());
                (at.x + size.width / 2.0, at.y)
            })
            .collect::<Vec<_>>()
            .iter()
            // Below the header, which may name the frame too; the
            // topmost, the grid's over the strip's under it.
            .filter(|p| p.1 > crate::testing::TOP_BAR + crate::testing::LIBRARY_BAR)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("the grid's cell");
        rest(&app, (name.0, name.1 + 40.0));
        assert_eq!(app.get_tip_text(), said.as_str());
        away(&app);
        // The index closed, so Windows lets its folder go.
        state.borrow_mut().views.index_reader = None;
        drop(writer);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame with nothing indexed says its name over its picture.
    #[test]
    fn a_picture_not_indexed_says_its_name() {
        let app = window(0);
        let files: Vec<PathBuf> = ["a.CR3", "b.CR3"]
            .iter()
            .map(|n| PathBuf::from("/nowhere").join(n))
            .collect();
        let (state, _worker) = state_for(&app, files);
        crate::cells::set_rows(
            &app,
            ["a.CR3", "b.CR3"]
                .iter()
                .map(|n| crate::Thumb {
                    name: (*n).into(),
                    ..Default::default()
                })
                .collect(),
        );
        settle(&app);
        assert_eq!(words(&mut state.borrow_mut(), 1), "b.CR3");
        rest(&app, crate::testing::strip_cell(&app, 1));
        assert_eq!(app.get_tip_text(), "b.CR3");
    }
}
