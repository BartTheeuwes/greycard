//! Filmstrip layout and display preferences: fixed-width tiles, flexible-width tiles, or
//! edge-to-edge frames, along with toggles for file names, ratings and flags,
//! edit badges, and divider lines.
//!
//! The UI stores these options in the `StripLook` global. This module converts
//! between `StripLook` and [`strip::Look`] for row layout math, restores saved
//! choices at startup, and writes changes back to `settings.json`. Relayout is
//! triggered from Slint via `strip-sized` whenever a geometry-affecting option
//! changes.

use std::rc::Rc;

use slint::ComponentHandle;

use crate::look::RatingsAndFlagsDisplay;
use crate::panel::prefs::keep;
use crate::strip::Tiling;
use crate::{
    App, RatingsAndFlagsDisplay as UiRatingsAndFlagsDisplay, Shared, StripLook, StripTiling,
    settings, strip,
};

/// Convert between the Rust layout enum and the Slint `StripTiling` enum.
fn shown(tiling: Tiling) -> StripTiling {
    match tiling {
        Tiling::Even => StripTiling::Even,
        Tiling::Shaped => StripTiling::Shaped,
        Tiling::Fitted => StripTiling::Fitted,
    }
}

fn read(tiling: StripTiling) -> Tiling {
    match tiling {
        StripTiling::Even => Tiling::Even,
        StripTiling::Shaped => Tiling::Shaped,
        StripTiling::Fitted => Tiling::Fitted,
    }
}

/// Convert a saved ratings display choice to the Slint enum.
pub(crate) fn ratings_to_ui(ratings: RatingsAndFlagsDisplay) -> UiRatingsAndFlagsDisplay {
    match ratings {
        RatingsAndFlagsDisplay::Below => UiRatingsAndFlagsDisplay::Below,
        RatingsAndFlagsDisplay::Photo => UiRatingsAndFlagsDisplay::Photo,
        RatingsAndFlagsDisplay::Hidden => UiRatingsAndFlagsDisplay::Hidden,
    }
}

/// Convert the Slint ratings display choice to the saved enum.
pub(crate) fn ratings_from_ui(ratings: UiRatingsAndFlagsDisplay) -> RatingsAndFlagsDisplay {
    match ratings {
        UiRatingsAndFlagsDisplay::Below => RatingsAndFlagsDisplay::Below,
        UiRatingsAndFlagsDisplay::Photo => RatingsAndFlagsDisplay::Photo,
        UiRatingsAndFlagsDisplay::Hidden => RatingsAndFlagsDisplay::Hidden,
    }
}

/// Current filmstrip layout geometry read from the `StripLook` global.
pub(crate) fn look(app: &App) -> strip::Look {
    let look = app.global::<StripLook>();
    strip::Look::new(
        read(look.get_tiling()),
        look.get_names(),
        look.get_ratings() == UiRatingsAndFlagsDisplay::Below,
    )
    .with_dividers(look.get_dividers())
}

/// Apply saved filmstrip appearance settings to the window at startup.
pub(crate) fn show(app: &App, kept: settings::StripLook) {
    let look = app.global::<StripLook>();
    look.set_tiling(shown(kept.layout));
    look.set_names(kept.names);
    look.set_ratings(ratings_to_ui(kept.ratings));
    look.set_marks(kept.marks);
    look.set_dividers(kept.dividers);
}

/// Read the user's saved filmstrip preferences from the window, preserving
/// tile-only choices even while edge-to-edge mode is active.
fn chosen(app: &App) -> settings::StripLook {
    let look = app.global::<StripLook>();
    settings::StripLook {
        layout: read(look.get_tiling()),
        names: look.get_names(),
        ratings: ratings_from_ui(look.get_ratings()),
        marks: look.get_marks(),
        dividers: look.get_dividers(),
    }
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    // Persist filmstrip layout and display changes immediately.
    let (state, app_weak) = (state.clone(), app.as_weak());
    app.global::<StripLook>().on_chosen(move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let look = chosen(&app);
        keep(&state.borrow(), |s| s.strip_look = look);
        tracing::info!("strip look: {look:?}");
    });
}

#[cfg(test)]
mod tests;
