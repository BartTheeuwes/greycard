//! Culling, the lightbox and the camera's pictures: [`Culling`].

use std::path::PathBuf;
use std::rc::Rc;

use slint::VecModel;

use crate::panel::cull::Cull;
use crate::{CompareTile, cull, lightbox, placeholder, tags};

/// Culling mode and the lightbox, and the camera's pictures they and
/// the develop view stand in with: held, waited for and decoded ahead.
pub(crate) struct Culling {
    /// Culling mode (notes §80), while it is on.
    pub(crate) cull: Option<Cull>,
    /// Whether a culling key moves the selection on to the next
    /// frame: the Move on switch, `settings.cull_move_on`.
    pub(crate) cull_move_on: bool,
    /// Whether a rating key pressed again clears the rating it set:
    /// `settings.rating_key_clears`.
    pub(crate) rating_key_clears: bool,
    /// The Loupe's mode, Cull or Develop: the one it comes back in from
    /// Library, kept in the settings (`settings.loupe_cull`). Every way
    /// into Cull sets it and every way out (a slider reached, the tab
    /// bar, Develop) clears it, so it says what the Loupe last was.
    pub(crate) loupe_cull: bool,
    /// The switch inside Cull: the developed picture rather than the
    /// camera's JPEG (`settings.cull_developed`).
    pub(crate) show_developed: bool,
    /// Cull drawn developed, while it is on: the develop view's own
    /// path (each frame opens and develops), with VIEW and METADATA
    /// in place of the edit panel and the culling keys' rules. Holds
    /// the panel's tab to give back on the way out. Never on while
    /// `cull` is.
    pub(crate) developed: Option<slint::SharedString>,
    /// Takes the frame's badge over the picture down again in the
    /// develop view, a moment after the key that put it up.
    pub(crate) badge_timer: slint::Timer,
    /// The session's rating, flag and label changes: culling's undo.
    pub(crate) tags: tags::History,
    /// The camera's pictures the develop view keeps: what the mode
    /// left behind on its way out, and what a select decoded, with
    /// the textures made from them. They are drawn only while
    /// `placeholder` says a develop is pending.
    pub(crate) hold: Option<Cull>,
    /// Compare as it stood when it was last left for the develop view
    /// (`leave_cull`): what Library's Last view comes back to.
    pub(crate) left: Option<crate::panel::cull::Left>,
    /// A frame selected whose develop has not landed: the camera's
    /// JPEG stands in for it meanwhile.
    pub(crate) placeholder: Option<placeholder::Wait>,
    /// The previews decoded ahead of the arrow, on their own threads.
    pub(crate) prefetch: cull::Prefetcher,
    /// The lightbox, while it is on: its tiles' pictures.
    pub(crate) lightbox: Option<lightbox::Lightbox>,
    /// The lightbox's decode threads, made the first time it opens.
    pub(crate) lightbox_fetch: Option<cull::Prefetcher>,
    /// The compare view's tiles on the view, one model for the life
    /// of the window, as the handles' are.
    pub(crate) compare_tiles: Rc<VecModel<CompareTile>>,
    /// The file whose camera picture Cull's loupe last drew as the open
    /// frame (`startup::loupe_drew`).
    pub(crate) drawn: Option<PathBuf>,
    /// The frame chosen and owed to the settings' `last_file`, however
    /// it was chosen (`startup::chosen`): kept at the next tick of the
    /// choices' timer (once a second) or at the close, so held arrows
    /// write once a second at most and never per frame
    /// (`startup::keep_last_file`).
    pub(crate) owed: Option<PathBuf>,
    /// The file whose develop landed too soon after the last one kept to
    /// be written then, canonical: written with `owed`, at the tick or
    /// the close (`startup::remember_last_file`).
    pub(crate) landed: Option<PathBuf>,
    /// When a landed develop's file was last written to the settings.
    pub(crate) landed_kept: Option<std::time::Instant>,
    /// How long after that the next one waits.
    pub(crate) landed_every: std::time::Duration,
    /// The frame the loupe last laid out for the view, which
    /// `develop.center` is a point of while the loupe draws, so a zoom
    /// carries the same point across the frame's own turn
    /// (`cull::lay_out_current`).
    pub(crate) laid: Option<crate::owners::Laid>,
    /// The scopes of the camera's JPEG the loupe shows, made on a
    /// thread of their own (`cull::ask_scope`).
    pub(crate) scope: crate::cull::scope::Binner,
}
