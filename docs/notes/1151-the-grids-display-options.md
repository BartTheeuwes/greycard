# §1151. The grid's display options (2026-12-30)

Library's grid draws every frame in [the thumbnail cell](988-the-thumbnail-cell.md): a name line above the picture, the picture, and a line below it with the stars, the flag, and a stack's button. The two lines take 38 px of every row. At the default 176 px cell that is a fifth of the row, and someone who is choosing frames by eye, or who rates with the keyboard, has no use for them. The filmstrip already lets its lines be hidden (§1049). The grid now offers the same three choices, and divider lines of its own.

## The options

- **File names** shows or hides the 18 px line above each picture.
- **Ratings and flags** is the filmstrip's three-way choice: **Below the frame** (the 20 px line under the picture), **On the frame** (a badge in the picture's bottom-left corner), or **Hidden**.
- **Edit badges** shows or hides the status icons in the picture's top-right corner.
- **Divider lines** boxes each cell in 1 px lines. Off by default, so the grid looks as it did.

They are reached from a grid cell's right-click menu under **Grid options**, from **View › Grid options**, and from **Settings › Library** under GRID. The words are the filmstrip's own, so the catalog gains one string, "Grid options". Divider lines is the one row the shared components do not hold, since each look places it differently.

The grid's choices are kept apart from the filmstrip's. The two are read at different sizes and for different jobs: a strip under the Loupe is often pared to pictures alone while the grid keeps its names. They are saved as `grid_look` in `settings.json`, beside `strip_look`, read leniently so one bad field costs only itself, and left out of the file while they are the defaults.

The lightbox uses the grid's sheet and does not follow the options. It has its own bare cells and its own badge switch, and its rows keep the pitch they have.

With the line below the picture gone, the cell does what the filmstrip does. A stack's button moves to the picture's bottom-right corner so a stack can still be opened. On the frame, a rating shows as a count and one star (`4★`) with the flag beside it, drawn by `ThumbBadges` and sized by `MarkFit.glyph`. The badge is for reading. Stars and flags are set by the keys, the frame menu, and the filmstrip bar in every placement.

## Divider lines

The cells stand 4 px apart (`grid::GAP`), and that does not change. With the lines on, each cell draws one rectangle with a 1 px border in `Theme.border`, its lines in the middle of the gap on every side. A neighbor's rectangle starts on the same pixel, so two cells share one line and every tile is a closed box, in a short last row and under a heading too. Drawing only the lines between neighbors was the other choice. It leaves the outer cells open on one side, and it needs each cell to know whether a row follows it, which a sheet with headings does not say.

The cell's ground then fills the room inside the lines with square corners: the hover's veil, the selection's grey ground, a color label's tint, and the ends of an open stack's band. A member of an open stack keeps all three inside the cell, as it does without the lines, so the stack's band still shows round it. Rounded corners inside a ruled box would leave slivers of the sheet at each corner. A heading's rule moves onto the top line of the boxes under it and reaches as far as they do, so the two are one line. The ring round a selected picture keeps its radius, because it follows the picture and not the box. The layout takes no part in any of this, so rows and scroll stay where they are when the lines are switched.

## The label is part of the layout

`grid::LABEL` was a constant 38 that the row pitch, the reveal, and the cell all assumed. It is now a field of `grid::Layout`, passed to `Layout::new` and `Layout::square`, and `grid::Look { names, ratings }` works it out from `NAME_LINE` (18) and `RATING_LINE` (20). `cells::Key` carries it, so a layout cached for one label is not handed out for another.

Slint asks Rust for rows through pure callbacks (`grid-max-scroll`, `grid-reveal-to`, `grid-place`, `grid-row-at`, `grid-common-pitch`). Each now takes the label as an argument. The grid's shape argument is a constant, so without the label among the arguments a binding would have no reason to ask again when a line is hidden. The window's `grid-label` is the `GridLook` global's label in the grid and the full 38 px in the lightbox. Rust sets the two line heights on the global at start from its constants, so the numbers live in one place.

## The sheet holds still

Hiding a line shortens every row, and a sheet scrolled a thousand rows down would slide by 18,000 px under the pointer. `browser::relabel` runs when the label changes and moves the scroll with the rows. It shares `GridHold` with `reshape`, which already held the sheet when rows changed height as pictures arrived:

- the selected frame, when its row is on screen, stays at the same height on screen, and is brought back whole if it was whole,
- otherwise the first row on screen stays where it was,
- a sheet at its end stays at its end.

`reshape` was rewritten onto the same struct with no change to what it does.

## What the two looks share

- `look::RatingsAndFlagsDisplay` (Below, Photo, Hidden) is `strip::Ratings` moved into its own module, with the names `settings.json` uses.
- The Slint enum of the same name is in `stores/thumb-look.slint`, renamed from `StripRatings`. `strip_look::ratings_to_ui` and `ratings_from_ui` convert between the two.
- `ThumbLookRows` in `widgets/thumb-look-menu.slint` is the three menu rows. The filmstrip's menu embeds it under its layout rows and the frame menu embeds it under **Grid options**.
- The Settings sheet has one private component for the three rows, used by the Filmstrip page and the Library page. Its `no-lines` reason is how the Filmstrip page greys out File names and Below the frame under Edge-to-edge. The grid never sets it.
- `settings::LookFields` reads either look's fields leniently.

`GridLook` and `StripLook` stay two globals. The filmstrip's also holds its layout, which the grid has no counterpart for.

## Not here

A line of metadata under each tile (pixel size, shutter, aperture, ISO, lens) was asked for alongside these. It needs an index read for every visible cell, which today happens only on hover, and a choice of fields. It is left for its own change.

## Tests

`panel/grid_look/tests.rs` drives the window. It covers row heights for each look, the lightbox's rows, which lines and badges a cell draws, the stack button in every placement, the divider boxes, the scroll hold (top, middle, end, and selected frame off screen), the Settings rows, and the cell's menu. `grid.rs` checks `Look::label` and a layout with no label. `settings.rs` checks the lenient read. `window_fit/menu_bar.rs` checks that **View › Grid options** sets the look and that its checks follow it.
