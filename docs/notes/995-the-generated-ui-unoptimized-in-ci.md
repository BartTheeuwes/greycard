# §995. The generated UI unoptimized in CI

Issue 359, after a pull request's tests were chosen from its diff.

With fewer tests to run, a pull request's CI run is mostly the Mac
leg's build, and that build is mostly greycard-slint. Any change to a
`.slint` file or a catalog misses sccache and compiles the crate again,
and greycard-ui waits on it. In one pull request's run it took 34.5
minutes on the Mac, 24.3 on Windows, and 10.3 on Linux.

CI raises the workspace's own crates to opt-level 1 for the tests'
sake. greycard-slint now stays at 0, by a line in its own profile in
`Cargo.toml`, which outranks CI's `CARGO_PROFILE_DEV_OPT_LEVEL`. A
build at a desk had it at 0 already, and a release build uses another
profile, so only CI changes.

## Measured

On GitHub's runners, 2026-12-20, with everything else already built:
greycard-slint compiled again with the test binaries that need it, then
greycard-ui's tests. Minutes, one run each; the tests at opt-level 1
and 0 were timed twice, and both are given.

| | Mac, at 1 | Mac, at 0 | Linux, at 1 | Linux, at 0 |
|---|---|---|---|---|
| greycard-slint | 20.3 | 11.3 | 6.8 | 3.5 |
| The whole build step | 24.1 | 14.7 | 9.4 | 6.2 |
| greycard-ui's tests | 4.9, 5.5 | 6.9, 8.0 | 3.6, 3.7 | 5.5, 5.5 |

A pull request that changes the window saves about 7 minutes on the
Mac and 1 to 2 on Linux. A run that finds greycard-slint in the cache
saves nothing and pays the 2 minutes of slower tests. Of 56 pull
request runs after the tests were first chosen from the diff, 46
reached greycard-slint or ran everything. Windows was not timed.

## The Mac's memory

The Mac runner has 7 GB, where Linux has 16. Sampled every ten seconds,
it was down to about 30 MB free and swapping in every build, at either
level, and Linux kept 2 GB available. Built beside the rest of the
workspace, greycard-slint at 1 took 25 and 31 minutes on the Mac
against 20 with little else compiling. So memory is still the limit
there. Fewer compiles at once on the Mac might help, and has not been
tried.
