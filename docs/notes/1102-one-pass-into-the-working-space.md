# §1102. One pass into the working space (2026-12-28)

§949 made the move into the working space (`develop::finish`) faster
and left one step out: the matrix, the profile's map, the file's gain
table, and the look table still went over the whole picture one after
the other, and the turn after them. It expected little from merging
them, because the map and the look are bound by computation. With few
threads that holds. With all of a 12-core processor's threads it does
not: the computation is spread over the cores, and the passes that
wait for the memory are a larger part of what is left.

`finish` now makes the stages that are on first, and `orient_through`
takes the picture through them a row at a time. The matrix goes in as
the turn copies a pixel, as it did without a profile. Then the map,
the gain table, and the look run on the row, one after the other,
while the row is in the cache. With no turn the same happens in place.
When none of the three is on, an upright picture runs the code it ran
before. A turned one goes through `orient_through`, which changed.

**The gain table reads a pixel's place.** Its map lies over the
picture before the turn, and a row after a quarter turn was a column.
`Run` says where a row's first pixel was and the step to the next one,
so the table is read at the same place as before.

**The bits are the same.** Each stage reads its own pixel alone, so
the order over the picture does not matter.
`the_move_in_one_pass_is_its_stages_in_order` holds the pass to the
stages run one at a time, for the eight choices of the map, the gain
table, and the look, and for all eight tags.

**Measured** on a Ryzen 9 5900X (12 cores, 24 threads), Windows 11,
median of 5 rounds with the two builds alternating, `finish` called
from outside the crate:

| | threads | before | after |
|---|---|---|---|
| 24 MP, map and look | 24 | 142 ms | 127 ms |
| 24 MP, map and look, quarter turn | 24 | 188 ms | 148 ms |
| 45 MP, map and look | 24 | 262 ms | 231 ms |
| 45 MP, map and look, quarter turn | 24 | 365 ms | 279 ms |
| 45 MP, map and look | 4 | 815 ms | 805 ms |
| 45 MP, map and look, quarter turn | 4 | 921 ms | 884 ms |

The profile is the stand-in of §949, with a linear look. The gain
table was not timed.

Without a profile there is no gain. On 1 thread, a quarter turn of the
24 MP frame without one got 10% slower, 167 to 184 ms, in all 5
rounds. The cause is not known. On 4 and 24 threads the ranges of that
case overlap.

**How to measure it.** The harness in `develop/timing.rs` is compiled
into the crate's own test build, and there `finish_profiled` took
184 ms before at 24 MP on 24 threads, not 142. Most likely the
compiler made different code of the same source. The numbers above are
from a small test, not in the repo, that calls `finish` from outside
the crate and so gets the library as an application links it.

**What is left.** The turn still reads in column order for a quarter
turn (§949).
