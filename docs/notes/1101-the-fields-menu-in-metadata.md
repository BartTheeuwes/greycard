# §1101. The Fields menu in METADATA (2026-12-28)

The second step of the IPTC fields (issue 106): the credit a frame has
kept since the first (see "A frame's creator and rights") can be typed,
and METADATA has a menu of which fields it shows. The menu is Alan
Chen's proposal; its name, and choosing in METADATA rather than in
Settings, are as agreed with Jess Olmstead in the issue.

**Four choices.** Default is the section as it was. EXIF is what the
camera wrote, IPTC the words and the credit, and the last is both under
two headings. One choice serves Library, the Loupe, and Info, since it is
one section in three places; the settings keep its key
(`metadata_fields`), and a key this build does not know is Default. The
menu's state and answers are a global of its own (`MetaFields`), read by
the section itself, so the three places pass nothing on.

**The credit's fields are texts like the others.** `meta::Text` has six
more, so they share the title's path: which frames a text is for when the
selection moves under it, Mixed, undo, the queue behind a frame not yet
read. The creators are one field with a semicolon between them, as
Lightroom has it. Undo puts the credit back whole rather than text by
text, so a creator whose name holds a semicolon stays one. The status is
a choice and so a change of its own (`Change::Status`).

**EXIF is the index's.** No file is opened: the rows are what the index
read from each file's head, kept for the session as the camera's position
already was, and asked for only while the menu shows them. A line is
there when any of the files says it, Mixed when they differ. The capture
time has the frame's shift, as on the card, and the position is the one
the frame shows. Author and Copyright are the file's own there, and in
Default the frame's own before the file's, as an export has them.

**EXIF repeats the card.** The card above the section has the camera, the
exposure, and the metering. The list says them again, each with its name:
it is there for whoever asked for it, and Default repeats nothing.

**Not done.** Choosing the fields and keeping sets of them, DNG's own
tags, and the rest of IPTC's fields are later steps.
