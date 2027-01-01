# §1123. An export shown in the file manager when it is done (2026-12-29)

The owner asked for "open in folder" on an export's end, or as a switch
in the Export menu. Both are here, sharing one path
(`panel::export_reveal`).

**The button.** An export's end is told on its card (`JobCard`), up in
every view: 5 seconds after a plain success, until Close otherwise. The
card has a folder button beside Close once something was written. It is
a picture with "Reveal in file manager" at the pointer, the frame menu's
words, since those words do not fit a card that is 240 px wide in a
small window. We put none on the jobs list: a finished row leaves after
3 seconds, sooner than the card, and an export that failed in part
holds its card. The card does not go from under the pointer, on its way
to the button or resting there; off it, the 5 seconds start again, as
the lightbox bar's do.

**The switch.** The card is gone when a long export ends with nobody
there, so the Export menu can have the export shown by itself. Off by
default, since a window that opens over the editor unasked is rude. It
is a setting and not a field of the sheet: it says nothing about the
files, so flipping it must not mark a preset edited, and the quick
exports and the queue follow it too. It passes over an export that was
stopped, by hand or by a queue whose folder went; the button is there
still.

**What is shown.** One file written: that file, chosen in its folder. We
use the bug report's opener (`report::reveal`), which can choose a file
on Linux too, by the file manager's `ShowItems` over D-Bus, and falls
back to `xdg-open` on the folder. Several files: the folder itself,
opened (`menu::open_folder`). Frames sent beside their originals from
several folders, or a queue's batches to several, open the first
written frame's folder: a window for each could be dozens. A subfolder
needs nothing, as the folder is read off the file written and not off
the sheet. Skipped frames were not written, so they do not count, and
an export with nothing written has no button. A file handed over by
Edit in is not counted: its app has it.

**The disk.** Whether the file and its folder are still there is looked
at when asked, on a thread of its own with the file manager's start: a
network share that has gone can hold either for a minute, and the
window goes on. A file gone since shows its folder; a folder gone since
is said on the status line, in the words the export has for it.

**Not changed.** `greycard export` opens nothing. A queue's run is one
export here, shown once at its end.

Tests: `panel/export_reveal/tests.rs` for what is shown and what is
said; `the_card_reveals_what_was_written_and_offers_nothing_where_nothing_was`,
`the_switch_reveals_an_export_that_ran_to_its_end`, and
`the_card_does_not_go_from_under_the_pointer` in `deliver/tests.rs`;
`a_files_address_is_its_names_bytes` in `report.rs`; and
`a_queues_run_reveals_its_first_batchs_folder_once` in
`export_queue/tests.rs`. Those that reveal put their own file manager
in `Reveal::opener`; none is started.
