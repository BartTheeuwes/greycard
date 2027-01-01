# Contributing

Thanks for considering contributing! Contributions are welcomed and
appreciated. Even simple bug reports and feature requests help shape
the editor and improve it.

## Start here

Read `docs/architecture.md` first: the crates, what each may depend
on, and the develop stage by stage. The why behind every decision is
in `docs/notes.md`, one numbered section a decision. Building is in
`docs/building.md`.

New to the project? Issues labeled [good first
issue](https://github.com/jessolmstead/greycard/labels/good%20first%20issue)
are small, wanted, and need no camera files or special hardware.
Issues labeled [help
wanted](https://github.com/jessolmstead/greycard/labels/help%20wanted)
are larger and need an owner. Each one says where to start and what
done looks like.

Comment on an issue before you begin and I'll assign it to you, so
two people don't do the same one. An issue with an assignee is taken;
so is anything with an open pull request. If a claim goes quiet for
two weeks I'll free it up, so say so if you need longer, and if you
can't get to it after all, just say so.

## Talk before you build

A fix needs no ceremony: open the pull request. A feature or a
change of behavior starts as an issue or a discussion, so we can
shape how it fits before the work is done, and no two people build
the same thing. The roadmap (`docs/roadmap.md`) says what is planned
and what each item waits on; `docs/backlog.md` holds what was asked
for and not yet decided, and an item there is not a yes.

## The rules of the code

- `cargo test -p <crate>` for each affected crate, `cargo clippy
  --all-targets`, and `cargo fmt`, all clean. Affected means the crates
  you changed and the ones that depend on what you changed in them. CI
  runs the tests a pull request reaches (`tools/affected`) and the
  whole suite on master, so run it yourself only when the change
  reaches most of the workspace. The GPU tests also run on a software
  Vulkan driver such as Mesa's lavapipe, which finds what two vendors
  hide.
- Every pipeline op has a CPU reference with a test. A GPU
  implementation is checked against it, never the other way.
- `greycard-core` never depends on a UI toolkit, a display rendering
  (the curve or look that turns its linear output into a picture), or
  the edit schema. Decoding is rawler's: a camera fix is written
  against upstream and sent there; our fork pin only carries it until
  a release does.
- Nothing binary in the repo: no raws or slices of them, no JPEGs,
  no models. Fixtures are scrubbed heads: a raw's first kilobytes, cut
  at a stated byte count, with the preview and the serial numbers
  zeroed. A sample for a new body goes to raw.pixls.us, with the link
  in the issue.
- The window's words follow `docs/ui-words.md`: run
  `python3 scripts/ui-words-check.py` before the pull request, and CI
  runs it too. A new term is raised in the pull request, not invented
  quietly. A change to the words leaves `translations/` alone; I
  refresh the catalogs at the merge. Diagnostics go to the log, and log lines are free.
- American spelling ("grey" excepted), and the Oxford comma.

## A pull request

One fix or one feature a pull request: two fixes are two, so one can
merge while the other is discussed.

It lands as one commit, the code and its notes section together: I
squash the branch at the merge. So the branch needs no tidying, and
its commits can show the work as it went. I write the final message
from the pull request's title and description, and drop the working
lines. Keep the title short and imperative, and say why in the
description.

After a review, add new commits on top, with no squashing or
rewording, so I can read only what changed. Keep up with master by
merging it in, not by rebasing: I sometimes add a commit to a
contributor's branch, and a rebase can lose it. Leave GitHub's "Allow
edits from maintainers" on, so that I can.

A fix brings a test that fails without it, and says how the bug is
reached: the steps, or the input. A change nothing can reach today
(a guard, a tidy) says so, and why it is worth carrying. For anything
on the GPU, say which card and backend it ran on; I run it on mine
before it merges.

UI changes need before and after screenshots. Add a short video when
the change is about motion or timing. Upload them to the pull
request. Do not commit them.

The note goes in as `docs/notes/<slug>.md`, with no number in its
name or its title. The changelog lines for a tester go in the pull
request's description. Leave `docs/notes.md`, `docs/changelog.md`,
`docs/roadmap.md`, and `docs/backlog.md` alone: every open pull
request would edit the same lines of them, and two would pick the
same next number. At the
merge I number the note, add its index line, place the changelog
lines under the version, and take the roadmap line off.

A setting that an older build would drop, or would show as another
picture, needs a level in `crates/greycard-edit/src/levels.rs`. Take
the one after `KNOWN`, as a placeholder: other open pull requests may
hold the same one, and I settle it at the merge. Try your build on
copies. Once another setting has that number, greycard drops yours
when it saves.

## License and origin

Everything is GPL-3.0-or-later, so RawTherapee and darktable
algorithms can be ported. Ported code says in its file header where it
came from and who wrote it. Your contribution comes in under the same
license, with no agreement to sign. Sign each commit off
(`git commit -s`), which adds a `Signed-off-by` line: the
[Developer Certificate of Origin](https://developercertificate.org),
your word that the code is yours to give.

Write with any tool you like. You answer for every line, and the
three checks above and the reference tests decide.

## Reporting

A bug: the version, the log, and what you did. A camera: the sample's
link. A security problem: email <jess@jessolmstead.com> rather than
opening an issue.

## Conduct

Be civil and specific: criticize the picture or the code, never the
person. Testers' photographs and names stay theirs; nothing from an
issue is reposted elsewhere. Harassment, slurs, and personal attacks
are out, in issues, discussions, and commits alike. The maintainer
decides, from a deleted comment to a block. Reports go to the address
above.
