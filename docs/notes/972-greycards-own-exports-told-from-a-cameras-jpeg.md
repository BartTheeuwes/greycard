# §972. greycard's own exports told from a camera's JPEG (2026-12-19)

Issue 469: a raw and a JPEG of one stem in one folder are a pair, the
JPEG the raw's companion, folded under it and deleted or moved with
it. An export of ours named like its raw (renamed, or written beside
it) was taken for that companion. It disappeared from the listing
under the raw, and a delete of the raw deleted it too. Losing a
camera's JPEG you have a raw for costs nothing; losing an export can
cost an evening of work. That difference sets every rule below.

## How an export is recognized

Every export carries `greycard:Source` in its XMP packet, naming the
frame it was made from, under every Metadata setting except None
(`xmp::made_from`). Reading the packet needs the file's head and a few
small pieces, not the picture. JPEG, TIFF, and PNG packets are read;
a PNG's `iTXt` packet was not read before this. HEIF items are still
not read.

An export under Metadata None has no packet to read. The raw's sidecar
records each export by path, size, and hash, so a picture whose name,
size, and hash match a record is ours too. The record is matched by
file name whichever system wrote it, so a folder renamed or copied to
another machine still matches.

## The mark in the index

The index keeps the packet's answer as `made_from`, read with the
embedded words (`camera_words`) in the same read and written with
them. It holds the frame's name for an export, empty for a packet read
that names none, and NULL where it was never looked for. A marked
picture is never a companion, never a burst member, and never claims
the raw's short XMP.

Schema 37 adds the column, and its step marks unread the words of each
JPEG, TIFF, and PNG row that has a raw of its stem in its folder. That
is the only place the mark changes anything. The next pass over the
folder reads those pictures' packets once and nothing else; no file is
hashed. A picture alone in its folder stays NULL, and the first pass
that finds a raw of its stem beside it reads it then. Until that pass,
a plain-named export beside its raw is paired as it was before.

The step also adds `sidecar_size`, the length of the `.gcd` the row
was read from, and `sidecar_unsure`, set where the `.gcd` would not
read whole or a newer build wrote it. Together they say when the row
can stand in for the sidecar's record and when the sidecar has to be
asked itself.

## What a delete and a move take

One rule: a picture we cannot tell is not ours stays. Delete, Move
frames, Move rejects, and Move back take what the index's rows vouch
for, and read whatever they cannot vouch for: a mark never looked for,
a `.gcd` whose size or time is not the row's, or a row marked unsure.
A head that will not read, a sidecar that will not read or that a
newer build wrote, and a picture that will not open to be hashed each
leave the picture where it is. The confirm asks again about a
companion that changed since the sheet opened.

The listing is allowed to be wrong in the cheap direction. A picture
written within a minute of its raw is shown as the camera's without
being read, since a camera writes both at once. Delete and the moves
never trust times: a copy that does not keep them gives a raw and its
export one time.

## What is left out

- An export under Metadata None whose raw's sidecar no longer records
  it (the sidecar deleted, or the export renamed) counts as the
  camera's.
- HEIF pictures are not read for the mark.
- An export copied in with its raw by a tool that sets both times to
  one moment shows folded under the raw until the index has read it.
  Delete still reads it.
