pub(crate) mod archive;
pub(crate) mod assets;
pub(crate) mod beside;
pub(crate) mod browser;
pub(crate) mod bursts;
pub(crate) mod by_name;
pub(crate) mod camera_match;
pub(crate) mod card_loan;
pub(crate) mod carried;
pub(crate) mod choices;
pub(crate) mod collections;
pub(crate) mod color;
pub(crate) mod corners;
pub(crate) mod crop;
pub(crate) mod cull;
pub(crate) mod curve;
pub(crate) mod delete;
pub(crate) mod deliver;
pub(crate) mod develop_wait;
pub(crate) mod drag;
pub(crate) mod edit;
pub(crate) mod edit_in;
pub(crate) mod export_menu;
pub(crate) mod export_profiles;
pub(crate) mod export_queue;
pub(crate) mod export_reveal;
pub(crate) mod fields;
pub(crate) mod film;
pub(crate) mod film_data;
pub(crate) mod filter_columns;
pub(crate) mod filter_presets;
pub(crate) mod geotag;
pub(crate) mod go_to_folder;
pub(crate) mod grid_look;
pub(crate) mod handed;
pub(crate) mod history;
pub(crate) mod import;
pub(crate) mod landscape;
pub(crate) mod lens_blur;
pub(crate) mod lightroom;
pub(crate) mod local_previews;
pub(crate) mod look_preview;
pub(crate) mod look_remove;
pub(crate) mod look_rename;
pub(crate) mod mask;
pub(crate) mod menu;
pub(crate) mod merge;
pub(crate) mod missing;
pub(crate) mod models;
pub(crate) mod move_frames;
pub(crate) mod order;
pub(crate) mod original;
pub(crate) mod painted;
pub(crate) mod parts;
pub(crate) mod parts_all;
pub(crate) mod picture;
pub(crate) mod plate;
pub(crate) mod pop_menu;
pub(crate) mod position;
pub(crate) mod prefs;
pub(crate) mod preset_list;
pub(crate) mod queue_view;
pub(crate) mod rawtherapee;
pub(crate) mod recent;
pub(crate) mod reset;
pub(crate) mod retouch;
pub(crate) mod saves;
pub(crate) mod section_reset;
pub(crate) mod shares;
pub(crate) mod side_buttons;
pub(crate) mod sizes;
pub(crate) mod sort;
pub(crate) mod stacks;
pub(crate) mod stall;
pub(crate) mod startup;
pub(crate) mod straight;
pub(crate) mod strip_bar;
pub(crate) mod strip_look;
pub(crate) mod sync;
pub(crate) mod time_drag;
pub(crate) mod time_shift;
pub(crate) mod versions;
pub(crate) mod viewport;
pub(crate) mod visited;
pub(crate) mod window_events;
pub(crate) mod words;

/// One figure of a sheet's `Tally`: a value over its name, dimmed when
/// `quiet` (none of it, or left out).
pub(crate) fn fact(value: impl ToString, label: String, quiet: bool) -> crate::Fact {
    crate::Fact {
        value: value.to_string().into(),
        label: label.into(),
        quiet,
        warn: false,
    }
}

/// A figure that is wrong when it is not nothing (frames missing):
/// dimmed at none, in the warning red otherwise.
pub(crate) fn fault(count: usize, label: String) -> crate::Fact {
    crate::Fact {
        warn: count > 0,
        ..fact(count, label, count == 0)
    }
}

/// A sheet's figures as the window takes them; none clears the row.
pub(crate) fn tally(facts: Vec<crate::Fact>) -> slint::ModelRc<crate::Fact> {
    slint::ModelRc::new(slint::VecModel::from(facts))
}

/// What marks a name within a sentence: a word joiner, which draws as
/// nothing where the sentence is shown or said plain.
const NAME_MARK: char = '\u{2060}';

/// A file's or a folder's name marked within the sentence it stands
/// in, for a `NamedLine` to set on a plate of its own in the paths'
/// face, or for [`words`] and [`path`] to take apart.
pub(crate) fn name_mark(name: impl std::fmt::Display) -> String {
    format!("{NAME_MARK}{name}{NAME_MARK}")
}

/// A path short enough for a `NamedLine`, which does not wrap: whole
/// when it fits `room` characters, else its end, where the file's name
/// is, after an ellipsis.
pub(crate) fn path_end(path: &str, room: usize) -> String {
    let count = path.chars().count();
    if count <= room {
        return path.to_string();
    }
    let kept: String = path.chars().skip(count - room.saturating_sub(1)).collect();
    format!("\u{2026}{kept}")
}

/// A sentence with the names [`name_mark`] marked in it, as the runs a
/// `NamedLine` draws: the words as they are, each name on its plate. A
/// run after the first says it keeps room before it: beside a name
/// always, the same on its either side, and between words where a
/// space stood.
pub(crate) fn runs(marked: &str) -> Vec<crate::TextRun> {
    let mut out: Vec<crate::TextRun> = Vec::new();
    let mut spaced = false;
    for (i, piece) in marked.split(NAME_MARK).enumerate() {
        let name = i % 2 == 1;
        let text = if name { piece } else { piece.trim() };
        if !text.is_empty() {
            let gap = out
                .last()
                .is_some_and(|before| before.name || name || spaced);
            out.push(crate::TextRun {
                text: text.into(),
                name,
                gap,
            });
        }
        spaced = !name && piece.ends_with(char::is_whitespace);
    }
    out
}

/// A sheet's figures as one line, each with its name where it has
/// one ("3 Frames, 12 KB"): what a test compares.
#[cfg(test)]
pub(crate) fn told(facts: &slint::ModelRc<crate::Fact>) -> String {
    use slint::Model;
    facts
        .iter()
        .map(|f| {
            if f.label.is_empty() {
                f.value.to_string()
            } else {
                format!("{} {}", f.value, f.label)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A sentence without its name marks, as it is said: what a test
/// compares.
#[cfg(test)]
pub(crate) fn unmarked(marked: impl AsRef<str>) -> String {
    marked.as_ref().replace(NAME_MARK, "")
}

/// The words of a sentence that ends in a marked path: what stands
/// before the mark.
pub(crate) fn words(marked: &str) -> String {
    marked
        .split(NAME_MARK)
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_string()
}

/// The first marked name or path of a sentence; empty with none.
pub(crate) fn path(marked: &str) -> String {
    marked
        .split(NAME_MARK)
        .nth(1)
        .unwrap_or_default()
        .to_string()
}

/// The face paths and file names are set in: the system's own fixed
/// face, which each has under a different name.
fn path_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    }
}

/// Give the window's `Names` its three readings of a marked sentence,
/// its `Lists` their two walks along a list, and the theme the face
/// paths are set in here.
pub(crate) fn wire_globals(app: &crate::App) {
    use slint::{ComponentHandle, Model};
    app.global::<crate::Theme>()
        .set_path_font(path_font().into());
    let names = app.global::<crate::Names>();
    names.on_runs(|s| slint::ModelRc::new(slint::VecModel::from(runs(&s))));
    names.on_words(|s| words(&s).into());
    names.on_path(|s| path(&s).into());
    let lists = app.global::<crate::Lists>();
    lists.on_index_of(|words, word| {
        words
            .iter()
            .position(|w| w == word)
            .map_or(-1, |i| i as i32)
    });
    lists.on_find(|words, typed| {
        // The letters typed, less the keys that are no letters.
        let typed: String = typed
            .chars()
            .filter(|c| !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(c))
            .collect::<String>()
            .to_lowercase();
        if typed.trim().is_empty() {
            return -1;
        }
        words
            .iter()
            .position(|w| w.to_lowercase().starts_with(&typed))
            .map_or(-1, |i| i as i32)
    });
}
