# §986. The part sweep only in greycard's folders

At every start the editor and the command line sweep the user's model
store on a thread of their own (`Store::sweep_user_in_background`):
a `.part`, `.moving`, or `.moving-old` file no fetch or move has
touched for 30 days is removed (`Store::sweep_parts`). It looked in
every folder directly under the store's root.

The store's folder can be any folder the user chooses: in Settings ›
Models › Choose…, or as `models_folder` in `settings.json`. Choose
`~/Downloads`, and every start removed the old `.part` files a browser
left in its subfolders, and anything else of another program's under
those names. None of them were greycard's.

**Two checks now stand before a file is removed.**

- **The folder is greycard's.** The cache's store
  (`<cache>/greycard/models`) is, by its path: greycard names it and
  makes it, and nothing else writes there, so it carries no mark and
  needs none. A chosen folder is greycard's when it holds the mark,
  `.greycard-models` (`Store::mark`), written when the folder is
  chosen in Settings and when a move into it lands. A chosen folder
  without the mark is not swept at all, and the log says so once a
  start. `Store::found` takes a folder that holds anything of the
  models' as the one chosen too, but that only says something is
  there, not that greycard was pointed there, so the sweep asks for
  the mark alone.
- **The subfolder is one greycard makes.** The mark is not enough on
  its own: choosing `~/Downloads` in Settings marks it. So only the
  folders greycard writes parts and a move's files into are looked
  in: each model's folder in the registry, each CPU-only runtime's,
  and each retired model's (`RETIRED`), whose parts no fetch will
  resume. A link in their place is not followed, as before. Any other
  subfolder is left alone, whatever is in it.

**What the sweep leaves.** A folder set by hand in `settings.json`
and used only from the command line has no mark until it is chosen
once in Settings, and its old parts stay until then. A part in the
folder of a model that left the registry without a line in `RETIRED`
stays too; a model retired lists its files there already, so its
folder is known. A move's aside of a record at the store's root, and
a part deeper than one folder down, were never swept, and are not.
