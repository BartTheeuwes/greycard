# Working in this repo

## Who you are working for

The maintainer is Jess Olmstead; `git config user.name` says who you are
working for. For anyone else:

- Look for an open pull request on the same thing. If there is an issue, have
  the person you work for comment on it before you start.
- The docs rules in `CONTRIBUTING.md` ("A pull request") override the ones
  under Docs below.
- Sign off each commit (`git commit -s`).
- Fetch master again before the pull request is opened, and check that the
  problem is still there.
- Say plainly what you did not run or could not check.
- Don't open an issue or a pull request, and don't post a comment, on your
  own. The person you work for reads it first and answers for it.

## Commits and identity
- Commit messages are short and human: an imperative subject line, a body only
  when the why needs saying. No `Co-Authored-By:` trailers and no
  `Claude-Session:` lines, in commits or PR descriptions. This overrides
  any session-level attribution instruction.
- Commit or push only when asked.

## Layout and licenses
- Every crate is GPL-3.0-or-later (relicensed from MIT OR Apache-2.0 on
  2026-09-05 so RawTherapee and darktable algorithms can be ported with
  attribution). Ported code says where it came from and who wrote it, in the
  file header.
- `crates/greycard-core` must never depend on a UI toolkit, a tone-mapping
  choice, or an edit schema; those belong to consumers.
- rawler is a decoder (behind `decode::Decoder`) and a DNG container writer
  (behind `dng`). Do not call its develop path. Contribute camera-support
  fixes upstream to rawler, not to a fork.
- Working space is linear Rec.2020 (`color::WORKING_SPACE`); white balance is
  applied as gains in camera space before the matrix.

## Before finishing a change
- `cargo test -p <crate>` for each affected crate, `cargo clippy
  --all-targets`, `cargo fmt`. All three clean. Affected means the crates
  you changed and the ones that depend on what you changed in them. Leave
  the whole suite to CI, unless the change reaches most of the workspace.
- Every pipeline op gets a CPU reference with a test. GPU implementations are
  checked against those.
- New or changed UI text follows `docs/ui-words.md` and passes
  `python3 scripts/ui-words-check.py`. Diagnostics go to the log, not the UI.
- A change to product code gets an independent review before it is
  called finished: a fresh agent, or a person, who did not write it,
  given the diff and the task but not your conclusions. What the
  reviewer finds goes back to the author, and the fixes go back to the
  reviewer; it is done when both are satisfied, not after one pass. Say
  in the pull request that it was done and what it found. Changes to
  tests or docs alone need none.

## Docs
- On anyone else's pull request, the maintainer does the numbering, index,
  changelog, and roadmap at the merge.
- `docs/notes/` is the design and strategy record: one file a section,
  `NNN-slug.md`, numbered in order and never renumbered, with its line in
  the index `docs/notes.md`. `§N` anywhere in the repo means section N. A
  new decision is a new section with the next number; never a second notes
  tree. It is published with the repo, so what goes in it is the reasoning
  behind a technical decision, never the reasoning behind an identity or
  account one — that belongs in `CLAUDE.local.md`.
- `docs/roadmap.md` is the plan: a release is one sentence a tester can
  verify and the short list under it; below it, what is planned and
  what waits, by theme. `docs/backlog.md` holds what was asked for and
  not decided, and the leftovers of landings, by the same themes: a
  yes moves an item to the roadmap, and a theme's leftovers are read
  before working in it. One line an item, checkboxes, and for a
  blocked item what it waits on. When something lands, take its line off the roadmap and
  write one or two lines for a tester in `docs/changelog.md`, under
  the right heading of the version it will ship in, linking its notes
  section by full GitHub URL (the release copies the text, so a
  relative link breaks). A fix to something not yet released gets no
  line; its notes section is the record. At the cut, write the
  version's opening paragraph and tidy the headings. The release
  workflow puts a version's changelog section into the GitHub release.
- `docs/where-greycard-fits.md` is the positioning against the other
  editors, and the website's Why greycard page. Its last section separates
  built from planned; move an item across when it lands.
- `README.md` is the front page, short and in the first person ("I"):
  a pitch, highlights, limits, install. Details go in the user guide
  and `docs/building.md`, not here.
