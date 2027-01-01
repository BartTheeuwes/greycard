//! The import sheet: where the frames come from and go, and the
//! import itself on a thread of its own, its progress on the status
//! line; and `--import`, the same without a window.
//!
//! The window's thread never touches the card: looking for one, reading
//! what it holds and the copy all run on their own threads and post
//! back, so a slow or sleeping mount holds up nothing but itself.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context, Result};
use greycard_edit::preset;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::files::tilde;
use crate::import::{self, Choice, Job, Kinds, Options, Report, Scan};
use crate::naming::Fields;
use crate::panel::assets::preset_shown;
use crate::panel::browser::open_folder;
use crate::worker::Worker;
use crate::{App, MatchGroup, STATE, Shared, State, WORKER, chooser, settings, tr};

/// The sheet's side of the state.
#[derive(Default)]
pub(crate) struct Sheet {
    pub(crate) source: Option<PathBuf>,
    pub(crate) destination: Option<PathBuf>,
    /// The destinations that were no root since the sheet opened: To
    /// lists them until it opens again, so one left for a root is not
    /// looked for in the chooser twice.
    pub(crate) folders: Vec<PathBuf>,
    pub(crate) backup: Option<PathBuf>,
    /// What the source holds, and the tokens of the first frame the
    /// choice takes with that frame's file, once read.
    pub(crate) scan: Option<Scan>,
    pub(crate) first: Option<(PathBuf, Fields)>,
    /// The days of the card left out, all taken when it is read.
    pub(crate) days_out: std::collections::BTreeSet<chrono::NaiveDate>,
    /// The first frame's reading the window last asked for, as
    /// `generation` is the source's.
    pub(crate) first_generation: u64,
    /// The reading of the frames' days on its thread ([`date`]), set to
    /// stop it; none when none runs.
    pub(crate) dating: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// The source reading the window last asked for, so an older one
    /// that answers late says nothing.
    pub(crate) generation: u64,
    /// The remembered choices are on the sheet already.
    pub(crate) filled: bool,
    /// The import running, held to stop it.
    pub(crate) job: Option<Arc<Job>>,
    /// Its thread, joined when the window closes mid-import.
    pub(crate) thread: Option<std::thread::JoinHandle<()>>,
    /// When the sheet was asked for, for the log's timing of the card
    /// search and the reading.
    pub(crate) asked_at: Option<std::time::Instant>,
    /// Whether the destination and the backup are there, looked at on
    /// a thread (a remembered `/mnt/backup` may be a drive not
    /// mounted, and a stat of a network one can wait); none until
    /// looked at. And whether the two are on one drive.
    pub(crate) destination_there: Option<bool>,
    pub(crate) backup_there: Option<bool>,
    pub(crate) same_drive: bool,
    pub(crate) folders_generation: u64,
    /// The frame being copied, for the words while the window waits
    /// on it to close.
    pub(crate) in_hand: String,
    /// The window was asked to close and waits for the frame in hand;
    /// or gave up waiting on it.
    pub(crate) closing: bool,
    pub(crate) gave_up: bool,
    /// The folder the browser showed when the import began: the
    /// import opens its own at the end only if the user is still there.
    pub(crate) folder_at_start: Option<PathBuf>,
    /// Add in place's folder, and what it holds once read: its frames
    /// and the folders under it. The reading the window last asked
    /// for, as `generation` is the source's.
    pub(crate) place: Option<PathBuf>,
    pub(crate) place_read: Option<Held>,
    pub(crate) place_generation: u64,
}

/// What a folder Add in place would add holds: its frames, those in
/// the folders under it too, and how many folders are under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) frames: usize,
    pub(crate) subfolders: usize,
    /// Folders under it that could not be read, passed over.
    pub(crate) unreadable: usize,
}

/// The sheet's two choices, as its row spells them. Copy is the one it
/// opens on.
pub(crate) const COPY: &str = "Copy";
pub(crate) const ADD_IN_PLACE: &str = "Add in place";

/// How long a closing window waits for the frame in hand before it
/// gives up and says so in the log. A 100 MB raw off a slow card
/// reader at 10 MB/s is ten seconds; a read that hangs is forever.
pub(crate) const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The picker's word for no preset, shown in the window's language
/// (the plain entry, marked for the catalog in `filter`). Its key is
/// empty, which no preset's name is, so a preset named "None" is that
/// preset.
const NONE: &str = "None";

/// [`NONE`] as the window's language has it, for a preset picker's first
/// row.
pub(crate) fn no_preset() -> String {
    crate::i18n::text(NONE)
}

fn path_text(p: &Option<PathBuf>) -> slint::SharedString {
    p.as_deref().map(tilde).unwrap_or_default().into()
}

/// A read source in figures: the frames, the files they come to with
/// their JPEGs and XMPs, and what stays on the card.
pub(crate) fn scan_facts(scan: &Scan) -> Vec<crate::Fact> {
    let n = scan.items.len();
    let mut facts = Vec::new();
    // None taken (a card of JPEGs under Raws only, every day unticked):
    // what stays on the card is still said.
    if n > 0 {
        facts.push(super::fact(n, tr!("Frame" | "Frames" % n), false));
        // Import sheet: under the count of files, the frames with their JPEGs and XMPs
        facts.push(super::fact(
            scan.files(),
            tr!("count" => "File" | "Files" % scan.files()),
            false,
        ));
    }
    if !scan.left.is_empty() {
        // Import sheet: under the count of files that stay on the card
        facts.push(super::fact(scan.left.len(), tr!("Left on the card"), true));
    }
    facts
}

/// What the figures leave to say of a read source: that it holds no
/// frames, or the folders that could not be read.
pub(crate) fn scan_rest(scan: &Scan) -> String {
    if scan.items.is_empty() {
        return tr!("no frames here the editor opens");
    }
    unreadable_words(scan.unreadable)
}

/// The note under a read source: [`scan_rest`], that the kinds chosen
/// find nothing, and while the days are read, that the counts wait on
/// them.
pub(crate) fn source_note(scan: &Scan, kinds: Kinds, dating: bool) -> String {
    let mut words = vec![scan_rest(scan)];
    if !scan.items.is_empty() && scan.days(kinds).is_empty() {
        // Import sheet: Raws only chosen on a card with none
        words.push(tr!("no raws here"));
    }
    if dating && !scan.items.is_empty() {
        // Import sheet: while the frames' capture days are read, which can move a frame to another day
        words.push(tr!(
            "reading the capture days; the counts are checked when import starts"
        ));
    }
    words.retain(|w| !w.is_empty());
    words.join("; ")
}

/// Read each frame's day as its date folder will have it, on a thread,
/// the list's days put right as the answers come in ([`dated`]).
fn date(st: &mut State, app: &App) {
    if let Some(stop) = st.import.dating.take() {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let Some(scan) = &st.import.scan else {
        return;
    };
    let undated = scan.undated();
    if undated.is_empty() {
        return;
    }
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    st.import.dating = Some(stop.clone());
    let generation = st.import.generation;
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let mut batch = Vec::new();
        let mut said = std::time::Instant::now();
        let post = |batch: Vec<(PathBuf, import::FrameRead)>, done: bool| {
            let _ = weak.upgrade_in_event_loop(move |app| {
                if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                    dated(&mut state.borrow_mut(), &app, generation, batch, done);
                }
            });
        };
        for file in undated.iter() {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            batch.push((file.clone(), import::read_frame(file)));
            if said.elapsed() >= std::time::Duration::from_millis(250) {
                said = std::time::Instant::now();
                post(std::mem::take(&mut batch), false);
            }
        }
        tracing::info!(
            "import: {} frames' days read in {:.2} s",
            undated.len(),
            started.elapsed().as_secs_f64()
        );
        post(batch, true);
    });
}

/// The sheet closed: its reading of the days stopped, so no file on the
/// card is held open by it and no late answer reaches a closed sheet.
pub(crate) fn closed(st: &mut State) {
    if let Some(stop) = st.import.dating.take() {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        tracing::info!("import: the sheet closed; the days' reading stopped");
    }
}

/// Frames read by [`date`]: each moved to its date folder's day, the
/// boxes kept by their days, so a frame moved to a day left out is left
/// out with it; and what was read kept for the import to name it by.
/// Nothing once the reading was stopped (the sheet closed, the import
/// begun, another source read).
pub(crate) fn dated(
    st: &mut State,
    app: &App,
    generation: u64,
    batch: Vec<(PathBuf, import::FrameRead)>,
    done: bool,
) {
    if generation != st.import.generation || st.import.dating.is_none() {
        return;
    }
    if let Some(scan) = &mut st.import.scan {
        for (file, read) in batch {
            scan.take_read(&file, read);
        }
    }
    if done {
        st.import.dating = None;
    }
    chose(st, app);
}

/// Add in place's folder in figures: its frames and its subfolders.
pub(crate) fn place_facts(held: &Held) -> Vec<crate::Fact> {
    vec![
        super::fact(
            held.frames,
            tr!("Frame" | "Frames" % held.frames),
            held.frames == 0,
        ),
        super::fact(
            held.subfolders,
            tr!("count" => "Subfolder" | "Subfolders" % held.subfolders),
            held.subfolders == 0,
        ),
    ]
}

/// The note for folders that could not be read; nothing for none.
fn unreadable_words(n: usize) -> String {
    match n {
        0 => String::new(),
        n => tr!("{n} folder could not be read" | "{n} folders could not be read" % n),
    }
}

/// The preset of the list called `name`, compared as a name is shown
/// ([`preset::shown_name`]) on both sides.
fn named<'a>(st: &'a State, name: &str) -> Option<&'a preset::Entry> {
    let wanted = preset::shown_name(name);
    st.develop
        .presets
        .iter()
        .find(|e| preset::shown_name(&e.preset.name) == wanted)
}

/// Put the folders To offers on the sheet: every root but the
/// archives, in the order ROOTS has them, by its name, and where it is
/// ([`named_with_place`]) when another offered has the name too; the
/// other folders chosen since it opened, by their paths and in the
/// order of those; and Choose..., the last. Beside each, the path a
/// pick says, and a picture that tells a root from a folder.
fn show_destinations(st: &State, app: &App) {
    let roots = &st.views.library.roots;
    let offered = roots.locals();
    let names: Vec<String> = offered.iter().map(|r| roots.label(r)).collect();
    let mut rows: Vec<(String, String)> = offered
        .iter()
        .zip(&names)
        .map(|(root, name)| {
            let alone = names.iter().filter(|n| *n == name).count() == 1;
            (
                if alone {
                    name.clone()
                } else {
                    named_with_place(root, name)
                },
                row_path(root),
            )
        })
        .collect();
    let to = st.import.destination.as_ref();
    let mut folders: Vec<&PathBuf> = st
        .import
        .folders
        .iter()
        .chain(to.filter(|to| !st.import.folders.contains(to)))
        .filter(|f| !offered.contains(f))
        .collect();
    // As they are shown, whatever the case, and folder by folder, so
    // what is in a folder comes right after it.
    folders.sort_by_cached_key(|f| (PathBuf::from(tilde(f).to_lowercase()), f.to_path_buf()));
    rows.extend(folders.iter().map(|f| (tilde(f), row_path(f))));
    let chosen = to.and_then(|to| {
        offered
            .iter()
            .chain(folders.iter().copied())
            .position(|f| f == to)
    });
    let (root_icon, folder_icon) = (app.get_import_root_icon(), app.get_import_folder_icon());
    let icons: Vec<slint::Image> = std::iter::repeat_n(root_icon, offered.len())
        .chain(std::iter::repeat_n(folder_icon, folders.len()))
        .collect();
    rows.push((tr!("Choose..."), String::new()));
    let (names, paths): (Vec<slint::SharedString>, Vec<slint::SharedString>) = rows
        .into_iter()
        .map(|(name, path)| (name.into(), path.into()))
        .unzip();
    // Only when changed: `show` runs often, and a new list would be
    // drawn again under an open picker. All together, so each name
    // drawn has its own path and picture beside it.
    if !app.get_import_to_names().iter().eq(names.iter().cloned())
        || !app.get_import_to_paths().iter().eq(paths.iter().cloned())
        || !app.get_import_to_icons().iter().eq(icons.iter().cloned())
    {
        app.set_import_to_names(ModelRc::new(VecModel::from(names)));
        app.set_import_to_paths(ModelRc::new(VecModel::from(paths)));
        app.set_import_to_icons(ModelRc::new(VecModel::from(icons)));
    }
    app.set_import_to_index(chosen.map_or(-1, |i| i as i32));
    app.set_import_to_tip(to.map(|to| tilde(to)).unwrap_or_default().into());
}

/// A root whose name another has too, with where it is: the folder it
/// is in, as "Library (~/Pictures)", or its whole path when the name
/// was given to it and is not its folder's, which the folder it is in
/// would leave unsaid.
fn named_with_place(root: &Path, name: &str) -> String {
    let own = root
        .file_name()
        .is_some_and(|f| f.to_string_lossy() == name);
    let place = root.parent().filter(|_| own).unwrap_or(root);
    format!("{name} ({})", tilde(place))
}

/// A folder as a row of To's list says it.
fn row_path(folder: &Path) -> String {
    folder.to_string_lossy().into_owned()
}

/// A row of To's list picked, by its path.
fn pick_destination(st: &mut State, app: &App, path: &str) {
    // A folder chosen before is taken as it was: a path that is not
    // text would not come back from the row whole. The row it is on
    // is looked at again too, its drive perhaps connected since.
    let before = st.import.folders.iter().find(|f| row_path(f) == path);
    st.import.destination = Some(before.cloned().unwrap_or_else(|| PathBuf::from(path)));
    look_at_folders(st, app);
}

/// The preset called `old` is called `new` now: the one the sheet
/// remembers, here and in the settings, when it is that one.
pub(crate) fn preset_renamed(st: &State, app: &App, old: &str, new: &str) {
    let was = |name: &str| !name.is_empty() && preset::same_name(name, old);
    if was(&app.get_import_preset()) {
        app.set_import_preset(new.into());
    }
    let Some(file) = st
        .window
        .settings_file
        .as_ref()
        .filter(|_| !st.window.batch)
    else {
        return;
    };
    settings::Settings::change_at(file, |kept| {
        if was(&kept.import.preset) {
            kept.import.preset = new.to_string();
        }
    });
}

/// The options the sheet makes, when it makes any.
fn options(st: &State, app: &App) -> Option<Options> {
    let preset_name = app.get_import_preset();
    let preset = (!preset_name.is_empty())
        .then(|| named(st, &preset_name))
        .flatten()
        .map(|e| e.preset.clone());
    Some(Options {
        source: st.import.source.clone()?,
        destination: st.import.destination.clone()?,
        subfolder: app.get_import_subfolder().to_string(),
        name: app.get_import_name().to_string(),
        preset,
        fresh: st.window.fresh(),
        backup: st.import.backup.clone(),
        library: st.views.index_path.clone(),
        verify: app.get_import_verify(),
        placement: st.window.write_sidecars.then_some(st.window.placement),
        profiles: st.develop.profiles.clone(),
    })
}

/// What the sheet's kinds and days ask to take of the card.
fn choice(st: &State, app: &App) -> Choice {
    Choice {
        kinds: Kinds::from_key(&app.get_import_kinds()),
        days_out: st.import.days_out.clone(),
    }
}

/// The card as the choice takes it: what is counted, checked and
/// copied.
fn chosen(st: &State, app: &App) -> Option<Scan> {
    st.import.scan.as_ref().map(|s| s.chosen(&choice(st, app)))
}

/// The card's days for the sheet's list, by kinds: each its date (the
/// row's key) and its count, checked unless left out.
pub(crate) fn day_rows(
    scan: &Scan,
    kinds: Kinds,
    out: &std::collections::BTreeSet<chrono::NaiveDate>,
) -> Vec<MatchGroup> {
    scan.days(kinds)
        .into_iter()
        .map(|(day, n)| {
            let day_text = day.format("%Y-%m-%d").to_string();
            MatchGroup {
                // Import sheet: a day the card's frames were taken on, and how many
                text: tr!("{day}, {n} frame" | "{day}, {n} frames" % n, day = day_text).into(),
                name: day_text.into(),
                checked: !out.contains(&day),
                can_name: false,
                custom_name: "".into(),
                name_error: "".into(),
                editing_name: false,
            }
        })
        .collect()
}

/// The days' rows on the sheet, changed in place when they are the
/// same days, so a box ticked by the keys keeps the focus.
fn show_days(app: &App, rows: Vec<MatchGroup>) {
    let model = app.get_import_days();
    let same = model.row_count() == rows.len()
        && rows
            .iter()
            .enumerate()
            .all(|(i, r)| model.row_data(i).is_some_and(|m| m.name == r.name));
    if same {
        for (i, r) in rows.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&r) {
                model.set_row_data(i, r);
            }
        }
    } else {
        app.set_import_days(ModelRc::new(VecModel::from(rows)));
    }
}

/// The kinds or a day changed: the first frame the choice takes read
/// for the example, on a thread, when it is another than the one read.
pub(crate) fn chose(st: &mut State, app: &App) {
    let kinds = Kinds::from_key(&app.get_import_kinds());
    if let Some(scan) = &st.import.scan {
        // A day left out keeps a box to tick it back with: one no longer
        // listed, or the only one (no list is shown), is taken again.
        let listed: Vec<_> = scan.days(kinds).into_iter().map(|(d, _)| d).collect();
        if listed.len() < 2 {
            st.import.days_out.clear();
        } else {
            st.import.days_out.retain(|d| listed.contains(d));
        }
        app.set_import_note(source_note(scan, kinds, st.import.dating.is_some()).into());
    }
    let wanted = chosen(st, app).and_then(|s| s.items.first().map(|i| i.file.clone()));
    let have = st.import.first.as_ref().map(|(f, _)| f.clone());
    if let (Some(file), Some(source)) = (wanted, st.import.source.clone())
        && have.as_ref() != Some(&file)
    {
        st.import.first_generation += 1;
        let generation = st.import.first_generation;
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let fields = Fields {
                folder: crate::naming::folder_under(&source, &file),
                ..import::fields_of(&file, 1)
            };
            let _ = weak.upgrade_in_event_loop(move |app| {
                if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                    let mut st = state.borrow_mut();
                    if generation == st.import.first_generation {
                        st.import.first = Some((file, fields));
                        show(&st, &app);
                    }
                }
            });
        });
    }
    show(st, app);
}

/// What the sheet shows of the first frame, and whether it is ready
/// to import.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Preview {
    /// Where the frame would go, as a sentence, or why nothing can.
    pub(crate) text: String,
    /// What remains unknown in the example, if anything.
    pub(crate) note: String,
    /// The frame's name, the folder it would go to (ending in its
    /// separator; empty with none to say) and the name it would be
    /// given, for the plate. All empty with nothing to name.
    pub(crate) from: String,
    pub(crate) folder: String,
    pub(crate) name: String,
    pub(crate) ready: bool,
}

impl Preview {
    /// The first frame `from` written as `to`, which `said` names in
    /// the sentence.
    fn named(from: String, to: &Path, said: String, ready: bool) -> Self {
        let folder = match to.parent().map(tilde) {
            Some(f) if f.is_empty() || f.ends_with(std::path::MAIN_SEPARATOR) => f,
            Some(f) => format!("{f}{}", std::path::MAIN_SEPARATOR),
            None => String::new(),
        };
        Self {
            text: tr!("{} becomes {}", from, said),
            note: String::new(),
            folder,
            name: item_name(to),
            from,
            ready,
        }
    }

    /// The plate's three names.
    fn renamed(&self) -> crate::Renamed {
        crate::Renamed {
            from: self.from.as_str().into(),
            folder: self.folder.as_str().into(),
            name: self.name.as_str().into(),
        }
    }
}

/// Where the first frame would go, or why nothing can; and whether
/// the sheet is ready to import.
pub(crate) fn preview(
    source: Option<&Path>,
    destination: Option<&Path>,
    subfolder: &str,
    name: &str,
    scan: Option<&Scan>,
    first: Option<&(PathBuf, Fields)>,
) -> Preview {
    let Some(_) = source else {
        return Preview::default();
    };
    let (Some(scan), Some((first_file, first))) = (scan, first) else {
        return Preview::default();
    };
    // The frame read for the example is the first the choice takes;
    // another is being read when it is not.
    let Some(item) = scan.items.first().filter(|i| i.file == *first_file) else {
        return Preview::default();
    };
    let mut first = first.clone();
    let (mut subfolder, mut name) = (subfolder.to_string(), name.to_string());
    if name.contains("{date-seq}") || subfolder.contains("{date-seq}") {
        match import::next_date_sequence(first.day) {
            Ok(seq) => first.date_seq = seq,
            // The import itself refuses an unreadable counter file and
            // says why; the example only marks where the number goes.
            Err(e) => {
                tracing::warn!("import: the preview's date sequence: {e:#}");
                subfolder = subfolder.replace("{date-seq}", "[date-seq]");
                name = name.replace("{date-seq}", "[date-seq]");
            }
        }
    }
    let mut opts = Options {
        source: PathBuf::new(),
        destination: destination.map(Path::to_path_buf).unwrap_or_default(),
        subfolder,
        name,
        preset: None,
        fresh: Default::default(),
        backup: None,
        library: None,
        placement: None,
        profiles: Vec::new(),
        verify: false,
    };
    let from = item_name(&item.file);
    let needs_total = opts.subfolder.contains("{total}") || opts.name.contains("{total}");
    let relative = import::relative(&opts, &item.file, &first).and_then(|rel| {
        if !needs_total {
            return Ok(rel);
        }
        // A placeholder shows where the count will go without guessing it.
        opts.subfolder = opts.subfolder.replace("{total}", "[total]");
        opts.name = opts.name.replace("{total}", "[total]");
        import::relative(&opts, &item.file, &first)
    });
    match relative {
        Err(e) => Preview {
            text: tr!("Not a pattern: {e}", e = e),
            ..Preview::default()
        },
        Ok(rel) => {
            let mut preview = match destination {
                None => Preview::named(from, &rel, rel.display().to_string(), false),
                Some(d) => {
                    let to = d.join(rel);
                    Preview::named(from, &to, tilde(&to), true)
                }
            };
            if needs_total {
                preview.note = tr!("The total is checked when import starts.");
            }
            preview
        }
    }
}

fn item_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Put what the state knows on the sheet: the folders, the note, the
/// preview and whether Import is on.
pub(crate) fn show(st: &State, app: &App) {
    // A folder that is not there is said so, and never made: a
    // remembered backup drive that is not plugged in would otherwise
    // be recreated as a folder on the system disk.
    // Said on a line of its own: the end of a long path is elided.
    let missing = |p: &Option<PathBuf>, there: Option<bool>| p.is_some() && there == Some(false);
    app.set_import_source(path_text(&st.import.source));
    show_destinations(st, app);
    app.set_import_backup(path_text(&st.import.backup));
    let note = if missing(&st.import.destination, st.import.destination_there) {
        tr!("Destination missing; is the drive connected?")
    } else if missing(&st.import.backup, st.import.backup_there) {
        tr!("Backup missing; is the drive connected?")
    } else if st.import.backup.is_some() && st.import.same_drive {
        tr!("Backup is on the same drive.")
    } else {
        String::new()
    };
    app.set_import_folders_note(note.into());
    app.set_import_place(path_text(&st.import.place));
    // Add in place: a folder chosen and read, with frames in it.
    if app.get_import_mode() == ADD_IN_PLACE {
        let frames = st.import.place_read.map_or(0, |h| h.frames);
        app.set_import_count(frames as i32);
        app.set_import_ready(st.import.place.is_some() && frames > 0 && st.import.job.is_none());
        return;
    }
    let chosen = chosen(st, app);
    let count = chosen.as_ref().map_or(0, |s| s.items.len());
    app.set_import_count(count as i32);
    app.set_import_facts(super::tally(
        chosen.as_ref().map(scan_facts).unwrap_or_default(),
    ));
    show_days(
        app,
        st.import.scan.as_ref().map_or_else(Vec::new, |s| {
            day_rows(
                s,
                Kinds::from_key(&app.get_import_kinds()),
                &st.import.days_out,
            )
        }),
    );
    let preview = preview(
        st.import.source.as_deref(),
        st.import.destination.as_deref(),
        &app.get_import_subfolder(),
        &app.get_import_name(),
        chosen.as_ref(),
        st.import.first.as_ref(),
    );
    let ready = preview.ready;
    app.set_import_renamed(preview.renamed());
    app.set_import_preview(preview.text.into());
    app.set_import_preview_note(preview.note.into());
    let folders = st.import.destination_there == Some(true)
        && (st.import.backup.is_none() || st.import.backup_there == Some(true));
    app.set_import_ready(ready && folders && count > 0 && st.import.job.is_none());
}

/// Look at whether the destination and the backup are there, and on
/// which drive, on a thread; the answer is heard by [`folders_looked`].
pub(crate) fn look_at_folders(st: &mut State, app: &App) {
    // Every new destination comes by here.
    if let Some(to) = &st.import.destination
        && !st.import.folders.contains(to)
        && !st.views.library.roots.locals().contains(to)
    {
        st.import.folders.push(to.clone());
    }
    st.import.folders_generation += 1;
    let generation = st.import.folders_generation;
    st.import.destination_there = None;
    st.import.backup_there = None;
    st.import.same_drive = false;
    show(st, app);
    let (dest, backup) = (st.import.destination.clone(), st.import.backup.clone());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let looked = look(dest.as_deref(), backup.as_deref());
        let leads = dest.and_then(|d| dunce::canonicalize(d).ok());
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                let mut st = state.borrow_mut();
                on_its_root(&mut st, generation, leads);
                folders_looked(&mut st, &app, generation, looked);
            }
        });
    });
}

/// A destination that leads to a root offered, by a link, is that
/// root: the same folder, so what was looked at stands, and the list
/// has it once, by the root's name.
fn on_its_root(st: &mut State, generation: u64, leads: Option<PathBuf>) {
    if generation == st.import.folders_generation
        && let Some(leads) = leads
        && st.views.library.roots.locals().contains(&leads)
    {
        let link = st.import.destination.replace(leads);
        st.import.folders.retain(|f| Some(f) != link.as_ref());
    }
}

/// What [`look_at_folders`] finds: the destination there, the backup
/// there, the two on one drive.
pub(crate) type Looked = (Option<bool>, Option<bool>, bool);

pub(crate) fn look(dest: Option<&Path>, backup: Option<&Path>) -> Looked {
    let there = |p: Option<&Path>| p.map(Path::is_dir);
    let same = match (dest, backup) {
        (Some(d), Some(b)) if d.is_dir() && b.is_dir() => {
            import::same_device(d, b).unwrap_or(false)
        }
        _ => false,
    };
    (there(dest), there(backup), same)
}

pub(crate) fn folders_looked(st: &mut State, app: &App, generation: u64, looked: Looked) {
    if generation != st.import.folders_generation {
        return;
    }
    (
        st.import.destination_there,
        st.import.backup_there,
        st.import.same_drive,
    ) = looked;
    if st.import.same_drive {
        tracing::warn!("import: the backup is on the same drive as the destination");
    }
    show(st, app);
}

/// Read what `source` holds, on a thread; the answer is heard by
/// [`scanned`] unless another reading was asked for since.
fn read_source(st: &mut State, app: &App, source: PathBuf) {
    st.import.generation += 1;
    let generation = st.import.generation;
    st.import.source = Some(source.clone());
    st.import.scan = None;
    st.import.first = None;
    st.import.days_out.clear();
    if let Some(stop) = st.import.dating.take() {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    app.set_import_note(tr!("reading {}...", source.display()).into());
    show(st, app);
    let kinds = Kinds::from_key(&app.get_import_kinds());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let read = import::scan(&source).map(|scan| {
            // The first frame of the kinds chosen, every day taken.
            let taken = scan.chosen(&Choice {
                kinds,
                ..Choice::default()
            });
            let first = taken.items.first().map(|item| {
                let read = import::read_frame(&item.file);
                let fields = Fields {
                    folder: crate::naming::folder_under(&source, &item.file),
                    ..read.0.clone()
                };
                (item.file.clone(), fields, read)
            });
            let mut scan = scan;
            // Read once: its day is listed, and the import names it by
            // what was read.
            let first = first.map(|(file, fields, read)| {
                scan.take_read(&file, read);
                (file, fields)
            });
            (scan, first)
        });
        let seconds = started.elapsed().as_secs_f64();
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                scanned(&mut state.borrow_mut(), &app, generation, read, seconds);
            }
        });
    });
}

/// Read what Add in place's `folder` holds, on a thread; the answer
/// is heard by [`place_read`] unless another was asked for since.
pub(crate) fn read_place(st: &mut State, app: &App, folder: PathBuf) {
    st.import.place_generation += 1;
    let generation = st.import.place_generation;
    st.import.place = Some(folder.clone());
    st.import.place_read = None;
    app.set_import_place_note(tr!("reading {}...", folder.display()).into());
    app.set_import_place_facts(super::tally(Vec::new()));
    show(st, app);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let read = import::scan(&folder).map(|scan| Held {
            frames: scan.items.len(),
            subfolders: import::subfolders(&folder),
            unreadable: scan.unreadable,
        });
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                place_read(&mut state.borrow_mut(), &app, generation, read);
            }
        });
    });
}

/// What Add in place's reading found, on the window's thread.
pub(crate) fn place_read(st: &mut State, app: &App, generation: u64, read: Result<Held>) {
    if generation != st.import.place_generation {
        return;
    }
    match read {
        Ok(held) => {
            app.set_import_place_note(
                if held.frames == 0 {
                    tr!("no frames here the editor opens")
                } else {
                    unreadable_words(held.unreadable)
                }
                .into(),
            );
            app.set_import_place_facts(super::tally(place_facts(&held)));
            st.import.place_read = Some(held);
        }
        Err(e) => {
            app.set_import_place_note(format!("{e:#}").into());
            app.set_import_place_facts(super::tally(Vec::new()));
            st.import.place_read = None;
        }
    }
    show(st, app);
}

/// Add in place: the folder added to the library as Add a root adds
/// one, and opened; nothing copied, nothing written beside its
/// frames. The sheet goes.
pub(crate) fn add_in_place(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) {
    let folder = {
        let st = state.borrow();
        let ready = st.import.place_read.is_some_and(|h| h.frames > 0);
        match st.import.place.clone() {
            Some(folder) if ready && st.import.job.is_none() => folder,
            _ => return,
        }
    };
    app.set_import_open(false);
    crate::roots::add_and_open(state, app, worker, &folder);
}

/// What the source reading found, on the window's thread.
pub(crate) fn scanned(
    st: &mut State,
    app: &App,
    generation: u64,
    read: Result<(Scan, Option<(PathBuf, Fields)>)>,
    seconds: f64,
) {
    if generation != st.import.generation {
        return;
    }
    match read {
        Ok((scan, first)) => {
            tracing::info!(
                "import: {} holds {} ({} files, {} left) read in {:.2} s{}",
                st.import
                    .source
                    .as_deref()
                    .unwrap_or(Path::new(""))
                    .display(),
                import::frames(scan.items.len()),
                scan.files(),
                scan.left.len(),
                seconds,
                st.import
                    .asked_at
                    .map(|t| format!(
                        ", {:.2} s after the sheet was asked for",
                        t.elapsed().as_secs_f64()
                    ))
                    .unwrap_or_default()
            );
            app.set_import_note(scan_rest(&scan).into());
            st.import.scan = Some(scan);
            st.import.first = first;
        }
        Err(e) => {
            app.set_import_note(format!("{e:#}").into());
            st.import.scan = None;
            st.import.first = None;
        }
    }
    date(st, app);
    // The kinds may have changed while it read.
    chose(st, app);
}

/// Open the sheet: the remembered choices the first time, a card
/// looked for when no source is chosen yet, the source read again
/// when one is (a card taken out and another put in).
pub(crate) fn ask(st: &mut State, app: &App) {
    if st.import.job.is_some() {
        return;
    }
    st.import.asked_at = Some(std::time::Instant::now());
    // Copy is where the sheet opens, whatever it was left on.
    app.set_import_mode(COPY.into());
    if !st.import.filled {
        st.import.filled = true;
        // From the file this run writes to, so a snapshot or a test
        // shows the defaults and never the user's.
        let kept = st
            .window
            .settings_file
            .as_deref()
            .map(settings::Settings::load_from)
            .unwrap_or_default()
            .import;
        let path = |s: &str| (!s.is_empty()).then(|| PathBuf::from(s));
        // Where the last import went, else the first root, else the
        // desktop's pictures.
        if st.import.destination.is_none() {
            st.import.destination = path(&kept.destination)
                .or_else(|| st.views.library.roots.locals().into_iter().next())
                .or_else(dirs::picture_dir)
                .or_else(|| {
                    // A desktop with no user-dirs file still has one.
                    dirs::home_dir()
                        .map(|h| h.join("Pictures"))
                        .filter(|p| p.is_dir())
                });
        }
        if st.import.backup.is_none() {
            st.import.backup = path(&kept.backup);
        }
        app.set_import_subfolder(kept.subfolder.into());
        app.set_import_name(kept.name.into());
        app.set_import_kinds(Kinds::from_key(&kept.kinds).key().into());
        // The list's own spelling of it: a name remembered before the
        // list's names lost their control characters is still found.
        app.set_import_preset(if kept.preset.is_empty() {
            slint::SharedString::new()
        } else {
            named(st, &kept.preset)
                .map_or(kept.preset, |e| e.preset.name.clone())
                .into()
        });
    }
    let names: Vec<slint::SharedString> = st
        .develop
        .presets
        .iter()
        .map(|e| slint::SharedString::from(e.preset.name.as_str()))
        .collect();
    let keys: Vec<slint::SharedString> = std::iter::once(slint::SharedString::new())
        .chain(names.iter().cloned())
        .collect();
    let labels: Vec<slint::SharedString> = std::iter::once(no_preset().into())
        .chain(
            st.develop
                .presets
                .iter()
                .map(|e| slint::SharedString::from(preset_shown(&e.preset.name))),
        )
        .collect();
    let index = keys
        .iter()
        .position(|k| *k == app.get_import_preset())
        .unwrap_or(0);
    app.set_import_preset(keys[index].clone());
    app.set_import_presets(ModelRc::new(VecModel::from(keys)));
    app.set_import_preset_labels(ModelRc::new(VecModel::from(labels)));
    app.set_import_preset_index(index as i32);
    app.set_import_open(true);
    st.import.folders.clear();
    look_at_folders(st, app);
    match st.import.source.clone() {
        Some(source) => read_source(st, app, source),
        None => {
            app.set_import_note(tr!("looking for a card...").into());
            app.set_import_facts(super::tally(Vec::new()));
            show(st, app);
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let started = std::time::Instant::now();
                let volumes = import::volumes();
                let card = import::find_card(&volumes);
                let seconds = started.elapsed().as_secs_f64();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
                        return;
                    };
                    let mut st = state.borrow_mut();
                    found(&mut st, &app, card, volumes.len(), seconds);
                });
            });
        }
    }
}

/// What the card search found, on the window's thread. A source
/// chosen by hand meanwhile wins.
pub(crate) fn found(
    st: &mut State,
    app: &App,
    card: Option<PathBuf>,
    volumes: usize,
    seconds: f64,
) {
    tracing::info!(
        "import: {} volumes looked at in {:.3} s: {}",
        volumes,
        seconds,
        card.as_deref()
            .map_or_else(|| "no card".to_string(), |c| c.display().to_string())
    );
    if st.import.source.is_some() {
        return;
    }
    match card {
        Some(card) => read_source(st, app, card),
        None => {
            app.set_import_note(tr!("no card found; choose the folder to import from").into());
            app.set_import_facts(super::tally(Vec::new()));
            show(st, app);
        }
    }
}

/// Start the import the sheet describes, on a thread; the sheet goes.
pub(crate) fn start(st: &mut State, app: &App) {
    let (Some(opts), Some(scan), Some(card)) =
        (options(st, app), chosen(st, app), st.import.scan.clone())
    else {
        return;
    };
    let choice = choice(st, app);
    if let Err(e) = import::check(&opts) {
        app.set_import_preview(format!("{e:#}").into());
        app.set_import_preview_note("".into());
        app.set_import_renamed(crate::Renamed::default());
        app.set_import_ready(false);
        return;
    }
    // Kept for next time now, not at the close: a run that ends
    // badly still remembers where its frames went.
    if let Some(file) = &st.window.settings_file {
        settings::Settings::change_at(file, |kept| {
            kept.import = settings::ImportChoices {
                destination: opts.destination.to_string_lossy().into_owned(),
                subfolder: opts.subfolder.clone(),
                name: opts.name.clone(),
                backup: opts
                    .backup
                    .as_deref()
                    .map(|b| b.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                preset: opts
                    .preset
                    .as_ref()
                    .map(|p| p.name.clone())
                    .unwrap_or_default(),
                kinds: Kinds::from_key(&app.get_import_kinds()).key().into(),
            };
        });
    }
    // The import reads what days are left itself.
    if let Some(stop) = st.import.dating.take() {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let job = Arc::new(Job::default());
    st.import.job = Some(job.clone());
    st.import.folder_at_start = browsed_folder(st);
    st.import.closing = false;
    st.import.gave_up = false;
    app.set_import_open(false);
    app.set_import_running(true);
    app.set_import_stopping(false);
    // On the jobs list, a frame at a time.
    st.work.jobs.start_work(
        tr!("Import {n} frame" | "Import {n} frames" % scan.items.len()),
        scan.items.len(),
        crate::jobs::Kind::Import,
        true,
    );
    st.work.jobs.show(app);
    say(
        app,
        tr!("importing {n} frame..." | "importing {n} frames..." % scan.items.len()),
    );
    let weak = app.as_weak();
    st.import.thread = Some(std::thread::spawn(move || {
        let progress_weak = weak.clone();
        let progress = move |progress: import::Progress<'_>| {
            let line = progress.line();
            let name = progress.name().to_string();
            let done = match progress {
                import::Progress::Importing(i, _, _) => i,
                _ => 0,
            };
            let _ = progress_weak.upgrade_in_event_loop(move |app| {
                let closing = STATE.with(|s| {
                    s.borrow().as_ref().is_some_and(|state| {
                        let mut st = state.borrow_mut();
                        st.import.in_hand = name;
                        if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Import) {
                            st.work.jobs.progress(id, done, line.clone());
                            st.work.jobs.show(&app);
                        }
                        st.import.closing
                    })
                });
                if app.get_import_running() && !closing {
                    say(&app, line);
                }
            });
        };
        // The frames whose day was not read yet are read now, and the
        // choice is taken by the days their date folders get: what is
        // counted and copied is what is named, never the files' times.
        let (scan, report) = import::run_chosen(&opts, card, &choice, &job, progress);
        import::log_report(&opts, &scan, &report);
        // Canonical as the roots are, made here and not on the window's
        // thread: the destination may be a share.
        let landed: Vec<PathBuf> = report
            .folders
            .iter()
            .map(|(f, _)| dunce::canonicalize(f).unwrap_or_else(|_| f.clone()))
            .collect();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let Some(state) = STATE.with(|s| s.borrow().clone()) else {
                return;
            };
            finished(&state, &app, &opts, report, &landed);
        });
    }));
}

/// The import is done, however it went: the line said, the folder that
/// took the most frames opened in the browser, and the folders it wrote
/// to under a root (`landed`, canonical) passed over.
pub(crate) fn finished(
    state: &Rc<Shared>,
    app: &App,
    opts: &Options,
    report: Report,
    landed: &[PathBuf],
) {
    let (closing, moved) = {
        let mut st = state.borrow_mut();
        st.import.job = None;
        // Its last act was to post this; it ends on its own.
        st.import.thread = None;
        let moved = browsed_folder(&st) != st.import.folder_at_start;
        (std::mem::take(&mut st.import.closing), moved)
    };
    app.set_import_running(false);
    app.set_import_stopping(false);
    if closing {
        // The window was asked to close and waited for this.
        tracing::info!("import: the frame in hand landed; closing");
        let _ = slint::quit_event_loop();
        return;
    }
    let mut line = report.line(Path::new(&tilde(&opts.destination)));
    // Nothing new is nothing to open; and a user who went to another
    // folder while it ran is not taken away from it.
    if report.frames > 0
        && let Some(folder) = report.main_folder().map(Path::to_path_buf)
    {
        if moved {
            line.push_str(&tr!("; open {} to see them", tilde(&folder)));
        } else if let Some(worker) = WORKER.with(|w| w.borrow().clone()) {
            open_folder(state, app, &worker, &folder);
        }
    }
    pass_landed(&state.borrow(), landed);
    // After the open, whose own words would stand over these.
    say(app, line.clone());
    {
        let mut st = state.borrow_mut();
        if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Import) {
            if report.error.is_some() || report.unreadable > 0 {
                st.work.jobs.mark_failed(id);
            }
            st.work.jobs.finish(id, report.canceled, line.clone());
            st.work.jobs.show(app);
        }
    }
    // The grid's pane (or its header, the pane put away) says it for
    // a while and then lets it go; the status plate keeps it until the
    // next words.
    let weak = app.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_secs(20), move || {
        if let Some(app) = weak.upgrade()
            && !app.get_import_running()
            && app.get_import_status() == line.as_str()
        {
            app.set_import_status("".into());
        }
    });
    let st = state.borrow();
    show(&st, app);
}

/// The folders an import wrote to under a root, each passed over on the
/// indexer's thread. A watcher sees an import's frames land, but a root
/// on a network mount has none (its timer passes over it minutes later),
/// nor has a root whose watch could not start, and the frames were in
/// nobody's index until then. The folder opened too: the window's pass
/// over it is dropped once the user leaves it, and this one is a stat a
/// file when that pass has done it.
fn pass_landed(st: &State, landed: &[PathBuf]) {
    let Some(indexer) = &st.views.index else {
        return;
    };
    let changes: Vec<greycard_library::Change> = landed
        .iter()
        .filter(|f| st.views.library.roots.root_of(f).is_some())
        .cloned()
        .map(greycard_library::Change::Folder)
        .collect();
    if !changes.is_empty() {
        tracing::info!(
            "import: {} folder(s) under a root passed over",
            changes.len()
        );
        indexer.asker().changes(changes);
    }
}

/// The folder the browser shows: its first file's.
fn browsed_folder(st: &State) -> Option<PathBuf> {
    st.files
        .first()
        .and_then(|f| f.parent())
        .map(Path::to_path_buf)
}

/// The event loop has ended with an import still running (a batch
/// run's capture, or a close that gave up): stop it after the file in
/// hand and wait for that, but never longer than `limit`, and say so
/// when it gives up. A read that hangs on a dying card must not keep
/// a process alive with no window.
pub(crate) fn leave(sheet: &mut Sheet, limit: std::time::Duration) {
    if let Some(job) = &sheet.job {
        job.cancel();
        tracing::info!("import: the window closed; stopping after the file in hand");
    }
    let Some(thread) = sheet.thread.take() else {
        return;
    };
    if sheet.gave_up {
        return;
    }
    let started = std::time::Instant::now();
    while !thread.is_finished() {
        if started.elapsed() >= limit {
            tracing::warn!(
                "import: gave up after {:.0} s waiting on {}; its temporary is left, and \
                 a later import into that folder sweeps it",
                limit.as_secs_f64(),
                sheet.in_hand
            );
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = thread.join();
}

/// The window's close asked for while an import runs: the import is
/// stopped after the frame in hand, the window stays up saying so, and
/// closes itself once that frame lands ([`finished`]); if it has not
/// landed after [`CLOSE_WAIT`], the window closes anyway and the log
/// says what was left.
pub(crate) fn close_asked(st: &mut State, app: &App) -> bool {
    let Some(job) = &st.import.job else {
        return false;
    };
    job.cancel();
    st.import.closing = true;
    app.set_import_stopping(true);
    say(
        app,
        tr!(
            "finishing {}... the window closes once it has landed",
            st.import.in_hand
        ),
    );
    slint::Timer::single_shot(CLOSE_WAIT, move || {
        let Some(state) = STATE.with(|s| s.borrow().clone()) else {
            return;
        };
        let mut st = state.borrow_mut();
        if !st.import.closing {
            return;
        }
        st.import.gave_up = true;
        tracing::warn!(
            "import: {} had not landed after {:.0} s; closing without it",
            st.import.in_hand,
            CLOSE_WAIT.as_secs_f64()
        );
        let _ = slint::quit_event_loop();
    });
    true
}

/// `--sheet imported`: press Import once the source has been read,
/// looking every 20 ms for up to `tries` looks.
pub(crate) fn start_when_read(app: &App, tries: u32) {
    let weak = app.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(20), move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if app.get_import_ready() {
            app.invoke_import_started();
        } else if tries > 0 {
            start_when_read(&app, tries - 1);
        } else {
            tracing::warn!("--sheet imported: the sheet never became ready");
        }
    });
}

/// The import's words: on the status line, and in the grid's left
/// pane, since the grid covers the line.
fn say(app: &App, line: String) {
    app.set_status(line.as_str().into());
    app.set_import_status(line.into());
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.window().on_close_requested(move || {
            let Some(app) = weak.upgrade() else {
                return slint::CloseRequestResponse::HideWindow;
            };
            let mut st = state.borrow_mut();
            if close_asked(&mut st, &app) || crate::panel::move_frames::close_asked(&mut st, &app) {
                slint::CloseRequestResponse::KeepWindowShown
            } else {
                slint::CloseRequestResponse::HideWindow
            }
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_asked(move || {
            let app = weak.unwrap();
            ask(&mut state.borrow_mut(), &app);
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_pattern_changed(move || {
            let app = weak.unwrap();
            show(&state.borrow(), &app);
        });
    }
    {
        let state = state.clone();
        app.on_import_sheet_closed(move || {
            closed(&mut state.borrow_mut());
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_kinds_changed(move || {
            let app = weak.unwrap();
            chose(&mut state.borrow_mut(), &app);
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_day_toggled(move |i| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            let Some(row) = app.get_import_days().row_data(i.max(0) as usize) else {
                return;
            };
            let Ok(day) = chrono::NaiveDate::parse_from_str(&row.name, "%Y-%m-%d") else {
                return;
            };
            if !st.import.days_out.remove(&day) {
                st.import.days_out.insert(day);
            }
            chose(&mut st, &app);
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_backup_cleared(move || {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            st.import.backup = None;
            look_at_folders(&mut st, &app);
        });
    }
    {
        let (state, worker) = (state.clone(), worker.clone());
        let weak = app.as_weak();
        app.on_import_started(move || {
            let app = weak.unwrap();
            if app.get_import_mode() == ADD_IN_PLACE {
                add_in_place(&state, &app, &worker);
            } else {
                start(&mut state.borrow_mut(), &app);
            }
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_stop(move || {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Some(job) = &st.import.job {
                job.cancel();
                app.set_import_stopping(true);
                say(&app, tr!("stopping the import after the frame in hand..."));
                if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Import) {
                    st.work.jobs.stopping(id);
                    st.work.jobs.show(&app);
                }
            }
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_to_picked(move |path| {
            pick_destination(&mut state.borrow_mut(), &weak.unwrap(), &path);
        });
    }
    {
        let state = state.clone();
        let weak = app.as_weak();
        app.on_import_choose(move |which| {
            let app = weak.unwrap();
            let st = state.borrow();
            // To's Choose... is a row of its list, and the pick put the
            // list on it: back on the folder To has, which a chooser
            // canceled leaves it.
            show(&st, &app);
            let (title, now) = match which.as_str() {
                // The folder chooser's title for the import sheet's row
                "source" => (tr!("Import from"), &st.import.source),
                // The folder chooser's title for the import sheet's row
                "destination" => (tr!("Import to"), &st.import.destination),
                // The folder chooser's title for the import sheet's row
                "place" => (tr!("Add to the library in place"), &st.import.place),
                // The folder chooser's title for the import sheet's row
                _ => (tr!("Back up to"), &st.import.backup),
            };
            let start = now
                .clone()
                .or_else(dirs::picture_dir)
                .or_else(dirs::home_dir)
                .unwrap_or_default();
            let which = which.to_string();
            let weak = app.as_weak();
            chooser::choose_folder(title, start, move |chosen| {
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
                        return;
                    };
                    let mut st = state.borrow_mut();
                    match chosen {
                        Ok(Some(folder)) => match which.as_str() {
                            "source" => read_source(&mut st, &app, folder),
                            "place" => read_place(&mut st, &app, folder),
                            "destination" => {
                                st.import.destination = Some(folder);
                                look_at_folders(&mut st, &app);
                            }
                            _ => {
                                st.import.backup = Some(folder);
                                look_at_folders(&mut st, &app);
                            }
                        },
                        Ok(None) => {}
                        Err(e) => {
                            tracing::warn!("folder chooser: {e:#}");
                            app.set_import_note(chooser::chooser_failed(&e).into());
                        }
                    }
                    show(&st, &app);
                });
            });
        });
    }
}

/// `--import SRC --to DEST`: the import with no window, its progress
/// and its end in the log and on the terminal. A failure is the exit
/// code's. `opts` as the flags give it; the preset is named by
/// `preset` and looked up here, and the camera profiles listed here.
pub(crate) fn headless(opts: Options, preset: Option<&str>) -> Result<std::process::ExitCode> {
    let preset = match preset {
        None => None,
        Some(name) => Some(
            preset::Store::user()
                .and_then(|s| {
                    // The shipped presets, as the window's first run
                    // puts them there.
                    s.seed();
                    s.find(name)
                })
                .with_context(|| format!("no preset called {name}"))?
                .preset,
        ),
    };
    let opts = Options {
        source: import::resolve(&opts.source),
        destination: import::resolve(&opts.destination),
        backup: opts.backup.as_deref().map(import::resolve),
        preset,
        fresh: crate::settings::Shared::load().fresh(preset::Store::user().as_ref()),
        profiles: greycard_edit_io::profiles::list(),
        ..opts
    };
    // Checked before anything is made: a destination on the card is
    // refused, not made and then refused.
    import::check(&opts)?;
    // The command line named them, so they are made; the sheet only
    // takes folders that are there.
    std::fs::create_dir_all(&opts.destination)
        .with_context(|| format!("making {}", opts.destination.display()))?;
    if let Some(b) = &opts.backup {
        std::fs::create_dir_all(b).with_context(|| format!("making {}", b.display()))?;
    }
    let scan = import::scan(&opts.source)?;
    let report = import::run(&opts, &scan, &Job::default(), |progress| {
        tracing::info!("{}", progress.line());
    });
    import::log_report(&opts, &scan, &report);
    // The status line's words, for whoever ran it: the log is a file.
    eprintln!("{}", report.line(&opts.destination));
    Ok(exit_code(&report))
}

/// `--import`'s exit: 1 when it stopped on an error; 2 when it went
/// through but did not reach every frame (a folder that could not be
/// read), as `--export` says a run that left frames out; 0 when it
/// imported everything there was.
pub(crate) fn exit_code(report: &Report) -> std::process::ExitCode {
    if report.error.is_some() {
        std::process::ExitCode::FAILURE
    } else if report.unreadable > 0 {
        std::process::ExitCode::from(2)
    } else {
        std::process::ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use greycard_edit::preset::{Entry, Section};
    use greycard_edit::{Edit, Preset};
    use slint::Model;

    use super::*;
    use crate::naming::Day;

    fn fields() -> Fields {
        Fields {
            day: Day {
                year: 2026,
                month: 9,
                day: 24,
                hour: 0,
                minute: 0,
                second: 0,
            },
            milliseconds: 0,
            name: "IMG_0001".into(),
            camera: "Canon EOS R6".into(),
            seq: 1,
            total: 0,
            date_seq: 1,
            folder: String::new(),
            title: String::new(),
        }
    }

    /// The options `--import SRC --to DEST [--backup DIR]` makes.
    fn flags(source: &Path, to: &Path, backup: Option<&Path>) -> Options {
        Options {
            source: source.to_path_buf(),
            destination: to.to_path_buf(),
            subfolder: String::new(),
            name: "{name}".into(),
            preset: None,
            fresh: Default::default(),
            backup: backup.map(Path::to_path_buf),
            library: None,
            placement: None,
            profiles: Vec::new(),
            verify: false,
        }
    }

    fn scan_of(names: &[&str]) -> Scan {
        Scan {
            items: names
                .iter()
                .map(|n| import::Item {
                    file: PathBuf::from("card").join(n),
                    companions: Vec::new(),
                })
                .collect(),
            ..Scan::default()
        }
    }

    /// The tokens of `scan_of`'s first frame, with its file.
    fn first() -> (PathBuf, Fields) {
        (PathBuf::from("card").join("IMG_0001.CR3"), fields())
    }

    #[test]
    fn the_preview_names_the_first_frame_s_path_or_why_not() {
        let scan = scan_of(&["IMG_0001.CR3"]);
        let dest = Path::new("photos");
        let said = preview(
            Some(Path::new("card")),
            Some(dest),
            "{yyyy}/{date}",
            "{camera}-{seq}",
            Some(&scan),
            Some(&first()),
        );
        assert!(said.ready);
        let folder = dest.join("2026").join("2026-09-24");
        let want = folder.join("Canon EOS R6-0001.CR3");
        assert_eq!(
            said.text,
            format!("IMG_0001.CR3 becomes {}", want.display())
        );
        // The plate's parts: the folder and the name are the path whole.
        assert_eq!(said.from, "IMG_0001.CR3");
        assert_eq!(
            said.folder,
            format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR)
        );
        assert_eq!(said.name, "Canon EOS R6-0001.CR3");
        assert_eq!(
            format!("{}{}", said.folder, said.name),
            want.display().to_string()
        );
        // No destination yet: the name with no folder, and not ready.
        let said = preview(
            Some(Path::new("card")),
            None,
            "",
            "{name}",
            Some(&scan),
            Some(&first()),
        );
        assert!(!said.ready);
        assert_eq!(said.text, "IMG_0001.CR3 becomes IMG_0001.CR3");
        assert_eq!(
            (said.from.as_str(), said.folder.as_str(), said.name.as_str()),
            ("IMG_0001.CR3", "", "IMG_0001.CR3")
        );
        // A pattern that is not one says so, and names nothing.
        let said = preview(
            Some(Path::new("card")),
            Some(dest),
            "",
            "{lens}",
            Some(&scan),
            Some(&first()),
        );
        assert!(!said.ready);
        assert!(
            said.text.starts_with("Not a pattern: {lens}"),
            "{}",
            said.text
        );
        assert_eq!(said.name, "");
        let said = preview(
            Some(Path::new("card")),
            Some(dest),
            "",
            "{seq} of {total}",
            Some(&scan),
            Some(&first()),
        );
        assert!(said.ready);
        assert_eq!(said.name, "0001 of [total].CR3");
        assert_eq!(
            said.text,
            format!(
                "IMG_0001.CR3 becomes {}",
                dest.join("0001 of [total].CR3").display()
            )
        );
        assert_eq!(said.note, "The total is checked when import starts.");
        let said = preview(
            Some(Path::new("card")),
            None,
            "{total}/{total}",
            "{name}-{total}",
            Some(&scan),
            Some(&first()),
        );
        assert!(!said.ready);
        assert_eq!(
            said.folder,
            format!(
                "{}{}",
                Path::new("[total]").join("[total]").display(),
                std::path::MAIN_SEPARATOR
            )
        );
        assert_eq!(said.name, "IMG_0001-[total].CR3");
        assert_eq!(said.note, "The total is checked when import starts.");
        let said = preview(
            Some(Path::new("card")),
            Some(dest),
            "{total}",
            "{bad}",
            Some(&scan),
            Some(&first()),
        );
        assert!(!said.ready);
        assert!(said.text.starts_with("Not a pattern: {bad}"));
        assert!(said.note.is_empty());
        // Nothing read yet: nothing to say.
        assert_eq!(
            preview(
                Some(Path::new("card")),
                Some(dest),
                "",
                "{name}",
                None,
                None
            ),
            Preview::default()
        );
    }

    #[test]
    fn the_figures_count_frames_files_and_what_is_left() {
        let said = |scan: &Scan| -> Vec<(String, String)> {
            scan_facts(scan)
                .iter()
                .map(|f| (f.value.to_string(), f.label.to_string()))
                .collect()
        };
        let pair = |v: &str, l: &str| (v.to_string(), l.to_string());
        let mut scan = scan_of(&["a.CR3", "b.JPG"]);
        assert_eq!(said(&scan), [pair("2", "Frames"), pair("2", "Files")]);
        assert_eq!(scan_rest(&scan), "");
        scan.items[0].companions.push(PathBuf::from("card/a.JPG"));
        scan.left.push(PathBuf::from("card/MVI.MP4"));
        assert_eq!(
            said(&scan),
            [
                pair("2", "Frames"),
                pair("3", "Files"),
                pair("1", "Left on the card")
            ]
        );
        assert!(said(&Scan::default()).is_empty());
        assert_eq!(
            scan_rest(&Scan::default()),
            "no frames here the editor opens"
        );
    }

    /// Ctrl+Shift+I opens the sheet with nothing open, the remembered
    /// patterns on it and the presets offered; a card found fills the
    /// source, and a source picked by hand first is not replaced.
    #[test]
    fn the_sheet_opens_on_the_key_and_takes_a_card_found() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut edit = Edit::default();
        edit.light.exposure = 0.3;
        state.borrow_mut().develop.presets = vec![Entry {
            path: PathBuf::from("x.gcp"),
            preset: Preset::from_edit("Warm", &edit, &[Section::Light]),
        }];
        let control = slint::platform::Key::Control;
        let shift = slint::platform::Key::Shift;
        use slint::platform::WindowEvent;
        for k in [control, shift] {
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: k.into() });
        }
        crate::testing::press(&app, "I");
        for k in [shift, control] {
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text: k.into() });
        }
        assert!(app.get_import_open());
        assert_eq!(app.get_import_presets().row_count(), 2);
        assert_eq!(app.get_import_preset(), "", "none, by its key");
        assert!(!app.get_import_ready());

        // The search's answer, as its thread would post it.
        let dir =
            std::env::temp_dir().join(format!("greycard-import-sheet-{}", std::process::id()));
        let card = dir.join("EOS_DIGITAL/DCIM");
        std::fs::create_dir_all(card.join("100CANON")).unwrap();
        found(&mut state.borrow_mut(), &app, Some(card.clone()), 3, 0.001);
        assert_eq!(
            state.borrow().import.source.as_deref(),
            Some(card.as_path())
        );
        let generation = state.borrow().import.generation;
        // And the reading's, with a frame and a destination: ready.
        state.borrow_mut().import.destination = Some(dir.join("photos"));
        scanned(
            &mut state.borrow_mut(),
            &app,
            generation,
            Ok((
                {
                    let mut s = scan_of(&["IMG_0001.CR3"]);
                    date_as(&mut s, &["2026-09-24"]);
                    s
                },
                Some(first()),
            )),
            0.01,
        );
        // Not until the destination has been looked at and is there.
        assert!(!app.get_import_ready());
        let folders = state.borrow().import.folders_generation;
        folders_looked(
            &mut state.borrow_mut(),
            &app,
            folders,
            (Some(true), None, false),
        );
        assert!(app.get_import_ready());
        assert_eq!(app.get_import_count(), 1);
        assert_eq!(
            crate::panel::told(&app.get_import_facts()),
            "1 Frame, 1 File"
        );
        assert_eq!(app.get_import_note(), "");
        // An older reading that answers late says nothing.
        scanned(
            &mut state.borrow_mut(),
            &app,
            generation - 1,
            Ok((Scan::default(), None)),
            0.01,
        );
        assert_eq!(app.get_import_count(), 1);
        // A card found after one was chosen by hand is not taken.
        found(
            &mut state.borrow_mut(),
            &app,
            Some(dir.join("other")),
            3,
            0.001,
        );
        assert_eq!(
            state.borrow().import.source.as_deref(),
            Some(card.as_path())
        );
        // Escape closes the sheet.
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(!app.get_import_open());
        crate::testing::remove_dir_retry(&dir);
    }

    /// The frames of `scan` dated, in order, as the days read would date
    /// them, so no reading of them starts.
    fn date_as(scan: &mut Scan, days: &[&str]) {
        let files: Vec<PathBuf> = scan.items.iter().map(|i| i.file.clone()).collect();
        for (file, d) in files.iter().zip(days) {
            scan.take_read(file, read_on(d));
        }
    }

    /// A sheet with `scan` read from "card", going to "photos".
    fn read_in(state: &Rc<Shared>, app: &App, scan: Scan, first: Option<(PathBuf, Fields)>) {
        let generation = {
            let mut st = state.borrow_mut();
            st.import.source = Some(PathBuf::from("card"));
            st.import.destination = Some(PathBuf::from("photos"));
            st.import.generation
        };
        scanned(
            &mut state.borrow_mut(),
            app,
            generation,
            Ok((scan, first)),
            0.01,
        );
    }

    /// A frame's read as the days' reading posts it, its day `d`.
    fn read_on(d: &str) -> import::FrameRead {
        let date = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
        use chrono::Datelike;
        let mut fields = fields();
        fields.day.year = date.year();
        fields.day.month = date.month();
        fields.day.day = date.day();
        (fields, None)
    }

    fn day_list(app: &App) -> Vec<(String, bool)> {
        app.get_import_days()
            .iter()
            .map(|d| (d.text.to_string(), d.checked))
            .collect()
    }

    /// A day left out never loses the box that takes it back: raws on
    /// one day and JPEGs alone on another, the raws' day unticked, then
    /// Raws only lists one day, so no list: the day is taken again.
    #[test]
    fn a_day_left_out_is_never_left_without_its_box() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.invoke_import_asked();
        let mut scan = scan_of(&["IMG_0001.CR3", "IMG_0002.JPG"]);
        date_as(&mut scan, &["2026-03-01", "2026-03-02"]);
        read_in(&state, &app, scan, Some(first()));
        app.invoke_import_day_toggled(0);
        assert_eq!(app.get_import_count(), 1);
        app.set_import_kinds(Kinds::RAWS.into());
        app.invoke_import_kinds_changed();
        assert_eq!(day_list(&app), [("2026-03-01, 1 frame".to_string(), true)]);
        assert!(state.borrow().import.days_out.is_empty());
        assert_eq!(app.get_import_count(), 1);
        // Back to All files: both days, both ticked.
        app.set_import_kinds(Kinds::ALL.into());
        app.invoke_import_kinds_changed();
        assert!(day_list(&app).iter().all(|(_, on)| *on));
        assert_eq!(app.get_import_count(), 2);
    }

    /// Nothing taken is said: Raws only on a card of JPEGs leaves them
    /// counted on the card with a note why, and every day unticked
    /// still counts what stays.
    #[test]
    fn nothing_taken_still_says_what_stays_and_why() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.invoke_import_asked();
        let mut scan = scan_of(&["IMG_0001.JPG", "IMG_0002.JPG"]);
        date_as(&mut scan, &["2026-03-01", "2026-03-02"]);
        read_in(
            &state,
            &app,
            scan,
            Some((PathBuf::from("card").join("IMG_0001.JPG"), fields())),
        );
        assert_eq!(app.get_import_note(), "");
        app.invoke_import_day_toggled(0);
        app.invoke_import_day_toggled(1);
        assert_eq!(app.get_import_count(), 0);
        assert!(!app.get_import_ready());
        assert_eq!(
            crate::panel::told(&app.get_import_facts()),
            "2 Left on the card"
        );
        app.set_import_kinds(Kinds::RAWS.into());
        app.invoke_import_kinds_changed();
        assert_eq!(app.get_import_count(), 0);
        assert_eq!(
            crate::panel::told(&app.get_import_facts()),
            "2 Left on the card"
        );
        assert_eq!(app.get_import_note(), "no raws here");
        assert!(day_list(&app).is_empty());
    }

    /// While the days are read the counts are said to wait on them;
    /// each answer moves its frame to its date folder's day, the boxes
    /// staying with their days, so a frame moved to a day left out is
    /// left out with it.
    #[test]
    fn the_days_read_move_frames_and_the_boxes_stay_with_their_days() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.invoke_import_asked();
        let day = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        // The days of the files' times, not read yet.
        let mut scan = scan_of(&["IMG_0001.CR3", "IMG_0002.CR3", "IMG_0003.CR3"]);
        for (item, d) in scan
            .items
            .iter()
            .zip(["2026-03-01", "2026-03-01", "2026-03-02"])
        {
            scan.days.insert(item.file.clone(), day(d));
        }
        read_in(&state, &app, scan, Some(first()));
        assert!(state.borrow().import.dating.is_some());
        assert!(
            app.get_import_note()
                .contains("the counts are checked when import starts"),
            "{}",
            app.get_import_note()
        );
        app.invoke_import_day_toggled(1);
        assert_eq!(app.get_import_count(), 2);
        // The second frame was shot the day after; the third the day
        // before its file was written.
        let generation = state.borrow().import.generation;
        dated(
            &mut state.borrow_mut(),
            &app,
            generation,
            vec![
                (
                    PathBuf::from("card").join("IMG_0002.CR3"),
                    read_on("2026-03-02"),
                ),
                (
                    PathBuf::from("card").join("IMG_0003.CR3"),
                    read_on("2026-03-01"),
                ),
            ],
            false,
        );
        assert_eq!(
            day_list(&app),
            [
                ("2026-03-01, 2 frames".to_string(), true),
                ("2026-03-02, 1 frame".to_string(), false),
            ]
        );
        assert_eq!(app.get_import_count(), 2);
        // An answer for another reading says nothing.
        dated(
            &mut state.borrow_mut(),
            &app,
            generation + 1,
            vec![(
                PathBuf::from("card").join("IMG_0001.CR3"),
                read_on("2026-03-02"),
            )],
            true,
        );
        assert_eq!(app.get_import_count(), 2);
        dated(
            &mut state.borrow_mut(),
            &app,
            generation,
            vec![(
                PathBuf::from("card").join("IMG_0001.CR3"),
                read_on("2026-03-01"),
            )],
            true,
        );
        assert!(state.borrow().import.dating.is_none());
        assert_eq!(app.get_import_note(), "");
    }

    /// The sheet put away stops its reading of the days, and an answer
    /// that comes after says nothing to it.
    #[test]
    fn closing_the_sheet_stops_the_days_reading() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.invoke_import_asked();
        let mut scan = scan_of(&["IMG_0001.CR3", "IMG_0002.CR3"]);
        date_as(&mut scan, &["2026-03-01"]);
        read_in(&state, &app, scan, Some(first()));
        let stop = state
            .borrow()
            .import
            .dating
            .clone()
            .expect("the days are read");
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(!app.get_import_open());
        assert!(stop.load(std::sync::atomic::Ordering::Relaxed));
        assert!(state.borrow().import.dating.is_none());
        let generation = state.borrow().import.generation;
        dated(
            &mut state.borrow_mut(),
            &app,
            generation,
            vec![(
                PathBuf::from("card").join("IMG_0002.CR3"),
                read_on("2026-03-09"),
            )],
            true,
        );
        let scan = state.borrow().import.scan.clone().unwrap();
        assert_eq!(scan.undated(), [PathBuf::from("card").join("IMG_0002.CR3")]);
    }

    /// Import copies what the sheet chose: a day unticked stays on the
    /// card, and the kinds are kept for next time. A frame whose day was
    /// not read yet is read by the import, which decides by the day its
    /// date folder gets.
    #[test]
    fn import_copies_only_the_days_ticked() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir =
            std::env::temp_dir().join(format!("greycard-import-chosen-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let card = dir.join("card");
        let dest = dir.join("photos");
        std::fs::create_dir_all(&card).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        let noon = |d: &str| {
            use chrono::TimeZone;
            let date = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
            std::time::SystemTime::from(
                chrono::Local
                    .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
                    .earliest()
                    .unwrap(),
            )
        };
        for (name, d) in [
            ("a.CR3", "2026-03-01"),
            ("b.CR3", "2026-03-02"),
            ("c.CR3", "2026-03-01"),
        ] {
            let f = card.join(name);
            std::fs::write(&f, name.as_bytes()).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&f)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(noon(d)))
                .unwrap();
        }
        app.invoke_import_asked();
        state.borrow_mut().window.settings_file = Some(dir.join("settings.json"));
        let mut scan = import::scan(&card).unwrap();
        // The first frame's day read, the rest left to the import.
        let a = card.join("a.CR3");
        let read = import::read_frame(&a);
        let first = (a.clone(), read.0.clone());
        scan.take_read(&a, read);
        {
            let mut st = state.borrow_mut();
            st.import.source = Some(card.clone());
            st.import.destination = Some(dest.clone());
            let generation = st.import.generation;
            scanned(&mut st, &app, generation, Ok((scan, Some(first))), 0.01);
            let folders = st.import.folders_generation;
            folders_looked(&mut st, &app, folders, (Some(true), None, false));
        }
        app.set_import_subfolder("{date}".into());
        app.set_import_kinds(Kinds::RAWS.into());
        app.invoke_import_kinds_changed();
        app.invoke_import_day_toggled(1);
        assert_eq!(app.get_import_count(), 2);
        assert!(app.get_import_ready());
        let generation = state.borrow().import.generation;
        start(&mut state.borrow_mut(), &app);
        // A late answer from the sheet's reading, moving c to the day
        // left out, changes nothing once the import has begun.
        dated(
            &mut state.borrow_mut(),
            &app,
            generation,
            vec![(card.join("c.CR3"), read_on("2026-03-02"))],
            true,
        );
        let thread = state
            .borrow_mut()
            .import
            .thread
            .take()
            .expect("the import runs");
        thread.join().unwrap();
        let day1 = dest.join("2026-03-01");
        assert!(day1.join("a.CR3").is_file());
        assert!(day1.join("c.CR3").is_file());
        assert!(!dest.join("2026-03-02").exists());
        let listed = state.borrow().import.scan.as_ref().map(|s| {
            s.days
                .get(&card.join("c.CR3"))
                .map(|d| d.format("%Y-%m-%d").to_string())
        });
        assert_eq!(listed, Some(Some("2026-03-01".to_string())));
        let kept = state
            .borrow()
            .window
            .settings_file
            .as_deref()
            .map(settings::Settings::load_from)
            .unwrap_or_default()
            .import;
        assert_eq!(kept.kinds, Kinds::RAWS);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The card's days are listed with their counts, each a box; a box
    /// unticked leaves its day out of the button's count and the
    /// figures, and Raws only leaves the JPEGs out of both and of the
    /// days. The kinds are kept for next time when an import starts.
    #[test]
    fn the_sheet_takes_the_days_ticked_and_the_kinds_chosen() {
        use i_slint_backend_testing::ElementHandle;
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.invoke_import_asked();
        let mut scan = scan_of(&["IMG_0001.CR3", "IMG_0002.JPG", "IMG_0003.CR3"]);
        scan.items[0]
            .companions
            .push(PathBuf::from("card").join("IMG_0001.JPG"));
        date_as(&mut scan, &["2026-03-01", "2026-03-01", "2026-03-02"]);
        let generation = {
            let mut st = state.borrow_mut();
            st.import.source = Some(PathBuf::from("card"));
            st.import.destination = Some(PathBuf::from("photos"));
            st.import.generation
        };
        scanned(
            &mut state.borrow_mut(),
            &app,
            generation,
            Ok((scan, Some(first()))),
            0.01,
        );
        let days = || -> Vec<(String, String, bool)> {
            app.get_import_days()
                .iter()
                .map(|d| (d.name.to_string(), d.text.to_string(), d.checked))
                .collect()
        };
        let pair = |n: &str, t: &str, c| (n.to_string(), t.to_string(), c);
        assert_eq!(
            days(),
            [
                pair("2026-03-01", "2026-03-01, 2 frames", true),
                pair("2026-03-02", "2026-03-02, 1 frame", true),
            ]
        );
        assert_eq!(app.get_import_count(), 3);
        assert_eq!(
            crate::panel::told(&app.get_import_facts()),
            "3 Frames, 4 Files"
        );
        // The second day's box, found by its date and turned over as
        // Space or a screen reader would.
        let check = |key: &str| {
            ElementHandle::find_by_element_id(&app, "ImportSheet::day-check")
                .find(|e| crate::testing::key_of(e).as_deref() == Some(key))
                .expect("the day's box")
        };
        check("2026-03-02").invoke_accessible_default_action();
        assert_eq!(app.get_import_count(), 2);
        assert_eq!(
            crate::panel::told(&app.get_import_facts()),
            "2 Frames, 3 Files, 1 Left on the card"
        );
        assert!(!days()[1].2);
        // Raws only: the lone JPEG and the raw's JPEG stay too.
        app.set_import_kinds(Kinds::RAWS.into());
        app.invoke_import_kinds_changed();
        assert_eq!(app.get_import_count(), 1);
        assert_eq!(
            crate::panel::told(&app.get_import_facts()),
            "1 Frame, 1 File, 3 Left on the card"
        );
        assert_eq!(
            days(),
            [
                pair("2026-03-01", "2026-03-01, 1 frame", true),
                pair("2026-03-02", "2026-03-02, 1 frame", false),
            ]
        );
        // Ticked again, the day is back.
        check("2026-03-02").invoke_accessible_default_action();
        assert_eq!(app.get_import_count(), 2);
        // One day left: no list to choose from.
        let mut one = scan_of(&["IMG_0001.CR3"]);
        date_as(&mut one, &["2026-03-01"]);
        let generation = state.borrow().import.generation;
        scanned(
            &mut state.borrow_mut(),
            &app,
            generation,
            Ok((one, Some(first()))),
            0.01,
        );
        assert!(
            ElementHandle::find_by_element_id(&app, "ImportSheet::day-check")
                .next()
                .is_none()
        );
    }

    /// The sheet opens on Copy every time, a card found filling From
    /// as before, whatever it was left on; Add in place is a choice
    /// made on it.
    #[test]
    fn the_sheet_opens_on_copy_with_the_card_found() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.invoke_import_asked();
        assert!(app.get_import_open());
        assert_eq!(app.get_import_mode(), COPY);
        let dir = crate::testing::scratch_dir("import-opens-on-copy");
        let card = dir.join("EOS_DIGITAL/DCIM");
        std::fs::create_dir_all(card.join("100CANON")).unwrap();
        found(&mut state.borrow_mut(), &app, Some(card.clone()), 3, 0.001);
        assert_eq!(
            state.borrow().import.source.as_deref(),
            Some(card.as_path())
        );
        // Left on Add in place, closed, and asked for again.
        app.set_import_mode(ADD_IN_PLACE.into());
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(!app.get_import_open());
        app.invoke_import_asked();
        assert_eq!(app.get_import_mode(), COPY, "it opens on Copy");
        assert_eq!(
            state.borrow().import.source.as_deref(),
            Some(card.as_path())
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// Add in place: any folder, its frames and its subfolders
    /// counted; Import adds it to the library as Add a root does and
    /// opens it, and nothing is copied or written beside its frames.
    #[test]
    fn add_in_place_adds_the_folder_as_a_root_and_opens_it() {
        use crate::roots::View;
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = crate::testing::scratch_dir("import-in-place");
        let job = dir.join("job");
        for f in ["ceremony/A001.CR3", "reception/late/B001.CR3", "C001.CR3"] {
            let p = job.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"raw").unwrap();
        }
        let listed = |d: &Path| {
            let mut out = Vec::new();
            let mut stack = vec![d.to_path_buf()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).unwrap().flatten() {
                    if e.file_type().unwrap().is_dir() {
                        stack.push(e.path());
                    }
                    out.push(e.path());
                }
            }
            out.sort();
            out
        };
        let before = listed(&dir);

        app.invoke_import_asked();
        app.set_import_mode(ADD_IN_PLACE.into());
        assert!(!app.get_import_ready(), "no folder chosen yet");
        // The folder chosen and read, as its thread would post it.
        let generation = {
            let mut st = state.borrow_mut();
            st.import.place = Some(job.clone());
            st.import.place_generation += 1;
            st.import.place_generation
        };
        let read = import::scan(&job).map(|scan| Held {
            frames: scan.items.len(),
            subfolders: import::subfolders(&job),
            unreadable: scan.unreadable,
        });
        place_read(&mut state.borrow_mut(), &app, generation, read);
        assert_eq!(
            crate::panel::told(&app.get_import_place_facts()),
            "3 Frames, 3 Subfolders"
        );
        assert_eq!(app.get_import_place_note(), "");
        assert_eq!(app.get_import_count(), 3);
        assert!(app.get_import_ready());

        app.invoke_import_started();
        assert!(!app.get_import_open());
        let st = state.borrow();
        assert_eq!(st.views.library.roots.list(), std::slice::from_ref(&job));
        assert_eq!(
            st.views.library.wanted,
            Some(View::Roots(Some(job.clone()))),
            "its view is what opens, once the index is there"
        );
        assert!(st.import.job.is_none(), "no copy started");
        drop(st);
        assert_eq!(listed(&dir), before, "nothing copied or written");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder with one subfolder that cannot be read is still
    /// offered, as Add a root takes it: the rest counted, and the one
    /// passed over said.
    #[cfg(unix)]
    #[test]
    fn a_subfolder_that_cannot_be_read_is_passed_over_and_said() {
        use std::os::unix::fs::PermissionsExt;
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = crate::testing::scratch_dir("import-unreadable");
        let job = dir.join("job");
        for f in ["open/A001.CR3", "shut/B001.CR3", "C001.CR3"] {
            let p = job.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"raw").unwrap();
        }
        let shut = job.join("shut");
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let read = import::scan(&job);
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        let scan = read.expect("the folder reads, but for the one");
        assert_eq!(scan.items.len(), 2);
        assert_eq!(scan.unreadable, 1);
        assert_eq!(scan_rest(&scan), "1 folder could not be read");

        app.invoke_import_asked();
        app.set_import_mode(ADD_IN_PLACE.into());
        let generation = {
            let mut st = state.borrow_mut();
            st.import.place = Some(job.clone());
            st.import.place_generation += 1;
            st.import.place_generation
        };
        let held = Held {
            frames: scan.items.len(),
            subfolders: import::subfolders(&job),
            unreadable: scan.unreadable,
        };
        place_read(&mut state.borrow_mut(), &app, generation, Ok(held));
        assert_eq!(
            crate::panel::told(&app.get_import_place_facts()),
            "2 Frames, 2 Subfolders"
        );
        assert_eq!(app.get_import_place_note(), "1 folder could not be read");
        assert!(app.get_import_ready());
        assert_eq!(app.get_import_count(), 2);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A copy that could not reach every frame never says it is done:
    /// one folder under the source unreadable, the command line copies
    /// the rest and exits 2, its line saying what was not imported, and
    /// the sheet's finished words say the same; the sheet's button
    /// counted only the frames it could reach.
    #[cfg(unix)]
    #[test]
    fn a_copy_short_of_an_unreadable_folder_says_so_and_exits_2() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testing::scratch_dir("import-unreadable-copy");
        let card = dir.join("card");
        for f in ["open/A001.CR3", "shut/B001.CR3", "C001.CR3"] {
            let p = card.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, f.as_bytes()).unwrap();
        }
        let shut = card.join("shut");
        let lock =
            |mode| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(mode)).unwrap();
        lock(0o000);
        let mut o = flags(&card, &dir.join("photos"), None);
        o.subfolder = "{folder}".into();
        let code = headless(o.clone(), None);
        // The sheet's side: the count it offers, and its words at the end.
        let scan = import::scan(&card);
        let report = scan
            .as_ref()
            .ok()
            .map(|scan| import::run(&o, scan, &Job::default(), |_| {}));
        lock(0o755);
        assert_eq!(code.unwrap(), std::process::ExitCode::from(2));
        assert!(dir.join("photos/open/A001.CR3").is_file());
        assert!(dir.join("photos/C001.CR3").is_file());
        assert!(!dir.join("photos/shut").exists());
        let mut scan = scan.unwrap();
        // Its days read, so the note is the folders' alone.
        assert!(scan.date_all(&|| false, |_, _, _| {}));
        let report = report.unwrap();
        assert_eq!(report.unreadable, 1);
        assert!(!report.whole());
        let line = report.line(&dir.join("photos"));
        assert!(
            line.ends_with("; 1 folder could not be read, its frames not imported"),
            "{line}"
        );

        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.invoke_import_asked();
        let generation = state.borrow().import.generation;
        state.borrow_mut().import.source = Some(card.clone());
        state.borrow_mut().import.destination = Some(dir.join("photos"));
        scanned(
            &mut state.borrow_mut(),
            &app,
            generation,
            Ok((scan, Some(first()))),
            0.01,
        );
        assert_eq!(app.get_import_count(), 2, "only the frames it reached");
        assert_eq!(app.get_import_note(), "1 folder could not be read");
        // The import's row on the jobs list, as `start` begins it.
        state.borrow_mut().work.jobs.start_work(
            "Import 2 frames".into(),
            2,
            crate::jobs::Kind::Import,
            true,
        );
        finished(&state, &app, &o, report, &[]);
        assert!(
            app.get_status()
                .contains("1 folder could not be read, its frames not imported"),
            "{}",
            app.get_status()
        );
        // A folder it could not read ends the row failed, with the line.
        let row = {
            use slint::Model as _;
            app.get_jobs().row_data(0).expect("the import's row")
        };
        assert_eq!(row.phase, "failed");
        assert!(row.line.starts_with("Imported "), "{}", row.line);
        assert_eq!(row.line.to_lowercase(), app.get_status().to_lowercase());
        crate::testing::remove_dir_retry(&dir);
    }

    /// `--import SRC --to DEST` as the command line parses it, run
    /// with no window: the destination made, the frames in it, a
    /// second run all already there; `--to` alone is refused.
    #[test]
    fn the_command_line_imports_with_no_window() {
        use clap::Parser;
        let dir = std::env::temp_dir().join(format!("greycard-import-cli-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let card = dir.join("card/DCIM/100CANON");
        std::fs::create_dir_all(&card).unwrap();
        std::fs::write(card.join("IMG_0001.CR3"), b"a raw's bytes").unwrap();
        std::fs::write(card.join("IMG_0002.JPG"), b"a camera JPEG").unwrap();
        let dest = dir.join("photos/new");
        let cli = crate::Cli::try_parse_from([
            "greycard-ui".as_ref(),
            "--import".as_ref(),
            dir.join("card").as_os_str(),
            "--to".as_ref(),
            dest.as_os_str(),
            "--name".as_ref(),
            "trip-{seq}".as_ref(),
        ])
        .unwrap();
        let run = || {
            let mut o = flags(
                cli.import.as_deref().unwrap(),
                cli.to.as_deref().unwrap(),
                None,
            );
            o.name = cli.name.clone().unwrap();
            headless(o, None).unwrap()
        };
        assert_eq!(run(), std::process::ExitCode::SUCCESS);
        assert_eq!(
            std::fs::read(dest.join("trip-0001.CR3")).unwrap(),
            b"a raw's bytes"
        );
        assert_eq!(
            std::fs::read(dest.join("trip-0002.JPG")).unwrap(),
            b"a camera JPEG"
        );
        assert_eq!(run(), std::process::ExitCode::SUCCESS);
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
        // `--to` alone is the sheet's, for `--sheet import`.
        assert!(crate::Cli::try_parse_from(["greycard-ui", "--to", "x"]).is_ok());
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_command_line_import_names_with_the_new_frame_total() {
        use clap::Parser;
        let dir =
            std::env::temp_dir().join(format!("greycard-import-cli-total-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let card = dir.join("card/DCIM");
        std::fs::create_dir_all(&card).unwrap();
        std::fs::write(card.join("A.CR3"), b"already").unwrap();
        std::fs::write(card.join("B.CR3"), b"new").unwrap();
        let dest = dir.join("photos");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("old.CR3"), b"already").unwrap();
        let cli = crate::Cli::try_parse_from([
            "greycard-ui".as_ref(),
            "--import".as_ref(),
            card.as_os_str(),
            "--to".as_ref(),
            dest.as_os_str(),
            "--name".as_ref(),
            "{seq} of {total}".as_ref(),
        ])
        .unwrap();
        let mut o = flags(
            cli.import.as_deref().unwrap(),
            cli.to.as_deref().unwrap(),
            None,
        );
        o.name = cli.name.unwrap();
        assert_eq!(headless(o, None).unwrap(), std::process::ExitCode::SUCCESS);
        assert_eq!(std::fs::read(dest.join("0002 of 1.CR3")).unwrap(), b"new");
        crate::testing::remove_dir_retry(&dir);
    }

    /// `--import` checks before it makes anything: a destination or a
    /// backup on the card is refused and no folder is made, on the card
    /// or off it.
    #[test]
    fn the_command_line_refuses_the_card_before_it_makes_a_folder() {
        let dir =
            std::env::temp_dir().join(format!("greycard-import-first-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let card = dir.join("card2/EOS_DIGITAL");
        std::fs::create_dir_all(card.join("DCIM/100CANON")).unwrap();
        std::fs::write(card.join("DCIM/100CANON/IMG_0001.CR3"), b"raw").unwrap();
        let source = card.join("DCIM");
        let refused = |to: &Path, backup: Option<&Path>| {
            let e = headless(flags(&source, to, backup), None).unwrap_err();
            format!("{e:#}")
        };
        let e = refused(&source.join("out"), None);
        assert!(e.contains("is on the card"), "{e}");
        assert!(!source.join("out").exists());
        let e = refused(&card.join("Imported"), None);
        assert!(e.contains("is on the card"), "{e}");
        assert!(!card.join("Imported").exists());
        let e = refused(&dir.join("photos"), Some(&card.join("backup")));
        assert!(e.contains("backup"), "{e}");
        assert!(!card.join("backup").exists());
        assert!(
            !dir.join("photos").exists(),
            "nothing made before the check"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A remembered folder that is not there (a backup
    /// drive not plugged in) is said so and not made; and a backup on
    /// the destination's drive is warned of.
    #[test]
    fn a_folder_that_is_not_there_is_said_and_refused() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = std::env::temp_dir().join(format!("greycard-import-gone-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(dir.join("photos")).unwrap();
        let gone = dir.join("mnt/backup");
        let looked = look(Some(&dir.join("photos")), Some(&gone));
        assert_eq!((looked.0, looked.1), (Some(true), Some(false)));
        {
            let mut st = state.borrow_mut();
            st.import.source = Some(dir.join("card"));
            st.import.destination = Some(dir.join("photos"));
            st.import.backup = Some(gone.clone());
            st.import.scan = Some(scan_of(&["IMG_0001.CR3"]));
            st.import.first = Some(first());
            let generation = st.import.folders_generation;
            folders_looked(&mut st, &app, generation, looked);
        }
        assert!(!app.get_import_ready());
        assert!(
            app.get_import_folders_note().contains("Backup missing"),
            "{}",
            app.get_import_folders_note()
        );
        assert!(!gone.exists());
        // Cleared, it is ready; the same drive is warned of.
        {
            let mut st = state.borrow_mut();
            st.import.backup = Some(dir.join("backup"));
            let generation = st.import.folders_generation;
            folders_looked(&mut st, &app, generation, (Some(true), Some(true), true));
        }
        assert!(app.get_import_ready());
        assert!(app.get_import_folders_note().contains("same drive"));
        crate::testing::remove_dir_retry(&dir);
    }

    /// Escape leaves the grid (or culling, or a set)
    /// before it stops an import; only when nothing else takes it does
    /// it stop one.
    #[test]
    fn escape_leaves_the_grid_before_it_stops_an_import() {
        let app = crate::testing::window(3);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let job = Arc::new(Job::default());
        state.borrow_mut().import.job = Some(job.clone());
        app.set_import_running(true);
        app.set_culling(true);
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(app.get_grid_open());
        assert!(!job.is_canceled());
        crate::testing::press(&app, slint::platform::Key::Escape);
        assert!(job.is_canceled());
        assert!(app.get_import_stopping());
    }

    /// A close while an import runs keeps the window up
    /// saying what it waits on; and the wait after the event loop has
    /// ended gives up after its limit rather than outliving the window.
    #[test]
    fn a_close_waits_for_the_frame_in_hand_but_not_forever() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        assert!(
            !close_asked(&mut state.borrow_mut(), &app),
            "nothing running"
        );
        let job = Arc::new(Job::default());
        {
            let mut st = state.borrow_mut();
            st.import.job = Some(job.clone());
            st.import.in_hand = "IMG_0042.CR3".into();
        }
        assert!(close_asked(&mut state.borrow_mut(), &app));
        assert!(job.is_canceled());
        assert!(state.borrow().import.closing);
        assert!(
            app.get_status().contains("finishing IMG_0042.CR3"),
            "{}",
            app.get_status()
        );

        let mut sheet = Sheet {
            job: Some(Arc::new(Job::default())),
            thread: Some(std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(3))
            })),
            in_hand: "IMG_0043.CR3".into(),
            ..Sheet::default()
        };
        let started = std::time::Instant::now();
        leave(&mut sheet, std::time::Duration::from_millis(100));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        // One that finishes in time is joined.
        let mut sheet = Sheet {
            thread: Some(std::thread::spawn(|| {})),
            ..Sheet::default()
        };
        leave(&mut sheet, std::time::Duration::from_secs(5));
        assert!(sheet.thread.is_none());
    }

    /// Ctrl+Q (issue 300) is the close button's request: with an
    /// import running the window stays up and waits for the frame in
    /// hand, as it does for the button; with none, it closes. Not on a
    /// Mac, where Cmd+Q is the system's.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn ctrl_q_asks_the_close_the_button_asks_and_an_import_waits() {
        use slint::platform::{Key, WindowEvent};
        let ctrl_q = |app: &App| {
            app.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Control.into(),
            });
            crate::testing::press(app, "q");
            app.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Control.into(),
            });
        };
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let job = Arc::new(Job::default());
        {
            let mut st = state.borrow_mut();
            st.import.job = Some(job.clone());
            st.import.in_hand = "IMG_0042.CR3".into();
        }
        ctrl_q(&app);
        assert!(app.window().is_visible(), "the window waits");
        assert!(job.is_canceled());
        assert!(state.borrow().import.closing);
        assert!(
            app.get_status().contains("finishing IMG_0042.CR3"),
            "{}",
            app.get_status()
        );

        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        assert!(app.window().is_visible());
        ctrl_q(&app);
        assert!(!app.window().is_visible(), "nothing running: closed");
    }

    /// The sheet's notes wrap, and the sheet is sized from the
    /// body's own height: every row at its height, the last line on
    /// screen, and in a window too short for them the rows scroll
    /// under the buttons rather than lose their end.
    #[test]
    fn the_sheets_rows_keep_their_height_and_scroll_in_a_short_window() {
        use i_slint_backend_testing::ElementHandle;
        use slint::platform::WindowEvent;
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 800.0));
        app.invoke_import_asked();
        app.set_import_source("/card/DCIM".into());
        app.set_import_note(
            "582 frames; 9 left on the card (videos, and files the editor does not open)".into(),
        );
        app.set_import_to_names(["~/Pictures".into(), "Choose...".into()].into());
        app.set_import_to_index(0);
        app.set_import_preview("5M0A7819.CR3 becomes ~/Pictures/2026-10-25/5M0A7819.CR3".into());
        app.set_import_renamed(crate::Renamed {
            from: "5M0A7819.CR3".into(),
            folder: "~/Pictures/2026-10-25/".into(),
            name: "5M0A7819.CR3".into(),
        });
        app.set_import_count(582);
        let settle = || {
            for _ in 0..5 {
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
                slint::platform::update_timers_and_animations();
            }
        };
        settle();
        // The sheet's last line, the note under Verify.
        let last = || {
            ElementHandle::find_by_element_id(&app, "ImportSheet::verify-note")
                .next()
                .map(|e| (e.absolute_position().y, e.size().height))
        };
        let pane = || {
            ElementHandle::find_by_element_id(&app, "ImportSheet::scroll")
                .next()
                .map(|e| (e.absolute_position(), e.size()))
                .expect("the sheet's pane")
        };
        // Room for all of it: the last line inside the pane.
        let (y, h) = last().expect("the last line is laid out");
        let (p, s) = pane();
        assert!(
            y + h <= p.y + s.height,
            "the last line at {y}+{h} past the pane's {}",
            p.y + s.height
        );
        // A window too short for the sheet's fixed rows, whatever the
        // platform's type measures: the pane is cut, and a turn of
        // the wheel over it brings the last line up.
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 400.0));
        settle();
        let (p, s) = pane();
        // Past the pane's foot, or so far past the window that the
        // backend lists it no more.
        let before = last();
        assert!(
            before.is_none_or(|(y, h)| y + h > p.y + s.height),
            "the pane holds all of it in a short window"
        );
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(p.x + 100.0, p.y + 100.0),
            delta_x: 0.0,
            delta_y: -1000.0,
        });
        settle();
        let (after, h) = last().expect("the wheel brings the last line up");
        assert!(
            after + h <= p.y + s.height,
            "the last line at {after}+{h} is still past the pane"
        );
        assert!(
            before.is_none_or(|(was, _)| after < was),
            "the wheel scrolled nothing: {after} from {before:?}"
        );
    }

    #[test]
    fn the_import_preview_keeps_the_example_and_fits_the_note() {
        use i_slint_backend_testing::ElementHandle;
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 900.0));
        app.invoke_import_asked();
        app.set_import_preview("IMG.CR3 becomes photos/0001 of [total].CR3".into());
        app.set_import_renamed(crate::Renamed {
            from: "IMG.CR3".into(),
            folder: "photos/".into(),
            name: "0001 of [total].CR3".into(),
        });
        let settle = || {
            for _ in 0..5 {
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
                slint::platform::update_timers_and_animations();
            }
        };
        let plate = || {
            ElementHandle::find_by_element_id(&app, "ImportSheet::preview")
                .next()
                .expect("the preview plate")
        };
        settle();
        let without_note = plate().size().height;
        app.set_import_preview_note("The total is checked\nwhen import starts.".into());
        settle();
        let plate = plate();
        let note = ElementHandle::find_by_element_id(&app, "NamePreview::note-text")
            .next()
            .expect("the note");
        let name = ElementHandle::find_by_element_id(&app, "NamePreview::new-name")
            .next()
            .expect("the example");
        assert!(plate.size().height > without_note);
        assert!(note.size().height > name.size().height);
        assert!(note.absolute_position().y >= name.absolute_position().y + name.size().height);
        assert!(
            note.absolute_position().y + note.size().height
                <= plate.absolute_position().y + plate.size().height
        );
        // The plate says the example and the note under it, as set.
        let said = format!(
            "{}\n{}",
            app.get_import_preview(),
            app.get_import_preview_note()
        );
        assert_eq!(plate.accessible_label().as_deref(), Some(said.as_str()));
        let two_lines = note.size().height;
        app.set_import_preview_note(
            "The total is checked when import starts. The total is checked when import starts. The total is checked when import starts. The total is checked when import starts. The total is checked when import starts."
                .into(),
        );
        settle();
        let note = ElementHandle::find_by_element_id(&app, "NamePreview::note-text")
            .next()
            .expect("the wrapped note");
        assert!(note.size().height > two_lines);
        assert!(
            note.absolute_position().y + note.size().height
                <= plate.absolute_position().y + plate.size().height
        );
    }

    /// A preset remembered by a name with a control character in it,
    /// from before the list's names lost theirs, is still the one the
    /// sheet offers, in the list's spelling, and the one it uses.
    #[test]
    fn a_remembered_preset_is_found_by_its_shown_name() {
        let dir =
            std::env::temp_dir().join(format!("greycard-import-named-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let file = dir.join("greycard").join("settings.json");
        settings::Settings {
            import: settings::ImportChoices {
                preset: "Warm\tOne".into(),
                ..settings::ImportChoices::default()
            },
            ..settings::Settings::default()
        }
        .save_to(&file);
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut edit = Edit::default();
        edit.light.exposure = 0.3;
        let warm = Preset::from_edit("Warm\tOne", &edit, &[Section::Light]);
        assert_eq!(warm.name, "Warm One");
        {
            let mut st = state.borrow_mut();
            st.window.settings_file = Some(file.clone());
            st.develop.presets = vec![Entry {
                path: PathBuf::from("x.gcp"),
                preset: warm,
            }];
        }
        ask(&mut state.borrow_mut(), &app);
        assert_eq!(app.get_import_preset(), "Warm One");
        let st = state.borrow();
        assert!(named(&st, "Warm\tOne").is_some());
        assert!(named(&st, "Warm\u{1b}One").is_none(), "a dropped one joins");
        assert!(named(&st, "Warm\u{1b} One").is_some());
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A new folder with a root in it for each of `names`.
    fn rooted(state: &Rc<Shared>, tag: &str, names: &[&str]) -> crate::testing::Scratch {
        let dir = crate::testing::scratch_dir(tag);
        for name in names {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            let mut st = state.borrow_mut();
            st.views.library.roots.add(&dir.join(name)).unwrap();
        }
        dir
    }

    /// The sheet opened on To's list, with `destination` chosen.
    fn asked_with(state: &Rc<Shared>, app: &App, destination: Option<PathBuf>) {
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        {
            let mut st = state.borrow_mut();
            st.import.filled = true;
            st.import.source = Some(PathBuf::from("/nowhere/card"));
            st.import.destination = destination;
            ask(&mut st, app);
        }
        crate::testing::settle(app);
    }

    /// The rows of To's list.
    fn to_names(app: &App) -> Vec<String> {
        app.get_import_to_names().iter().map(Into::into).collect()
    }

    /// What To's closed list says.
    fn to_said(app: &App) -> String {
        i_slint_backend_testing::ElementHandle::find_by_element_id(app, "ImportSheet::to-choice")
            .next()
            .and_then(|e| e.accessible_value())
            .expect("the picker")
            .into()
    }

    /// To's list opened, `keys` pressed in it, and the row they reach
    /// taken.
    fn pick_to(app: &App, keys: &[slint::platform::Key]) {
        use crate::testing::{by_id, click, press, settle};
        let (at, size) = by_id(app, "ImportSheet::to-choice");
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        for key in keys {
            press(app, *key);
        }
        press(app, slint::platform::Key::Return);
        settle(app);
    }

    /// To lists the roots without the archives, a folder that is none
    /// of them by its path, and Choose... last; a root picked is the
    /// destination and the folder stays listed, and Choose... changes
    /// nothing until a folder is chosen.
    #[test]
    fn to_lists_the_roots_then_choose() {
        use slint::platform::Key;
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(&state, "import-to-list", &["Library", "Archive", "Inbox"]);
        let elsewhere = dir.join("elsewhere");
        assert!(
            state
                .borrow_mut()
                .views
                .library
                .roots
                .set_archive(&dir.join("Archive"), true)
        );
        asked_with(&state, &app, Some(elsewhere.clone()));
        let into = || {
            options(&state.borrow(), &app)
                .expect("the sheet makes options")
                .destination
        };
        assert_eq!(
            to_names(&app),
            ["Library", "Inbox", &tilde(&elsewhere), "Choose..."]
        );
        assert_eq!(to_said(&app), tilde(&elsewhere));
        assert_eq!(into(), elsewhere);

        pick_to(&app, &[Key::UpArrow]);
        assert_eq!(into(), dir.join("Inbox"));
        assert_eq!(to_said(&app), "Inbox");
        assert_eq!(
            to_names(&app),
            ["Library", "Inbox", &tilde(&elsewhere), "Choose..."]
        );

        // A test's chooser is canceled.
        pick_to(&app, &[Key::End]);
        assert_eq!(into(), dir.join("Inbox"));
        assert_eq!(to_said(&app), "Inbox");
    }

    /// To has the roots in the order the left pane has them, which is
    /// not the names', and every one before a folder that is none.
    #[test]
    fn to_has_the_roots_in_the_order_of_the_left_pane() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(
            &state,
            "import-to-order",
            &["Samples", "Backup", "Library", "Inbox"],
        );
        state
            .borrow_mut()
            .views
            .library
            .roots
            .set_archive(&dir.join("Backup"), true);
        crate::roots::show(&state.borrow(), &app);
        let mut pane: Vec<String> = state
            .borrow()
            .views
            .library
            .rows
            .iter()
            .filter(|r| !r.archive)
            .map(|r| r.name.into())
            .collect();
        assert_eq!(pane, ["Samples", "Library", "Inbox"]);
        let folder = dir.join("A");
        asked_with(&state, &app, Some(folder.clone()));
        pane.extend([tilde(&folder), "Choose...".into()]);
        assert_eq!(to_names(&app), pane);
    }

    /// A folder in the home folder is shown from `~`, with the
    /// platform's own separators, and picked by its whole path.
    #[test]
    fn to_shows_a_folder_from_home() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let folder = dirs::home_dir()
            .expect("a home folder")
            .join("Pictures")
            .join("Workspace")
            .join("Temp");
        asked_with(&state, &app, Some(folder.clone()));
        let shown = ["~", "Pictures", "Workspace", "Temp"].join(std::path::MAIN_SEPARATOR_STR);
        assert_eq!(to_names(&app), [&shown, "Choose..."]);
        assert_eq!(app.get_import_to_tip(), shown.as_str());
        let path = app.get_import_to_paths().row_data(0).unwrap();
        assert_eq!(PathBuf::from(path.as_str()), folder);
    }

    /// The folders chosen stay in To's list while the sheet is open,
    /// each once and in the order of their paths, and can be picked
    /// again; opened again, it lists the one it is on alone. A root
    /// has a root's picture, a folder a folder's, Choose... none.
    #[test]
    fn to_keeps_the_folders_chosen_until_it_opens_again() {
        use slint::platform::Key;
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(&state, "import-to-folders", &["Library"]);
        let (one, two) = (dir.join("One"), dir.join("two"));
        let (inside, beside) = (one.join("late"), dir.join("one-more"));
        // As the chooser's answer is taken.
        let choose = |folder: &Path| {
            let mut st = state.borrow_mut();
            st.import.destination = Some(folder.to_path_buf());
            look_at_folders(&mut st, &app);
        };
        asked_with(&state, &app, Some(two.clone()));
        choose(&beside);
        choose(&dir.join("Library"));
        choose(&inside);
        choose(&one);
        choose(&two);
        assert_eq!(
            to_names(&app),
            [
                "Library",
                &tilde(&one),
                &tilde(&inside),
                &tilde(&beside),
                &tilde(&two),
                "Choose..."
            ]
        );
        assert_eq!(app.get_import_to_index(), 4);
        let (root, folder) = (app.get_import_root_icon(), app.get_import_folder_icon());
        assert!(root != folder);
        let icons: Vec<slint::Image> = app.get_import_to_icons().iter().collect();
        assert!(icons[0] == root);
        assert!(icons.len() == 5 && icons[1..].iter().all(|i| *i == folder));

        crate::testing::settle(&app);
        pick_to(&app, &[Key::Home]);
        assert_eq!(to_said(&app), "Library");
        pick_to(&app, &[Key::DownArrow]);
        assert_eq!(state.borrow().import.destination, Some(one.clone()));
        assert_eq!(app.get_import_to_index(), 1);

        ask(&mut state.borrow_mut(), &app);
        assert_eq!(to_names(&app), ["Library", &tilde(&one), "Choose..."]);
        assert_eq!(app.get_import_to_index(), 1);
    }

    /// With no root and no folder, To says so and still offers
    /// Choose....
    #[test]
    fn to_with_nothing_to_list() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        asked_with(&state, &app, None);
        assert_eq!(to_names(&app), ["Choose..."]);
        assert_eq!(to_said(&app), "No folder chosen");
        assert!(!app.get_import_ready());
    }

    /// Roots of one name are told apart by the folder each is in, or by
    /// the whole path of one that was given the name; a root whose name
    /// is its own, an archive's aside, goes by the name alone.
    #[test]
    fn roots_of_one_name_are_listed_with_where_they_are() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(
            &state,
            "import-to-names",
            &["a/Shoots", "b/Shoots", "b/2024", "Inbox", "nas/Inbox"],
        );
        let (a, b) = (dir.join("a").join("Shoots"), dir.join("b").join("Shoots"));
        let given = dir.join("b").join("2024");
        {
            let roots = &mut state.borrow_mut().views.library.roots;
            assert!(roots.set_name(&given, "Shoots"));
            assert!(roots.set_archive(&dir.join("nas").join("Inbox"), true));
        }
        asked_with(&state, &app, Some(b.clone()));
        assert_eq!(
            to_names(&app),
            [
                &format!("Shoots ({})", tilde(&dir.join("a"))),
                &format!("Shoots ({})", tilde(&dir.join("b"))),
                &format!("Shoots ({})", tilde(&given)),
                "Inbox",
                "Choose..."
            ]
        );
        assert_eq!(to_said(&app), format!("Shoots ({})", tilde(&dir.join("b"))));
        pick_to(&app, &[slint::platform::Key::UpArrow]);
        assert_eq!(state.borrow().import.destination, Some(a));
    }

    /// The pointer at rest on To's picker has the whole path of the
    /// folder chosen, a root's too, drawn over the sheet; none while
    /// the list is open, and none left behind when the sheet closes.
    #[test]
    fn to_says_the_whole_path_at_the_pointer() {
        use crate::testing::{click, press, rest_on_id, settle};
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(&state, "import-to-tip", &["Library", "Inbox"]);
        asked_with(&state, &app, Some(dir.join("Library")));
        let rest = || rest_on_id(&app, "ImportSheet::to-choice");
        // The window keeps the words of what a sheet covers undrawn,
        // so the text alone does not say they show.
        let drawn = || {
            i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "App::tip-box").count()
        };
        assert_eq!((app.get_tip_text().as_str(), drawn()), ("", 0));
        let (x, y) = rest();
        assert_eq!(app.get_tip_text(), tilde(&dir.join("Library")));
        assert_eq!(drawn(), 1);
        click(&app, x, y);
        rest();
        assert_eq!(app.get_tip_text(), "", "the list is open");
        press(&app, slint::platform::Key::DownArrow);
        press(&app, slint::platform::Key::Return);
        settle(&app);
        rest();
        assert_eq!(app.get_tip_text(), tilde(&dir.join("Inbox")));
        app.set_import_open(false);
        slint::platform::update_timers_and_animations();
        assert_eq!((app.get_tip_text().as_str(), drawn()), ("", 0));
    }

    /// A pick takes the folder of the row drawn, though the roots have
    /// changed under the open sheet since: a root added over Library
    /// takes its place, and the rows after it move up one.
    #[test]
    fn a_pick_takes_the_root_drawn_after_the_roots_change() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(
            &state,
            "import-to-change",
            &["Photos/Library", "Inbox", "Shoots"],
        );
        asked_with(&state, &app, Some(dir.join("Photos").join("Library")));
        assert_eq!(to_names(&app), ["Library", "Inbox", "Shoots", "Choose..."]);
        // Behind the sheet, as a root whose folder was still being
        // checked when the sheet opened is added.
        state
            .borrow_mut()
            .views
            .library
            .roots
            .add(&dir.join("Photos"))
            .unwrap();
        pick_to(&app, &[slint::platform::Key::DownArrow]);
        assert_eq!(state.borrow().import.destination, Some(dir.join("Inbox")));
        assert_eq!(to_names(&app), ["Inbox", "Shoots", "Photos", "Choose..."]);
        assert_eq!(to_said(&app), "Inbox");
    }

    /// The first time To is the first root that is no archive; after
    /// that the folder last imported into, though it is a root no more.
    #[test]
    fn to_opens_on_the_folder_kept_else_the_first_root() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(&state, "import-to-kept", &["Archive", "Library", "Inbox"]);
        let file = dir.join("settings.json");
        {
            let mut st = state.borrow_mut();
            st.views
                .library
                .roots
                .set_archive(&dir.join("Archive"), true);
            st.window.settings_file = Some(file.clone());
        }
        let reopen = || {
            let mut st = state.borrow_mut();
            st.import = Sheet {
                source: Some(PathBuf::from("/nowhere/card")),
                ..Default::default()
            };
            ask(&mut st, &app);
            st.import.destination.clone()
        };
        assert_eq!(reopen(), Some(dir.join("Library")));

        let removed = dir.join("removed");
        settings::Settings::change_at(&file, |kept| {
            kept.import.destination = removed.to_string_lossy().into_owned();
        });
        assert_eq!(reopen(), Some(removed.clone()));
        assert_eq!(
            to_names(&app),
            ["Library", "Inbox", &tilde(&removed), "Choose..."]
        );
        assert_eq!(app.get_import_to_index(), 2);
    }

    /// A folder found to lead to a root offered becomes that root, and
    /// one found so for an older look, or leading elsewhere, does not.
    #[test]
    fn a_link_to_a_root_is_the_root() {
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let dir = rooted(&state, "import-to-link", &["Inbox"]);
        let (link, inbox) = (dir.join("link"), dir.join("Inbox"));
        asked_with(&state, &app, Some(link.clone()));
        let mut st = state.borrow_mut();
        let now = st.import.folders_generation;
        on_its_root(&mut st, now - 1, Some(inbox.clone()));
        assert_eq!(st.import.destination, Some(link.clone()));
        on_its_root(&mut st, now, Some(inbox.join("trip")));
        assert_eq!(st.import.destination, Some(link));
        on_its_root(&mut st, now, Some(inbox.clone()));
        folders_looked(&mut st, &app, now, (Some(true), None, false));
        assert_eq!(st.import.destination, Some(inbox));
        assert_eq!(to_names(&app), ["Inbox", "Choose..."]);
        assert_eq!(app.get_import_to_index(), 0);
    }

    /// In French the Preset picker says no preset in French while its
    /// key stays empty; a develop preset named "None" is listed as
    /// itself, chosen by its place, and the one the import lays on.
    #[test]
    fn a_preset_named_none_is_not_the_pickers_none() {
        use i_slint_backend_testing::ElementHandle;
        use slint::platform::Key;
        let app = crate::testing::window(0);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        let mut edit = Edit::default();
        edit.light.exposure = 0.3;
        {
            let mut st = state.borrow_mut();
            st.develop.presets = ["None", "Warm"]
                .into_iter()
                .map(|name| Entry {
                    path: PathBuf::from(format!("{name}.gcp")),
                    preset: Preset::from_edit(name, &edit, &[Section::Light]),
                })
                .collect();
            st.import.source = Some(PathBuf::from("/nowhere/card"));
            st.import.destination = Some(PathBuf::from("/nowhere/pictures"));
        }
        let _french = crate::testing::in_language("fr");
        let word = crate::i18n::text(NONE);
        assert_ne!(word, NONE, "French has a word for no preset");
        ask(&mut state.borrow_mut(), &app);
        crate::testing::settle(&app);
        let shown = || {
            ElementHandle::find_by_element_id(&app, "ImportSheet::presets")
                .next()
                .expect("the picker")
                .accessible_value()
                .unwrap_or_default()
                .to_string()
        };
        let laid_on = || {
            options(&state.borrow(), &app)
                .expect("the sheet makes options")
                .preset
                .map(|p| p.name)
        };
        assert_eq!(shown(), word, "no preset, in French");
        assert_eq!(app.get_import_preset(), "");
        assert_eq!(laid_on(), None);
        // Down the list onto the preset named "None": it is that preset.
        let (at, size) = crate::testing::by_id(&app, "ImportSheet::presets");
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        crate::testing::press(&app, Key::DownArrow);
        crate::testing::press(&app, Key::Return);
        crate::testing::settle(&app);
        assert_eq!(app.get_import_preset(), NONE);
        assert_eq!(shown(), NONE);
        assert_eq!(laid_on().as_deref(), Some(NONE));
        // And up again: none.
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        crate::testing::press(&app, Key::UpArrow);
        crate::testing::press(&app, Key::Return);
        crate::testing::settle(&app);
        assert_eq!(app.get_import_preset(), "");
        assert_eq!(shown(), word);
        assert_eq!(laid_on(), None);
    }
}
