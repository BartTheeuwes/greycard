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
