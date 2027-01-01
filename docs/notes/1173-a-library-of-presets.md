# §1173. A library of presets (2026-12-31)

We shipped three example presets. A contributor, c-s-1, made a set and
gave it to the public domain (CC0 1.0); all 78 now ship instead, in
ten groups.

**The list.** `greycard-edit/src/preset/shipped.rs` names each by group
and file, and `presets/<group>/` holds the files, values as
contributed. We renamed five, for American spelling. To leave one out
is to take out its line. The guide has their one line on what each
does.

**Groups.** A group is a folder in the store, so a shipped preset is
written into its folder, one already there in other case included.
Everything else keeps to the rule we had: the store's `seeded` record
holds the file stem of each preset put there, and one in the record is
never put there again. So a preset removed, renamed, or moved stays
so, and Restore in Settings is the way back.

**A name already taken** is the user's, whatever its group or case.
Ours is recorded and not written: two presets of one name cannot both
be applied by name.

**The contributor's own copies.** Someone may have imported their
repository before we shipped it, or do so after. A preset with the same
values as one of ours, their spelling of its names aside, is that
preset: the seed does not double it, and an import passes over it
without an error.

**The old three** are dropped from the list and not touched on disk.
In a store that has them they are the user's own presets, with their
stars, and Restore does not know them. We could have removed the
unchanged ones, but a history, a default preset, or a script may name
them.

**A mask with no model.** Four presets carry masks a model makes.
Applying one offers the model through the path the shape's button
uses, and pressing it again after Not now asks again. What was wrong
was the picture meanwhile. A shape not made read as zero, which is
nothing for an Add, but for a Subtract is nothing taken away: the
polarizer's glints are the highlights less the sky and the water, and
without the model they were the sky's highlights too. A shape with no
raster, and none on its way, now takes the value that leaves the mask
least (`Mask::hold_back`), in the window and in an export alike, and
in the light a film takes before it prints. There a shape on its way
is held too: the film prints again once it lands. This
holds for any mask, not only a preset's, and process 18 records it. A
People shape whose person is not settled is not such a shape: it is
given an empty raster, as before.

**A mask with no target.** A sky on a picture with none is an answer,
not a failure: the raster is empty and is kept. A shape added by
hand is taken back out there, with a toast. A preset's stays, since the
preset put it there and the next frame may have a sky, and the status
line says each kind once, whatever number of masks asked: the user
pressed a look, not a shape. Frames that are not open say it in the
log, as does an export. Glints less an
empty sky are every highlight, which is what the mask says.
Depth always has a map, and an empty Luminance range has never been
said, by hand either.
