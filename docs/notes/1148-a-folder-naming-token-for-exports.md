# §1148. A folder naming token for exports (2026-12-30)

*2026-12-29*

Issue 1179, and a pixls tester's ask before it: export a library to
another drive and get the same folders there. An export's Name makes
folders from a `/` in the pattern (§792), but no token said where the
frame came from.

**The token.** `{folder}` is the import's name for the same thing (§347):
there the frame's folder under From, here its folder under its library
root. `{folder}/{name}` with an Output folder makes the tree again. It is
kept in a preset and works in a queued set, the overwrite question, and
`greycard export`, since all of them name files by the one pattern.

**Its levels.** The import has a pattern for folders, where `{folder}`
keeps its levels, and one for the name, where they are joined by `_`. An
export has one pattern for both. So the levels are folders when the
pattern has a separator after the token, and are joined by `_` in the
file's own name: `{folder}-{name}` is `Travel_2024_Corsica-IMG_0001`, not
a file `Corsica-IMG_0001` two folders down.

Any token can name a folder when a `/` is typed after it: `{yyyy}/{name}`
writes `2026/IMG_0001`. What is new is a `/` inside a token's value making
folders. For every other token it is written `_`, so `{date:%Y/%m}` is
`2026_10`. Each level of `{folder}` is made safe by itself, and `..` is no
level, so it cannot lead out of the destination.

**A frame in the root itself** has no folder, and the separator beside
the token goes with it, as in an import.

**A frame under no root** has its own folder's name. Left empty, frames
of any two such folders would meet in the Output folder, and under
Overwrite a second export could replace another photo's file of the same
name.

**Two roots with the same folder in them** share it in the export. Within
a set, frames that meet there are numbered; across sets the choice under
If it exists decides. A token for the root's name could keep them apart,
if someone asks.

**Finding the root.** Roots are kept canonical. The window compares by the
canonical folder the list's read has already found, and does not ask the
disk as the pattern is typed. `greycard export` has no window, so it makes
each folder canonical once and reads the roots beside the library. If that
file is there and will not read, a run whose Name has `{folder}` stops
before it writes anything: going on would make a different tree. A run
without the token does not read it for the name.
