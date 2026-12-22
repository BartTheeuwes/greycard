# §1017. A Compare tile read too early

**What was wrong.** Compare on Developed (§921) could leave a tile on
the camera's JPEG. Three causes, found and fixed by @alanqchen in pull
request 863, from which this is lifted without its zoom work:

- A develop whose edit's key moved while it ran ended stale and nothing
  asked again, so the tile kept what it had.
- `cull_refresh` fetched the tiles' pictures before it told the worker
  which frames were tiles, so the first read of a new tile was not a
  tile's read.
- A neighbor preloaded as a camera JPEG kept it when it became a tile:
  nothing read it again as a developed picture.

**What we did.** A stale develop asks again (`thumbpool`, `serve`); it
is not recorded as tried, so each retry needs the key to move again.
The tiles are registered before any fetch. A frame read before it was a
tile is marked and read once more when it becomes one, also when its
file was still being read at that moment.

**What bounds it.** The first version could read a tile without end:
after a filter change with the strip hidden, the worker held other
tiles than the ones on screen, so every read looked like one from
before the frame was a tile. Now the worker's own list is checked and
sent again when a tile is missing, and a landing asks for at most one
more read each time a frame becomes a tile. For each stay as a tile: one
read on entry, one more from a landing, one for each develop that ends.
A read wanted while one is in flight waits for it and runs once. A
second read that fails leaves the picture in place, and a tile's camera
picture stays up until the next lands.

**The cost.** Each new tile holding a camera JPEG is read once more,
about one read for each arrow step.

**Left.** Narrow ways to stay on the camera JPEG until the frame leaves
the tiles and comes back are on the backlog.
