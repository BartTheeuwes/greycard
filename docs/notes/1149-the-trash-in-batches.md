# §1149. The trash takes frames in batches (2026-12-30)

§190 gave the trash each frame's files in one call. On macOS a call is
one `osascript`, which asks the Finder and waits for it, so deleting
twenty frames started twenty of them, one after another, and took
minutes. On macOS up to 32 frames now go in one call.

**Only on macOS.** On Windows and Linux a call costs next to nothing,
and each frame still has its own, as in §190. A batch there would only
cost: the Recycle Bin goes on past a refusal, so frames after it would
go too; a drive with no bin may delete for good, 32 frames before
anything stops and not one; and the freedesktop trash leaves a stray
file each time a frame is refused, which a batch asks for twice. The
code is the same everywhere with the bound handed in, so the batches
are tested on every platform.

We keep the Finder's way of deleting. `NSFileManager` is quicker, but
on some systems the Trash then offers no Put Back.

**The bound.** A call takes at most 32 frames and 64 KiB of paths, and
never splits a frame.
- The `trash` crate puts every path into one script, one argument of
  the `osascript`. macOS allows 1 MiB of arguments and environment
  together. 64 KiB leaves room for escaping, which can triple a path.
- An Apple event waits two minutes for its answer by default. A call
  that passes that fails while the Finder is still at work, so we
  would rather make four calls for a hundred frames than one.

**When a call fails.** What went is read back from the disk, in the
order of the frames:
- A frame with nothing left is deleted.
- A frame the call took part of is the one refused, with the call's
  error, as in §190.
- A frame still whole is checked again and asked for alone. If that
  is refused, it is the one refused, with its own error.

The first refusal stops the delete, as before. A frame after it that
the call took all the same is
counted gone, so its row and its tile go too; a JPEG it left without
its raw is said in the status line. If a call takes every
file and still fails, the delete stops at the call's last frame.

A file is gone only where its folder is still there without it. A
drive pulled out in the middle of a call has nothing at any path, and
32 frames would have been counted deleted.

A call that says it took everything is held against the disk too, and
a frame it left is asked for alone. A frame alone in its call is
handled as it was in §190.

**The archive's Remove rejects still goes a frame at a time.** Each
copy is found and confirmed on the disk at the moment it goes, and the
cancel is looked at between frames. A job there that says nothing for
30 seconds is set aside as not answering, and a batch says nothing
while the trash has it. Batches there need those three rules changed
first.
