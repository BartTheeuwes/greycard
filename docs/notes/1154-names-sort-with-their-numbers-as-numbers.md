# §1154. Names sort with their numbers as numbers (2026-12-30)

Sorted by name, a roll of scans named by frame with no padding
(`5112-1.tif` to `5112-20.tif`) read 1, 10, 11, ... 19, 2, 20: names
were compared a character at a time, in the index's `ORDER BY` and in
`Order::compare` alike. The other orders break their ties by name, so
a roll scanned in one batch, every frame with one timestamp, read the
same way by capture time. A camera's names are padded and never showed
it. Issue 1110.

`order::compare_names` is now the one comparison of two names:

- Where both names come to a run of ASCII digits at the same place,
  the two runs compare as numbers, of any length, leading zeros aside.
- Letters compare without their case, a character at a time, so
  `apple` comes before `Zebra`. (A letter whose other case is two
  letters, as the sharp s is, is not equal to those two.)
- Everything else compares by its characters, as before.

Two names can now compare equal (`1.tif` and `01.tif`, `a.tif` and
`A.tif`). Every order already ends on the path, which tells them
apart, so a list still has one order.

**One function, twice.** The order is written twice, as a query's
`ORDER BY` and as a comparison of two frames in hand, and the two have
to agree. The index now orders names under a collation,
`greycard_name`, that every connection of `Library` registers
(`settle_connection`) and that calls `compare_names`; `Order::compare`
calls it too. The collation is named only in the queries, never in the
schema, so a library file opens in any other SQLite tool as it did.

**Which case.** Ignoring case puts `_` and the five other marks that
sit between `Z` and `a` on one side of every ASCII letter or the
other. The
case is taken off by the upper case, which leaves them after the
letters, where they already were for a camera's names: `IMG_0001`
stays before `_DSC0001`. What moves is a name in small letters against
one that starts with such a mark: `scan.tif` now comes before
`_DSC0001.ARW`, and came after it. The lower case would have kept that
pair and moved `_DSC0001` ahead of `IMG_0001` and `DSC00001`.

**One more caller.** The window keeps the frame on screen in a
folder's list when it moves out of the folder, and put it where its
name sorts by a plain comparison (`roots/kept_up.rs`). That would now
disagree with the list, so it calls `compare_names` as well, which is
public for it.

**What it costs.** SQLite calls back into Rust for every comparison.
Over 100,000 rows in 200 folders
(`capture_time_over_a_hundred_thousand_rows_costs_about_what_name_does`,
a release build), the sort by name alone took about 80 ms where it
took 43 ms, and the listing with each row's facts about 453 ms where
it took 413 ms. Plain ASCII, which is most of most names, takes a
short path through the comparison; without it the sort alone was
111 ms.

**Not here.** The roots' list can sort by the same function; that is
a change of its own. The queries that read a folder for bursts and for
brackets, and `paths_under`'s list by folder, order by name too, for
their own bookkeeping, and are left as they were.

Tests: `names_compare_without_case_and_with_their_numbers_as_numbers`,
`the_names_order_is_one_order` (no pair that reads both ways and no
triple in a ring, which a collation must not have),
`a_roll_named_without_padding_reads_in_its_frames_order` (the index
and the comparison agree on such a roll under every order, both ways
up), and in the UI
`a_frame_kept_in_the_list_goes_where_its_number_sorts`.
