# The window's words

Every string the window shows keeps to this page: the words we use,
what each kind of place is called, and how a string is written.
`scripts/ui-words-check.py` checks what a machine can; the rest is
for whoever writes or reviews the string. Log lines are free.

## Words

The word we use, the words we do not, and what it means.

### Things

| Use | Not | Meaning |
|---|---|---|
| frame | photo, image, picture (as a count) | One shot in the library, whatever its files: what is counted, selected, rated, and moved. |
| picture | | A frame's rendered pixels: `Lets the crop reach past the picture...`. |
| file | | The thing on disk: a raw, a JPEG, a sidecar, a .cube. |
| raw | | A frame's raw file: `Beside the raw`. |
| version | virtual copy | A second edit of the same file. |
| original | Original, mid-sentence | The file a version or an export comes from. |
| stack | | Frames grouped under a top frame. |
| collection, smart collection | | A hand-made list, or a saved filter. |
| set | | Only a collection set: `Collection set`. |
| batch | set | One entry of the export queue. |
| edit | | Everything done to a frame, as saved. The commands say settings: `Copy settings`, `Paste settings`, `Sync settings`. |
| sidecar | XMP (but as a format) | The .gcd beside a file. |
| look, preset, style | | A LUT or camera-match rendering; saved settings applied at once; the camera's picture style. |
| profile | | Always qualified: camera, color, lens, monitor, or proof profile. |
| mask, shape | | A mask holds shapes: Linear, Radial, Brush, Subject, Background, Sky, Landscape, Object, People, Luminance, Color, Depth. |
| snapshot, history | | |
| folder | directory | Any folder, the app's own included. |
| library, root, archive | | Everything greycard knows; a top folder of it; a root kept as a backup. |
| backup (noun), Back up (verb) | | |
| catalog | | Only Lightroom's. |
| index | database | The library's records (`database` only for lensfun's). |
| keyword | tag, words | `Name, keyword, or camera:R6 iso>=3200`. |
| rating, stars, flag, label | | A flag is pick, reject, or none; a label is a color. |
| reject, rejects folder | | A frame flagged reject; where rejects are moved. |
| preview | | The camera's embedded JPEG, or a frame's local preview. |
| thumbnail | | The grid's tile picture, and what the kept previews count: `Off. {n} thumbnail from before, {mb} MB.` |
| model | | A downloaded AI model, by name: Subject, Sky, People. |
| queue, job | | The export or move queue; one background run. |
| trash | | The system trash. |
| offline | not reachable, could not be reached | A drive, root, or archive that does not answer. A frame or file that is gone is **missing**. |
| selection, selected | chosen | The grid's selection. Chosen is for a pick in a menu or a chooser: `No folder chosen`. |

### Places and controls

| Kind | What it is | Members |
|---|---|---|
| module | The two workplaces on the left strip | Library, Develop |
| view | A way of showing frames within a module | Grid, Loupe, Compare, Lightbox |
| tab | A page of Develop's right panel | Edit, Effects, Film, Masks, Info |
| tool | Something used on the picture itself | Crop, Retouch, the brush, the droppers |
| section | A folding band inside a panel, its title in capitals | LIGHT, COLOR, CURVES |
| panel | The left and right side areas | left panel, right panel |
| bar | A horizontal row of controls | top bar, filter bar, filmstrip bar |
| strip | The narrow column of buttons at a side of the window | the left strip (modules), the right strip (tools and tabs); together the side strips |
| menu | Anything that opens over the window | Export menu, Settings, the frame menu |

Never pane, sidebar, sheet, or dialog. In a sentence, Library,
Develop, Loupe, and Compare keep their capitals; grid, lightbox, and
filmstrip are lowercase.

### Verbs

| Use | Not | Meaning |
|---|---|---|
| Delete | Remove | The file goes to the trash, or is gone: frames, versions, a look. |
| Remove, removed from | Take out | Out of a list, the file stays: `{n} frame removed from {name}`, from a collection, a stack, or the export queue. |
| Clear | | Empty a value or a list: `Clear the filter`. |
| Forget | | Drop a missing frame from the library's records. |
| Reset, Restore, Bring back | | Back to defaults; back to a kept state; copied back from an archive. |
| Copy, Paste, Sync | | Copy takes the open frame's settings; Paste puts them on the selection; Sync does both. |
| Import, Add | | Copy in from a card or folder, or read a catalog or preset file; take a folder in where it is. |
| Rotate | Turn (for the edit) | Part of the edit; the crop's angle is a rotation. |
| Turn | | View only, not part of the edit: `Turn left`. |
| Fold, Unfold | Collapse, Expand | A section, a stack, the details: `Fold stack`. |
| Show, Hide | | |
| stopped | canceled | A run the user stopped. Canceled is only a chooser closed before anything ran. |
| Close | Leave | `Close lightbox`. |
| beside | next to | `Saved in {} beside each original.` |
| see the log | the log has why | `the look at the archive failed; see the log`. |

A keyword's status line names the change: `added to keywords: {}`,
`removed from keywords: {word}`.

## Style

1. **Sentence case** for labels, buttons, and menu items; a name
   keeps its capital. ✓ `Merge to panorama` ✗ `Merge to Panorama`
2. **A section title is in capitals**, 16 characters at most.
   ✓ `OUTPUT SHARPEN` ✗ `Output sharpen` as a section's title
3. **A status line starts lowercase and has no period.** The same
   words in a menu are a sentence. ✓ `the library index could not be
   read` (status), `The library index could not be read` (menu)
   ✗ `nothing to export.`
4. **Lowercase after a colon**, unless a name follows. ✓ `not
   deleted: {label} is offline` ✗ `Error encountered on the GPU:
   Disabling GPU acceleration`
5. **A control named in a sentence keeps its label's capital.**
   ✓ `turn on With subfolders to see the frames under it`
   ✗ `turn on with subfolders`
6. **greycard is lowercase**, always. ✓ `Support greycard`
   ✗ `Support Greycard`
7. **Three dots, never the `…` character.** ✓ `Counting the
   frames...` ✗ `Making the depth map…`
8. **A command ends with `...` when a menu comes before it acts**,
   and not when it acts at once. ✓ `Delete this look...`, `Merge to
   HDR` ✗ `Merge to HDR...`
9. **Work in progress ends with `...`**; the Jobs list names it
   without. ✓ `Counting the frames...`, `Importing` (Jobs)
   ✗ `Counting the frames`
10. **A label, button, or menu item has no final period.** ✓ `Make
    the thumbnails` ✗ `Make the thumbnails.`
11. **A sentence ends with a period**; two sentences always do.
    ✓ `Off: thumbnails are rebuilt each time.` ✗ `Groups borrow. None
    are skipped`
12. **A confirmation is a question that starts with its button's
    verb.** ✓ `Remove {n} frame from the queue?` after `Remove from
    queue...` ✗ `Take {n} frames out of the queue?`
13. **A hover text is third person**, no period unless it is two
    sentences. ✓ `Stands the crop up, or lays it down` ✗ `Leave hot
    and dead photosites as shot`
14. **A refusal says what did not happen, why, then what to do**,
    joined by `:` and `;`, the next step a lowercase imperative.
    ✓ `not deleted: {label} is offline; try again when it is back`
    ✗ `the move stopped on an error`
15. **No "Error", no codes, no prefixes.** The system's own reason
    comes through `{why}` or `{e}`. ✓ `The fit stopped: {why}`
    ✗ `Error encountered on the GPU again: GPU acceleration stays off`
16. **Diagnostics, timings, and modes go to the log**, and the
    window says `see the log`. ✓ `the rejects' job stopped without a
    report; see the log` ✗ `the indexer panicked: {}`
17. **No "you" or "your."** The thing is the subject. ✓ `This is
    the latest version` ✗ `You have the latest version`
18. **No contractions.** ✓ `Do not ask again` ✗ `Don't ask again`
19. **No exclamation marks, and no please, simply, just, sorry, or
    successfully.** ✓ `Alt to move that end` ✗ `Alt to move just
    that end`
20. **American spelling, "grey" excepted.** ✓ `Dark grey`, `canceled`
    ✗ `gray`, `cancelled`
21. **The Oxford comma.** ✓ `Filter the folder by rating, flag,
    label, name, or keyword` ✗ `Filter the folder by rating, flag,
    label or words`
22. **A count is `{n}` with a plural form.** ✓ `{n} frame` / `{n}
    frames` ✗ `; the {n} with an adaptive setting on are left out`
23. **Placeholders are named** when a string has two or more.
    ✓ `{done} of {total}` ✗ `{} of {} frames`
24. **A literal brace is doubled.** ✓ `{{file}}` ✗ `{file}` meant
    as text
25. **Whole sentences, not pieces glued at run time**: a translator
    cannot reorder pieces. ✓ `{name} is offline; nothing was copied`
    ✗ `; {n} not found` glued onto another line
26. **A unit after a space; percent without.** ✓ `{size} MB`,
    `{seconds} s`, `{pct}%` ✗ `{size}MB`
27. **`×` for dimensions, words for ranges, ` · ` between facts,
    ` — ` before an aside.** ✓ `{w} × {h}`, `{done} of {total}`
    ✗ `Vectorscope 2x zoom`, `{day} - {weekday}`
28. **Straight double quotes around a name the user typed.**
    ✓ `There is a look called "{new}" already.` ✗ `‘{new}’`
29. **Keys by their label**, chords in the order Ctrl, Alt, Shift,
    key; the Mac in prose as `Alt (Option on a Mac)`. ✓ `Ctrl+Shift+E`
    ✗ `Shift+Ctrl+E`
30. **A setting's label says what is on; the line under it is a
    sentence.** ✓ `Check for a new version at launch` / `Once a day;
    sends only the version number.` ✗ `Update check`
31. **A msgctxt where one English word is two things.** ✓ `@tr("zoom"
    => "Fit")` ✗ a bare `Reset` beside a bare `Reset` that means
    something else
32. **A translator comment says where, then what**, on the line above
    the string. ✓ `// Export menu: a heading over a group of rows`
    ✗ `// heading`
33. **Within the ceilings**: a section title 16 characters, a label
    of four words or fewer 28, a confirmation 60, a status line 100,
    a sentence or hover text 150. German runs about 30% longer.

## The checker

```sh
python3 scripts/ui-words-check.py                 # strings new or changed since origin/master
python3 scripts/ui-words-check.py --base <ref>    # ... since another ref
python3 scripts/ui-words-check.py --all           # every string
python3 scripts/ui-words-check.py --self-test     # the checks on small cases
```

It reads the strings the source marks (`@tr`, `tr!`), on both sides,
so it needs no catalog refresh. It has two tiers:

- **Errors** fail the run, and CI on a pull request. Only checks with
  no false hit on the whole catalog: photo, image, directory,
  virtual copy, tag, pane, sidebar, sheet, dialog, and `the log has`;
  "you"; contractions; `…` and `!`; please, simply, sorry, and
  successfully; British spelling; curly quotes; `x` for `×`, a spaced
  hyphen, or `–`; greycard's case; chord order; and a period after a
  status line.
- **Warnings** print, and show on a pull request as annotations, but
  never fail: the Oxford comma, sentence case, the case after a
  colon, sentences without a period, hover texts with one, log words,
  command-line flags, plurals, placeholders, missing translator
  context, near duplicates, length, the other words in the "Not"
  columns (next to, could not be reached, collapse, take out, chosen
  frames, just), and the kinds of places (a "Library view", a "Loupe
  mode").

Placeholders, translator context, and near duplicates are judged on
new strings only; the catalog splits on them today.

A string that is right but flagged goes in
`scripts/ui-words-allow.txt`, one line: the check, the string exactly,
and why. It is for false hits and rare agreed exceptions, not for a
word we have not settled: raise that in the pull request.
