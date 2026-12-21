# §1005. A move's destination, judged where it leads

Move to folder keeps frames in the library: the destination must be
inside a library root, and never inside an archive root. The check
took the destination as written, and accepted it when either the
written path or the resolved path started with a root. A link inside
a root, say `lib/out` leading to a folder outside every root, passed
on its written path, and the frames moved out of the library to
wherever the link led.

**For the library, the destination is judged by where it leads.** Its
resolved path is compared against each root, resolved and as stored.
A resolved path holds no link, so it starts with a root as written
only when it is really in it. A link inside a root is judged by the
folder it leads to: into the library it is allowed, and out of it it
is refused as any outside folder is.

**A destination that cannot be resolved is judged as written.**
Canonicalizing fails on some Windows drives that are there, so
refusing would turn away a real folder. A folder that is not there is
refused by the move itself, which never makes its destination, and
one that went offline is caught before this, by the offline check.

**Roots are resolved at the check, not trusted as stored.** A root
added in the window is stored resolved already, so a root that is a
link to an external drive is stored as the drive's folder, and a
destination on that drive resolves to the same place. A roots file
written by hand, or a run that names its roots on the command line,
keeps them as given; comparing against both forms makes the two sides
meet either way.

**An archive path is refused as written or resolved**, as it was. A
link inside a root that leads into an archive is refused by its
resolved path. A link inside an archive is an archive path wherever
it leads, so it is refused by its written path, even when it leads
back into the library.
