# §1162. Reader versions in the index (2026-12-30)

A fix that only needs some files read again adds one line. It used to
take a step of the index's schema.

**Why.** From schema 2 to 46 the index took 44 steps, and 18 of them
changed no table. They marked rows unread because a reader had learned
something: a maker's style tags, a lens, a lift. Each cost a schema
number, its statements, a line of history, and a test, and collided with
every open pull request that held the next number.

**What a reader version is.** `READER_VERSIONS` in
`crates/greycard-library/src/readers.rs` lists what the index reads: a
key, its raises, what the reader fills, and which rows it reads. A raise
is a line that says why the rows are read again, and the version is how
many there are. The index keeps the version it was last settled at in
`meta`, which has been there since schema 9, so this took no step
itself. Every open for writing compares the two. Where the index is
behind, it marks the reader's rows and writes the new version, in one
transaction. The marks are the ones the steps set (`style_read`,
`exif_unread`, `lift`, `camera_words`, `focus`, `sidecar_hash`), so what
follows is unchanged: the next pass over a folder reads the rows, once,
and a cancelled pass leaves the rest marked. An open that only reads,
and a headless export's (`open_current`), settles nothing.

Every reader starts with no raises, version 0, which is how the steps
left the rows, so an index that opens today is not touched.

**The keys.** We took the ones the 18 steps needed. The reader is part
of the key as well as the maker, since the maker's tags, the EXIF, and
the lift are read apart, and a lift fix need not read every maker note.

| Key | Steps it would have replaced (schema they step from) |
|---|---|
| `maker-note` (every row with a maker already read; a newly learned maker needs its own entry) | 6 |
| `maker-note fujifilm` | 25, 26, 29, 42, 43 |
| `maker-note olympus` | 14, 15 |
| `maker-note hasselblad` | 18 |
| `maker-note leica` | 20 |
| `maker-note ricoh` | 30 |
| `maker-note dng` | 31 |
| `exif sony` | 27 |
| `exif panasonic` | 39 |
| `start fujifilm` | 25 |
| `start dng` | 27, 34 |
| `words`, `sidecar`, `xmp` | 37 |
| `score dng` | 17 |
| `score picture` | 44 |

Those steps stay as they are. No past step needed an order against a
table change that this would lose: each mark is a condition on columns
the row already has, and readers are settled after the schema is brought
up.

**When to raise one.** When a reader says more, or says otherwise, of a
file that has not changed. Add a line to the entry that covers the
files, such as `"DR200 recipes (#1234)"`, or add an entry with that one
line. A key is never renamed or used again for something else, and a
raise is never taken out.

We count lines rather than write a number because of git. Two branches
that each change a 0 to a 1 merge without a conflict, and the second fix
is lost to every index a build between them settled. Two that each add a
line conflict, and keeping both gives 2.

**When a step is still needed.** For a new column, table, or index, or a
changed one. If the new column wants files read, the step marks them
itself (`WHEN_ADDED`), as before.

**What it costs.** A key covers all of a maker's rows. Several steps
marked fewer, such as only the Fujifilm frames read as not fixed. A
number cannot say which fix a row lacks, so we read the rest too: the
head of each file, once.

**An older build.** A schema step kept older builds out, since a newer
schema is refused. A reader version does not, so two builds can share an
index, and the older one can add rows, or read the marked ones, with its
older reader. It lowers no version and marks nothing for being behind.
It leaves its own version beside the newer one (`reader_older <key>`),
and the newer build, finding that, reads the reader's rows again and
clears it. A key the older build has never heard of gets a 0. All of
this needs an older build that has reader versions. The builds of master
at schema 46 from before them leave no word. No release is one of those:
0.15.0 is at schema 40 and refuses this index. So, from here on, going
back and forth between builds costs one read of those files at each
return to the newer one, and a build opened again costs nothing.

**Left.** An older build that already has the index open while a newer
one settles it does not know. Its next pass can read the marked rows
with its older reader and clear the marks, and it leaves no word until
it opens the index again. If it never does, those rows stay as the older
reader read them until their files change or the reader is raised again.
A step had the same gap.

If the lock is held past the wait, the open goes on and the log says so;
the next open settles it.
