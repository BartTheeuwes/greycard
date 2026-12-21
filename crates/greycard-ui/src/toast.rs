//! Toasts: words shown at the bottom center of the view for a few
//! seconds and then taken down, in every module and view alike. A
//! toast is of a [`Kind`], which gives it its look and its time up.
//!
//! A finished action's words ("export canceled", "copied the settings
//! of IMG_0001") are a [`Kind::Info`] toast, and `panel::plate`
//! decides which words those are. So is a rating, flag, or label key's
//! word out of Cull, and a mark's undo or redo there. A key that took
//! frames out of the filtered list says so in a [`Kind::Warning`].
//! Progress, the other warnings, and failures stay on the status line
//! until something replaces them.
//!
//! At most [`MOST`] are up, the newest lowest. The same words said
//! again go to the bottom with their time started over, so an action
//! repeated shows one toast. Words put up in a [`Slot`] take the
//! slot's last toast down, so pressing 1, 2, 3 for a rating shows
//! only the rating set last.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{App, ToastItem, ToastKind, ToastState};

/// How long a finished action's words stay up.
pub(crate) const UP: Duration = Duration::from_secs(4);

/// How long a warning or a failure stays up. Longer than [`UP`]: it
/// says why something did not happen, which takes longer to read and
/// matters more when missed.
pub(crate) const UP_LONG: Duration = Duration::from_secs(8);

/// What a toast is, which gives it its look and its time up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A finished action's words.
    Info,
    /// Something was left off, or did not happen for a reason the
    /// user can do something about.
    Warning,
    /// Something failed. Nothing puts one up yet.
    #[allow(dead_code)]
    Error,
}

impl Kind {
    /// How long a toast of this kind stays up.
    pub(crate) fn up(self) -> Duration {
        match self {
            Kind::Info => UP,
            Kind::Warning | Kind::Error => UP_LONG,
        }
    }

    fn shown(self) -> ToastKind {
        match self {
            Kind::Info => ToastKind::Info,
            Kind::Warning => ToastKind::Warning,
            Kind::Error => ToastKind::Error,
        }
    }
}

/// What a toast's words are about, where a newer word on it makes
/// the older one stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    /// A rating set by a key.
    Rating,
    /// A flag set by a key.
    Flag,
    /// A color label set by a key.
    Label,
    /// Any other mark set by a key, and a mark's undo or redo.
    Mark,
}

/// How many toasts are up at once. One more takes the oldest down.
const MOST: usize = 3;

struct Toast {
    id: i32,
    kind: Kind,
    slot: Option<Slot>,
    text: String,
    /// Takes the toast down. Dropped with it, which stops it.
    _timer: slint::Timer,
}

#[derive(Default)]
struct Up {
    last_id: i32,
    toasts: Vec<Toast>,
}

impl Up {
    fn take(&mut self, id: i32) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.id != id);
        self.toasts.len() != before
    }

    fn show(&self, app: &App) {
        let items: Vec<ToastItem> = self
            .toasts
            .iter()
            .map(|t| ToastItem {
                id: t.id,
                kind: t.kind.shown(),
                text: t.text.as_str().into(),
            })
            .collect();
        app.global::<ToastState>()
            .set_items(ModelRc::new(VecModel::from(items)));
    }
}

/// The window's toasts.
#[derive(Default)]
pub(crate) struct Toasts {
    up: Rc<RefCell<Up>>,
}

impl Toasts {
    /// Put `text` up as a toast of `kind`, and return the toast's id
    /// for [`Toasts::dismiss`]. Empty words put nothing up and return
    /// 0, which is no toast's id.
    pub(crate) fn push(&self, app: &App, kind: Kind, text: impl Into<String>) -> i32 {
        self.push_in(app, None, kind, text)
    }

    /// [`Toasts::push`], taking down the last toast in `slot` first.
    pub(crate) fn push_in(
        &self,
        app: &App,
        slot: Option<Slot>,
        kind: Kind,
        text: impl Into<String>,
    ) -> i32 {
        let text = text.into();
        if text.trim().is_empty() {
            return 0;
        }
        let mut up = self.up.borrow_mut();
        up.toasts
            .retain(|t| t.text != text && (slot.is_none() || t.slot != slot));
        while up.toasts.len() >= MOST {
            up.toasts.remove(0);
        }
        up.last_id = up.last_id.wrapping_add(1).max(1);
        let id = up.last_id;
        let timer = slint::Timer::default();
        let app_weak = app.as_weak();
        let weak = Rc::downgrade(&self.up);
        timer.start(slint::TimerMode::SingleShot, kind.up(), move || {
            take(&weak, &app_weak, id);
        });
        up.toasts.push(Toast {
            id,
            kind,
            slot,
            text,
            _timer: timer,
        });
        up.show(app);
        id
    }

    /// Take toast `id` down now. One already down is left alone.
    pub(crate) fn dismiss(&self, app: &App, id: i32) {
        let mut up = self.up.borrow_mut();
        if up.take(id) {
            up.show(app);
        }
    }

    /// The words up, the oldest first.
    #[cfg(test)]
    pub(crate) fn texts(&self) -> Vec<String> {
        let up = self.up.borrow();
        up.toasts.iter().map(|t| t.text.clone()).collect()
    }
}

fn take(up: &Weak<RefCell<Up>>, app: &slint::Weak<App>, id: i32) {
    let (Some(up), Some(app)) = (up.upgrade(), app.upgrade()) else {
        return;
    };
    let mut up = up.borrow_mut();
    if up.take(id) {
        up.show(&app);
    }
}

/// Wire a toast's close button.
pub(crate) fn install(app: &App, toasts: &Toasts) {
    let app_weak = app.as_weak();
    let weak = Rc::downgrade(&toasts.up);
    app.global::<ToastState>()
        .on_dismissed(move |id| take(&weak, &app_weak, id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use i_slint_backend_testing::mock_elapsed_time;
    use slint::Model;

    fn shown(app: &App) -> Vec<String> {
        app.global::<ToastState>()
            .get_items()
            .iter()
            .map(|t| t.text.to_string())
            .collect()
    }

    fn after(d: Duration) {
        mock_elapsed_time(d);
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn a_toast_goes_down_on_its_own() {
        let app = window(1);
        let toasts = Toasts::default();
        toasts.push(&app, Kind::Info, "export canceled");
        assert_eq!(shown(&app), ["export canceled"]);
        after(UP - Duration::from_millis(100));
        assert_eq!(shown(&app), ["export canceled"]);
        after(Duration::from_millis(200));
        assert!(shown(&app).is_empty());
    }

    #[test]
    fn each_toast_keeps_its_own_time() {
        let app = window(1);
        let toasts = Toasts::default();
        toasts.push(&app, Kind::Info, "first");
        after(Duration::from_secs(3));
        toasts.push(&app, Kind::Info, "second");
        after(Duration::from_secs(2));
        assert_eq!(shown(&app), ["second"]);
        after(Duration::from_secs(3));
        assert!(shown(&app).is_empty());
    }

    #[test]
    fn the_same_words_again_are_one_toast_with_its_time_started_over() {
        let app = window(1);
        let toasts = Toasts::default();
        toasts.push(&app, Kind::Info, "preset saved");
        toasts.push(&app, Kind::Info, "export canceled");
        after(Duration::from_secs(3));
        toasts.push(&app, Kind::Info, "preset saved");
        assert_eq!(shown(&app), ["export canceled", "preset saved"]);
        after(Duration::from_secs(2));
        assert_eq!(shown(&app), ["preset saved"]);
        after(Duration::from_secs(3));
        assert!(shown(&app).is_empty());
    }

    #[test]
    fn a_warning_and_a_failure_stay_up_longer() {
        let app = window(1);
        let toasts = Toasts::default();
        toasts.push(&app, Kind::Info, "export canceled");
        toasts.push(&app, Kind::Warning, "left off");
        toasts.push(&app, Kind::Error, "failed");
        let kinds: Vec<ToastKind> = app
            .global::<ToastState>()
            .get_items()
            .iter()
            .map(|t| t.kind)
            .collect();
        assert_eq!(
            kinds,
            [ToastKind::Info, ToastKind::Warning, ToastKind::Error]
        );
        after(UP + Duration::from_millis(100));
        assert_eq!(shown(&app), ["left off", "failed"]);
        after(UP_LONG - UP);
        assert!(shown(&app).is_empty());
    }

    #[test]
    fn the_same_words_again_take_the_new_kind() {
        let app = window(1);
        let toasts = Toasts::default();
        toasts.push(&app, Kind::Info, "the same");
        toasts.push(&app, Kind::Error, "the same");
        after(UP + Duration::from_millis(100));
        assert_eq!(shown(&app), ["the same"]);
    }

    #[test]
    fn a_word_in_a_slot_takes_the_slots_last_word_down() {
        let app = window(1);
        let toasts = Toasts::default();
        toasts.push_in(&app, Some(Slot::Rating), Kind::Info, "rated 1");
        toasts.push_in(&app, Some(Slot::Flag), Kind::Info, "picked");
        toasts.push(&app, Kind::Info, "export canceled");
        toasts.push_in(&app, Some(Slot::Rating), Kind::Info, "rated 2");
        assert_eq!(shown(&app), ["picked", "export canceled", "rated 2"]);
        // No slot takes nothing else down.
        toasts.push(&app, Kind::Info, "preset saved");
        assert_eq!(shown(&app), ["export canceled", "rated 2", "preset saved"]);
    }

    #[test]
    fn one_more_than_fit_takes_the_oldest_down() {
        let app = window(1);
        let toasts = Toasts::default();
        for text in ["one", "two", "three", "four"] {
            toasts.push(&app, Kind::Info, text);
        }
        assert_eq!(shown(&app), ["two", "three", "four"]);
        assert_eq!(toasts.texts(), ["two", "three", "four"]);
    }

    #[test]
    fn a_toast_is_dismissed_by_its_id_or_its_button() {
        let app = window(1);
        let toasts = Toasts::default();
        install(&app, &toasts);
        let first = toasts.push(&app, Kind::Info, "first");
        let second = toasts.push(&app, Kind::Info, "second");
        toasts.dismiss(&app, first);
        assert_eq!(shown(&app), ["second"]);
        app.global::<ToastState>().invoke_dismissed(second);
        assert!(shown(&app).is_empty());
        // One already down, and no toast's id.
        toasts.dismiss(&app, first);
        assert_eq!(toasts.push(&app, Kind::Info, " "), 0);
        assert!(shown(&app).is_empty());
    }
}
