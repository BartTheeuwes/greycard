# §1126. Undoing a stack action (2026-12-29)

Stack brackets can make two hundred stacks in a click, and the way back
was Select all and Unstack, which takes apart those made by hand too.
Stack, Unstack, Stack bursts, and Stack brackets are now each one step of
the undo the marks have.

**One undo.** The Library had one already: the session's list of rating,
flag, and label steps (§117), walked by Ctrl+Z in culling and, weighed
against the edit's own history, in the grid and in Develop. A step of it
(`tags::Step`) is now marks or a stack action. A toast with an Undo button
would have been a second system beside it, with its own rule for what is
last. In Develop a stack step is reached when the open frame is in it,
unless a later stack step has a frame in common. It goes whole: half a
stacking is no state anyone had.

**What a step holds.** The stacks the action touched, before and after
(`regroup::Regroup`), not the whole list. An undo goes frame by frame: a
frame goes back only if it still stands where the action left it. One put
in another stack since stays there, and one taken out by hand stays out.
A stack whose order was changed since keeps its order, and the frames
coming back go last. The steps follow the index's passes by the same code
as the stacks, so a renamed frame goes back under its new name. A frame
deleted, or moved to another folder, leaves every step.

**A new id.** A deletion is carried beside the frames under the stack's id
(§493) and takes any copy it has seen, so a stack put back under its old
id would be deleted again by the next pass. It comes back under a new one,
with the same contents to the byte, and what holds a stack by its id is
told of it: the other steps in the list, Last view's Compare, and the
places Back and Forward go to. Withdrawing the deletion instead would
not reach a machine that has already taken it, and an older build there
judges a copy by its contents, which are the ones deleted. A stack that only lost frames to the action keeps its id: its
members, order, top, and open state are restored, and its revisions go
on, as a copy elsewhere needs to see that it is behind.

**The pause.** With carried copies on, each stack taken apart wrote the
carrier's whole state file and waited for the disk, on the window's
thread. Now the deletions of one action are kept in one write, and all
the stacks' files are written by one thread, in the order asked
(`stacks/files.rs`). The window changes its list and goes on. In one
change the writes come before the deletions, so a crash between them
leaves a frame in two stacks, never in none. When the disk refuses a
write, that change's deletions are not made either. A quit waits for the
thread as long as files are being written, and gives it up after five
seconds with none, as it does the sidecars' saves: each file is then the
old one or the new, whole, and the changes still queued are lost. A pass that
brings a stack's copy while its deletion is still queued does not add it.

**The deletions kept.** The carrier kept the last 512 deletions, so one
click over more, with the share away, could forget some before they
reached it, and the stacks came back from there. One is now kept until it
has reached every folder it was for, and the bound is on the rest. Its
file is saved at most once a second while there is more to write, not
once a stack.

Set as top, Remove from stack, a changed order, and opening or closing a
stack are not steps: each is one frame or one stack, and is put back by
hand.
