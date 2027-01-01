//! What the panel remembers between runs.
//!
//! A small JSON file under the user's configuration directory holding
//! the export sheet's choices and its presets, the scope on show, the clipping
//! warnings, the soft proof's choices, the monitor's profile, the
//! last file open and the folders opened, by the same names the panel
//! uses for them. Read at startup, written when the window closes and
//! after an export; the last file is also written as soon as it
//! develops, and a folder as it opens, so they survive a session that
//! never closes cleanly. Trouble either way is ignored: a
//! preference is not worth an error, and the defaults are good. A file
//! that will not parse is set aside as `settings.json.bad` rather than
//! written over, and only a change writes the file again. One that will
//! not read is left as it is.

use std::path::{Path, PathBuf};

use greycard_engine::settings::MOST_FILE;
use serde::{Deserialize, Serialize};

pub(crate) use greycard_engine::settings::Shared;

/// What Tab put away in a workspace and will bring back, the
/// filmstrip's part aside: that is saved with each filmstrip, the
/// grid's and one picture's (`tab_kept_grid_strip`, `tab_kept_strip`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Kept {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) left: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) right: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) top: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) modules: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) tools: bool,
}

impl Kept {
    pub(crate) fn is_empty(&self) -> bool {
        !self.left && !self.right && !self.top && !self.modules && !self.tools
    }
}

/// Hidden state for the top bar and side strips, and Tab's memory,
/// saved per workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Bars {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) top: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) modules: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) tools: bool,
    #[serde(skip_serializing_if = "Kept::is_empty")]
    pub(crate) kept: Kept,
}

impl Bars {
    pub(crate) fn is_empty(&self) -> bool {
        !self.top && !self.modules && !self.tools && self.kept.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// What a headless export and the command line read of the file
    /// too: the export sheet, its presets, where sidecars go, the
    /// JPEGs beside raws, and the last file.
    #[serde(flatten)]
    pub shared: Shared,
    /// The folder last chosen in an export's chooser, where the next
    /// chooser opens. Not part of the sheet or a preset: a
    /// preset that names a subfolder never asks, and one that asks
    /// opens where the last export went. Empty for none.
    pub export_last_folder: String,
    /// The ICC profiles last loaded from files for the export sheet's
    /// color space, by path, the latest first, a few at most: offered
    /// again by their descriptions. One whose file is gone is dropped
    /// at the next start.
    pub export_profiles: Vec<String>,
    /// Whether an export has gone out from the sheet, in this run or
    /// an earlier one: Ctrl+E then sends the selection as the sheet
    /// stands, with no sheet, and before it opens the sheet. Written
    /// as the first export starts.
    pub exported: bool,
    /// Whether an export that ran to its end shows what it wrote in the
    /// file manager by itself. The Export menu's switch, and not part of
    /// the sheet or a preset: it is about this desktop, not the files.
    pub export_reveal_done: bool,
    /// Recently used export preset names, most recent first. Displayed at the
    /// top of the Export menu's Presets section and pruned of deleted names on read.
    #[serde(deserialize_with = "strings_leniently")]
    pub export_recent_presets: Vec<String>,
    /// The apps Edit in hands a frame to, as added on the Settings
    /// sheet and in that order: application bundles, programs, or
    /// desktop entries, each with what it is handed (a TIFF, or the raw
    /// for a raw-first tool; `crate::edit_in::EditInApp`). Empty for
    /// none, and the frame menu then offers no Edit in. An earlier
    /// build's one app, a string, reads as a list of it and is written
    /// as a list from then on.
    #[serde(deserialize_with = "apps_leniently")]
    pub edit_in: Vec<crate::edit_in::EditInApp>,
    pub scope: String,
    /// Which curve the CURVES section shows: "Parametric" or "Point".
    pub curve_mode: String,
    pub warn_shadows: bool,
    pub warn_highlights: bool,
    /// Focus peaking over the picture in the Loupe.
    pub peaking: bool,
    /// The panel's head (the frame's details and the scopes) folded away.
    pub head_folded: bool,
    /// The proof's profile, a space's name or a file's path, and its
    /// intent; whether the proof is on is not kept, as a proof is a
    /// look at one export.
    pub proof_profile: String,
    pub proof_intent: String,
    pub gamut_warning: bool,
    /// The monitor's profile: "System" for the color manager's
    /// (colord, ColorSync, Windows), a standard's name, or a file's
    /// path; and under "System", the monitor picked by hand, by model,
    /// empty to follow the window's. Builds before this wrote
    /// `display_monitor` whether or not one had been picked, so that
    /// key is not read.
    pub display_profile: String,
    pub monitor_pinned: String,
    /// The viewport's surround, by the name `render::canvas_name`
    /// gives it: "Black", one of three greys, or "White".
    pub canvas_color: String,
    /// Whether the fitted picture has a mat, a band of the canvas
    /// around it. Off by default.
    pub mat: bool,
    /// Whether the default view (`zoom == 0`) fills the viewport instead of fitting.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub zoom_fill: bool,
    /// The level a click on the picture zooms to, picked from the
    /// Navigator's list (100% when unset); a zoom by hand never sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_zoom: Option<f32>,
    /// Whether the viewport past 100% draws each picture pixel as a
    /// block, at whole zooms only (`magnify::blocked`); off by
    /// default, when it is smooth. Written as the switch is flipped.
    pub actual_pixels: bool,
    /// Whether a frame chosen keeps the zoom of the frame left, in
    /// Develop and in Cull's loupe, on the frame's own place from
    /// earlier in the session or else the same spot of the frame
    /// (`viewport::leaving`). Off by default, when Develop opens each
    /// frame fitted. Written as the switch is flipped.
    pub keep_zoom: bool,
    /// The panel's sections folded away, by the names the panel
    /// keeps them under.
    pub collapsed: Vec<String>,
    /// Sections that start folded (`panel::edit::FOLDED_BY_DEFAULT`)
    /// the user has opened: absence from `collapsed` alone cannot
    /// tell never-seen from deliberately opened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfolded: Vec<String>,
    /// Each view's sections in the order the user dragged them into, by
    /// the names `panel::order` gives them: only a view whose order is
    /// not its first. Read leniently: a view's order that is no list of
    /// names is that view's first order, and a map that is no map none.
    /// None moved, the file says nothing of them.
    #[serde(
        default,
        deserialize_with = "orders_leniently",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub section_orders: std::collections::BTreeMap<String, Vec<String>>,
    /// The left pane's lists' weights in sharing its height, by
    /// section name, as the gaps between them were last dragged; a
    /// list not named weighs one. Read leniently: a weight that is no
    /// number reads as one, and a map that is no map as none.
    #[serde(deserialize_with = "shares_leniently")]
    pub shares: std::collections::BTreeMap<String, f32>,
    /// Whether opening one of the develop panel's sections folds the
    /// others of its tab. Off by default. Written as the switch is
    /// flipped.
    pub one_section: bool,
    /// Whether the filmstrip keeps the selected frame at its center,
    /// as far as the row's ends allow; off, it moves the least that
    /// shows the frame with one either side (`strip::Layout`). Off by
    /// default. Written as the switch is flipped.
    pub strip_centered: bool,
    /// The grid's cell, logical pixels: the zoom it was left at.
    pub grid_cell: f32,
    /// Whether Ctrl and the wheel size the grid's cells. On by
    /// default; off, the wheel only scrolls, Ctrl or not, and the plus
    /// and minus keys still size them. Written as the switch is
    /// flipped.
    #[serde(default = "on", deserialize_with = "bool_on_leniently")]
    pub grid_wheel: bool,
    /// Whether the photo info card is expanded (persisted on click).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) info_expanded: bool,
    /// Which fields METADATA shows, by its Fields menu's key: empty for
    /// the default. Written as it is picked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) metadata_fields: String,
    /// How many tiles go across the lightbox, as it was left. Held to
    /// the lightbox's own range when read.
    pub lightbox_across: i32,
    /// The side of the square the color pick takes its mean over, in
    /// the picture's pixels: one of `panel::viewport::SAMPLE_SIZES`,
    /// 5 by default. The pick's, not the edit's.
    pub range_sample: i32,
    /// The left pane, the develop panel and the strip, each as put
    /// away (F7, F8, F6, Tab for all three) or not when the window
    /// closed. `hide_strip` is the strip under one picture (the Loupe,
    /// Compare, and Develop); `hide_grid_strip` the one under Library's
    /// grid, kept apart, and showing in a file from before it.
    pub hide_left: bool,
    pub hide_right: bool,
    pub hide_strip: bool,
    pub hide_grid_strip: bool,
    /// Per-workspace sidebar fold state (`[left, right]` hidden) for
    /// `"library"` (its grid, Loupe and Compare alike) and `"develop"`; a
    /// `"cull"` from an earlier build is let be. Missing entries fall back to
    /// `hide_left` and `hide_right`, except Library's right panel, which
    /// starts closed (`panes::show_folds`).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) sidebars: std::collections::BTreeMap<String, [bool; 2]>,
    /// Per-workspace hidden state for the top bar and side strips
    /// (`panes::show_folds`, `panes::bars`).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) bars: std::collections::BTreeMap<String, Bars>,
    /// Whether Tab put away the strip under one picture, or the grid's,
    /// and will bring it back (`panes::tab_kept_strips`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) tab_kept_strip: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) tab_kept_grid_strip: bool,
    /// Whether Library's right panel has been opened or closed, by its
    /// first-time default or by hand. Until it has, the grid leaves it
    /// closed and the Loupe or Compare opens it (`panes::library_right_set`).
    /// None in a file from before the key, where a saved Library fold
    /// counts as set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) library_right_set: Option<bool>,
    /// The left pane's and the develop panel's widths and the strip's
    /// pictures' height, logical pixels, as their edges were last
    /// dragged; none for the default, and only a size dragged from its
    /// default is written. Read leniently: a size that is no positive
    /// number reads as none. The window holds each to its range.
    #[serde(
        deserialize_with = "size_leniently",
        skip_serializing_if = "Option::is_none"
    )]
    pub left_width: Option<f32>,
    #[serde(
        deserialize_with = "size_leniently",
        skip_serializing_if = "Option::is_none"
    )]
    pub right_width: Option<f32>,
    #[serde(
        deserialize_with = "size_leniently",
        skip_serializing_if = "Option::is_none"
    )]
    pub strip_photo: Option<f32>,
    /// How many rows the Masks tab's list shows before it scrolls, as
    /// its foot was last dragged; none for as many as the window leaves
    /// room for. Read leniently: a count that is no positive whole
    /// number reads as none. The window holds it to its range.
    #[serde(
        deserialize_with = "rows_leniently",
        skip_serializing_if = "Option::is_none"
    )]
    pub mask_rows: Option<u32>,
    /// Filmstrip layout and thumbnail display preferences. Written on change
    /// and omitted when equal to the default.
    #[serde(
        deserialize_with = "strip_look_leniently",
        skip_serializing_if = "StripLook::is_default"
    )]
    pub strip_look: StripLook,
    /// Grid thumbnail display preferences. Written on change and omitted
    /// when equal to the default.
    #[serde(
        deserialize_with = "grid_look_leniently",
        skip_serializing_if = "GridLook::is_default"
    )]
    pub grid_look: GridLook,
    /// Whether a rating, flag or label key in culling moves the
    /// selection on to the next frame. Off by default: the key and
    /// the arrow are two presses until a culler asks for one.
    pub cull_move_on: bool,
    /// Whether a rating key clears the rating when every selected frame
    /// has it already, as a label key does its label. Off by default: a
    /// second pass that presses 3 on a frame at 3 means to keep it.
    pub rating_key_clears: bool,
    /// The Loupe's mode the last run left it in: Cull (true) or
    /// Develop. Library has no mode of its own. Written as it changes.
    pub loupe_cull: bool,
    /// Whether Cull shows the developed picture rather than the
    /// camera's JPEG. Written as the switch is flipped.
    pub cull_developed: bool,
    /// Whether the in-window menu bar is pinned visible on Linux (View › Menu
    /// bar, Ctrl+M, or Settings › Workspace). Defaults to false (hidden until
    /// Alt is tapped); ignored on macOS and Windows.
    pub menu_bar_shown: bool,
    /// Whether the lens profiles' download, offered unprompted the
    /// first time a picture opens with no database on the machine,
    /// was answered Not now. It is asked once: from then on the LENS
    /// section's own button is the way to them.
    pub lenses_declined: bool,
    /// Whether the offer to fetch every model at once, made unprompted
    /// once a picture opens, was answered, Now or As needed. It is
    /// asked once: from then on the Settings sheet's Models category
    /// is the way to them.
    pub models_asked: bool,
    /// The folders whose RawTherapee profiles were offered as they
    /// opened and answered, by Not now, or by a write that brought a
    /// frame in, each by its canonical path: never offered again. Kept
    /// here rather than in the folder, where a `.greycard` made to hold
    /// it would take the folder's new sidecars from then on. Written as
    /// the offer is answered.
    pub rawtherapee_answered: Vec<String>,
    /// The favorite presets, each by its file's path under the preset
    /// store, a slash between group and file (`preset::Store::key_of`):
    /// a preset keeps its star as long as it keeps its folder. Written
    /// as a star is set or cleared.
    pub preset_favorites: Vec<String>,
    /// The PRESETS list's sections folded away, by their keys
    /// (`panel::preset_list`). Written as a section folds.
    pub preset_folds: Vec<String>,
    /// The folders opened, the most recent first and at most
    /// [`RECENT_FOLDERS`] of them, each by its canonical path and
    /// once: a folder opened again moves to the front. Written as a
    /// folder opens, as `last_file` is. A folder gone from the disk
    /// stays until newer ones push it off the end; choosing it says
    /// it is gone rather than taking it out behind the user's back.
    pub recent_folders: Vec<String>,
    /// The collections added to last, by id, the latest first, as a
    /// build before they moved beside the library's collections
    /// (`collections::Store::carry_recent`) kept them here. Read, to
    /// carry them over once, and kept as read until they are: empty,
    /// as every build writes it from then on, it is left out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_collections: Vec<String>,
    /// The folder a launch with no path opens, as chosen in the
    /// Settings sheet; empty for the last folder, the last file's, which
    /// is what every earlier build opened. Taken as written, with no `~`
    /// made a home. One that is gone or empty opens the last folder
    /// instead; one that holds only folders opens as the folder tree
    /// opens it, when it is a root or under one ([`start_listing`]).
    /// Written as it is chosen.
    #[serde(deserialize_with = "string_leniently")]
    pub start_folder: String,
    /// Whether Library's grid was open when the window last closed: a
    /// launch opens where the last left off ([`opens_on_library`]),
    /// Library's Loupe or Develop being `loupe_cull`'s to say. An
    /// earlier build's `start_view` of "Library" seeds it as the file
    /// is read ([`Settings::carry_start_view`]).
    pub last_grid: bool,
    /// An earlier build's first view, "Loupe" or "Library", chosen in
    /// its Settings sheet: read once to seed `last_grid`, emptied there,
    /// and never written, so the first write after it leaves it out.
    #[serde(skip_serializing, deserialize_with = "string_leniently")]
    pub start_view: String,
    /// Whether the filter bar is shown in Library's toolbar. On by default; off, the bar's room goes to the frames,
    /// and a filter set before still applies. Written as the switch
    /// is flipped.
    #[serde(default = "on", deserialize_with = "bool_on_leniently")]
    pub filter_bar: bool,
    /// Library filter Metadata columns from left to right, stored by facet
    /// field name (e.g. `"camera"`); empty means the default four. Unknown
    /// fields are skipped when reading. Updated when a column is changed,
    /// added, or removed.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "strings_leniently"
    )]
    pub filter_columns: Vec<String>,
    /// Which of the grid's filter sections are open ("text",
    /// "attribute", "metadata"); empty by default, so all three start
    /// shut. Written as a section's tab is toggled.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "strings_leniently"
    )]
    pub filter_tabs: Vec<String>,
    /// The same for the Loupe and Compare (the one-picture views, the
    /// lightbox's loupe among them), kept apart from the grid's: empty
    /// by default, and in a file from before it, so they start shut.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "strings_leniently"
    )]
    pub filter_tabs_loupe: Vec<String>,
    /// Whether a folder chosen in a root's tree in the left pane opens
    /// with the frames of the folders under it too, or only its own.
    /// Off by default: a folder's own frames are the cheap way into a
    /// large archive. Written as the switch is flipped.
    pub folder_tree_subfolders: bool,
    /// The folder open, a root's own when its whole view is; empty for a
    /// list that is no one folder's (every root, a collection). A launch
    /// with `folder_tree_subfolders` on opens it again with those under
    /// it, where the last file may be in one of them. A file without it,
    /// an earlier build's, is the last file's own folder. Written as a
    /// list opens.
    #[serde(deserialize_with = "string_leniently")]
    pub open_folder: String,
    /// The folders made from a row's menu in FOLDERS that the index has
    /// no frame in yet: kept in their root's tree, which is the index's
    /// and would not show them, until a frame is found in them or they
    /// are gone from the disk.
    pub made_folders: Vec<PathBuf>,
    /// Whether the CAMERA PROFILE list shows every camera's profiles,
    /// grouped by camera, or only the open frame's camera's. Off by
    /// default. A view of the list, not part of any edit. Written as
    /// the switch is flipped.
    pub profiles_all_cameras: bool,
    /// The most the thumbnail cache under the user's cache directory
    /// may hold, in megabytes; past it the least recently used
    /// pictures go. Zero turns the cache off.
    pub thumb_cache_mb: u64,
    /// The most the local previews (the culling loupe's pictures of the
    /// frames under the roots, kept beside the thumbnails) may hold, in
    /// megabytes, apart from the thumbnails' cap; past it the least
    /// recently used go. Zero keeps none.
    pub preview_cache_mb: u64,
    /// How often, in minutes, a library root on a network mount (NFS,
    /// SMB, sshfs), which is not watched, is passed over for what
    /// changed on it. Zero for never: the pass at launch and the list's
    /// reads as the index reports are then all it gets. A local root is
    /// watched and never passed over on a timer. The sheet shows it as
    /// a switch and the minutes, but a zero stays on disk for off, which
    /// a build before the switch reads as it always has.
    pub network_poll_minutes: u64,
    /// The import sheet as it was last started: written when an
    /// import begins, not gathered when the window closes.
    pub import: ImportChoices,
    /// The browser's filter as it was left: its chips, the rows'
    /// reading and the text, put back on the next launch unless the
    /// command line names one. Clear empties it, and an empty one is
    /// what is kept then.
    pub filter: crate::filter::Saved,
    /// The grid's order, a choice for each kind of view and each
    /// collection (`sort::Kept`): written as it is chosen, not gathered
    /// at the close. A file without it is every view in its default.
    pub sort: crate::sort::Kept,
    /// The check for a newer release: its switch, when it last reached
    /// GitHub and what it found, and a release the pane was told not
    /// to offer. Written as each changes, not gathered at the close.
    pub update: crate::update::Kept,
    /// The groups the camera match's sheet was left with unchecked,
    /// by the scope it was opened on, the most recent scope first.
    /// Written as a box is ticked. A group not named here, seen for
    /// the first time, is checked.
    pub match_unchecked: Vec<MatchChoice>,
    /// Which of the sync sheet's Temperature, Tint and Exposure shift
    /// each frame by the frame synced from's own move rather than set
    /// it to that frame's value, as the sheet was left.
    pub sync_shift: SyncShift,
    /// The aspect the crop opens under on a frame not cropped yet, by
    /// the Settings sheet's word for it (`panel::crop::Start`):
    /// "Original", "Last used" or "Free". Written as it is chosen.
    pub crop_start: String,
    /// The aspect last picked from the crop's list, as
    /// `panel::crop::aspect_key` spells it ("3:2", "Custom 7:3"):
    /// what "Last used" opens under. Written as it is picked.
    pub crop_last: String,
    /// The Portrait switch "Last used" opens with, where it was last
    /// turned against the frame's way up: true for a tall crop even
    /// on a wide frame, false for a wide one even on a tall frame.
    /// None (and a file from before it) follows each frame. Written
    /// as the switch is turned or a ratio picked.
    pub crop_last_portrait: Option<bool>,
    /// The ratios typed in the crop's custom box and kept in its aspect
    /// list, as the box reads them ("7:3", "2.7:1"), the latest first, a
    /// few at most. Written as one is accepted.
    pub crop_saved_aspects: Vec<String>,
    /// The guide drawn inside the crop in crop mode, by
    /// `panel::crop::overlay::Overlay::name` ("Thirds", "Golden
    /// spiral"), and how far the spiral or the triangles are turned: a
    /// view's, never the edit's. Written as it is chosen; a name this
    /// build does not know reads as the thirds.
    #[serde(deserialize_with = "string_leniently")]
    pub crop_overlay: String,
    pub crop_overlay_turn: u32,
    /// What a Fill drawn next is made by, "Patch", "Fast" or "Best"
    /// (`FillChoice`), as last chosen in the panel or the Settings
    /// sheet; empty until one is, for the machine's default.
    pub fill_choice: String,
    /// Whether the next new Object starts with fine edges, as the switch
    /// in one's card was last left, and the same of a Subject and a
    /// Background. Off by default. Written as the switch is flipped.
    pub object_fine: bool,
    pub subject_fine: bool,
    /// The interface's scale, percent of the system's own: 50 to 300
    /// (`window_fit::scale`), clamped when read. Applied at the next
    /// start; written as it is typed.
    pub ui_scale: u32,
    /// The system's own scale the window last opened under, as winit
    /// reported it, written at the close: the next start's guess of
    /// it, which the scale multiplies. Zero for none seen.
    pub ui_scale_system: f64,
    /// The keys rebound from the Settings sheet, each action's name
    /// (`keys::TABLE`) to its chord ("crop": "Ctrl+R"), or to "" for
    /// none; an action at its default is not here. Written as a key is
    /// bound.
    #[serde(
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "keys_leniently"
    )]
    pub keys: std::collections::BTreeMap<String, String>,
    /// The Settings sheet's category last shown, one of
    /// [`CATEGORIES`], where the sheet next opens. Written as it is
    /// chosen; anything else in the file reads as the first.
    #[serde(deserialize_with = "category_leniently")]
    pub settings_category: String,
    /// The interface's palette, one of [`THEMES`]. Written as it is
    /// chosen; anything else in the file reads as the first.
    #[serde(deserialize_with = "theme_leniently")]
    pub theme: String,
    /// Whether the scroll bars fade at rest or stay drawn, one of
    /// [`SCROLL_BARS`]. Written as it is chosen; anything else in the
    /// file reads as the first.
    #[serde(deserialize_with = "scroll_bars_leniently")]
    pub scroll_bars: String,
    /// Where a double-click on a photo in Library opens it, one of
    /// [`DOUBLE_CLICK`], as leniently.
    #[serde(deserialize_with = "double_click_leniently")]
    pub double_click: String,
    /// Which view Library comes back to from another module, one of
    /// [`LIBRARY_RETURN`], as leniently.
    #[serde(deserialize_with = "library_return_leniently")]
    pub library_return: String,
    /// What a mouse's back and forward side buttons do in the Loupe
    /// and Compare, one of [`SIDE_BUTTONS`], read leniently.
    #[serde(deserialize_with = "side_buttons_leniently")]
    pub side_buttons: String,
    /// How thick the scroll bars are, one of [`SCROLL_BAR_SIZES`], as
    /// leniently.
    #[serde(deserialize_with = "scroll_bar_size_leniently")]
    pub scroll_bar_size: String,
    /// The window's language: a catalog's tag ("fr"), "en" for source
    /// English, or empty for the system's. Written as it is chosen, and
    /// in force from the next start. Read leniently: anything but a
    /// string is the system's; an unknown tag is kept as written and
    /// falls back to the system's language.
    #[serde(deserialize_with = "string_leniently")]
    pub language: String,
    /// Each window as it was closed, by its name ("main"): its normal
    /// size, whether it was maximized, and its place on which monitor
    /// (`window_fit::kept`). This machine's alone, so here and never in
    /// `shared`. Written at the close; a name this build does not know
    /// is kept as read, and an entry that is no record is left out.
    #[serde(
        deserialize_with = "windows_leniently",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub windows: crate::window_fit::kept::Windows,
}

/// The Settings sheet's categories, top to bottom, by the names the
/// sheet shows.
pub const CATEGORIES: [&str; 8] = [
    "Interface",
    "Library",
    "Filmstrip",
    "Editing",
    "Export",
    "Models",
    "Keys",
    "About",
];

/// The category `name` names, or the first for a name that is none.
pub fn category_named(name: &str) -> &'static str {
    CATEGORIES
        .iter()
        .find(|c| **c == name)
        .copied()
        .unwrap_or(CATEGORIES[0])
}

/// The interface's palettes, by the names the Settings sheet shows;
/// the first is the default.
pub const THEMES: [&str; 6] = [
    "Charcoal",
    "Grey",
    "Light",
    "Lambda",
    "Studio",
    "Studio Light",
];

/// The theme `name` names, or the first for a name that is none.
pub fn theme_named(name: &str) -> &'static str {
    THEMES
        .iter()
        .find(|t| **t == name)
        .copied()
        .unwrap_or(THEMES[0])
}

/// The scroll bars' two ways, by the names the Settings sheet shows;
/// the first is the default.
pub const SCROLL_BARS: [&str; 2] = ["Fade", "Stay"];

/// Where a double-click in Library opens a photo, as the sheet names
/// it; the first is the default.
pub const DOUBLE_CLICK: [&str; 2] = ["Loupe", "Develop"];

/// Which view Library comes back to, as the sheet names it; the first,
/// the view it was left in, is the default.
pub const LIBRARY_RETURN: [&str; 2] = ["Last view", "Grid"];

/// What a mouse's back and forward side buttons do in the Loupe and
/// Compare, as the Settings sheet names it: go back and forward through
/// the screens shown, or step to the frame before or after
/// (`panel::side_buttons`). In every other view they go back and
/// forward. The first, back and forward, is the default.
pub(crate) const SIDE_BUTTONS: [&str; 2] = ["Back and forward", "Frame"];

/// The one of `names` that `name` is, or the first for a name that is
/// none.
pub fn named<'a>(names: &[&'a str], name: &str) -> &'a str {
    names
        .iter()
        .find(|t| **t == name)
        .copied()
        .unwrap_or(names[0])
}

/// The way `name` names, or the first for a name that is none.
pub fn scroll_bars_named(name: &str) -> &'static str {
    SCROLL_BARS
        .iter()
        .find(|t| **t == name)
        .copied()
        .unwrap_or(SCROLL_BARS[0])
}

/// The scroll bars' sizes, as the sheet shows them; the first is the
/// default.
pub const SCROLL_BAR_SIZES: [&str; 3] = ["Thin", "Medium", "Wide"];

/// The size `name` names, or the first for a name that is none.
pub fn scroll_bar_size_named(name: &str) -> &'static str {
    SCROLL_BAR_SIZES
        .iter()
        .find(|t| **t == name)
        .copied()
        .unwrap_or(SCROLL_BAR_SIZES[0])
}

/// The `settings_category` of a file edited by hand: one of the
/// categories, the first for any other value, so a bad one never costs
/// the rest of the file its settings.
fn category_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    one_of(d, &CATEGORIES, "settings_category")
}

/// The `theme` of a file edited by hand, as leniently.
fn theme_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    one_of(d, &THEMES, "theme")
}

/// The `double_click` of a file edited by hand, as leniently.
fn double_click_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    one_of(d, &DOUBLE_CLICK, "double_click")
}

/// The `library_return` of a file edited by hand, as leniently.
fn library_return_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    one_of(d, &LIBRARY_RETURN, "library_return")
}

/// The `side_buttons` of a hand-edited file, read leniently.
fn side_buttons_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    one_of(d, &SIDE_BUTTONS, "side_buttons")
}

/// The `scroll_bars` of a file edited by hand, as leniently.
fn scroll_bars_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    one_of(d, &SCROLL_BARS, "scroll_bars")
}

/// The `scroll_bar_size` of a file edited by hand, as leniently.
fn scroll_bar_size_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    one_of(d, &SCROLL_BAR_SIZES, "scroll_bar_size")
}

/// One of `names` read from a file edited by hand, the first for any
/// other value, logged under `field`.
fn one_of<'de, D>(d: D, names: &[&str], field: &str) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(d)?;
    if let serde_json::Value::String(name) = &value
        && names.contains(&name.as_str())
    {
        return Ok(name.clone());
    }
    tracing::warn!("settings: {field} is {value}, not one of {names:?}; the first");
    Ok(names[0].into())
}

fn on() -> bool {
    true
}

/// A string field of a file edited by hand: anything but a string
/// reads as empty, its default, and costs the rest nothing.
fn string_leniently<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Ok(s),
        other => {
            tracing::warn!("settings: {other} is not a string; empty");
            Ok(String::new())
        }
    }
}

/// A list of strings in a file edited by hand: its strings in order,
/// anything else in it left out; anything but a list reads as empty.
fn strings_leniently<'de, D>(d: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Array(list) => Ok(list
            .into_iter()
            .filter_map(|v| match v {
                serde_json::Value::String(s) => Some(s),
                other => {
                    tracing::warn!("settings: {other} is not a string; left out");
                    None
                }
            })
            .collect()),
        other => {
            tracing::warn!("settings: {other} is not a list; empty");
            Ok(Vec::new())
        }
    }
}

/// The Edit in apps of a file edited by hand or written by an earlier
/// build: a list's apps kept in order (`EditInApp::from_value`: a path,
/// or an object naming what the app takes), each app once (by
/// `edit_in::same_app`), anything else in it left out; one string, the
/// single app earlier builds kept, a list of it, and an empty one none;
/// anything else none.
fn apps_leniently<'de, D>(d: D) -> Result<Vec<crate::edit_in::EditInApp>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use crate::edit_in::EditInApp;
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) if s.is_empty() => Ok(Vec::new()),
        serde_json::Value::String(s) => Ok(vec![EditInApp::tiff(s)]),
        serde_json::Value::Array(list) => {
            let mut apps: Vec<EditInApp> = Vec::new();
            for v in list {
                let shown = v.to_string();
                match EditInApp::from_value(v) {
                    Some(app) => {
                        let same = |a: &EditInApp| {
                            crate::edit_in::same_app(
                                std::path::Path::new(&a.path),
                                app.path.as_ref(),
                            )
                        };
                        if apps.iter().any(same) {
                            tracing::warn!("settings: edit_in: {} twice; once", app.path);
                        } else {
                            apps.push(app);
                        }
                    }
                    None => tracing::warn!("settings: edit_in: {shown} is not an app; left out"),
                }
            }
            Ok(apps)
        }
        serde_json::Value::Null => Ok(Vec::new()),
        other => {
            tracing::warn!("settings: edit_in is {other}, not a list of apps; none");
            Ok(Vec::new())
        }
    }
}

/// A switch that is on by default, from a file edited by hand:
/// anything but `true` or `false` reads as on.
fn bool_on_leniently<'de, D>(d: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Bool(b) => Ok(b),
        other => {
            tracing::warn!("settings: {other} is not a switch; on");
            Ok(true)
        }
    }
}

/// Persisted filmstrip layout and thumbnail display options.
///
/// Edge-to-edge mode (`Tiling::Fitted`) hides the name and bottom rating rows
/// without overwriting `names` or `ratings`, so those choices return if the
/// user switches back to tiles. Defaults to flexible-width tiles with all elements
/// shown and ratings below the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct StripLook {
    pub(crate) layout: crate::strip::Tiling,
    pub(crate) names: bool,
    pub(crate) ratings: crate::look::RatingsAndFlagsDisplay,
    pub(crate) marks: bool,
    pub(crate) dividers: bool,
}

impl Default for StripLook {
    fn default() -> Self {
        StripLook {
            layout: crate::strip::Tiling::default(),
            names: true,
            ratings: crate::look::RatingsAndFlagsDisplay::Below,
            marks: true,
            dividers: true,
        }
    }
}

impl StripLook {
    fn is_default(&self) -> bool {
        *self == StripLook::default()
    }
}

/// Persisted grid thumbnail display options. Defaults to every element shown,
/// ratings below the frame, and no divider lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct GridLook {
    pub(crate) names: bool,
    pub(crate) ratings: crate::look::RatingsAndFlagsDisplay,
    pub(crate) marks: bool,
    pub(crate) dividers: bool,
}

impl Default for GridLook {
    fn default() -> Self {
        GridLook {
            names: true,
            ratings: crate::look::RatingsAndFlagsDisplay::Below,
            marks: true,
            dividers: false,
        }
    }
}

impl GridLook {
    fn is_default(&self) -> bool {
        *self == GridLook::default()
    }
}

/// A look's setting as it was written under `name`, read field by field so
/// one bad value costs that field alone: a wrongly typed switch or an unknown
/// choice falls back to its default with a warning.
struct LookFields<'a> {
    name: &'a str,
    map: serde_json::Map<String, serde_json::Value>,
}

impl<'a> LookFields<'a> {
    /// `None`, with a warning, for a value that is not an object.
    fn read<'de, D>(d: D, name: &'a str) -> Result<Option<Self>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let serde_json::Value::Object(map) = serde_json::Value::deserialize(d)? else {
            tracing::warn!("settings: {name} is not an object, using default");
            return Ok(None);
        };
        Ok(Some(LookFields { name, map }))
    }

    fn switch(&self, key: &str, default: bool) -> bool {
        match self.map.get(key) {
            Some(serde_json::Value::Bool(b)) => *b,
            None => default,
            Some(other) => {
                tracing::warn!("settings: {}.{key}: {other} is not a switch", self.name);
                default
            }
        }
    }

    /// A choice written by its name, `what` saying what it is a choice of.
    fn choice<T>(&self, key: &str, what: &str, named: impl Fn(&str) -> Option<T>, default: T) -> T {
        match self.map.get(key) {
            None => default,
            Some(value) => value.as_str().and_then(named).unwrap_or_else(|| {
                tracing::warn!("settings: {}.{key}: {value} is no {what}", self.name);
                default
            }),
        }
    }
}

/// Lenient deserializer for `strip_look`: unknown layout/ratings values or
/// wrongly typed switches fall back field-by-field to defaults, and any
/// non-object value falls back to `StripLook::default()`.
fn strip_look_leniently<'de, D>(d: D) -> Result<StripLook, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let default = StripLook::default();
    let Some(fields) = LookFields::read(d, "strip_look")? else {
        return Ok(default);
    };
    Ok(StripLook {
        layout: fields.choice(
            "layout",
            "layout",
            crate::strip::Tiling::named,
            default.layout,
        ),
        names: fields.switch("names", default.names),
        ratings: fields.choice(
            "ratings",
            "place",
            crate::look::RatingsAndFlagsDisplay::named,
            default.ratings,
        ),
        marks: fields.switch("marks", default.marks),
        dividers: fields.switch("dividers", default.dividers),
    })
}

/// Lenient deserializer for `grid_look`, as [`strip_look_leniently`] is.
fn grid_look_leniently<'de, D>(d: D) -> Result<GridLook, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let default = GridLook::default();
    let Some(fields) = LookFields::read(d, "grid_look")? else {
        return Ok(default);
    };
    Ok(GridLook {
        names: fields.switch("names", default.names),
        ratings: fields.choice(
            "ratings",
            "place",
            crate::look::RatingsAndFlagsDisplay::named,
            default.ratings,
        ),
        marks: fields.switch("marks", default.marks),
        dividers: fields.switch("dividers", default.dividers),
    })
}

/// A pane's size: a positive number, else none, so a hand edit never
/// sets the whole file aside.
fn size_leniently<'de, D>(d: D) -> Result<Option<f32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(d)?;
    let size = v
        .as_f64()
        .map(|w| w as f32)
        .filter(|w| w.is_finite() && *w > 0.0);
    if size.is_none() && !v.is_null() {
        tracing::warn!("settings: {v} is not a size; the default");
    }
    Ok(size)
}

/// A count of rows: a positive whole number, else none, as a size is.
fn rows_leniently<'de, D>(d: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(d)?;
    let rows = v
        .as_u64()
        .filter(|n| *n > 0)
        .and_then(|n| u32::try_from(n).ok());
    if rows.is_none() && !v.is_null() {
        tracing::warn!("settings: {v} is not a count of rows; the default");
    }
    Ok(rows)
}

/// The left pane's weights by name, a weight that is no number read as
/// one and a `shares` that is no map as none, so a hand edit never sets
/// the whole file aside.
fn shares_leniently<'de, D>(d: D) -> Result<std::collections::BTreeMap<String, f32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(map) => Ok(map
            .into_iter()
            .map(|(name, v)| {
                let w = v.as_f64().map(|w| w as f32).unwrap_or_else(|| {
                    tracing::warn!("settings: shares: {name} is {v}, not a weight; one");
                    1.0
                });
                (name, w)
            })
            .collect()),
        serde_json::Value::Null => Ok(Default::default()),
        other => {
            tracing::warn!("settings: shares is {other}, not a map of weights; none");
            Ok(Default::default())
        }
    }
}

/// Each view's order of sections by its name, a view whose order is
/// no list of names left out (so it shows its first order) and a
/// `section_orders` that is no map read as none, so a hand edit never
/// sets the whole file aside.
fn orders_leniently<'de, D>(
    d: D,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(map) => Ok(map
            .into_iter()
            .filter_map(|(view, v)| {
                let names = v.as_array().and_then(|names| {
                    names
                        .iter()
                        .map(|n| n.as_str().map(String::from))
                        .collect::<Option<Vec<_>>>()
                });
                if names.is_none() {
                    tracing::warn!("settings: section_orders: {view} is {v}, not a list of names; its first order");
                }
                names.map(|names| (view, names))
            })
            .collect()),
        serde_json::Value::Null => Ok(Default::default()),
        other => {
            tracing::warn!("settings: section_orders is {other}, not a map of orders; none");
            Ok(Default::default())
        }
    }
}

fn windows_leniently<'de, D>(d: D) -> Result<crate::window_fit::kept::Windows, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut out = crate::window_fit::kept::Windows::new();
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(map) => {
            for (name, v) in map {
                match serde_json::from_value(v) {
                    Ok(kept) => {
                        out.insert(name, kept);
                    }
                    Err(e) => tracing::warn!("settings: windows: {name:?}: {e}; left out"),
                }
            }
        }
        serde_json::Value::Null => {}
        other => tracing::warn!("settings: windows is {other}, not a map of windows; none"),
    }
    Ok(out)
}

/// Whether a launch opens on Library's grid: asked for by `grid` (the
/// command line's flag), or left there by the last run (`last_grid`)
/// for a launch that names no file and that its flags do not own (a
/// capture, a timing run, or culling asked for). A file named opens on
/// itself.
pub fn opens_on_library(grid: bool, last_grid: bool, file_named: bool, flags_own: bool) -> bool {
    grid || (last_grid && !file_named && !flags_own)
}

/// What a launch with no path opens first ([`start_listing`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start<T> {
    /// These frames, as a folder: the chosen one's, or the last one's.
    Frames(Vec<T>),
    /// The chosen folder, there with no frames of its own and folders
    /// in it: a folder of shoots, say. The caller knows the roots, and
    /// opens it as the library's view of it or passes over it.
    Bare(std::path::PathBuf),
    /// Neither folder has frames.
    Nothing,
}

/// The frames a launch with no path opens: the `chosen` folder's, as
/// `list` finds them, while it is a folder on the disk with frames in
/// it, else the `last` folder's, the last file's. Empty is no choice. A
/// chosen folder gone (a drive unplugged, a shoot moved) is said in the
/// log and the last folder opened, so the launch is neither an empty
/// window nor the chooser over it, and so is one there and empty (a
/// card's folder emptied after each import). A chosen folder with no
/// frames of its own but folders in it is handed back bare for the
/// caller to settle.
pub fn start_listing<T>(
    chosen: &str,
    last: Option<&std::path::Path>,
    list: impl Fn(&std::path::Path) -> Option<Vec<T>>,
) -> Start<T> {
    let listed = |dir: &std::path::Path| list(dir).filter(|frames| !frames.is_empty());
    if !chosen.is_empty() {
        let dir = std::path::Path::new(chosen);
        if !dir.is_dir() {
            tracing::info!("start folder {chosen} is not there; the last folder");
        } else if let Some(frames) = listed(dir) {
            return Start::Frames(frames);
        } else if holds_folders(dir) {
            return Start::Bare(dir.to_path_buf());
        } else {
            tracing::info!("start folder {chosen} has no frames; the last folder");
        }
    }
    match last.and_then(listed) {
        Some(frames) => Start::Frames(frames),
        None => Start::Nothing,
    }
}

/// Whether `dir` holds a folder a walk goes into: not hidden (no dot
/// to its name) and not another program's package. The listing stops
/// at the first; one that cannot be read holds none.
fn holds_folders(dir: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        !greycard_core::decode::is_passed_over(std::path::Path::new(&e.file_name()))
            && e.file_type()
                .is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()))
    })
}

/// Actions renamed since a build that stored rebinds under the old
/// name, old to new: V's was "compare" while it opened Compare.
const KEYS_RENAMED: [(&str, &str); 1] = [("compare", "black-white")];

/// The `keys` of a file edited by hand: each string kept, anything
/// else logged and left out, so one bad value never costs the rest of
/// the file its settings. An action stored under its old name
/// ([`KEYS_RENAMED`]) is read under its new one, unless the file has
/// that too.
fn keys_leniently<'de, D>(d: D) -> Result<std::collections::BTreeMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(d)?;
    let mut out = std::collections::BTreeMap::new();
    match value {
        serde_json::Value::Object(map) => {
            for (id, v) in map {
                match v {
                    serde_json::Value::String(chord) => {
                        out.insert(id, chord);
                    }
                    other => {
                        tracing::warn!("settings: keys: {id:?} is {other}, not a chord; left out")
                    }
                }
            }
        }
        serde_json::Value::Null => {}
        other => tracing::warn!("settings: keys is {other}, not a map of chords; left out"),
    }
    for (old, new) in KEYS_RENAMED {
        if let Some(chord) = out.remove(old) {
            out.entry(new.to_string()).or_insert(chord);
        }
    }
    Ok(out)
}

/// The sync sheet's three relative choices: on, a frame is shifted
/// from its own value; off, set to the source's. All off by default,
/// which is the sync every earlier build ran.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncShift {
    pub temperature: bool,
    pub tint: bool,
    pub exposure: bool,
}

/// How many scopes' unchecked groups the match sheet remembers.
pub const MATCH_SCOPES: usize = 40;

/// The groups left unchecked on the camera match's sheet for one
/// scope: `"library"`, or a folder's canonical path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchChoice {
    pub scope: String,
    /// The groups' look names.
    pub unchecked: Vec<String>,
}

/// The groups left unchecked for `scope`; none when it was never
/// seen, which checks every group.
pub fn unchecked_for(list: &[MatchChoice], scope: &str) -> Vec<String> {
    list.iter()
        .find(|c| c.scope == scope)
        .map(|c| c.unchecked.clone())
        .unwrap_or_default()
}

/// Keep `unchecked` as the choice for `scope`: moved to the front, the
/// list cut to [`MATCH_SCOPES`]; a scope with everything checked keeps
/// nothing, since that is what an unseen one is.
pub fn remember_unchecked(list: &mut Vec<MatchChoice>, scope: &str, unchecked: Vec<String>) {
    list.retain(|c| c.scope != scope);
    if !unchecked.is_empty() {
        list.insert(
            0,
            MatchChoice {
                scope: scope.to_string(),
                unchecked,
            },
        );
    }
    list.truncate(MATCH_SCOPES);
}

/// What the import sheet keeps for next time. The source is not
/// among them: a card is looked for afresh each time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportChoices {
    pub destination: String,
    pub subfolder: String,
    pub name: String,
    /// Empty for none.
    pub backup: String,
    /// The develop preset by name, empty for none.
    pub preset: String,
    /// Which files it takes, by `import::Kinds`'s key: "All" or
    /// "Raws".
    pub kinds: String,
}

impl Default for ImportChoices {
    fn default() -> Self {
        Self {
            destination: String::new(),
            subfolder: "{date}".into(),
            name: "{name}".into(),
            backup: String::new(),
            preset: String::new(),
            kinds: crate::import::Kinds::ALL.into(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shared: Shared::default(),
            export_last_folder: String::new(),
            export_profiles: Vec::new(),
            exported: false,
            export_reveal_done: false,
            export_recent_presets: Vec::new(),
            edit_in: Vec::new(),
            scope: crate::scope::Scope::default().name().into(),
            curve_mode: "Point".into(),
            warn_shadows: false,
            warn_highlights: false,
            peaking: false,
            head_folded: false,
            proof_profile: crate::export::Space::Srgb.name().into(),
            proof_intent: crate::display::ProofIntent::default().name().into(),
            gamut_warning: false,
            display_profile: "System".into(),
            monitor_pinned: String::new(),
            canvas_color: crate::render::CANVAS_NAMES[0].into(),
            mat: false,
            zoom_fill: false,
            user_zoom: None,
            actual_pixels: false,
            keep_zoom: false,
            collapsed: Vec::new(),
            unfolded: Vec::new(),
            section_orders: Default::default(),
            shares: Default::default(),
            one_section: false,
            strip_centered: false,
            grid_cell: crate::grid::CELL,
            grid_wheel: true,
            info_expanded: false,
            metadata_fields: String::new(),
            lightbox_across: crate::lightbox::ACROSS,
            range_sample: crate::panel::viewport::SAMPLE_SIZES[0],
            hide_left: false,
            hide_right: false,
            hide_strip: false,
            hide_grid_strip: false,
            sidebars: Default::default(),
            bars: Default::default(),
            tab_kept_strip: false,
            tab_kept_grid_strip: false,
            library_right_set: None,
            left_width: None,
            right_width: None,
            strip_photo: None,
            mask_rows: None,
            strip_look: StripLook::default(),
            grid_look: GridLook::default(),
            cull_move_on: false,
            rating_key_clears: false,
            loupe_cull: false,
            cull_developed: false,
            menu_bar_shown: false,
            lenses_declined: false,
            models_asked: false,
            rawtherapee_answered: Vec::new(),
            preset_favorites: Vec::new(),
            preset_folds: Vec::new(),
            recent_folders: Vec::new(),
            recent_collections: Vec::new(),
            start_folder: String::new(),
            last_grid: false,
            start_view: String::new(),
            filter_bar: true,
            filter_columns: Vec::new(),
            filter_tabs: Vec::new(),
            filter_tabs_loupe: Vec::new(),
            folder_tree_subfolders: false,
            open_folder: String::new(),
            made_folders: Vec::new(),
            profiles_all_cameras: false,
            thumb_cache_mb: greycard_library::thumbs::DEFAULT_CAP / (1024 * 1024),
            preview_cache_mb: greycard_library::thumbs::DEFAULT_PREVIEW_CAP / (1024 * 1024),
            network_poll_minutes: 10,
            import: ImportChoices::default(),
            filter: crate::filter::Saved::default(),
            sort: crate::sort::Kept::default(),
            update: crate::update::Kept::default(),
            match_unchecked: Vec::new(),
            sync_shift: SyncShift::default(),
            crop_start: "Original".into(),
            crop_last: "Free".into(),
            crop_last_portrait: None,
            crop_saved_aspects: Vec::new(),
            crop_overlay: "Thirds".into(),
            crop_overlay_turn: 0,
            fill_choice: String::new(),
            object_fine: false,
            subject_fine: false,
            ui_scale: 100,
            ui_scale_system: 0.0,
            keys: std::collections::BTreeMap::new(),
            settings_category: CATEGORIES[0].into(),
            theme: THEMES[0].into(),
            scroll_bars: SCROLL_BARS[0].into(),
            double_click: DOUBLE_CLICK[0].into(),
            library_return: LIBRARY_RETURN[0].into(),
            side_buttons: SIDE_BUTTONS[0].into(),
            scroll_bar_size: SCROLL_BAR_SIZES[0].into(),
            language: String::new(),
            windows: Default::default(),
        }
    }
}

/// How many folders Recently opened keeps.
pub const RECENT_FOLDERS: usize = 10;

/// `folder` opened: put at the front of `list`, taken from wherever
/// it was further down, and the list cut to [`RECENT_FOLDERS`].
pub fn push_recent(list: &mut Vec<String>, folder: &str) {
    list.retain(|f| f != folder);
    list.insert(0, folder.to_string());
    list.truncate(RECENT_FOLDERS);
}

#[cfg(test)]
thread_local! {
    /// The settings file this thread's test uses, none by default.
    static TEST_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Point this thread's settings at `path` (`None` for no file).
#[cfg(test)]
pub(crate) fn use_file(path: Option<PathBuf>) {
    TEST_PATH.with(|p| *p.borrow_mut() = path);
}

/// The user's file, by the rule a headless export and the command
/// line read it by (`greycard_engine::settings::path`).
pub fn path() -> Option<PathBuf> {
    // A test never reads or writes the user's settings: no file, so
    // the defaults, unless the test sets a scratch path of its own.
    #[cfg(test)]
    return TEST_PATH.with(|p| p.borrow().clone());
    #[cfg(not(test))]
    greycard_engine::settings::path()
}

/// This install's opaque id ([`greycard_edit::sync::install`]), the one
/// a sidecar's `head_at` carries in place of the machine's name: kept in
/// `install-id` beside the settings file, made at random the first time
/// and never again. None with no configuration directory (and in a
/// test, which has none), or when the file cannot be written.
pub fn install_id() -> Option<String> {
    install_id_at(&path()?.with_file_name("install-id"))
}

/// The id kept in `file`, made if there is none. Two instances starting
/// at once both end on the one that landed first: a new id is written
/// whole beside the file and linked into place only if the file is
/// absent, and the file is read again after. Where the file system
/// makes no links (FAT, exFAT, some shares), the file is made only if
/// absent and written in place, and an instance that finds it made
/// waits a moment for the other's write before taking it.
fn install_id_at(file: &Path) -> Option<String> {
    let read = || {
        let bytes = greycard_core::fs::read_regular(file, MOST_FILE).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let id = text.trim();
        (id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit())).then(|| id.to_string())
    };
    if let Some(id) = read() {
        return Some(id);
    }
    let id = greycard_edit::sync::new_install_id();
    let line = format!("{id}\n");
    let kept = (|| {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let whole = file.with_file_name(format!("install-id.{id}.new"));
        {
            use std::io::Write as _;
            let mut f = std::fs::File::create(&whole)?;
            f.write_all(line.as_bytes())?;
            greycard_core::fs::sync_file(&f, &whole, true)?;
        }
        let linked = link(&whole, file);
        let _ = std::fs::remove_file(&whole);
        let made = match linked {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                // No links here: made only if absent, in place.
                use std::io::Write as _;
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(file)
                {
                    Ok(mut f) => {
                        f.write_all(line.as_bytes())?;
                        greycard_core::fs::sync_file(&f, file, true)?;
                        true
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        // Another instance's, which may be mid-write.
                        for _ in 0..20 {
                            if read().is_some() {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        false
                    }
                    Err(e) => return Err(e),
                }
            }
            other => other.is_ok(),
        };
        // Another instance's id, or a file that will not read: only the
        // second is replaced.
        if !made && read().is_none() {
            greycard_edit::replace_synced(file, line.as_bytes())?;
        }
        Ok(())
    })();
    if let Err(e) = kept {
        tracing::warn!("{}: install id not kept: {e}", file.display());
        return None;
    }
    read()
}

#[cfg(test)]
thread_local! {
    /// This thread's file system makes no links: for the tests.
    static NO_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`std::fs::hard_link`], or in a test the error a file system with no
/// links gives.
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if NO_LINKS.get() {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    std::fs::hard_link(from, to)
}

impl Settings {
    /// What was left last time, or the defaults.
    pub fn load() -> Self {
        path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    /// The start's read: the settings, and whether the file would not
    /// parse and was set aside, so the close knows the defaults it
    /// holds are no one's choice. After one that would not read,
    /// `change_at` writes nothing to it for the whole run.
    pub fn load_at_start() -> (Self, bool) {
        let Some(path) = path() else {
            return Default::default();
        };
        let (settings, found) = Self::read(&path, true);
        if found == Found::Unread
            && let Ok(mut u) = UNREAD.lock()
        {
            u.insert(path);
        }
        (settings, found == Found::SetAside)
    }

    /// The file as a run that writes none reads it (a headless import
    /// or export): one that will not parse is the defaults, with a
    /// warning, and left where it is for the window's next start.
    pub fn load_untouched() -> Self {
        path().map(|p| Self::read(&p, false).0).unwrap_or_default()
    }

    /// A test's write of the whole file; the run's go by `change`.
    #[cfg(test)]
    pub fn save(&self) {
        if let Some(path) = path() {
            self.save_to(&path);
        }
    }

    /// The file, or the defaults: a file that is not there is the
    /// first run, and says nothing; one that will not parse is set
    /// aside (`read`).
    pub fn load_from(path: &std::path::Path) -> Self {
        Self::read(path, true).0
    }

    /// Change the user's file: the one way a field is written as it
    /// changes (`change_at`). The settings as changed come back, the
    /// defaults changed when there is no file.
    pub fn change(change: impl FnOnce(&mut Self)) -> Self {
        match path() {
            Some(path) => Self::change_at(&path, change),
            None => {
                let mut settings = Self::default();
                change(&mut settings);
                settings
            }
        }
    }

    /// Read the file at `path`, change it, and write it back when the
    /// change changed something. A file that will not parse was set
    /// aside by the read, so what is written is the defaults and the
    /// change, never over what the user had. One that would not read
    /// may be whole, so nothing is written: not now, nor in a run whose
    /// start could not read it, since the window's lists and choices
    /// are then the defaults even once the file reads again.
    pub fn change_at(path: &std::path::Path, change: impl FnOnce(&mut Self)) -> Self {
        let (read, found) = Self::read(path, true);
        let mut changed = read.clone();
        change(&mut changed);
        if changed == read {
            return changed;
        }
        if found == Found::Unread || UNREAD.lock().is_ok_and(|u| u.contains(path)) {
            let why = if found == Found::Unread {
                "would not read"
            } else {
                "would not read at the start"
            };
            let said = format!(
                "settings {}: a change not saved, the file {why}",
                path.display()
            );
            // Every landed develop comes here: warned of once.
            if first(&SKIPPED, path) {
                tracing::warn!("{said}");
            } else {
                tracing::debug!("{said}");
            }
            return changed;
        }
        changed.save_to(path);
        changed
    }

    /// The file, and how it was found. None there is the
    /// defaults; one that will not read is the defaults, with a
    /// warning, since they then appear from nowhere. One that will not
    /// parse is moved aside as `.json.bad` (`aside`), over an older
    /// one, so no write of this run's can put a typo out of reach.
    fn read(path: &std::path::Path, aside: bool) -> (Self, Found) {
        let bytes = match greycard_core::fs::read_regular(path, MOST_FILE) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Default::default(),
            Err(e) => {
                if first(&FAILED, path) {
                    tracing::warn!("settings {}: {e}; defaults", path.display());
                } else {
                    tracing::debug!("settings {}: {e}; defaults", path.display());
                }
                return (Self::default(), Found::Unread);
            }
        };
        let e = match serde_json::from_slice::<Self>(&bytes) {
            Ok(mut settings) => {
                settings.carry_start_view();
                return (settings, Found::AsIs);
            }
            Err(e) => e,
        };
        if !aside {
            tracing::warn!("settings {}: {e}; defaults", path.display());
            return Default::default();
        }
        // A link is left pointing where it did: what it points at is
        // copied aside, and the next change is written through it.
        let aside = path.with_extension("json.bad");
        let kept = if path.is_symlink() {
            std::fs::copy(path, &aside).map(drop)
        } else {
            std::fs::rename(path, &aside)
        };
        match kept {
            Ok(()) => tracing::warn!(
                "settings {}: {e}; kept as {}, defaults",
                path.display(),
                aside.display()
            ),
            Err(r) => tracing::warn!(
                "settings {}: {e}; not kept as {}: {r}; defaults",
                path.display(),
                aside.display()
            ),
        }
        (Self::default(), Found::SetAside)
    }

    /// An earlier build's `start_view` carried over: "Library" opens the
    /// next launch on the grid, as it chose, until the window closes
    /// elsewhere. Those builds never wrote `last_grid`, and this one
    /// never writes `start_view`, so a file holds one or the other.
    fn carry_start_view(&mut self) {
        if std::mem::take(&mut self.start_view) == "Library" {
            self.last_grid = true;
        }
    }

    /// Whether this process has written the file at `path`: the close
    /// holds off on a file set aside at the start only until one has.
    pub fn written(path: &std::path::Path) -> bool {
        WRITTEN
            .lock()
            .is_ok_and(|w| w.contains(&path.to_path_buf()))
    }

    pub fn save_to(&self, path: &std::path::Path) {
        let asked = path;
        let text = match serde_json::to_string_pretty(self) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("settings not saved: {e}");
                return;
            }
        };
        // A symlinked file is written where it points, and stays a link.
        let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(dir) = path.parent()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            tracing::warn!("settings directory {}: {e}", dir.display());
            return;
        }
        // Whole and on the disk before it takes the old one's place: a
        // process ended, or a machine gone down, mid-write leaves the
        // old settings. Under a name of this write's own, so two windows
        // never write into one; with the old file's permissions. On the
        // window's thread, so nothing may call this per frame or per
        // step of a drag: the choices go by a tick (`CHOICES_EVERY`).
        match greycard_edit::rewrite_synced(path, text.as_bytes()) {
            Ok(()) => {
                if let Ok(mut w) = WRITTEN.lock() {
                    w.insert(asked.to_path_buf());
                }
            }
            Err(e) => {
                tracing::warn!("settings not saved to {}: {e}", path.display());
            }
        }
    }
}

/// How `Settings::read` found the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Found {
    /// Read, not there, or broken and left where it is.
    #[default]
    AsIs,
    /// It would not parse and was moved aside.
    SetAside,
    /// It is there, or may be, and would not read.
    Unread,
}

/// The settings files the start could not read (`Settings::change_at`).
static UNREAD: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// The settings files a change was not saved to, and those a read
/// failed on, each warned of once (`first`).
static SKIPPED: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
static FAILED: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Whether `path` is new to `said`, and in it from now on.
fn first(said: &std::sync::Mutex<std::collections::BTreeSet<PathBuf>>, path: &Path) -> bool {
    said.lock().is_ok_and(|mut s| s.insert(path.to_path_buf()))
}

/// The settings files this process has written (`Settings::written`).
static WRITTEN: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::{ExportPreset, Sheet};

    /// A settings file that is a link is written where it points, and
    /// stays a link.
    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_written_through_the_link() {
        let dir = crate::testing::scratch_dir("settings-link");
        let (real, link) = (dir.join("real.json"), dir.join("settings.json"));
        Settings::default().save_to(&real);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mine = Settings {
            canvas_color: crate::render::CANVAS_NAMES[1].into(),
            ..Settings::default()
        };
        mine.save_to(&link);
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(Settings::load_from(&real), mine);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A save that a full disk cuts short leaves the settings as they
    /// were, readable, and nothing beside them; a process killed in the
    /// middle of one leaves a file nothing reads.
    #[test]
    fn a_failed_save_leaves_the_settings_as_they_were() {
        let dir = crate::testing::scratch_dir("settings-fails");
        let file = dir.join("settings.json");
        let was = Settings::change_at(&file, |s| s.ui_scale = 125);
        greycard_edit::fail_next_write(true);
        Settings::change_at(&file, |s| s.ui_scale = 150);
        assert!(!greycard_edit::fail_next_write(false), "it was tried");
        assert_eq!(Settings::load_from(&file), was);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::write(dir.join(".~settings.json.4242-0.tmp"), "{\"ui_").unwrap();
        assert_eq!(Settings::load_from(&file), was);
        let now = Settings::change_at(&file, |s| s.ui_scale = 150);
        assert_eq!(Settings::load_from(&file), now);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A pipe in the settings' place is the defaults at once, and stays:
    /// nothing is written over a file that was not read.
    #[cfg(unix)]
    #[test]
    fn a_pipe_in_the_settings_place_is_refused() {
        let dir = crate::testing::scratch_dir("settings-pipe");
        let (file, path) = (dir.join("settings.json"), dir.join("settings.json"));
        let read = move || Settings::load_from(&path) == Settings::default();
        assert!(greycard_core::testing::read_of_a_pipe(&file, read));
        assert!(file.symlink_metadata().is_ok());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file that will not parse is moved aside, over an older one,
    /// and read as the defaults; a change then writes the defaults and
    /// the change, and one that changes nothing writes nothing.
    #[test]
    fn a_broken_file_is_kept_aside_and_only_a_change_writes() {
        let dir = crate::testing::scratch_dir("settings-aside");
        let (file, aside) = (dir.join("settings.json"), dir.join("settings.json.bad"));
        std::fs::write(&aside, "older").unwrap();
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&file), Settings::default());
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{ not json");
        assert!(!file.exists());
        Settings::change_at(&file, |s| s.warn_shadows = Settings::default().warn_shadows);
        assert!(!file.exists(), "a change of nothing wrote");
        let changed = Settings::change_at(&file, |s| s.warn_shadows = !s.warn_shadows);
        assert_eq!(Settings::load_from(&file), changed);
        assert_eq!(
            changed,
            Settings {
                warn_shadows: !Settings::default().warn_shadows,
                ..Settings::default()
            }
        );
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{ not json");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file that is there and will not read is left as it is by a
    /// change, which comes back made over the defaults.
    #[cfg(unix)]
    #[test]
    fn a_file_that_will_not_read_is_never_written_over() {
        let dir = crate::testing::scratch_dir("settings-unread");
        let file = dir.join("settings.json");
        let kept = deny(&file);
        let changed = Settings::change_at(&file, |s| s.ui_scale = 125);
        assert_eq!(changed.ui_scale, 125);
        allow(&file);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), kept);
        // It reads again: the next change is written over it.
        Settings::change_at(&file, |s| s.ui_scale = 125);
        let read = Settings::load_from(&file);
        assert_eq!((read.ui_scale, read.language.as_str()), (125, "fr"));
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file the start could not read is not written by that run, even
    /// once it reads: what the window holds is the defaults.
    #[cfg(unix)]
    #[test]
    fn a_file_unread_at_the_start_is_left_for_the_run() {
        let dir = crate::testing::scratch_dir("settings-unread-start");
        let file = dir.join("settings.json");
        let kept = deny(&file);
        use_file(Some(file.clone()));
        assert_eq!(Settings::load_at_start(), (Settings::default(), false));
        allow(&file);
        let changed = Settings::change(|s| s.ui_scale = 125);
        assert_eq!((changed.ui_scale, changed.language.as_str()), (125, "fr"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), kept);
        // The read and the skipped save have each been warned of.
        assert!(!first(&FAILED, &file) && !first(&SKIPPED, &file));
        use_file(None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A settings file with French chosen, then a link to itself put in
    /// its place, which no read follows, root's included: what it held.
    #[cfg(unix)]
    fn deny(file: &Path) -> String {
        let mine = Settings {
            language: "fr".into(),
            ..Settings::default()
        };
        mine.save_to(file);
        // rename allowed: Unix only, on a scratch file no pool or worker holds
        std::fs::rename(file, file.with_extension("held")).unwrap();
        std::os::unix::fs::symlink(file, file).unwrap();
        let e = std::fs::read(file).unwrap_err();
        assert_ne!(e.kind(), std::io::ErrorKind::NotFound);
        std::fs::read_to_string(file.with_extension("held")).unwrap()
    }

    /// The file put back as `deny` found it, if nothing took its place.
    #[cfg(unix)]
    fn allow(file: &Path) {
        assert!(file.is_symlink(), "the unread file was written over");
        // rename allowed: Unix only, on a scratch file no pool or worker holds
        std::fs::rename(file.with_extension("held"), file).unwrap();
    }

    /// The install id is made once, at random, kept beside the settings
    /// and read back the same; it is nothing of the machine's name (§724).
    /// With no settings file, as a test has, there is none.
    #[test]
    fn the_install_id_is_made_once_and_kept() {
        use_file(None);
        assert_eq!(install_id(), None);
        let dir = crate::testing::scratch_dir("settings-install");
        use_file(Some(dir.join("settings.json")));
        let id = install_id().expect("made");
        assert!(id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(install_id().as_deref(), Some(id.as_str()), "kept");
        assert_eq!(
            std::fs::read_to_string(dir.join("install-id"))
                .unwrap()
                .trim(),
            id
        );
        assert!(
            !id.contains(&greycard_edit::sync::host()) || greycard_edit::sync::host().is_empty()
        );
        use_file(None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Instances starting at once all take the one id, and leave no
    /// half-written file beside it, on a file system that links and on
    /// one that does not.
    #[test]
    fn instances_starting_at_once_share_one_install_id() {
        install_race("settings-install-race", false);
        install_race("settings-install-nolink", true);
    }

    fn install_race(name: &str, no_links: bool) {
        let dir = crate::testing::scratch_dir(name);
        let file = dir.join("install-id");
        let start = std::sync::Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (file, start) = (file.clone(), start.clone());
                std::thread::spawn(move || {
                    NO_LINKS.set(no_links);
                    start.wait();
                    install_id_at(&file)
                })
            })
            .collect();
        let ids: Vec<_> = threads
            .into_iter()
            .map(|t| t.join().unwrap().expect("an id"))
            .collect();
        assert!(ids.iter().all(|i| *i == ids[0]), "{ids:?}");
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("install-id")]);
        // A file that will not read is replaced, once.
        std::fs::write(&file, "not an id\n").unwrap();
        NO_LINKS.set(no_links);
        let fresh = install_id_at(&file).expect("replaced");
        NO_LINKS.set(false);
        assert_ne!(fresh, ids[0]);
        assert_eq!(install_id_at(&file).as_deref(), Some(fresh.as_str()));
        crate::testing::remove_dir_retry(&dir);
    }

    /// White, the fifth canvas, is kept by its name and read back as
    /// the fifth choice, which the shader paints white.
    #[test]
    fn a_white_canvas_round_trips() {
        let dir = crate::testing::scratch_dir("settings-white");
        let file = dir.join("settings.json");
        let mine = Settings {
            canvas_color: "White".into(),
            ..Settings::default()
        };
        mine.save_to(&file);
        let read = Settings::load_from(&file);
        assert_eq!(read, mine);
        let choice = crate::render::canvas_choice(&read.canvas_color);
        assert_eq!(choice, 4);
        assert_eq!(crate::render::canvas_name(choice), "White");
        assert_eq!(crate::render::canvas_rgb(choice), [1.0; 3]);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The actual pixels switch round-trips through the file, and a file from
    /// before it reads off, the view smooth past 100%.
    #[test]
    fn the_actual_pixels_switch_round_trips() {
        let dir = crate::testing::scratch_dir("settings-blocks");
        let file = dir.join("settings.json");
        let mine = Settings {
            actual_pixels: true,
            ..Settings::default()
        };
        mine.save_to(&file);
        assert!(Settings::load_from(&file).actual_pixels);
        assert!(!Settings::default().actual_pixels);
        let read: Settings = serde_json::from_str(r#"{"ui_scale": 150}"#).unwrap();
        assert!(!read.actual_pixels);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn zoom_fill_and_user_zoom_round_trip() {
        let dir = crate::testing::scratch_dir("settings-zoom-fill");
        let file = dir.join("settings.json");
        let mine = Settings {
            zoom_fill: true,
            user_zoom: Some(2.0),
            ..Settings::default()
        };
        mine.save_to(&file);
        let read = Settings::load_from(&file);
        assert!(read.zoom_fill);
        assert_eq!(read.user_zoom, Some(2.0));
        assert!(!Settings::default().zoom_fill);
        assert_eq!(Settings::default().user_zoom, None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The switch to keep the selected frame centered in the filmstrip
    /// round-trips through the file, and a file from before it reads
    /// off, the strip moving the least.
    #[test]
    fn the_strip_centered_switch_round_trips() {
        let dir = crate::testing::scratch_dir("settings-strip-centered");
        let file = dir.join("settings.json");
        let mine = Settings {
            strip_centered: true,
            ..Settings::default()
        };
        mine.save_to(&file);
        assert!(Settings::load_from(&file).strip_centered);
        assert!(!Settings::default().strip_centered);
        let read: Settings = serde_json::from_str(r#"{"ui_scale": 150}"#).unwrap();
        assert!(!read.strip_centered);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The switch to keep the zoom between frames round-trips through
    /// the file, and a file from before it reads off, each frame opening
    /// fitted.
    #[test]
    fn the_keep_zoom_switch_round_trips() {
        let dir = crate::testing::scratch_dir("settings-keep-zoom");
        let file = dir.join("settings.json");
        let mine = Settings {
            keep_zoom: true,
            ..Settings::default()
        };
        mine.save_to(&file);
        assert!(Settings::load_from(&file).keep_zoom);
        assert!(!Settings::default().keep_zoom);
        let read: Settings = serde_json::from_str(r#"{"ui_scale": 150}"#).unwrap();
        assert!(!read.keep_zoom);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A good file changed keeps every field it held.
    #[test]
    fn a_change_keeps_the_rest_of_a_good_file() {
        let dir = crate::testing::scratch_dir("settings-change");
        let file = dir.join("settings.json");
        let mine = Settings {
            canvas_color: crate::render::CANVAS_NAMES[1].into(),
            ..Settings::default()
        };
        mine.save_to(&file);
        Settings::change_at(&file, |s| s.warn_shadows = !s.warn_shadows);
        let read = Settings::load_from(&file);
        assert_eq!(read.canvas_color, mine.canvas_color);
        assert_eq!(read.warn_shadows, !mine.warn_shadows);
        assert!(!dir.join("settings.json.bad").exists());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A broken file that is a link stays a link: what it points at is
    /// copied aside, and the change is written through it.
    #[cfg(unix)]
    #[test]
    fn a_broken_linked_file_stays_a_link() {
        let dir = crate::testing::scratch_dir("settings-aside-link");
        let (real, link) = (dir.join("real.json"), dir.join("settings.json"));
        std::fs::write(&real, "{ not json").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        Settings::change_at(&link, |s| s.warn_shadows = !s.warn_shadows);
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json.bad")).unwrap(),
            "{ not json"
        );
        assert_eq!(
            Settings::load_from(&real).warn_shadows,
            !Settings::default().warn_shadows
        );
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_settings_round_trip() {
        let sheet = Sheet {
            format: "PNG".into(),
            quality: 60.0,
            size: "2048".into(),
            custom: "3000".into(),
            enlarge: "1.5x".into(),
            space: "Display P3".into(),
            embed: false,
            sharpen: "High".into(),
            on_exists: "Skip".into(),
            subfolder: "export".into(),
            place: crate::sheet::IN_FOLDER.into(),
            name: "{date}_{seq:101}".into(),
            metadata: "None".into(),
            mark: "Image".into(),
            mark_text: "© x".into(),
            mark_image: "/home/x/logo.png".into(),
            mark_color: "Black".into(),
            mark_position: "Top left".into(),
            mark_size: 12.5,
            mark_margin: 3.0,
            mark_opacity: 40.0,
            border: true,
            border_width: 2.5,
            border_color: "Match".into(),
        };
        let mine = Settings {
            shared: Shared {
                export: sheet.clone(),
                export_presets: vec![
                    ExportPreset {
                        name: "Web".into(),
                        sheet: Sheet {
                            mark: "Text".into(),
                            ..sheet.clone()
                        },
                    },
                    ExportPreset {
                        name: "Print".into(),
                        sheet: Sheet::default(),
                    },
                ],
                export_preset: "Web".into(),
                xmp_sidecars: true,
                sidecars_in_folder: true,
                jpegs_apart: true,
                lens_on_new: false,
                default_preset: "Portraits/soft-agx.gcp".into(),
                last_file: "/home/x/Pictures/IMG_0001.CR3".into(),
                author: "Zoë Ångström".into(),
                copyright: "© 2026 Zoë Ångström".into(),
                models_folder: "/mnt/big drive/greycard models".into(),
            },
            scope: "Vector".into(),
            curve_mode: "Parametric".into(),
            warn_shadows: true,
            warn_highlights: false,
            peaking: true,
            head_folded: true,
            proof_profile: "/tmp/paper.icc".into(),
            proof_intent: "Relative".into(),
            gamut_warning: true,
            display_profile: "Adobe RGB".into(),
            monitor_pinned: "PA279CRV".into(),
            canvas_color: "Mid grey".into(),
            mat: true,
            zoom_fill: true,
            user_zoom: Some(2.0),
            actual_pixels: true,
            keep_zoom: true,
            collapsed: vec!["grain".into(), "demosaic".into()],
            unfolded: vec!["negative".into()],
            section_orders: Default::default(),
            shares: [("presets".to_string(), 1.5), ("history".to_string(), 0.5)].into(),
            one_section: true,
            strip_centered: true,
            grid_cell: 256.0,
            grid_wheel: false,
            info_expanded: true,
            metadata_fields: "exif-iptc".into(),
            lightbox_across: 5,
            range_sample: 21,
            hide_left: true,
            hide_right: false,
            hide_strip: true,
            hide_grid_strip: true,
            sidebars: [("develop".to_string(), [true, true])].into(),
            bars: Default::default(),
            tab_kept_strip: false,
            tab_kept_grid_strip: false,
            library_right_set: Some(true),
            left_width: Some(300.0),
            right_width: Some(420.0),
            strip_photo: Some(150.0),
            mask_rows: Some(4),
            strip_look: StripLook {
                layout: crate::strip::Tiling::Fitted,
                names: false,
                ratings: crate::look::RatingsAndFlagsDisplay::Hidden,
                marks: false,
                dividers: false,
            },
            grid_look: GridLook {
                names: false,
                ratings: crate::look::RatingsAndFlagsDisplay::Photo,
                marks: false,
                dividers: true,
            },
            cull_move_on: true,
            rating_key_clears: true,
            loupe_cull: true,
            cull_developed: true,
            menu_bar_shown: true,
            lenses_declined: true,
            models_asked: true,
            rawtherapee_answered: vec!["/home/x/Pictures/rt".into()],
            preset_favorites: vec!["warm.gcp".into(), "Film/portra.gcp".into()],
            preset_folds: vec!["group:Film".into()],
            export_last_folder: "/home/x/Pictures/out".into(),
            export_profiles: vec!["/home/x/profiles/paper.icc".into()],
            exported: true,
            export_reveal_done: true,
            export_recent_presets: vec!["Web".into(), "Print".into()],
            edit_in: vec![
                crate::edit_in::EditInApp::tiff("/Applications/Photoshop.app"),
                crate::edit_in::EditInApp::tiff("/usr/share/applications/gimp.desktop"),
                crate::edit_in::EditInApp {
                    path: "/opt/pureraw".into(),
                    takes: crate::edit_in::Takes::Raw,
                    ..Default::default()
                },
            ],
            recent_folders: vec!["/home/x/Pictures/b".into(), "/mnt/gone/a".into()],
            recent_collections: vec!["collection-b".into(), "collection-a".into()],
            start_folder: "~/Pictures/start".into(),
            last_grid: true,
            start_view: String::new(),
            filter_bar: false,
            filter_columns: vec!["iso".into(), "camera".into()],
            filter_tabs: vec!["attribute".into(), "metadata".into()],
            filter_tabs_loupe: vec!["text".into()],
            folder_tree_subfolders: true,
            open_folder: "/home/x/Pictures".into(),
            made_folders: vec!["/home/x/Pictures/b/new".into()],
            profiles_all_cameras: true,
            thumb_cache_mb: 1024,
            preview_cache_mb: 20000,
            network_poll_minutes: 30,
            import: ImportChoices {
                destination: "/home/x/Pictures".into(),
                subfolder: "{yyyy}/{date}".into(),
                name: "{date}-{seq}".into(),
                backup: "/mnt/backup".into(),
                preset: "Faded film".into(),
                kinds: "Raws".into(),
            },
            filter: crate::filter::Saved {
                stars: 3,
                exact: true,
                flags: vec![greycard_edit::meta::Flag::Pick],
                labels: vec![greycard_edit::meta::Label::Red],
                text: "harbor iso>=3200".into(),
                facets: [("camera".to_string(), vec!["Canon EOS R6m2".to_string()])]
                    .into_iter()
                    .collect(),
                not_flags: vec![greycard_edit::meta::Flag::Reject],
                not_labels: Vec::new(),
                not_facets: [("iso".to_string(), vec!["6400".to_string()])]
                    .into_iter()
                    .collect(),
            },
            sort: crate::sort::Kept {
                folder: Some("rating-desc".into()),
                roots: Some("capture".into()),
                collections: [("0123".to_string(), "hand".to_string())]
                    .into_iter()
                    .collect(),
            },
            update: crate::update::Kept {
                check: false,
                checked_at: 1_790_000_000,
                tag: "v0.1.4".into(),
                url: "https://github.com/jessolmstead/greycard/releases/tag/v0.1.4".into(),
                dismissed: "v0.1.3".into(),
            },
            match_unchecked: vec![MatchChoice {
                scope: "/home/x/Pictures/shoot".into(),
                unchecked: vec!["Canon EOS R6m2 Standard".into()],
            }],
            sync_shift: SyncShift {
                temperature: true,
                tint: false,
                exposure: true,
            },
            crop_start: "Last used".into(),
            crop_last: "Custom 7:3".into(),
            crop_last_portrait: Some(true),
            crop_saved_aspects: vec!["7:3".into(), "2.7:1".into()],
            crop_overlay: "Golden spiral".into(),
            crop_overlay_turn: 3,
            fill_choice: "Fast".into(),
            object_fine: true,
            subject_fine: true,
            ui_scale: 150,
            ui_scale_system: 1.25,
            keys: [("crop".to_string(), "Ctrl+R".to_string())]
                .into_iter()
                .collect(),
            settings_category: "Keys".into(),
            theme: "Light".into(),
            scroll_bars: "Stay".into(),
            double_click: "Develop".into(),
            library_return: "Grid".into(),
            side_buttons: "Frame".into(),
            scroll_bar_size: "Wide".into(),
            language: "fr".into(),
            windows: [(
                "main".to_string(),
                crate::window_fit::kept::Kept {
                    width: 1400.0,
                    height: 900.0,
                    at: Some([120.0, 80.0]),
                    maximized: true,
                    monitor: Some(crate::window_fit::kept::KeptMonitor {
                        name: "DP-1".into(),
                        x: 0,
                        y: 0,
                        width: 3840,
                        height: 2160,
                    }),
                    full_screen: true,
                    title_inside: true,
                },
            )]
            .into(),
        };
        let text = serde_json::to_string(&mine).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), mine);
    }

    #[test]
    fn a_file_from_another_version_keeps_what_it_knows() {
        // A field this version has dropped, and ones it has not
        // written yet: neither is a reason to lose the rest.
        let text = r#"{"export_quality": 60, "export_size": "1024", "grain_seed": 7}"#;
        let read: Settings = serde_json::from_str(text).unwrap();
        assert_eq!(read.shared.export.quality, 60.0);
        assert_eq!(read.shared.export.size, "1024");
        assert_eq!(
            read.shared.export.format,
            Settings::default().shared.export.format
        );
        assert_eq!(
            read.shared.export.mark,
            Settings::default().shared.export.mark
        );
        assert!(read.shared.export_presets.is_empty());
        assert_eq!(read.scope, Settings::default().scope);
        // A file from before Recently opened has an empty list.
        assert!(read.recent_folders.is_empty());
        // And from before the RawTherapee offer, nothing answered.
        assert!(read.rawtherapee_answered.is_empty());
        // And from before the favorites, none and nothing folded.
        assert!(read.preset_favorites.is_empty());
        assert!(read.preset_folds.is_empty());
        // And from before the folder tree, a folder's own frames.
        assert!(!read.folder_tree_subfolders);
        assert_eq!(read.open_folder, "");
        assert!(read.made_folders.is_empty());
        // And from before every camera's profiles, this camera's.
        assert!(!read.profiles_all_cameras);
        // And from before the previews' own cap, 8 GB of them.
        assert_eq!(read.preview_cache_mb, 8192);
        assert_eq!(read.thumb_cache_mb, 300);
        // And from before the network roots' timer, every ten minutes.
        assert_eq!(read.network_poll_minutes, 10);
        // A file from before the update check has it on.
        assert!(read.update.check);
        assert_eq!(read.update.checked_at, 0);
        // And from before the interface scale, the system's, none seen.
        assert_eq!(read.ui_scale, 100);
        assert_eq!(read.ui_scale_system, 0.0);
    }

    /// The interface scale is written like every other field, and read
    /// back from a file that has it, or the defaults from one without.
    #[test]
    fn the_interface_scale_is_written_and_read_back() {
        let text = serde_json::to_string(&Settings::default()).unwrap();
        assert!(text.contains(r#""ui_scale":100"#), "{text}");
        assert!(text.contains(r#""ui_scale_system":0.0"#), "{text}");
        let read: Settings =
            serde_json::from_str(r#"{"ui_scale": 175, "ui_scale_system": 2.0}"#).unwrap();
        assert_eq!((read.ui_scale, read.ui_scale_system), (175, 2.0));
        let dir =
            std::env::temp_dir().join(format!("greycard-settings-scale-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mine = Settings {
            ui_scale: 125,
            ui_scale_system: 1.5,
            ..Settings::default()
        };
        mine.save_to(&path);
        assert_eq!(Settings::load_from(&path), mine);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Redo moved is written and read back as any action is; a file
    /// from 0.12, with no line for it, leaves it at its defaults.
    #[test]
    fn redo_rebound_round_trips_and_an_older_file_keeps_its_defaults() {
        let mut map = crate::keys::Keymap::default();
        assert!(map.set("redo", "Ctrl+U"));
        let text = serde_json::to_string(&Settings {
            keys: map.saved(),
            ..Settings::default()
        })
        .unwrap();
        assert!(text.contains(r#""keys":{"redo":"Ctrl+U"}"#), "{text}");
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(crate::keys::Keymap::from_saved(&read.keys), map);
        let old: Settings =
            serde_json::from_str(r#"{"ui_scale": 150, "keys": {"undo": "Ctrl+U"}}"#).unwrap();
        let mut want = crate::keys::Keymap::default();
        assert!(want.set("undo", "Ctrl+U"));
        assert_eq!(crate::keys::Keymap::from_saved(&old.keys), want);
    }

    /// The keys rebound are under `keys`, only the ones moved: a file
    /// with none moved has no `keys` at all.
    #[test]
    fn the_rebound_keys_are_written_alone_under_one_key() {
        let text = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!text.contains(r#""keys""#), "{text}");
        let mut map = crate::keys::Keymap::default();
        assert!(map.set("crop", "Ctrl+R"));
        assert!(map.set("undo", "Ctrl+Z"), "its default: not moved");
        let mine = Settings {
            keys: map.saved(),
            ..Settings::default()
        };
        let text = serde_json::to_string(&mine).unwrap();
        assert!(text.contains(r#""keys":{"crop":"Ctrl+R"}"#), "{text}");
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(crate::keys::Keymap::from_saved(&read.keys), map);
        // An action bound to no key is kept as an empty chord.
        let mut none = map.clone();
        assert!(none.clear("previous-frame"));
        let text = serde_json::to_string(&Settings {
            keys: none.saved(),
            ..Settings::default()
        })
        .unwrap();
        assert!(
            text.contains(r#""keys":{"crop":"Ctrl+R","previous-frame":""}"#),
            "{text}"
        );
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(crate::keys::Keymap::from_saved(&read.keys), none);
        // A name that is no action and a chord that is none are left
        // out as the file is read, and the rest kept.
        let read: Settings =
            serde_json::from_str(r#"{"keys": {"crop": "Cmd+R", "fly": "F", "undo": "Shift+?"}}"#)
                .unwrap();
        assert_eq!(crate::keys::Keymap::from_saved(&read.keys), map);
        // A value that is no string, or a `keys` that is no map, loses
        // itself and nothing else.
        for text in [
            r#"{"ui_scale": 150, "keys": {"crop": 5, "undo": "Ctrl+U"}}"#,
            r#"{"ui_scale": 150, "keys": {"crop": null}}"#,
            r#"{"ui_scale": 150, "keys": null}"#,
            r#"{"ui_scale": 150, "keys": ["crop"]}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert!(read.keys.values().all(|c| c == "Ctrl+U"), "{text}");
        }
    }

    /// V rebound under its action's old name, "compare", keeps its
    /// chord under "black-white", and is written under that; a file
    /// with both keeps the new name's.
    #[test]
    fn a_key_rebound_under_an_old_name_is_kept() {
        let read: Settings = serde_json::from_str(r#"{"keys": {"compare": "Shift+B"}}"#).unwrap();
        let map = crate::keys::Keymap::from_saved(&read.keys);
        let mut want = crate::keys::Keymap::default();
        assert!(want.set("black-white", "Shift+B"));
        assert_eq!(map, want);
        let text = serde_json::to_string(&Settings {
            keys: map.saved(),
            ..Settings::default()
        })
        .unwrap();
        assert!(
            text.contains(r#""keys":{"black-white":"Shift+B"}"#),
            "{text}"
        );
        let read: Settings =
            serde_json::from_str(r#"{"keys": {"compare": "Shift+B", "black-white": "Shift+N"}}"#)
                .unwrap();
        assert_eq!(read.keys.len(), 1);
        assert_eq!(read.keys["black-white"], "Shift+N");
    }

    /// The sheet's category: a file without one opens at the first; a
    /// name that is no category, or a value that is no string, reads
    /// as the first and costs the rest of the file nothing.
    #[test]
    fn the_settings_category_is_read_leniently() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.settings_category, "Interface");
        let read: Settings = serde_json::from_str(r#"{"settings_category": "About"}"#).unwrap();
        assert_eq!(read.settings_category, "About");
        for text in [
            r#"{"ui_scale": 150, "settings_category": "Colours"}"#,
            r#"{"ui_scale": 150, "settings_category": 3}"#,
            r#"{"ui_scale": 150, "settings_category": null}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert_eq!(read.settings_category, "Interface", "{text}");
        }
        assert_eq!(category_named("Editing"), "Editing");
        assert_eq!(category_named("keys"), "Interface");
    }

    /// The start folder and the filter bar's switch: a file without
    /// them is the last folder and the bar shown; a value of the wrong
    /// kind reads as the same and costs the rest of the file nothing.
    #[test]
    fn the_start_folder_and_the_filter_bar_are_read_leniently() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.start_folder, "");
        assert!(read.filter_bar);
        let read: Settings =
            serde_json::from_str(r#"{"start_folder": "/p/start", "filter_bar": false}"#).unwrap();
        assert_eq!(read.start_folder, "/p/start");
        assert!(!read.filter_bar);
        for text in [
            r#"{"ui_scale": 150, "start_folder": 3, "filter_bar": "no"}"#,
            r#"{"ui_scale": 150, "start_folder": null, "filter_bar": null}"#,
            r#"{"ui_scale": 150, "start_folder": ["/p"], "filter_bar": 0}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert_eq!(read.start_folder, "", "{text}");
            assert!(read.filter_bar, "{text}");
        }
        // The folder open is read the same way.
        let read: Settings =
            serde_json::from_str(r#"{"ui_scale": 150, "open_folder": 3}"#).unwrap();
        assert_eq!((read.ui_scale, read.open_folder.as_str()), (150, ""));
    }

    /// The Export menu's recent presets: a list's names kept, anything
    /// else in it left out, and a value that is no list reads as none,
    /// at no cost to the rest of the file.
    #[test]
    fn the_recent_export_presets_are_read_leniently() {
        let read: Settings =
            serde_json::from_str(r#"{"export_recent_presets": ["Web", "Print"]}"#).unwrap();
        assert_eq!(read.export_recent_presets, ["Web", "Print"]);
        let read: Settings =
            serde_json::from_str(r#"{"ui_scale": 150, "export_recent_presets": ["Web", 3, null]}"#)
                .unwrap();
        assert_eq!(read.ui_scale, 150);
        assert_eq!(read.export_recent_presets, ["Web"]);
        for text in [
            r#"{"ui_scale": 150, "export_recent_presets": "Web"}"#,
            r#"{"ui_scale": 150, "export_recent_presets": null}"#,
            r#"{"ui_scale": 150, "export_recent_presets": {"Web": 1}}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert!(read.export_recent_presets.is_empty(), "{text}");
        }
    }

    /// Where the last run left off: kept, and a file without it opens
    /// as before it, off the grid. An earlier build's `start_view` is
    /// read at no cost to the rest of the file, and never written.
    #[test]
    fn the_last_grid_is_kept_and_an_old_start_view_is_not_written() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert!(!read.last_grid);
        let mine = Settings {
            last_grid: true,
            ..Settings::default()
        };
        let text = serde_json::to_value(&mine).unwrap();
        assert_eq!(text["last_grid"], true);
        assert!(text.get("start_view").is_none());
        let read: Settings = serde_json::from_value(text).unwrap();
        assert!(read.last_grid);
        let read: Settings = serde_json::from_str(
            r#"{"ui_scale": 150, "start_view": "Library", "last_grid": true}"#,
        )
        .unwrap();
        assert_eq!(read.ui_scale, 150);
        assert!(read.last_grid);
    }

    /// An earlier build's Start in of Library opens the next launch on
    /// the grid, its Loupe as before; the first write leaves the old
    /// field out and keeps what it seeded.
    #[test]
    fn an_old_start_view_of_library_seeds_the_last_grid() {
        let dir = crate::testing::scratch_dir("settings-start-view");
        let file = dir.join("settings.json");
        std::fs::write(&file, r#"{"ui_scale": 150, "start_view": "Loupe"}"#).unwrap();
        assert!(!Settings::load_from(&file).last_grid);
        std::fs::write(&file, r#"{"ui_scale": 150, "start_view": "Library"}"#).unwrap();
        let read = Settings::load_from(&file);
        assert!(read.last_grid);
        assert_eq!(read.ui_scale, 150);
        let changed = Settings::change_at(&file, |s| s.ui_scale = 125);
        assert!(changed.last_grid);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("start_view"), "{text}");
        assert!(Settings::load_from(&file).last_grid);
        // Closed elsewhere since, the grid is not brought back.
        Settings::change_at(&file, |s| s.last_grid = false);
        assert!(!Settings::load_from(&file).last_grid);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The first view: Library's grid where the last run left it, or
    /// when the command line asks; never over a file named or a run
    /// its flags own.
    #[test]
    fn a_launch_opens_where_the_last_left_off_unless_a_file_is_named() {
        assert!(!opens_on_library(false, false, false, false));
        assert!(opens_on_library(false, true, false, false));
        assert!(!opens_on_library(false, true, true, false));
        assert!(!opens_on_library(false, true, false, true));
        assert!(opens_on_library(true, false, true, false));
    }

    /// The Edit in apps: an earlier build's one app, a string, reads
    /// as a list of it and is written back as a list; an empty string
    /// is none; a list keeps its order; anything else is none, or left
    /// out of a list, at no cost to the rest of the file.
    fn tiff(path: &str) -> crate::edit_in::EditInApp {
        crate::edit_in::EditInApp::tiff(path)
    }

    /// What a build before raw apps makes of a list written here: 0.13.1's
    /// own reader takes the paths and leaves the objects out, and its
    /// next save writes the paths alone, which read here as the TIFF
    /// apps they were. A list of plain TIFF apps goes through it whole.
    #[test]
    fn an_older_build_reads_the_paths_of_the_edit_in_apps() {
        // `apps_leniently` as 0.13.1 has it.
        fn older(v: serde_json::Value) -> Vec<String> {
            match v {
                serde_json::Value::String(s) if s.is_empty() => Vec::new(),
                serde_json::Value::String(s) => vec![s],
                serde_json::Value::Array(list) => {
                    let mut apps: Vec<String> = Vec::new();
                    for v in list {
                        if let serde_json::Value::String(s) = v
                            && !s.is_empty()
                            && !apps.iter().any(|a| {
                                crate::edit_in::same_app(std::path::Path::new(a), s.as_ref())
                            })
                        {
                            apps.push(s);
                        }
                    }
                    apps
                }
                _ => Vec::new(),
            }
        }
        let through = |apps: &[crate::edit_in::EditInApp]| -> Vec<crate::edit_in::EditInApp> {
            let here = Settings {
                edit_in: apps.to_vec(),
                ..Settings::default()
            };
            let written = serde_json::to_value(&here).unwrap();
            let kept = older(written["edit_in"].clone());
            let again = serde_json::json!({"edit_in": kept});
            serde_json::from_value::<Settings>(again).unwrap().edit_in
        };
        let plain = [tiff("/b/gimp"), tiff("/a/krita")];
        assert_eq!(through(&plain), plain);
        let named = crate::edit_in::EditInApp {
            name: Some("Krita".into()),
            ..tiff("/a/krita")
        };
        let raw = crate::edit_in::EditInApp {
            takes: crate::edit_in::Takes::Raw,
            ..tiff("/opt/pureraw")
        };
        assert_eq!(through(&[tiff("/b/gimp"), named, raw]), [tiff("/b/gimp")]);
    }

    /// The network roots' rescan switched off is a zero on disk, never
    /// a null: 0.13.1 reads the field as a plain number and, on
    /// anything else, drops the whole file and starts on the defaults.
    /// A file from before, a zero or a number, reads as it did.
    #[test]
    fn the_rescan_off_is_a_zero_an_older_build_reads() {
        // The field as 0.13.1 has it, in a struct that takes a default
        // for a field the file lacks, as its `Settings` does.
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Older {
            network_poll_minutes: u64,
        }
        for minutes in [0, 25] {
            let here = Settings {
                network_poll_minutes: minutes,
                ..Settings::default()
            };
            let written = serde_json::to_string(&here).unwrap();
            let older: Older = serde_json::from_str(&written).expect("0.13.1 reads it");
            assert_eq!(older.network_poll_minutes, minutes);
        }
        // What the field as an option wrote for off, which 0.13.1 refuses.
        assert!(serde_json::from_str::<Older>(r#"{"network_poll_minutes": null}"#).is_err());
        for minutes in [0, 10, 30] {
            let old = format!(r#"{{"network_poll_minutes": {minutes}}}"#);
            let read: Settings = serde_json::from_str(&old).unwrap();
            assert_eq!(read.network_poll_minutes, minutes);
        }
    }

    #[test]
    fn the_edit_in_apps_are_read_from_one_app_or_a_list() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert!(read.edit_in.is_empty());
        let old = r#"{"ui_scale": 150, "edit_in": "/Applications/Photoshop.app"}"#;
        let read: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(read.edit_in, [tiff("/Applications/Photoshop.app")]);
        let written = serde_json::to_value(&read).unwrap();
        assert_eq!(
            written["edit_in"],
            serde_json::json!(["/Applications/Photoshop.app"])
        );
        let read: Settings = serde_json::from_str(r#"{"edit_in": ""}"#).unwrap();
        assert!(read.edit_in.is_empty());
        let read: Settings =
            serde_json::from_str(r#"{"edit_in": ["/b/gimp", 3, "", "/a/krita", "/b/gimp"]}"#)
                .unwrap();
        assert_eq!(read.edit_in, [tiff("/b/gimp"), tiff("/a/krita")]);
        // A raw app beside TIFF apps, each once whatever it takes.
        let read: Settings = serde_json::from_str(
            r#"{"edit_in": ["/b/gimp", {"path": "/opt/pureraw", "takes": "raw"},
                {"path": "/b/gimp", "takes": "raw"}, {"takes": "raw"}]}"#,
        )
        .unwrap();
        let raw = crate::edit_in::EditInApp {
            path: "/opt/pureraw".into(),
            takes: crate::edit_in::Takes::Raw,
            ..Default::default()
        };
        assert_eq!(read.edit_in, [tiff("/b/gimp"), raw]);
        assert_eq!(
            serde_json::to_value(&read).unwrap()["edit_in"],
            serde_json::json!(["/b/gimp", {"path": "/opt/pureraw", "takes": "raw"}])
        );
        for text in [
            r#"{"ui_scale": 150, "edit_in": 3}"#,
            r#"{"ui_scale": 150, "edit_in": null}"#,
            r#"{"ui_scale": 150, "edit_in": {"app": "/b/gimp"}}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert!(read.edit_in.is_empty(), "{text}");
        }
    }

    /// An earlier build's file with its one app: the next change
    /// writes it as a list of that app.
    #[test]
    fn an_old_edit_in_is_written_as_a_list_at_the_next_change() {
        let dir = crate::testing::scratch_dir("settings-edit-in");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"edit_in": "/opt/gimp"}"#).unwrap();
        Settings::change_at(&path, |s| s.mat = true);
        let text: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(text["edit_in"], serde_json::json!(["/opt/gimp"]));
        crate::testing::remove_dir_retry(&dir);
    }

    /// `info_expanded` defaults to false, is omitted when false, and round-trips when true.
    #[test]
    fn the_photo_cards_state_is_kept_in_the_file() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert!(!read.info_expanded);
        let shut = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!shut.contains("info_expanded"), "shut is not written");
        let open = Settings {
            info_expanded: true,
            ..Settings::default()
        };
        let text = serde_json::to_string(&open).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert!(read.info_expanded);
    }

    /// Older settings files containing the removed `quiet_arrows` field
    /// still deserialize cleanly and drop the field on the next write.
    #[test]
    fn a_file_with_the_arrows_switch_still_reads() {
        let text = r#"{"ui_scale": 150, "quiet_arrows": true, "one_section": true}"#;
        let read: Settings = serde_json::from_str(text).expect(text);
        assert_eq!(read.ui_scale, 150);
        assert!(read.one_section);
        let written = serde_json::to_string(&read).unwrap();
        assert!(!written.contains("quiet_arrows"));
    }

    /// The wheel's switch: a file without it, or with a value of the
    /// wrong kind, reads as on, and costs the rest of the file nothing.
    #[test]
    fn the_wheel_switch_is_read_leniently() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert!(read.grid_wheel);
        let read: Settings = serde_json::from_str(r#"{"grid_wheel": false}"#).unwrap();
        assert!(!read.grid_wheel);
        for text in [
            r#"{"ui_scale": 150, "grid_wheel": "no"}"#,
            r#"{"ui_scale": 150, "grid_wheel": null}"#,
            r#"{"ui_scale": 150, "grid_wheel": 0}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert!(read.grid_wheel, "{text}");
        }
    }

    /// The strip's look: not written at its default, and a switch of
    /// the wrong kind reads as its default and costs the file nothing.
    #[test]
    fn the_strips_look_is_read_leniently() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.strip_look, StripLook::default());
        let written = serde_json::to_string(&read).unwrap();
        assert!(!written.contains("strip_look"), "{written}");
        let fitted = StripLook {
            layout: crate::strip::Tiling::Fitted,
            ..StripLook::default()
        };
        let read: Settings =
            serde_json::from_str(r#"{"strip_look": {"layout": "fitted"}}"#).unwrap();
        assert_eq!(read.strip_look, fitted);
        let read: Settings = serde_json::from_str(r#"{"strip_look": {"layout": "even"}}"#).unwrap();
        assert_eq!(read.strip_look.layout, crate::strip::Tiling::Even);
        let read: Settings =
            serde_json::from_str(r#"{"strip_look": {"layout": "fitted"}}"#).unwrap();
        let again: Settings = serde_json::from_str(&serde_json::to_string(&read).unwrap()).unwrap();
        assert_eq!(again.strip_look, fitted);
        let read: Settings = serde_json::from_str(
            r#"{"ui_scale": 150, "strip_look": {"layout": "wide", "names": false, "marks": 0, "dividers": false}}"#,
        )
        .unwrap();
        assert_eq!(read.ui_scale, 150);
        assert_eq!(
            read.strip_look,
            StripLook {
                names: false,
                dividers: false,
                ..StripLook::default()
            }
        );
        // Where a rating shows, by name. Any other word is the default.
        for (text, ratings) in [
            (
                r#"{"strip_look": {"ratings": "photo"}}"#,
                crate::look::RatingsAndFlagsDisplay::Photo,
            ),
            (
                r#"{"strip_look": {"ratings": "hidden"}}"#,
                crate::look::RatingsAndFlagsDisplay::Hidden,
            ),
            (
                r#"{"strip_look": {"ratings": true}}"#,
                crate::look::RatingsAndFlagsDisplay::Below,
            ),
            (
                r#"{"strip_look": {"ratings": "above"}}"#,
                crate::look::RatingsAndFlagsDisplay::Below,
            ),
            (
                r#"{"strip_look": {"ratings": 2}}"#,
                crate::look::RatingsAndFlagsDisplay::Below,
            ),
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.strip_look.ratings, ratings, "{text}");
        }
        let hidden = StripLook {
            ratings: crate::look::RatingsAndFlagsDisplay::Hidden,
            ..StripLook::default()
        };
        let written = serde_json::to_string(&Settings {
            strip_look: hidden,
            ..Settings::default()
        })
        .unwrap();
        assert!(written.contains(r#""ratings":"hidden""#), "{written}");
        let again: Settings = serde_json::from_str(&written).unwrap();
        assert_eq!(again.strip_look, hidden);
        for text in [
            r#"{"ui_scale": 150, "strip_look": "fitted"}"#,
            r#"{"ui_scale": 150, "strip_look": null}"#,
            r#"{"ui_scale": 150, "strip_look": [true]}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert_eq!(read.strip_look, StripLook::default(), "{text}");
        }
    }

    /// The grid's look: not written at its default, read back as written,
    /// and a value of the wrong kind reads as its default and costs the
    /// file nothing.
    #[test]
    fn the_grids_look_is_read_leniently() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.grid_look, GridLook::default());
        let written = serde_json::to_string(&read).unwrap();
        assert!(!written.contains("grid_look"), "{written}");
        let chosen = GridLook {
            names: false,
            ratings: crate::look::RatingsAndFlagsDisplay::Photo,
            marks: false,
            dividers: true,
        };
        let written = serde_json::to_string(&Settings {
            grid_look: chosen,
            ..Settings::default()
        })
        .unwrap();
        assert!(written.contains(r#""ratings":"photo""#), "{written}");
        let again: Settings = serde_json::from_str(&written).unwrap();
        assert_eq!(again.grid_look, chosen);
        // The filmstrip's look is another setting.
        assert_eq!(again.strip_look, StripLook::default());
        let read: Settings = serde_json::from_str(
            r#"{"ui_scale": 150, "grid_look": {"names": 0, "ratings": "above", "marks": false}}"#,
        )
        .unwrap();
        assert_eq!(read.ui_scale, 150);
        assert_eq!(
            read.grid_look,
            GridLook {
                marks: false,
                ..GridLook::default()
            }
        );
        for text in [
            r#"{"ui_scale": 150, "grid_look": "hidden"}"#,
            r#"{"ui_scale": 150, "grid_look": null}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert_eq!(read.grid_look, GridLook::default(), "{text}");
        }
    }

    /// The panes' sizes: written only when dragged from the default,
    /// and a size that is no positive number read as the default, the
    /// rest of the file standing.
    #[test]
    fn the_pane_sizes_are_read_leniently_and_written_when_set() {
        let text = serde_json::to_string(&Settings::default()).unwrap();
        for key in ["left_width", "right_width", "strip_photo", "mask_rows"] {
            assert!(!text.contains(key), "{key} in {text}");
        }
        let read: Settings = serde_json::from_str(
            r#"{"ui_scale": 150, "left_width": 300, "right_width": "wide", "strip_photo": -4,
                "mask_rows": 2.5}"#,
        )
        .unwrap();
        assert_eq!(read.ui_scale, 150);
        assert_eq!(read.left_width, Some(300.0));
        assert_eq!(read.right_width, None);
        assert_eq!(read.strip_photo, None);
        assert_eq!(read.mask_rows, None);
        let read: Settings = serde_json::from_str(r#"{"left_width": null}"#).unwrap();
        assert_eq!(read.left_width, None);
        let read: Settings = serde_json::from_str(r#"{"mask_rows": 3}"#).unwrap();
        assert_eq!(read.mask_rows, Some(3));
        for zero in [r#"{"mask_rows": 0}"#, r#"{"mask_rows": -2}"#] {
            let read: Settings = serde_json::from_str(zero).unwrap();
            assert_eq!(read.mask_rows, None, "{zero}");
        }
    }

    /// A hand-edited weight that is no number reads as one, and a
    /// shares that is no map as none; the rest of the file stands.
    #[test]
    fn the_shares_are_read_leniently() {
        let read: Settings =
            serde_json::from_str(r#"{"shares": {"presets": 1.5, "history": 2}}"#).unwrap();
        assert_eq!(read.shares.get("presets"), Some(&1.5));
        assert_eq!(read.shares.get("history"), Some(&2.0));
        let read: Settings = serde_json::from_str(
            r#"{"ui_scale": 150, "shares": {"presets": "big", "history": null, "folders": 0.5}}"#,
        )
        .unwrap();
        assert_eq!(read.ui_scale, 150);
        assert_eq!(read.shares.get("presets"), Some(&1.0));
        assert_eq!(read.shares.get("history"), Some(&1.0));
        assert_eq!(read.shares.get("folders"), Some(&0.5));
        for text in [
            r#"{"ui_scale": 150, "shares": [1, 2]}"#,
            r#"{"ui_scale": 150, "shares": null}"#,
            r#"{"ui_scale": 150, "shares": "even"}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert!(read.shares.is_empty(), "{text}");
        }
    }

    /// A file whose sections were never moved says nothing of them,
    /// whatever else it holds; a moved one says so.
    #[test]
    fn no_moved_section_writes_no_orders() {
        let text = |s: &Settings| serde_json::to_string(s).unwrap();
        assert!(!text(&Settings::default()).contains("section_orders"));
        let other = Settings {
            ui_scale: 150,
            ..Settings::default()
        };
        assert!(!text(&other).contains("section_orders"));
        let moved = Settings {
            section_orders: [("crop".to_string(), vec!["rotate".to_string()])].into(),
            ..Settings::default()
        };
        assert!(text(&moved).contains("section_orders"));
    }

    /// A hand-edited view's order that is no list of names is left out,
    /// so the view shows its first order, and a `section_orders` that is
    /// no map is none; the rest of the file stands, the other views'
    /// orders with it. A file from before the orders has none.
    #[test]
    fn the_section_orders_are_read_leniently() {
        let read: Settings = serde_json::from_str(
            r#"{"ui_scale": 150, "section_orders": {"develop": "look", "crop": ["rotate", "crop"], "cull": [1, "culling"], "loupe": null}}"#,
        )
        .unwrap();
        assert_eq!(read.ui_scale, 150);
        assert_eq!(
            read.section_orders,
            [(
                "crop".to_string(),
                vec!["rotate".to_string(), "crop".to_string()]
            )]
            .into()
        );
        for text in [
            r#"{"ui_scale": 150, "section_orders": ["develop"]}"#,
            r#"{"ui_scale": 150, "section_orders": null}"#,
            r#"{"ui_scale": 150, "section_orders": 3}"#,
            r#"{"ui_scale": 150}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert!(read.section_orders.is_empty(), "{text}");
        }
        // Through the file, as the start reads it: not set aside.
        let dir = std::env::temp_dir().join(format!("greycard-orders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"ui_scale": 150, "section_orders": {"develop": "look"}}"#,
        )
        .unwrap();
        let (read, found) = Settings::read(&path, true);
        assert_eq!(found, Found::AsIs);
        assert_eq!(read.ui_scale, 150);
        assert!(!dir.join("settings.json.bad").exists());
        crate::testing::remove_dir_retry(&dir);
    }

    /// The frames a launch opens: the chosen folder's while it is
    /// there with frames in it, else the last folder's; no choice is
    /// the last, and neither is nothing. The chosen folder there with
    /// no frames of its own but folders is handed back bare, not
    /// passed over; one empty, or with only hidden folders, is.
    #[test]
    fn the_start_folder_falls_back_to_the_last_one() {
        let dir = std::env::temp_dir().join(format!("greycard-start-{}", std::process::id()));
        let chosen = dir.join("chosen");
        std::fs::create_dir_all(&chosen).unwrap();
        let last = std::path::Path::new("/p/last");
        // A folder's frames by its name, the chosen one's set per case.
        let frames = |chosen_has: bool| {
            let chosen = chosen.clone();
            move |d: &std::path::Path| -> Option<Vec<PathBuf>> {
                if d == chosen {
                    Some(if chosen_has {
                        vec![d.join("a.CR3")]
                    } else {
                        Vec::new()
                    })
                } else if d == std::path::Path::new("/p/last") {
                    Some(vec![d.join("b.CR3")])
                } else {
                    None
                }
            }
        };
        let in_chosen = Start::Frames(vec![chosen.join("a.CR3")]);
        let in_last = Start::Frames(vec![last.join("b.CR3")]);
        let chosen_text = chosen.to_string_lossy();
        assert_eq!(
            start_listing(&chosen_text, Some(last), frames(true)),
            in_chosen
        );
        assert_eq!(start_listing(&chosen_text, None, frames(true)), in_chosen);
        assert_eq!(start_listing("", Some(last), frames(true)), in_last);
        assert_eq!(start_listing("", None, frames(true)), Start::Nothing);
        // There and empty, or with only a hidden folder in it: the
        // last folder, or nothing.
        std::fs::create_dir_all(chosen.join(".thumbs")).unwrap();
        assert_eq!(
            start_listing(&chosen_text, Some(last), frames(false)),
            in_last
        );
        assert_eq!(
            start_listing(&chosen_text, None, frames(false)),
            Start::Nothing
        );
        // No frames of its own, but folders: bare, whatever the last.
        std::fs::create_dir_all(chosen.join("2026")).unwrap();
        assert_eq!(
            start_listing(&chosen_text, Some(last), frames(false)),
            Start::Bare(chosen.clone())
        );
        assert_eq!(
            start_listing(&chosen_text, None, frames(false)),
            Start::Bare(chosen.clone())
        );
        // A file is no folder to open.
        let file = dir.join("a.CR3");
        std::fs::write(&file, b"raw").unwrap();
        assert_eq!(
            start_listing(&file.to_string_lossy(), Some(last), frames(true)),
            in_last
        );
        assert_eq!(
            start_listing(&file.to_string_lossy(), None, frames(true)),
            Start::Nothing
        );
        // Gone from the disk: the last folder, or nothing.
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(
            start_listing(&chosen_text, Some(last), frames(true)),
            in_last
        );
        assert_eq!(
            start_listing(&chosen_text, None, frames(true)),
            Start::Nothing
        );
        // A `~` is not made a home: taken as written, and not there.
        assert_eq!(start_listing("~", Some(last), frames(true)), in_last);
    }

    /// The theme: a file without one, or with a name that is no
    /// theme, reads as Charcoal and costs the rest of the file nothing.
    #[test]
    fn the_theme_is_read_leniently() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.theme, "Charcoal");
        for name in THEMES {
            let text = format!(r#"{{"theme": "{name}"}}"#);
            let read: Settings = serde_json::from_str(&text).unwrap();
            assert_eq!(read.theme, name);
            let back: Settings =
                serde_json::from_str(&serde_json::to_string(&read).unwrap()).unwrap();
            assert_eq!(back.theme, name);
        }
        for text in [
            r#"{"ui_scale": 150, "theme": "light"}"#,
            r#"{"ui_scale": 150, "theme": 2}"#,
            r#"{"ui_scale": 150, "theme": null}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert_eq!(read.theme, "Charcoal", "{text}");
        }
        assert_eq!(theme_named("Grey"), "Grey");
        assert_eq!(theme_named("Gray"), "Charcoal");
    }

    /// The language: a tag reads and writes back as itself, through the
    /// file too; a file without one, or with one that is no string,
    /// reads as the system's and costs the rest nothing.
    #[test]
    fn the_language_is_read_leniently_and_kept() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.language, "");
        for text in [
            r#"{"ui_scale": 150, "language": 3}"#,
            r#"{"ui_scale": 150, "language": null}"#,
            r#"{"ui_scale": 150, "language": ["fr"]}"#,
        ] {
            let read: Settings = serde_json::from_str(text).expect(text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert_eq!(read.language, "", "{text}");
        }
        let read: Settings = serde_json::from_str(r#"{"language": "xx"}"#).unwrap();
        assert_eq!(read.language, "xx");
        let dir = crate::testing::scratch_dir("settings-language");
        let file = dir.join("settings.json");
        Settings::change_at(&file, |s| s.language = "fr".into());
        assert_eq!(Settings::load_from(&file).language, "fr");
        Settings::change_at(&file, |s| s.language.clear());
        assert_eq!(Settings::load_from(&file).language, "");
        crate::testing::remove_dir_retry(&dir);
    }

    /// The scroll bars' way and size: each name reads and writes back
    /// as itself, and a file without them, or with a name that is
    /// neither, reads as Fade and Thin and costs the rest nothing.
    #[test]
    fn the_scroll_bars_are_read_leniently() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            (read.scroll_bars.as_str(), read.scroll_bar_size.as_str()),
            ("Fade", "Thin")
        );
        for (field, names) in [
            ("scroll_bars", &SCROLL_BARS[..]),
            ("scroll_bar_size", &SCROLL_BAR_SIZES[..]),
        ] {
            for name in names {
                let text = format!(r#"{{"{field}": "{name}"}}"#);
                let read: Settings = serde_json::from_str(&text).unwrap();
                let back: Settings =
                    serde_json::from_str(&serde_json::to_string(&read).unwrap()).unwrap();
                for s in [&read, &back] {
                    let got = if field == "scroll_bars" {
                        &s.scroll_bars
                    } else {
                        &s.scroll_bar_size
                    };
                    assert_eq!(got, name, "{text}");
                }
            }
        }
        for bad in [r#""stay""#, "2", "null", r#""Huge""#] {
            let text =
                format!(r#"{{"ui_scale": 150, "scroll_bars": {bad}, "scroll_bar_size": {bad}}}"#);
            let read: Settings = serde_json::from_str(&text).expect(&text);
            assert_eq!(read.ui_scale, 150, "{text}");
            assert_eq!(read.scroll_bars, "Fade", "{text}");
            assert_eq!(read.scroll_bar_size, "Thin", "{text}");
        }
        assert_eq!(scroll_bars_named("Stay"), "Stay");
        assert_eq!(scroll_bars_named("Always"), "Fade");
        assert_eq!(scroll_bar_size_named("Medium"), "Medium");
        assert_eq!(scroll_bar_size_named("medium"), "Thin");
    }

    #[test]
    fn the_match_sheet_remembers_what_was_unchecked_a_scope_at_a_time() {
        let mut list = Vec::new();
        // Never seen: everything is checked.
        assert!(unchecked_for(&list, "library").is_empty());
        remember_unchecked(&mut list, "library", vec!["A Faithful".into()]);
        remember_unchecked(&mut list, "/p/a", vec!["B Standard".into()]);
        assert_eq!(unchecked_for(&list, "library"), ["A Faithful"]);
        assert_eq!(unchecked_for(&list, "/p/a"), ["B Standard"]);
        // Checking everything again forgets the scope.
        remember_unchecked(&mut list, "library", Vec::new());
        assert!(unchecked_for(&list, "library").is_empty());
        assert_eq!(list.len(), 1);
        // The list is bounded, the newest kept.
        for i in 0..(MATCH_SCOPES + 5) {
            remember_unchecked(&mut list, &format!("/p/{i}"), vec!["x".into()]);
        }
        assert_eq!(list.len(), MATCH_SCOPES);
        assert!(unchecked_for(&list, "/p/a").is_empty());
        // A file from before the choice has none.
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert!(read.match_unchecked.is_empty());
        // And none of the sync's shifts: every one sets, as before.
        assert_eq!(read.sync_shift, SyncShift::default());
    }

    #[test]
    fn a_file_without_the_lightbox_count_opens_it_at_four() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.lightbox_across, 4);
        let read: Settings = serde_json::from_str(r#"{"lightbox_across": 6}"#).unwrap();
        assert_eq!(read.lightbox_across, 6);
    }

    /// A file that keeps the collections added to last, as a build
    /// before they moved beside the library did, reads them, to carry
    /// them over, and writes them back until they are; once carried
    /// (emptied) the field is left out.
    #[test]
    fn a_settings_file_s_recent_collections_are_kept_until_carried() {
        let mut read: Settings =
            serde_json::from_str(r#"{"recent_collections": ["b", "a"], "range_sample": 41}"#)
                .unwrap();
        assert_eq!(read.recent_collections, ["b", "a"]);
        assert_eq!(read.range_sample, 41);
        let written = serde_json::to_string(&read).unwrap();
        assert!(
            written.contains(r#""recent_collections":["b","a"]"#),
            "{written}"
        );
        read.recent_collections.clear();
        let written = serde_json::to_string(&read).unwrap();
        assert!(!written.contains("recent_collections"), "{written}");
    }

    #[test]
    fn a_file_without_the_pick_sample_takes_five() {
        let read: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.range_sample, 5);
        let read: Settings = serde_json::from_str(r#"{"range_sample": 41}"#).unwrap();
        assert_eq!(read.range_sample, 41);
    }

    #[test]
    fn a_folder_opened_again_moves_to_the_front_and_the_list_keeps_ten() {
        let mut list = Vec::new();
        for i in 0..12 {
            push_recent(&mut list, &format!("/p/{i}"));
        }
        // The newest first, and the two oldest pushed off the end.
        assert_eq!(list.len(), RECENT_FOLDERS);
        assert_eq!(list[0], "/p/11");
        assert_eq!(list[9], "/p/2");
        // Opened again: moved up, not listed twice.
        push_recent(&mut list, "/p/5");
        assert_eq!(list.len(), RECENT_FOLDERS);
        assert_eq!(list[0], "/p/5");
        assert_eq!(list.iter().filter(|f| *f == "/p/5").count(), 1);
        assert_eq!(list[1], "/p/11");
        assert_eq!(list[9], "/p/2");
        // The one already at the front stays where it is.
        push_recent(&mut list, "/p/5");
        assert_eq!(list[0], "/p/5");
        assert_eq!(list[1], "/p/11");
    }

    #[test]
    fn what_is_written_is_what_comes_back() {
        let dir = std::env::temp_dir().join(format!("greycard-settings-{}", std::process::id()));
        let path = dir.join("greycard").join("settings.json");
        let mine = Settings {
            shared: Shared {
                export: Sheet {
                    size: "1024".into(),
                    ..Sheet::default()
                },
                export_presets: vec![ExportPreset {
                    name: "Web 2048".into(),
                    sheet: Sheet {
                        size: "2048".into(),
                        mark: "Text".into(),
                        mark_text: "© greycard".into(),
                        ..Sheet::default()
                    },
                }],
                export_preset: "Web 2048".into(),
                ..Shared::default()
            },
            scope: "Parade".into(),
            recent_folders: vec!["/home/x/Pictures/shoot".into()],
            ..Settings::default()
        };
        mine.save_to(&path);
        assert_eq!(Settings::load_from(&path), mine);
        // The export's half, as a run with no window reads it.
        assert_eq!(Shared::load_from(&path), mine.shared);
        // A file that is not there is the defaults, not an error.
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(Settings::load_from(&path), Settings::default());
    }

    #[test]
    fn the_gamut_warning_is_off_by_default() {
        assert!(!Settings::default().gamut_warning);
    }

    #[test]
    fn a_settings_file_from_before_the_sort_reads_as_every_default() {
        use crate::sort::{Choice, Kept, View};
        use greycard_library::{Order, SortBy};
        // A file as 0.7.0 wrote it: the filter kept, no sort.
        let old = r#"{"filter": {"stars": 3, "text": "iso>=400"}, "jpegs_apart": true}"#;
        let settings: crate::settings::Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.sort, Kept::default());
        assert_eq!(settings.filter.stars, 3);
        assert_eq!(
            settings.sort.choice(&View::Roots(None)),
            Choice::By(Order::TAKEN)
        );
        // A later build's order, and a hand order kept for a view that
        // has none: each view's default, the file's words kept.
        let later: Kept =
            serde_json::from_str(r#"{"folder": "size-desc", "roots": "hand"}"#).unwrap();
        assert_eq!(later.choice(&View::Folder), Choice::By(Order::NAME));
        assert_eq!(later.choice(&View::Roots(None)), Choice::By(Order::TAKEN));
        assert_eq!(later.folder.as_deref(), Some("size-desc"));
        // And the whole settings file round trips with one.
        let mut settings = crate::settings::Settings::default();
        settings
            .sort
            .set(&View::Folder, Choice::By(Order::new(SortBy::Edited, false)));
        let text = serde_json::to_string(&settings).unwrap();
        let back: crate::settings::Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.sort, settings.sort);
        assert_eq!(
            back.sort.choice(&View::Folder),
            Choice::By(Order::new(SortBy::Edited, false))
        );
    }
}
