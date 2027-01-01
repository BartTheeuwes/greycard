//! The exports, their queue and the archive copies' writes: [`Work`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::{export_queue, queue, sheet, sync};

/// The work out on other threads that the window follows: the exports,
/// their queue and the settings they keep, and the writes to the
/// archives' copies.
pub(crate) struct Work {
    /// A set being exported, until its last frame is done with: held
    /// to cancel it and to know its outcomes from a stale set's.
    pub(crate) exporting: Option<Arc<queue::Set>>,
    /// The edits of the frames a set begun is still to finish, by its
    /// index in the set, until each frame's outcome lands (or the set's
    /// end): a state one of them is stays in the history for its
    /// record ([`crate::panel::edit::held_edits`]). An Edit in is such
    /// a set too.
    pub(crate) export_held: Vec<(Arc<queue::Set>, usize, greycard_edit::Edit)>,
    /// The edits of the frames an export gathered and has not begun
    /// yet, waiting on a look at its folder or on the chooser, each
    /// while its token lives: the waiting closures own the token, so
    /// whichever way they end (begun, canceled, overtaken) it goes,
    /// and with it the hold.
    pub(crate) export_gathered: Vec<(std::sync::Weak<()>, greycard_edit::Edit)>,
    /// A folder chooser for an export is up, or the overwrite sheet:
    /// Export waits for the answer.
    pub(crate) export_choosing: bool,
    /// How many looks at an export's folder have begun: an answer of
    /// an earlier one (a mount that kept it waiting, overtaken by
    /// another Export or a Choose) is dropped. A look holds nothing
    /// up, so a folder that never answers never stops Export.
    pub(crate) export_checks: u64,
    /// The folder the latest look is at, while it has not answered: a
    /// Choose that overtakes it says the export was not started.
    pub(crate) export_looking: Option<PathBuf>,
    /// The line a set of one frame ends on, made as its frame is done:
    /// the file's name, a rename and what the edit went without, which
    /// a set's count does not say; and whether it says something left
    /// out, which holds the card until Close.
    pub(crate) export_one_line: Option<(Arc<queue::Set>, String, bool)>,
    /// What the export on the card wrote, for its button that shows it
    /// in the file manager.
    pub(crate) export_reveal: crate::panel::export_reveal::Reveal,
    /// The status line the export wrote on its way to a set (the folder
    /// looked at or chosen, an overwrite asked, the queue's files looked
    /// for): taken off as the set begins, when nothing has replaced it.
    pub(crate) export_said: Option<String>,
    /// A set that would write over files that are there, held while
    /// the overwrite sheet asks; `export_choosing` is up meanwhile.
    pub(crate) export_pending: Option<crate::panel::deliver::Pending>,
    /// The policy that opened the overwrite sheet (`Overwrite` or
    /// `OverwriteIfChanged`), restored when the user confirms overwrite.
    pub(crate) export_pending_policy: greycard_render::export::OnExists,
    /// The files the overwrite sheet names, for its answer under
    /// Overwrite if changed (`deliver::overwrite_answered`).
    pub(crate) export_pending_there: Vec<std::path::PathBuf>,
    /// The sets waiting to be exported, oldest first, as
    /// `export-queue.json` keeps them.
    pub(crate) export_queue: Vec<export_queue::Entry>,
    /// Where the queue is written whenever it changes; none for a
    /// snapshot or a batch run, which leave the user's files alone.
    pub(crate) export_queue_file: Option<PathBuf>,
    /// The queue's head entry being exported, while the queue runs.
    pub(crate) queue_run: Option<crate::panel::export_queue::Run>,
    /// How many looks for an entry's files the queue has begun.
    pub(crate) queue_probes: u64,
    /// The queued frame the worker said it began and has not finished,
    /// by its id: its tile's running bar in the queue's view.
    pub(crate) queue_busy: Option<u64>,
    /// The export presets, as the settings file keeps them.
    pub(crate) export_presets: Vec<sheet::ExportPreset>,
    /// The folder an export's chooser last answered with, where the
    /// next export goes and the next chooser opens; the settings file
    /// keeps it across runs.
    pub(crate) export_last_folder: Option<PathBuf>,
    /// The ICC profiles loaded from files that the export sheet offers,
    /// by path, the latest first (`panel::export_profiles`); the
    /// settings file keeps them across runs.
    pub(crate) export_profiles: Vec<PathBuf>,
    /// Edit in: the app chosen, the frame on its way to it, and the
    /// files handed to it and watched.
    pub(crate) edit_in: crate::panel::edit_in::EditIn,
    /// A file Merge to HDR wrote was given to the indexer: the list is
    /// read again once its row is in.
    pub(crate) merge_relist: bool,
    /// A merged file's edit, by its path, in a session that writes no
    /// sidecars: held in memory, as an edit made there is, and given
    /// to the file's sidecar once the file is listed and read. A raw
    /// tool's file's as well (Edit in).
    pub(crate) merge_edits: HashMap<PathBuf, crate::panel::merge::HeldEdit>,
    /// The brackets the menus' merges to HDR know of in the selection.
    pub(crate) brackets: crate::panel::merge::Offer,
    /// The writes behind the saves to the archives' copies (§233):
    /// see [`sync`].
    pub(crate) sync: sync::Sync,
    /// The batches of sidecars being saved off the window's thread:
    /// see [`crate::panel::saves`].
    pub(crate) saves: crate::panel::saves::Saves,
    /// The frames whose last write failed and what the status line was
    /// told of them: see [`crate::sidecars::Unsaved`].
    pub(crate) unsaved: crate::sidecars::Unsaved,
    /// The jobs list: the work that runs behind the top bar's jobs
    /// button.
    pub(crate) jobs: crate::jobs::Jobs,
}
