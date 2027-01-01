//! Shape row context menu and shortcut actions in the masks list.

use slint::ComponentHandle;

use crate::{App, MasksState, ShapeAction};

pub(crate) fn install(app: &App) {
    let app_weak = app.as_weak();
    app.global::<MasksState>().on_part_action(move |action, c| {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        match action {
            ShapeAction::Invert => app.invoke_invert_shape_toggled(c),
            ShapeAction::Hide => app.invoke_shape_toggled(c),
            ShapeAction::Delete => app.invoke_delete_shape_at(c),
        }
    });
}
