//! What the viewport draws the open frame's develop as, worked out from
//! the state and the panel rather than inside the window's draw: the
//! white, the masks, and the finish. Each is read by whoever draws the
//! picture, at whatever zoom and size, so another view of it can be
//! drawn with no frame of the main window's.

use greycard_core::color::Matrix3;
use greycard_core::lut::Look;
use greycard_edit::Edit;
use greycard_render::profile_tone::ProfileTone;

use crate::finish::{Local, Source};
use crate::panel::by_name;
use crate::panel::color::{WhiteKey, preview_white, white_key};
use crate::panel::startup::{look_shown, profile_tone};
use crate::worker::{Job, WhiteBase};
use crate::{App, State, WORKER};

/// The white the picture on the GPU is drawn at: what it names, for the
/// masks' own, and its matrix.
pub(crate) fn white_shown(st: &mut State, app: &App) -> (WhiteKey, Matrix3) {
    let key = match crate::panel::original::shown(st).or(st.develop.peek.as_ref()) {
        Some(p) => white_key(&p.white_balance),
        None => (app.get_as_shot(), app.get_temperature(), app.get_tint()),
    };
    // A held picture was developed at its own white balance; the open
    // frame is already the next one.
    let white = if st.develop.held.is_some() {
        WhiteBase::IDENTITY.matrix
    } else {
        preview_white(st, key)
    };
    (key, white)
}

/// The masks of `edit`, the edit the view draws, baked for a picture
/// `aspect` high for each unit of its width, at the white `key`. What
/// of them is still to be made is asked of the worker, once each.
pub(crate) fn masks_shown(
    st: &mut State,
    app: &App,
    edit: &Edit,
    aspect: f32,
    key: WhiteKey,
) -> Vec<Local> {
    let shift = crate::panel::color::local_white_shift(st, key);
    let (mut locals, wants) = crate::panel::mask::bake_drawn(st, edit, aspect, shift.as_ref());
    // The refined masks, against the picture of the open frame's own
    // develop at its turn; asked of the worker when that develop came
    // without one.
    let own = crate::panel::viewport::own_develop(st) == Some(0);
    let guide = st.develop.drawn_guide.clone();
    // The light that acts, as the export has it: with its section off,
    // no exposure.
    let light = edit.light.effective();
    crate::panel::mask::refine_locals(
        edit,
        &mut locals,
        &mut st.develop.refined,
        guide.picture.as_ref().filter(|_| own),
        aspect,
        light.exposure,
        st.develop.drawn_kind.lifted(edit).baseline(&light)
            + light.exposure
            + st.develop.drawn_kind.region_stops(),
    );
    if crate::panel::mask::picture_wanted(st, edit) {
        let generation = st.develop.drawn_generation;
        st.develop.picture_asked = Some(generation);
        WORKER.with(|w| {
            if let Some(w) = &*w.borrow() {
                w.send(Job::MaskPicture {
                    edit: Box::new(edit.clone()),
                    generation,
                });
            }
        });
    }
    crate::panel::mask::ask_for(st, app, wants);
    locals
}

/// The profile's own tone curve and the look table a picture of `kind`
/// is finished through under `edit`.
pub(crate) fn finish_shown(
    st: &mut State,
    app: &App,
    edit: &Edit,
    kind: Source,
) -> (Option<ProfileTone>, Option<Look>) {
    // The look table, asked for once per choice and read off this thread;
    // the export resolves the same name through the same cache and the
    // same gate, so the two agree: a table fitted under another display
    // curve than the picture's is no look in either. Until it is read the
    // last look of this frame is drawn, never another frame's. A look
    // previewed from the list is drawn in its place while it stands.
    let look_key = (edit.look_lut.clone(), edit.display_curve);
    let left = match st.develop.held {
        Some(_) => false,
        None => std::mem::take(&mut st.develop.by_name.left),
    };
    let landed = st.develop.by_name.look.take_landed();
    if landed || left || st.develop.look_for.as_ref() != Some(&look_key) {
        if st.develop.look_for.is_none() {
            st.develop.by_name.look.again();
        }
        match by_name::look(
            st,
            |st| &mut st.develop.by_name.look,
            &edit.look_lut,
            edit.display_curve,
        ) {
            Some(look) => st.develop.look = look,
            None if left => st.develop.look = None,
            None => {}
        }
        st.develop.look_for = Some(look_key);
    }
    let tone = profile_tone(st, edit);
    // Under the profile's own curve a table of ours is skipped
    // (`look::over_profile_curve`), as the export skips it; the choice
    // stays.
    let look = look_shown(
        crate::panel::look_preview::drawn(st, app, edit),
        tone.as_ref(),
        kind,
    );
    (tone, look)
}

#[cfg(test)]
mod tests;
