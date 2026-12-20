//! The lightbox: the grid over the view it shows (a collection in its
//! own order, the folder as the filter leaves it), with everything that
//! gets in the way of judging a set whole taken out, and each tile the
//! picture an export of the frame will be.
//!
//! The layout is the grid's own (`grid`), at a cell this module works
//! out from how many tiles go across. The pictures are not the grid's
//! thumbnails, which stop at 360 and are the camera's JPEG until the
//! edit's are kept: each tile has its own, made for its size on the
//! culling loupe's decode threads (`cull::Prefetcher`, a second one of
//! the lightbox's own) and read from the same cache.
//!
//! Which picture a tile shows:
//! - A frame with an edit (held as edited, as the strip's pencil and its
//!   picture are): the picture of its edit, the 2048 one shrunk to the
//!   tile when it is kept, else the largest of the made sizes kept. With
//!   none kept the tile stays dark and waits: the thumbnails' pool makes
//!   the edit's pictures behind the tiles' thumbnails, and a frame kept
//!   is asked for again. Never the camera's JPEG.
//! - A frame without one: the camera's JPEG, which is what a frame with
//!   no edit shows everywhere (the strip, the grid, the culling loupe),
//!   at the tile's size; or its local preview where its root is out of
//!   reach.
//!
//! Nothing here develops.

use std::collections::{HashMap, HashSet};

use slint::{ComponentHandle, Model};

use crate::cull::{self, Loaded, Preview, Want};
use crate::edited_pictures::BIG;
use crate::panel::browser::{row_of, thumb_turns};
use crate::versions::Key;
use crate::worker::Worker;
use crate::{App, STATE, State, cells, grid};
use greycard_library::thumbs::Thumb;

// What a tile shows, worked out on culling's decode threads, in the
// library beside them; named here for the tests.
#[cfg(test)]
use crate::cull::lightbox::{fetch, kept_order};
#[cfg(test)]
use crate::edited_pictures::Edited;
#[cfg(test)]
use std::sync::Arc;

/// The fewest tiles across: two, side by side, is the closest look the
/// lightbox gives; the loupe is one key away for one alone.
pub const FEWEST: i32 = 2;
/// The most: a handful. More is the grid's job.
pub const MOST: i32 = 6;
/// Across when the lightbox opens.
pub const ACROSS: i32 = 4;
/// The smallest a tile gets on a window too narrow for the tiles asked.
const LEAST: f32 = 48.0;

/// The picture sizes a tile asks for, on the long edge in physical
/// pixels: the least that covers the tile. A few sizes rather than the
/// tile's own, so a window dragged a little wider does not remake every
/// picture.
pub const SIZES: [u32; 7] = [256, 384, 512, 768, 1024, 1536, BIG];

/// A tile's side for `across` tiles over a sheet `width` wide: the
/// grid's padding and gaps kept, the rest shared out, so the grid's own
/// `columns` gives `across` back. Held to [`FEWEST`] and [`MOST`].
pub fn cell(width: f32, across: i32) -> f32 {
    let across = across.clamp(FEWEST, MOST) as f32;
    let room = width - 2.0 * grid::PAD + grid::GAP;
    if !room.is_finite() || room <= 0.0 {
        return LEAST;
    }
    (room / across - grid::GAP).floor().max(LEAST)
}

/// A count read from the settings file, held to [`FEWEST`] and [`MOST`].
pub fn held(across: i32) -> i32 {
    across.clamp(FEWEST, MOST)
}

/// Across after a step toward larger tiles (`by` positive, fewer
/// across) or smaller ones.
pub fn step(across: i32, by: i32) -> i32 {
    (across - by).clamp(FEWEST, MOST)
}

/// Where `across` sits on the tile size slider: the most tiles across
/// (the smallest) at 0, the fewest (the largest) at 1.
pub fn slider_at(across: i32) -> f32 {
    (MOST - held(across)) as f32 / (MOST - FEWEST) as f32
}

/// The tiles across at a place on the slider: the nearest count.
pub fn slider_across(at: f32) -> i32 {
    let at = if at.is_finite() {
        at.clamp(0.0, 1.0)
    } else {
        0.0
    };
    MOST - (at * (MOST - FEWEST) as f32).round() as i32
}

/// The size to ask for a tile's picture at: the tile's box is the cell
/// and the room a name would take under it, which a tall frame fills,
/// in physical pixels; the least of [`SIZES`] that covers it.
pub fn picture_size(cell: f32, scale: f32) -> u32 {
    let need = ((cell + grid::LABEL) * scale.max(0.1)).ceil();
    if !need.is_finite() {
        return BIG;
    }
    let need = need.max(1.0) as u32;
    SIZES.iter().copied().find(|&s| s >= need).unwrap_or(BIG)
}

/// A picture in hand: as it was made, the camera's way up, RGB, and
/// the image drawn from it, turned as its frame is turned, made once a
/// turn rather than on every look.
struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
    /// The size it was asked for at; another than the lightbox's has it
    /// asked for again, and it stays drawn, stretched, until that lands.
    /// Zero for a frame whose pictures have changed since.
    size: u32,
    /// The image, and the turn it was made at.
    image: Option<((u8, bool), slint::Image)>,
}

impl Picture {
    /// From a decode's RGBA, no larger than half again `size`: a local
    /// preview comes at its own 2048 whatever the tile.
    fn of(preview: &Preview, size: u32) -> Self {
        let mut rgb = Vec::with_capacity(preview.rgba.len() / 4 * 3);
        for px in preview.rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&px[..3]);
        }
        let thumb = Thumb {
            width: preview.width,
            height: preview.height,
            rgb,
        };
        let thumb = if preview.width.max(preview.height) > size + size / 2 {
            crate::edited_pictures::shrunk(&thumb, size)
        } else {
            thumb
        };
        Self {
            width: thumb.width,
            height: thumb.height,
            rgb: thumb.rgb,
            size,
            image: None,
        }
    }

    /// The image at `turns`, made only when the turn is another than the
    /// last one's.
    fn image(&mut self, turns: (u8, bool)) -> slint::Image {
        if let Some((at, image)) = &self.image
            && *at == turns
        {
            return image.clone();
        }
        let (w, h, rgb) = greycard_edit::geometry::turn_pixels(
            self.width,
            self.height,
            &self.rgb,
            turns.0,
            turns.1,
        );
        let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(w, h);
        buf.make_mut_bytes().copy_from_slice(&rgb);
        let image = slint::Image::from_rgb8(buf);
        self.image = Some((turns, image.clone()));
        image
    }
}

/// The lightbox while it is on: the pictures of the tiles it has cells
/// for, and what it knows of the rest of them.
pub(crate) struct Lightbox {
    /// The size the pictures are asked for at now.
    size: u32,
    /// The grid's cells, first row and how many, when last looked.
    window: (usize, usize),
    pictures: HashMap<Key, Picture>,
    /// Frames whose edit has no picture kept yet: asked for again when
    /// one is. A picture of one in hand (its edit before a sync) stays
    /// up, dimmed.
    waiting: HashSet<Key>,
    /// Frames no picture could be had of.
    failed: HashSet<Key>,
}

impl Lightbox {
    fn new() -> Self {
        Self {
            size: 0,
            window: (0, 0),
            pictures: HashMap::new(),
            waiting: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    /// Whether a tile's picture of the file's own frame at `path` is in
    /// hand, for the tests.
    #[cfg(test)]
    pub(crate) fn has(&self, path: &std::path::Path) -> bool {
        self.pictures.contains_key(&Key::file(path))
    }

    /// Whether the file's own frame at `path` waits for its edit's
    /// picture, for the tests.
    #[cfg(test)]
    pub(crate) fn waits(&self, path: &std::path::Path) -> bool {
        self.waiting.contains(&Key::file(path))
    }
}

/// The rows the lightbox has tiles for: the grid's cells, held to the
/// list.
fn rows(st: &State, window: (usize, usize)) -> std::ops::Range<usize> {
    let end = (window.0 + window.1).min(st.views.shown.len());
    window.0.min(end)..end
}

/// Put cell `file`'s picture on its row, turned as its thumbnail is,
/// and whether it waits for its edit's; or take the row's off when
/// there is none in hand. A row that already says so is not written.
pub(crate) fn show(st: &mut State, app: &App, cell: usize) {
    if st.culling.lightbox.is_none() {
        return;
    }
    let Some(row) = row_of(st, cell) else {
        return;
    };
    let Some(path) = st.key_of(cell) else {
        return;
    };
    let turns = thumb_turns(st, app, cell);
    let model = app.get_thumbs();
    let Some(mut t) = model.row_data(row) else {
        return;
    };
    let Some(lb) = st.culling.lightbox.as_mut() else {
        return;
    };
    let pending = lb.waiting.contains(&path);
    let big = lb.pictures.get_mut(&path).map(|p| p.image(turns));
    if big.is_none() && t.big.size().width == 0 && t.pending == pending {
        return;
    }
    t.big = big.unwrap_or_default();
    t.pending = pending;
    model.set_row_data(row, t);
}

/// Take the pictures off rows `range` of the list.
fn clear_rows(app: &App, range: std::ops::Range<usize>) {
    let model = app.get_thumbs();
    for row in range {
        if let Some(mut t) = model.row_data(row)
            && (t.big.size().width > 0 || t.pending)
        {
            t.big = slint::Image::default();
            t.pending = false;
            model.set_row_data(row, t);
        }
    }
}

/// The lightbox follows the grid's cells: the pictures of rows that
/// left them are let go, those in hand put on the rows that came in (or
/// on a row that lost its picture to a new list), and the rest asked
/// for, the rows on screen first. Rows that stayed are not touched: this
/// runs on every scroll and arrow. A tile grown or shrunk past its
/// pictures' size keeps them drawn until the new size lands.
pub(crate) fn refresh(st: &mut State, app: &App) {
    let size = picture_size(app.get_tile_cell(), app.window().scale_factor());
    let window = cells::window(app, cells::View::Grid);
    let Some(lb) = st.culling.lightbox.as_mut() else {
        return;
    };
    let was = lb.window;
    lb.window = window;
    if size != lb.size {
        lb.size = size;
        lb.failed.clear();
    }
    let now = rows(st, window);
    let before = rows(st, was);
    for r in before.clone().filter(|r| !now.contains(r)) {
        clear_rows(app, r..r + 1);
    }
    let paths: HashSet<Key> = now
        .clone()
        .filter_map(|r| st.key_of(st.views.shown[r]))
        .collect();
    if let Some(lb) = st.culling.lightbox.as_mut() {
        lb.pictures.retain(|p, _| paths.contains(p));
        lb.waiting.retain(|p| paths.contains(p));
    }
    let model = app.get_thumbs();
    for r in now {
        let f = st.views.shown[r];
        // A row that does not say what the lightbox holds of its frame
        // (a new list's row, which has neither its picture nor its
        // Developing word): put right, whether or not it was in the
        // window before.
        let stale = st.culling.lightbox.as_ref().is_some_and(|lb| {
            let Some(path) = st.key_of(f) else {
                return false;
            };
            model.row_data(r).is_some_and(|t| {
                (t.big.size().width == 0 && lb.pictures.contains_key(&path))
                    || t.pending != lb.waiting.contains(&path)
            })
        });
        if !before.contains(&r) || stale {
            show(st, app, f);
        }
    }
    want(st);
}

/// A tile's want of frame `frame` (cell `f`) at `size`, by its `plan`:
/// the local preview alone, or the file, the camera's JPEG beside the
/// raw (`picture`) read in place of the raw's own preview as the loupe
/// reads it; none for a frame out of reach.
fn tile_want(
    f: usize,
    frame: &crate::versions::Key,
    size: u32,
    plan: cull::Plan,
    picture: Option<std::path::PathBuf>,
) -> Option<Want> {
    let want = match plan {
        cull::Plan {
            preview: Some(key),
            file: false,
        } => Want::local(f, frame.path.clone(), size, key),
        cull::Plan { file: false, .. } => return None,
        _ => Want::of_file(f, frame.path.clone(), size).with_picture(picture),
    };
    Some(Want {
        lightbox: true,
        develop: true,
        ..want.of_version(frame.version.clone())
    })
}

/// Ask for the pictures the tiles do not have at the size they want:
/// the rows on screen first, then the rows of the margin. Only the
/// window's rows, so nothing about the screen is read here.
fn want(st: &mut State) {
    let Some(lb) = st.culling.lightbox.as_ref() else {
        return;
    };
    let now = rows(st, lb.window);
    let shown: Vec<usize> = match st.views.grid_shown {
        Some((a, b)) => (a.max(0) as usize..=b.max(0) as usize)
            .filter(|r| now.contains(r))
            .collect(),
        None => Vec::new(),
    };
    let order = shown
        .iter()
        .copied()
        .chain(now.filter(|r| !shown.contains(r)));
    let mut wants = Vec::new();
    let mut out_of_reach = Vec::new();
    for r in order {
        let f = st.views.shown[r];
        let Some(frame) = st.key_of(f) else {
            continue;
        };
        let had = lb.pictures.get(&frame).is_some_and(|p| p.size == lb.size);
        if had || lb.failed.contains(&frame) || lb.waiting.contains(&frame) {
            continue;
        }
        let plan = crate::panel::cull::loupe_plan(st, f);
        let picture = crate::panel::cull::companion_picture(&st.views.companions, &frame.path);
        match tile_want(f, &frame, lb.size, plan, picture) {
            Some(want) => wants.push(want),
            None => out_of_reach.push(frame),
        }
    }
    if let Some(lb) = st.culling.lightbox.as_mut() {
        lb.failed.extend(out_of_reach);
    }
    if let Some(fetch) = st.culling.lightbox_fetch.as_ref() {
        fetch.want(wants);
    }
}

/// A frame's pictures may have changed (its edit's were kept, or it was
/// saved or synced): the tile's is asked for again, and the one it has
/// stays up meanwhile.
pub(crate) fn forget(st: &mut State, cell: usize) {
    let Some(path) = st.key_of(cell) else {
        return;
    };
    let Some(lb) = st.culling.lightbox.as_mut() else {
        return;
    };
    if let Some(p) = lb.pictures.get_mut(&path) {
        p.size = 0;
    }
    lb.waiting.remove(&path);
    lb.failed.remove(&path);
    want(st);
}

/// A tile's picture from its decode thread, on the window's.
pub(crate) fn deliver(app: &App, loaded: Loaded) {
    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    take(&mut state.borrow_mut(), app, loaded);
}

/// A tile's picture, or word that there is none yet or none at all, put
/// on its row.
pub(crate) fn take(st: &mut State, app: &App, loaded: Loaded) {
    let (file, path) = match &loaded {
        Loaded::Ok { file, frame, .. }
        | Loaded::Failed { file, frame, .. }
        | Loaded::NoPreview { file, frame } => (*file, frame.clone()),
    };
    // A picture of a list since replaced, or renumbered under it, would
    // land on a stranger's cell: only its own frame's.
    if st.key_of(file).as_ref() != Some(&path) {
        return;
    }
    let in_window = row_of(st, file).is_some_and(|r| {
        st.culling
            .lightbox
            .as_ref()
            .is_some_and(|lb| rows(st, lb.window).contains(&r))
    });
    let Some(lb) = st.culling.lightbox.as_mut() else {
        return;
    };
    match loaded {
        Loaded::Ok { size, preview, .. } => {
            if size != lb.size || !in_window {
                return;
            }
            lb.waiting.remove(&path);
            lb.pictures.insert(path, Picture::of(&preview, size));
        }
        Loaded::NoPreview { .. } => {
            // An edit with no picture kept yet: a picture the tile had
            // (the edit before a sync) stays up, dimmed, until the new
            // one is kept; a tile with none says it is being made.
            lb.waiting.insert(path);
        }
        Loaded::Failed { message, .. } => {
            tracing::debug!("lightbox {}: {message}", path.said());
            lb.failed.insert(path);
        }
    }
    show(st, app, file);
}

/// Into the lightbox, or out of it: its decode threads made the first
/// time, its pictures let go on the way out.
fn changed(st: &mut State, app: &App, worker: &Worker) {
    if app.get_lightbox() {
        if st.culling.lightbox_fetch.is_none() {
            let app_weak = app.as_weak();
            let fetch = cull::Prefetcher::new(move |loaded| {
                let app_weak = app_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = app_weak.upgrade() {
                        deliver(&app, loaded);
                    }
                });
            });
            fetch.set_previews(worker.previews());
            st.culling.lightbox_fetch = Some(fetch);
        }
        if st.culling.lightbox.is_none() {
            st.culling.lightbox = Some(Lightbox::new());
        }
        refresh(st, app);
    } else if let Some(lb) = st.culling.lightbox.take() {
        let end = (lb.window.0 + lb.window.1).min(app.get_thumbs().row_count());
        clear_rows(app, lb.window.0.min(end)..end);
        if let Some(fetch) = st.culling.lightbox_fetch.as_ref() {
            fetch.want(Vec::new());
        }
    }
    crate::panel::browser::previews_ahead(st, worker);
}

pub(crate) fn install(app: &App, state: &std::rc::Rc<crate::Shared>, worker: &std::rc::Rc<Worker>) {
    app.on_lightbox_cell(cell);
    {
        let app_weak = app.as_weak();
        app.on_lightbox_zoom(move |by| {
            if let Some(app) = app_weak.upgrade() {
                app.set_lightbox_across(step(app.get_lightbox_across(), by));
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_lightbox_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                changed(&mut state.borrow_mut(), &app, &worker);
            }
        });
    }
}

#[cfg(test)]
mod bar;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A raw with the camera's JPEG beside it takes its tile from the
    /// JPEG, as the loupe does, though the raw carries no preview: no
    /// develop is made of it. The local preview's want reads no file,
    /// so it names no JPEG.
    #[test]
    fn a_pair_s_tile_is_the_jpeg_beside_the_raw() {
        cull::record_develops();
        let dir = crate::testing::scratch_dir("lightbox-pair");
        let raw = dir.join("P1.dng");
        crate::testing::linear_dng(&raw, 96, 64, "Greycard", "Test Body");
        let jpeg = dir.join("P1.JPG");
        image::RgbImage::from_pixel(96, 64, image::Rgb([200, 120, 40]))
            .save(&jpeg)
            .unwrap();
        let frame = crate::versions::Key {
            path: raw.clone(),
            version: None,
            name: None,
        };
        let file = cull::Plan {
            preview: None,
            file: true,
        };
        let want = tile_want(0, &frame, 512, file, Some(jpeg.clone())).unwrap();
        assert_eq!(want.picture.as_deref(), Some(jpeg.as_path()));
        let got = std::cell::RefCell::new(Vec::new());
        fetch(&want, None, &|l| got.borrow_mut().push(l));
        let [Loaded::Ok { preview, .. }] = &got.into_inner()[..] else {
            panic!("the tile's picture");
        };
        assert!(preview.companion && !preview.developed);
        assert!(!cull::developed().contains(&raw), "no develop of the raw");
        let local = cull::Plan {
            preview: Some(("ab".repeat(32), 7)),
            file: false,
        };
        let want = tile_want(0, &frame, 512, local, Some(jpeg)).unwrap();
        assert!(want.picture.is_none());
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_tiles_go_across_as_asked_and_fill_the_sheet() {
        for width in [900.0, 1280.0, 1500.0, 1920.0, 2560.0] {
            for across in FEWEST..=MOST {
                let c = cell(width, across);
                assert_eq!(grid::columns(width, c), across, "{width} {across}");
                // The row, its gaps and its padding, within a tile's
                // pitch of the sheet: no column left over.
                let row = 2.0 * grid::PAD + across as f32 * (c + grid::GAP) - grid::GAP;
                assert!(
                    row <= width && width - row < across as f32,
                    "{width} {across}"
                );
            }
        }
        // Held to the range.
        assert_eq!(cell(1500.0, 1), cell(1500.0, FEWEST));
        assert_eq!(cell(1500.0, 40), cell(1500.0, MOST));
        assert_eq!(cell(0.0, 4), LEAST);
    }

    #[test]
    fn plus_is_fewer_larger_tiles_and_the_steps_stop() {
        assert_eq!(step(4, 1), 3);
        assert_eq!(step(4, -1), 5);
        assert_eq!(step(FEWEST, 1), FEWEST);
        assert_eq!(step(MOST, -1), MOST);
        assert!(cell(1500.0, step(4, 1)) > cell(1500.0, 4));
    }

    /// The slider's place for each count across and back: the most
    /// across at the left, the fewest at the right, the nearest count
    /// between.
    #[test]
    fn the_slider_runs_from_the_most_across_to_the_fewest() {
        assert_eq!(slider_at(MOST), 0.0);
        assert_eq!(slider_at(FEWEST), 1.0);
        for across in FEWEST..=MOST {
            assert_eq!(slider_across(slider_at(across)), across);
        }
        assert_eq!(slider_across(0.3), MOST - 1);
        assert_eq!(slider_across(0.45), ACROSS);
        assert_eq!(slider_across(-1.0), MOST);
        assert_eq!(slider_across(2.0), FEWEST);
        assert_eq!(slider_across(f32::NAN), MOST);
        assert_eq!(slider_at(99), 0.0, "held to the range");
    }

    #[test]
    fn a_tile_asks_for_the_least_size_that_covers_it() {
        // Four across a 1500 window: 351 and the lines' room, 389, so
        // 512.
        assert_eq!(picture_size(351.0, 1.0), 512);
        // On a screen at twice the scale: 778, so 1024.
        assert_eq!(picture_size(351.0, 2.0), 1024);
        // A slightly smaller tile is covered by 384 and 768.
        assert_eq!(picture_size(340.0, 1.0), 384);
        assert_eq!(picture_size(340.0, 2.0), 768);
        // Two across a 2560 window at 2: 2048 and no more.
        assert_eq!(picture_size(1250.0, 2.0), BIG);
        assert_eq!(picture_size(f32::INFINITY, 1.0), BIG);
    }

    use crate::testing::{folder, state_for, window};

    /// The window's settle after a change: its `changed` handlers run,
    /// and the sheet lays out and says what it shows.
    fn settle(app: &App) {
        slint::platform::update_timers_and_animations();
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
        slint::platform::update_timers_and_animations();
    }

    /// A key, and the window settled after it.
    fn press(app: &App, key: impl Into<slint::SharedString>) {
        crate::testing::press(app, key);
        settle(app);
    }
    use slint::platform::{Key, WindowEvent};

    /// A window of `count` frames laid out at 1500 by 950, wired as a
    /// session wires it, the first frame chosen and the panes showing.
    fn lightbox_window(count: usize) -> (App, std::rc::Rc<crate::Shared>) {
        let app = window(count);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(count));
        app.set_left_hidden(false);
        app.set_right_hidden(false);
        app.set_strip_hidden(false);
        app.invoke_select(0);
        settle(&app);
        (app, state)
    }

    /// How many cells, the grid's and the strip's, carry f03.CR3's
    /// name: data, the test window's own name for the frame.
    fn f03_cells(app: &App) -> usize {
        ["GridSheet::cell", "Filmstrip::cell"]
            .into_iter()
            .flat_map(|id| crate::testing::all_by_id(app, id))
            .filter(|e| e.accessible_label().is_some_and(|l| l == "f03.CR3"))
            .count()
    }

    /// How many of the cells' rating badges, the grid's, the
    /// lightbox's, and the strip's, are drawn and say what they show.
    /// The viewport's badge under the sheet is not a cell's.
    fn drawn_badges(app: &App) -> usize {
        [
            "GridSheet::cell-stars",
            "GridSheet::tile-badges",
            "Filmstrip::cell-stars",
        ]
        .into_iter()
        .flat_map(|id| crate::testing::all_by_id(app, id))
        .filter(|e| e.accessible_label().is_some_and(|l| !l.is_empty()))
        // Drawn: a cell's stars take no room while they show none.
        .filter(|e| e.size().width > 0.0)
        .count()
    }

    fn with_modifier(app: &App, key: Key, f: impl FnOnce()) {
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        f();
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    }

    /// L puts the panes away and opens the lightbox over the grid;
    /// Escape leaves it to the grid with the panes as they were, and so
    /// does G; L from the grid comes back, and L again leaves.
    #[test]
    fn l_enters_and_escape_or_g_leaves_to_the_grid_with_the_panes_back() {
        let (app, state) = lightbox_window(11);
        assert!(!app.get_grid_open());
        press(&app, "l");
        assert!(app.get_lightbox() && app.get_grid_open());
        assert!(app.get_left_hidden() && app.get_right_hidden() && app.get_strip_hidden());
        assert!(state.borrow().culling.lightbox.is_some());
        // Tab is the grid's over it: the left pane back, and away.
        press(&app, Key::Tab);
        assert!(!app.get_left_hidden());
        press(&app, Key::Tab);
        assert!(app.get_left_hidden());
        press(&app, Key::Escape);
        assert!(!app.get_lightbox());
        assert!(app.get_grid_open(), "Escape leaves to the grid");
        // The grid keeps its own sidebar folds: the left pane open, Info
        // closed as it starts, and the filmstrip as before.
        assert!(!app.get_left_hidden() && !app.get_strip_hidden());
        assert!(app.get_right_hidden());
        assert!(state.borrow().culling.lightbox.is_none());
        // From the grid, with the left pane put away: kept so.
        app.set_left_hidden(true);
        press(&app, "L");
        assert!(app.get_lightbox());
        press(&app, "g");
        assert!(!app.get_lightbox() && app.get_grid_open());
        assert!(app.get_left_hidden() && app.get_right_hidden());
        press(&app, "l");
        press(&app, "l");
        assert!(!app.get_lightbox() && app.get_grid_open());
    }

    /// Plus and minus, and Ctrl with the wheel, step the tiles across,
    /// and the grid's own arithmetic lays them out that many across.
    #[test]
    fn plus_and_minus_reflow_the_tiles() {
        let (app, _state) = lightbox_window(120);
        let grid_cell = app.get_grid_cell();
        press(&app, "l");
        let across = |app: &App| grid::columns(app.get_grid_w(), app.get_tile_cell());
        assert_eq!(app.get_lightbox_across(), ACROSS);
        assert_eq!(across(&app), ACROSS);
        let four = app.get_tile_cell();
        press(&app, "+");
        assert_eq!((app.get_lightbox_across(), across(&app)), (3, 3));
        assert!(app.get_tile_cell() > four);
        press(&app, "-");
        press(&app, "-");
        press(&app, "-");
        assert_eq!((app.get_lightbox_across(), across(&app)), (6, 6));
        press(&app, "-");
        assert_eq!(app.get_lightbox_across(), MOST, "a handful and no more");
        // The cells follow: whole rows of six.
        assert_eq!(cells::window(&app, cells::View::Grid).1 % 6, 0);
        // Ctrl and the wheel over the sheet: larger.
        with_modifier(&app, Key::Control, || {
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(700.0, 400.0),
                delta_x: 0.0,
                delta_y: 60.0,
            });
        });
        settle(&app);
        assert_eq!(app.get_lightbox_across(), 5);
        // The grid's own cell is left as it was, for the grid.
        assert_eq!(app.get_grid_cell(), grid_cell);
        press(&app, Key::Escape);
        assert_eq!(app.get_tile_cell(), grid_cell);
    }

    /// The grid draws names, badges and marks; the lightbox none of
    /// them, nor its header: each tile is its picture, named only for a
    /// screen reader.
    #[test]
    fn no_badges_names_marks_or_header_in_the_lightbox() {
        let (app, _state) = lightbox_window(6);
        let model = app.get_thumbs();
        for r in 0..6 {
            let mut t = model.row_data(r).unwrap();
            t.rating = 3;
            t.flag = 1;
            t.label = 2;
            t.edited = true;
            t.cropped = true;
            model.set_row_data(r, t);
        }
        press(&app, "g");
        let counts = |app: &App| {
            (
                drawn_badges(app),
                crate::testing::count_id(app, "ThumbMarks::edited-mark"),
                crate::testing::count_id(app, "ThumbMarks::cropped-mark"),
                // Named on the sheet: the words under a cell, or any
                // element of the name that is not a cell's own, read to
                // a screen reader.
                crate::testing::cell_names(app, "f03.CR3").len()
                    + crate::testing::count_labeled(app, "f03.CR3")
                    - f03_cells(app),
                crate::testing::count_id(app, "ViewSwitch::lightbox-item"),
            )
        };
        let (badges, edited, cropped, name, button) = counts(&app);
        assert!(
            badges >= 6 && edited >= 6 && cropped >= 6,
            "the grid draws them"
        );
        assert!(name >= 1, "the grid names the frame");
        assert_eq!(button, 1, "the toolbar offers the lightbox");
        press(&app, "l");
        // Library's toolbar stays, its switch lit on the lightbox.
        assert_eq!(counts(&app), (0, 0, 0, 0, 1));
        let item = &crate::testing::all_by_id(&app, "ViewSwitch::lightbox-item")[0];
        assert_eq!(item.accessible_checked(), Some(true));
        assert_eq!(f03_cells(&app), 1);
        // The rating key still rates, and still draws nothing.
        press(&app, "4");
        assert_eq!(model.row_data(0).unwrap().rating, 4);
        assert_eq!(counts(&app).0, 0);
    }

    #[test]
    fn librarys_toolbar_stays_over_the_lightbox_and_its_switch_leaves_it() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        let (app, _state) = lightbox_window(6);
        press(&app, "g");
        press(&app, "l");
        assert!(app.get_lightbox());
        assert!(app.get_library_bar_h() > 0.0, "the toolbar's room");
        let item = |id: &str| crate::testing::all_by_id(&app, id).remove(0);
        assert_eq!(
            item("ViewSwitch::lightbox-item").accessible_checked(),
            Some(true)
        );
        let sliders = ElementHandle::find_by_element_type_name(&app, "SizeSlider")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Slider))
            .count();
        assert_eq!(sliders, 1, "the toolbar's, for the tiles across");
        // The pointer over the tiles brings no bar up.
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(700.0, 500.0),
        });
        crate::testing::settle(&app);
        assert!(!app.get_lightbox_bar_up());
        item("ViewSwitch::lightbox-item").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert!(app.get_lightbox(), "Lightbox again stays");
        item("ViewSwitch::grid-item").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert!(!app.get_lightbox() && app.get_grid_open(), "the grid");
        press(&app, "l");
        item("ViewSwitch::loupe-item").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert!(!app.get_lightbox() && !app.get_grid_open(), "the Loupe");
        assert!(app.get_culling());
        assert_eq!(app.get_library_view(), "loupe");
    }

    /// J puts the grid's badges on the lightbox's tiles, and only the
    /// badges; again, off. The choice outlives a way out and back in.
    #[test]
    fn j_puts_the_badges_on_the_lightbox_and_takes_them_off() {
        let (app, _state) = lightbox_window(6);
        let model = app.get_thumbs();
        for r in 0..6 {
            let mut t = model.row_data(r).unwrap();
            t.rating = 3;
            t.flag = 1;
            t.label = 2;
            t.edited = true;
            model.set_row_data(r, t);
        }
        let badges = drawn_badges;
        press(&app, "l");
        assert!(!app.get_lightbox_badges(), "off by default");
        assert_eq!(badges(&app), 0);
        press(&app, "j");
        assert!(app.get_lightbox_badges());
        assert_eq!(badges(&app), 6, "one a tile");
        assert_eq!(
            crate::testing::count_id(&app, "ThumbMarks::edited-mark"),
            0,
            "the badges alone"
        );
        // Kept across a way out and back.
        press(&app, "l");
        press(&app, "l");
        assert_eq!(badges(&app), 6);
        press(&app, "j");
        assert!(!app.get_lightbox_badges());
        assert_eq!(badges(&app), 0);
    }

    /// Return is the loupe on the frame chosen, the lightbox kept under
    /// it; an arrow there steps the frame; Return, Escape or L come back
    /// to the lightbox on that frame, scrolled where it was.
    #[test]
    fn the_loupe_round_trip_keeps_the_frame_and_the_scroll() {
        let (app, state) = lightbox_window(60);
        press(&app, "l");
        // Far down the sheet, so it scrolls.
        app.invoke_select(41);
        settle(&app);
        let scrolled = app.get_grid_scroll();
        assert!(scrolled > 0.0);
        let backs: [slint::SharedString; 3] = [Key::Return.into(), Key::Escape.into(), "l".into()];
        for back in backs {
            press(&app, Key::Return);
            assert!(!app.get_grid_open(), "the loupe");
            assert!(app.get_lightbox() && app.get_lightbox_loupe());
            press(&app, back);
            assert!(app.get_grid_open() && app.get_lightbox() && !app.get_lightbox_loupe());
            assert_eq!(app.get_selected(), 41);
            assert_eq!(app.get_grid_scroll(), scrolled);
        }
        // An arrow in the loupe steps the frame, and the sheet comes back
        // where it was, the frame on it.
        press(&app, Key::Return);
        press(&app, Key::RightArrow);
        assert_eq!(app.get_selected(), 42);
        press(&app, Key::Escape);
        assert_eq!(app.get_selected(), 42);
        assert_eq!(app.get_grid_scroll(), scrolled);
        assert_eq!(state.borrow().current, Some(42));
        // A double-click's way out of the sheet is the loupe too.
        app.set_grid_open(false);
        settle(&app);
        assert!(app.get_lightbox_loupe());
        press(&app, Key::Escape);
        assert!(app.get_grid_open() && app.get_lightbox());
        press(&app, Key::Escape);
        assert!(!app.get_lightbox() && app.get_grid_open());
    }

    /// With frames chosen beside the one on screen, Ctrl+Shift+S opens
    /// the sync sheet over the lightbox, and Escape takes the sheet down
    /// before it leaves anything.
    #[test]
    fn the_sync_sheet_opens_from_the_lightbox() {
        let (app, state) = lightbox_window(6);
        press(&app, "l");
        app.invoke_select(2);
        app.invoke_frame_clicked(3, true, false);
        app.invoke_frame_clicked(4, true, false);
        assert_eq!(app.get_set_count(), 3);
        with_modifier(&app, Key::Control, || {
            with_modifier(&app, Key::Shift, || press(&app, "S"));
        });
        assert!(app.get_sync_open());
        assert_eq!(
            crate::panel::unmarked(app.get_sync_text()),
            "From IMG_0002.CR3 onto 2 other frames."
        );
        assert_eq!(state.borrow().current, Some(2));
        press(&app, Key::Escape);
        assert!(!app.get_sync_open());
        assert!(app.get_lightbox(), "the sheet went first");
    }

    fn mean(rgba: &[u8]) -> f64 {
        let px = rgba.as_chunks::<4>().0;
        px.iter().map(|p| p[0] as f64).sum::<f64>() / px.len().max(1) as f64
    }

    /// A tile of a frame with an edit is the picture of its edit, the
    /// 2048 one shrunk to the tile, never the camera's; with none kept it
    /// waits rather than show the camera's; a frame with no edit is the
    /// camera's picture.
    #[test]
    fn a_tile_is_the_edit_s_picture_and_never_the_camera_s_when_there_is_an_edit() {
        let dir = crate::testing::scratch_dir("lightbox-pick");
        std::fs::create_dir_all(&dir).unwrap();
        let (kept, waiting, plain) = (
            dir.join("kept.png"),
            dir.join("waiting.png"),
            dir.join("plain.png"),
        );
        // Three dim pictures, each of its own content.
        for (i, p) in [&kept, &waiting, &plain].into_iter().enumerate() {
            image::RgbImage::from_pixel(600, 400, image::Rgb([40 + i as u8, 40, 40]))
                .save(p)
                .unwrap();
        }
        // Two brightened in their sidecars; the third untouched.
        let mut edit = greycard_edit::Edit::for_picture();
        edit.light.exposure = 1.5;
        let mut sidecar = greycard_edit::Sidecar {
            line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
            ..greycard_edit::Sidecar::default()
        };
        sidecar.save(&kept).unwrap();
        sidecar.save(&waiting).unwrap();
        let cache: crate::worker::ThumbCache = Arc::new(std::sync::Mutex::new(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        )));
        let edited = Arc::new(Edited::new(cache.clone()));
        edited.note_all([
            (crate::versions::Key::file(kept.clone()), true, None, None),
            (
                crate::versions::Key::file(waiting.clone()),
                true,
                None,
                None,
            ),
            (crate::versions::Key::file(plain.clone()), false, None, None),
        ]);
        // The edit's pictures of the first, bright, kept as the reduced
        // develop keeps them.
        let bright = |size: u32| {
            let (w, h) = (size, size * 2 / 3);
            Thumb {
                width: w,
                height: h,
                rgb: vec![230; (w * h * 3) as usize],
            }
        };
        let hash = greycard_library::hash_file(&kept).unwrap();
        let made = crate::edited_pictures::Made {
            big: bright(BIG),
            thumbs: grid::MADE.iter().map(|&s| (s, bright(s))).collect(),
        };
        edited
            .store_reduced(
                &hash,
                edited.key_of(&kept, &edit),
                &made,
                &edited
                    .mark(
                        &hash,
                        edited.key_of(&kept, &edit),
                        crate::edited_pictures::REDUCED_RECIPE,
                    )
                    .unwrap(),
            )
            .unwrap();
        let previews = Arc::new(crate::previews::Previews::new(cache).with_edited(edited));
        let fetched = |path: &Path, size: u32| {
            let got = std::cell::RefCell::new(None);
            fetch(
                &Want {
                    lightbox: true,
                    ..Want::of_file(0, path.to_path_buf(), size)
                },
                Some(&previews),
                &|l| *got.borrow_mut() = Some(l),
            );
            got.into_inner().expect("an answer")
        };
        // The edit's 2048, shrunk to the tile.
        match fetched(&kept, 768) {
            Loaded::Ok { preview, .. } => {
                assert!(preview.edited, "the edit's picture");
                assert_eq!((preview.width, preview.height), (768, 512));
                assert!(mean(&preview.rgba) > 200.0);
            }
            _ => panic!("no picture"),
        }
        // A small tile takes the least made size that covers it.
        match fetched(&kept, 256) {
            Loaded::Ok { preview, .. } => assert_eq!(preview.width, 256),
            _ => panic!("no picture"),
        }
        // Edited and nothing kept: nothing, not the camera's.
        assert!(matches!(fetched(&waiting, 768), Loaded::NoPreview { .. }));
        // No edit: the camera's picture, which here is the file.
        match fetched(&plain, 768) {
            Loaded::Ok { preview, .. } => {
                assert!(!preview.edited);
                assert!(mean(&preview.rgba) < 60.0);
            }
            _ => panic!("no picture"),
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// The window side: a tile's picture lands on its row's `big`. Word
    /// that an edited frame has no picture of its edit kept (as after a
    /// sync) keeps the picture it had, dimmed as pending, and a tile with
    /// none says Developing; a new size keeps the pictures drawn until
    /// it lands; leaving takes every tile's off.
    #[test]
    fn a_tile_keeps_its_picture_while_its_edit_s_is_made() {
        let (app, state) = lightbox_window(6);
        press(&app, "l");
        assert!(state.borrow().culling.lightbox.as_ref().unwrap().size >= 256);
        let landed = |file: usize| {
            let path = state.borrow().files[file].clone();
            let size = state.borrow().culling.lightbox.as_ref().unwrap().size;
            let picture = Preview::new(9, 6, vec![200; 9 * 6 * 4], (9, 6), false);
            take(
                &mut state.borrow_mut(),
                &app,
                Loaded::Ok {
                    file,
                    frame: crate::versions::Key::file(path),
                    size,
                    preview: Arc::new(picture),
                },
            );
        };
        let waits = |file: usize| {
            let path = state.borrow().files[file].clone();
            take(
                &mut state.borrow_mut(),
                &app,
                Loaded::NoPreview {
                    file,
                    frame: crate::versions::Key::file(path),
                },
            );
        };
        let row = |r: usize| {
            let t = app.get_thumbs().row_data(r).unwrap();
            (t.big.size().width, t.pending)
        };
        landed(1);
        let path = state.borrow().files[1].clone();
        assert!(state.borrow().culling.lightbox.as_ref().unwrap().has(&path));
        assert_eq!(row(1), (9, false));
        // Synced: the edit's new picture not kept yet. The old one stays.
        forget(&mut state.borrow_mut(), 1);
        assert_eq!(row(1), (9, false), "up while it is asked again");
        waits(1);
        assert!(
            state
                .borrow()
                .culling
                .lightbox
                .as_ref()
                .unwrap()
                .waits(&path)
        );
        assert_eq!(row(1), (9, true), "kept, dimmed");
        settle(&app);
        assert_eq!(crate::testing::count_id(&app, "GridSheet::developing"), 0);
        // A tile with nothing: dark, and says why.
        waits(3);
        assert_eq!(row(3), (0, true));
        settle(&app);
        assert_eq!(crate::testing::count_id(&app, "GridSheet::developing"), 1);
        // The new picture lands: up, and no longer pending.
        landed(1);
        assert_eq!(row(1), (9, false));
        // A new size: the pictures stay drawn until theirs land.
        landed(2);
        let size = state.borrow().culling.lightbox.as_ref().unwrap().size;
        press(&app, "+");
        press(&app, "+");
        assert_ne!(state.borrow().culling.lightbox.as_ref().unwrap().size, size);
        assert_eq!(row(2).0, 9);
        landed(2);
        assert_eq!(row(2).0, 9);
        press(&app, Key::Escape);
        assert_eq!(row(2), (0, false));
        assert_eq!(row(3), (0, false));
    }

    /// The grid reopened under the lightbox's loupe by another way than
    /// its keys (a folder picked in the pane) ends the loupe: Return is
    /// the loupe again and plus sizes the tiles, not the hidden grid.
    #[test]
    fn the_grid_reopened_under_the_loupe_ends_it() {
        let (app, _state) = lightbox_window(20);
        press(&app, "l");
        press(&app, Key::Return);
        assert!(app.get_lightbox_loupe());
        app.set_grid_open(true);
        settle(&app);
        assert!(!app.get_lightbox_loupe());
        let cell = app.get_grid_cell();
        press(&app, "+");
        assert_eq!(app.get_lightbox_across(), ACROSS - 1);
        assert_eq!(app.get_grid_cell(), cell);
        press(&app, Key::Return);
        assert!(app.get_lightbox_loupe() && !app.get_grid_open());
    }

    /// A held key's repeats do nothing: held, Escape leaves the lightbox
    /// for the grid and no further, and L or Return held in the lightbox
    /// neither leave it nor flip into its loupe.
    #[test]
    fn a_held_key_is_one_press() {
        let (app, _state) = lightbox_window(20);
        let repeat = |text: slint::SharedString| {
            app.window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text });
            settle(&app);
        };
        press(&app, "l");
        for key in [Key::Return.into(), "l".into(), "g".into()] {
            repeat(key);
            assert!(app.get_lightbox() && app.get_grid_open());
            assert!(!app.get_lightbox_loupe());
        }
        press(&app, Key::Escape);
        assert!(!app.get_lightbox() && app.get_grid_open());
        for _ in 0..3 {
            repeat(Key::Escape.into());
            assert!(app.get_grid_open(), "the grid stays");
        }
        // In the loupe, a held Return comes back once and stays.
        press(&app, "l");
        press(&app, Key::Return);
        assert!(app.get_lightbox_loupe());
        repeat(Key::Return.into());
        assert!(app.get_lightbox_loupe(), "the repeat alone does nothing");
        press(&app, Key::Return);
        repeat(Key::Return.into());
        assert!(app.get_grid_open() && !app.get_lightbox_loupe());
    }

    /// A frame waiting for its edit's picture, with none in hand, keeps
    /// its Developing word when its row is made again (a new list over
    /// the same frames), where the window did not move.
    #[test]
    fn a_waiting_tile_says_so_on_a_fresh_row() {
        let (app, state) = lightbox_window(6);
        press(&app, "l");
        let path = state.borrow().files[3].clone();
        take(
            &mut state.borrow_mut(),
            &app,
            Loaded::NoPreview {
                file: 3,
                frame: crate::versions::Key::file(path),
            },
        );
        let pending = |app: &App| app.get_thumbs().row_data(3).unwrap().pending;
        assert!(pending(&app));
        let fresh: Vec<crate::Thumb> = (0..6)
            .map(|i| crate::Thumb {
                name: format!("f{i:02}.CR3").into(),
                stem: format!("f{i:02}").into(),
                kind: "CR3".into(),
                ..Default::default()
            })
            .collect();
        cells::set_rows(&app, fresh);
        assert!(!pending(&app), "a fresh row knows nothing");
        settle(&app);
        assert!(pending(&app));
        assert_eq!(crate::testing::count_id(&app, "GridSheet::developing"), 1);
    }

    /// Escape over a set of frames takes the set back to the frame on
    /// screen first, as over the grid; the next leaves.
    #[test]
    fn escape_lets_go_of_a_set_before_it_leaves() {
        let (app, _state) = lightbox_window(6);
        press(&app, "l");
        app.invoke_frame_clicked(2, true, false);
        assert_eq!(app.get_set_count(), 2);
        press(&app, Key::Escape);
        assert_eq!(app.get_set_count(), 1);
        assert!(app.get_lightbox());
        press(&app, Key::Escape);
        assert!(!app.get_lightbox());
    }

    /// Quit inside the lightbox: the settings keep the panes as they were
    /// before it put them away.
    #[test]
    fn the_settings_keep_the_panes_as_they_were_before_the_lightbox() {
        let (app, _state) = lightbox_window(6);
        app.set_right_hidden(true);
        press(&app, "l");
        assert!(app.get_left_hidden() && app.get_strip_hidden());
        let kept = crate::panel::startup::remember(&app);
        assert_eq!(
            (kept.hide_left, kept.hide_right, kept.hide_strip),
            (false, true, false)
        );
        press(&app, Key::Escape);
        let kept = crate::panel::startup::remember(&app);
        assert_eq!(
            (kept.hide_left, kept.hide_right, kept.hide_strip),
            (false, true, false)
        );
    }

    /// What Tab put away rides through the lightbox with the panes: the
    /// strip put away by hand stays away after it, whatever Tab did
    /// inside it, in its grid or its loupe.
    #[test]
    fn tab_after_the_lightbox_brings_back_what_it_put_away() {
        let (app, _state) = lightbox_window(6);
        let hidden = |app: &App| {
            (
                app.get_left_hidden(),
                app.get_right_hidden(),
                app.get_strip_hidden(),
            )
        };
        press(&app, Key::F6);
        press(&app, Key::Tab);
        assert_eq!(hidden(&app), (true, true, true));
        press(&app, "l");
        assert!(app.get_lightbox());
        // The grid's Tab, the left pane out and back.
        press(&app, Key::Tab);
        press(&app, Key::Tab);
        // Its loupe: Tab brings back what it put away less the left
        // pane, put away by hand since; and away again.
        press(&app, Key::Return);
        assert!(app.get_lightbox_loupe());
        press(&app, Key::Tab);
        assert_eq!(hidden(&app), (true, false, true));
        press(&app, Key::Tab);
        press(&app, Key::Return);
        assert!(!app.get_lightbox_loupe());
        press(&app, Key::Escape);
        assert!(!app.get_lightbox());
        settle(&app);
        // The grid's own strip, showing: the one put away was Develop's.
        assert_eq!(hidden(&app), (false, true, false), "Library's own");
        app.set_grid_open(false);
        settle(&app);
        assert_eq!(
            hidden(&app),
            (true, true, true),
            "Develop's as before the lightbox"
        );
        press(&app, Key::Tab);
        assert_eq!(
            hidden(&app),
            (false, false, true),
            "as before the lightbox: the strip stays away"
        );
    }

    /// The count a session leaves is what the next one opens with, and
    /// a file's number outside the range is held to it.
    #[test]
    fn the_tiles_across_are_kept_between_sessions() {
        let (app, _state) = lightbox_window(6);
        press(&app, "l");
        press(&app, "-");
        press(&app, Key::Escape);
        let kept = crate::panel::startup::remember(&app);
        assert_eq!(kept.lightbox_across, ACROSS + 1);
        let dir = std::env::temp_dir().join(format!("greycard-lb-across-{}", std::process::id()));
        let path = dir.join("settings.json");
        kept.save_to(&path);
        let back = crate::settings::Settings::load_from(&path);
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(back.lightbox_across, ACROSS + 1);
        assert_eq!((held(0), held(99), held(-3)), (FEWEST, MOST, FEWEST));
    }

    #[test]
    fn the_kept_sizes_are_tried_from_the_least_that_covers() {
        assert_eq!(kept_order(512), vec![BIG, 360, 256, 176, 128]);
        assert_eq!(kept_order(256), vec![256, 360, BIG, 176, 128]);
        assert_eq!(kept_order(4096), vec![BIG, 360, 256, 176, 128]);
    }

    /// The local previews are made ahead while culling, in the Cull view
    /// and in the lightbox, for the shown rows within reach of those on
    /// screen and never the whole list; near the screen otherwise.
    #[test]
    fn the_previews_are_made_ahead_only_while_culling_and_within_reach() {
        use crate::panel::browser::{PREVIEWS_AHEAD, near_shown};
        let app = window(4);
        let (state, _) = state_for(&app, folder(1000));
        let worker = std::rc::Rc::new(Worker::new(|_| {}));
        let st = &mut *state.borrow_mut();
        near_shown(st, &worker, 0, 1);
        assert!(worker.previews_ahead_of().is_empty(), "browsing");
        crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
        crate::panel::cull::enter_cull(st, &app, 1);
        crate::WORKER.with(|w| *w.borrow_mut() = None);
        let reach: std::collections::HashSet<usize> = (0..PREVIEWS_AHEAD + 2).collect();
        assert_eq!(worker.previews_ahead_of(), reach, "the Cull view");
        // A filter shows every other frame: only shown cells, by row.
        st.views.shown = (0..1000).step_by(2).collect();
        near_shown(st, &worker, 250, 251);
        let ahead = worker.previews_ahead_of();
        assert_eq!(ahead.len(), 2 * PREVIEWS_AHEAD + 2);
        assert!(ahead.iter().all(|c| c % 2 == 0));
        let (first, last) = (2 * (250 - PREVIEWS_AHEAD), 2 * (251 + PREVIEWS_AHEAD));
        assert_eq!(ahead.iter().min(), Some(&first));
        assert_eq!(ahead.iter().max(), Some(&last));
        crate::panel::cull::leave_cull(st, &app, &worker, None);
        assert!(worker.previews_ahead_of().is_empty(), "out of it");
        app.set_lightbox(true);
        changed(st, &app, &worker);
        assert!(!worker.previews_ahead_of().is_empty(), "the lightbox");
        app.set_lightbox(false);
        changed(st, &app, &worker);
        assert!(worker.previews_ahead_of().is_empty(), "out of it");
    }

    /// In the lightbox's loupe, Space and Z from fit go to each frame's
    /// own point as an arrow steps the frames, as in Cull; a frame with
    /// no point zooms about the middle.
    #[test]
    fn the_zoom_key_in_the_lightbox_loupe_goes_to_the_point() {
        use greycard_core::raw::{FocusPoint, Orientation};
        let app = window(3);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let names = (0..3).map(|i| format!("/nowhere/focus-lightbox/IMG_{i:04}.CR3").into());
        let (state, _worker) = state_for(&app, names.collect());
        app.invoke_select(0);
        settle(&app);
        press(&app, "l");
        press(&app, Key::Return);
        assert!(app.get_lightbox() && app.get_lightbox_loupe());
        let point = FocusPoint {
            area: [0.7, 0.2, 0.1, 0.1],
            aspect: 1.5,
        };
        let frames = [
            ((6000, 4000), Some((point, Orientation::Normal))),
            ((4000, 6000), Some((point, Orientation::Rotate270))),
            ((6000, 4000), None),
        ];
        let expected = [Some((4500.0, 1000.0)), Some((1000.0, 1500.0)), None];
        for level in [1.0, 3.0] {
            for (file, want) in expected.iter().enumerate() {
                if file > 0 {
                    press(&app, Key::RightArrow);
                }
                assert_eq!(state.borrow().current, Some(file));
                // The loupe's camera picture standing in for the frame,
                // its develop not landed.
                {
                    let mut st = state.borrow_mut();
                    let (source, point) = frames[file];
                    crate::panel::cull::tests::focus_frame(&mut st, file, source, point);
                    assert!(crate::panel::cull::loupe_draws(&st));
                }
                let middle = {
                    let mut st = state.borrow_mut();
                    st.develop.zoom = 0.0;
                    st.develop.center = (1234.0, 567.0);
                    st.develop.center
                };
                app.invoke_zoom_key(level);
                let st = state.borrow();
                assert_eq!(st.develop.zoom, level);
                let at = st.develop.center;
                let to = want.unwrap_or(middle);
                assert!(
                    (at.0 - to.0).abs() < 0.5 && (at.1 - to.1).abs() < 0.5,
                    "frame {file} at {level}: {at:?}"
                );
            }
            press(&app, Key::LeftArrow);
            press(&app, Key::LeftArrow);
        }
    }
}
