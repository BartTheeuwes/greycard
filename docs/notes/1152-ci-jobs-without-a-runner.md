# §1152. CI jobs without a runner, started again (2026-12-30)

Issue 1201.

GitHub does not always have a Mac to give. When no runner takes a job
it gives up, after fifteen minutes, and the job ends as cancelled. The
check then blocks the pull request until someone notices and presses
re-run.

From December 20 to 29, 2026 the Mac test job asked for a runner 470
times and got none 150 times, on 114 of 400 runs. The first was on
December 22. Linux and Windows had none. In 146 of the 150, fewer than
five of our Mac test jobs were running, so this is not the account's
limit of five. Of the runs that got a Mac in the end, half waited
3.8 hours or more from first asking, most of it probably for a person.

## What it does

`rerun-dropped.yml` looks through the last day's CI runs every twenty
minutes and starts again each job that never had a runner. It knows
one by three things together: cancelled, no runner's name, and
GitHub's annotation that the job "was not acquired by Runner". A run
stopped by a newer push has the first two and not the third.

Only the dropped job runs again, not the legs that passed.

## What it leaves alone

- **An older run.** `ci.yml` keeps one run a branch or pull request and
  stops the one before, so starting an old run again would stop the
  newer. A push in the second between that look and the start could still
  slip through; pressing re-run on the newer run mends it.
- **A pull request that is closed, merged, or at a newer commit,** and
  a deleted branch. A branch may be ahead of its newest run, since a
  push of docs alone starts none; that run is still started.
- **A run in which another job failed.** It needs a push or a look
  either way, and Macs are what is short.
- **A run at its sixth attempt.** By then GitHub has had some hours.

## What it does not do

It finds no Mac that GitHub does not have. A run can only be started
again once all its jobs have ended, so a dropped Mac job still waits
for Windows, about 45 minutes. What it takes out is the wait for a
person.

## Why on a schedule

A `workflow_run` trigger would act the moment a run ends. But the runs
it starts are started with the workflow's own token, and GitHub holds
back some events caused by that token, so a second drop might go
unseen. Looking on a schedule does not depend on that, and spaces the
attempts out. GitHub may run a schedule late when it is busy.
