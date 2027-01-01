# Checks before a release

The gates and CI run on Linux, and CI's Mac and Windows runners have
no real graphics card. These are the checks that only a real Mac and a
real Windows machine can make, run on the commit about to be tagged.
Fifteen minutes a machine, most of it waiting.

## On each machine

In a checkout of the repository, on the commit to be tagged, the tip
of the release's branch (`release-0.15` for 0.15.0):

```
git fetch origin && git checkout origin/release-0.15
```

### 1. The GPU against the CPU

Every GPU op and the window's shader are tested against their CPU
reference. With `GREYCARD_REQUIRE_GPU=1` a test that finds no card
fails instead of passing empty.

On a Mac (Metal):

```
GREYCARD_REQUIRE_GPU=1 cargo test -p greycard-gpu -p greycard-viewport
```

On Windows, once on each backend (PowerShell):

```
$env:GREYCARD_REQUIRE_GPU=1; $env:WGPU_BACKEND="dx12"; cargo test -p greycard-gpu -p greycard-viewport
$env:WGPU_BACKEND="vulkan"; cargo test -p greycard-gpu -p greycard-viewport
```

Every line must end `test result: ok`. A failure is a release blocker
until it is understood: copy the failing test's output into an issue.

### 2. The app, by hand

Start it with `cargo run --release -p greycard-ui` and, on a folder of
raws:

- [ ] A raw opens and a slider follows the pointer without a wait.
- [ ] A Subject mask is made, and shows.
- [ ] A Fill set to Best completes on a small area.
- [ ] An export of that frame is written, and at 100% looks like the
      window: same color, same brightness.
- [ ] The Library scrolls and its thumbnails fill in.
- [ ] Quit, start again: the edit is as it was left.
- [ ] On Windows, start it, open nothing, and close the window: no
      crash report, and the log ends cleanly (issue 844).
- [ ] In Library's Loupe, Alt with the wheel and Alt with a mouse's
      side buttons step the frames, and on Windows the menu bar does
      not take the keys after Alt is let go (§1007).
- [ ] On Windows, with the zip: run `install.cmd`, put a text file of
      your own in `%LOCALAPPDATA%\Programs\greycard`, and run
      `uninstall.cmd` with greycard open. It asks for greycard to be
      closed, and nothing is taken, the Start menu entry included.
      Close it and run it again: only your file is left. Without one,
      the folder goes too.
- [ ] On Windows, the path most users take first: run `install.cmd`
      from 0.15.0's zip, put a text file of your own in the folder, and
      run the new zip's `uninstall.cmd` (0.15.0's own removes the whole
      folder). Only your file is left.
- [ ] On Windows, the log has `greycard's own ONNX Runtime loads here:
      tried in … ms` near its top. Note the time of the first start
      after a restart of the computer: every start waits for it, and
      past about 100 ms it should move off the start.
- [ ] On Windows 11 with Smart App Control on (Windows Security, App &
      browser control), with the zip as downloaded: the log says
      `Windows blocked greycard's own ONNX Runtime`, with `os error` and
      a number. Asking for a Sky mask offers Microsoft's; Download it,
      and the mask is made. Denoise a frame, quit, and start again: both
      still work, and nothing is offered. Note whether Windows shows a
      notice of its own at each start (issue 1264).

### 3. The log

The log must hold no `ERROR` line from the session:

- macOS: `~/Library/Logs/greycard/greycard-ui.log`
- Windows: `%LOCALAPPDATA%\greycard\logs\greycard-ui.log`

## When something fails

It goes on the roadmap's Next list for the release, and the release
waits or ships with the limit said in its changelog.
