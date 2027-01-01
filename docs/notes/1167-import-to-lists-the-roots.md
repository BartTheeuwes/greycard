# §1167. Import's To lists the roots (2026-12-31)

To import into another root, the user had to walk the folder chooser
to a place greycard already knows (issue 898). **To** is now a list:
the library's roots, then **Choose...** for any other folder.

**One thing to remember.** Whatever is picked is the destination, a
path, as it was before, and the settings keep that path and nothing
else. We tried a switch between a folder and a root first. It kept
two destinations and a choice between them, and needed a rule for a
root since removed. Here that root is a folder like any other: a
destination that is none of the roots has a row of its own, by its
path, and stays the destination.

**Telling them apart.** A root's row has the library's icon and any
other folder's a folder's, on the closed list too. A root goes by its
name alone, unless another in the list has the same name. Then each
says where it is as well, as "Library (~/Pictures/Workspace)": the
folder it is in, or its whole path when the user gave it a name that
is not its folder's.

**The whole path.** The menu is narrower than many paths, so the
closed list may cut the choice short, and a root's name does not say
where it is. Resting the pointer on it shows the whole path, from `~`
where it can be. The window hides hover text while a menu is up, so
that words from under the menu do not show over it. A control on the
menu now marks its own as such, and those are drawn. The open list has
none: it is drawn above the window's hover text, which it would cover.

**What is listed.** Archives are left out, because they are where
backups go, not where a card's frames land; one can still be chosen
as a folder. An offline root is listed, and picking it says the
destination is missing, as for any folder. With nothing remembered,
To starts on the first root, so the frames land where the library
will find them, and on the Pictures folder only when there is none.

**In what order.** The roots come first, in the same order as in
Library's ROOTS section, so the two lists read the same. The other
folders come next, sorted alphabetically by path, and **Choose...** is
last.

The other folders chosen while the menu is open stay in the list, so
a user who tries a root and changes their mind does not walk the
chooser to the same folder again. They go when the menu opens again:
the settings still keep one path, and the list does not fill up with
folders used once.

**Why a pick is a path.** The library's roots can change while the
Import menu is open. Adding a root checks the folder in the
background, so a user can add one, open Import, and have the new root
arrive a moment later. The list on screen is then out of date, and
its second row may no longer be the library's second root. So each row
carries its own path, and picking it uses that path, never the row's
position.

**Links.** The roots are kept with their links resolved, and a folder
from the chooser is not, so a link to a root would be listed beside
the root it leads to. The thread that looks at whether the folder is
there resolves it too, and one that leads to a root becomes that root.
It is the same folder, so what was found of it still holds.
