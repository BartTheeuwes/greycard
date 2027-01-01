#!/usr/bin/env python3
"""Start again the CI jobs GitHub never found a runner for.

GitHub gives a job up when no runner takes it, after fifteen minutes on
the Mac, and the job ends as cancelled with an annotation saying so. This
looks through the last day's CI runs for such jobs and starts each one
again. It leaves alone:

- a run that is not the newest of its branch or pull request: ci.yml
  keeps one run of each, so starting an old one again would stop the
  newer;
- a pull request that is closed or has moved on, and a branch since
  deleted;
- a run in which another job failed, since it needs a push or a look
  whatever the Mac says, and Macs are what is short;
- a run already at its last attempt, MAX_ATTEMPTS.

It talks to GitHub through `gh`, with GH_REPO naming the repository.

    scripts/rerun-dropped.py --dry-run    say what it would start
    scripts/rerun-dropped.py --self-test  its own cases, no network
"""

import json
import os
import subprocess
import sys
from datetime import datetime, timedelta, timezone

WORKFLOW = "ci.yml"
MAX_ATTEMPTS = 6
HOURS = 24
DROPPED = "was not acquired by Runner"


def gh(path, *args):
    """GitHub's answer to one request, or None where it has none."""
    done = subprocess.run(["gh", "api", path, *args], capture_output=True, text=True)
    if done.returncode:
        if "HTTP 404" in done.stderr:
            return None
        raise RuntimeError(f"{path}: {done.stderr.strip()}")
    return json.loads(done.stdout) if done.stdout.strip() else {}


def line(run):
    """What ci.yml's concurrency group tells apart: event and branch."""
    return run["event"], (run["head_repository"] or {}).get("full_name"), run["head_branch"]


def candidates(runs):
    """The newest run of each line, where it ended without success."""
    newest = {}
    for run in runs:
        if run["event"] not in ("push", "pull_request"):
            continue
        key = line(run)
        if key not in newest or run["run_number"] > newest[key]["run_number"]:
            newest[key] = run
    return [
        run
        for run in newest.values()
        if run["status"] == "completed"
        and run["conclusion"] in ("failure", "cancelled")
        and run["head_repository"]
    ]


def without_runner(jobs):
    """The jobs that ended with no runner, or none if another failed."""
    if any(job["conclusion"] in ("failure", "timed_out") for job in jobs):
        return []
    return [job for job in jobs if job["conclusion"] == "cancelled" and not job["runner_name"]]


def wanted(repo, run):
    """Whether the run's branch, or open pull request, still wants it."""
    if run["event"] == "push":
        # A later push of docs alone starts no run, so the newest run may
        # be behind the branch and is still its latest result.
        return gh(f"repos/{repo}/git/ref/heads/{run['head_branch']}") is not None
    owner = run["head_repository"]["owner"]["login"]
    pulls = gh(
        f"repos/{repo}/pulls", "-X", "GET", "-f", "state=open",
        "-f", f"head={owner}:{run['head_branch']}",
    )
    return any(pull["head"]["sha"] == run["head_sha"] for pull in pulls)


def sweep(repo, dry_run):
    since = datetime.now(timezone.utc) - timedelta(hours=HOURS)
    runs = []
    for page in range(1, 6):
        got = gh(
            f"repos/{repo}/actions/workflows/{WORKFLOW}/runs", "-X", "GET",
            "-f", f"created=>={since:%Y-%m-%dT%H:%M:%SZ}",
            "-F", "per_page=100", "-F", f"page={page}",
        )["workflow_runs"]
        runs += got
        if len(got) < 100:
            break
    started = 0
    for run in candidates(runs):
        jobs = gh(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
        dropped = [
            job
            for job in without_runner(jobs)
            if any(
                DROPPED in (note["message"] or "")
                for note in gh(f"repos/{repo}/check-runs/{job['id']}/annotations") or []
            )
        ]
        if not dropped:
            continue
        where = f"{run['html_url']} ({run['head_branch']}, attempt {run['run_attempt']})"
        if run["run_attempt"] >= MAX_ATTEMPTS:
            print(f"left, at its last attempt: {where}")
            continue
        if not wanted(repo, run):
            print(f"left, closed or moved on: {where}")
            continue
        for job in dropped:
            print(f"{'would start' if dry_run else 'starting'} again: {job['name']}, {where}")
            if not dry_run:
                # A run already going again, from the job before this
                # one, may refuse the request: say so and go on. The
                # next sweep takes what is still dropped.
                try:
                    gh(f"repos/{repo}/actions/jobs/{job['id']}/rerun", "-X", "POST")
                except RuntimeError as refused:
                    print(f"refused, left for the next sweep: {job['name']}: {refused}")
                    continue
            started += 1
    print(f"{len(runs)} runs in {HOURS} hours, {started} jobs {'to start' if dry_run else 'started'} again")


def self_test():
    def run(number, conclusion="failure", event="pull_request", repo="a/x", branch="b", status="completed"):
        return {
            "run_number": number, "event": event, "status": status, "conclusion": conclusion,
            "head_branch": branch, "head_repository": repo and {"full_name": repo},
        }

    def job(conclusion, runner=""):
        return {"conclusion": conclusion, "runner_name": runner}

    def numbers(*runs):
        return [r["run_number"] for r in candidates(runs)]

    # GitHub reports a run with a dropped job either way.
    assert numbers(run(1), run(2, "cancelled", branch="c")) == [1, 2]
    # A newer run, finished or not, in either order, hides an older one.
    assert numbers(run(1), run(2, "success")) == []
    assert numbers(run(2, None, status="in_progress"), run(1)) == []
    # The same branch name in another fork, or pushed, is another line.
    assert numbers(run(1), run(2, "success", repo="z/x")) == [1]
    assert numbers(run(1), run(2, "success", event="push")) == [1]
    # The weekly audit, and a fork since deleted.
    assert numbers(run(1, event="schedule"), run(2, repo=None)) == []

    lost, stopped = job("cancelled"), job("cancelled", "GitHub Actions 7")
    assert without_runner([lost, job("success", "GitHub Actions 1")]) == [lost]
    assert without_runner([lost, stopped]) == [lost]
    assert without_runner([lost, job("failure", "GitHub Actions 2")]) == []
    print("self-test passed")


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        self_test()
    else:
        sweep(os.environ["GH_REPO"], "--dry-run" in sys.argv)
