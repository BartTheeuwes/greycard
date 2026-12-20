# §992. A move checks every file of a frame

A move takes a frame with its sidecars, its XMPs, and the camera's
JPEGs beside it. Only the raw was checked for what it is: a link or
anything but a regular file stayed where it was, named in `skipped`.
The files that go with it were found by name and taken as they came.

**What a link there did.** On one drive a link is renamed, and stays a
link. Across drives a file is copied, and the copy opened what the
link points to: an `IMG_0001.xmp` that points to a file elsewhere
landed at the destination as that file's bytes, a regular file, and
the link was removed from the source. A FIFO in a sidecar's name held
the move on its open for good, with cancel asked only between frames.
A link to a device with no end filled the destination's drive.

**Every file of the bundle is checked now**, the way the raw is, with
`symlink_metadata`, once the bundle is known and before anything
moves. One that is a link, or not a regular file, or will not stat,
keeps the whole frame where it was, named in `skipped` with the file
and why, as a raw that fails its check does. The check is the same on
one drive and across: a frame does not move one way on a laptop and
another to a card.

**The hidden sidecar folder at the destination.** Sidecars kept in
`.greycard` go to the destination's `.greycard`, made when it is not
there. One that is there and is a link, or not a folder, was followed,
and the sidecars landed wherever it points. A frame with a sidecar to
put there now stays whole, named in `skipped`, when that folder is not
a real folder. A frame with none there still moves: the folder is not
its business.

**Left as it was.** The check and the copy are two steps, so a file
swapped for a link between them, while the frame's earlier files copy,
is still followed. A source `.greycard` that is itself a link passes,
as the files in it are regular files once it is followed.
