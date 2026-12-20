# §985. A models mark that is a link

Choosing a folder for the models writes `.greycard-models` in it, so
that `Store::found` knows the folder again when a drive is plugged
back in. The mark was written by its path, and a write by path follows
a link. A folder shared, synced, or unpacked from an archive can carry
a `.greycard-models` that is a link to any file the user can write,
and choosing that folder overwrote the file with the mark's sentence.

**A mark that is not a plain file is refused.** `Store::mark` looks at
the name with `symlink_metadata`, which does not follow a link. A plain
file is written again, as before. No file there is made with
`create_new`, which fails on a link put in its place in between rather
than follow it. Anything else, a link (dangling or not) or a folder, is
an error that names the path, and nothing is written.

The folder is still chosen: the choose-folder flow logs the error, as
it did for any failed write of the mark. Whether it is then found is
left as it was: `Store::found` asks `is_file`, which follows the link,
so a link to a file counts as a mark and a link to nothing does not.
That reads the target's type, never writes it.

A link to the mark of another models folder is refused too. Nothing
needs one, and telling it from a link to any other file means
following it.
