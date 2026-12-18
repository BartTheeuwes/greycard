# §954. A file's directories judged before they are read

A library on a share held a 298 MB file whose TIFF directory was
damaged. The index read it, memory went from 1.5 GB to 60 GB inside
half a minute, and the system killed the editor (issue 328). The
memory gate of §947 could not help: it counts pictures, and this was
a directory.

rawler reads into memory every value a directory's entries point at,
as it parses the directory, so long as the value lies inside the file:
up to 4096 entries a directory, each up to the file's length. A few
hundred damaged entries each claiming a hundred MB ask for tens of GB.

**We walk the directories first and refuse the file.**
`decode::tiff_budget` follows what rawler's TIFF reader follows (the
chain from the header, each directory's SubIFDs, EXIF, GPS, a DNG's
extra profiles, and the maker note) and adds up what the entries
claim. A file is read only when its values other than the bulk ones
come to no more than 32 MB, its bulk ones (a DNG's original raw, its
opcodes and tables, a layer stack, an RW2's previews) to no more than
the file, and its directories to no more than 1024. Each entry counts
on its own, so many entries pointing at one value are refused too.
The check sits before every decoder call, the index read, a DNG's
preview pieces, and a picture's tags and profile. A refused file is
listed as a frame that failed to read, logged once, and not read
whole.

On the 670 TIFF-based files we keep, none is refused; the values
other than bulk come to 68 KB at the most, and the walk costs half a
millisecond a file. Few of those files are RW2, ORF, ARW, or NEF, and
none is CR2 or PEF, so the 32 MB is wide on purpose.

**It is not a complete bound.** Directories rawler parses on its own
are not judged: a CR3's metadata boxes, an ORF's maker note
sub-directories, a Nikon maker note read again as a TIFF, a RAF's
private directory, an RW2's camera directory, the Kodak directory,
and an ARW's SR2. A damaged plain TIFF, DNG, or scan is caught; a
crafted file of those kinds is not. The whole answer is a byte budget
for each directory inside rawler, which goes upstream.

We cannot show this was the reporter's file's whole 60 GB without the
file; the directory in the log accounts for tens of GB.
