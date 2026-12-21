//! The status line's words by their kind. A finished action's words
//! ("Muted Slide applied", "export canceled", "copied the settings of
//! IMG_0001") go up as a toast (`crate::toast`) and come down on their
//! own after a few seconds. Everything else the status line says
//! (progress, a warning of what an edit or an action went without, a
//! failure) is put on the line and stays until something replaces it.
//!
//! What a line is, is said where it is said, by the kind it is put
//! up as ([`Said`], [`say_done`]); never read off its text. A word
//! that carries a tail of what was left off, a count of failures, or
//! a path is a warning, and its call site puts it up to stay.
//!
//! A finished action's words never go on the status line. As they go
//! up, the line goes back to the develop's standing line (what the
//! frame's last develop said it went without) while that develop is
//! still the one on screen, and to nothing otherwise: never to an
//! earlier word, nor to the progress line of the action the word
//! ends ("choosing a folder to open..."). With the before and after
//! view on, the line put back is the edit's, under the view's word, as
//! a landing's is (`beside::edit_said`).

use slint::SharedString;

use crate::{App, State};

/// A line of the kind its call site knows it to be: one for the
/// status line, which stays until replaced, or a finished action's
/// word, which is a toast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    /// Progress, a warning, or a failure: up until replaced.
    Stays(String),
    /// A finished action's word: a toast, down after a moment.
    Done(String),
}

impl Said {
    /// The words.
    pub(crate) fn text(&self) -> &str {
        match self {
            Said::Stays(s) | Said::Done(s) => s,
        }
    }

    /// A finished action's word, unless `tail` (what the action left
    /// off, still true once it is done) is there to be read: then it
    /// stays.
    pub(crate) fn done_unless(text: String, tail: bool) -> Said {
        if tail {
            Said::Stays(text)
        } else {
            Said::Done(text)
        }
    }
}

/// The last develop's own line, without any action's words, and the
/// develop and frame it is of.
struct Standing {
    line: SharedString,
    generation: u64,
    current: Option<usize>,
}

/// What the status line stands on, and the last finished word's toast.
#[derive(Default)]
pub(crate) struct Plate {
    /// What the line stands on between actions.
    standing: Option<Standing>,
    /// The last finished word's toast, for [`take_down`].
    toast: Option<i32>,
}

/// The standing line, while its develop is the one on screen in the
/// editor (not culling, the grid, or the lightbox, where the fill's
/// round is paused and its words taken off); else nothing.
fn standing(st: &State, app: &App) -> SharedString {
    match &st.develop.plate.standing {
        Some(s)
            if s.generation == st.develop.generation
                && s.current == st.current
                && st.culling.cull.is_none()
                && !app.get_grid_open()
                && !app.get_lightbox() =>
        {
            s.line.clone()
        }
        _ => SharedString::default(),
    }
}

fn stand_on(st: &mut State, line: SharedString) {
    st.develop.plate.standing = Some(Standing {
        line,
        generation: st.develop.generation,
        current: st.current,
    });
}

/// Put `said` up: a finished word as a toast, anything else on the
/// status line to stay.
pub(crate) fn say(st: &mut State, app: &App, said: Said) {
    match said {
        Said::Stays(s) => app.set_status(s.into()),
        Said::Done(s) => say_done(st, app, s),
    }
}

/// Put a finished action's word up as a toast, and the status line
/// back to what it stands on.
pub(crate) fn say_done(st: &mut State, app: &App, word: impl Into<String>) {
    let under = standing(st, app);
    app.set_status(under);
    under_the_view(st, app);
    toast(st, app, word.into());
}

fn toast(st: &mut State, app: &App, word: String) {
    let id = st.window.toasts.push(app, crate::toast::Kind::Info, word);
    st.develop.plate.toast = (id != 0).then_some(id);
}

/// The develop's landing: `under`, the line without the action's
/// words, is what the status line stands on from now. A finished
/// action's `word` goes up as a toast over it. Any other landing
/// puts `line` up, which has the action's words in it.
pub(crate) fn landed(st: &mut State, app: &App, line: String, under: String, word: Option<String>) {
    let under: SharedString = under.into();
    stand_on(st, under.clone());
    match word {
        Some(word) => {
            app.set_status(under);
            toast(st, app, word);
        }
        None => app.set_status(line.into()),
    }
}

/// The status line after the Original's landing: what it stands on.
pub(crate) fn stands(st: &mut State, app: &App) {
    stand_on(st, app.get_status());
}

/// Nothing stands under a word from now: the line was rewritten at
/// the same develop (a fill's progress, a failure) or is a tool's
/// hint, which putting the tool down takes off.
pub(crate) fn unstand(st: &mut State) {
    st.develop.plate.standing = None;
}

/// The last finished word's toast goes down now, whatever action it
/// reports: the edit just moved through its history (an undo, a redo,
/// a row clicked, a reset), and the word may no longer describe the
/// state on screen. A line that stays (a warning) is left up.
pub(crate) fn take_down(st: &mut State, app: &App) {
    if let Some(id) = st.develop.plate.toast.take() {
        st.window.toasts.dismiss(app, id);
    }
}

/// The line put back under the before and after view's word, as a
/// landing's is ([`crate::panel::beside::edit_said`]): where it says
/// nothing, the word, "Original", goes back over it.
fn under_the_view(st: &mut State, app: &App) {
    if st.develop.beside.on {
        crate::panel::beside::edit_said(st, app);
    }
}

/// Leave `said` for the develop generation `generation` is to land
/// with, its kind kept.
pub(crate) fn stash(st: &mut State, said: Said) {
    st.develop.status_after_develop = Some((st.develop.generation, said));
}

#[cfg(test)]
mod tests;
