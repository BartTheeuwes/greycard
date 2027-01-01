//! The files an edit names that the picture is drawn through, the look's
//! table and the camera profile, read off the window's thread.
//!
//! The draw asks for one by its name and gets what is known of it: what
//! was read of it before, at once and with nothing looked at on disk,
//! or not yet. Either way it is read (or its file looked at, when it is
//! kept) on a thread, and the picture drawn again when that lands. Until
//! then the draw has a stand-in of its own, and whatever would make a
//! value of the edit from the file waits. An export and a thumbnail read
//! the files on their own threads and never see a stand-in.
//!
//! One [`Slot`] a use, so the edit's file and the Original's are never
//! one another's newest ask. The newest is the only one that lands: an
//! ask replaced before a thread gets to it is not read at all.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use greycard_core::color::Profile;
use greycard_core::lut::Look;
use greycard_edit::DisplayCurve;
use greycard_edit::camera::ProfileChoice;
use greycard_edit::look::{LookLut, LutChoice};
use slint::ComponentHandle;

use crate::{App, State};

/// How many threads read for one slot at most: a file whose share hangs
/// holds one, and the next chosen is still read.
const READERS: usize = 4;

/// What a file is asked for by, and what comes of it.
pub(crate) trait ByName: Clone + PartialEq + Send + 'static {
    /// The file read; what says there is none, or none that reads, too.
    type File: Clone + Default + Send + 'static;
    const THREAD: &'static str;
    /// What it last read to, nothing looked at on disk.
    fn kept(&self) -> Option<Self::File>;
    /// Read now, or its file looked at when it is kept.
    fn read(&self) -> Self::File;
    fn same(a: &Self::File, b: &Self::File) -> bool;
    /// What was drawn as this file's was from before it changed.
    fn replaced(st: &mut State);
}

/// A look under a display curve, at its full strength.
#[derive(Clone, PartialEq)]
pub(crate) struct LookNamed {
    store: PathBuf,
    name: String,
    curve: DisplayCurve,
}

impl LookNamed {
    /// The look `look` draws through; `None` for none.
    pub(crate) fn of(look: &LookLut, curve: DisplayCurve) -> Option<LookNamed> {
        Some(LookNamed {
            name: look.acting()?.to_string(),
            store: crate::panel::look_remove::store()?,
            curve,
        })
    }

    fn whole(&self) -> LookLut {
        LookLut {
            enabled: true,
            lut: LutChoice::Named(self.name.clone()),
            strength: 1.0,
        }
    }
}

impl ByName for LookNamed {
    type File = Option<Look>;
    const THREAD: &'static str = "look table";

    fn kept(&self) -> Option<Self::File> {
        greycard_edit_io::looks::kept_under_in(&self.store, &self.whole(), self.curve)
    }

    fn read(&self) -> Self::File {
        greycard_edit_io::looks::look_under_in(&self.store, &self.whole(), self.curve)
    }

    fn same(a: &Self::File, b: &Self::File) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(&a.lut, &b.lut),
            (None, None) => true,
            _ => false,
        }
    }

    fn replaced(st: &mut State) {
        crate::panel::beside::look_replaced(st);
    }
}

/// `look` at the strength an edit has it at.
pub(crate) fn at_strength(look: Option<Look>, strength: f32) -> Option<Look> {
    look.map(|mut l| {
        l.strength = strength.clamp(0.0, 1.0);
        l
    })
}

/// A camera profile of the profile directory.
#[derive(Clone, PartialEq)]
pub(crate) struct ProfileNamed {
    store: PathBuf,
    name: String,
}

impl ProfileNamed {
    /// The profile `choice` names; `None` for the file's own.
    pub(crate) fn of(choice: &ProfileChoice) -> Option<ProfileNamed> {
        let ProfileChoice::Named(name) = choice else {
            return None;
        };
        Some(ProfileNamed {
            store: crate::panel::assets::profile_store()?,
            name: name.clone(),
        })
    }
}

impl ByName for ProfileNamed {
    type File = Option<Arc<Profile>>;
    const THREAD: &'static str = "camera profile";

    fn kept(&self) -> Option<Self::File> {
        greycard_edit_io::profiles::kept_in(&self.store, &self.name)
    }

    fn read(&self) -> Self::File {
        greycard_edit_io::profiles::named_in(&self.store, &self.name)
    }

    fn same(a: &Self::File, b: &Self::File) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    fn replaced(st: &mut State) {
        st.develop.white_profile = None;
        st.develop.white_cache = None;
        st.develop.profile_tone_for = None;
        crate::panel::beside::look_replaced(st);
    }
}

/// One use of a file by its name.
pub(crate) struct Slot<K: ByName> {
    of: Option<K>,
    /// What is known of it, `None` until something is.
    known: Option<K::File>,
    /// The file has been asked for since it was last said to have moved.
    asked: bool,
    /// The ask not yet landed.
    out: Option<u64>,
    /// One landed since the last [`Slot::take_landed`].
    landed: bool,
    seq: u64,
    asks: Arc<Mutex<Asks<K>>>,
}

struct Asks<K> {
    /// The newest ask no thread has taken.
    wanted: Option<(u64, K)>,
    readers: usize,
}

impl<K: ByName> Default for Slot<K> {
    fn default() -> Self {
        Slot {
            of: None,
            known: None,
            asked: false,
            out: None,
            landed: false,
            seq: 0,
            asks: Arc::new(Mutex::new(Asks {
                wanted: None,
                readers: 0,
            })),
        }
    }
}

impl<K: ByName> Slot<K> {
    fn asks(&self) -> MutexGuard<'_, Asks<K>> {
        self.asks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The file may have changed: looked at again when next asked for.
    pub(crate) fn again(&mut self) {
        self.asked = false;
    }

    /// Nothing is named any more: what is on its way is dropped.
    pub(crate) fn clear(&mut self) {
        self.of = None;
        self.known = None;
        self.asked = false;
        self.out = None;
        self.landed = false;
        self.asks().wanted = None;
    }

    pub(crate) fn take_landed(&mut self) -> bool {
        std::mem::take(&mut self.landed)
    }
}

/// Where in the state a slot is, for what lands to find it.
pub(crate) type At<K> = fn(&mut State) -> &mut Slot<K>;

/// The files the open picture is drawn through.
#[derive(Default)]
pub(crate) struct Named {
    /// The look of the edit drawn.
    pub(crate) look: Slot<LookNamed>,
    /// The next frame's look, read while its develop is on its way.
    pub(crate) ahead: Slot<LookNamed>,
    /// The profile of the edit on the panel.
    pub(crate) profile: Slot<ProfileNamed>,
    /// The profile of the edit drawn, for its tone curve: another than
    /// the panel's while the history is hovered.
    pub(crate) tone: Slot<ProfileNamed>,
    /// The Original's, beside the edit or in its place.
    pub(crate) original_look: Slot<LookNamed>,
    pub(crate) original_profile: Slot<ProfileNamed>,
    /// The look drawn is of a frame since left: no stand-in for this
    /// one's.
    pub(crate) left: bool,
}

impl Named {
    /// Whether the picture drawn may still change by a read on its way.
    pub(crate) fn out(&self) -> bool {
        self.look.out.is_some()
            || self.profile.out.is_some()
            || self.tone.out.is_some()
            || self.original_look.out.is_some()
            || self.original_profile.out.is_some()
    }

    /// The profile directory may have changed.
    pub(crate) fn profiles_moved(&mut self) {
        self.profile.again();
        self.tone.again();
        self.original_profile.again();
    }

    /// The look directory may have changed.
    pub(crate) fn looks_moved(&mut self) {
        self.look.again();
        self.original_look.again();
    }
}

/// What is known of the file `want` names, for the use `at`, never a
/// look at the disk on this thread. `None` until it is known: it is on
/// its way, and the window is drawn again when it lands.
pub(crate) fn get<K: ByName>(st: &mut State, at: At<K>, want: K) -> Option<K::File> {
    let slot = at(st);
    if slot.of.as_ref() != Some(&want) {
        slot.known = None;
        slot.of = Some(want.clone());
        slot.asked = false;
    }
    // Read for another use since: no reason to wait for this one's.
    if slot.known.is_none() {
        slot.known = want.kept();
    }
    if !slot.asked {
        slot.asked = true;
        slot.seq += 1;
        slot.out = Some(slot.seq);
        let seq = slot.seq;
        slot.asks().wanted = Some((seq, want));
        read_wanted(st, at);
    }
    at(st).known.clone()
}

/// A thread for the newest ask, when one waits and few enough read.
fn read_wanted<K: ByName>(st: &mut State, at: At<K>) {
    let asks = at(st).asks.clone();
    {
        let mut a = asks.lock().unwrap_or_else(|e| e.into_inner());
        if a.wanted.is_none() || a.readers >= READERS {
            return;
        }
        a.readers += 1;
    }
    let Some(app) = st.window.app.upgrade() else {
        asks.lock().unwrap_or_else(|e| e.into_inner()).readers -= 1;
        return;
    };
    let for_thread = asks.clone();
    let spawned = crate::panel::assets::off_thread(
        st,
        &app,
        K::THREAD,
        move || {
            let asks = for_thread;
            let lock = || asks.lock().unwrap_or_else(|e| e.into_inner());
            let taken = lock().wanted.take();
            let read = taken.map(|(seq, want)| {
                let started = std::time::Instant::now();
                // One that panics is one that will not read.
                let file = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| want.read()))
                    .unwrap_or_default();
                tracing::debug!("{}: read in {:.0?}", K::THREAD, started.elapsed());
                (seq, file)
            });
            lock().readers -= 1;
            read
        },
        move |st, app, read| {
            if let Some((seq, file)) = read {
                landed(st, app, at, seq, file);
            }
            // One asked while every reader was at work.
            read_wanted(st, at);
        },
    );
    if let Err(e) = spawned {
        tracing::warn!("{}: not read: {e}", K::THREAD);
        asks.lock().unwrap_or_else(|e| e.into_inner()).readers -= 1;
        // The next draw asks again.
        at(st).asked = false;
    }
}

/// A read is over: taken when it is the newest ask's, dropped otherwise.
fn landed<K: ByName>(st: &mut State, app: &App, at: At<K>, seq: u64, file: K::File) {
    let slot = at(st);
    if slot.out != Some(seq) {
        return;
    }
    slot.out = None;
    slot.landed = true;
    let replaced = slot.known.as_ref().is_some_and(|had| !K::same(had, &file));
    slot.known = Some(file);
    if replaced {
        K::replaced(st);
    }
    app.window().request_redraw();
}

/// A frame opened: its profile's file is looked at again, its look read
/// ahead of its develop, and what the last frame was drawn through is no
/// stand-in for it.
pub(crate) fn frame_opened(st: &mut State) {
    let named = &mut st.develop.by_name;
    named.profiles_moved();
    named.left = true;
    st.develop.profile_tone = None;
    st.develop.profile_tone_for = None;
    let edit = &st.develop.edit;
    if let Some(look) = LookNamed::of(&edit.look_lut, edit.display_curve) {
        st.develop.by_name.ahead.again();
        get(st, |st| &mut st.develop.by_name.ahead, look);
    }
}

/// The profile `choice` names, for the use `at`; the inner `None` for
/// the file's own, and for one that is not there or will not read.
pub(crate) fn profile(
    st: &mut State,
    at: At<ProfileNamed>,
    choice: &ProfileChoice,
) -> Option<Option<Arc<Profile>>> {
    match ProfileNamed::of(choice) {
        Some(want) => get(st, at, want),
        None => {
            at(st).clear();
            Some(None)
        }
    }
}

/// The look `look` draws through under `curve`, for the use `at`.
pub(crate) fn look(
    st: &mut State,
    at: At<LookNamed>,
    look: &LookLut,
    curve: DisplayCurve,
) -> Option<Option<Look>> {
    match LookNamed::of(look, curve) {
        Some(want) => get(st, at, want).map(|l| at_strength(l, look.strength)),
        None => {
            at(st).clear();
            Some(None)
        }
    }
}

/// A profile in hand, as an edit's loader: what a tone curve is made
/// from with no store read.
pub(crate) struct InHand(pub(crate) Option<Arc<Profile>>);

impl greycard_edit::Loader for InHand {
    fn profile(&self, _: &str) -> Option<Arc<Profile>> {
        self.0.clone()
    }

    fn look(&self, _: &str, _: f32, _: DisplayCurve) -> Option<Look> {
        None
    }
}

#[cfg(test)]
mod tests;
