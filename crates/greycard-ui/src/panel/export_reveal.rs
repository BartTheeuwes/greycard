//! What an export wrote, shown in the file manager once it is over:
//! the folder button on the export's card, and the Export menu's
//! switch that does the same with no press.
//!
//! One file written is shown chosen in its folder; of several, the
//! folder of the first is opened, which is every one's but where frames
//! of several folders went beside their originals or a queue's batches
//! went to several. The disk is looked at, and the file manager asked,
//! on a thread: a share that has gone can keep either waiting.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use slint::ComponentHandle;

use crate::{App, Shared, State, queue, tr};

/// What the file manager is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// This file, chosen in its folder.
    File(PathBuf),
    /// This folder, its files on show.
    Folder(PathBuf),
}

/// The files an export wrote: the first, and how many.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Written {
    first: Option<PathBuf>,
    count: usize,
}

impl Written {
    fn add(&mut self, path: &Path) {
        self.count += 1;
        self.first.get_or_insert_with(|| path.to_path_buf());
    }

    /// What to show of them, as the disk has it now: a lone file, or
    /// the first one's folder where there are more or the file has gone
    /// since. The folder is the error when it is not there either.
    fn target(&self) -> Option<Result<Target, (PathBuf, std::io::Error)>> {
        let first = self.first.as_deref()?;
        // Whole: a frame opened by a relative name exports beside it by
        // one, whose folder would be empty.
        let first = std::path::absolute(first).unwrap_or_else(|_| first.to_path_buf());
        if self.count == 1 && first.is_file() {
            return Some(Ok(Target::File(first)));
        }
        let folder = first.parent().unwrap_or(&first).to_path_buf();
        Some(match std::fs::metadata(&folder) {
            Ok(at) if at.is_dir() => Ok(Target::Folder(folder)),
            // A file by the folder's name would be opened in its app.
            Ok(_) => Err((folder, std::io::ErrorKind::NotFound.into())),
            Err(e) => Err((folder, e)),
        })
    }
}

/// Asks the file manager for a target.
pub(crate) type Opener = Arc<dyn Fn(&Target) -> anyhow::Result<()> + Send + Sync>;

/// The export on its card: what it has written so far, and, once it is
/// over, what its button shows.
pub(crate) struct Reveal {
    so_far: Written,
    ended: Written,
    /// The file manager; a test puts its own here.
    pub(crate) opener: Opener,
}

impl Default for Reveal {
    fn default() -> Self {
        Self {
            so_far: Written::default(),
            ended: Written::default(),
            opener: Arc::new(open),
        }
    }
}

fn open(target: &Target) -> anyhow::Result<()> {
    match target {
        Target::File(file) => crate::report::reveal(file),
        Target::Folder(folder) => Ok(crate::panel::menu::open_folder(folder)?),
    }
}

/// An export begins, a set or a queue's run: nothing written yet.
pub(crate) fn begun(st: &mut State, app: &App) {
    st.work.export_reveal.so_far = Written::default();
    st.work.export_reveal.ended = Written::default();
    app.set_export_reveals(false);
}

/// A frame of the export on the card is done. Edit in's file is not
/// counted: it goes to its app.
pub(crate) fn frame_done(st: &mut State, set: &Arc<queue::Set>, done: &queue::Done) {
    if let queue::Done::Exported { path, .. } = done
        && !crate::panel::edit_in::is_its(st, set)
    {
        st.work.export_reveal.so_far.add(path);
    }
}

/// The export is over: its card can show what it wrote, if it wrote
/// anything, and does so by itself where the Export menu says to and it
/// was not `stopped`.
pub(crate) fn ended(st: &mut State, app: &App, stopped: bool) {
    let written = std::mem::take(&mut st.work.export_reveal.so_far);
    let any = written.count > 0;
    st.work.export_reveal.ended = written;
    app.set_export_reveals(any);
    if any && !stopped && !st.window.batch && app.get_export_reveal_done() {
        show(st, app);
    }
}

/// Show what the export that ended wrote.
fn show(st: &State, app: &App) {
    let written = st.work.export_reveal.ended.clone();
    let opener = st.work.export_reveal.opener.clone();
    let weak = app.as_weak();
    std::thread::spawn(move || {
        if let Some(why) = shown(&written, &opener) {
            let _ = weak.upgrade_in_event_loop(move |app| app.set_status(why.into()));
        }
    });
}

/// Ask `opener` for what `written` comes to; the status line's words
/// when it cannot be shown.
fn shown(written: &Written, opener: &Opener) -> Option<String> {
    let (path, e) = match written.target()? {
        Ok(target) => {
            let e = opener(&target).err()?;
            let (Target::File(path) | Target::Folder(path)) = target;
            (path, e)
        }
        Err((folder, e)) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!("reveal {}: {e}", folder.display());
            return Some(tr!("{folder} is not there", folder = folder.display()));
        }
        Err((folder, e)) => (folder, e.into()),
    };
    tracing::warn!("reveal {}: {e:#}", path.display());
    Some(tr!("could not show {}: {e}", path.display(), e = e))
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    let (state, app_weak) = (state.clone(), app.as_weak());
    app.on_export_reveal(move || {
        if let Some(app) = app_weak.upgrade() {
            show(&state.borrow(), &app);
        }
    });
}

#[cfg(test)]
pub(crate) mod tests;
