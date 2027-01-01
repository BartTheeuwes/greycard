# §1118. An export's failures kept on the jobs list (2026-12-28)

A frame whose export fails leaves the queue (§213). Its reason was said
on the export card, and on the export's row of the jobs list (§883),
only when it was the one failure; two or more were counted, with "see
the log". So after a night's queue the window could say that five
frames had not gone and not which.

**Where it is read.** The jobs list already kept a failed export's row
until its × took it off. The row now also lists each frame that failed
and why, a line each, under the line that counts them. No new place,
and no new words: a line is the frame's name and the reason, as the
card says a lone failure. The row's own line gives the count alone
(`queue::finished_counts`), since the reasons are under it. The card,
the log, and the command line's export keep `queue::finished_line` as
it was.

Which frames to export again is the question the list answers, so it
runs to 500 of them, and ends in "…" past that; a reason is cut at 300
characters. The words are one text laid out whole, and an unplugged
folder fails every frame of a batch. The row's line still counts them
all, and the log names them all. The popover scrolls, and on such a row
the × sits by the name, so a long list does not hide it.

**When it goes.** At its ×, or when we quit. Another export starting,
ending, or failing leaves it, since each has a row of its own. It is
not written to disk: the log is the record across a restart. A queue's
run is a row a batch, so each batch's failures stand under where that
batch was to go.

**Stop.** Frames a Stop passed over are not failures and are not
listed. An export stopped after a frame had failed used to end
stopped, and its row went after three seconds with the failure. It now
ends failed and stays. Other kinds of work end as they did.

**The command line.** `greycard export` names each frame that failed on
stderr as it fails and exits 1, so nothing changes there.

Tests: `failures_are_kept_by_job_until_dismissed` and
`a_rows_failures_are_bounded` in `jobs/tests.rs`;
`the_jobs_list_keeps_which_frames_failed_and_why` and
`a_stopped_export_keeps_only_what_failed_before_the_stop` in
`deliver/tests.rs`, the first on the open list;
`a_failed_frame_does_not_stop_the_queue` in `export_queue/tests.rs`.
