# §1141. Every settings-like file written whole and synced (2026-12-30)

A crash or a power cut in the middle of a write must cost the last
change, never the file. The sidecars have been written so for a long
time: `greycard_edit::replace_synced` writes a temporary file of the
write's own beside the target, syncs it, renames it over the target,
waits out a moment's hold on Windows, and removes the temporary file when
anything fails. The other files the user would miss each had a writer of
their own, and each lacked some part of that. The settings file was the
worst: no sync, so a power cut soon after a change could leave it empty.

## The files

| File | Before | Loss costs the user | Now |
|---|---|---|---|
| `settings.json`: keys, window places, export presets, recent folders, filter tabs, the models folder, the last file | own temporary, no sync, no Windows retry | every setting | `rewrite_synced` |
| Presets (`*.gcp`): save, rename, import | synced, one `.tmp` name for all writers, no retry, left behind on a failure | the preset | `replace_synced` |
| Shipped presets and the `seeded` record | plain write in place | a cut-off preset; a binned one back | `rewrite_synced` |
| Collections, smart collections, `recent.txt`, stacks, their copies beside the frames, `roots.json` | synced, no retry | the collection, the stack, the library's folders | `replace_synced` |
| Carried sets' `state.json` | synced, no retry, left behind | deletions still to carry | `replace_synced` |
| `export-queue.json` | synced, no retry, left behind | the queue | `replace_synced` |
| `filter-presets.json` | own temporary, no sync, no retry | the saved filters | `replace_synced` |
| Fitted looks (`fitted/*.cube`) | synced, one `.part` name, no retry | the fit | `Staged`, by `commit` or `commit_new` |
| `gpu-setup` | synced, one retry after 50 ms | nothing of theirs, but the next start's way around a dead GPU | `replace_synced` |
| Rejects queue, import counters, sidecars, the XMP | `replace_synced` or `Staged` | | as they were |

Left as they are:

- `install-id` is made once, by a link that never replaces another
  instance's; it is synced, and its repair already goes by
  `replace_synced`.
- `opening`, the note of a frame being opened, is written at every frame
  change and says why it takes no sync: a process that dies leaves what
  it wrote in the system's cache.
- A look's rename links or copies files that exist, never over one.
- The `.bad` and `.unread` copies set a file aside; the original stays
  until the next write.
- The model store, the ONNX Runtime, the lens database, and their license
  notes are downloads, fetched and checked again. The AI crate depends on
  core alone and could not reach the writer without a new edge.
- Thumbnails, previews, masks, depth maps, fills, hashes, and display
  profiles are caches.
- The library's index is SQLite, which syncs its own.
- Exports, merges, and the command line's reports are the user's
  pictures and output, not state.

## Links and permissions

`replace_synced` puts a file in a link's place, which is what presets,
collections, the queue, and the filters did already. The settings were
written through a link, so that someone may keep them in a folder of
their own, and kept the file's permissions; the seeds, written in place,
did both too. `rewrite_synced` is those lines once: it finds where the
link leads, stages the file there, gives it the old one's permissions,
and commits. A link that leads nowhere is replaced by a file, as the
settings did. The seeds alone change there: one of ours used to be
written to the far end of such a link.

## The temporary file

It is `.~<name>.<pid>-<n>.tmp`, always beside the target. Every scanner
of these folders asks for its own ending (`.gcp`, `.json`,
`.smart.json`, `.cube`), so one left by a killed process is no preset,
collection, stack, or look; there is a test with one in each folder. The two
places that clear leftovers, the sets' folder beside the frames and the
GPU marker's, know the new name (`staged_for`) as well as the `.part`
names of older builds. An older build does not clear the new ones; it
ignores them.

The name is up to 38 bytes longer than the target's, more than the
`.part` a look's longest name leaves room for. It is now cut to fit 255
bytes, and the sidecars' test for a write on its way cuts the same way.
The cut can take the `.gcd` with it, so a folder's listing for that test
keeps every name that starts `.~`, not only those that hold `.gcd`.

## How often

A sync on the window's thread is fine at a click and wrong at a frame.

- The settings: at a click, and at most once a second while a panel
  choice changes (`CHOICES_EVERY`). One path was faster: each develop
  that landed on another file wrote `last_file`, so arrowing through
  frames already developed wrote several times a second. The first is
  still written at once; one within a second of it waits for the same
  tick, or the close. A crash in that second reopens the frame before.
  A folder opened in that second asks for the held frame first, not the
  file's (`startup::last_file`).
- The export queue: after every frame of a running batch, on the
  window's thread, which can pass once a second with small frames. It
  was synced already, so nothing is added.
- The carried state: by its own thread, at the end of a burst, and
  once a second inside a long one.
- All the rest: when the user saves, renames, adds, or removes something.

All of these were written on the thread they are written on now. On
Windows a file held by another program can now hold that thread up to
1.8 seconds, where the write used to fail at once and lose the change.
A file marked read-only there gives the same error for good, so it is
told apart and fails at once, as before: someone who locks their
settings must not wait 1.8 seconds at each change.
Moving the settings' write off the window's thread would end that wait
and the tick's sync on a slow disk; we leave it until someone feels it.

## Two writers

Each write has a temporary file of its own, so of two windows the last to
rename wins, whole. What one read before the other wrote is another
matter, unchanged: the settings are read again just before each change.
