//! The Fields menu of the METADATA section (jessolmstead/greycard#106):
//! which fields the section shows, in Library, the Loupe, and Info
//! alike, kept in the settings as it is picked; the EXIF it lists, read
//! only; and the copyright status, IPTC's one field that is a choice.
//!
//! The EXIF is what the index read from each file's head, so no file is
//! opened for it: a line for each thing any of the selection's files
//! say, Mixed where they differ. The index is asked only while the
//! choice shows it.

use std::rc::Rc;

use greycard_core::raw::{Taking, aperture_text, bias_text, focal_text, shutter_text};
use greycard_edit::meta::{Change, CopyrightStatus};
use greycard_library::Exif;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::panel::browser::{chosen_frames, meta_on_selection};
use crate::panel::prefs::keep;
use crate::worker::Worker;
use crate::{App, ExifRow, MetaFields, Shared, State, tr};

/// What the Fields menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Fields {
    #[default]
    Default,
    Exif,
    Iptc,
    Both,
}

impl Fields {
    const ALL: [Fields; 4] = [Fields::Default, Fields::Exif, Fields::Iptc, Fields::Both];

    /// Its key, in the settings and in the menu.
    fn key(self) -> &'static str {
        match self {
            Fields::Default => "default",
            Fields::Exif => "exif",
            Fields::Iptc => "iptc",
            Fields::Both => "exif-iptc",
        }
    }

    /// The choice `key` is; the default for one this build does not know.
    pub(crate) fn of(key: &str) -> Fields {
        Fields::ALL
            .into_iter()
            .find(|f| f.key() == key)
            .unwrap_or_default()
    }

    fn has_exif(self) -> bool {
        matches!(self, Fields::Exif | Fields::Both)
    }
}

/// Have the section show the fields `key` names.
pub(crate) fn set(app: &App, key: &str) {
    app.global::<MetaFields>()
        .set_shown(Fields::of(key).key().into());
}

/// The menu's key for a status; empty, no key of its, for none shared.
fn status_key(status: Option<CopyrightStatus>) -> &'static str {
    match status {
        Some(CopyrightStatus::Unknown) => "unknown",
        Some(CopyrightStatus::Copyrighted) => "copyrighted",
        Some(CopyrightStatus::PublicDomain) => "public-domain",
        None => "",
    }
}

/// Put the copyright status the selection shares on the section.
pub(crate) fn show_status(app: &App, status: Option<CopyrightStatus>) {
    let (fields, key) = (app.global::<MetaFields>(), status_key(status));
    if fields.get_status() != key {
        fields.set_status(key.into());
    }
}

/// How many lines [`lines`] has.
const LINES: usize = 15;

/// What a file's EXIF says, a line for each thing, empty where it says
/// nothing. `shift` is the frame's own, on the capture time; the
/// position is the selection's, put in by [`rows`].
fn lines(exif: &Exif, shift: i64) -> [String; LINES] {
    let taking = &exif.taking;
    [
        greycard_core::names::camera(&exif.camera),
        greycard_core::names::lens(exif.lens.as_deref().unwrap_or_default()),
        (exif.focal)
            .map(|mm| focal_text(mm as f32))
            .unwrap_or_default(),
        (exif.aperture)
            .map(|f| aperture_text(f as f32))
            .unwrap_or_default(),
        (exif.shutter)
            .and_then(|s| shutter_text(s as f32))
            .unwrap_or_default(),
        exif.iso.map(|i| i.to_string()).unwrap_or_default(),
        program(taking),
        (taking.bias)
            .map(|b| bias_text(b).unwrap_or_else(|| "0 EV".into()))
            .unwrap_or_default(),
        metering(taking),
        white_balance(taking),
        match taking.flash_fired() {
            // METADATA section, EXIF: the flash went off
            Some(true) => tr!("flash" => "Fired"),
            // METADATA section, EXIF: the flash stayed off
            Some(false) => tr!("flash" => "Did not fire"),
            None => String::new(),
        },
        (exif.taken.clone())
            .map(|t| crate::panel::time_shift::shifted_words(t, shift))
            .unwrap_or_default(),
        String::new(),
        exif.artist.clone().unwrap_or_default(),
        exif.copyright.clone().unwrap_or_default(),
    ]
}

/// Where [`lines`] leaves the position.
const POSITION: usize = 12;

/// What each of [`lines`] is called.
fn names() -> [String; LINES] {
    [
        tr!("Camera"),
        tr!("Lens"),
        tr!("Focal length"),
        tr!("Aperture"),
        tr!("Shutter speed"),
        // Not translated: the film speed's name everywhere.
        "ISO".into(),
        tr!("Exposure mode"),
        tr!("Exposure compensation"),
        tr!("Metering"),
        tr!("White balance"),
        tr!("Flash"),
        tr!("Capture time"),
        tr!("metadata" => "Position"),
        tr!("Author"),
        tr!("Copyright"),
    ]
}

fn program(taking: &Taking) -> String {
    match taking.program {
        Some(1) => tr!("exposure mode" => "Manual"),
        Some(2) => tr!("Program"),
        Some(3) => tr!("Aperture priority"),
        Some(4) => tr!("Shutter priority"),
        Some(5) => tr!("Creative program"),
        Some(6) => tr!("Action program"),
        Some(7) => tr!("Portrait mode"),
        Some(8) => tr!("Landscape mode"),
        _ => String::new(),
    }
}

fn metering(taking: &Taking) -> String {
    match taking.metering {
        Some(1) => tr!("metering" => "Average"),
        Some(2) => tr!("metering" => "Center-weighted"),
        Some(3) => tr!("metering" => "Spot"),
        Some(4) => tr!("metering" => "Multi-spot"),
        Some(5) => tr!("metering" => "Pattern"),
        Some(6) => tr!("metering" => "Partial"),
        _ => String::new(),
    }
}

/// EXIF's `LightSource` says what a balance set by hand was set for.
fn white_balance(taking: &Taking) -> String {
    match (taking.white_balance, taking.light_source) {
        (Some(0), _) => tr!("white balance" => "Auto"),
        (Some(1), Some(1 | 9)) => tr!("white balance" => "Daylight"),
        (Some(1), Some(2 | 12..=16)) => tr!("white balance" => "Fluorescent"),
        (Some(1), Some(3)) => tr!("white balance" => "Tungsten"),
        (Some(1), Some(4)) => tr!("white balance" => "Flash"),
        (Some(1), Some(10)) => tr!("white balance" => "Cloudy"),
        (Some(1), Some(11)) => tr!("white balance" => "Shade"),
        (Some(1), _) => tr!("white balance" => "Manual"),
        _ => String::new(),
    }
}

/// The selection's EXIF, a row for each thing any of its files say. A
/// file the index has no row for says nothing, and so is Mixed with one
/// that does, as the Author line has it. No further than the frame that
/// makes every line Mixed.
fn rows(st: &State) -> Vec<(String, String)> {
    let cells = chosen_frames(st);
    let mut each = st.files_of(&cells).into_iter().map(|f| {
        let shift = st.sidecars.get(f).map_or(0, |s| s.meta.time_shift);
        crate::panel::position::camera(st, f)
            .map(|exif| lines(&exif, shift))
            .unwrap_or_default()
    });
    let Some(first) = each.next() else {
        return Vec::new();
    };
    let mut shared = first.map(Some);
    for theirs in each {
        for (line, theirs) in shared.iter_mut().zip(&theirs) {
            if line.as_ref().is_some_and(|l| l != theirs) {
                *line = None;
            }
        }
        // The position is empty in each, so never Mixed here.
        if shared.iter().filter(|l| l.is_some()).count() == 1 {
            break;
        }
    }
    shared[POSITION] = Some(crate::panel::position::words(st));
    names()
        .into_iter()
        // METADATA section, EXIF: the selection's files differ
        .zip(shared.map(|line| line.unwrap_or_else(|| tr!("Mixed"))))
        .filter(|(_, value)| !value.is_empty())
        .collect()
}

/// Put the selection's EXIF on the section, while it shows it.
pub(crate) fn show(st: &State, app: &App) {
    use slint::Model;
    let fields = app.global::<MetaFields>();
    let rows: Vec<ExifRow> = if Fields::of(&fields.get_shown()).has_exif() {
        rows(st)
            .into_iter()
            .map(|(name, value)| ExifRow {
                name: name.into(),
                value: value.into(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let model = fields.get_exif();
    if !model.iter().eq(rows.iter().cloned()) {
        fields.set_exif(ModelRc::new(VecModel::from(rows)));
    }
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    let fields = app.global::<MetaFields>();
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        fields.on_picked(move |key| {
            if let Some(app) = app_weak.upgrade() {
                set(&app, &key);
                let st = state.borrow();
                show(&st, &app);
                keep(&st, |s| s.metadata_fields = Fields::of(&key).key().into());
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        fields.on_status_picked(move |key| {
            let status = (CopyrightStatus::ALL.into_iter()).find(|&s| key == status_key(Some(s)));
            if let (Some(app), Some(status)) = (app_weak.upgrade(), status) {
                meta_on_selection(&state, &app, &worker, Change::Status(status));
            }
        });
    }
}

#[cfg(test)]
mod tests;
