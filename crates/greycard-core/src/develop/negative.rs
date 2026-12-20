//! Density inversion of a film negative: the CPU reference.
//!
//! A camera scan of a film negative is a picture of transmittance:
//! high where the film is thin (the scene's shadows), low where it
//! is dense (the scene's highlights). The conversion turns that
//! transmittance into density, subtracts the film base's density
//! (which is the orange mask removal, in density space), and maps
//! the result back to linear scene light with per-channel black and
//! white points in density. It is not a plain `1 - x` flip: a plain
//! flip leaves the orange mask in the numbers and squashes the
//! bright parts of the photo, because the densest highlights are
//! crowded near zero in the scan and stay crowded near one after
//! the flip, while density inversion spreads each stop the same
//! distance apart.
//!
//! The math, per pixel, per channel:
//!
//! ```text
//! density = -log10(max(t, FLOOR))
//! d = density - base_density + (balance + exposure) * DENSITY_PER_STOP
//! scene = 10^(d / GAMMA)
//! positive = (scene - scene_black) / (scene_white - scene_black)
//! ```
//!
//! where `scene_black` and `scene_white` are `10^(black / GAMMA)`
//! and `10^(white / GAMMA)`. The positive is linear scene light:
//! a stop of scene light is [`GAMMA`] of density, so the wedge
//! test below checks a step wedge of known gamma comes back linear
//! in scene light. Black maps to 0, and values past white pass
//! through above 1.0, unclipped, so the highlights keep their room
//! for the tone tools after the stage; below black clamps at 0,
//! since scene light cannot go negative.
//!
//! The sign rule, fixed for the whole feature: density is high
//! where the scene was bright, and the positive rises with density.
//! Adding density brightens that channel in the positive, so a
//! positive balance brightens that channel and a positive exposure
//! brightens the picture. This is the opposite of the darkroom
//! printing direction, where adding filtration holds a channel
//! back.
//!
//! Worked example, base `[0.80, 0.50, 0.30]`, black 0.0, white 0.6,
//! balance and exposure zero. Clear film, `t` equal to the base:
//! density equals base density in every channel, `d` is 0, scene
//! is 1, and the positive is 0. Clear film is unexposed film, the
//! darkest scene there is, so it maps to black, not to white: the
//! film base is the brightest thing the scan can see, but it is not
//! the white point of the positive; the positive white point is the
//! densest scene content. A dense patch, `t = [0.008, 0.005, 0.003]`:
//! densities `[2.10, 2.30, 2.52]`, `d = [2.0, 2.0, 2.0]`, scene
//! `10^(2.0 / 0.6)` in every channel, past the white scene of
//! `10^(0.6 / 0.6) = 10`, so the positive is past 1.0, unclipped.
//!
//! No `1 - x` step appears here, in the engine, or in the GPU twin
//! when it lands. The GPU twin is checked against this reference,
//! never the other way.

use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;

use crate::image::WorkingImage;

/// The density a scan can hold: `-log10(transmittance)` past this
/// reads as the ceiling, not as infinity. 4.0 is 10,000 to 1 in
/// transmittance.
pub const DENSITY_CEILING: f32 = 4.0;

/// The pedestal: transmittance at or below this reads as density
/// [`DENSITY_CEILING`]. It is a constant of the pipeline, not a
/// per-frame auto value, so it cannot change the picture when the
/// frame changes.
pub const FLOOR: f32 = 0.0001;

/// A negative's gamma: the density a stop of scene light holds.
/// About 0.6 for color negative film, so a stop is about 0.18 of
/// density, not 0.3. One gamma for all three channels in phase 1;
/// stock curves, which belong in density space before this step,
/// are a later phase.
pub const GAMMA: f32 = 0.6;

/// One stop, in density: `0.3 * GAMMA`, a stop of scene light at
/// this gamma. The balance and the exposure are scaled by it.
pub const DENSITY_PER_STOP: f32 = 0.3 * GAMMA;

/// The black point's default, in density, when nothing was ever
/// set: the thinnest scene content, at the base itself.
pub const DEFAULT_BLACK: f32 = 0.0;

/// The white point's default, in density, when nothing was ever
/// set: the densest scene content a normal negative holds, relative
/// to its base.
pub const DEFAULT_WHITE: f32 = 2.0;
/// The least density White stands above Black.
pub const MIN_POINT_GAP: f32 = 0.05;

/// The auto black point's percentile of density over the frame:
/// the 0.1th percentile.
pub const AUTO_BLACK_PERCENTILE: f32 = 0.001;

/// The auto white point's percentile of density over the frame:
/// the 99.9th percentile.
pub const AUTO_WHITE_PERCENTILE: f32 = 0.999;

/// The measuring grid's cells along the picture's long edge: the auto
/// points are read off the picture box-averaged into this grid, each
/// cell the same share of the frame at any size, so the viewport's
/// picture and a full-size export measure the same cells. Averaged
/// in transmittance, as the scan light adds up, a cell is a mean of
/// some two hundred pixels at 36 megapixels: the noise and the
/// demosaic's stray zeros of a dim channel average out, where read
/// pixel by pixel they set its densest point (a blue at 1.96 where
/// its picture's densest is 1.33). A picture smaller than the grid
/// is measured pixel by pixel.
pub const MEASURE_CELLS: usize = 512;

/// The density past the frame's clearest film, in every channel, at
/// which a cell is the holder: opaque, not film. A color negative's
/// densest scene content stands under 2.5 above its clearest film in
/// red and green even when the blue nears it, and a black holder
/// scans at 3 to 4 in every channel.
pub const HOLDER_DENSITY: f32 = 2.5;

/// How much brighter than the frame's clearest film a cell must be,
/// in any channel, to be light that passed beside the film (a gap at
/// the holder's edge) rather than through it.
pub const BRIGHT_DENSITY: f32 = 0.05;

/// How near the frame's clearest film a cell must be, in every
/// channel, to be clear film: the unexposed border between the
/// holder and the picture, with the scan light's falloff across it.
pub const CLEAR_DENSITY: f32 = 0.15;

/// The share of cells that are the holder from which the frame is
/// taken to sit in one: enough of it to reach the white percentile.
const HOLDER_PRESENT: f32 = 0.001;

/// The share of a line's cells that are outside the film (holder, or
/// light past the film) for the line to be peeled as the holder's.
const HOLDER_LINE: f32 = 0.5;

/// The share of a line's cells that are clear film for the line to be
/// peeled as the unexposed border's.
const CLEAR_LINE: f32 = 0.9;

/// The most of each side's dimension the clear border may take: a
/// clear stretch wider than this is picture (a black night sky), and
/// what stays of it still sets the black point as it did.
const CLEAR_CAP: f32 = 0.08;

/// The band left out inside the picture area's every side, in shares
/// of its width and height: the holder's edge, the film's rebate, and
/// a dense lip are a few cells wide, and blurred.
const EDGE_MARGIN: f32 = 0.03;

/// The least share of the grid the picture area found may cover; a
/// smaller one is not trusted, and the whole frame is measured.
const MIN_AREA: f32 = 0.1;

/// The density histogram's low end, for the auto points: a density
/// relative to the base cannot go below `-DENSITY_CEILING`.
const HISTOGRAM_LOW: f32 = -DENSITY_CEILING;

/// The density histogram's high end, for the auto points.
const HISTOGRAM_HIGH: f32 = DENSITY_CEILING;

/// The density histogram's bin width: 0.01 of density, 800 bins
/// over the range.
const HISTOGRAM_STEP: f32 = 0.01;

/// The density histogram's bin count.
const HISTOGRAM_BINS: usize = 800;

/// What kind of film the frame is: what the conversion does with
/// the base and the black and white points. The edit crate holds
/// the same names; this one is the core's own, since
/// `greycard-core` must never depend on the edit schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NegativeKind {
    /// C-41 or ECN-2: an orange mask, removed by the base
    /// subtraction, and per-channel black and white points.
    ColorNegative,
    /// A mono negative: no orange mask, and the three channels
    /// share one black and one white point, and one base, so the
    /// output is neutral.
    BlackWhiteNegative,
    /// A positive, E-6: the op is a no-op, and the engine does not
    /// add the stage at all.
    Slide,
}

/// The Negative stage's options, resolved from the edit before the
/// stage runs. No file reads, no random numbers, no time inside the
/// op: the same image and options give the same output, bit for bit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NegativeOptions {
    /// What kind of film the frame is.
    pub film_type: NegativeKind,
    /// The film base, in linear working space, per channel: the
    /// sampled base, or the fallback the edit resolves when none
    /// was sampled.
    pub base: [f32; 3],
    /// The conversion exposure, in stops.
    pub exposure: f32,
    /// Filtration, in stops per channel.
    pub balance: [f32; 3],
    /// The black point, in density, per channel: the thinnest scene
    /// content. Used only when [`Self::auto_black_white`] is off.
    pub black: [f32; 3],
    /// The white point, in density, per channel: the densest scene
    /// content. Used only when [`Self::auto_black_white`] is off.
    pub white: [f32; 3],
    /// Whether the black and white points are measured from the
    /// frame's histogram rather than the stored values above.
    pub auto_black_white: bool,
    /// Whether the three channels share one black and one white
    /// point, taken as the median of the three. Manual points only:
    /// auto points stay per channel.
    pub black_white_linked: bool,
    /// The crop's outline on the picture the stage receives, its
    /// corners in fractions of its width and height, when a crop
    /// shows less than the whole frame: the auto points measure
    /// inside it, so the film border and the surround the crop
    /// hides do not set them. None measures the whole picture.
    pub measure: Option<[[f32; 2]; 4]>,
}

impl Default for NegativeOptions {
    fn default() -> Self {
        Self {
            film_type: NegativeKind::ColorNegative,
            base: [1.0; 3],
            exposure: 0.0,
            balance: [0.0; 3],
            black: [DEFAULT_BLACK; 3],
            white: [DEFAULT_WHITE; 3],
            auto_black_white: false,
            black_white_linked: true,
            measure: None,
        }
    }
}

/// What a conversion did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NegativeStats {
    /// The base used, working-space RGB.
    pub base: [f32; 3],
    /// The black point used, in density, per channel.
    pub black: [f32; 3],
    /// The white point used, in density, per channel.
    pub white: [f32; 3],
    /// Whether the black and white points were the auto ones.
    pub auto: bool,
    /// Pixels with any channel at or below the pedestal floor: too
    /// dense for the scan to read.
    pub clipped: usize,
    /// Channel samples at or below the pedestal floor.
    pub floor_channels: usize,
    /// How the auto points were measured; none for manual points.
    pub measured: Option<Measured>,
}

/// How the auto points were measured: the grid, the cells read, and
/// the cells left out and why, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Measured {
    /// The measuring grid, cells across and down.
    pub grid: (usize, usize),
    /// The cells the points were read from.
    pub cells: usize,
    /// Cells outside the crop.
    pub outside_crop: usize,
    /// Cells of the holder: opaque, past [`HOLDER_DENSITY`].
    pub holder: usize,
    /// Cells of light past the film, beside the holder.
    pub bright: usize,
    /// Cells outside the picture area found: the holder's lines, the
    /// clear border, and the band inside the area's edges.
    pub border: usize,
    /// The picture area found with no crop, its left, top, right, and
    /// bottom in fractions of the picture; none when the frame has no
    /// holder, the holder takes no whole line, or a crop is set.
    pub area: Option<[f32; 4]>,
}

/// The picture box-averaged into the measuring grid: each cell's mean
/// transmittance, row by row.
struct Grid {
    width: usize,
    height: usize,
    cells: Vec<[f32; 3]>,
}

impl Grid {
    /// The grid's size for a picture: [`MEASURE_CELLS`] along the
    /// long edge, the short edge in proportion, and never more cells
    /// than pixels.
    fn size(width: usize, height: usize) -> (usize, usize) {
        let long = width.max(height);
        let cells = MEASURE_CELLS.min(long);
        let along = |edge: usize| ((edge * cells + long / 2) / long).clamp(1, edge);
        (along(width), along(height))
    }

    /// Box-average `image`: pixel (`x`, `y`) falls in cell
    /// (`x * gw / w`, `y * gh / h`), so a cell is the same share of
    /// the frame at every size.
    fn of(image: &WorkingImage) -> Self {
        let (w, h) = (image.width, image.height);
        let (gw, gh) = Self::size(w, h);
        let rows: Vec<Vec<[f32; 3]>> = (0..gh)
            .into_par_iter()
            .map(|gy| {
                let mut sums = vec![[0f64; 3]; gw];
                let mut counts = vec![0u32; gw];
                for y in (gy * h).div_ceil(gh)..((gy + 1) * h).div_ceil(gh) {
                    for x in 0..w {
                        let cx = x * gw / w;
                        let px = image.pixel(x, y);
                        for c in 0..3 {
                            sums[cx][c] += f64::from(px[c]);
                        }
                        counts[cx] += 1;
                    }
                }
                sums.iter()
                    .zip(&counts)
                    .map(|(s, &n)| s.map(|v| (v / f64::from(n.max(1))) as f32))
                    .collect()
            })
            .collect();
        Self {
            width: gw,
            height: gh,
            cells: rows.concat(),
        }
    }
}

/// What a cell of the grid is, read against the frame's clearest film.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    /// Film: picture, or a rebate the edges leave out.
    Film,
    /// Clear film, near the clearest.
    Clear,
    /// The holder: opaque.
    Holder,
    /// Light past the film.
    Bright,
}

/// The `percentile` of `values`, by selection.
fn percentile_of(mut values: Vec<f32>, percentile: f32) -> f32 {
    let at = ((values.len() - 1) as f32 * percentile).round() as usize;
    *values.select_nth_unstable_by(at, |a, b| a.total_cmp(b)).1
}

/// Each cell's kind, read against the clearest film among the cells
/// `among` admits: the 99.9th percentile of their transmittance per
/// channel, read off the frame, not the base, so a fallback base
/// finds the holder too.
fn classify(grid: &Grid, among: impl Fn(usize) -> bool) -> Vec<Cell> {
    let clearest: [f32; 3] = [0, 1, 2].map(|c| {
        let values: Vec<f32> = (0..grid.cells.len())
            .filter(|&i| among(i))
            .map(|i| grid.cells[i][c].max(FLOOR))
            .collect();
        if values.is_empty() {
            1.0
        } else {
            percentile_of(values, AUTO_WHITE_PERCENTILE)
        }
    });
    grid.cells
        .iter()
        .map(|t| {
            let d = [0, 1, 2].map(|c| relative_density(t[c], clearest[c]));
            if d.iter().all(|&d| d >= HOLDER_DENSITY) {
                Cell::Holder
            } else if d.iter().any(|&d| d < -BRIGHT_DENSITY) {
                Cell::Bright
            } else if d.iter().all(|&d| d.abs() <= CLEAR_DENSITY) {
                Cell::Clear
            } else {
                Cell::Film
            }
        })
        .collect()
}

/// The share of `cells` that `of` admits; none of none.
fn share(cells: impl Iterator<Item = Cell>, of: impl Fn(Cell) -> bool) -> f32 {
    let (mut n, mut hit) = (0usize, 0usize);
    for k in cells {
        n += 1;
        hit += usize::from(of(k));
    }
    if n == 0 { 0.0 } else { hit as f32 / n as f32 }
}

/// The rectangle the holder leaves, in cells, left, top, right, and
/// bottom, the right and bottom past the end: lines peeled from each
/// side while half their cells are the holder or light past the
/// film, until none moves. None when no line was peeled: the holder's
/// cells are then scattered, and no side is its.
fn holder_rect(kinds: &[Cell], gw: usize, gh: usize) -> Option<[usize; 4]> {
    let at = |x: usize, y: usize| kinds[y * gw + x];
    let outside = |k: Cell| matches!(k, Cell::Holder | Cell::Bright);
    let [mut x0, mut y0, mut x1, mut y1] = [0, 0, gw, gh];
    let mut moved = true;
    while moved {
        moved = false;
        while x1 - x0 > 2 && share((y0..y1).map(|y| at(x0, y)), outside) >= HOLDER_LINE {
            x0 += 1;
            moved = true;
        }
        while x1 - x0 > 2 && share((y0..y1).map(|y| at(x1 - 1, y)), outside) >= HOLDER_LINE {
            x1 -= 1;
            moved = true;
        }
        while y1 - y0 > 2 && share((x0..x1).map(|x| at(x, y0)), outside) >= HOLDER_LINE {
            y0 += 1;
            moved = true;
        }
        while y1 - y0 > 2 && share((x0..x1).map(|x| at(x, y1 - 1)), outside) >= HOLDER_LINE {
            y1 -= 1;
            moved = true;
        }
    }
    ([x0, y0, x1, y1] != [0, 0, gw, gh]).then_some([x0, y0, x1, y1])
}

/// The band [`EDGE_MARGIN`] of a rectangle's span takes inside each
/// of its sides, in cells.
fn margin(span: usize) -> usize {
    (EDGE_MARGIN * span as f32).ceil() as usize
}

/// The cells within `reach` cells of a marked one along a line of
/// `n` cells, `at(k)` the k-th: two sweeps, the distance to the last
/// marked cell carried each way, so the cost is two reads a cell
/// whatever the reach.
fn near_along(n: usize, reach: usize, at: impl Fn(usize) -> bool) -> Vec<bool> {
    let mut near = vec![false; n];
    let mut since = usize::MAX;
    for (k, near) in near.iter_mut().enumerate() {
        since = if at(k) { 0 } else { since.saturating_add(1) };
        *near = since <= reach;
    }
    since = usize::MAX;
    for k in (0..n).rev() {
        since = if at(k) { 0 } else { since.saturating_add(1) };
        near[k] |= since <= reach;
    }
    near
}

/// The cells within `mx` cells across and `my` down of a holder cell,
/// the holder's own included: a blurred holder edge, part holder and
/// part film, lies there. Dilated by rows, then by columns.
fn near_holder(kinds: &[Cell], gw: usize, gh: usize, mx: usize, my: usize) -> Vec<bool> {
    let mut across = vec![false; gw * gh];
    for y in 0..gh {
        let row = near_along(gw, mx, |x| kinds[y * gw + x] == Cell::Holder);
        across[y * gw..(y + 1) * gw].copy_from_slice(&row);
    }
    let mut near = vec![false; gw * gh];
    for x in 0..gw {
        let column = near_along(gh, my, |y| across[y * gw + x]);
        for (y, n) in column.into_iter().enumerate() {
            near[y * gw + x] = n;
        }
    }
    near
}

/// The picture area inside the holder's rectangle `rect`, in cells as
/// [`holder_rect`] gives them: a band inside every side, for the
/// holder's blurred edge and a dense lip, then a clear border peeled
/// up to [`CLEAR_CAP`] of the side and a band inside it. Only the
/// statistics leave these out; the picture is converted whole.
fn picture_area(kinds: &[Cell], gw: usize, gh: usize, rect: [usize; 4]) -> [usize; 4] {
    let at = |x: usize, y: usize| kinds[y * gw + x];
    let clear = |k: Cell| k == Cell::Clear;
    let [mut x0, mut y0, mut x1, mut y1] = rect;
    let (mx, my) = (margin(x1 - x0), margin(y1 - y0));
    let inset = |lo: &mut usize, hi: &mut usize, by: usize| {
        if *hi - *lo > 2 * by + 2 {
            *lo += by;
            *hi -= by;
        }
    };
    inset(&mut x0, &mut x1, mx);
    inset(&mut y0, &mut y1, my);
    // The clear border, from each side, capped.
    let (cap_x, cap_y) = (
        (CLEAR_CAP * gw as f32) as usize,
        (CLEAR_CAP * gh as f32) as usize,
    );
    let mut peeled = [0usize; 4];
    while peeled[0] < cap_x
        && x1 - x0 > 2
        && share((y0..y1).map(|y| at(x0, y)), clear) >= CLEAR_LINE
    {
        x0 += 1;
        peeled[0] += 1;
    }
    while peeled[1] < cap_y
        && y1 - y0 > 2
        && share((x0..x1).map(|x| at(x, y0)), clear) >= CLEAR_LINE
    {
        y0 += 1;
        peeled[1] += 1;
    }
    while peeled[2] < cap_x
        && x1 - x0 > 2
        && share((y0..y1).map(|y| at(x1 - 1, y)), clear) >= CLEAR_LINE
    {
        x1 -= 1;
        peeled[2] += 1;
    }
    while peeled[3] < cap_y
        && y1 - y0 > 2
        && share((x0..x1).map(|x| at(x, y1 - 1)), clear) >= CLEAR_LINE
    {
        y1 -= 1;
        peeled[3] += 1;
    }
    // And a band inside a clear border, where it meets the picture.
    if peeled[0] > 0 && x1 - x0 > mx + 2 {
        x0 += mx;
    }
    if peeled[1] > 0 && y1 - y0 > my + 2 {
        y0 += my;
    }
    if peeled[2] > 0 && x1 - x0 > mx + 2 {
        x1 -= mx;
    }
    if peeled[3] > 0 && y1 - y0 > my + 2 {
        y1 -= my;
    }
    [x0, y0, x1, y1]
}

/// The density of `transmittance` relative to `base`, in stops of
/// density: `0` at the base, positive for denser film. A channel
/// brighter than the base reads negative, which is correct.
fn relative_density(transmittance: f32, base: f32) -> f32 {
    -transmittance.max(FLOOR).log10() + base.max(FLOOR).log10()
}

/// The median of three values: the shared point when the channels
/// are linked, or for black and white film.
fn median3(v: [f32; 3]) -> f32 {
    let mut v = v;
    v.sort_by(|a, b| a.partial_cmp(b).expect("a density is finite"));
    v[1]
}

/// Whether the point (`x`, `y`), in fractions of the picture, is
/// within the outline `corners` draw, its edge included: on the
/// same side of each edge, whichever way round a mirror took the
/// corners. The outline is convex, as a crop's is.
fn inside(corners: &[[f32; 2]; 4], x: f32, y: f32) -> bool {
    let (mut neg, mut pos) = (false, false);
    for i in 0..4 {
        let [ax, ay] = corners[i];
        let [bx, by] = corners[(i + 1) % 4];
        let cross = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
        neg |= cross < -1e-7;
        pos |= cross > 1e-7;
    }
    !(neg && pos)
}

/// The frame's auto black and white points, per channel: the
/// 0.1th and 99.9th percentiles of density, after the base, the
/// balance, and the exposure (`shift` is the per-channel density the
/// balance and the exposure add, so the points are measured on the
/// density the mapping reads), and how they were measured.
///
/// Measured on the picture box-averaged into the measuring grid
/// ([`MEASURE_CELLS`]), not pixel by pixel: noise and the floor's
/// stray zeros average out, the more so the denser the negative and
/// the dimmer the channel, and the viewport's picture and a full-size
/// export read the same cells. The picture the stage receives is the
/// whole scan, crop or none: the crop is cut in the finish, after the
/// stage, so `measure` carries the crop's outline and only the cells
/// wholly inside it are read. With no crop, a frame in a
/// holder is measured inside the picture area [`holder_rect`] and
/// [`picture_area`] find. The holder's cells are never read, nor, in a holder, light
/// past the film. An outline that holds no cell measures as with no
/// crop; nothing left to read, and an empty picture, take the
/// defaults.
pub fn auto_points(
    image: &WorkingImage,
    base: [f32; 3],
    shift: [f32; 3],
    measure: Option<[[f32; 2]; 4]>,
) -> ([f32; 3], [f32; 3], Measured) {
    if image.width == 0 || image.height == 0 {
        return ([DEFAULT_BLACK; 3], [DEFAULT_WHITE; 3], Measured::default());
    }
    let grid = Grid::of(image);
    let (gw, gh) = (grid.width, grid.height);
    let first = classify(&grid, |_| true);
    let holders = first.iter().filter(|k| **k == Cell::Holder).count();
    let in_holder = holders as f32 >= HOLDER_PRESENT * first.len() as f32 && holders > 0;
    // In a holder with no crop, the clearest film is read again inside
    // the rectangle the holder leaves, short of the band along its
    // sides: light past the film along the holder's edge, a larger
    // share of the frame than the percentile reaches, would else stand
    // for the clearest film, and the clear border would not be found
    // against it.
    let rect = (measure.is_none() && in_holder)
        .then(|| holder_rect(&first, gw, gh))
        .flatten();
    let kinds = match rect {
        Some([x0, y0, x1, y1]) => {
            let (mx, my) = (margin(x1 - x0), margin(y1 - y0));
            let inside_rect = |i: usize| {
                let (x, y) = (i % gw, i / gw);
                (x0 + mx..x1.saturating_sub(mx)).contains(&x)
                    && (y0 + my..y1.saturating_sub(my)).contains(&y)
                    && first[i] != Cell::Holder
            };
            classify(&grid, inside_rect)
                .into_iter()
                .zip(&first)
                .map(|(k, &f)| if f == Cell::Holder { f } else { k })
                .collect()
        }
        None => first,
    };
    let mut measured = Measured {
        grid: (gw, gh),
        ..Measured::default()
    };
    // A cell is inside the crop when the whole of it is, so a cell
    // across the crop's edge does not bring the surround in; a crop
    // too small to hold a whole cell takes the cells whose centers
    // it holds, and one holding none measures as with no crop.
    let within = |gx: usize, gy: usize, whole: bool| {
        measure.is_none_or(|corners| {
            let (x, y) = (gx as f32 / gw as f32, gy as f32 / gh as f32);
            let (cw, ch) = (1.0 / gw as f32, 1.0 / gh as f32);
            if whole {
                [(x, y), (x + cw, y), (x, y + ch), (x + cw, y + ch)]
                    .iter()
                    .all(|&(x, y)| inside(&corners, x, y))
            } else {
                inside(&corners, x + 0.5 * cw, y + 0.5 * ch)
            }
        })
    };
    let any = |whole: bool| (0..gh).any(|gy| (0..gw).any(|gx| within(gx, gy, whole)));
    let whole = any(true);
    if measure.is_some() && !whole && !any(false) {
        return auto_points(image, base, shift, None);
    }
    let in_crop = |gx: usize, gy: usize| within(gx, gy, whole);
    let area = rect
        .map(|rect| picture_area(&kinds, gw, gh, rect))
        .filter(|[x0, y0, x1, y1]| ((x1 - x0) * (y1 - y0)) as f32 >= MIN_AREA * (gw * gh) as f32);
    measured.area = area.map(|[x0, y0, x1, y1]| {
        [
            x0 as f32 / gw as f32,
            y0 as f32 / gh as f32,
            x1 as f32 / gw as f32,
            y1 as f32 / gh as f32,
        ]
    });
    // A holder that takes no whole line (its corners, say) leaves no
    // rectangle to trim inside, but its edge is as blurred as any
    // holder's: the cells within the band of a holder cell are left
    // out, so the edge's mixed cells do not set the white.
    let near = (measure.is_none() && in_holder && area.is_none())
        .then(|| near_holder(&kinds, gw, gh, margin(gw), margin(gh)));
    let mut histogram = [[0u32; HISTOGRAM_BINS]; 3];
    for gy in 0..gh {
        for gx in 0..gw {
            let i = gy * gw + gx;
            if !in_crop(gx, gy) {
                measured.outside_crop += 1;
                continue;
            }
            match kinds[i] {
                Cell::Holder => {
                    measured.holder += 1;
                    continue;
                }
                Cell::Bright if in_holder => {
                    measured.bright += 1;
                    continue;
                }
                _ => {}
            }
            if let Some([x0, y0, x1, y1]) = area
                && !((x0..x1).contains(&gx) && (y0..y1).contains(&gy))
            {
                measured.border += 1;
                continue;
            }
            if near.as_ref().is_some_and(|near| near[i]) {
                measured.border += 1;
                continue;
            }
            measured.cells += 1;
            let t = grid.cells[i];
            for c in 0..3 {
                let d = relative_density(t[c], base[c]) + shift[c];
                let bin = ((d - HISTOGRAM_LOW) / HISTOGRAM_STEP).max(0.0) as usize;
                histogram[c][bin.min(HISTOGRAM_BINS - 1)] += 1;
            }
        }
    }
    let n = measured.cells;
    if n == 0 {
        return ([DEFAULT_BLACK; 3], [DEFAULT_WHITE; 3], measured);
    }
    let at = |channel: usize, percentile: f32| -> f32 {
        let want = (percentile * n as f32).ceil().max(1.0) as u32;
        let mut seen = 0u32;
        for (bin, count) in histogram[channel].iter().enumerate() {
            seen += count;
            if seen >= want {
                return HISTOGRAM_LOW + (bin as f32 + 0.5) * HISTOGRAM_STEP;
            }
        }
        HISTOGRAM_HIGH
    };
    let black = [0, 1, 2].map(|c| at(c, AUTO_BLACK_PERCENTILE));
    let white = [0, 1, 2].map(|c| at(c, AUTO_WHITE_PERCENTILE));
    (black, white, measured)
}

/// Convert `image` in place, from a negative to a positive, and
/// say what was used and what was clipped. Pure and deterministic:
/// the same image and options give the same output, bit for bit.
/// A Slide is a no-op, and the image is left untouched. The
/// positive is linear scene light: black maps to 0, white to 1,
/// and past white passes through above 1.0, unclipped.
pub fn negative(image: &mut WorkingImage, options: &NegativeOptions) -> NegativeStats {
    // A black and white negative is neutral by construction: one
    // base, one balance, and one pair of points for all three
    // channels, so a tinted sampled base or a per-channel balance
    // cannot put a color cast on a mono conversion.
    let base = match options.film_type {
        NegativeKind::BlackWhiteNegative => {
            let mean = (options.base[0] + options.base[1] + options.base[2]) / 3.0;
            [mean; 3]
        }
        _ => options.base,
    };
    let balance = match options.film_type {
        NegativeKind::BlackWhiteNegative => {
            let mean = (options.balance[0] + options.balance[1] + options.balance[2]) / 3.0;
            [mean; 3]
        }
        _ => options.balance,
    };
    let stats = |black: [f32; 3],
                 white: [f32; 3],
                 clipped: usize,
                 floor_channels: usize,
                 measured: Option<Measured>| NegativeStats {
        base,
        black,
        white,
        auto: options.auto_black_white,
        clipped,
        floor_channels,
        measured,
    };
    if options.film_type == NegativeKind::Slide {
        return stats(options.black, options.white, 0, 0, None);
    }
    let shift = [0, 1, 2].map(|c| (balance[c] + options.exposure) * DENSITY_PER_STOP);
    let (mut black, mut white, measured) = if options.auto_black_white {
        let (black, white, measured) = auto_points(image, base, shift, options.measure);
        (black, white, Some(measured))
    } else {
        (options.black, options.white, None)
    };
    // Auto points stay per channel: that is what settles the
    // color. The link shares only the manual points, and black
    // and white film shares always, neutral by construction.
    if (!options.auto_black_white && options.black_white_linked)
        || options.film_type == NegativeKind::BlackWhiteNegative
    {
        let shared_black = median3(black);
        let shared_white = median3(white);
        black = [shared_black; 3];
        white = [shared_white; 3];
    }
    // White stands above Black in every channel, whatever was
    // stored: a white at or under the black would invert the
    // mapping or divide by nothing.
    for c in 0..3 {
        white[c] = white[c].max(black[c] + MIN_POINT_GAP);
    }
    let base_density = base.map(|b| -b.max(FLOOR).log10());
    let scene_black: [f32; 3] = black.map(|b| 10f32.powf(b / GAMMA));
    let scene_white: [f32; 3] = white.map(|w| 10f32.powf(w / GAMMA));
    let clipped = AtomicUsize::new(0);
    let floor_channels = AtomicUsize::new(0);
    image.data.par_chunks_mut(3).for_each(|px| {
        let mut floor_here = 0;
        for c in 0..3 {
            if px[c] <= FLOOR {
                floor_here += 1;
            }
            let d = -px[c].max(FLOOR).log10() - base_density[c] + shift[c];
            let scene = 10f32.powf(d / GAMMA);
            let range = (scene_white[c] - scene_black[c]).max(0.001);
            px[c] = ((scene - scene_black[c]) / range).max(0.0);
        }
        if floor_here > 0 {
            clipped.fetch_add(1, Ordering::Relaxed);
            floor_channels.fetch_add(floor_here, Ordering::Relaxed);
        }
    });
    stats(
        black,
        white,
        clipped.load(Ordering::Relaxed),
        floor_channels.load(Ordering::Relaxed),
        measured,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-row image of the pixels given.
    fn image_of(pixels: &[[f32; 3]]) -> WorkingImage {
        let data: Vec<f32> = pixels.iter().flatten().copied().collect();
        WorkingImage::from_data(pixels.len(), 1, data).expect("a row of pixels")
    }

    /// Options at a base, with manual black and white points, the
    /// channels unlinked so each channel's own points are read.
    fn manual(base: [f32; 3], black: [f32; 3], white: [f32; 3]) -> NegativeOptions {
        NegativeOptions {
            base,
            black,
            white,
            black_white_linked: false,
            ..NegativeOptions::default()
        }
    }

    /// The transmittance of a density `d` above `base`: what a patch
    /// of that density scans as, computed here, not by the op.
    fn transmittance(base: f32, d: f32) -> f32 {
        base * 10f32.powf(-d)
    }

    /// The positive of a density `d` over black and white points,
    /// by the op's formula, computed here, not by the op.
    fn positive(d: f32, black: f32, white: f32) -> f32 {
        let scene = 10f32.powf(d / GAMMA);
        let scene_black = 10f32.powf(black / GAMMA);
        let scene_white = 10f32.powf(white / GAMMA);
        ((scene - scene_black) / (scene_white - scene_black)).max(0.0)
    }

    /// Two pixels the same within f32 rounding in a log: a density
    /// through `log10` and back rarely lands on 1.0 exactly.
    fn assert_close(got: [f32; 3], want: [f32; 3]) {
        for c in 0..3 {
            assert!(
                (got[c] - want[c]).abs() < 1e-5,
                "channel {c}: {got:?} is not {want:?}"
            );
        }
    }

    #[test]
    fn the_floor_is_the_density_ceiling_and_a_stop_is_gamma_times_0_3() {
        assert!((FLOOR.log10() + DENSITY_CEILING).abs() < 1e-6);
        assert_eq!(FLOOR, 0.0001);
        assert_eq!(GAMMA, 0.6);
        assert!((DENSITY_PER_STOP - 0.18).abs() < 1e-6);
    }

    #[test]
    fn clear_film_maps_to_black_not_white() {
        let base = [0.8, 0.5, 0.3];
        let mut image = image_of(&[base]);
        let stats = negative(&mut image, &manual(base, [0.0; 3], [0.6; 3]));
        assert_eq!(image.pixel(0, 0), [0.0; 3]);
        assert_eq!(stats.clipped, 0);
        assert_eq!(stats.floor_channels, 0);
        // And a dense negative maps past white, unclipped.
        let mut dense = image_of(&[[
            transmittance(base[0], 2.3),
            transmittance(base[1], 2.3),
            transmittance(base[2], 2.3),
        ]]);
        negative(&mut dense, &manual(base, [0.0; 3], [2.0; 3]));
        assert!(dense.pixel(0, 0).iter().all(|v| *v > 1.0));
    }

    #[test]
    fn a_density_maps_to_its_scene_light() {
        let base = [0.8, 0.5, 0.3];
        let pixel = [
            transmittance(base[0], 0.3),
            transmittance(base[1], 0.3),
            transmittance(base[2], 0.3),
        ];
        let mut image = image_of(&[pixel]);
        negative(&mut image, &manual(base, [0.0; 3], [0.6; 3]));
        // d is 0.3 in every channel: scene 10^0.5 over black 1 and
        // white 10.
        let want = positive(0.3, 0.0, 0.6);
        assert_close(image.pixel(0, 0), [want; 3]);
    }

    #[test]
    fn a_density_below_base_is_not_clamped_before_the_mapping() {
        // A channel brighter than the base is a negative density,
        // and it must reach the mapping: clamping it to zero first
        // would crush the brightest highlights. Below black it
        // clamps at 0, since scene light cannot go negative.
        let base = [0.8, 0.5, 0.3];
        let pixel = [
            transmittance(base[0], -0.3),
            transmittance(base[1], -0.3),
            transmittance(base[2], -0.3),
        ];
        let mut image = image_of(&[pixel]);
        negative(&mut image, &manual(base, [-0.6; 3], [0.6; 3]));
        // d is -0.3, over black -0.6 and white 0.6.
        let want = positive(-0.3, -0.6, 0.6);
        assert!(want > 0.0, "a density above black stays above 0");
        assert_close(image.pixel(0, 0), [want; 3]);
    }

    #[test]
    fn the_black_and_white_points_map_0_half_and_1() {
        let base = [0.5; 3];
        let black = [0.0; 3];
        let white = [0.6; 3];
        // Densities 0.0, 0.3, and 0.6: scene 1, 10^0.5, and 10.
        let pixels = [
            [transmittance(0.5, 0.0); 3],
            [transmittance(0.5, 0.3); 3],
            [transmittance(0.5, 0.6); 3],
        ];
        let mut image = image_of(&pixels);
        negative(&mut image, &manual(base, black, white));
        assert_eq!(image.pixel(0, 0), [0.0; 3]);
        assert!((image.pixel(1, 0)[0] - positive(0.3, 0.0, 0.6)).abs() < 1e-5);
        assert_close(image.pixel(2, 0), [1.0; 3]);
    }

    #[test]
    fn balance_plus_one_stop_brightens_that_channel_only() {
        let base = [0.5; 3];
        let mut image = image_of(&[[0.5; 3]]);
        let mut options = manual(base, [0.0; 3], [0.6; 3]);
        options.balance = [1.0, 0.0, 0.0];
        negative(&mut image, &options);
        // Red gains 0.18 of density: scene 10^0.3 over black 1 and
        // white 10.
        let want = positive(0.18, 0.0, 0.6);
        assert!((image.pixel(0, 0)[0] - want).abs() < 1e-5);
        assert_eq!(image.pixel(0, 0)[1], 0.0);
        assert_eq!(image.pixel(0, 0)[2], 0.0);
    }

    #[test]
    fn exposure_plus_one_stop_brightens_every_channel() {
        let base = [0.5; 3];
        let mut image = image_of(&[[0.5; 3]]);
        let mut options = manual(base, [0.0; 3], [0.6; 3]);
        options.exposure = 1.0;
        negative(&mut image, &options);
        let want = positive(0.18, 0.0, 0.6);
        for c in 0..3 {
            assert!((image.pixel(0, 0)[c] - want).abs() < 1e-5, "{c}");
        }
    }

    #[test]
    fn a_step_wedge_of_known_gamma_comes_back_linear_in_scene_light() {
        // A wedge of scene light from black to white in equal scene
        // steps: each patch's density is gamma times the log of its
        // scene light, as a negative of gamma 0.6 records it. The
        // conversion must hand back the scene steps themselves,
        // linear, within f32 log round-trip tolerance.
        let base = [0.5; 3];
        let black = 0.0;
        let white = 0.6;
        let scene_black = 10f32.powf(black / GAMMA);
        let scene_white = 10f32.powf(white / GAMMA);
        let steps = 11;
        let pixels: Vec<[f32; 3]> = (0..steps)
            .map(|i| {
                let scene =
                    scene_black + (scene_white - scene_black) * i as f32 / (steps - 1) as f32;
                let d = GAMMA * scene.log10();
                [transmittance(0.5, d); 3]
            })
            .collect();
        let mut image = image_of(&pixels);
        negative(&mut image, &manual(base, [black; 3], [white; 3]));
        for (i, px) in pixels.iter().enumerate() {
            let _ = px;
            let want = i as f32 / (steps - 1) as f32;
            let got = image.pixel(i, 0)[0];
            assert!((got - want).abs() < 1e-4, "step {i}: {got} is not {want}");
        }
    }

    #[test]
    fn a_frame_whose_densest_tone_is_past_white_arrives_above_one_unclipped() {
        // The densest tone sits 0.3 of density past white: its scene
        // light is past the white scene, and the positive passes it
        // through above 1.0 instead of clipping it there.
        let base = [0.5; 3];
        let black = 0.0;
        let white = 0.6;
        let pixels = [
            [transmittance(0.5, 0.0); 3],
            [transmittance(0.5, 0.3); 3],
            [transmittance(0.5, 0.9); 3],
        ];
        let mut image = image_of(&pixels);
        negative(&mut image, &manual(base, [black; 3], [white; 3]));
        let want = positive(0.9, black, white);
        assert!(want > 1.0, "the densest tone is past white: {want}");
        assert!((image.pixel(2, 0)[0] - want).abs() < 1e-5);
        assert!(image.pixel(2, 0)[0] > 1.0, "not clipped at 1");
    }

    #[test]
    fn a_pixel_at_zero_is_the_ceiling_not_nan_and_is_counted() {
        let mut image = image_of(&[[0.0, 0.0, 0.0], [2.0, 0.5, 0.25]]);
        let stats = negative(&mut image, &manual([1.0; 3], [0.0; 3], [0.6; 3]));
        // The zero pixel is density 4.0, past white, so above 1.0,
        // and finite.
        assert!(image.pixel(0, 0).iter().all(|v| *v > 1.0));
        assert!(image.pixel(0, 0).iter().all(|v| v.is_finite()));
        // The bright pixel: densities -0.301, 0.301, 0.602, the
        // first below black, clamped at 0.
        assert!((image.pixel(1, 0)[0] - 0.0).abs() < 1e-5);
        assert!(
            (image.pixel(1, 0)[1] - positive(std::f32::consts::LOG10_2, 0.0, 0.6)).abs() < 1e-4
        );
        assert!(
            (image.pixel(1, 0)[2] - positive(2.0 * std::f32::consts::LOG10_2, 0.0, 0.6)).abs()
                < 1e-4
        );
        assert_eq!(stats.clipped, 1, "one pixel at the floor");
        assert_eq!(stats.floor_channels, 3, "its three channels");
    }

    #[test]
    fn the_mapping_is_monotone_in_density() {
        let base = [0.5; 3];
        let pixels: Vec<[f32; 3]> = (0..=30)
            .map(|i| [transmittance(0.5, i as f32 * 0.1); 3])
            .collect();
        let mut image = image_of(&pixels);
        negative(&mut image, &manual(base, [0.0; 3], [2.0; 3]));
        let mut last = -1.0f32;
        for x in 0..pixels.len() {
            let v = image.pixel(x, 0)[0];
            assert!(v >= last, "density step {x}: {v} after {last}");
            last = v;
        }
        assert_eq!(image.pixel(0, 0)[0], 0.0);
        assert!(
            (image.pixel(20, 0)[0] - 1.0).abs() < 1e-5,
            "density 2.0 is white"
        );
        assert!(
            image.pixel(30, 0)[0] > 1.0,
            "past white passes through, unclipped"
        );
    }

    #[test]
    fn density_inversion_keeps_the_highlights_room_a_plain_flip_does_not() {
        // Two dense patches, 0.3 of density apart, both bright scene.
        // Density inversion spreads each stop the same distance
        // apart in scene light, so the highlights keep their room,
        // while a plain flip crowds them.
        let base = [0.5; 3];
        let sky = [transmittance(0.5, 1.0), transmittance(0.5, 1.3)];
        let mut image = image_of(&[[sky[0]; 3], [sky[1]; 3]]);
        negative(&mut image, &manual(base, [0.0; 3], [0.6; 3]));
        let density_gap = (image.pixel(1, 0)[0] - image.pixel(0, 0)[0]).abs();
        // The gap in scene light over the white scene of 10.
        let want = positive(1.3, 0.0, 0.6) - positive(1.0, 0.0, 0.6);
        assert!((density_gap - want).abs() < 1e-5, "{density_gap}");
        // The plain flip of the same two scan values.
        let plain_gap = ((1.0 - sky[1]) - (1.0 - sky[0])).abs();
        assert!(
            density_gap > plain_gap * 2.0,
            "{density_gap} vs {plain_gap}"
        );
    }

    #[test]
    fn black_and_white_is_neutral_even_off_a_tinted_base() {
        // A neutral grey through a tinted base: the shared base and
        // the shared points leave no channel standing apart.
        let base = [0.9, 0.7, 0.5];
        let mut image = image_of(&[[0.4, 0.4, 0.4]]);
        let options = NegativeOptions {
            film_type: NegativeKind::BlackWhiteNegative,
            base,
            black: [0.1, 0.2, 0.3],
            white: [1.7, 1.8, 1.9],
            ..NegativeOptions::default()
        };
        let stats = negative(&mut image, &options);
        let px = image.pixel(0, 0);
        assert_eq!(px[0], px[1]);
        assert_eq!(px[1], px[2]);
        assert_eq!(stats.black, [0.2; 3], "the median of the three");
        assert_eq!(stats.white, [1.8; 3]);
        assert_eq!(stats.base, [0.7; 3], "the mean of the base");
    }

    #[test]
    fn black_and_white_shares_the_balance_too() {
        // A per-channel balance must not tint a mono conversion:
        // [1, -1, 0] shares to a mean of zero, so the pixel lands
        // where an unfiltered one does, and [1, 1, 1] shares to
        // one stop, a uniform brightening. By hand, base mean 0.7,
        // density of 0.4 is 0.39794, base density 0.15490, so d is
        // 0.24304; over black 0.2 and white 1.8, scene is
        // 10^(0.24304 / 0.6), black scene 10^(0.2 / 0.6), white
        // scene 10^(1.8 / 0.6), and the positive is their span.
        let base = [0.9, 0.7, 0.5];
        let mut image = image_of(&[[0.4, 0.4, 0.4]]);
        let options = NegativeOptions {
            film_type: NegativeKind::BlackWhiteNegative,
            base,
            balance: [1.0, -1.0, 0.0],
            black: [0.1, 0.2, 0.3],
            white: [1.7, 1.8, 1.9],
            ..NegativeOptions::default()
        };
        negative(&mut image, &options);
        let px = image.pixel(0, 0);
        assert_eq!(px[0], px[1]);
        assert_eq!(px[1], px[2]);
        assert_close(px, [positive(0.24304, 0.2, 1.8); 3]);
        let mut image = image_of(&[[0.4, 0.4, 0.4]]);
        let options = NegativeOptions {
            balance: [1.0; 3],
            ..options
        };
        negative(&mut image, &options);
        let px = image.pixel(0, 0);
        assert_eq!(px[0], px[1]);
        assert_eq!(px[1], px[2]);
        assert_close(px, [positive(0.24304 + 0.18, 0.2, 1.8); 3]);
    }

    #[test]
    fn linked_channels_share_the_median_and_unlinked_keep_theirs() {
        let base = [0.5; 3];
        let linked = NegativeOptions {
            black_white_linked: true,
            ..manual(base, [0.1, 0.2, 0.3], [1.7, 1.8, 1.9])
        };
        let mut image = image_of(&[[0.5; 3]]);
        let stats = negative(&mut image, &linked);
        assert_eq!(stats.black, [0.2; 3]);
        assert_eq!(stats.white, [1.8; 3]);
        let unlinked = NegativeOptions {
            black_white_linked: false,
            ..linked
        };
        let mut image = image_of(&[[0.5; 3]]);
        let stats = negative(&mut image, &unlinked);
        assert_eq!(stats.black, [0.1, 0.2, 0.3]);
        assert_eq!(stats.white, [1.7, 1.8, 1.9]);
    }

    #[test]
    fn the_auto_points_measure_the_frames_histogram_after_balance_and_exposure() {
        // A thousand pixels, densities spread evenly from 0 to 2
        // relative to the base: the 0.1th percentile is near 0.002
        // and the 99.9th near 1.998.
        let base = [0.5; 3];
        let pixels: Vec<[f32; 3]> = (0..1000)
            .map(|i| [transmittance(0.5, 2.0 * i as f32 / 999.0); 3])
            .collect();
        let image = image_of(&pixels);
        let (black, white, _) = auto_points(&image, base, [0.0; 3], None);
        assert!((black[0] - 0.002).abs() < 0.02, "{black:?}");
        assert!((white[0] - 1.998).abs() < 0.02, "{white:?}");
        // And the op with auto on maps the frame's ends to 0 and 1.
        let mut image = image_of(&pixels);
        let options = NegativeOptions {
            base,
            auto_black_white: true,
            ..NegativeOptions::default()
        };
        let stats = negative(&mut image, &options);
        assert!(stats.auto);
        assert_eq!(image.pixel(0, 0)[0], 0.0, "the thinnest pixel");
        // The densest pixel sits at the densest cell the auto white
        // measures, the mean of it and its neighbor, so it arrives
        // at about 1.0.
        assert!(
            (image.pixel(999, 0)[0] - 1.0).abs() < 0.05,
            "the densest pixel"
        );
        // A stop of exposure moves the measured points by the same
        // 0.18 of density, so with auto on it moves nothing visible:
        // the frame's ends still map to 0 and 1.
        let mut image = image_of(&pixels);
        let options = NegativeOptions {
            base,
            exposure: 1.0,
            auto_black_white: true,
            ..NegativeOptions::default()
        };
        let stats = negative(&mut image, &options);
        assert!((stats.black[0] - 0.182).abs() < 0.02, "{stats:?}");
        assert!((stats.white[0] - 2.178).abs() < 0.02, "{stats:?}");
        assert_eq!(image.pixel(0, 0)[0], 0.0, "the thinnest pixel");
        assert!(
            (image.pixel(999, 0)[0] - 1.0).abs() < 0.05,
            "the densest pixel"
        );
    }

    #[test]
    fn the_auto_points_measure_inside_the_crop_and_stay_per_channel() {
        // A hundred pixels in a row: the middle fifty are the
        // frame, densities 0 to 1 by channel at three offsets, and
        // the surround is clear film at one end and dense at the
        // other, which would set both points if it were measured.
        let base = [0.5; 3];
        let mut pixels = vec![[0.5; 3]; 25];
        for i in 0..50 {
            let d = i as f32 / 49.0;
            pixels.push([
                transmittance(0.5, d),
                transmittance(0.5, d + 0.5),
                transmittance(0.5, d + 1.0),
            ]);
        }
        pixels.extend(vec![[transmittance(0.5, 3.0); 3]; 25]);
        let image = image_of(&pixels);
        let crop = Some([[0.25, 0.0], [0.75, 0.0], [0.75, 1.0], [0.25, 1.0]]);
        let (black, white, _) = auto_points(&image, base, [0.0; 3], crop);
        for c in 0..3 {
            assert!((black[c] - 0.5 * c as f32).abs() < 0.03, "{black:?}");
            assert!(
                (white[c] - (1.0 + 0.5 * c as f32)).abs() < 0.03,
                "{white:?}"
            );
        }
        // Linked, the auto points still stay per channel: the link
        // is the manual points' alone.
        let mut image = image_of(&pixels);
        let options = NegativeOptions {
            base,
            auto_black_white: true,
            black_white_linked: true,
            measure: crop,
            ..NegativeOptions::default()
        };
        let stats = negative(&mut image, &options);
        assert!(
            stats.black[0] < stats.black[1] && stats.black[1] < stats.black[2],
            "{stats:?}"
        );
        assert!(
            stats.white[0] < stats.white[1] && stats.white[1] < stats.white[2],
            "{stats:?}"
        );
        // An outline holding no pixel measures the whole picture.
        let past = Some([[2.0, 2.0], [3.0, 2.0], [3.0, 3.0], [2.0, 3.0]]);
        assert_eq!(
            auto_points(&image, base, [0.0; 3], past),
            auto_points(&image, base, [0.0; 3], None)
        );
    }

    /// The base of the measuring fixtures: an orange mask with a dim
    /// blue, as a camera scan of color negative film reads.
    const SCAN_BASE: [f32; 3] = [0.46, 0.24, 0.06];

    /// The picture's densities above the base at (`u`, `v`), in
    /// fractions of the picture: a smooth field whose ends lie inside
    /// the picture, not at its edges, per channel from `0.02, 0.04,
    /// 0.2` to `0.84, 1.07, 1.33`, the spans of a real frame.
    fn scene_density(u: f32, v: f32) -> [f32; 3] {
        let tau = std::f32::consts::TAU;
        let f = 0.5 + 0.5 * (tau * u).sin() * (tau * v).sin();
        let (lo, hi) = ([0.02, 0.04, 0.2], [0.84, 1.07, 1.33]);
        [0, 1, 2].map(|c| lo[c] + (hi[c] - lo[c]) * f)
    }

    /// A small deterministic generator for the fixtures' noise, so a
    /// test needs no random crate and gives the same picture each run.
    struct Lcg(u64);

    impl Lcg {
        /// Uniform in [0, 1).
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    /// An image `w` by `h` of `pixel(x, y)`.
    fn image_by(
        w: usize,
        h: usize,
        mut pixel: impl FnMut(usize, usize) -> [f32; 3],
    ) -> WorkingImage {
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                data.extend(pixel(x, y));
            }
        }
        WorkingImage::from_data(w, h, data).expect("the fixture's size")
    }

    /// The scene of [`scene_density`] scanned through [`SCAN_BASE`],
    /// `w` by `h`, clean.
    fn clean_scan(w: usize, h: usize) -> WorkingImage {
        image_by(w, h, |x, y| {
            let d = scene_density((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        })
    }

    /// The same scan with a camera's noise, five percent of each
    /// sample, and in the dim blue a share of samples at zero or the
    /// floor, as the noise and the demosaic leave them.
    fn noisy_scan(w: usize, h: usize, floor_share: f32) -> WorkingImage {
        let mut rng = Lcg(7);
        let clean = clean_scan(w, h);
        image_by(w, h, |x, y| {
            let mut px = clean.pixel(x, y);
            for v in &mut px {
                *v *= 1.0 + 0.1 * (rng.next() - 0.5);
            }
            let floor = rng.next();
            if floor < floor_share {
                px[2] = if floor < floor_share / 2.0 {
                    0.0
                } else {
                    FLOOR
                };
            }
            px
        })
    }

    /// The points as the stage measured them before the grid: the
    /// percentiles of every pixel's density, the floor counted. For
    /// the tests that show a fixture would have moved them.
    fn pixelwise_points(image: &WorkingImage, base: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        let at = |c: usize, p: f32| {
            let values: Vec<f32> = (0..image.height)
                .flat_map(|y| (0..image.width).map(move |x| (x, y)))
                .map(|(x, y)| relative_density(image.pixel(x, y)[c], base[c]))
                .collect();
            percentile_of(values, p)
        };
        (
            [0, 1, 2].map(|c| at(c, AUTO_BLACK_PERCENTILE)),
            [0, 1, 2].map(|c| at(c, AUTO_WHITE_PERCENTILE)),
        )
    }

    /// Two sets of points the same within `tolerance` of density.
    fn assert_points_near(
        got: ([f32; 3], [f32; 3]),
        want: ([f32; 3], [f32; 3]),
        tolerance: f32,
        what: &str,
    ) {
        for c in 0..3 {
            assert!(
                (got.0[c] - want.0[c]).abs() <= tolerance
                    && (got.1[c] - want.1[c]).abs() <= tolerance,
                "{what}, channel {c}: {got:?} is not {want:?} within {tolerance}"
            );
        }
    }

    /// The points alone.
    fn points(image: &WorkingImage, base: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        let (black, white, _) = auto_points(image, base, [0.0; 3], None);
        (black, white)
    }

    #[test]
    fn noise_and_floor_samples_in_a_dim_channel_do_not_set_its_points() {
        // Three samples in a thousand of the blue at zero or the
        // floor: read pixel by pixel they are the densest blue there
        // is, and its white lands on the ceiling; read on the grid
        // they average out with their cell, and the points are the
        // clean picture's within 0.03 of density.
        let (w, h) = (2048, 1536);
        let clean = points(&clean_scan(w, h), SCAN_BASE);
        let noisy = noisy_scan(w, h, 0.003);
        assert_points_near(points(&noisy, SCAN_BASE), clean, 0.03, "the noisy scan");
        let (_, pixelwise_white) = pixelwise_points(&noisy, SCAN_BASE);
        assert!(
            pixelwise_white[2] > clean.1[2] + 1.0,
            "the fixture sets the blue's white pixel by pixel: {pixelwise_white:?}"
        );
        // Noise alone, no floor: pixel by pixel it widens the points.
        let noisy = noisy_scan(w, h, 0.0);
        assert_points_near(points(&noisy, SCAN_BASE), clean, 0.03, "noise alone");
    }

    /// A frame in a black holder, as a camera scan of a medium format
    /// negative reads, `w` by `h`: the holder at 3.2 of density over
    /// the base left of 0.25, right of 0.96, above 0.02 and below
    /// 0.98; inside it, a dense lip along the top to 0.035 at 2.2, a
    /// clear border at the base below 0.9, its light falling off by
    /// 0.08 across it, and between them the picture of
    /// [`scene_density`]. Returns the frame and the picture area's
    /// left, top, right, and bottom in pixels.
    fn scan_in_a_holder(w: usize, h: usize) -> (WorkingImage, [usize; 4]) {
        let at = |f: f32, n: usize| (f * n as f32).round() as usize;
        let area = [at(0.25, w), at(0.035, h), at(0.96, w), at(0.9, h)];
        let frame = image_by(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let d = if !(0.25..0.96).contains(&u) || !(0.02..0.98).contains(&v) {
                [3.2; 3]
            } else if v < 0.035 {
                [2.2; 3]
            } else if v >= 0.9 {
                [0.08 * (u - 0.25) / 0.71; 3]
            } else {
                scene_density(
                    (x - area[0]) as f32 / (area[2] - area[0]) as f32,
                    (y - area[1]) as f32 / (area[3] - area[1]) as f32,
                )
            };
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        });
        (frame, area)
    }

    #[test]
    fn with_no_crop_the_holder_and_the_clear_border_do_not_set_the_points() {
        let (w, h) = (1600, 1200);
        let (frame, [x0, y0, x1, y1]) = scan_in_a_holder(w, h);
        let picture = image_by(x1 - x0, y1 - y0, |x, y| frame.pixel(x0 + x, y0 + y));
        let alone = points(&picture, SCAN_BASE);
        let (black, white, measured) = auto_points(&frame, SCAN_BASE, [0.0; 3], None);
        assert_points_near((black, white), alone, 0.03, "the frame in its holder");
        assert!(measured.holder > 0 && measured.border > 0, "{measured:?}");
        let [l, t, r, b] = measured.area.expect("a picture area");
        assert!(l > 0.25 && t > 0.02 && r < 0.96 && b < 0.9, "{measured:?}");
        assert!(l < 0.3 && t < 0.1 && r > 0.9 && b > 0.8, "{measured:?}");
        // Before, the holder set the white and the border the black.
        let (pixel_black, pixel_white) = pixelwise_points(&frame, SCAN_BASE);
        assert!(pixel_white.iter().all(|w| *w > 2.7), "{pixel_white:?}");
        assert!(pixel_black[2] < alone.0[2] - 0.1, "{pixel_black:?}");
        // A crop inside the picture area still measures inside it
        // alone, as before.
        let crop = [
            [x0 as f32 / w as f32, y0 as f32 / h as f32],
            [x1 as f32 / w as f32, y0 as f32 / h as f32],
            [x1 as f32 / w as f32, y1 as f32 / h as f32],
            [x0 as f32 / w as f32, y1 as f32 / h as f32],
        ];
        let (black, white, measured) = auto_points(&frame, SCAN_BASE, [0.0; 3], Some(crop));
        assert_points_near((black, white), alone, 0.03, "the frame cropped");
        assert_eq!(measured.area, None, "a crop is the picture area");
    }

    #[test]
    fn a_frame_with_no_holder_keeps_its_points_dark_and_bright_content_and_all() {
        // A night sky at the clear film along the top, a sky dense
        // at 2.3 in every channel down the left, and the picture
        // between: nothing the holder's or a border's is cut, and
        // the points are what the pixels' percentiles were.
        let (w, h) = (1200, 900);
        let frame = image_by(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let d = if v < 0.3 {
                [0.0; 3]
            } else if u < 0.2 {
                [2.3; 3]
            } else {
                scene_density(u, v)
            };
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        });
        let (black, white, measured) = auto_points(&frame, SCAN_BASE, [0.0; 3], None);
        assert_eq!(measured.area, None);
        assert_eq!(
            (measured.holder, measured.bright, measured.border),
            (0, 0, 0)
        );
        let (gw, gh) = measured.grid;
        assert_eq!(measured.cells, gw * gh, "every cell read");
        assert_points_near(
            (black, white),
            pixelwise_points(&frame, SCAN_BASE),
            0.02,
            "no holder",
        );
        assert!(
            black.iter().all(|b| b.abs() < 0.01),
            "the night sky: {black:?}"
        );
        assert!(
            white.iter().all(|w| (w - 2.3).abs() < 0.01),
            "the dense sky: {white:?}"
        );
    }

    /// `image` box-binned by `k`, as a reduced picture is.
    fn binned(image: &WorkingImage, k: usize) -> WorkingImage {
        image_by(image.width / k, image.height / k, |x, y| {
            let mut sum = [0f32; 3];
            for dy in 0..k {
                for dx in 0..k {
                    let px = image.pixel(x * k + dx, y * k + dy);
                    for c in 0..3 {
                        sum[c] += px[c];
                    }
                }
            }
            sum.map(|s| s / (k * k) as f32)
        })
    }

    #[test]
    fn a_reduced_picture_measures_as_the_full_size_one_does() {
        // The viewport's picture and an export's are the same frame
        // at two sizes: the grid's cells are the same shares of it,
        // so the points agree within 0.02 of density, noise, floor,
        // and holder and all; the sizes are not multiples of the
        // grid, so the cells do not line up to the pixel.
        let noisy = noisy_scan(2000, 1500, 0.003);
        for k in [2, 3] {
            assert_points_near(
                points(&binned(&noisy, k), SCAN_BASE),
                points(&noisy, SCAN_BASE),
                0.02,
                &format!("the noisy scan binned by {k}"),
            );
        }
        let (frame, _) = scan_in_a_holder(2000, 1500);
        for k in [2, 3] {
            assert_points_near(
                points(&binned(&frame, k), SCAN_BASE),
                points(&frame, SCAN_BASE),
                0.02,
                &format!("the frame in its holder binned by {k}"),
            );
        }
    }

    #[test]
    fn light_past_the_film_along_the_holder_does_not_stand_for_the_clearest_film() {
        // The holder's frame with a band of light past the film along
        // its bottom edge, a hundredth of the height across the
        // film's width: more of the frame than the clearest film's
        // percentile reaches, so read over the whole frame it would
        // stand for the clearest film, the clear border would not be
        // found against it, and the border would set the black.
        let (w, h) = (1600, 1200);
        let (holder, [x0, y0, x1, y1]) = scan_in_a_holder(w, h);
        let frame = image_by(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            if (0.25..0.96).contains(&u) && (0.97..0.98).contains(&v) {
                [0.9; 3]
            } else {
                holder.pixel(x, y)
            }
        });
        let picture = image_by(x1 - x0, y1 - y0, |x, y| frame.pixel(x0 + x, y0 + y));
        let alone = points(&picture, SCAN_BASE);
        let (black, white, measured) = auto_points(&frame, SCAN_BASE, [0.0; 3], None);
        assert_points_near((black, white), alone, 0.03, "the leaky holder");
        assert!(measured.bright > 0, "{measured:?}");
        let [_, _, _, b] = measured.area.expect("a picture area");
        assert!(b < 0.9, "the clear border left out: {measured:?}");
    }

    #[test]
    fn light_past_the_film_inside_the_picture_area_is_left_out() {
        // Ten pinholes of light inside the picture area, too few to
        // stand for the clearest film: their cells are light past the
        // film, counted and left out, and the points are the
        // picture's.
        let (w, h) = (1600, 1200);
        let (holder, [x0, y0, x1, y1]) = scan_in_a_holder(w, h);
        let pinhole = |x: usize, y: usize| {
            (0..10).any(|i| {
                let (px, py) = (x0 + 60 + i * 90, y0 + 100 + (i % 3) * 250);
                (px..px + 8).contains(&x) && (py..py + 8).contains(&y)
            })
        };
        let frame = image_by(w, h, |x, y| {
            if pinhole(x, y) {
                [0.9; 3]
            } else {
                holder.pixel(x, y)
            }
        });
        let picture = image_by(x1 - x0, y1 - y0, |x, y| holder.pixel(x0 + x, y0 + y));
        let (black, white, measured) = auto_points(&frame, SCAN_BASE, [0.0; 3], None);
        assert!(measured.bright >= 10, "each pinhole's cells: {measured:?}");
        assert_points_near(
            (black, white),
            points(&picture, SCAN_BASE),
            0.03,
            "the pinholed frame",
        );
    }

    #[test]
    fn a_holder_that_takes_no_whole_line_trims_only_around_its_cells() {
        // Black corners, a hundredth of the frame, and a ramp from
        // the base to 1.5 left to right whose ends are at the edges:
        // no line is the holder's, so no band is trimmed inside the
        // edges, only the band around the corners, and the ramp's
        // ends, which run the frame's height, still set the points.
        let (w, h) = (1200, 900);
        let ramp = |x: usize| (x as f32 + 0.5) / w as f32 * 1.5;
        let frame = image_by(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let corner = (u < 0.05 || u >= 0.95) && (v < 0.05 || v >= 0.95);
            let d = if corner { 3.2 } else { ramp(x) };
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d))
        });
        let plain = image_by(w, h, |x, _| {
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], ramp(x)))
        });
        let (black, white, measured) = auto_points(&frame, SCAN_BASE, [0.0; 3], None);
        assert!(measured.holder > 0, "{measured:?}");
        assert_eq!(measured.area, None, "no picture area: {measured:?}");
        let (gw, gh) = measured.grid;
        assert!(
            measured.border > 0 && measured.border < gw * gh / 10,
            "the band around the corners alone: {measured:?}"
        );
        assert_points_near(
            (black, white),
            points(&plain, SCAN_BASE),
            0.02,
            "the corners",
        );
    }

    #[test]
    fn a_blurred_holder_corner_does_not_set_the_white() {
        // Black corners with an out-of-focus edge, as a camera scan
        // of a holder shows them, and no line the holder's: the
        // edge's cells, part holder and part film, are denser than
        // the picture, and read they would set the white. Corners
        // of 8 and 3 percent, edges blurred over half a pixel to 12.
        let (w, h) = (1600, 1200);
        let clean = clean_scan(w, h);
        let want = points(&clean, SCAN_BASE);
        for (corner, blur) in [(0.08, 6.0), (0.08, 12.0), (0.03, 12.0), (0.08, 0.5)] {
            let (cw, ch) = (corner * w as f32, corner * h as f32);
            // How much of the holder a pixel at a distance `d` inside
            // the corner's edge shows, over a blur `blur` wide.
            let cover = |d: f32| (d / blur + 0.5).clamp(0.0, 1.0);
            let frame = image_by(w, h, |x, y| {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = (cw - fx).max(cw - (w as f32 - fx));
                let dy = (ch - fy).max(ch - (h as f32 - fy));
                let k = cover(dx) * cover(dy);
                let film = clean.pixel(x, y);
                [0, 1, 2].map(|c| {
                    let holder = transmittance(SCAN_BASE[c], 3.2);
                    film[c] * (1.0 - k) + holder * k
                })
            });
            let (black, white, measured) = auto_points(&frame, SCAN_BASE, [0.0; 3], None);
            assert_eq!(measured.area, None, "no whole line: {measured:?}");
            assert_points_near(
                (black, white),
                want,
                0.03,
                &format!("corners of {corner}, blurred over {blur} px"),
            );
        }
    }

    #[test]
    fn the_grid_is_shares_of_the_frame_not_pixels() {
        // Dense specks six pixels wide at full size, a few in a
        // thousand of the frame: the grid's cells are the same shares
        // of the frame at full size and binned by 2 and by 4, so the
        // specks are diluted alike and set the same white. Cells of
        // a fixed count of pixels would dilute them sixteen times
        // more in the picture binned by 4, and its white would fall
        // to the field's.
        let (w, h) = (2048, 1536);
        let clean = clean_scan(w, h);
        let frame = image_by(w, h, |x, y| {
            if (8..14).contains(&(x % 96)) && (8..14).contains(&(y % 96)) {
                [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], 2.0))
            } else {
                clean.pixel(x, y)
            }
        });
        let full = points(&frame, SCAN_BASE);
        assert!(
            full.1.iter().all(|w| *w > 1.9),
            "the specks set the white: {full:?}"
        );
        for k in [2, 4] {
            assert_points_near(
                points(&binned(&frame, k), SCAN_BASE),
                full,
                0.02,
                &format!("the specks binned by {k}"),
            );
        }
    }

    #[test]
    fn the_grid_is_the_same_share_of_the_frame_at_every_size() {
        assert_eq!(Grid::size(7360, 4912), (512, 342));
        assert_eq!(Grid::size(3680, 2456), (512, 342));
        assert_eq!(Grid::size(4912, 7360), (342, 512));
        assert_eq!(
            Grid::size(300, 200),
            (300, 200),
            "never more cells than pixels"
        );
        assert_eq!(Grid::size(1000, 1), (512, 1));
    }

    #[test]
    fn white_stands_above_black_whatever_was_stored() {
        let base = [0.5; 3];
        let mut image = image_of(&[[0.5; 3]]);
        let stats = negative(&mut image, &manual(base, [1.0; 3], [0.5; 3]));
        assert_eq!(stats.white, [1.0 + MIN_POINT_GAP; 3]);
        assert!(image.pixel(0, 0).iter().all(|v| v.is_finite()));
    }

    #[test]
    fn slide_leaves_the_picture_alone() {
        let mut image = image_of(&[[0.1, 0.5, 0.9]]);
        let options = NegativeOptions {
            film_type: NegativeKind::Slide,
            ..NegativeOptions::default()
        };
        let stats = negative(&mut image, &options);
        assert_eq!(image.pixel(0, 0), [0.1, 0.5, 0.9]);
        assert_eq!(stats.clipped, 0);
        assert_eq!(stats.floor_channels, 0);
    }
}
