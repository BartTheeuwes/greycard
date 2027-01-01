//! Filmstrip row layout math: cell positions and widths for the three layout
//! modes, visible-range queries, reveal scrolling, and scroll preservation when
//! aspect ratios arrive late or the layout changes.
//!
//! Tile layouts add end padding and optional text rows for the file name above
//! and ratings/flags below. `Even` tiles share a uniform landscape width,
//! centering narrower images and letterboxing wider ones. `Shaped` tiles adapt
//! to each image's aspect ratio down to the minimum width required by the text
//! rows. `Fitted` (edge-to-edge) places images side by side with no tile chrome
//! and a thin divider between neighbors.
//!
//! The UI queries these coordinates through `strip-place` and related callbacks
//! so all layout math is unit-tested in Rust.

use crate::grid::UNKNOWN_ASPECT;

/// End padding for tile layouts in logical pixels (`Theme.space-2`).
pub const PAD: f32 = 8.0;
/// Divider width between adjacent cells in all layouts: a drawn border line
/// between tiles, or the strip background between edge-to-edge frames.
pub const DIVIDER: f32 = 1.0;
/// Selection ring inset around a tile's image so the ring and hover highlight
/// hug the thumbnail.
pub const RING: f32 = 2.0;
/// The pictures' height, the row's, until a drag on the strip's top
/// edge sets another: the default the window starts at and a
/// double-click on the edge goes back to.
pub const PHOTO: f32 = 91.0;
/// The least the pictures' height is dragged to, so the names under
/// them stay readable.
pub const LEAST_PHOTO: f32 = 60.0;
/// The narrowest and the widest a picture is drawn, width over height:
/// a frame past either is fitted inside a cell of that shape, so a
/// sliver keeps a cell that can be clicked and a panorama does not
/// take the strip.
pub const NARROWEST: f32 = 0.5;
pub const WIDEST: f32 = 3.0;
/// Minimum tile width when at least one text row is visible, ensuring the
/// bottom row fits both 11 px flags, an open stack control ("1/12"), and five
/// stars (shrinking from 11 px as needed) with 3 px horizontal padding.
/// Shaped tiles hit this floor for frames narrower than 4:3, and even tiles
/// hit it only when the strip is dragged shorter. Narrower images sit centered.
pub const FLOOR: f32 = 124.0;

/// Filmstrip cell layout mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tiling {
    /// Uniform-width tiles sized to a 3:2 landscape frame.
    Even,
    /// Aspect-adapted tiles with a minimum width when text rows are shown.
    #[default]
    Shaped,
    /// Edge-to-edge thumbnails with no tile chrome or text rows.
    Fitted,
}

impl Tiling {
    pub const ALL: [Tiling; 3] = [Tiling::Even, Tiling::Shaped, Tiling::Fitted];

    /// Serialized name in `settings.json`.
    pub const fn name(self) -> &'static str {
        match self {
            Tiling::Even => "even",
            Tiling::Shaped => "shaped",
            Tiling::Fitted => "fitted",
        }
    }

    /// Parse a serialized layout name, returning `None` for unknown values.
    pub fn named(name: &str) -> Option<Tiling> {
        Tiling::ALL.into_iter().find(|t| t.name() == name)
    }
}

/// Geometry-affecting filmstrip appearance options. In `Tiling::Fitted` mode
/// `names` and `ratings` are normalized to `false` so equivalent layouts compare
/// equal in the layout cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub tiling: Tiling,
    /// Top text row showing the filename stem and file kind.
    pub names: bool,
    /// Bottom text row showing stars, flags, and the stack control.
    pub ratings: bool,
    /// Whether the 1 px divider separates adjacent frames.
    pub dividers: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look::start()
    }
}

impl Look {
    /// Construct a layout look, clearing tile-only text rows for `Tiling::Fitted`.
    pub const fn new(tiling: Tiling, names: bool, ratings: bool) -> Self {
        let tiles = !matches!(tiling, Tiling::Fitted);
        Look {
            tiling,
            names: tiles && names,
            ratings: tiles && ratings,
            dividers: true,
        }
    }

    /// Return a copy of this look with divider lines enabled or disabled.
    pub const fn with_dividers(mut self, dividers: bool) -> Self {
        self.dividers = dividers;
        self
    }

    /// Default startup look: flexible-width tiles with both text rows enabled.
    pub const fn start() -> Self {
        Look::new(Tiling::Shaped, true, true)
    }

    /// Edge-to-edge layout with no text rows.
    pub const fn fitted() -> Self {
        Look::new(Tiling::Fitted, false, false)
    }

    const fn is_fitted(self) -> bool {
        matches!(self.tiling, Tiling::Fitted)
    }

    /// Whether a cell displays at least one text row.
    pub const fn lines(self) -> bool {
        self.names || self.ratings
    }

    /// Horizontal end padding for the row and reveal margins.
    pub const fn pad(self) -> f32 {
        if self.is_fitted() { 0.0 } else { PAD }
    }

    /// Horizontal gap between adjacent cells: `DIVIDER` when enabled, else 0.
    pub const fn gap(self) -> f32 {
        if self.dividers { DIVIDER } else { 0.0 }
    }

    /// Selection ring inset around the image (0 in edge-to-edge mode, where the
    /// ring is drawn over the image edge).
    pub const fn ring(self) -> f32 {
        if self.is_fitted() { 0.0 } else { RING }
    }

    /// Minimum tile width when at least one text row is visible.
    const fn floor(self) -> f32 {
        if self.lines() { FLOOR } else { 0.0 }
    }
}

/// Width-to-height ratio clamped to `[NARROWEST, WIDEST]`. Input `aspect` is
/// height/width (non-positive or non-finite values default to `UNKNOWN_ASPECT`).
fn wide(aspect: f32) -> f32 {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        UNKNOWN_ASPECT
    };
    (1.0 / aspect).clamp(NARROWEST, WIDEST)
}

/// Image width in whole logical pixels for `aspect` at row height `photo`.
pub fn photo_width(aspect: f32, photo: f32) -> f32 {
    (photo * wide(aspect)).round()
}

/// Target thumbnail long edge for a strip of height `photo`, never smaller than
/// [`THUMB_WIDTH`](crate::worker::THUMB_WIDTH) so shrinking the strip reuses
/// cached thumbnails.
pub fn render_size(photo: f32) -> u32 {
    crate::grid::render_size(photo / UNKNOWN_ASPECT).max(crate::worker::THUMB_WIDTH)
}

/// Uniform width of an `Even` tile at row height `photo`, respecting [`FLOOR`]
/// when text rows are visible.
pub fn even_width(photo: f32, look: Look) -> f32 {
    (photo_width(UNKNOWN_ASPECT, photo) + 2.0 * RING).max(look.floor())
}

/// Computed cell width and inner image dimensions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub width: f32,
    pub photo: f32,
    pub high: f32,
}

/// Compute cell width and image dimensions for `aspect` at row height `photo`.
/// Images use the full row height except in `Tiling::Even`, where panoramas
/// wider than the tile's inner width are scaled down to fit horizontally.
pub fn cell(aspect: f32, photo: f32, look: Look) -> Cell {
    let at_height = photo_width(aspect, photo);
    let whole = |width| Cell {
        width,
        photo: at_height,
        high: photo,
    };
    match look.tiling {
        Tiling::Fitted => whole(at_height),
        Tiling::Shaped => whole((at_height + 2.0 * RING).max(look.floor())),
        Tiling::Even => {
            let width = even_width(photo, look);
            let room = width - 2.0 * RING;
            if at_height <= room {
                whole(width)
            } else {
                Cell {
                    width,
                    photo: room,
                    high: (room / wide(aspect)).round(),
                }
            }
        }
    }
}

/// The cells of a strip: each one's left edge along the row, from the
/// row's start, its width, and its picture's width and height.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Layout {
    look: Look,
    lefts: Vec<f32>,
    widths: Vec<f32>,
    photos: Vec<f32>,
    highs: Vec<f32>,
}

impl Layout {
    /// `count` cells in `look`, row `i`'s picture of shape
    /// `aspect(i)`, the row `photo` high.
    pub fn new(count: usize, photo: f32, look: Look, aspect: impl Fn(usize) -> f32) -> Self {
        let mut lefts = Vec::with_capacity(count);
        let mut widths = Vec::with_capacity(count);
        let mut photos = Vec::with_capacity(count);
        let mut highs = Vec::with_capacity(count);
        let mut x = look.pad();
        for i in 0..count {
            let c = cell(aspect(i), photo, look);
            lefts.push(x);
            widths.push(c.width);
            photos.push(c.photo);
            highs.push(c.high);
            x += c.width + look.gap();
        }
        Layout {
            look,
            lefts,
            widths,
            photos,
            highs,
        }
    }

    /// How many cells.
    // Public for the binary; nobody asks whether a strip is empty.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.lefts.len()
    }

    /// Row `row`'s cell: its left edge and its width.
    pub fn place(&self, row: i32) -> Option<(f32, f32)> {
        let r = usize::try_from(row).ok()?;
        Some((*self.lefts.get(r)?, self.widths[r]))
    }

    /// Row `row`'s picture in its cell: how far its ring sits in from
    /// the cell's left edge, none when the picture fills the cell, else
    /// half what the tile leaves, in whole pixels so the ring stays
    /// sharp, and the picture's width and height inside the ring.
    pub fn photo(&self, row: i32) -> Option<(f32, f32, f32)> {
        let r = usize::try_from(row).ok()?;
        let (w, p) = (*self.widths.get(r)?, self.photos[r]);
        let inset = ((w - p - 2.0 * self.look.ring()) / 2.0).floor();
        Some((inset, p, self.highs[r]))
    }

    /// The row's length: the last cell's right edge and the pad.
    pub fn length(&self) -> f32 {
        let pad = self.look.pad();
        match (self.lefts.last(), self.widths.last()) {
            (Some(l), Some(w)) => l + w + pad,
            _ => 2.0 * pad,
        }
    }

    /// How far a view `view` wide scrolls along the row.
    pub fn max_scroll(&self, view: f32) -> f32 {
        (self.length() - view).max(0.0)
    }

    /// The rows a view `view` wide scrolled `offset` along shows any of,
    /// first and last; none for an empty strip.
    pub fn shown(&self, offset: f32, view: f32) -> Option<(i32, i32)> {
        let n = self.len();
        if n == 0 {
            return None;
        }
        // The last cell starting at or before the view's left edge,
        // or the next when the edge is in the gap after it.
        let k = self.lefts.partition_point(|&l| l <= offset).max(1) - 1;
        let first = if self.lefts[k] + self.widths[k] <= offset {
            (k + 1).min(n - 1)
        } else {
            k
        };
        // The last cell starting short of the right edge.
        let last = self
            .lefts
            .partition_point(|&l| l < offset + view)
            .max(1)
            .saturating_sub(1)
            .max(first);
        Some((first as i32, last as i32))
    }

    /// The least scroll from `offset` that shows row `row` whole in a
    /// view `view` wide, the pad beside it, held to the row's range.
    pub fn reveal(&self, offset: f32, view: f32, row: i32) -> f32 {
        let Some((left, width)) = self.place(row) else {
            return offset.clamp(0.0, self.max_scroll(view));
        };
        let (right, pad) = (left + width, self.look.pad());
        let wanted = if left - pad < offset {
            left - pad
        } else if right + pad > offset + view {
            right + pad - view
        } else {
            offset
        };
        wanted.clamp(0.0, self.max_scroll(view))
    }

    /// The least scroll from `offset` that shows row `row` whole with a
    /// whole cell either side of it, the one before and the one after,
    /// the pad beyond them, so a step along the row never leaves the
    /// frame chosen at the very edge with nothing of what comes next.
    /// A view too narrow for the three centers the row's cell instead,
    /// as far as the row's range allows; one too narrow for the cell
    /// alone is [`reveal`](Self::reveal)'s. The first and the last row
    /// have only the one neighbor, so they rest against the row's ends.
    pub fn reveal_ahead(&self, offset: f32, view: f32, row: i32) -> f32 {
        let Some((left, width)) = self.place(row) else {
            return offset.clamp(0.0, self.max_scroll(view));
        };
        let (right, pad) = (left + width, self.look.pad());
        if width + 2.0 * pad > view {
            return self.reveal(offset, view, row);
        }
        let from = self.place(row - 1).map_or(left, |(l, _)| l) - pad;
        let to = self.place(row + 1).map_or(right, |(l, w)| l + w) + pad;
        let wanted = if to - from > view {
            (left + right - view) / 2.0
        } else if from < offset {
            from
        } else if to > offset + view {
            to - view
        } else {
            offset
        };
        wanted.clamp(0.0, self.max_scroll(view))
    }

    /// The scroll that puts row `row`'s cell's center at the center of
    /// a view `view` wide, held to the row's range: the frames near
    /// either end rest against it, and a row shorter than the view
    /// does not move. From anywhere, the same.
    pub fn reveal_centered(&self, offset: f32, view: f32, row: i32) -> f32 {
        let wanted = match self.place(row) {
            Some((left, width)) => left + width / 2.0 - view / 2.0,
            None => offset,
        };
        wanted.clamp(0.0, self.max_scroll(view))
    }
}

/// The scroll that keeps a view `view` wide still, scrolled `scroll`
/// along `before`, now the shapes have made it `after`. The selected
/// frame on screen holds its place, else the first frame on screen,
/// so a cell off the left edge that grows or shrinks moves nothing in
/// view; a selected frame that was whole is shown whole again if its
/// own cell grew past an edge. A strip at its start stays there.
pub fn held(before: &Layout, after: &Layout, scroll: f32, view: f32, selected: i32) -> f32 {
    let Some((first, last)) = before.shown(scroll, view) else {
        return 0.0;
    };
    let on_screen = (first..=last).contains(&selected);
    let whole = on_screen && before.reveal(scroll, view, selected) == scroll;
    let anchor = if on_screen { selected } else { first };
    let moved = match (before.place(anchor), after.place(anchor)) {
        (Some((was, _)), Some((now, _))) if scroll > 0.0 => scroll + now - was,
        _ => scroll,
    };
    if whole {
        after.reveal(moved, view, selected)
    } else {
        moved.clamp(0.0, after.max_scroll(view))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANDSCAPE: f32 = 2.0 / 3.0;
    const PORTRAIT: f32 = 1.5;
    const TILES: Look = Look::new(Tiling::Even, true, true);
    const BARE: Look = Look::new(Tiling::Even, false, false);
    const SHAPED: Look = Look::start();
    const FITTED: Look = Look::fitted();

    #[test]
    fn a_picture_takes_its_shape_at_the_rows_height() {
        // 3:2 on its side: 91 high is 136.5 wide, 137 in whole pixels.
        assert_eq!(photo_width(LANDSCAPE, PHOTO), 137.0);
        assert_eq!(photo_width(PORTRAIT, PHOTO), 61.0);
        assert_eq!(photo_width(1.0, PHOTO), 91.0);
        // Not known yet: laid out as the landscape.
        assert_eq!(photo_width(0.0, PHOTO), 137.0);
        assert_eq!(photo_width(f32::NAN, PHOTO), 137.0);
        // A panorama and a sliver are held.
        assert_eq!(photo_width(0.1, PHOTO), 273.0);
        assert_eq!(photo_width(10.0, PHOTO), 46.0);
        // A taller row, a wider picture at its height.
        assert_eq!(photo_width(LANDSCAPE, 180.0), 270.0);
    }

    /// The pool's long edge follows the row's height up past the
    /// default's, and never below it.
    #[test]
    fn a_taller_strip_asks_for_larger_pictures() {
        assert_eq!(render_size(PHOTO), crate::worker::THUMB_WIDTH);
        assert_eq!(render_size(LEAST_PHOTO), crate::worker::THUMB_WIDTH);
        assert_eq!(render_size(160.0), 240);
        assert_eq!(render_size(400.0), crate::grid::MAX_RENDER);
    }

    #[test]
    fn every_even_tile_is_a_landscapes_width_whatever_its_picture() {
        for look in [TILES, Look::new(Tiling::Even, true, false), BARE] {
            for aspect in [LANDSCAPE, PORTRAIT, 1.0, 0.0, 0.1, 10.0] {
                assert_eq!(cell(aspect, PHOTO, look).width, 141.0, "{look:?} {aspect}");
            }
        }
        // A short row's tile holds to the floor its lines need, and
        // with no line is the landscape's alone.
        assert_eq!(even_width(LEAST_PHOTO, TILES), FLOOR);
        assert_eq!(
            even_width(LEAST_PHOTO, Look::new(Tiling::Even, false, true)),
            FLOOR
        );
        assert_eq!(even_width(LEAST_PHOTO, BARE), 94.0);
        assert_eq!(even_width(200.0, TILES), 304.0);
    }

    /// A shaped tile is its picture's and the ring's, or the floor its
    /// lines need: a landscape wide, a portrait and a square the
    /// floor's, and with no line the picture's alone.
    #[test]
    fn a_shaped_tile_takes_its_pictures_width_down_to_the_floor() {
        let at = |aspect| cell(aspect, PHOTO, SHAPED);
        assert_eq!(at(LANDSCAPE).width, 137.0 + 4.0);
        assert_eq!(at(PORTRAIT).width, FLOOR);
        assert_eq!(at(1.0).width, FLOOR);
        assert_eq!(at(10.0).width, FLOOR);
        assert_eq!(at(0.0).width, at(LANDSCAPE).width);
        // A panorama is held to 3:1 and drawn whole.
        assert_eq!(
            (at(0.1).width, at(0.1).photo, at(0.1).high),
            (277.0, 273.0, 91.0)
        );
        assert_eq!((at(PORTRAIT).photo, at(PORTRAIT).high), (61.0, 91.0));
        let bare = Look::new(Tiling::Shaped, false, false);
        assert_eq!(cell(PORTRAIT, PHOTO, bare).width, 65.0);
        assert_eq!(cell(10.0, PHOTO, bare).width, 50.0);
        // A taller row's portrait clears the floor.
        assert_eq!(cell(PORTRAIT, 200.0, SHAPED).width, 133.0 + 4.0);
        // Laid out: the floor's cells and the landscape's, a gap apart.
        let shapes = [LANDSCAPE, PORTRAIT, 1.0];
        let l = Layout::new(shapes.len(), PHOTO, SHAPED, |i| shapes[i]);
        assert_eq!(l.place(0), Some((8.0, 141.0)));
        assert_eq!(l.place(1), Some((150.0, 124.0)));
        assert_eq!(l.place(2), Some((275.0, 124.0)));
        // 61 and the ring in 124: 29.5 a side, 29 in whole pixels.
        assert_eq!(l.photo(1), Some((29.0, 61.0, 91.0)));
        assert_eq!(l.photo(0), Some((0.0, 137.0, 91.0)));
    }

    #[test]
    fn a_tiling_is_kept_by_its_name() {
        for tiling in Tiling::ALL {
            assert_eq!(Tiling::named(tiling.name()), Some(tiling));
            assert_eq!(
                serde_json::to_string(&tiling).unwrap(),
                format!("\"{}\"", tiling.name())
            );
        }
        assert_eq!(Tiling::named("Fitted"), None);
        assert_eq!(Tiling::default(), Tiling::Shaped);
    }

    #[test]
    fn a_tiles_picture_is_the_rows_height_or_the_tiles_width() {
        let at = |aspect| cell(aspect, PHOTO, TILES);
        // At the row's height where that fits the tile's 137.
        assert_eq!((at(LANDSCAPE).photo, at(LANDSCAPE).high), (137.0, 91.0));
        assert_eq!((at(PORTRAIT).photo, at(PORTRAIT).high), (61.0, 91.0));
        assert_eq!((at(10.0).photo, at(10.0).high), (46.0, 91.0));
        // Wider than a landscape: the tile's width, and shorter.
        assert_eq!((at(0.5).photo, at(0.5).high), (137.0, 69.0));
        // A panorama is held to 3:1.
        assert_eq!((at(0.1).photo, at(0.1).high), (137.0, 46.0));
    }

    #[test]
    fn a_fitted_cell_is_its_picture() {
        for (aspect, width) in [
            (LANDSCAPE, 137.0),
            (PORTRAIT, 61.0),
            (1.0, 91.0),
            (0.1, 273.0),
            (10.0, 46.0),
        ] {
            let c = cell(aspect, PHOTO, FITTED);
            assert_eq!((c.width, c.photo, c.high), (width, width, PHOTO));
        }
    }

    /// Fitted has no line to show, so the lines asked of it change
    /// nothing, and the lines put away leave tiles as tiles.
    #[test]
    fn a_look_has_the_room_its_layout_leaves() {
        assert_eq!(Look::start().tiling, Tiling::default());
        assert!(SHAPED.lines() && TILES.lines());
        assert!(Look::new(Tiling::Even, false, true).lines());
        assert!(!BARE.lines() && !FITTED.lines());
        assert_eq!(Look::new(Tiling::Fitted, true, true), FITTED);
        assert_eq!(
            (SHAPED.pad(), SHAPED.gap(), SHAPED.ring()),
            (PAD, DIVIDER, RING)
        );
        assert_eq!(
            (TILES.pad(), TILES.gap(), TILES.ring()),
            (PAD, DIVIDER, RING)
        );
        assert_eq!((BARE.pad(), BARE.gap(), BARE.ring()), (PAD, DIVIDER, RING));
        assert_eq!(
            (FITTED.pad(), FITTED.gap(), FITTED.ring()),
            (0.0, DIVIDER, 0.0)
        );
    }

    #[test]
    fn a_picture_narrower_than_its_tile_sits_centered_in_it() {
        let shapes = [PORTRAIT, LANDSCAPE, 1.0, 10.0, 0.1];
        let l = Layout::new(shapes.len(), PHOTO, TILES, |i| shapes[i]);
        // 61 and the ring in 141: 38 a side.
        assert_eq!(l.photo(0), Some((38.0, 61.0, 91.0)));
        // A landscape fills its tile.
        assert_eq!(l.photo(1), Some((0.0, 137.0, 91.0)));
        assert_eq!(l.photo(2), Some((23.0, 91.0, 91.0)));
        // 46 and the ring in 141: 45.5 a side, 45 in whole pixels.
        assert_eq!(l.photo(3), Some((45.0, 46.0, 91.0)));
        assert_eq!(l.photo(4), Some((0.0, 137.0, 46.0)));
        assert_eq!(l.photo(5), None);
        assert_eq!(l.photo(-1), None);
        // Fitted: no inset on any.
        let l = Layout::new(shapes.len(), PHOTO, FITTED, |i| shapes[i]);
        for (row, &shape) in shapes.iter().enumerate() {
            let wide = photo_width(shape, PHOTO);
            assert_eq!(l.photo(row as i32), Some((0.0, wide, PHOTO)));
        }
    }

    #[test]
    fn tiles_run_from_the_pad_with_a_gap_between() {
        let shapes = [LANDSCAPE, PORTRAIT, 1.0, 0.0];
        let l = Layout::new(shapes.len(), PHOTO, TILES, |i| shapes[i]);
        for row in 0..4 {
            assert_eq!(l.place(row), Some((8.0 + 142.0 * row as f32, 141.0)));
        }
        assert_eq!(l.place(4), None);
        assert_eq!(l.place(-1), None);
        assert_eq!(l.length(), 8.0 + 4.0 * 141.0 + 3.0 * 1.0 + 8.0);
        // Empty: the pads alone.
        let empty = Layout::new(0, PHOTO, TILES, |_| 0.0);
        assert_eq!(empty.length(), 16.0);
        assert_eq!(empty.shown(0.0, 1500.0), None);
        assert_eq!(empty.reveal(40.0, 1500.0, 0), 0.0);
    }

    #[test]
    fn fitted_cells_run_from_the_rows_start_with_a_divider_between() {
        let shapes = [LANDSCAPE, PORTRAIT, 1.0, 0.0];
        let l = Layout::new(shapes.len(), PHOTO, FITTED, |i| shapes[i]);
        assert_eq!(l.place(0), Some((0.0, 137.0)));
        assert_eq!(l.place(1), Some((138.0, 61.0)));
        assert_eq!(l.place(2), Some((200.0, 91.0)));
        assert_eq!(l.place(3), Some((292.0, 137.0)));
        // No pad at either end: the last picture's edge is the row's.
        assert_eq!(l.length(), 429.0);
        let empty = Layout::new(0, PHOTO, FITTED, |_| 0.0);
        assert_eq!(empty.length(), 0.0);
        assert_eq!(empty.shown(0.0, 1500.0), None);
    }

    #[test]
    fn a_scroll_shows_the_cells_it_touches() {
        // Tiles 141 wide at a pitch of 142 from 8.
        let l = Layout::new(100, PHOTO, TILES, |_| PORTRAIT);
        assert_eq!(l.shown(0.0, 1500.0), Some((0, 10)));
        // The left edge in the divider after row 1: row 2 is the first.
        assert_eq!(l.shown(8.0 + 142.0 + 141.5, 300.0).unwrap().0, 2);
        // On row 1's last pixel: still row 1.
        assert_eq!(l.shown(8.0 + 142.0 + 140.5, 300.0).unwrap().0, 1);
        // A right edge on a cell's left edge does not show that cell.
        let left_of_3 = l.place(3).unwrap().0;
        assert_eq!(l.shown(0.0, left_of_3).unwrap().1, 2);
        assert_eq!(l.shown(0.0, left_of_3 + 1.0).unwrap().1, 3);
        // Past the end: the last.
        assert_eq!(l.shown(1e6, 1500.0), Some((99, 99)));
        // Fitted portraits, 61 each at a pitch of 62: a left edge in
        // the divider after row 1 shows row 2 first.
        let l = Layout::new(100, PHOTO, FITTED, |_| PORTRAIT);
        assert_eq!(l.shown(0.0, 1500.0), Some((0, 24)));
        assert_eq!(l.shown(123.5, 300.0).unwrap().0, 2);
        assert_eq!(l.shown(122.5, 300.0).unwrap().0, 1);
    }

    #[test]
    fn a_frame_at_the_right_edge_is_revealed_with_the_pad_beside_it() {
        let l = Layout::new(40, PHOTO, TILES, |_| LANDSCAPE);
        let view = 1050.0;
        // Row 7 runs past the right edge of the view at the start.
        let (left, width) = l.place(7).unwrap();
        assert!(left < view && left + width > view);
        let to = l.reveal(0.0, view, 7);
        assert_eq!(to, left + width + PAD - view);
        // Shown, it stays where it is.
        assert_eq!(l.reveal(to, view, 7), to);
        // Off the left: brought in with the pad before it.
        assert!(l.place(0).unwrap().0 < to);
        assert_eq!(l.reveal(to, view, 0), l.place(0).unwrap().0 - PAD);
        // The last frame: the strip's end.
        assert_eq!(l.reveal(0.0, view, 39), l.max_scroll(view));
        assert_eq!(l.reveal(0.0, view, 0), 0.0);
    }

    /// Mixed widths: portraits at the floor, landscapes, and a
    /// panorama now and then.
    fn mixed() -> Layout {
        Layout::new(40, PHOTO, SHAPED, |i| match i % 5 {
            0 | 3 => PORTRAIT,
            4 => 0.3,
            _ => LANDSCAPE,
        })
    }

    /// Row `row`'s cell whole in a view `view` wide scrolled `s`.
    fn whole(l: &Layout, s: f32, view: f32, row: i32) -> bool {
        let (left, width) = l.place(row).unwrap();
        left >= s && left + width <= s + view
    }

    #[test]
    fn a_step_right_keeps_the_next_frame_whole_in_view() {
        let l = mixed();
        let view = 900.0;
        let mut s = 0.0;
        for row in 0..40 {
            s = l.reveal_ahead(s, view, row);
            assert!(whole(&l, s, view, row), "row {row}");
            if row < 39 {
                assert!(whole(&l, s, view, row + 1), "after {row}");
            }
            if row > 0 {
                assert!(whole(&l, s, view, row - 1), "before {row}");
            }
            // Asked again, it stays.
            assert_eq!(l.reveal_ahead(s, view, row), s);
        }
        assert_eq!(s, l.max_scroll(view));
    }

    #[test]
    fn a_step_left_keeps_the_frame_before_whole_in_view() {
        let l = mixed();
        let view = 900.0;
        let mut s = l.max_scroll(view);
        for row in (0..40).rev() {
            s = l.reveal_ahead(s, view, row);
            assert!(whole(&l, s, view, row), "row {row}");
            if row > 0 {
                assert!(whole(&l, s, view, row - 1), "before {row}");
                // The frame before rests a pad in from the left edge.
                assert!(l.place(row - 1).unwrap().0 - PAD >= s, "{row}");
            }
        }
        assert_eq!(s, 0.0);
    }

    /// A fitted strip has no pad: a step right brings the next frame
    /// in flush with the right edge.
    #[test]
    fn a_fitted_step_right_brings_the_next_frame_in_flush() {
        let l = Layout::new(40, PHOTO, FITTED, |_| LANDSCAPE);
        let view = 900.0;
        let mut s = 0.0;
        for row in 0..39 {
            s = l.reveal_ahead(s, view, row);
            assert!(whole(&l, s, view, row + 1), "after {row}");
        }
        let (left, width) = l.place(39).unwrap();
        assert_eq!(left + width, s + view);
    }

    #[test]
    fn a_frame_in_the_middle_of_the_view_moves_nothing() {
        let l = mixed();
        let view = 1500.0;
        let s = l.place(10).unwrap().0 - 30.0;
        let (first, last) = l.shown(s, view).unwrap();
        // Every frame with whole neighbors on screen leaves the strip be.
        for row in first + 2..=last - 2 {
            assert_eq!(l.reveal_ahead(s, view, row), s, "row {row}");
        }
        // The one at the right edge with its next cut: moved to show it.
        let (left, width) = l.place(last).unwrap();
        let (nl, nw) = l.place(last + 1).unwrap();
        assert!(left < s + view && nl + nw > s + view);
        let to = l.reveal_ahead(s, view, last);
        assert_eq!(to, nl + nw + PAD - view);
        assert!(to > s && left + width <= to + view);
    }

    #[test]
    fn the_first_and_last_frames_rest_against_the_rows_ends() {
        let l = mixed();
        let view = 900.0;
        assert_eq!(l.reveal_ahead(500.0, view, 0), 0.0);
        assert_eq!(l.reveal_ahead(0.0, view, 39), l.max_scroll(view));
        // A row shorter than the view never moves.
        let short = Layout::new(3, PHOTO, SHAPED, |_| LANDSCAPE);
        for row in 0..3 {
            assert_eq!(short.reveal_ahead(0.0, 1500.0, row), 0.0);
        }
        // Rows that are not there: held to the range.
        assert_eq!(l.reveal_ahead(1e6, view, 40), l.max_scroll(view));
        let empty = Layout::new(0, PHOTO, TILES, |_| 0.0);
        assert_eq!(empty.reveal_ahead(40.0, 1500.0, 0), 0.0);
    }

    #[test]
    fn a_view_too_narrow_for_three_centers_the_frame() {
        let l = mixed();
        // Room for a landscape and a pad either side, not for three.
        let view = 300.0;
        for row in 1..39 {
            let (left, width) = l.place(row).unwrap();
            let s = l.reveal_ahead(0.0, view, row);
            if width + 2.0 * PAD > view {
                // A panorama wider than the view: the old reveal's.
                assert_eq!(s, l.reveal(0.0, view, row), "row {row}");
                continue;
            }
            assert!(whole(&l, s, view, row), "row {row}");
            assert_eq!(s, left + width / 2.0 - view / 2.0, "row {row}");
            // From anywhere, the same.
            assert_eq!(l.reveal_ahead(s + 77.0, view, row), s);
        }
        // The ends still rest at the ends.
        assert_eq!(l.reveal_ahead(400.0, view, 0), 0.0);
        assert_eq!(l.reveal_ahead(0.0, view, 39), l.max_scroll(view));
    }

    #[test]
    fn centered_the_selected_frame_sits_mid_view_but_at_the_ends() {
        let l = mixed();
        let view = 900.0;
        let max = l.max_scroll(view);
        for row in 0..40 {
            let (left, width) = l.place(row).unwrap();
            let s = l.reveal_centered(123.0, view, row);
            assert_eq!(s, l.reveal_centered(4000.0, view, row), "row {row}");
            let mid = left + width / 2.0 - view / 2.0;
            if mid <= 0.0 {
                assert_eq!(s, 0.0, "row {row} at the start");
            } else if mid >= max {
                assert_eq!(s, max, "row {row} at the end");
            } else {
                // Its center at the view's, whatever its width.
                assert_eq!(s + view / 2.0, left + width / 2.0, "row {row}");
            }
        }
        // The middle frames are centered, the ends rest at the ends.
        assert_eq!(l.reveal_centered(0.0, view, 0), 0.0);
        assert_eq!(l.reveal_centered(0.0, view, 39), max);
        let (left, width) = l.place(20).unwrap();
        assert_eq!(l.reveal_centered(0.0, view, 20), left + width / 2.0 - 450.0);
        // A row shorter than the view does not move.
        let short = Layout::new(3, PHOTO, SHAPED, |_| LANDSCAPE);
        for row in 0..3 {
            assert_eq!(short.reveal_centered(0.0, 1500.0, row), 0.0);
        }
        // A row that is not there: held to the range.
        assert_eq!(l.reveal_centered(1e6, view, 40), max);
    }

    #[test]
    fn a_fitted_frame_is_revealed_flush_with_the_edge() {
        let shapes = |i: usize| {
            if i.is_multiple_of(3) {
                PORTRAIT
            } else {
                LANDSCAPE
            }
        };
        let l = Layout::new(40, PHOTO, FITTED, shapes);
        let view = 1050.0;
        let row = l.shown(0.0, view).unwrap().1;
        let (left, width) = l.place(row).unwrap();
        assert!(left < view && left + width > view);
        let to = l.reveal(0.0, view, row);
        assert_eq!(to, left + width - view);
        assert_eq!(l.reveal(to, view, 0), 0.0);
    }

    #[test]
    fn a_late_shape_left_of_the_view_keeps_the_view_steady() {
        // Nothing known: every cell the 3:2 landscape's.
        let before = Layout::new(60, PHOTO, FITTED, |_| 0.0);
        let view = 1200.0;
        let scroll = before.place(30).unwrap().0 - 20.0;
        let (first, last) = before.shown(scroll, view).unwrap();
        // Rows 3 and 10, far left of the view, come in as portraits.
        let after = Layout::new(60, PHOTO, FITTED, |i| {
            if i == 3 || i == 10 { PORTRAIT } else { 0.0 }
        });
        // Selected off screen: the first frame on screen holds.
        let to = held(&before, &after, scroll, view, 0);
        let gone = 2.0 * (photo_width(0.0, PHOTO) - photo_width(PORTRAIT, PHOTO));
        assert_eq!(to, scroll - gone);
        for row in first..=last {
            let x = |l: &Layout, s: f32| l.place(row).unwrap().0 - s;
            assert_eq!(x(&after, to), x(&before, scroll), "row {row} moved");
        }
        // Selected on screen: it holds, and so does the rest.
        let to = held(&before, &after, scroll, view, first + 2);
        assert_eq!(to, scroll - gone);
        // A strip at its start stays there.
        assert_eq!(held(&before, &after, 0.0, view, 0), 0.0);
        // Even tiles are one width, so a late shape moves none.
        let before = Layout::new(60, PHOTO, TILES, |_| 0.0);
        let after = Layout::new(60, PHOTO, TILES, |i| if i == 3 { PORTRAIT } else { 0.0 });
        assert_eq!(held(&before, &after, 900.0, view, 0), 900.0);
    }

    #[test]
    fn a_whole_selected_frame_that_grows_past_the_edge_is_shown_whole() {
        // Portraits all; the selected frame is the last whole one on
        // screen and comes in as a panorama.
        let before = Layout::new(60, PHOTO, FITTED, |_| PORTRAIT);
        let view = 700.0;
        let scroll = 0.0;
        let (_, last) = before.shown(scroll, view).unwrap();
        let sel = last - 1;
        assert_eq!(before.reveal(scroll, view, sel), scroll, "whole");
        let grown = |row: i32| {
            Layout::new(60, PHOTO, FITTED, move |i| {
                if i as i32 == row { 0.1 } else { PORTRAIT }
            })
        };
        let after = grown(sel);
        let to = held(&before, &after, scroll, view, sel);
        assert_eq!(to, after.reveal(scroll, view, sel));
        assert!(to > 0.0);
        // Cut at the edge before, it is left where it was.
        let cut = last;
        assert_ne!(before.reveal(scroll, view, cut), scroll);
        assert_eq!(held(&before, &grown(cut), scroll, view, cut), scroll);
    }

    /// Another layout of the same rows: the selected frame on screen
    /// keeps its place, as under a late shape.
    #[test]
    fn a_change_of_look_holds_the_selected_frame_where_it_was() {
        let shapes = |i: usize| {
            if i.is_multiple_of(2) {
                PORTRAIT
            } else {
                LANDSCAPE
            }
        };
        let tiles = Layout::new(200, PHOTO, TILES, shapes);
        let fitted = Layout::new(200, PHOTO, FITTED, shapes);
        let view = 1200.0;
        let sel = 100;
        let scroll = tiles.place(sel).unwrap().0 - 300.0;
        let to = held(&tiles, &fitted, scroll, view, sel);
        assert_eq!(fitted.place(sel).unwrap().0 - to, 300.0);
        let back = held(&fitted, &tiles, to, view, sel);
        assert_eq!(back, scroll);
    }

    #[test]
    fn turning_dividers_off_removes_the_gap_between_cells() {
        for base in [TILES, SHAPED, FITTED] {
            let flush = base.with_dividers(false);
            assert_eq!(flush.gap(), 0.0);
            let l = Layout::new(4, PHOTO, flush, |_| LANDSCAPE);
            let (x0, w0) = l.place(0).unwrap();
            let (x1, _) = l.place(1).unwrap();
            assert_eq!(x1, x0 + w0);
        }
    }

    #[test]
    fn a_strip_of_twenty_thousand_is_laid_out_quickly() {
        let started = std::time::Instant::now();
        for look in [TILES, SHAPED, FITTED] {
            let l = Layout::new(20_000, PHOTO, look, |i| {
                if i.is_multiple_of(4) {
                    PORTRAIT
                } else {
                    LANDSCAPE
                }
            });
            assert_eq!(l.len(), 20_000);
            assert!(l.shown(l.max_scroll(1500.0), 1500.0).unwrap().1 == 19_999);
        }
        assert!(started.elapsed().as_millis() < 50);
    }
}
