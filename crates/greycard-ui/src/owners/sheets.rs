//! The sheets without a struct of their own: [`Sheets`].

use std::path::PathBuf;

use greycard_edit::Edit;

use crate::{Fetch, carry, clipboard, panel};

/// The sheets that have no struct of their own: deleting frames and
/// versions, removing and renaming a look, the model and lens offers,
/// saving a preset, and syncing and pasting settings with the
/// clipboard. A sheet with a struct of its own (import, Lightroom,
/// RawTherapee, camera match, archive) stays on [`crate::State`].
pub(crate) struct Sheets {
    /// The delete sheet's question while it is up: what it would
    /// delete and from where. Read again at the confirm.
    pub(crate) delete_asked: Option<panel::delete::Asked>,
    /// The delete sheet's question over versions while it is up, in
    /// place of `delete_asked`: a version goes by a save, not to the
    /// trash.
    pub(crate) version_delete: Option<panel::versions::Asked>,
    /// The folders whose files the system trash has refused this
    /// session: the sheet offers the permanent delete beside the
    /// trash for these, as a choice.
    pub(crate) trash_refused: std::collections::HashSet<PathBuf>,
    /// The remove-a-look sheet's question while it is up, how many
    /// have been asked (so a late count is dropped), and a removal out
    /// on its thread.
    pub(crate) look_remove: Option<panel::look_remove::Asked>,
    pub(crate) look_remove_generation: u64,
    pub(crate) look_removing: bool,
    /// The rename-a-look sheet's question while it is up, and how many
    /// have been asked, so a late count is dropped.
    pub(crate) look_rename: Option<panel::look_rename::Asked>,
    pub(crate) look_rename_generation: u64,
    /// A rename out on its thread, until it lands.
    pub(crate) look_renaming: Option<panel::look_rename::Renaming>,
    /// The shift-capture-time sheet's question, the camera times read
    /// so far, and the rows a list by capture time waits on.
    pub(crate) time_shift: panel::time_shift::Shifts,
    /// The position copied, and the XMPs' and cameras' positions read
    /// so far (`panel::position`).
    pub(crate) position: panel::position::Positions,
    /// A delete is out on its thread, with the frames it has planned:
    /// another is refused until it lands, and so is Move rejects, and
    /// no sidecar of those frames is written meanwhile
    /// (`panel::delete::held`); those changed while it ran are written
    /// when it lands, if the delete left them.
    pub(crate) deleting: Option<panel::delete::InFlight>,
    /// A move-to-folder job is out on its thread, with the frames it
    /// is moving, any frames edited while it ran, and its cancel/progress
    /// state: another move or delete is refused until it lands, and edits
    /// to moving frames are flushed at their new paths when it lands.
    pub(crate) moving: Option<panel::move_frames::InFlight>,
    /// A cross-drive drag-and-drop waiting on the confirmation sheet.
    pub(crate) move_confirm: Option<panel::move_frames::PendingConfirm>,
    /// What the sheet offers to fetch, and whether something is coming.
    pub(crate) fetch: Option<Fetch>,
    pub(crate) fetching: bool,
    /// What the CPU-only runtime's fetch, once accepted, holds up: the
    /// model offer to make when it lands.
    pub(crate) runtime_next: Option<panel::assets::AfterRuntime>,
    /// Models declined this session, not to be asked for again.
    pub(crate) declined: Vec<&'static str>,
    /// The generative remove's model has been offered this session,
    /// on choosing Fill: it is not offered there again.
    pub(crate) remove_offered: bool,
    /// The Subject model declined this session as an Object's or a Whole
    /// person's edge: not offered for it again.
    pub(crate) edge_declined: bool,
    /// A Whole person was just asked for from the People menu, or an
    /// Object with fine edges begun or given them: the Subject model its
    /// edge runs may be offered once, beside it. Never for one loaded
    /// from a sidecar or pasted.
    pub(crate) edge_offer_due: bool,
    /// One of the two has been made with Subject's edge this session,
    /// so the worker has the Subject model loaded: the first such run
    /// says on the status line that it loads it.
    pub(crate) edge_loaded: bool,
    /// Models whose fetch failed this session: a Subject turns from
    /// its WebGPU file to the original when that one fails.
    pub(crate) fetch_failed: Vec<&'static str>,
    /// The lens profiles' first-launch offer: whether it was ever
    /// answered Not now (`settings.lenses_declined`), and whether it
    /// has been made this launch.
    pub(crate) lenses_declined: bool,
    pub(crate) lenses_asked: bool,
    /// The LENS panel's Download was pressed while another offer or
    /// download held the sheet: the lens offer opens once it is free
    /// (`panel::models::pump`). One flag, not a queue of presses.
    pub(crate) lenses_wanted: bool,
    /// Looks again for the sheet to be free while another sheet, one
    /// no download answers for, holds the lens offer back.
    pub(crate) lenses_retry: slint::Timer,
    /// The fetch of every model at once: what waits, what is coming,
    /// what failed, and the offer made once (`panel::models`).
    pub(crate) models: panel::models::FetchAll,
    /// The film data's download (`panel::film_data`).
    pub(crate) film: panel::film_data::FilmFetch,
    /// Make local previews...: the sheet's count and the run
    /// (`panel::local_previews`).
    pub(crate) local_previews: panel::local_previews::LocalPreviews,
    /// The save sheet's checks of sections, parts and masks, and the
    /// rows the sheet shows of them (`carry`).
    pub(crate) preset_checks: carry::Checks,
    pub(crate) preset_rows: carry::Shown,
    /// The sync sheet's, the same way; a paste's too.
    pub(crate) sync_checks: carry::Checks,
    pub(crate) sync_rows: carry::Shown,
    /// The frame and the targets the sync sheet was opened on, so an
    /// Apply can refuse a selection that moved under it.
    pub(crate) sync_asked: Option<(usize, Vec<usize>)>,
    /// The same for a paste: the frame on screen and the frames the
    /// sheet named, so an Apply can refuse a selection that moved.
    pub(crate) paste_asked: Option<(usize, Vec<usize>)>,
    /// The checks the last sync or paste laid over the selection,
    /// for the session: a paste's sheet opens with them.
    pub(crate) sync_last: Option<carry::Checks>,
    /// A middle click's sync from a frame is waiting on its reads: a
    /// second is dropped until it lands. Shared with the waiting
    /// action, which lets go of it however it ends, run or dropped.
    pub(crate) frame_sync_waiting: std::rc::Rc<std::cell::Cell<bool>>,
    /// The frame the sync sheet was opened from, as it read then: its
    /// edit and the light its As shot means (none for a frame whose
    /// raw would not say), for the words the sheet's shifts show.
    pub(crate) sync_source: Option<(Edit, Option<greycard_core::TempTint>)>,
    /// The settings clipboard: an edit copied from a frame, to paste
    /// over the selection (`clipboard`). The session's, never the
    /// system's.
    pub(crate) clipboard: Option<clipboard::Clipboard>,
    /// The mask clipboard: one mask, copied by the mask list's menu,
    /// to add to the open frame or the selection. Apart from the
    /// settings clipboard, so neither copy takes the other's place.
    pub(crate) mask_clipboard: Option<clipboard::MaskClip>,
}
