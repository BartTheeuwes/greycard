//! Grid thumbnail display preferences: toggles for file names, edit badges,
//! and divider lines, and where ratings and flags show.
//!
//! Converts between the `GridLook` global and [`grid::Look`] for row layout,
//! restores saved choices at startup, and writes changes back to
//! `settings.json`. A line shown
//! or hidden changes every row's height, so the window reports it through
//! `grid-relabeled` and the sheet is held about the frame it showed.

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;

use crate::panel::prefs::keep;
use crate::panel::strip_look::{ratings_from_ui, ratings_to_ui};
use crate::{App, GridLook, RatingsAndFlagsDisplay, Shared, grid, settings};

/// The lines the grid's cells show, read from the `GridLook` global.
fn look(app: &App) -> grid::Look {
    let look = app.global::<GridLook>();
    grid::Look {
        names: look.get_names(),
        ratings: look.get_ratings() == RatingsAndFlagsDisplay::Below,
    }
}

/// Apply saved grid display settings to the window at startup.
pub(crate) fn show(app: &App, kept: settings::GridLook) {
    let look = app.global::<GridLook>();
    look.set_names(kept.names);
    look.set_ratings(ratings_to_ui(kept.ratings));
    look.set_marks(kept.marks);
    look.set_dividers(kept.dividers);
}

/// Read the user's grid display preferences from the window.
fn chosen(app: &App) -> settings::GridLook {
    let look = app.global::<GridLook>();
    settings::GridLook {
        names: look.get_names(),
        ratings: ratings_from_ui(look.get_ratings()),
        marks: look.get_marks(),
        dividers: look.get_dividers(),
    }
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    let (state, app_weak) = (state.clone(), app.as_weak());
    app.global::<GridLook>().on_chosen(move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let look = chosen(&app);
        keep(&state.borrow(), |s| s.grid_look = look);
        tracing::info!("grid look: {look:?}");
    });
    hold(app);
}

/// Hold the sheet still when a line is shown or hidden. The rows were laid
/// out with the label the window had before, which this keeps between
/// changes.
fn hold(app: &App) {
    let was = Cell::new(look(app).label());
    let app_weak = app.as_weak();
    app.on_grid_relabeled(move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let now = look(&app).label();
        let before = was.replace(now);
        if before != now {
            crate::panel::browser::relabel(&app, before);
        }
    });
}

#[cfg(test)]
mod tests;
