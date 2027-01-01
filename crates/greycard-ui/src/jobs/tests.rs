use std::path::PathBuf;
use std::sync::Arc;

use super::*;

fn export_of(n: usize) -> (Arc<queue::Set>, Of) {
    let set = Arc::new(queue::Set::new(
        n,
        Some(PathBuf::from("/out")),
        crate::export::Settings::default(),
        crate::export::OnExists::Increment,
    ));
    (set.clone(), Of::Export(set))
}

/// An export's job says where its frames go, in the words the log has
/// (`queue::place`).
#[test]
fn an_exports_name_says_the_place_the_log_does() {
    crate::i18n::select_on_this_thread(Some(""));
    let out = || Some(PathBuf::from("/out"));
    let sub = || Some(PathBuf::from("export"));
    for n in [1, 3] {
        for (folder, sub) in [(out(), None), (out(), sub()), (None, sub()), (None, None)] {
            let set = queue::Set::new(
                n,
                folder,
                crate::export::Settings::default(),
                crate::export::OnExists::Increment,
            )
            .with_sub(sub);
            let want = format!("Export {} {}", queue::frames(n), set.place());
            assert_eq!(export_name(&set), want);
        }
    }
}

/// A job runs, says how far it has got, and ends done; the button's
/// count and ring follow it, and once it has lingered it goes.
#[test]
fn a_job_runs_and_ends_done() {
    let mut jobs = Jobs::default();
    let (set, of) = export_of(4);
    let id = jobs.start("Export 4 frames".into(), 4, of);
    assert_eq!(jobs.of_set(&set), Some(id));
    assert_eq!(jobs.running(), 1);
    assert_eq!(jobs.share_done(), Some(0.0));
    jobs.progress(id, 1, "1 of 4".into());
    assert_eq!(jobs.share_done(), Some(0.25));
    assert_eq!(jobs.get(id).unwrap().row(false).progress, 0.25);
    assert!(jobs.get(id).unwrap().row(false).can_stop);
    jobs.finish(id, false, "4 written".into());
    let job = jobs.get(id).unwrap();
    assert_eq!(job.phase, Phase::Done);
    assert_eq!(job.row(false).progress, 1.0);
    assert!(!job.row(false).can_stop);
    assert!(!job.row(false).can_dismiss);
    assert_eq!(jobs.running(), 0);
    assert_eq!(jobs.share_done(), None);
    // No more progress once it has ended.
    jobs.progress(id, 2, "late".into());
    assert_eq!(jobs.get(id).unwrap().line, "4 written");
    jobs.let_go(std::time::Instant::now() + LINGER);
    assert!(jobs.get(id).is_none());
}

/// A frame that did not go makes the job a failure the list shows red:
/// it stays until it is dismissed.
#[test]
fn a_failed_export_is_red_and_stays() {
    let mut jobs = Jobs::default();
    let (_, of) = export_of(3);
    let id = jobs.start("Export".into(), 3, of);
    jobs.mark_failed(id);
    jobs.finish(id, false, "2 written, 1 failed".into());
    assert_eq!(jobs.get(id).unwrap().phase, Phase::Failed);
    assert!(jobs.any_failed());
    assert!(jobs.get(id).unwrap().row(false).can_dismiss);
    jobs.let_go(std::time::Instant::now() + LINGER * 2);
    assert!(jobs.get(id).is_some(), "until dismissed");
    jobs.dismiss(id);
    assert!(jobs.get(id).is_none());
}

/// The frames that failed are kept by job, a line each, until that job
/// is dismissed; a job stopped after a failure ends failed, so that it
/// stays with them.
#[test]
fn failures_are_kept_by_job_until_dismissed() {
    let mut jobs = Jobs::default();
    let why = |n: &str| (format!("{n}.CR3"), "disk full".to_string());
    let (_, a) = export_of(3);
    let (_, b) = export_of(3);
    let first = jobs.start("a".into(), 3, a);
    let second = jobs.start("b".into(), 3, b);
    jobs.keep_failures(first, &[why("1"), why("2")]);
    jobs.finish(first, false, "1 written, 2 failed".into());
    jobs.keep_failures(second, &[why("3")]);
    jobs.finish(second, true, "stopped, 1 failed".into());
    jobs.let_go(std::time::Instant::now() + LINGER * 2);
    let kept = |jobs: &Jobs, id| jobs.get(id).unwrap().row(false).failures;
    assert_eq!(kept(&jobs, first), "1.CR3: disk full\n2.CR3: disk full");
    assert_eq!(kept(&jobs, second), "3.CR3: disk full");
    assert_eq!(jobs.get(second).unwrap().phase, Phase::Failed);
    jobs.dismiss(first);
    assert!(jobs.get(first).is_none());
    assert_eq!(kept(&jobs, second), "3.CR3: disk full");
}

/// A row lists so many failures and no more, each on one line of a
/// bounded length; its own line still counts them all.
#[test]
fn a_rows_failures_are_bounded() {
    let mut jobs = Jobs::default();
    let (_, of) = export_of(3);
    let id = jobs.start("a".into(), 3, of);
    let mut kept = |failed: &[(String, String)]| {
        jobs.keep_failures(id, failed);
        jobs.get(id).unwrap().row(false).failures.to_string()
    };
    let mut failed = vec![("a\nb.CR3".to_string(), "é\r\n".repeat(1000)); MOST_FAILURES];
    let whole = kept(&failed);
    assert_eq!(whole.lines().count(), MOST_FAILURES);
    assert!(whole.starts_with("a b.CR3: é  é"), "{whole:.40}");
    assert!(whole.lines().all(|l| l.chars().count() < 320));
    assert!(whole.ends_with("é  …"), "the reason cut, not the list");
    failed.resize(300_000, ("c.CR3".into(), "disk full".into()));
    assert_eq!(kept(&failed), format!("{whole}\n…"));
}

/// Stopped is its own end, not a failure, and goes as a done job does;
/// a job still running stays.
#[test]
fn a_stopped_job_is_not_a_failure() {
    let mut jobs = Jobs::default();
    let (_, a) = export_of(2);
    let (_, b) = export_of(2);
    let first = jobs.start("a".into(), 2, a);
    let second = jobs.start("b".into(), 2, b);
    jobs.stopping(first);
    assert_eq!(jobs.get(first).unwrap().phase, Phase::Stopping);
    assert!(!jobs.get(first).unwrap().row(false).can_stop);
    jobs.finish(first, true, "stopped".into());
    assert_eq!(jobs.get(first).unwrap().phase, Phase::Stopped);
    assert!(!jobs.any_failed());
    // A dismiss is a failure's only.
    jobs.dismiss(first);
    assert!(jobs.get(first).is_some());
    jobs.let_go(std::time::Instant::now() + LINGER);
    assert!(jobs.get(first).is_none());
    assert!(jobs.get(second).is_some());
}

/// A keyed job is one row per key while it runs: the index's passes
/// over two roots are two rows, a second start of either the same row,
/// and a pass whose total grows keeps its share honest.
#[test]
fn keyed_work_is_one_row_a_key() {
    let mut jobs = Jobs::default();
    let a = jobs.start_keyed(Kind::Index, "/a", "Index a".into(), 0);
    let b = jobs.start_keyed(Kind::Index, "/b", "Index b".into(), 0);
    assert_ne!(a, b);
    assert_eq!(jobs.start_keyed(Kind::Index, "/a", "Index a".into(), 0), a);
    assert_eq!(jobs.running_key(Kind::Index, "/b"), Some(b));
    assert_eq!(jobs.running_key(Kind::Models, "/b"), None);
    assert!(!jobs.get(a).unwrap().row(false).can_stop);
    jobs.progress_of(a, 5, 10, "5 of 10".into());
    jobs.progress_of(a, 6, 20, "6 of 20".into());
    assert_eq!(jobs.get(a).unwrap().row(false).progress, 0.3);
    jobs.finish(a, false, "indexed".into());
    assert_eq!(jobs.running_key(Kind::Index, "/a"), None);
    // A new pass over the same root is a new row.
    assert_ne!(jobs.start_keyed(Kind::Index, "/a", "Index a".into(), 0), a);
}

/// Work that cannot say how far it has got has no share: its row's
/// progress is below 0, which the list and the ring draw turning, and
/// the ring's share counts only the work that can say.
#[test]
fn work_that_cannot_say_how_far_has_no_share() {
    let mut jobs = Jobs::default();
    let merge = jobs.start_work("Merge".into(), 0, Kind::Merge, false);
    assert_eq!(jobs.get(merge).unwrap().row(false).progress, -1.0);
    assert_eq!(jobs.share_done(), None, "the ring turns");
    let (_, of) = export_of(4);
    let export = jobs.start("Export".into(), 4, of);
    jobs.progress(export, 2, "2 of 4".into());
    assert_eq!(jobs.share_done(), Some(0.5));
    // Two jobs with different units (frames vs. thousandths) average
    // each job's own share rather than summing raw totals.
    let archive = jobs.start_work("Archive".into(), 1000, Kind::Archive, true);
    jobs.progress(archive, 0, "0%".into());
    assert_eq!(jobs.share_done(), Some(0.25));
    jobs.progress(export, 11, "11 of 12".into());
    let mut mixed = Jobs::default();
    let e = mixed.start("Export".into(), 12, export_of(12).1);
    mixed.progress(e, 11, "11 of 12".into());
    let a = mixed.start_work("Archive".into(), 1000, Kind::Archive, true);
    mixed.progress(a, 0, "0%".into());
    let expected = (11.0 / 12.0) / 2.0;
    assert!((mixed.share_done().unwrap() - expected).abs() < 1e-5);
}

/// The index's passes are rows on the window's list: a root's from
/// its start to its end, the open folder's from its first progress,
/// moving by files, and ending failed red with its error.
#[test]
fn the_index_passes_are_rows_on_the_list() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    let root = PathBuf::from("/frames/2026");
    index_root_begun(&mut st, &app, &root);
    assert_eq!(app.get_jobs().row_count(), 1);
    assert_eq!(app.get_jobs_running(), 1);
    let row = |i: usize| app.get_jobs().row_data(i).expect("a row");
    assert_eq!(row(0).name, "Index 2026");
    index_folder_progress(&mut st, &app, 3, 12);
    index_folder_progress(&mut st, &app, 6, 12);
    assert_eq!(app.get_jobs().row_count(), 2, "one row for the folder");
    let folder = (0..2).find(|&i| row(i).name == "Index the folder").unwrap();
    assert_eq!(
        super::folders_named(&[PathBuf::from("/frames/2026/Shoot")]),
        "Shoot"
    );
    assert_eq!(
        super::folders_named(&[PathBuf::from("/a/x"), PathBuf::from("/a/y")]),
        "2 folders"
    );
    assert_eq!(row(folder).progress, 0.5);
    index_root_done(&mut st, &app, &root, None);
    index_folder_done(&mut st, &app, Some("disk gone"));
    assert_eq!(app.get_jobs_running(), 0);
    assert!(app.get_jobs_failed());
    assert_eq!(row(folder).line, "Disk gone");
    // An end with nothing running is no row.
    index_folder_done(&mut st, &app, None);
    assert_eq!(app.get_jobs().row_count(), 2);
}

/// A root walked again fills its row's bar as the walk says how far it
/// has got, with no words; a first walk's row, told nothing, turns. A
/// walk with no row (a timer's) makes none.
#[test]
fn a_root_walked_again_fills_its_bar() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let (root, other) = (PathBuf::from("/frames/2026"), PathBuf::from("/frames/old"));
    index_root_begun(&mut state.borrow_mut(), &app, &root);
    let row = || app.get_jobs().row_data(0).expect("a row");
    assert_eq!(row().progress, -1.0);
    let tell = |root: &PathBuf, done| {
        crate::library::told(
            &app,
            crate::library::Told::RootProgress {
                root: root.clone(),
                done,
                total: 8,
            },
        )
    };
    tell(&root, 2);
    assert_eq!((row().progress, row().line.as_str()), (0.25, ""));
    assert_eq!(app.get_jobs_share(), 0.25);
    tell(&other, 4);
    assert_eq!(app.get_jobs().row_count(), 1);
    assert_eq!(row().progress, 0.25);
    index_root_done(&mut state.borrow_mut(), &app, &root, None);
    assert_eq!(row().progress, 1.0);
}

/// The ring is an export's own while one runs beside a root's walk, and
/// the walk's again after it.
#[test]
fn a_roots_walk_is_left_out_of_the_ring_beside_other_work() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    let root = PathBuf::from("/frames/2026");
    index_root_begun(&mut st, &app, &root);
    index_root_progress(&mut st, &app, &root, 1, 10);
    assert_eq!(app.get_jobs_share(), 0.1);
    // One that cannot say how far it is does not take the ring.
    let merge = st
        .work
        .jobs
        .start_work("Merge".into(), 0, Kind::Merge, false);
    st.work.jobs.show(&app);
    assert_eq!(app.get_jobs_share(), 0.1);
    st.work.jobs.take_off(merge);
    let (_, of) = export_of(4);
    let export = st.work.jobs.start("Export 4 frames".into(), 4, of);
    st.work.jobs.progress(export, 3, String::new());
    st.work.jobs.show(&app);
    assert_eq!(app.get_jobs_share(), 0.75);
    // The open folder's pass is short, and counts.
    index_folder_progress(&mut st, &app, 1, 4);
    assert_eq!(app.get_jobs_share(), 0.5);
    index_folder_done(&mut st, &app, None);
    st.work.jobs.finish(export, false, String::new());
    st.work.jobs.show(&app);
    assert_eq!(app.get_jobs_share(), 0.1);
}

/// The open folder's pass is named by the folder it is over, once the
/// window has said which.
#[test]
fn the_folder_pass_is_named_by_its_folder() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    st.views.index_of = folders_named(&[PathBuf::from("/frames/Shoot")]);
    index_folder_progress(&mut st, &app, 1, 4);
    assert_eq!(
        app.get_jobs().row_data(0).expect("a row").name,
        "Index Shoot"
    );
}

/// Root passes queued at launch run one at a time: the first is under
/// way and the rest wait. Dropping a skipped or removed root closes its
/// row and unblocks the queue, and a failed job stays until dismissed.
#[test]
fn dropped_passes_leave_the_queue_and_a_failure_is_dismissed() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let roots: Vec<PathBuf> = ["/p/a", "/p/b", "/p/c"].iter().map(PathBuf::from).collect();
    {
        let mut st = state.borrow_mut();
        for r in &roots {
            index_root_queued(&mut st, r);
        }
        st.work.jobs.show(&app);
    }
    let row = |i: usize| app.get_jobs().row_data(i).expect("a row");
    let waiting: Vec<bool> = (0..3).map(|i| row(i).waiting).collect();
    assert_eq!(
        waiting,
        [false, true, true],
        "the first runs, the rest wait"
    );
    assert_eq!(app.get_jobs_label(), "Indexing");
    assert_eq!(app.get_jobs_label_more(), "2 pending");
    // Dropping b (e.g. skipped or removed) removes its row while c still waits behind a.
    index_root_dropped(&mut state.borrow_mut(), &app, &roots[1], false);
    assert_eq!(app.get_jobs().row_count(), 2);
    assert_eq!(row(1).name, "Index c");
    assert!(row(1).waiting);
    // a fails: it stays, with its ×, and c runs now alongside the failure count.
    index_root_done(&mut state.borrow_mut(), &app, &roots[0], Some("disk gone"));
    let a = row(0).id;
    assert!(row(0).can_dismiss);
    assert!(!row(1).waiting, "c runs now");
    assert_eq!(app.get_jobs_label(), "Indexing");
    assert_eq!(app.get_jobs_label_more(), "1 failed");
    i_slint_backend_testing::mock_elapsed_time(LINGER * 2);
    state.borrow_mut().work.jobs.show(&app);
    assert_eq!(
        app.get_jobs().row_count(),
        2,
        "a failure does not go by itself"
    );
    app.invoke_job_dismissed(a);
    assert_eq!(app.get_jobs().row_count(), 1);
    assert_eq!(row(0).name, "Index c");
    // Index failure clears every remaining unfinished index row.
    index_all_dropped(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_jobs().row_count(), 0);
    assert!(!app.get_jobs_any());
}

/// Progress ticks update the existing VecModel in place rather than
/// replacing it.
#[test]
fn progress_ticks_update_the_jobs_model_in_place() {
    let app = crate::testing::window(0);
    let mut jobs = Jobs::default();
    let (_, of) = export_of(4);
    let id = jobs.start("Export 4 frames".into(), 4, of);
    jobs.show(&app);
    let first_model = app.get_jobs();
    jobs.progress(id, 2, "2 of 4".into());
    jobs.show(&app);
    let second_model = app.get_jobs();
    assert!(
        std::ptr::eq(
            first_model
                .as_any()
                .downcast_ref::<VecModel<JobRow>>()
                .unwrap(),
            second_model
                .as_any()
                .downcast_ref::<VecModel<JobRow>>()
                .unwrap(),
        ),
        "model instance kept across ticks"
    );
    assert_eq!(second_model.row_data(0).unwrap().progress, 0.5);
}

/// Merges queued together run one at a time: those behind the first
/// wait on the list and run in turn.
#[test]
fn merges_behind_the_one_in_hand_wait() {
    let app = crate::testing::window(0);
    let mut jobs = Jobs::default();
    let a = jobs.start_work("Merge a".into(), 0, Kind::Merge, false);
    jobs.start_work("Merge b".into(), 0, Kind::Merge, false);
    jobs.start_work("Merge c".into(), 0, Kind::Merge, false);
    jobs.show(&app);
    let row = |i| app.get_jobs().row_data(i).expect("a row");
    assert!(!row(0).waiting);
    assert!(row(1).waiting && row(2).waiting);
    assert_eq!(app.get_jobs_label_more(), "2 pending");
    jobs.finish(a, false, "merged".into());
    jobs.show(&app);
    assert!(!row(1).waiting, "the next merge runs");
    assert!(row(2).waiting);
}

/// A job done or stopped leaves the list by itself once it has been
/// seen ended for [`LINGER`]; a failed one stays; a running one is
/// untouched.
#[test]
fn finished_jobs_clear_themselves() {
    let mut jobs = Jobs::default();
    let done = jobs.start_work("done".into(), 1, Kind::Index, false);
    let failed = jobs.start_work("failed".into(), 1, Kind::Index, false);
    let running = jobs.start_work("running".into(), 1, Kind::Index, false);
    jobs.finish(done, false, "indexed".into());
    jobs.mark_failed(failed);
    jobs.finish(failed, false, "not indexed".into());
    let now = std::time::Instant::now();
    assert!(jobs.let_go(now).is_some(), "the done one waits a moment");
    assert!(jobs.get(done).is_some());
    assert!(
        jobs.let_go(now + LINGER).is_none(),
        "nothing done left to go"
    );
    assert!(jobs.get(done).is_none(), "gone");
    assert!(jobs.get(failed).is_some(), "the failure stays");
    assert!(jobs.get(running).is_some());
}

/// A finished job goes after its linger even when the state is borrowed
/// as the turn comes: the turn tries again a moment later rather than
/// leave the row up.
#[test]
fn a_done_job_goes_though_its_turn_finds_the_state_borrowed() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    let (_, of) = export_of(1);
    {
        let mut st = state.borrow_mut();
        let id = st.work.jobs.start("Export 1 frame".into(), 1, of);
        st.work.jobs.finish(id, false, "1 written".into());
        st.work.jobs.show(&app);
    }
    assert_eq!(app.get_jobs().row_count(), 1);
    // The window's own first turns taken, so only the linger's turn
    // finds the state held.
    crate::testing::settle(&app);
    // The linger is the wall clock's, which the mock time does not
    // move: the job ended long enough ago.
    for job in &mut state.borrow_mut().work.jobs.list {
        job.ended = job
            .ended
            .map(|t| t - LINGER - std::time::Duration::from_secs(1));
    }
    {
        let _held = state.borrow();
        i_slint_backend_testing::mock_elapsed_time(LINGER + std::time::Duration::from_millis(10));
        slint::platform::update_timers_and_animations();
    }
    assert_eq!(app.get_jobs().row_count(), 1, "borrowed: not yet");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(150));
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_jobs().row_count(), 0, "gone on the next try");
    assert!(!app.get_jobs_any(), "and the button with it");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// The words beside the ring: a failure first; else what the first
/// job running is doing, then quieter how many more run and how many
/// are pending; else how many are pending; nothing for none.
#[test]
fn the_ring_s_label_says_the_first_job_and_counts_the_rest() {
    let label = |lead: Option<&str>, running, pending, failed| {
        super::jobs_label(lead.map(str::to_string), running, pending, failed)
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(label(None, 0, 0, 0), pair("", ""));
    assert_eq!(label(Some("Exporting"), 1, 0, 0), pair("Exporting", ""));
    assert_eq!(label(Some("Exporting"), 2, 0, 0), pair("Exporting", "+1"));
    assert_eq!(
        label(Some("Exporting"), 1, 2, 0),
        pair("Exporting", "2 pending")
    );
    assert_eq!(
        label(Some("Indexing"), 3, 1, 0),
        pair("Indexing", "+2 · 1 pending")
    );
    assert_eq!(label(None, 0, 1, 0), pair("", "1 pending"));
    assert_eq!(label(None, 0, 0, 1), pair("1 failed", ""));
    assert_eq!(
        label(Some("Exporting"), 1, 1, 1),
        pair("Exporting", "1 pending · 1 failed")
    );
    assert_eq!(
        label(Some("Exporting"), 1, 0, 1),
        pair("Exporting", "1 failed")
    );
}

/// On the window: no jobs, no button; an export running says what it
/// is doing in the top bar before the ring, and a second job counts
/// quieter after it; the list opens under the bar.
#[test]
fn the_jobs_button_shows_only_with_jobs_and_says_the_first() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    st.work.jobs.show(&app);
    assert!(!app.get_jobs_any(), "no jobs, no button");
    assert_eq!(crate::testing::count_id(&app, "TopBar::jobs-button"), 0);
    assert_eq!(app.get_jobs_label(), "");
    let (_, of) = export_of(3);
    st.work
        .jobs
        .start("Export 3 frames to Documents".into(), 3, of);
    st.work.jobs.show(&app);
    assert!(app.get_jobs_any());
    assert_eq!(app.get_jobs_label(), "Exporting");
    assert_eq!(app.get_jobs_label_more(), "");
    index_root_begun(&mut st, &app, &PathBuf::from("/frames/2026"));
    assert_eq!(app.get_jobs_label(), "Exporting", "the first begun");
    assert_eq!(app.get_jobs_label_more(), "+1");
    drop(st);
    crate::testing::settle(&app);
    let (button_at, button_size) = crate::testing::by_id(&app, "TopBar::jobs-button");
    assert!(
        button_at.y + button_size.height <= app.get_top_h(),
        "in the top bar"
    );
    // The words come first and the ring last, so the ring stays put at
    // the bar's right as the words change.
    let (words_at, _) = crate::testing::by_id(&app, "JobsButton::jobs-words");
    let (ring_at, ring_size) = crate::testing::by_id(&app, "JobsButton::ring");
    assert!(words_at.x < ring_at.x, "the words before the ring");
    assert!(
        (button_at.x + button_size.width - (ring_at.x + ring_size.width)).abs() <= 8.0,
        "the ring at the button's right"
    );
    let words = crate::testing::all_by_id(&app, "TopBar::jobs-button")[0]
        .accessible_description()
        .map(|d| d.to_string());
    assert_eq!(words.as_deref(), Some("Exporting · +1"));
    crate::testing::click_id(&app, "TopBar::jobs-button");
    crate::testing::settle(&app);
    assert_eq!(
        crate::testing::count_id(&app, "TopBar::jobs-rows"),
        1,
        "the list is open"
    );
}

/// A failed job's reason is on the list whole: it wraps and its row
/// grows with it, a word too long for a line breaks inside the row, and
/// six lines are the most it takes. A short reason, and the line of a
/// job still running, keep their one line. Rows past the list's height
/// scroll to the last. At 100% and 200%.
#[test]
fn a_failed_jobs_reason_wraps_on_the_list() {
    use crate::testing::{all_by_id, bounds_of, by_id, settle};
    // A renderer's own measure of the words, which wraps them.
    crate::testing::drawing_backend();
    let app = crate::testing::window(0);
    let _language = crate::testing::in_language("");
    let short = "not merged: no room on the disk";
    let long = "not merged: Ridge_0001.dng and Ridge_0002.dng share no matches: \
                a panorama wants frames that overlap";
    let path = format!("not merged: /{}.dng", "a_path_with_no_spaces_".repeat(6));
    let endless = "the next frame did not go either; ".repeat(40);
    // The list with these jobs on it: a line each, and whether it failed.
    let put = |lines: &[(&str, bool)]| {
        let mut jobs = Jobs::default();
        for (line, failed) in lines {
            let id = jobs.start_work("Merge panorama".into(), 0, Kind::Merge, true);
            if *failed {
                jobs.mark_failed(id);
                jobs.finish(id, false, line.to_string());
            } else {
                jobs.progress(id, 0, line.to_string());
            }
        }
        jobs.show(&app);
        settle(&app);
        if crate::testing::count_id(&app, "TopBar::jobs-rows") == 0 {
            crate::testing::click_id(&app, "TopBar::jobs-button");
            settle(&app);
        }
    };
    let capture = |name: &str, scale: f32| {
        if let Some(dir) = std::env::var_os("GREYCARD_JOBS_CAPTURES") {
            let shot = app.window().take_snapshot().expect("a drawing backend");
            image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
                .unwrap()
                .save(PathBuf::from(dir).join(format!("{name}-{}.png", scale * 100.0)))
                .unwrap();
        }
    };
    for scale in [1.0, 2.0] {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        // The testing window takes a size as physical and logical both;
        // the snapshot's buffer is the physical, the layout the logical.
        app.window().set_size(slint::PhysicalSize::new(
            (1200.0 * scale) as u32,
            (700.0 * scale) as u32,
        ));
        app.window()
            .dispatch_event(slint::platform::WindowEvent::Resized {
                size: slint::LogicalSize::new(1200.0, 700.0),
            });
        put(&[("merging", false), (long, true), (&path, true)]);
        capture("wrapped", scale);
        // Forty frames that failed, more than the list is tall, one by a
        // long name: its × is in sight, and the words stay clear of it.
        let mut jobs = Jobs::default();
        let (_, of) = export_of(40);
        let id = jobs.start("Export 40 frames to Exports".into(), 40, of);
        let why = "writing Exports/IMG.jpg: no space left on the device";
        let mut failed: Vec<_> = (0..40)
            .map(|i| (format!("IMG_{i:04}.CR3"), why.to_string()))
            .collect();
        // A name longer than the row, with nowhere to break.
        failed[3].0 = format!("{}.CR3", "a_name_with_no_spaces_".repeat(11));
        jobs.keep_failures(id, &failed);
        jobs.finish(id, false, "exported 0 frames, 40 failed".into());
        jobs.show(&app);
        settle(&app);
        let words = bounds_of(&all_by_id(&app, "JobLine::failures-text")[0]);
        let cross = bounds_of(&all_by_id(&app, "JobLine::dismiss-button")[0]);
        let (at, pane) = by_id(&app, "TopBar::jobs-scroll");
        assert!(words.1.height > pane.height, "at {scale}: every line there");
        assert!(words.0.x + words.1.width <= cross.0.x, "at {scale}: clear");
        assert!(
            cross.0.y >= at.y && cross.0.y + cross.1.height <= at.y + pane.height,
            "at {scale}: the × {cross:?} in sight in {at:?} {pane:?}"
        );
        assert!(
            cross.0.x + cross.1.width <= at.x + pane.width,
            "at {scale}: the × {cross:?} inside {at:?} {pane:?}"
        );
        capture("failures", scale);
        // One job alone: its line's height and its row's.
        let lay = |line: &str, failed: bool| {
            put(&[(line, failed)]);
            let row = bounds_of(&all_by_id(&app, "TopBar::job-line")[0]);
            let words = bounds_of(&all_by_id(&app, "JobLine::line-text")[0]);
            let (at, pane) = by_id(&app, "TopBar::jobs-scroll");
            let button = app.global::<crate::Theme>().get_control_height();
            assert!(
                words.0.x + words.1.width <= row.0.x + row.1.width - button,
                "at {scale}: the words {words:?} clear of the button of {row:?}"
            );
            assert!(
                words.0.y + words.1.height < row.0.y + row.1.height,
                "at {scale}: the words {words:?} inside {row:?}"
            );
            assert!(
                row.0.y + row.1.height <= at.y + pane.height + 0.5,
                "at {scale}: the row {row:?} whole in the list {at:?} {pane:?}"
            );
            (words.1.height, row.1.height)
        };
        let (line, row) = lay(short, true);
        let lines = |h: f32| (h / line).round();
        assert_eq!(
            lay(long, false),
            (line, row),
            "at {scale}: a running job's line stays one"
        );
        for (what, words, least, most) in [
            ("a long reason", long, 2.0, 3.0),
            ("a path with no spaces", path.as_str(), 3.0, 5.0),
            ("a reason without end", endless.as_str(), 6.0, 6.0),
        ] {
            let (h, tall) = lay(words, true);
            assert!(
                (least..=most).contains(&lines(h)),
                "at {scale}: {what} takes {} lines ({h} of {line})",
                lines(h)
            );
            assert!(
                (tall - row - (h - line)).abs() <= 1.0,
                "at {scale}: {what}: the row grows by its lines, {row} to {tall}"
            );
        }
        // Four of the tallest pass the list's height: the wheel brings
        // the last one's foot in.
        put(&[(endless.as_str(), true); 4]);
        let (at, pane) = by_id(&app, "TopBar::jobs-scroll");
        let (_, rows) = by_id(&app, "TopBar::jobs-rows");
        assert!(rows.height > pane.height, "at {scale}: more than fits");
        for _ in 0..20 {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    // In the window: the list's parts are placed in
                    // the list, which is under the bar's right end.
                    position: slint::LogicalPosition::new(1000.0, app.get_top_h() + 60.0),
                    delta_x: 0.0,
                    delta_y: -120.0,
                });
            settle(&app);
        }
        capture("scrolled", scale);
        let (top, rows) = by_id(&app, "TopBar::jobs-rows");
        assert!(
            (top.y + rows.height - (at.y + pane.height)).abs() <= 1.0,
            "at {scale}: scrolled to the last row's foot: {top:?} {rows:?} in {at:?} {pane:?}"
        );
    }
}

/// The masks of frames not open are one row: it counts down as they
/// are made, grows by the frames queued since, waits while a frame is
/// open, and ends with the last.
#[test]
fn the_masks_of_other_frames_are_one_row_that_counts_them() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    let row = || app.get_jobs().row_data(0).expect("a row");
    // Nothing waiting and nothing running: no row.
    masks_waiting(&mut st, &app, 0, false);
    assert_eq!(app.get_jobs().row_count(), 0);
    masks_waiting(&mut st, &app, 3, false);
    assert_eq!(row().name, "Find masks on other frames");
    assert_eq!(row().line, "0 of 3 frames");
    masks_waiting(&mut st, &app, 2, false);
    assert_eq!(row().line, "1 of 3 frames");
    // Two more queued: the total grows, what is done stays.
    masks_waiting(&mut st, &app, 4, false);
    assert_eq!(row().line, "1 of 5 frames");
    assert_eq!(row().progress, 0.2);
    assert!(!row().waiting);
    // Held back by an open frame: the row waits, and says why.
    masks_waiting(&mut st, &app, 4, true);
    assert!(row().waiting);
    assert_eq!(row().line, "1 of 5 frames · waiting while a frame is open");
    // Still counted: the button counts every job not finished.
    assert_eq!(app.get_jobs_running(), 1);
    assert_eq!(app.get_jobs_label_more(), "1 pending");
    masks_waiting(&mut st, &app, 1, false);
    assert!(!row().waiting);
    assert_eq!(row().line, "4 of 5 frames");
    assert_eq!(app.get_jobs_running(), 1);
    assert_eq!(app.get_jobs().row_count(), 1, "one row throughout");
    // The last made: the row ends, done.
    masks_waiting(&mut st, &app, 0, false);
    assert_eq!(app.get_jobs_running(), 0);
    assert_eq!(row().progress, 1.0);
    assert!(!app.get_jobs_failed());
    assert!(st.work.jobs.running_of(Kind::Masks).is_none());
}

/// A row held back as its last frame is made ends all the same.
#[test]
fn a_held_masks_row_ends_with_its_last_frame() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let mut st = state.borrow_mut();
    masks_waiting(&mut st, &app, 1, true);
    assert_eq!(
        app.get_jobs().row_data(0).expect("a row").line,
        "0 of 1 frame · waiting while a frame is open"
    );
    masks_waiting(&mut st, &app, 0, false);
    let row = app.get_jobs().row_data(0).expect("a row");
    assert!(!row.waiting, "ended, not waiting");
    assert_eq!(app.get_jobs_running(), 0);
}

/// A root's first pass cannot say how far it is, and runs for hours on a
/// large library: its ring, its row on the open list, and the bar that
/// stands for the ring with the top bar put away move by one clock, ten
/// steps a second, not at every refresh of the screen. A pass that says
/// how far it is, or one that is over, draws nothing between its words.
#[test]
fn an_index_pass_draws_the_window_ten_times_a_second() {
    let mut screen = crate::testing::Screen::new();
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let root = PathBuf::from("/frames/2026");
    screen.drawn_over(3000);
    assert_eq!(screen.drawn_over(1000), 0, "nothing runs");
    let moves = |screen: &mut crate::testing::Screen, what: &str| {
        // The list's opening and the like drawn first.
        screen.drawn_over(2000);
        let before = screen.picture().to_vec();
        let drawn = screen.drawn_over(1000);
        assert!((9..=10).contains(&drawn), "{what}: drawn {drawn} times");
        assert!(before != screen.picture(), "{what}: it moves");
    };
    index_root_begun(&mut state.borrow_mut(), &app, &root);
    moves(&mut screen, "the ring");
    app.set_top_hidden(true);
    moves(&mut screen, "the bar in the ring's place");
    app.set_top_hidden(false);
    app.set_jobs_shown(true);
    moves(&mut screen, "the ring and the open list");
    index_root_progress(&mut state.borrow_mut(), &app, &root, 1, 10);
    screen.drawn_over(1000);
    assert_eq!(screen.drawn_over(1000), 0, "it says how far it is");
    assert!(!app.get_jobs_turning(), "and its clock is stopped");
    index_root_done(&mut state.borrow_mut(), &app, &root, None);
    screen.drawn_over(1000);
    assert_eq!(screen.drawn_over(1000), 0, "it is over");
}

/// What the window draws moving for the jobs, by its own bindings
/// (`top-bar.slint`, `app.slint`, `jobs.slint`).
fn moves_on_screen(app: &App) -> bool {
    let ring = app.get_jobs_running() > 0 && app.get_jobs_share() < 0.0;
    let bar = app
        .get_jobs()
        .iter()
        .any(|r| r.progress < 0.0 && r.phase == "running" && !r.waiting);
    ring || bar
}

/// Random sequences of what the producers do: the clock runs when, and
/// only when, the ring turns or a row's bar slides.
#[test]
fn the_clock_runs_when_and_only_when_something_turns() {
    let app = crate::testing::window(0);
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let kinds = [
        Kind::Import,
        Kind::Index,
        Kind::Lightroom,
        Kind::Merge,
        Kind::Match,
        Kind::Archive,
        Kind::Models,
        Kind::Film,
        Kind::Previews,
        Kind::Masks,
    ];
    let (mut frozen, mut idle) = (0, 0);
    let mut first = None;
    for _ in 0..400 {
        let mut jobs = Jobs::default();
        let mut ids: Vec<i32> = Vec::new();
        for _ in 0..60 {
            let pick = |ids: &[i32], r: u64| ids.get(r as usize % ids.len().max(1)).copied();
            let (op, r) = (rand(11), rand(1 << 30));
            let id = pick(&ids, r);
            let what = format!("{op}");
            match (op, id) {
                (0 | 1, _) | (_, None) => {
                    let kind = kinds[rand(10) as usize];
                    let total = [0, 0, 5][rand(3) as usize];
                    let id = if kind == Kind::Index {
                        let key = ["a", "b", "c", FOLDER_KEY][rand(4) as usize];
                        jobs.start_keyed(kind, key, "x".into(), total)
                    } else {
                        jobs.start_work("x".into(), total, kind, rand(2) == 0)
                    };
                    if rand(5) == 0 {
                        jobs.get_mut(id).unwrap().beside = true;
                    }
                    ids.push(id);
                }
                (2 | 3, Some(id)) => {
                    let total = [0, 7, 100][rand(3) as usize];
                    jobs.progress_of(id, rand(120) as usize, total, String::new());
                }
                (4, Some(id)) => jobs.progress(id, rand(9) as usize, String::new()),
                (5, Some(id)) => jobs.stopping(id),
                (6, Some(id)) => jobs.finish(id, rand(2) == 0, String::new()),
                (7, Some(id)) => {
                    jobs.mark_failed(id);
                    jobs.finish(id, false, "no".into());
                }
                (8, Some(id)) => jobs.take_off(id),
                (9, Some(id)) => jobs.hold(id, rand(2) == 0),
                (_, Some(id)) => jobs.dismiss(id),
            }
            jobs.show(&app);
            let (turns, moves) = (app.get_jobs_turning(), moves_on_screen(&app));
            if turns != moves {
                if moves {
                    frozen += 1
                } else {
                    idle += 1
                }
                first.get_or_insert_with(|| {
                    format!(
                        "op {what}: turning {turns}: {:?}",
                        jobs.list
                            .iter()
                            .map(|j| (j.id, j.phase, j.done, j.total, j.held))
                            .collect::<Vec<_>>()
                    )
                });
            }
        }
        // Everything ended, in any order.
        while let Some(id) = ids.pop() {
            jobs.finish(id, rand(2) == 0, String::new());
        }
        jobs.show(&app);
        assert!(!app.get_jobs_turning(), "all over");
        assert!(!moves_on_screen(&app));
    }
    assert_eq!((frozen, idle), (0, 0), "{first:?}");
}

/// With the ring out of sight nothing is drawn for it, and a card's
/// import, whose bar on the picture slides for as long as the card
/// takes, draws ten times a second as the jobs' do.
#[test]
fn a_hidden_ring_draws_nothing_and_an_import_ten_times_a_second() {
    let mut screen = crate::testing::Screen::new();
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let root = PathBuf::from("/frames/2026");
    index_root_begun(&mut state.borrow_mut(), &app, &root);
    let mut drawn = || {
        screen.drawn_over(3000);
        screen.drawn_over(1000)
    };
    assert!((9..=10).contains(&drawn()), "the ring in the top bar");
    app.set_lightbox(true);
    assert_eq!(drawn(), 0, "the lightbox has no ring");
    app.set_lightbox(false);
    index_root_done(&mut state.borrow_mut(), &app, &root, None);
    assert_eq!(drawn(), 0, "over");
    app.set_import_running(true);
    assert!((9..=10).contains(&drawn()), "a card's import");
}

/// The button's ring draws its arc in a language that writes a decimal
/// comma as it does in English: part of the way, and going round for a
/// job that cannot say how far it is.
#[test]
fn the_ring_draws_its_arc_in_a_language_with_a_decimal_comma() {
    let app = crate::testing::window(0);
    app.set_jobs_any(true);
    app.set_jobs_running(1);
    let arc = |share: f32| {
        app.set_jobs_share(share);
        crate::testing::settle(&app);
        let ring = crate::testing::all_by_id(&app, "JobsButton::ring");
        let paths = crate::testing::paths_in(&app, crate::testing::bounds_of(&ring[0]));
        assert_eq!(paths.len(), 2, "the track and the arc");
        paths[1].clone()
    };
    // Where the arc is `share` of the way round: the 20 px box, less
    // the stroke.
    let at = |share: f32| {
        let (sin, cos) = (share * std::f32::consts::TAU).sin_cos();
        (9.0 + 8.1 * sin, 9.0 - 8.1 * cos)
    };
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1) < 0.02;
    for tag in ["", "de"] {
        let _language = crate::testing::in_language(tag);
        for share in [0.0, 0.03, 0.3, 0.5, 0.8, 0.99, 0.999, 1.0] {
            let arc = arc(share);
            let (Some(&from), Some(&to)) = (arc.first(), arc.last()) else {
                panic!("{tag:?}, {share}: no arc");
            };
            assert!(near(from, at(0.0)), "{tag:?}, {share}: from {from:?}");
            let end = at(share.max(0.001));
            assert!(near(to, end), "{tag:?}, {share}: to {to:?}, not {end:?}");
            // The way it goes: onto the left half only past half way.
            let left = arc.iter().any(|p| p.0 < 8.0);
            assert_eq!(left, share > 0.5, "{tag:?}, {share}: {arc:?}");
        }
        assert!(arc(-1.0).len() > 1, "{tag:?}: going round");
    }
}
