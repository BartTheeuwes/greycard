# §977. The pinned Actions moved off Node.js 20 (2026-12-19)

GitHub deprecated Node.js 20 for Actions and runs Node 20 Actions on
Node 24 with a warning on every run, for as long as it keeps forcing
them. Five of our pins were Node 20 Actions, and each one's Node 24
release is a new major, which `.github/dependabot.yml` leaves to us on
purpose. They move by hand, to the commit each tag names, with the tag
in the comment as before:

| Action | from | to |
|---|---|---|
| `actions/checkout` | v4.4.0 | v7.0.1 |
| `actions/cache` (and its `restore`, `save`) | v4.3.0 | v6.1.0 |
| `actions/upload-artifact` | v4.6.2 | v7.0.2 |
| `actions/download-artifact` | v4.3.0 | v8.0.2 |
| `softprops/action-gh-release` | v2.6.2 | v3.0.6 |

Every `uses:` line in `.github` was read, not only the ones the
warnings named; each other remote Action's `action.yml` at its pinned
commit already says `node24` (`Swatinem/rust-cache`,
`mozilla-actions/sccache-action`, the SignPath Action) or `composite`
(`dtolnay/rust-toolchain`, `taiki-e/install-action`).

What each major's release notes break, and why none reaches us:

- **checkout v6** keeps persisted credentials in a separate file
  rather than in `.git/config`. Git in the job still finds them, and
  no job runs git inside a container. From **v6.0.2** a tag push
  fetches the tag itself and fails if it no longer names the commit
  the run started on (actions/checkout#2356), where v4 fetched the
  commit and made a lightweight tag on it. So re-running a release
  after its tag was moved or deleted now stops at checkout instead of
  building the old commit, which is what we want. The version stamp
  is unaffected: the release build sets `GREYCARD_RELEASE=1`, which
  makes it a release without asking `git describe`, and the describe
  would name the same tag either way. The guard against
  checking out a fork's head on `pull_request_target` and
  `workflow_run` is not new to this bump: v4.4.0 already carried it
  as a backport (actions/checkout#2502), and no workflow has those
  triggers.
- **cache v5 and v6** change the runtime and the module format, and
  v6.1.0 copes with a read-only cache token. The cache version a key
  is stored under is unchanged, so caches saved by v4 still restore:
  this change's own run restored one.
- **upload-artifact v7** adds unzipped single-file uploads behind a
  new `archive` input that defaults to the old behavior. The inputs
  we pass (`name`, `path`, `if-no-files-found`, `retention-days`,
  `overwrite`) are unchanged.
- **download-artifact v5** changes where a single artifact downloaded
  by ID lands; the release job downloads by `pattern` with
  `merge-multiple`, which is unchanged. **v8** fails the step on a
  digest mismatch instead of warning, the behavior we want, and
  skips unzipping what was uploaded unzipped, which we never do. The
  pair moves together, as the Dependabot comment asks.
- **action-gh-release v3.0.0** changes only the runtime, and its
  inputs and their defaults are the same as v2.6.2's. The 3.0.x
  patches up to v3.0.6 change behavior we do not use: reusing a
  draft for a prerelease, skipping an update whose metadata did not
  change, dropping a file two globs both match (ours do not
  overlap), and replacing generated notes on a re-run (we pass
  `body_path`). v3.1.0 came out the same day as this change and adds
  stricter asset checks; it stays inside the major, so Dependabot
  will offer it once it has had some use.

All of them need runner 2.327.1 or later, which GitHub-hosted runners
have; we use no self-hosted runner.

The release, packaging and fuzz workflows run only on a tag, a
schedule or by hand, so their new pins are first exercised there. The
widest untried path is SignPath fetching an artifact that
upload-artifact v7 made, by `github-artifact-id`: it is still a zip,
but SignPath reads it on its side. Running `windows-package.yml` by
hand before the next tag tries it.
