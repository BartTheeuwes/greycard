# §976. The comment guard

On #756 a throwaway account answered a camera report with a "ClickFix"
lure: a believable cause for the bug, then Win+X, PowerShell, and a
line to paste that fetched a script from an address put together with
`-f`, so the domain never appeared whole, and ran it. GitHub hid it
later; every watcher had been emailed it by then. The same lure came
back on #760, where the reporter ran it, and an earlier issue, since
deleted, had it with the address glued together with `+`. The issue
forms warn against such commands, but a reply comes after the form.
#766 is the wider plan; this is its first part, the fetch-and-run
shape these lures share.

## What it reads

`.github/workflows/comment-guard.yml` runs on every new or edited
comment on an issue, a pull request, or a discussion, on a pull
request's review and its line comments, and on the opening post of a
new issue or discussion. `scripts/comment-guard.py` reads the text from
the event's own file (`GITHUB_EVENT_PATH`). It never goes through
`${{ }}` into a script, where it would run as the shell's, nor through
an environment variable, which Linux caps at 128 KiB a string: a
comment padded with 65,000 characters of three bytes each would pass
that, and the step would fail to start with the lure still up.

It reads everyone, contributors included: one merged pull request
makes an account a `CONTRIBUTOR`, and lures come from hijacked accounts
too. An owner, member, or collaborator is matched but only logged. The
likeliest match from one of them is a warning that quotes a lure, and
an attacker holding such an account could change the workflow anyway.
An association missing from the event is read as a stranger's.

## What it matches

The rules are `scripts/comment-guard-rules.txt`, a regular expression a
line, each a whole lure rather than a word:

- a web fetch piped into `iex` or `Invoke-Expression`;
- `iex` called on a fetch;
- a fetch kept in a variable, then that variable run with `iex`;
- a script block made from a fetch (`[scriptblock]::Create`,
  `InvokeScript`);
- a fetch whose address is put together with `-f`.

`curl` and `wget` count as fetches: in Windows PowerShell 5.1 they are
aliases of `Invoke-WebRequest`. Each rule is tried on the text as
written, HTML comments included, and as the page shows it, tags taken
out and entities such as `&#124;` turned back into characters, since
that is what a reader copies. Both have PowerShell's block comments
taken out, a backtick ending a line joined to the next, and backticks
and carets dropped. The longest a 64 KiB body of the worst shapes took
was under a second.

A comment naming `iex` or `irm`, a pasted `Get-ChildItem`, the CLI,
`cargo`, and the rustup and Windows setup lines of `building.md` all
pass. The installers that pipe a fetch into `iex` (Scoop, Chocolatey,
uv, deno, bun) match, as does a bystander quoting a lure to warn
others; whether to allow such hosts is a question on #766.

`--self-test`, run in CI, holds the lures (#756's, #760's, the `+`
one, and the shapes a review of this found the first rules missed),
the honest comments, what each event leads to, and a run of the rules
over every Markdown file the repo tracks, which must match nothing. A
doc that quotes a lure whole will fail it; quote one broken
(`i e x`) instead.

## What it does

| what matched | from anyone else | from an owner, member, or collaborator |
|---|---|---|
| a comment or a review | minimized as spam; its issue or pull request labeled | logged |
| a new or edited issue | labeled (an issue cannot be minimized) | logged |
| a new or edited discussion | logged | logged |

The label is `suspected-malware-comment`. Minimizing is undone from
the comment's menu. Nothing is deleted and no one is blocked; that
stays with the maintainer. The rule and the link go in the run's
summary.

Until the repository variable `COMMENT_GUARD_DRY_RUN` is set to
`false`, a match is only written to the summary, so what it would do
can be seen first.

## Not done

- For a pull request's reviews and review comments, GitHub runs the
  pull request's own copy of the workflow. From a fork that copy gets
  a read-only token, so a lure there is matched but not hidden; the
  run fails, and the failure is the notice.
- GitHub's notification email goes out when the comment is posted;
  hiding it later does not recall that.
- A restored comment its author edits is matched again, and hidden
  again if it still matches.
- Encoded commands, `mshta`, links to file hosts, "paste this into
  Win+R", a lure split over two comments, and reworded ones wait on
  #766, as does a follow-up comment telling watchers.
