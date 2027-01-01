//! The jobs list: the work that runs while the window goes on, one row
//! each, behind the top bar's jobs button. Its producers: the export's
//! sets, a card's import, a Lightroom catalog's write, the merges,
//! camera match, the archives' copies, the model downloads, the
//! index's passes, and the masks made for frames not open. Each keeps its own Stop where it has one; the row's
//! reaches it.
//!
//! The list is the UI thread's. A producer starts a job, says how far
//! it has got, and finishes it; the window is shown the list as rows
//! (`JobRow`) after each change.

use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::{App, JobRow, queue, tr};

/// Where a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Running,
    /// Told to stop, finishing what it has in hand.
    Stopping,
    Done,
    /// Finished, with something that did not go.
    Failed,
    /// Stopped before the end.
    Stopped,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Running => "running",
            Phase::Stopping => "stopping",
            Phase::Done => "done",
            Phase::Failed => "failed",
            Phase::Stopped => "stopped",
        }
    }

    fn finished(self) -> bool {
        matches!(self, Phase::Done | Phase::Failed | Phase::Stopped)
    }
}

/// The work a job is, other than an export's set: what its row's Stop
/// reaches, for the kinds that can stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Import,
    /// The library's index: a root's pass, or the open folder's.
    Index,
    Lightroom,
    Merge,
    Match,
    Archive,
    Models,
    /// The film data's download (`panel::film_data`).
    Film,
    /// Local previews made ahead (`panel::local_previews`).
    Previews,
    /// The learned masks of frames not open, made for their pictures
    /// ([`masks_waiting`]).
    Masks,
}

/// What a job is of: an export's set, which its row's Stop reaches
/// through the export's own; or another kind of work.
pub(crate) enum Of {
    Export(Arc<queue::Set>),
    Work(Kind),
}

pub(crate) struct Job {
    pub(crate) id: i32,
    pub(crate) name: String,
    /// The line under its name: where it has got, or how it ended.
    pub(crate) line: String,
    pub(crate) done: usize,
    pub(crate) total: usize,
    pub(crate) phase: Phase,
    pub(crate) of: Of,
    /// Something of it did not go: it ends failed.
    pub(crate) failed_any: bool,
    /// Each frame that did not go and why, a line each, listed under
    /// its line once it has ended. Empty for work that keeps none.
    failures: slint::SharedString,
    /// Its Stop reaches the work: false for work that runs to its end.
    pub(crate) stops: bool,
    /// What the producer finds it again by (a root's path), when a kind
    /// runs more than one at a time.
    pub(crate) key: String,
    /// Begun, and held back by something that is not on the list (the
    /// masks of other frames while one is open in the editor): its row
    /// waits as one queued behind another does.
    pub(crate) held: bool,
    /// When it ended: a job done or stopped leaves the list [`LINGER`]
    /// after, by itself.
    pub(crate) ended: Option<std::time::Instant>,
    /// A root's pass set aside that reads again: it runs beside the
    /// launch passes in turn, neither waiting nor holding them.
    pub(crate) beside: bool,
}

impl Job {
    /// A root's launch pass: the indexer takes these one at a time, in
    /// the order they were queued.
    fn queued_pass(&self) -> bool {
        matches!(self.of, Of::Work(Kind::Index)) && self.key != FOLDER_KEY
    }

    /// Work that runs one at a time in the order asked, so that all but
    /// the first unfinished of its line wait: the launch passes, and
    /// the merges. The line it waits in.
    fn in_turn(&self) -> Option<Kind> {
        if self.phase.finished() {
            return None;
        }
        match self.of {
            Of::Work(Kind::Merge) => Some(Kind::Merge),
            _ if self.queued_pass() && !self.beside => Some(Kind::Index),
            _ => None,
        }
    }

    /// What it is doing, in a word or two, for the top bar beside the
    /// ring: never its whole name, which the list says.
    fn verb(&self) -> String {
        match self.of {
            // Top bar: what the job running is doing, beside the ring
            Of::Export(_) => tr!("Exporting"),
            Of::Work(Kind::Import) => tr!("Importing"),
            Of::Work(Kind::Index) => tr!("Indexing"),
            Of::Work(Kind::Lightroom) => tr!("Writing catalog"),
            Of::Work(Kind::Merge) => tr!("Merging"),
            Of::Work(Kind::Match) => tr!("Fitting look"),
            Of::Work(Kind::Archive) => tr!("Archiving"),
            Of::Work(Kind::Models) => tr!("Downloading model"),
            Of::Work(Kind::Film) => tr!("Downloading film data"),
            Of::Work(Kind::Previews) => tr!("Making local previews"),
            Of::Work(Kind::Masks) => tr!("Finding masks"),
        }
    }

    fn row(&self, waiting: bool) -> JobRow {
        JobRow {
            id: self.id,
            name: self.name.clone().into(),
            line: capitalize(&self.line).into(),
            progress: if self.total == 0 {
                -1.0
            } else {
                self.done as f32 / self.total as f32
            },
            phase: self.phase.name().into(),
            can_stop: self.phase == Phase::Running && self.stops,
            waiting,
            can_dismiss: self.phase == Phase::Failed,
            failures: self.failures.clone(),
        }
    }
}

/// Capitalize the first character of a job's subtitle line so status
/// strings that start lowercase on the status bar read cleanly in the
/// jobs popover.
fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => {
            let mut out = String::with_capacity(s.len());
            for up in c.to_uppercase() {
                out.push(up);
            }
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

/// The open folder's pass's key, beside the roots' paths.
const FOLDER_KEY: &str = "the folder";

#[derive(Default)]
pub(crate) struct Jobs {
    list: Vec<Job>,
    next: i32,
    /// Whether a turn is set to let finished jobs go: one at a time,
    /// however often the list is shown meanwhile.
    letting_go: bool,
    /// The window last shown the list, for a change made where no
    /// window is at hand.
    shown_on: Option<slint::Weak<App>>,
}

impl Jobs {
    /// A job begun, last in the list: its id.
    pub(crate) fn start(&mut self, name: String, total: usize, of: Of) -> i32 {
        self.next += 1;
        self.list.push(Job {
            id: self.next,
            name,
            line: String::new(),
            done: 0,
            total,
            phase: Phase::Running,
            of,
            failed_any: false,
            failures: Default::default(),
            stops: true,
            ended: None,
            key: String::new(),
            held: false,
            beside: false,
        });
        self.next
    }

    /// [`Jobs::start_work`] found again by `key`; one already running
    /// with that key is kept rather than begun again.
    pub(crate) fn start_keyed(&mut self, kind: Kind, key: &str, name: String, total: usize) -> i32 {
        if let Some(id) = self.running_key(kind, key) {
            return id;
        }
        let id = self.start_work(name, total, kind, false);
        if let Some(j) = self.get_mut(id) {
            j.key = key.to_string();
        }
        id
    }

    /// The running job of `kind` started with `key`.
    pub(crate) fn running_key(&self, kind: Kind, key: &str) -> Option<i32> {
        self.list
            .iter()
            .find(|j| {
                !j.phase.finished() && j.key == key && matches!(j.of, Of::Work(k) if k == kind)
            })
            .map(|j| j.id)
    }

    /// How far job `id` has got of a total that may have grown.
    pub(crate) fn progress_of(&mut self, id: i32, done: usize, total: usize, line: String) {
        if let Some(j) = self.get_mut(id).filter(|j| !j.phase.finished()) {
            j.total = total;
            j.done = done.min(total);
            j.line = line;
        }
    }

    /// Work of `kind` begun: its id. `total` 0 for work that cannot say
    /// how far it has got; `stops` false for work that runs to its end.
    pub(crate) fn start_work(
        &mut self,
        name: String,
        total: usize,
        kind: Kind,
        stops: bool,
    ) -> i32 {
        let id = self.start(name, total, Of::Work(kind));
        if let Some(j) = self.get_mut(id) {
            j.stops = stops;
        }
        id
    }

    /// The running job of `kind` begun first: the one in hand, where
    /// work of a kind runs one at a time and in order (the merges).
    pub(crate) fn running_of(&self, kind: Kind) -> Option<i32> {
        self.list
            .iter()
            .find(|j| !j.phase.finished() && matches!(j.of, Of::Work(k) if k == kind))
            .map(|j| j.id)
    }

    /// The kind of work job `id` is, none for an export.
    pub(crate) fn kind(&self, id: i32) -> Option<Kind> {
        match self.get(id)?.of {
            Of::Work(k) => Some(k),
            Of::Export(_) => None,
        }
    }

    /// Something of job `id` did not go: it ends failed.
    pub(crate) fn mark_failed(&mut self, id: i32) {
        if let Some(j) = self.get_mut(id) {
            j.failed_any = true;
        }
    }

    /// The frames of job `id` that failed, by name, and why: kept on
    /// its row until it is dismissed, the first [`MOST_FAILURES`] of
    /// them, with a last line of "…" when there are more.
    pub(crate) fn keep_failures(&mut self, id: i32, failed: &[(String, String)]) {
        if let Some(j) = self.get_mut(id) {
            let mut lines: Vec<String> = failed
                .iter()
                .take(MOST_FAILURES)
                .map(|(name, why)| failure_line(name, why))
                .collect();
            if failed.len() > MOST_FAILURES {
                lines.push("…".into());
            }
            j.failures = lines.join("\n").into();
        }
    }

    pub(crate) fn get(&self, id: i32) -> Option<&Job> {
        self.list.iter().find(|j| j.id == id)
    }

    fn get_mut(&mut self, id: i32) -> Option<&mut Job> {
        self.list.iter_mut().find(|j| j.id == id)
    }

    /// The export job of `set`, if one was started for it.
    pub(crate) fn of_set(&self, set: &Arc<queue::Set>) -> Option<i32> {
        self.list
            .iter()
            .find(|j| match &j.of {
                Of::Export(s) => Arc::ptr_eq(s, set),
                Of::Work(_) => false,
            })
            .map(|j| j.id)
    }

    /// How far job `id` has got, and the line that says so.
    pub(crate) fn progress(&mut self, id: i32, done: usize, line: String) {
        if let Some(j) = self.get_mut(id).filter(|j| !j.phase.finished()) {
            j.done = done.min(j.total);
            j.line = line;
        }
    }

    /// Whether job `id` is held back by something not on the list.
    pub(crate) fn hold(&mut self, id: i32, held: bool) {
        if let Some(j) = self.get_mut(id) {
            j.held = held;
        }
    }

    /// Job `id` told to stop.
    pub(crate) fn stopping(&mut self, id: i32) {
        if let Some(j) = self.get_mut(id).filter(|j| j.phase == Phase::Running) {
            j.phase = Phase::Stopping;
        }
    }

    /// Job `id` at its end, `line` saying how it went: stopped, failed
    /// when anything did not go, done otherwise. One stopped with frames
    /// that had failed before ends failed, so that they stay to be read.
    pub(crate) fn finish(&mut self, id: i32, stopped: bool, line: String) {
        if let Some(j) = self.get_mut(id) {
            let failed = j.failed_any;
            j.phase = if stopped && j.failures.is_empty() {
                Phase::Stopped
            } else if failed || !j.failures.is_empty() {
                Phase::Failed
            } else {
                Phase::Done
            };
            if !stopped {
                j.done = j.total;
            }
            j.line = line;
            j.ended = Some(std::time::Instant::now());
        }
    }

    /// Remove done or stopped jobs that have lingered for at least
    /// [`LINGER`]; failed jobs stay until dismissed. Returns the
    /// remaining wait until the earliest lingering job expires, if any.
    fn let_go(&mut self, now: std::time::Instant) -> Option<std::time::Duration> {
        let goes = |j: &Job| {
            matches!(j.phase, Phase::Done | Phase::Stopped)
                && j.ended
                    .is_some_and(|t| now.saturating_duration_since(t) >= LINGER)
        };
        self.list.retain(|j| !goes(j));
        self.list
            .iter()
            .filter(|j| matches!(j.phase, Phase::Done | Phase::Stopped))
            .filter_map(|j| j.ended)
            .map(|t| LINGER.saturating_sub(now.saturating_duration_since(t)))
            .min()
    }

    /// Job `id` taken off the list at once, however it stands: work
    /// whose end is not worth a moment on the list.
    pub(crate) fn take_off(&mut self, id: i32) {
        self.list.retain(|j| j.id != id);
    }

    /// The list shown again on the window it was last shown on, for a
    /// change made where no window is at hand.
    pub(crate) fn show_again(&mut self) {
        if let Some(app) = self.shown_on.as_ref().and_then(|w| w.upgrade()) {
            self.show(&app);
        }
    }

    /// Job `id` taken off the list, if it failed: its × (failed jobs
    /// stay until then).
    pub(crate) fn dismiss(&mut self, id: i32) {
        self.list
            .retain(|j| !(j.id == id && j.phase == Phase::Failed));
    }

    /// The jobs not yet finished.
    pub(crate) fn running(&self) -> usize {
        self.list.iter().filter(|j| !j.phase.finished()).count()
    }

    /// Whether a job on the list failed.
    pub(crate) fn any_failed(&self) -> bool {
        self.list.iter().any(|j| j.phase == Phase::Failed)
    }

    /// Average progress across active jobs with a known total, for the
    /// button's ring; none when no running job reports a total.
    /// A root's walk takes hours and an export minutes, so walks count only
    /// where nothing else has a total.
    pub(crate) fn share_done(&self) -> Option<f32> {
        let known = |j: &&Job| !j.phase.finished() && j.total > 0;
        let others = self.list.iter().filter(known).any(|j| !j.queued_pass());
        let mut sum = 0.0f32;
        let mut count = 0usize;
        for j in self
            .list
            .iter()
            .filter(known)
            .filter(|j| !others || !j.queued_pass())
        {
            sum += j.done as f32 / j.total as f32;
            count += 1;
        }
        (count > 0).then_some(sum / count as f32)
    }

    /// The list shown: its rows, the words beside the ring, the count
    /// running, a failure's red, and the ring's share. Finished jobs
    /// linger briefly so their end is seen, then go by themselves.
    pub(crate) fn show(&mut self, app: &App) {
        self.shown_on = Some(app.as_weak());
        if let Some(wait) = self.let_go(std::time::Instant::now())
            && !self.letting_go
        {
            self.letting_go = true;
            let_go_after(app.as_weak(), wait);
        }
        // Work in a line behind another unfinished one of its line has
        // not begun: the lines with one ahead.
        let mut ahead: Vec<Kind> = Vec::new();
        // The top bar's words: what the first job begun still running
        // is doing, then how many more run and how many are pending.
        let mut lead: Option<String> = None;
        let (mut running, mut pending, mut failed) = (0usize, 0usize, 0usize);
        // A row's bar slides: work under way with no total.
        let mut slides = false;
        let rows: Vec<JobRow> = self
            .list
            .iter()
            .map(|j| {
                let line = j.in_turn();
                let waiting =
                    line.is_some_and(|l| ahead.contains(&l)) || (j.held && !j.phase.finished());
                let row = j.row(waiting);
                if let Some(l) = line.filter(|l| !ahead.contains(l)) {
                    ahead.push(l);
                }
                match j.phase {
                    Phase::Failed => failed += 1,
                    _ if j.phase.finished() => {}
                    _ if waiting => pending += 1,
                    _ => {
                        running += 1;
                        slides |= row.progress < 0.0 && j.phase == Phase::Running;
                        lead.get_or_insert_with(|| j.verb());
                    }
                }
                row
            })
            .collect();
        let (label, more) = jobs_label(lead, running, pending, failed);
        app.set_jobs_label(label.into());
        app.set_jobs_label_more(more.into());
        app.set_jobs_any(!rows.is_empty());
        keep_rows(app, rows);
        app.set_jobs_running(self.running() as i32);
        app.set_jobs_failed(self.any_failed());
        let share = self.share_done();
        app.set_jobs_share(share.unwrap_or(-1.0));
        // The ring turns when no work can say how far it is.
        app.set_jobs_turning(slides || (self.running() > 0 && share.is_none()));
    }
}

/// Update the window's jobs model in place so progress ticks do not
/// recreate row widgets and drop hover or button clicks.
fn keep_rows(app: &App, rows: Vec<JobRow>) {
    let now = app.get_jobs();
    let Some(model) = now.as_any().downcast_ref::<VecModel<JobRow>>() else {
        app.set_jobs(ModelRc::new(VecModel::from(rows)));
        return;
    };
    let common = model.row_count().min(rows.len());
    for (i, row) in rows.iter().take(common).enumerate() {
        if model.row_data(i).as_ref() != Some(row) {
            model.set_row_data(i, row.clone());
        }
    }
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for row in rows.into_iter().skip(common) {
        model.push(row);
    }
}

/// The top bar's short words beside the jobs ring, in two parts, the
/// second said quieter: what the first job running is doing, followed
/// by any additional running, pending, and failed counts ("Exporting",
/// "+1 · 2 pending · 1 failed"). When nothing runs, failed counts lead
/// ("1 failed") or pending counts show quieter ("2 pending").
fn jobs_label(
    lead: Option<String>,
    running: usize,
    pending: usize,
    failed: usize,
) -> (String, String) {
    let failed_words = (failed > 0).then(|| {
        // Top bar: jobs that ended failed, beside the ring
        tr!("{n} failed" | "{n} failed" % failed)
    });
    let pending_words = (pending > 0).then(|| {
        // Top bar: jobs waiting for others before they begin
        tr!("{n} pending" | "{n} pending" % pending)
    });
    match lead {
        Some(verb) => {
            let mut more = Vec::new();
            if running > 1 {
                more.push(format!("+{}", running - 1));
            }
            more.extend(pending_words);
            more.extend(failed_words);
            (verb, more.join(" · "))
        }
        None => match failed_words {
            Some(f) => (f, pending_words.unwrap_or_default()),
            None => (String::new(), pending_words.unwrap_or_default()),
        },
    }
}

/// The most failed frames an export's row lists. Its words are one text
/// laid out whole, and a folder unplugged fails every frame of it: the
/// row's line counts them all, and the log names them all.
pub(crate) const MOST_FAILURES: usize = 500;

/// The most characters of a frame's reason its row shows.
const MOST_REASON: usize = 300;

/// A failed frame's line on its export's row: one line, as a break in
/// it would read as another frame.
fn failure_line(name: &str, why: &str) -> String {
    let mut line = format!("{name}: ");
    line.extend(why.chars().take(MOST_REASON));
    if why.chars().nth(MOST_REASON).is_some() {
        line.push('…');
    }
    line.replace(char::is_control, " ")
}

/// How long a job done or stopped stays on the list before it goes by
/// itself.
pub(crate) const LINGER: std::time::Duration = std::time::Duration::from_secs(3);

/// The list shown again after `wait`, letting go what has lingered its
/// time. The state borrowed when the turn comes (a handler running), it
/// tries again a moment later rather than leave a finished job up until
/// some other job's word shows the list.
fn let_go_after(weak: slint::Weak<App>, wait: std::time::Duration) {
    slint::Timer::single_shot(wait, move || {
        let (Some(app), Some(state)) = (weak.upgrade(), crate::STATE.with(|s| s.borrow().clone()))
        else {
            return;
        };
        match state.try_borrow_mut() {
            Ok(mut st) => {
                st.work.jobs.letting_go = false;
                st.work.jobs.show(&app);
            }
            Err(_) => let_go_after(weak, std::time::Duration::from_millis(100)),
        }
    });
}

/// An export set's job name: its frames, and where they go, as the
/// set says it (`queue::place`: "to Exports", "beside their files"),
/// here a whole sentence each, for the catalog.
pub(crate) fn export_name(set: &queue::Set) -> String {
    let n = set.total;
    let folder = set.folder.as_ref().map(|folder| match &set.sub {
        Some(sub) => folder.join(sub),
        None => folder.clone(),
    });
    match (&folder, &set.sub) {
        // Jobs list: an export into one folder
        (Some(folder), _) => tr!(
            "Export {n} frame to {folder}" | "Export {n} frames to {folder}" % n,
            folder = folder.display()
        ),
        // Jobs list: an export into a subfolder of each file's own folder
        (None, Some(sub)) => tr!(
            "Export {n} frame into {folder} beside their files"
                | "Export {n} frames into {folder} beside their files" % n,
            folder = sub.display()
        ),
        // Jobs list: an export into each file's own folder
        (None, None) => {
            tr!("Export {n} frame beside their files" | "Export {n} frames beside their files" % n)
        }
    }
}

/// A root's pass begun (a root added): its row, shown.
pub(crate) fn index_root_begun(st: &mut crate::State, app: &App, root: &std::path::Path) {
    index_root_queued(st, root);
    st.work.jobs.show(app);
}

/// A root's pass begun, its row shown by the caller's next show (the
/// launch's, which has no window at hand).
pub(crate) fn index_root_queued(st: &mut crate::State, root: &std::path::Path) -> i32 {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    st.work.jobs.start_keyed(
        Kind::Index,
        &root.display().to_string(),
        // Jobs list: a pass of the library's index over a folder, by its name
        tr!("Index {name}", name = name),
        0,
    )
}

/// A root's walk is `done` files into the `total` the index held under
/// it: its row's bar, if it has a row (a timer's walk has none).
pub(crate) fn index_root_progress(
    st: &mut crate::State,
    app: &App,
    root: &std::path::Path,
    done: usize,
    total: usize,
) {
    let jobs = &mut st.work.jobs;
    if let Some(id) = jobs.running_key(Kind::Index, &root.display().to_string()) {
        jobs.progress_of(id, done, total, String::new());
        jobs.show(app);
    }
}

/// A root's pass set aside reads again: its row, dropped when it was set
/// aside, back beside the passes in turn until the pass lands.
pub(crate) fn index_root_beside(st: &mut crate::State, app: &App, root: &std::path::Path) {
    let id = index_root_queued(st, root);
    if let Some(j) = st.work.jobs.get_mut(id) {
        j.beside = true;
    }
    st.work.jobs.show(app);
}

/// A root's pass dropped (skipped or the root removed): its row goes
/// rather than spinning or holding queued roots behind it. A row brought
/// back for a pass set aside that reads ([`index_root_beside`]) stays when
/// `keep_beside`: the pass skipped is one behind it.
pub(crate) fn index_root_dropped(
    st: &mut crate::State,
    app: &App,
    root: &std::path::Path,
    keep_beside: bool,
) {
    let key = root.display().to_string();
    let before = st.work.jobs.list.len();
    st.work.jobs.list.retain(|j| {
        !(j.queued_pass() && j.key == key && !j.phase.finished() && !(keep_beside && j.beside))
    });
    if st.work.jobs.list.len() != before {
        st.work.jobs.show(app);
    }
}

/// The library index itself failed to open: drop every unfinished index
/// row so none stay spinning.
pub(crate) fn index_all_dropped(st: &mut crate::State, app: &App) {
    let before = st.work.jobs.list.len();
    st.work
        .jobs
        .list
        .retain(|j| !(matches!(j.of, Of::Work(Kind::Index)) && !j.phase.finished()));
    if st.work.jobs.list.len() != before {
        st.work.jobs.show(app);
    }
}

/// A root's pass done: its row ended, failed with `error`.
pub(crate) fn index_root_done(
    st: &mut crate::State,
    app: &App,
    root: &std::path::Path,
    error: Option<&str>,
) {
    let Some(id) = st
        .work
        .jobs
        .running_key(Kind::Index, &root.display().to_string())
    else {
        return;
    };
    index_ended(st, app, id, error);
}

/// Index job `id` ended, failed with `error`.
fn index_ended(st: &mut crate::State, app: &App, id: i32, error: Option<&str>) {
    let line = match error {
        Some(e) => {
            st.work.jobs.mark_failed(id);
            e.to_string()
        }
        None => String::new(),
    };
    st.work.jobs.finish(id, false, line);
    st.work.jobs.show(app);
}

/// The open folder's pass's job: "Index Shoot", by the folder's name,
/// or "Index 3 folders"; "Index the folder" when it is not known.
fn index_named(of: &str) -> String {
    if of.is_empty() {
        tr!("Index the folder")
    } else {
        tr!("Index {name}", name = of)
    }
}

/// What a pass over `folders` is over, in words: the folder's own
/// name, or how many folders.
pub(crate) fn folders_named(folders: &[std::path::PathBuf]) -> String {
    match folders {
        [] => String::new(),
        [one] => one
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| one.display().to_string()),
        more => tr!("{n} folder" | "{n} folders" % more.len()),
    }
}

/// The open folder's pass, `done` of `total` files: its row.
pub(crate) fn index_folder_progress(st: &mut crate::State, app: &App, done: usize, total: usize) {
    let id = st.work.jobs.start_keyed(
        Kind::Index,
        FOLDER_KEY,
        index_named(&st.views.index_of),
        total,
    );
    st.work.jobs.progress_of(
        id,
        done,
        total,
        tr!("{done} of {total} files", done = done, total = total),
    );
    st.work.jobs.show(app);
}

/// The open folder's pass let go of before its end, by the generation
/// (another folder's pass asked, or a list of the index's rows that
/// needs none): its row taken off rather than left turning.
pub(crate) fn index_folder_dropped(st: &mut crate::State) {
    let jobs = &mut st.work.jobs;
    let Some(id) = jobs.running_key(Kind::Index, FOLDER_KEY) else {
        return;
    };
    jobs.take_off(id);
    jobs.show_again();
}

/// The open folder's pass done: its row ended, failed with `error`.
pub(crate) fn index_folder_done(st: &mut crate::State, app: &App, error: Option<&str>) {
    let Some(id) = st.work.jobs.running_key(Kind::Index, FOLDER_KEY) else {
        return;
    };
    index_ended(st, app, id, error);
}

/// The masks of frames not open, which the worker makes behind
/// everything else so their pictures show their edits (a paste or a
/// sync onto many frames): `frames` still wait on theirs, `held` back
/// while a frame is open in the editor. Their row is begun at the
/// first word of them, its total grows by the frames queued since, and
/// it ends when none is left.
pub(crate) fn masks_waiting(st: &mut crate::State, app: &App, frames: usize, held: bool) {
    let jobs = &mut st.work.jobs;
    let running = jobs.running_of(Kind::Masks);
    if frames == 0 {
        if let Some(id) = running {
            jobs.hold(id, false);
            jobs.finish(id, false, String::new());
            jobs.show(app);
        }
        return;
    }
    let id = running.unwrap_or_else(|| {
        // Jobs list: the masks of frames other than the open one, made for their thumbnails
        jobs.start_work(
            tr!("Find masks on other frames"),
            frames,
            Kind::Masks,
            false,
        )
    });
    let (done, total) = jobs.get(id).map_or((0, frames), |j| (j.done, j.total));
    // A frame queued since is one more of them; one made, one more done.
    let total = total.max(done + frames);
    let done = total - frames;
    let line = if held {
        tr!(
            // Jobs list: the masks of other frames, by frames, held back by the frame being edited
            "{done} of {n} frame · waiting while a frame is open"
                | "{done} of {n} frames · waiting while a frame is open" % total,
            done = done
        )
    } else {
        // Jobs list: the masks of other frames, by frames
        tr!(
            "{done} of {n} frame" | "{done} of {n} frames" % total,
            done = done
        )
    };
    jobs.hold(id, held);
    jobs.progress_of(id, done, total, line);
    jobs.show(app);
}

#[cfg(test)]
mod tests;
