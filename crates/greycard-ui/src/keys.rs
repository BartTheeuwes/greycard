//! The window's keys: one table, read by the dispatcher and shown on
//! the keys sheet.
//!
//! A press reaches the window's key handler (`keys := FocusScope` in
//! greycard-slint's `ui/app.slint`), which asks [`chord`] for its name: "G",
//! "Ctrl+Shift+S", "Shift+Left", "?". The name comes back only when
//! the table binds it, so a key the table does not hold does nothing
//! however the handler is written, and the handler compares names,
//! never the event's text. What a chord does in which view (S is the
//! proof in the loupe and a stack in the grid) stays in the handler,
//! beside the properties it reads; what the user is told it does is
//! [`TABLE`]'s, and the sheet is built from that alone. A test reads
//! the handler's source and holds the two to each other: every name
//! it compares is bound here, and every chord here is compared there.
//!
//! The names are the platform's own on the sheet: Ctrl reads Cmd on a
//! Mac, where Slint calls the Command key `control`, and the Mac's
//! Backspace (marked delete) opens the delete sheet there alone.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::LazyLock;

use slint::platform::Key;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::i18n::text;
use crate::{App, BindRow, KeyRow, Shared, marked, tr};

/// A line of the sheet: the chords that do it, by [`chord`]'s names,
/// how the sheet writes them when the names alone would read badly,
/// and what they do.
pub(crate) struct Binding {
    pub(crate) chords: &'static [&'static str],
    /// The keys as the sheet shows them, with "Ctrl" for the platform
    /// to turn into "Cmd"; `None` writes each chord, comma between.
    pub(crate) shown: Option<&'static str>,
    pub(crate) does: &'static str,
    /// The name settings.json keeps a rebinding under, for a line the
    /// user may bind to another chord; `None` for one whose keys stay.
    pub(crate) action: Option<&'static str>,
    /// A pair of actions on one line, one a chord: the line's first
    /// chord is the first's default, its second the second's.
    pub(crate) pair: Option<[&'static str; 2]>,
    /// Keys the line holds as pressed, whatever an action with the
    /// same default is bound to: the brush's size on the brackets.
    pub(crate) raw: bool,
}

/// A heading of the sheet and its lines, in the order the guide's
/// Keys chapter has them.
pub(crate) struct Group {
    pub(crate) title: &'static str,
    pub(crate) lines: &'static [Binding],
}

const fn line(chords: &'static [&'static str], does: &'static str) -> Binding {
    Binding {
        chords,
        shown: None,
        does,
        action: None,
        pair: None,
        raw: false,
    }
}

/// A line the user may rebind: one chord, its default, under the name
/// `action` in settings.json. Two lines of one action (J's, one a
/// view) move together.
const fn act(
    action: &'static str,
    chord: &'static [&'static str; 1],
    does: &'static str,
) -> Binding {
    Binding {
        chords: chord,
        shown: None,
        does,
        action: Some(action),
        pair: None,
        raw: false,
    }
}

/// A line the user may rebind whose default is more than one chord:
/// the first is the action's default, the rest its alternates, which
/// work beside it while the action is unmoved and are let go of once
/// it is moved (Redo's Ctrl+Y). `shown` writes them at the default.
const fn acts(
    action: &'static str,
    chords: &'static [&'static str],
    shown: &'static str,
    does: &'static str,
) -> Binding {
    Binding {
        chords,
        shown: Some(shown),
        does,
        action: Some(action),
        pair: None,
        raw: false,
    }
}

/// A line on the keys as pressed (`Binding::raw`).
const fn raw(chords: &'static [&'static str], shown: &'static str, does: &'static str) -> Binding {
    Binding {
        chords,
        shown: Some(shown),
        does,
        action: None,
        pair: None,
        raw: true,
    }
}

/// Two actions on one line, a direction each (the turn's left and
/// right), shown as the line's `shown` while neither has moved.
const fn pair(
    actions: [&'static str; 2],
    chords: &'static [&'static str; 2],
    shown: &'static str,
    does: &'static str,
) -> Binding {
    Binding {
        chords,
        shown: Some(shown),
        does,
        action: None,
        pair: Some(actions),
        raw: false,
    }
}

const fn shown(
    chords: &'static [&'static str],
    shown: &'static str,
    does: &'static str,
) -> Binding {
    Binding {
        chords,
        shown: Some(shown),
        does,
        action: None,
        pair: None,
        raw: false,
    }
}

/// The pointer's own, which the sheet lists among the keys since a
/// Lightroom hand looks for them there: not chords, and bound by the
/// strip's and the grid's cells, the viewport's wheel, and the
/// window's own events rather than the key handler.
const POINTER: &[Binding] = &[
    shown(
        &[],
        "Ctrl+click",
        marked::tr!("Add a frame to the selection, or remove it"),
    ),
    shown(
        &[],
        "Shift+click",
        marked::tr!("Select every frame from the open one to this one (with Ctrl, added)"),
    ),
    // Alt with the wheel over the picture, and Alt with the side
    // buttons anywhere (`panel::side_buttons`), step as the arrows do.
    shown(
        &[],
        "Alt+wheel",
        // Keys sheet: Alt and the wheel, or Alt and the side buttons
        marked::tr!(
            "In the Loupe, Compare, and Develop, previous or next frame (with Shift, added)"
        ),
    ),
    shown(
        &[],
        "Alt+side buttons",
        marked::tr!(
            "In the Loupe, Compare, and Develop, previous or next frame (with Shift, added)"
        ),
    ),
];

/// Every key the window binds, grouped as the guide's Keys chapter
/// groups them.
pub(crate) const TABLE: &[Group] = &[
    Group {
        // Keys sheet: a heading
        title: marked::tr!("Moving around"),
        lines: &[
            // The Loupe's step: the grid's and the lightbox's arrows
            // move their selection by the defaults whatever is bound
            // (`LOUPE_ONLY`).
            pair(
                ["previous-frame", "next-frame"],
                &["Left", "Right"],
                "← →",
                marked::tr!("Previous or next frame"),
            ),
            // These follow the pair above (`SHIFT_FORMS`).
            shown(
                &["Shift+Left", "Shift+Right"],
                "Shift+← →",
                marked::tr!("Previous or next frame, added to the selection"),
            ),
            shown(
                &["Up", "Down", "Shift+Up", "Shift+Down"],
                "↑ ↓",
                marked::tr!("In the grid, the frame above or below (with Shift, added)"),
            ),
            // Lightroom's Compare keys, with the photo C pinned.
            line(
                &["Down"],
                marked::tr!("In Compare, swap the pinned frame with the one beside it"),
            ),
            line(
                &["Up"],
                marked::tr!(
                    "In Compare, pin the frame on the right in place of the left one, and bring in the next"
                ),
            ),
            shown(
                // With Ctrl too, as master took them.
                &[
                    "Home",
                    "End",
                    "Shift+Home",
                    "Shift+End",
                    "Ctrl+Home",
                    "Ctrl+End",
                    "Ctrl+Shift+Home",
                    "Ctrl+Shift+End",
                ],
                "Home, End",
                marked::tr!("The first or the last frame (with Shift, added)"),
            ),
            // Back and forward through the screens shown, in every
            // module (`panel::visited`). Cmd+[ and Cmd+] are not added
            // on a Mac because Ctrl+[ and Ctrl+] set the brush's
            // opacity.
            pair(
                ["visit-back", "visit-forward"],
                &["Alt+Left", "Alt+Right"],
                "Alt+← →",
                marked::tr!("Go back or forward"),
            ),
            act(
                "select-all",
                &["Ctrl+A"],
                marked::tr!("Select every frame shown"),
            ),
        ],
    },
    Group {
        // Keys sheet: a heading
        title: marked::tr!("Modules and views"),
        lines: &[
            act(
                "library",
                &["G"],
                marked::tr!("Library (the grid), and back to the Loupe as it was left"),
            ),
            act(
                "loupe",
                &["E"],
                marked::tr!("In Library, the Loupe on one frame; in Develop, the Edit tab"),
            ),
            act(
                "develop",
                &["D"],
                marked::tr!("Develop: the Loupe with the edit panel"),
            ),
            acts(
                "workspace-library",
                &["Ctrl+1", "Ctrl+Alt+1"],
                "Ctrl+1 or Ctrl+Alt+1",
                marked::tr!("Library, as it was left: the grid, the Loupe, or Compare"),
            ),
            acts(
                "workspace-develop",
                &["Ctrl+2", "Ctrl+Alt+2"],
                "Ctrl+2 or Ctrl+Alt+2",
                marked::tr!("Develop, on the open frame"),
            ),
            act(
                "info",
                &["I"],
                marked::tr!("Info: the frame's metadata, and back"),
            ),
            act("lightbox", &["L"], marked::tr!("The lightbox, and back")),
            act(
                "overlays",
                &["J"],
                marked::tr!("In the lightbox, the rating, flag, and label on the tiles, or not"),
            ),
            // The black and white's other line, as J has two: Compare
            // has no black and white.
            act(
                "black-white",
                &["V"],
                marked::tr!("In Compare, two or four frames side by side"),
            ),
            shown(
                &["Return"],
                "Enter",
                marked::tr!(
                    "Open the frame selected in the grid or the lightbox; from the Loupe, Develop"
                ),
            ),
            shown(
                // The grid's with Ctrl too, as a browser's zoom is.
                &["+", "=", "-", "_", "Ctrl++", "Ctrl+=", "Ctrl+-", "Ctrl+_"],
                "+ −",
                marked::tr!(
                    "Bigger or smaller tiles in the grid; fewer or more across the lightbox; in the Loupe, zoom in or out"
                ),
            ),
            line(
                &["Tab"],
                marked::tr!(
                    "Hide the panels, the filmstrip, the top bar, and the side strips, and bring them back (in the lightbox, the left panel)"
                ),
            ),
            act("top-bar", &["F5"], marked::tr!("Toggle top bar")),
            shown(
                &["F6", "F7", "F8"],
                "F6, F7, F8",
                marked::tr!("The filmstrip, the left panel, or the develop panel alone"),
            ),
            act("side-strips", &["F9"], marked::tr!("Toggle side strips")),
            // Not on a Mac (`NOT_MAC`).
            line(&["F11"], marked::tr!("Full screen, and back")),
            // Linux only (`LINUX_ONLY`).
            line(
                &["Ctrl+M"],
                marked::tr!("Hide the menu bar, and bring it back"),
            ),
            act("zoom-1to1", &["Space"], marked::tr!("Fit or 1:1")),
            act("zoom-3to1", &["Z"], marked::tr!("Fit or 3:1")),
            // Shift isolates the active frame in Compare (`follow_view`),
            // including the zoom keys.
            shown(
                &["Shift+Space", "Shift+Z"],
                "Shift+Space, Shift+Z",
                marked::tr!("In Compare, fit or zoom the open frame alone"),
            ),
            act(
                "mat",
                &["F"],
                marked::tr!("A mat of the canvas around the picture at Fit, or none"),
            ),
            // The canvas's shades, as MONITOR's swatches set them; the
            // grid keeps its own ground. L is the lightbox's, so the
            // round is on Shift+L; white on darktable's Ctrl+B.
            act(
                "canvas-next",
                &["Shift+L"],
                marked::tr!("The next canvas: black, the three greys, or white"),
            ),
            act(
                "canvas-white",
                &["Ctrl+B"],
                marked::tr!("A white canvas, and back to the one before"),
            ),
            act(
                "canvas-black",
                &["Ctrl+Shift+B"],
                marked::tr!("A black canvas, and back to the one before"),
            ),
            act(
                "overlays",
                &["J"],
                marked::tr!("In the Loupe, shadow and highlight clipping warnings"),
            ),
            line(
                &["Shift+I"],
                marked::tr!("Fold or unfold the frame details and scopes"),
            ),
            act(
                "peaking",
                &["Shift+J"],
                marked::tr!(
                    "In the Loupe, focus peaking: the sharpest parts painted over the picture"
                ),
            ),
            act(
                "proof",
                &["S"],
                marked::tr!("Soft proof (in the grid, a stack: below)"),
            ),
        ],
    },
    Group {
        // Keys sheet: a heading
        title: marked::tr!("Rating and sorting"),
        lines: &[
            // Keys sheet: a rating key, the stars it sets
            act("rating-1", &["1"], marked::tr!("1 star")),
            act("rating-2", &["2"], marked::tr!("2 stars")),
            act("rating-3", &["3"], marked::tr!("3 stars")),
            act("rating-4", &["4"], marked::tr!("4 stars")),
            act("rating-5", &["5"], marked::tr!("5 stars")),
            act("rating-0", &["0"], marked::tr!("No stars")),
            act("pick", &["P"], marked::tr!("Pick")),
            act("reject", &["X"], marked::tr!("Reject")),
            act("unflag", &["U"], marked::tr!("Unflag")),
            // With Shift too: a hand that holds it for the stars of
            // another application still flags. These follow the three
            // above (`SHIFT_FORMS`).
            line(
                &["Shift+P", "Shift+X", "Shift+U"],
                marked::tr!("Pick, reject, unflag"),
            ),
            act(
                "label-red",
                &["6"],
                marked::tr!("Red label (again to clear)"),
            ),
            act(
                "label-yellow",
                &["7"],
                marked::tr!("Yellow label (again to clear)"),
            ),
            act(
                "label-green",
                &["8"],
                marked::tr!("Green label (again to clear)"),
            ),
            act(
                "label-blue",
                &["9"],
                marked::tr!("Blue label (again to clear)"),
            ),
            pair(
                ["turn-left", "turn-right"],
                &["[", "]"],
                "[ ]",
                marked::tr!("Turn the frame a quarter left or right; not part of the edit"),
            ),
            act(
                "collection",
                &["B"],
                marked::tr!("Add the selected frames to a collection, or remove them"),
            ),
            act(
                "stack",
                &["Ctrl+G"],
                marked::tr!("Stack the selected frames"),
            ),
            act("unstack", &["Ctrl+Shift+G"], marked::tr!("Unstack them")),
            shown(
                &["S", "Shift+S"],
                "S, Shift+S",
                marked::tr!("In the grid, fold or unfold a stack; make the frame its top"),
            ),
            // A brace is Shift and a bracket on most boards.
            shown(
                &["{", "}"],
                "Shift+[ Shift+]",
                marked::tr!("In the grid, move the frame up or down in its stack"),
            ),
            act(
                "version",
                &["Ctrl+'"],
                marked::tr!("New version of the frame"),
            ),
            line(
                &["Delete", "Backspace"],
                marked::tr!("Delete the selected frames, after a confirmation"),
            ),
        ],
    },
    Group {
        title: marked::tr!("Editing"),
        lines: &[
            act("undo", &["Ctrl+Z"], marked::tr!("Undo")),
            acts(
                "redo",
                &["Ctrl+Shift+Z", "Ctrl+Y"],
                "Ctrl+Shift+Z or Ctrl+Y",
                marked::tr!("Redo"),
            ),
            act(
                "copy",
                &["Ctrl+C"],
                marked::tr!("Copy the open frame's settings"),
            ),
            act(
                "paste",
                &["Ctrl+V"],
                marked::tr!("Paste them onto the selected frames"),
            ),
            act(
                "sync",
                &["Ctrl+Shift+S"],
                marked::tr!("Sync the selected frames to the open one"),
            ),
            acts("crop", &["C", "R"], "C or R", marked::tr!("Crop, and Done")),
            // Crop's other line, as J has two: Library has no crop, and
            // C is Lightroom's Compare key there.
            acts(
                "crop",
                &["C", "R"],
                "C or R",
                marked::tr!(
                    "In Library, Compare with the open frame pinned; in Compare, unpin or pin it"
                ),
            ),
            acts(
                "remove",
                &["H", "Q"],
                "H or Q",
                marked::tr!("Retouch: heal, clone, and fill, and back"),
            ),
            act(
                "effects",
                &["Shift+E"],
                marked::tr!(
                    "Effects: vignette, grain, bloom, halation, diffusion, and lens blur, and back"
                ),
            ),
            act(
                "film",
                &["Shift+F"],
                marked::tr!("Film: the negative and the paper it is printed on, and back"),
            ),
            act(
                "white-balance",
                &["W"],
                marked::tr!("White balance from a neutral patch: the pipette"),
            ),
            act(
                "masks-panel",
                &["M"],
                marked::tr!("Show or hide the Masks tab"),
            ),
            act(
                "radial-mask",
                &["Shift+M"],
                marked::tr!("New mask with a Radial, placed by the next drag"),
            ),
            line(
                &["Delete", "Backspace"],
                marked::tr!("On the Masks tab, remove the selected shape or mask"),
            ),
            act(
                "invert-mask",
                &["Ctrl+I"],
                marked::tr!("On the Masks tab, invert the selected shape or mask"),
            ),
            // The brush in hand's, as its sliders: the brackets size
            // Lightroom's brush, and Shift and one feather it. The
            // size is the brackets themselves with a brush or a patch
            // in hand, wherever the turn is bound (`BRUSH`).
            raw(
                &["[", "]"],
                "[ ]",
                marked::tr!("Brush size, smaller and bigger"),
            ),
            shown(
                &["{", "}"],
                "Shift+[ Shift+]",
                marked::tr!("Brush feather, less and more"),
            ),
            shown(
                &["Ctrl+[", "Ctrl+]"],
                "Ctrl+[ Ctrl+]",
                marked::tr!("Brush opacity, less and more"),
            ),
            // Lightroom's key for the black and white.
            act(
                "black-white",
                &["V"],
                marked::tr!("In Develop, black and white on and off"),
            ),
            act("show-mask", &["O"], marked::tr!("Show the mask")),
            // O's other line, as J has two: crop mode is the Crop
            // tab's, where no mask is shown. Lightroom's crop keys.
            act(
                "show-mask",
                &["O"],
                // Keys sheet: O in crop mode, the next composition guide
                marked::tr!("In the crop, the next guide over it"),
            ),
            act(
                "crop-guide-turn",
                &["Shift+O"],
                // Keys sheet: Shift+O in crop mode
                marked::tr!("In the crop, turn the golden spiral or the triangles"),
            ),
            act(
                "original",
                &["\\"],
                marked::tr!("Show the frame as it was, and back"),
            ),
            // Backslash's other line, as J has two: Compare shows no
            // Original.
            act(
                "original",
                &["\\"],
                marked::tr!("In Compare, open the pinned frame or the one beside it"),
            ),
            act(
                "before-after",
                &["Y"],
                marked::tr!("Show the original beside the edit, and back"),
            ),
            act(
                "before-after-layout",
                &["Shift+Y"],
                marked::tr!("Side by side or split"),
            ),
        ],
    },
    // A focused slider's own (`EditSlider` in greycard-slint's
    // `ui/kit/slider.slint`), not the handler's: no chords, and the
    // window has these keys back once no slider has the focus.
    Group {
        // Keys sheet: a heading
        title: marked::tr!("Sliders"),
        lines: &[
            shown(
                &[],
                "↑ ↓ ← →, + −",
                marked::tr!(
                    "Nudge the focused slider, or its typed value with ↑ ↓; Shift on an arrow for more, Ctrl on the slider for less, and Shift on a drag for finer"
                ),
            ),
            shown(
                &[],
                "Alt+drag",
                // Keys sheet: Alt held on a tone slider, Dehaze, or the histogram
                marked::tr!("On a tone slider, Dehaze, or the histogram, show what clips"),
            ),
            shown(&[], ", .", marked::tr!("The previous or the next slider")),
            shown(
                &[],
                "Tab, Shift+Tab",
                marked::tr!("In a slider's typed value, the next or the previous one"),
            ),
        ],
    },
    Group {
        // Keys sheet: a heading
        title: marked::tr!("Files, menus, and help"),
        lines: &[
            shown(
                &["Ctrl+F", "/"],
                "Ctrl+F or /",
                marked::tr!("Filter the folder by rating, flag, label, name, or keyword"),
            ),
            act("open", &["Ctrl+O"], marked::tr!("Open a folder")),
            act(
                "import",
                &["Ctrl+Shift+I"],
                marked::tr!("Import from a card"),
            ),
            act("export", &["Ctrl+Shift+E"], marked::tr!("Export")),
            act(
                "export-again",
                &["Ctrl+E"],
                marked::tr!("Export with the last settings"),
            ),
            act("settings", &["Ctrl+,"], marked::tr!("Settings")),
            act("keys", &["?"], marked::tr!("The list of keys")),
            // Not on a Mac (`NOT_MAC`).
            line(&["Ctrl+Q"], marked::tr!("Quit")),
            line(
                &["Esc"],
                marked::tr!(
                    "Close a menu, put a tool down, leave the crop, let go of a selection, or go back to one frame"
                ),
            ),
        ],
    },
];

/// The chords bound on one platform only: the Mac's delete key is
/// Backspace, and elsewhere Backspace is nobody's.
const MAC_ONLY: &[&str] = &["Backspace"];

/// The chords bound everywhere but a Mac: F11, where its green button
/// takes the window full screen and F11 shows the desktop, and Ctrl+Q,
/// which Slint reads from Cmd+Q, the system's quit there. A line of
/// these alone is not on a Mac's sheet.
const NOT_MAC: &[&str] = &["F11", "Ctrl+Q"];

/// Chords bound only where Slint draws the menu bar in the window (Linux).
/// On macOS and Windows the OS owns the menu bar, and Cmd+M minimizes on macOS.
const LINUX_ONLY: &[&str] = &["Ctrl+M"];

/// Whether a chord is bound on this platform.
fn here(chord: &str, mac: bool) -> bool {
    if LINUX_ONLY.contains(&chord) && (mac || !crate::window_fit::menu_bar::DRAWN) {
        return false;
    }
    if mac {
        !NOT_MAC.contains(&chord)
    } else {
        !MAC_ONLY.contains(&chord)
    }
}

/// Whether a line is on this platform's sheet: a line of keys bound
/// elsewhere alone is not.
fn shown_here(b: &Binding, mac: bool) -> bool {
    b.chords.is_empty() || b.chords.iter().any(|c| here(c, mac))
}

/// Whether `name` is a chord the table holds on this platform, by
/// the defaults.
fn bound(name: &str, mac: bool) -> bool {
    here(name, mac)
        && TABLE
            .iter()
            .flat_map(|g| g.lines)
            .any(|b| b.chords.contains(&name))
}

/// A line the user may rebind, once however many lines it has: its
/// name in settings.json, its default chord, which is also the name
/// the window's key handler compares it by, what its lines do, and
/// the group of its first line.
#[derive(Debug)]
pub(crate) struct Action {
    pub(crate) id: &'static str,
    pub(crate) default: &'static str,
    /// The chords that do it too while it is unmoved, and are free
    /// once it is moved ([`acts`]).
    pub(crate) alternates: &'static [&'static str],
    pub(crate) does: Vec<&'static str>,
    pub(crate) group: usize,
    /// The second of a pair's actions, on the first: the two are one
    /// row of the Settings sheet.
    pub(crate) second: Option<&'static str>,
    /// Whether it is a pair's second, whose row is its first's.
    pub(crate) paired: bool,
}

/// A line's actions, each with its default chord.
fn actions_of(b: &Binding) -> Vec<(&'static str, &'static str)> {
    match (b.action, b.pair) {
        (Some(id), _) => vec![(id, b.chords[0])],
        (None, Some([one, two])) => vec![(one, b.chords[0]), (two, b.chords[1])],
        (None, None) => Vec::new(),
    }
}

static ACTIONS: LazyLock<Vec<Action>> = LazyLock::new(|| {
    let mut out: Vec<Action> = Vec::new();
    for (group, g) in TABLE.iter().enumerate() {
        for b in g.lines {
            for (i, (id, default)) in actions_of(b).into_iter().enumerate() {
                match out.iter_mut().find(|a| a.id == id) {
                    Some(a) => a.does.push(b.does),
                    None => out.push(Action {
                        id,
                        default,
                        // An action's line's chords after its default.
                        alternates: if b.action.is_some() {
                            &b.chords[1..]
                        } else {
                            &[]
                        },
                        does: vec![b.does],
                        group,
                        second: b.pair.filter(|_| i == 0).map(|p| p[1]),
                        paired: i == 1,
                    }),
                }
            }
        }
    }
    out
});

/// The actions the Loupe alone goes by: in the grid and the lightbox
/// the arrows move the selection by their defaults, whatever is
/// bound here.
const LOUPE_ONLY: &[&str] = &["previous-frame", "next-frame"];

/// The fixed chords that follow an action as its Shift form: the
/// step's Shift adds to the selection, on whatever key steps, and a
/// flag's still flags.
const SHIFT_FORMS: &[(&str, &str)] = &[
    ("Shift+Left", "previous-frame"),
    ("Shift+Right", "next-frame"),
    ("Shift+P", "pick"),
    ("Shift+X", "reject"),
    ("Shift+U", "unflag"),
];

/// The chord with Shift on it, `None` for none bound, a chord that
/// holds Shift already, or a key that carries its own.
fn shift_form(chord: &str) -> Option<String> {
    if chord.is_empty() || chord.contains("Shift+") {
        return None;
    }
    parse(&format!("Shift+{chord}"))
}

/// The brackets as pressed with a brush or a patch in hand, and the
/// names the handler reads them by: apart from the turn's `[` and
/// `]`, so the turn's binding never moves the sizing.
const BRUSH: &[(&str, &str)] = &[("[", "Brush["), ("]", "Brush]")];

/// Where a press lands: whether the Loupe has the keys (not the grid
/// or the lightbox, which step by the arrows' defaults), and whether
/// a brush or a repair's patch is in hand in Develop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct View {
    pub(crate) loupe: bool,
    pub(crate) brush: bool,
}

const LOUPE: View = View {
    loupe: true,
    brush: false,
};

/// A line's own keys in the window's words: two chords either of
/// which does it joined by "or", the chords as they are; a click's
/// chord, a drag's, the wheel's, or the side buttons' with the word
/// after it; the rest translated as one.
fn shown_words(s: &str) -> String {
    if let Some((a, b)) = s.split_once(" or ") {
        // Keys sheet: two keys that do the same
        return tr!("{} or {}", a, b);
    }
    match s.rsplit_once('+') {
        // The pointer's word, after its chord: "Ctrl+click".
        Some((mods, "click")) => format!("{mods}+{}", tr!("click")),
        // A drag's word, after its chord: "Alt+drag".
        Some((mods, "drag")) => format!("{mods}+{}", tr!("drag")),
        // The mouse wheel's word, after its chord: "Alt+wheel".
        Some((mods, "wheel")) => format!("{mods}+{}", tr!("wheel")),
        // A mouse's back and forward buttons, after a chord.
        Some((mods, "side buttons")) => format!("{mods}+{}", tr!("side buttons")),
        _ => text(s),
    }
}

/// The rebindable actions, in the table's order.
pub(crate) fn actions() -> &'static [Action] {
    &ACTIONS
}

/// Whether `chord` is an action's default, or an alternate of one: it
/// then reaches the handler only by that action, wherever the action
/// is bound now.
fn is_default(chord: &str) -> bool {
    actions()
        .iter()
        .any(|a| a.default == chord || a.alternates.contains(&chord))
}

/// What an action's lines say it does, in one, in the window's words.
fn does_of(a: &Action) -> String {
    let mut out = String::new();
    for (i, d) in a.does.iter().enumerate() {
        let d = text(d);
        if i == 0 {
            out.push_str(&d);
            continue;
        }
        out.push_str("; ");
        let mut chars = d.chars();
        if let Some(c) = chars.next() {
            out.extend(c.to_lowercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// The bindings in force: the actions moved off their defaults, each
/// with its chord. Empty is the table as shipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Keymap {
    moved: BTreeMap<&'static str, String>,
}

impl Keymap {
    /// The chord `a` is bound to, empty for none.
    pub(crate) fn chord_of(&self, a: &Action) -> &str {
        self.moved.get(a.id).map_or(a.default, String::as_str)
    }

    /// Every chord that does `a` now: its default and alternates while
    /// it is unmoved, the one it was moved to, or none.
    fn chords(&self, a: &Action) -> Vec<&str> {
        match self.moved.get(a.id) {
            Some(c) if c.is_empty() => Vec::new(),
            Some(c) => vec![c.as_str()],
            None => std::iter::once(a.default)
                .chain(a.alternates.iter().copied())
                .collect(),
        }
    }

    /// Whether `chord` does `a` now.
    fn holds(&self, a: &Action, chord: &str) -> bool {
        self.chords(a).contains(&chord)
    }

    fn chord_of_id(&self, id: &str) -> &str {
        actions()
            .iter()
            .find(|a| a.id == id)
            .map_or("", |a| self.chord_of(a))
    }

    /// Bind action `id` to no key; false for an unknown action.
    pub(crate) fn clear(&mut self, id: &str) -> bool {
        let Some(a) = actions().iter().find(|a| a.id == id) else {
            return false;
        };
        self.moved.insert(a.id, String::new());
        true
    }

    /// The bindings a view goes by: outside the Loupe its own actions
    /// are at their defaults.
    fn in_view(&self, loupe: bool) -> std::borrow::Cow<'_, Self> {
        if loupe || !LOUPE_ONLY.iter().any(|id| self.moved.contains_key(id)) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut map = self.clone();
        for id in LOUPE_ONLY {
            map.moved.remove(id);
        }
        std::borrow::Cow::Owned(map)
    }

    /// Bind action `id` to `chord`, a chord's name as [`parse`] gives
    /// it; false, and nothing changed, for an unknown action or a
    /// chord nothing can press. Bound to its default, it is unmoved,
    /// its alternates with it; bound to any other, an alternate among
    /// them, that chord alone does it.
    pub(crate) fn set(&mut self, id: &str, chord: &str) -> bool {
        let Some(a) = actions().iter().find(|a| a.id == id) else {
            return false;
        };
        if !bindable(chord) {
            return false;
        }
        if chord == a.default {
            self.moved.remove(a.id);
        } else {
            self.moved.insert(a.id, chord.to_string());
        }
        true
    }

    pub(crate) fn reset(&mut self) {
        self.moved.clear();
    }

    /// From settings.json's `keys`: each action to its chord, parsed,
    /// or to none for an empty one; a name that is no action or a
    /// chord that does not parse is logged and left at its default.
    pub(crate) fn from_saved(saved: &BTreeMap<String, String>) -> Self {
        let mut map = Self::default();
        for (id, text) in saved {
            let id = renamed(id);
            let taken = if text.trim().is_empty() {
                map.clear(id)
            } else {
                parse(text).is_some_and(|c| map.set(id, &c))
            };
            if !taken {
                tracing::warn!(
                    "keys: settings.json binds {id:?} to {text:?}, not an action and a chord; left as it was"
                );
            }
        }
        map
    }

    /// What settings.json keeps: the moved bindings alone.
    pub(crate) fn saved(&self) -> BTreeMap<String, String> {
        self.moved
            .iter()
            .map(|(id, c)| (id.to_string(), c.clone()))
            .collect()
    }

    /// What the handler reads for a press named `name` in `view`: a
    /// bracket's brush name with a brush in hand; the default of the
    /// action bound to it, one moved onto it before one holding it by
    /// default and else the first in the table when two are; an
    /// action's Shift form for that chord with Shift; the name itself
    /// when it is one of the table's fixed chords; empty when nothing
    /// has it.
    fn resolve(&self, name: &str, mac: bool, view: View) -> String {
        if name.is_empty() {
            return String::new();
        }
        if view.brush
            && let Some((_, n)) = BRUSH.iter().find(|(k, _)| *k == name)
        {
            return n.to_string();
        }
        let map = self.in_view(view.loupe);
        // The Shift form on `name`, a moved action's before another's.
        let form = SHIFT_FORMS
            .iter()
            .filter(|(_, id)| shift_form(map.chord_of_id(id)).as_deref() == Some(name))
            .min_by_key(|(_, id)| !map.moved.contains_key(id));
        // Outside the Loupe the step is the selection's, on its
        // defaults: its Shift form comes before an action there.
        if !view.loupe
            && let Some((form, id)) = form
            && LOUPE_ONLY.contains(id)
        {
            return form.to_string();
        }
        let form = form.map(|(form, id)| (form.to_string(), map.moved.contains_key(id)));
        // A chord the user put an action on, or a moved one's Shift
        // form, before one an action holds by default; the table's
        // order between two of a kind.
        let holder = |moved: bool| {
            actions()
                .iter()
                .find(|a| map.moved.contains_key(a.id) == moved && map.holds(a, name))
        };
        if let Some(a) = holder(true) {
            return a.default.to_string();
        }
        if let Some((form, true)) = &form {
            return form.clone();
        }
        if let Some(a) = holder(false) {
            return a.default.to_string();
        }
        if let Some((form, _)) = form {
            return form;
        }
        let follows = SHIFT_FORMS.iter().any(|(form, _)| *form == name);
        if !is_default(name) && !follows && bound(name, mac) {
            name.to_string()
        } else {
            String::new()
        }
    }

    /// A chord of the table as bound now: an action's default as
    /// its action is, an alternate as itself while its action is
    /// unmoved and gone (`None`) once it is moved, a Shift form as its
    /// action's chord with Shift, any other as itself; empty for none.
    fn now(&self, chord: &'static str) -> Option<String> {
        if let Some(a) = actions().iter().find(|a| a.default == chord) {
            return Some(self.chord_of(a).to_string());
        }
        if let Some(a) = actions().iter().find(|a| a.alternates.contains(&chord)) {
            return (!self.moved.contains_key(a.id)).then(|| chord.to_string());
        }
        Some(match SHIFT_FORMS.iter().find(|(form, _)| *form == chord) {
            Some((_, id)) => shift_form(self.chord_of_id(id)).unwrap_or_default(),
            None => chord.to_string(),
        })
    }

    /// Each action whose chord something else has too, with what the
    /// others do: another action's first line, or a fixed line the
    /// action takes the chord from.
    pub(crate) fn conflicts(&self, mac: bool) -> Vec<(&'static Action, Vec<&'static str>)> {
        // The actions on `chord` but `a`, and the fixed lines on it
        // that `a` would take it from.
        let on = |a: &Action, chord: &str, others: &mut Vec<&'static str>| {
            for b in actions() {
                if b.id != a.id && self.holds(b, chord) {
                    others.push(b.does[0]);
                }
            }
            for b in TABLE.iter().flat_map(|g| g.lines) {
                // The Shift forms' lines are their actions', below.
                let forms = b
                    .chords
                    .iter()
                    .any(|c| SHIFT_FORMS.iter().any(|(f, _)| f == c));
                if b.action.is_some() || b.pair.is_some() || forms {
                    continue;
                }
                if !b.chords.contains(&chord) {
                    continue;
                }
                // A raw line holds its keys whatever is bound, but an
                // action whose default is one of them (the turn) shares
                // them by design, wherever it is moved among them.
                let taken = if b.raw {
                    !b.chords.contains(&a.default)
                } else {
                    !is_default(chord) && bound(chord, mac)
                };
                if taken {
                    others.push(b.does);
                }
            }
            // An action's Shift form on the chord.
            for (form, id) in SHIFT_FORMS {
                if *id != a.id && shift_form(self.chord_of_id(id)).as_deref() == Some(chord) {
                    others.extend(
                        TABLE
                            .iter()
                            .flat_map(|g| g.lines)
                            .filter(|b| b.chords.contains(form))
                            .map(|b| b.does),
                    );
                }
            }
        };
        let mut out = Vec::new();
        for a in actions() {
            // Each chord that does it, alternates too; two actions on
            // no key share nothing.
            let mut others = Vec::new();
            for c in self.chords(a) {
                on(a, c, &mut others);
                // An action's own Shift form takes its chord too.
                if SHIFT_FORMS.iter().any(|(_, id)| *id == a.id)
                    && let Some(f) = shift_form(c)
                {
                    on(a, &f, &mut others);
                }
            }
            let mut seen = Vec::new();
            others.retain(|o| {
                let fresh = !seen.contains(o);
                seen.push(*o);
                fresh
            });
            if !others.is_empty() {
                out.push((a, others));
            }
        }
        out
    }
}

thread_local! {
    /// The bindings the window's keys go by: the one place a press
    /// is looked up. The defaults at each window's install, then
    /// settings.json's as the start reads them.
    static KEYMAP: RefCell<Keymap> = RefCell::new(Keymap::default());
}

/// One action moved to `chord`, for another module's tests.
#[cfg(test)]
pub(crate) fn set_for_tests(id: &str, chord: &str) {
    assert!(KEYMAP.with(|m| m.borrow_mut().set(id, chord)));
}

/// The defaults back, after [`set_for_tests`].
#[cfg(test)]
pub(crate) fn reset_for_tests() {
    KEYMAP.with(|m| m.borrow_mut().reset());
}

fn with_map<R>(f: impl FnOnce(&Keymap) -> R) -> R {
    KEYMAP.with(|m| f(&m.borrow()))
}

/// The keys Slint names by a private character, by the name a chord
/// gives them.
fn named_keys() -> [(Key, &'static str); 26] {
    [
        (Key::Escape, "Esc"),
        (Key::Return, "Return"),
        (Key::Tab, "Tab"),
        (Key::Delete, "Delete"),
        (Key::Backspace, "Backspace"),
        (Key::LeftArrow, "Left"),
        (Key::RightArrow, "Right"),
        (Key::UpArrow, "Up"),
        (Key::DownArrow, "Down"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::Insert, "Insert"),
        (Key::F1, "F1"),
        (Key::F2, "F2"),
        (Key::F3, "F3"),
        (Key::F4, "F4"),
        (Key::F5, "F5"),
        (Key::F6, "F6"),
        (Key::F7, "F7"),
        (Key::F8, "F8"),
        (Key::F9, "F9"),
        (Key::F10, "F10"),
        (Key::F11, "F11"),
        (Key::F12, "F12"),
    ]
}

/// Slint's private characters for its named keys, which a chord
/// names only through [`named_keys`].
fn private(c: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// A search field's `text` after `key`, typed while a button beside it
/// has the keys (a sheet's, reached by Tab): any text but Space, which
/// presses the button, with Backspace taking off the last character;
/// a named key (Return, Tab, the arrows, F1) leaves it as it was.
pub(crate) fn typed_into(text: &str, key: &str) -> String {
    if key == SharedString::from(Key::Backspace).as_str() {
        let mut out = text.to_string();
        out.pop();
        return out;
    }
    let is_text =
        !key.is_empty() && key != " " && key.chars().all(|c| !c.is_control() && !private(c));
    if is_text {
        format!("{text}{key}")
    } else {
        text.to_string()
    }
}

/// A key's name, and whether a chord says Shift on it: a named key, a
/// space, or a letter does; any other character carries its Shift
/// already.
fn key_of(text: &str) -> Option<(String, bool)> {
    if let Some((_, n)) = named_keys()
        .into_iter()
        .find(|(k, _)| SharedString::from(*k).as_str() == text)
    {
        return Some((n.to_string(), true));
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(' '), None) => Some(("Space".to_string(), true)),
        (Some(c), None) if c.is_ascii_alphabetic() => {
            Some((c.to_ascii_uppercase().to_string(), true))
        }
        (Some(c), None) if !c.is_control() && !private(c) => Some((c.to_string(), false)),
        _ => None,
    }
}

/// A chord's name from its parts: the key after whichever of Ctrl,
/// Alt, Meta and Shift are held, in that order, Shift only where the
/// key says it. Escape is "Esc" whatever is held.
fn compose(key: &str, says_shift: bool, ctrl: bool, shift: bool, alt: bool, meta: bool) -> String {
    if key == "Esc" {
        return "Esc".to_string();
    }
    let mut out = String::new();
    for (held, word) in [
        (ctrl, "Ctrl+"),
        (alt, "Alt+"),
        (meta, "Meta+"),
        (shift && says_shift, "Shift+"),
    ] {
        if held {
            out.push_str(word);
        }
    }
    out.push_str(key);
    out
}

/// The name of a press: the key, after whichever of Ctrl, Alt, Meta
/// and Shift are held, in that order. A letter is upper case and says
/// its Shift, so Caps Lock is no Shift; any other character carries
/// its Shift already (a "?" is Shift and "/", a "+" Shift and "=" on
/// most boards) and does not say it again. Escape is "Esc" whatever is
/// held: it closes a sheet or puts a tool down with a hand still on a
/// modifier. Pure: the name whether or not anything binds it, empty
/// for a modifier alone or a key no chord names.
pub(crate) fn name(text: &str, ctrl: bool, shift: bool, alt: bool, meta: bool) -> String {
    match key_of(text) {
        Some((key, says_shift)) => compose(&key, says_shift, ctrl, shift, alt, meta),
        None => String::new(),
    }
}

/// A chord's name from text as settings.json or the sheet writes it:
/// the modifiers in any order and case, Cmd for Ctrl, the key by its
/// name or by the sheet's arrow; `None` for text no press is named by.
pub(crate) fn parse(text: &str) -> Option<String> {
    let (mut ctrl, mut shift, mut alt, mut meta) = (false, false, false, false);
    let mut rest = text.trim();
    while let Some((word, after)) = rest.split_once('+') {
        // "+" alone, or as the key after a modifier ("Ctrl++").
        if word.is_empty() || after.is_empty() {
            break;
        }
        match word.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" => ctrl = true,
            "alt" | "option" => alt = true,
            "meta" | "super" => meta = true,
            "shift" => shift = true,
            _ => return None,
        }
        rest = after;
    }
    let (key, says_shift) = match rest.to_ascii_lowercase().as_str() {
        "escape" => ("Esc".to_string(), true),
        "enter" => ("Return".to_string(), true),
        "space" => ("Space".to_string(), true),
        "←" => ("Left".to_string(), true),
        "→" => ("Right".to_string(), true),
        "↑" => ("Up".to_string(), true),
        "↓" => ("Down".to_string(), true),
        "⌫" => ("Backspace".to_string(), true),
        _ => match named_keys()
            .into_iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(rest))
        {
            Some((_, n)) => (n.to_string(), true),
            None => key_of(rest)?,
        },
    };
    // Shift on a key that carries it: no press is named so.
    if shift && !says_shift {
        return None;
    }
    Some(compose(&key, says_shift, ctrl, shift, alt, meta))
}

/// Whether an action can be bound to `chord`: a name a press has,
/// and not Escape, which closes and cancels whatever else is bound.
fn bindable(chord: &str) -> bool {
    chord != "Esc" && parse(chord).as_deref() == Some(chord)
}

/// What the window's key handler reads: the press by the name the
/// handler compares, by the bindings in force, empty when nothing
/// has it. A rebound action's press reads as the action's default.
/// `view` is where the press lands ([`View`]).
pub(crate) fn chord(
    text: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
    meta: bool,
    view: View,
) -> String {
    chord_on(
        text,
        ctrl,
        shift,
        alt,
        meta,
        cfg!(target_os = "macos"),
        view,
    )
}

fn chord_on(
    text: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
    meta: bool,
    mac: bool,
    view: View,
) -> String {
    let n = name(text, ctrl, shift, alt, meta);
    with_map(|m| m.resolve(&n, mac, view))
}

/// A chord as the sheet writes it on this platform; "None" for none.
fn said(chord: &str, mac: bool) -> String {
    if chord.is_empty() {
        // What the sheets write for an action bound to no key.
        return tr!("key binding" => "None");
    }
    // The key is after the last "+", unless "+" is the key.
    let (mods, key) = match chord.strip_suffix("++") {
        Some(m) => (&chord[..m.len() + 1], "+"),
        None => match chord.rsplit_once('+') {
            Some((m, k)) if !k.is_empty() => (&chord[..m.len() + 1], k),
            _ => ("", chord),
        },
    };
    let key = match key {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "Return" => "Enter",
        "Backspace" => "⌫",
        other => other,
    };
    platform(&format!("{mods}{key}"), mac)
}

/// Ctrl as the platform names it.
pub(crate) fn platform(text: &str, mac: bool) -> String {
    if mac {
        text.replace("Ctrl+", "Cmd+")
    } else {
        text.to_string()
    }
}

/// A line's keys as the sheet writes them, as bound now: a line with
/// a chord moved is written chord by chord.
fn keys_of(b: &Binding, map: &Keymap, mac: bool) -> String {
    let moved = !b.raw && b.chords.iter().any(|c| map.now(c).as_deref() != Some(*c));
    match b.shown {
        Some(s) if !moved => {
            let s = platform(&shown_words(s), mac);
            // The Mac's own delete beside Delete.
            if mac && b.chords.contains(&"Backspace") {
                format!("{s}, ⌫")
            } else {
                s
            }
        }
        _ => b
            .chords
            .iter()
            .filter(|c| here(c, mac))
            .filter_map(|c| map.now(c))
            .map(|c| said(&c, mac))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// The sheet's rows for a search, by the bindings in force.
pub(crate) fn rows(query: &str, mac: bool) -> Vec<KeyRow> {
    with_map(|m| rows_in(m, query, mac))
}

/// The sheet's rows for a search: each group's heading over its
/// lines, a line kept when its keys or its words hold `query` (case
/// aside), a group kept when a line of it is or its title holds it.
/// The pointer's lines go under the first group. An empty query keeps
/// everything.
fn rows_in(map: &Keymap, query: &str, mac: bool) -> Vec<KeyRow> {
    let q = query.trim().to_lowercase();
    let holds = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    let mut out = Vec::new();
    for (i, g) in TABLE.iter().enumerate() {
        let title = text(g.title);
        let whole = !q.is_empty() && holds(&title);
        let pointer = if i == 0 { POINTER } else { &[] };
        let lines: Vec<KeyRow> = g
            .lines
            .iter()
            .filter(|b| shown_here(b, mac))
            .map(|b| (keys_of(b, map, mac), platform(&text(b.does), mac)))
            .chain(pointer.iter().map(|b| {
                (
                    platform(&shown_words(b.shown.unwrap_or_default()), mac),
                    text(b.does),
                )
            }))
            .filter(|(keys, does)| whole || holds(keys) || holds(does))
            .map(|(keys, does)| KeyRow {
                heading: false,
                keys: keys.into(),
                does: does.into(),
            })
            .collect();
        if lines.is_empty() {
            continue;
        }
        out.push(KeyRow {
            heading: true,
            keys: title.into(),
            does: SharedString::new(),
        });
        out.extend(lines);
    }
    out
}

/// The Settings sheet's Keys rows: each group's heading over its
/// actions, each with its chord as bound ("None" for none), what it
/// does, and what else has its chord ("Also: ..."), empty when nothing
/// does. A pair is one row, its second action's chord beside the
/// first's.
pub(crate) fn binding_rows(map: &Keymap, mac: bool) -> Vec<BindRow> {
    let conflicts = map.conflicts(mac);
    let also_of = |id: &str| {
        conflicts
            .iter()
            .find(|(c, _)| c.id == id)
            .map(|(_, others)| others.clone())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for (group, g) in TABLE.iter().enumerate() {
        let mut mine = actions()
            .iter()
            .filter(|a| a.group == group && !a.paired)
            .peekable();
        if mine.peek().is_none() {
            continue;
        }
        out.push(BindRow {
            heading: true,
            does: text(g.title).into(),
            ..Default::default()
        });
        for a in mine {
            let mut others = also_of(a.id);
            let (id2, keys2) = match a.second {
                Some(id) => {
                    for o in also_of(id) {
                        if !others.contains(&o) {
                            others.push(o);
                        }
                    }
                    (id, said(map.chord_of_id(id), mac))
                }
                None => ("", String::new()),
            };
            // The row's own partner on the chord: red, and no words,
            // which would be the row's own.
            let warn = !others.is_empty();
            others.retain(|o| a.second.is_none() || *o != a.does[0]);
            let also = if others.is_empty() {
                String::new()
            } else {
                let others: Vec<String> = others.iter().map(|o| text(o)).collect();
                // Keys sheet: a second key for the same action
                platform(&tr!("Also: {}", others.join("; ")), mac)
            };
            // Every chord that does it, as the keys sheet joins two:
            // an unmoved action's alternates beside its default.
            let chords = map.chords(a);
            let keys = match chords.split_first() {
                Some((first, rest)) => rest.iter().fold(said(first, mac), |out, c| {
                    // Keys sheet: two keys that do the same
                    tr!("{} or {}", out, said(c, mac))
                }),
                None => said("", mac),
            };
            out.push(BindRow {
                heading: false,
                id: a.id.into(),
                keys: keys.into(),
                wide: chords.len() > 1,
                id2: id2.into(),
                keys2: keys2.into(),
                does: platform(&does_of(a), mac).into(),
                also: also.into(),
                warn,
            });
        }
    }
    out
}

/// The guide, at the version this build is: the Keys chapter and the
/// rest, as the release it came from has them.
pub(crate) fn guide_url() -> String {
    format!(
        "{}/blob/v{}/docs/user-guide.md",
        env!("CARGO_PKG_REPOSITORY"),
        env!("CARGO_PKG_VERSION")
    )
}

/// Put the sheet's rows up for `query`.
fn show(app: &App, query: &str) {
    let rows = rows(query, cfg!(target_os = "macos"));
    app.set_keys_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
}

/// Put the Settings sheet's Keys rows up, as bound now.
fn show_bindings(app: &App) {
    let mac = cfg!(target_os = "macos");
    let rows = with_map(|m| binding_rows(m, mac));
    app.set_key_bindings(ModelRc::from(Rc::new(VecModel::from(rows))));
    let key = |id: &str| match bound_now(id) {
        k if k.is_empty() => String::new(),
        k => platform(&k, mac),
    };
    app.set_visit_back_key(key("visit-back").into());
    app.set_visit_forward_key(key("visit-forward").into());
}

/// Each conflict, to the log.
fn log_conflicts(map: &Keymap) {
    for (a, others) in map.conflicts(cfg!(target_os = "macos")) {
        tracing::warn!(
            "keys: {} is {} and also {}",
            map.chord_of(a),
            a.id,
            others.join("; ")
        );
    }
}

/// Legacy action ids from older settings files mapped to their current ids.
/// If both exist in settings, the current id takes precedence.
const RENAMED: &[(&str, &str)] = &[("linear-mask", "masks-panel")];

/// Resolve a potentially legacy action id to its current id in `TABLE`.
fn renamed(id: &str) -> &str {
    RENAMED
        .iter()
        .find(|(old, _)| *old == id)
        .map_or(id, |(_, new)| *new)
}

/// The bindings settings.json keeps, put in force and on both sheets.
pub(crate) fn load(app: &App, saved: &BTreeMap<String, String>) {
    let map = Keymap::from_saved(saved);
    if !map.moved.is_empty() {
        tracing::info!("keys: {:?} rebound in settings.json", map.saved());
    }
    log_conflicts(&map);
    KEYMAP.with(|m| *m.borrow_mut() = map);
    show(app, "");
    show_bindings(app);
    crate::sidebars::show(app);
    crate::panel::mask::show_invert_key(app);
    app.set_keys_rev(app.get_keys_rev() + 1);
}

/// Return the Slint shortcut for the action whose default chord is `default`.
///
/// Only modifier chords (`Ctrl`/`Cmd`, `Alt`, `Meta`) plus bare `Tab` and
/// function keys (`F1`–`F24`) are returned. Other bare single keys stay in
/// the window key handler. Returns empty when `live` is false (e.g., while a
/// text field or shortcut recorder has focus), when the action is unbound,
/// when the window would read the chord as something else, or when Windows'
/// menu would refuse it on the active keyboard layout ([`layout`]).
pub(crate) fn menu_keys(default: &str, live: bool) -> slint::Keys {
    menu_keys_on(default, live, cfg!(target_os = "macos"))
}

/// [`menu_keys`] on a Mac or not: a chord bound everywhere but a Mac
/// (F11) gives none there, so the menu never shows a key that does
/// nothing. Nor does a bare key (Tab, F7): the Mac's menu takes it
/// ahead of the window, which then never hears that it is held, so
/// each repeat would run the item again. The window's key handler
/// does it there, once.
fn menu_keys_on(default: &str, live: bool, mac: bool) -> slint::Keys {
    menu_keys_but(default, live, mac, layout::refuses)
}

/// [`menu_keys_on`], with `refuses` saying which shortcuts the menu does
/// not take.
fn menu_keys_but(
    default: &str,
    live: bool,
    mac: bool,
    refuses: impl Fn(&slint::Keys) -> bool,
) -> slint::Keys {
    if !live {
        return slint::Keys::default();
    }
    let now = with_map(|m| {
        let chord = actions()
            .iter()
            .find(|a| a.default == default)
            .map_or(default, |a| m.chord_of(a));
        // The menu hears a chord before the window does, so an item
        // gives up one the window would read as another's.
        let read = m.resolve(chord, mac, LOUPE);
        (read.is_empty() || read == default).then(|| chord.to_string())
    });
    now.filter(|c| !(mac && (NOT_MAC.contains(&c.as_str()) || is_menu_bare_key(c))))
        .and_then(|c| menu_chord_keys(&c))
        .filter(|k| !refuses(k))
        .unwrap_or_default()
}

/// Whether `key` is safe as a menu shortcut without a `Ctrl`/`Alt`/`Meta`
/// modifier: `Tab` and function keys (`F1`–`F24`).
fn is_menu_bare_key(key: &str) -> bool {
    key == "Tab"
        || key
            .strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n))
}

/// Parse a chord string (e.g. `"Ctrl+Shift+E"`, `"F5"`, `"Tab"`) into
/// `slint::Keys` if it includes a menu-eligible modifier (`Control`, `Alt`, or
/// `Meta`) or is a menu-eligible bare key (`Tab`, `F1`–`F24`).
/// Slint maps `Control` to `Cmd` on macOS.
fn menu_chord_keys(chord: &str) -> Option<slint::Keys> {
    if chord.is_empty() {
        return None;
    }
    // The key is what follows the last `+`, itself a `+` for "Ctrl++",
    // or the whole chord when there is no modifier.
    let (mods, key) = match chord.strip_suffix("++") {
        Some(mods) => (Some(mods), "+"),
        None => match chord.rsplit_once('+') {
            Some((mods, key)) => (Some(mods), key),
            None => (None, chord),
        },
    };
    if key.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(mods) = mods {
        for m in mods.split('+') {
            parts.push(match m {
                "Ctrl" => "Control",
                "Shift" => "Shift",
                "Alt" => "Alt",
                "Meta" => "Meta",
                _ => return None,
            });
        }
    }
    let has_menu_mod = parts
        .iter()
        .any(|p| matches!(*p, "Control" | "Alt" | "Meta"));
    if !has_menu_mod && !is_menu_bare_key(key) {
        return None;
    }
    // Map chord names that differ from Slint's `Key` variant names.
    parts.push(match key {
        "Esc" => "Escape",
        "Left" => "LeftArrow",
        "Right" => "RightArrow",
        "Up" => "UpArrow",
        "Down" => "DownArrow",
        key => key,
    });
    slint::Keys::from_parts(parts).ok()
}

/// The bindings changed from the Settings sheet: logged, written to
/// settings.json at once, and both sheets made again.
fn changed(app: &App, state: &Rc<Shared>) {
    let saved = with_map(|m| {
        log_conflicts(m);
        m.saved()
    });
    crate::panel::prefs::keep(&state.borrow(), |s| s.keys = saved);
    show(app, "");
    show_bindings(app);
    crate::sidebars::show(app);
    crate::panel::mask::show_invert_key(app);
    app.set_keys_rev(app.get_keys_rev() + 1);
}

/// The menu's shortcuts asked for again if the keyboard layout changed.
pub(crate) fn follow_layout(app: &App) {
    if layout::changed() {
        app.set_keys_rev(app.get_keys_rev() + 1);
    }
}

/// Current chord bound to the action with id `action_id`, or empty if unbound or unknown.
pub(crate) fn bound_now(action_id: &str) -> String {
    if action_id.is_empty() {
        return String::new();
    }
    with_map(|m| {
        actions()
            .iter()
            .find(|a| a.id == action_id)
            .map(|a| m.chord_of(a).to_string())
            .unwrap_or_default()
    })
}

/// The Settings sheet's Keys section: a press taken as an action's
/// new chord, and Reset to defaults.
pub(crate) fn install_sheet(app: &App, state: &Rc<Shared>) {
    app.on_menu_key(|default, _, live| menu_keys(&default, live));
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        // True when the press ends the listening: a chord, taken or
        // not; false for a modifier alone, which waits on.
        // Backspace or Delete alone binds the action to no key.
        app.on_key_rebound(move |id, text, ctrl, shift, alt, meta| {
            let n = name(&text, ctrl, shift, alt, meta);
            if n.is_empty() {
                return false;
            }
            let Some(app) = app_weak.upgrade() else {
                return true;
            };
            let none = n == "Backspace" || n == "Delete";
            let taken = KEYMAP.with(|m| {
                let mut m = m.borrow_mut();
                if none { m.clear(&id) } else { m.set(&id, &n) }
            });
            if taken {
                if none {
                    tracing::info!("keys: {id} bound to no key");
                } else {
                    tracing::info!("keys: {id} bound to {n}");
                }
                changed(&app, &state);
            }
            true
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_keys_reset(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            KEYMAP.with(|m| m.borrow_mut().reset());
            tracing::info!("keys: every binding back to its default");
            changed(&app, &state);
            // The mouse side buttons row is on the same page, so it
            // resets too.
            if app.get_side_buttons() != crate::settings::SIDE_BUTTONS[0] {
                app.set_side_buttons(crate::settings::SIDE_BUTTONS[0].into());
                app.invoke_side_buttons_changed();
            }
        });
    }
}

/// The handler's question, the sheet's search and the Help menu's
/// guide. Wanted by every window, a test's bare one too: without
/// [`chord`] no key does anything. The bindings start at the
/// defaults; [`load`] puts settings.json's in.
pub(crate) fn install(app: &App) {
    KEYMAP.with(|m| m.borrow_mut().reset());
    app.on_menu_chord_repeat(|chord| menu_repeat::ran(&chord));
    {
        // The Loupe's keys whenever the grid (the lightbox's too) is
        // not up; the brush's as the handler's tools have it, in
        // Develop with the brush or a repair in hand.
        let app_weak = app.as_weak();
        app.on_key_chord(move |text, ctrl, shift, alt, meta| {
            let view = app_weak.upgrade().map_or(
                View {
                    loupe: true,
                    brush: false,
                },
                |a| View {
                    loupe: !a.get_grid_open(),
                    brush: !a.get_grid_open()
                        && !a.get_cull_mode()
                        && (a.get_placing() == "Brush" || !a.get_retouch_mode().is_empty()),
                },
            );
            chord(&text, ctrl, shift, alt, meta, view).into()
        });
    }
    show(app, "");
    show_bindings(app);
    {
        // A sheet's focus going round its ends: Slint has no focus
        // move of its own for the window's code to call, only the
        // walk a Tab or a Shift+Tab starts.
        let app_weak = app.as_weak();
        app.on_focus_step(move |forward| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let text: SharedString = if forward { Key::Tab } else { Key::Backtab }.into();
            app.window()
                .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_keys_searched(move |query| {
            if let Some(app) = app_weak.upgrade() {
                show(&app, &query);
            }
        });
    }
    {
        let app_weak = app.as_weak();
        app.on_guide_asked(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let url = guide_url();
            tracing::info!("help: opening {url}");
            app.set_status(tr!("the guide is open in the browser").into());
            // As Report a problem's: never a browser from a test.
            if cfg!(test) {
                return;
            }
            let app_weak = app.as_weak();
            std::thread::spawn(move || {
                if let Err(e) = crate::web::open_url(&url) {
                    tracing::warn!("help: no browser would open the guide: {e}");
                    let _ = app_weak.upgrade_in_event_loop(move |app| {
                        app.set_status(
                            tr!("no browser would open: the guide is at {url}", url = url).into(),
                        );
                    });
                }
            });
        });
    }
}

mod layout;
pub(crate) mod menu_repeat;

#[cfg(test)]
mod tests;
