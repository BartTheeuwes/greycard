# §1021. An export lands whole (2026-12-22)

An export was written straight under its final name. A quit, a crash, or
a full disk in the middle left a cut-off file there, which looks like a
finished export until it is opened, and an export over an older one had
emptied the older one first.

**Written beside, then renamed.** `export::write_seen` still encodes the
whole file in memory. Its bytes now go to a temporary file in the same
folder, are synced, and are renamed over the final name, by the same
`greycard_edit::Staged` the sidecars use. That brings what it already
knows: the wait on Windows while another program holds the old file for
a moment, the plain flush on a network share that refuses the full one,
and a temporary name the import and the backup know. A write that fails
removes its temporary file and leaves the old export as it was.

**What a write in place kept.** A rename replaces the name and not the
file, so four things are looked after (`export::land`):

- A link stays a link, and the file it names is replaced. A link to a
  file not made yet is written through, as before.
- The old file's permissions go on the new one.
- A file that may not be written is refused, as before: a rename asks
  only about the folder.
- What is no plain file, such as `/dev/stdout`, is written straight.

**What changes.**

- A crash can leave a hidden `.~<name>.<pid>-<n>.tmp` in the folder. The
  next export does not remove it.
- A second name of the old file (a hard link) keeps the old export.
- The folder must take a new file, also when only an old export in it is
  written over.
- The temporary name is some twenty bytes longer than the export's, so a
  name within that of the file system's limit is refused.
- Each export waits for the disk to flush. This was not timed on a slow
  disk or a share.
