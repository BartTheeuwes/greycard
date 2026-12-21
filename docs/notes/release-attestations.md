# Release attestations (2026-12-20)

`SHA256SUMS` (§657) sits on the release beside the files it covers. It
finds a broken download, but whoever could replace a file there could
replace the sums with it. The Mac app is also signed and notarized; the
Linux packages have nothing else to check.

**What is added.** The release job runs `actions/attest` over
`SHA256SUMS` before it publishes. The action has Sigstore sign a
statement naming each file's hash, the repository, the workflow, the
tag, and the commit, with a certificate issued to that run and good for
minutes, so there is no key of ours to keep or leak. GitHub stores the
statement and `gh attestation verify` checks a file against it. The
user guide has the command. It names `release.yml` as the signer, so a
statement from some other workflow here would not pass.

**One list of files.** The subjects are read from `SHA256SUMS`, not from
a third copy of the upload's globs. `SHA256SUMS` itself is not a
subject: the statement already holds the hashes it lists.

**Before the release.** A failed attestation stops the job with nothing
published, and the job can be run again. The other order could leave a
release out with no attestation. The cost is that Sigstore or GitHub's
attestation service being down holds a release up.

**Permissions.** The job gains `id-token: write` and
`attestations: write`. The build jobs do not, so a dependency's build
script cannot sign a statement. `artifact-metadata: write`, which the
action's README also lists, is for a container registry's storage
records, and we push to none. `actions/attest` is used directly:
`actions/attest-build-provenance` is now a wrapper around it.

**What it does not say.** It says where a file was built and from what
commit, not that the build was clean. The statement is signed in the
release job over the packages the build jobs handed it, so a dependency
that tampered with a build would be attested like any other.

**Unproven until a release runs.** The workflow runs on a `v*` tag
alone. Releases up to 0.14.1 have no attestation and cannot be given one
that means the same.
