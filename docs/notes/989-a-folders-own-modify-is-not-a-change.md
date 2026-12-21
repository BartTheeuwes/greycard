# §989. A folder's own modify is not a change

A shoot copied into a large root on Windows took minutes to show up in
the library. The watcher saw it within half a second, but then walked
far more than the shoot.

**How it was reached.** A root at `H:\Pictures` on a USB SSD, about
110,000 files in 4,178 folders, by year then by day. With the editor
open, a new day folder is copied into `H:\Pictures\2026` from
Explorer. The new folder appears in the library only after a walk of
all of `2026`. A folder copied straight into `H:\Pictures` waits for a
walk of the whole root, which the log puts at about 130 s from start
to finish on that disk, even when nothing has changed.

**Why.** ReadDirectoryChangesW reports a folder as modified when an
entry in it is added, removed, or written. notify passes that on as a
`Modify` of the folder. `change_for` makes every folder it is given a
pass over that folder's tree, so the parent's modify became
`Tree(H:\Pictures\2026)`. `settle` then folded the new folder's own
`Tree` into it, since the parent's tree covers it. That is §174's
"Left" item about FSEvents and ReadDirectoryChangesW reporting the
folder a write touched, measured at last: the walk it costs is of the
parent's whole tree, not of one folder.

**The fix.** `debounce` drops a content modify (`ModifyKind::Any` or
`ModifyKind::Data`) that names a folder still there. Every entry that
changed in the folder reports itself: a new folder is a `Create`, and
its tree's pass; a file is its folder's pass; a folder gone is a
`Remove` and is walked from the highest folder gone, as before. A
rename, a folder moved in from outside the root, and a folder created
are each still a tree pass. ReadDirectoryChangesW's modify is `Any`,
so the case above is covered on every platform without a
`cfg(windows)`.

A metadata modify of a folder stays a change. On Linux and macOS a
folder made readable by a `chmod` says so only as one (`IN_ATTRIB`,
FSEvents' inode metadata flag). Its tree's pass comes from it, and
under a root watched folder by folder, so does the folder's watch. The
first cut dropped every modify but a rename, metadata too, which missed
such a folder until the next launch; the review caught it before a
release. On Linux inotify sends no `IN_MODIFY` for a folder's entries,
so a content modify of a folder does not arise there. On macOS,
FSEvents can still name a folder above a change through flags other
than a modify (a must-scan-subdirs is `need_rescan`, already every
root). That is left as it was.

A root watched folder by folder (§174: one folder in it cannot be read)
gives each readable folder a watch of its own, so the entries of a
folder are still heard from the folder's own watch.

**Tests.**
- `a_folders_own_modify_is_not_a_change`: the classifier, over content
  modifies on a folder and a file, metadata modifies and renames on a
  folder, creates, removes, and a folder gone.
- `a_root_with_a_locked_folder_is_watched_around_it` (Unix): the locked
  folder made readable is passed over, and a raw written in it
  afterwards is heard, so it is watched.
- `a_shoot_copied_in_is_its_own_pass_not_its_parents`: a live watcher
  over `root/2026/2026-12-19`, a shoot `2026-12-20` made with two raws
  in it. The batch must name the shoot, and nothing above it except on
  macOS. Without the fix, on Windows, it fails with only
  `Tree(root\2026)`.
