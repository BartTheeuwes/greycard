# §987. A merge's work folder is never a link

An HDR merge, a panorama, and a focus stack each hold their output's
name through `Reserved`: a hidden folder `.<name>.merging` beside the
output, with a lock in it. A folder already there whose lock is free
is taken for one a merge cut short left behind, and its files are
cleared, on the reservation and again when the merge ends.

`create_dir` reports a link at that name as `AlreadyExists`, the same
as a folder, and the clear lists the folder and removes its entries
through the link. A link named `.IMG_0-HDR.dng.merging` in a shoot
folder, as one unpacked from an archive can carry, pointed at another
folder made the first HDR merge of that bracket under its default name
empty that folder: every file, and every folder in it whole. A file
named `lock` the clear passes over went too, as the merge's own lock
when it ended.

**The name is checked before anything is written in it.** Right after
`create_dir`, whether it made the folder or found one, the path is
read with `symlink_metadata`, which does not follow a link. Anything
but a real folder is refused, naming the path: a link to a folder, a
link to nothing, and a plain file alike. The check comes before the
lock is opened, since opening it would make a file through the link.
A refused name is never a `Reserved`, so the clear in its `Drop` never
runs for one.

**The clear checks too.** It lists nothing unless the folder is a real
one when it runs. That keeps a `Reserved` from clearing through a link
however it came to hold one, at three lines.

Not covered: a folder swapped for a link while the merge runs. That
takes someone already able to write in the output's folder, who could
remove the files directly.
