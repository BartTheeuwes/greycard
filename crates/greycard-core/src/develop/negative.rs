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
//! d = density - base_density
//! shift = (balance + exposure) * DENSITY_PER_STOP
//! s = (white_g - black_g) / GAMMA
//! e = s * (d + shift - black) / (white - black)      measured points
//! e = s * (d - black) / (white - black) + shift / GAMMA   manual points
//! positive = (10^e - 1) / (10^s - 1)
//! ```
//!
//! Each channel's density is normalized between its own black and
//! white points, and one curve, of green's contrast, maps it to scene
//! light: a film's channels need not share a contrast, and the points
//! say what each one's is. With the three spans equal (manual linked
//! points, black and white film) the slope is `1 / GAMMA` and this is
//! `(10^(d' / GAMMA) - 10^(black / GAMMA)) / (10^(white / GAMMA) -
//! 10^(black / GAMMA))`, `d' = d + shift`, the conversion's first form.
//! Measured points are measured with the shift, so it cancels as it
//! always did; manual points stand in the film's density, and the
//! shift is a stop a stop in every channel. On color film, measured
//! red and blue points are set from green's through the frame's
//! neutral axis when one is trusted ([`neutral_axis`]), so a sky or a
//! yellow does not set them. Before the log, specks
//! (a lone sample far under its neighbors, [`despeckle`]) are taken
//! out. The positive is linear scene light:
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
/// density, not 0.3. It is green's: the other channels' contrast is
/// read off their points against green's ([`exponents`]). Stock
/// curves, which belong in density space before this step, are a
/// later phase.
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
    /// Channel samples at or below the pedestal floor, after the
    /// specks were taken out.
    pub floor_channels: usize,
    /// Channel samples taken for specks ([`despeckle`]): replaced by
    /// their neighbors' median before the conversion.
    pub despeckled: usize,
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
    /// Color film: the neutral axis red's and blue's points were set
    /// toward, by its weight, when one was drawn.
    pub axis: Option<NeutralAxis>,
    /// Color film: why no neutral axis could be drawn, and the points
    /// stayed each channel's own percentiles.
    pub fallback: Option<AxisTest>,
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
    let (black, white, measured, _) = measure_cells(image, base, shift, measure);
    (black, white, measured)
}

/// The cells of the measuring grid that are the picture: inside the
/// crop, or with none inside the picture area found in a holder, and
/// never the holder's own ([`auto_points`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PictureCells {
    width: usize,
    height: usize,
    read: Vec<bool>,
}

impl PictureCells {
    /// Whether the point (`u`, `v`), in fractions of the frame, is in
    /// one of them.
    pub fn holds(&self, u: f32, v: f32) -> bool {
        let at = |f: f32, n: usize| ((f * n as f32) as usize).min(n - 1);
        self.read[at(v, self.height) * self.width + at(u, self.width)]
    }
}

/// The cells of the scan `image`, not yet converted, that are the
/// picture, as [`auto_points`] reads them with the crop's outline
/// `measure`; none when that is the whole frame or nothing.
pub fn picture_cells(image: &WorkingImage, measure: Option<[[f32; 2]; 4]>) -> Option<PictureCells> {
    if image.width == 0 || image.height == 0 {
        return None;
    }
    let grid = Grid::of(image);
    let (read, measured) = read_cells(&grid, measure);
    (measured.cells > 0 && measured.cells < read.len()).then_some(PictureCells {
        width: grid.width,
        height: grid.height,
        read,
    })
}

/// [`auto_points`], and the densities of the cells read, each after
/// the base and the shift, for the neutral axis ([`neutral_axis`]).
fn measure_cells(
    image: &WorkingImage,
    base: [f32; 3],
    shift: [f32; 3],
    measure: Option<[[f32; 2]; 4]>,
) -> ([f32; 3], [f32; 3], Measured, Vec<[f32; 3]>) {
    if image.width == 0 || image.height == 0 {
        return (
            [DEFAULT_BLACK; 3],
            [DEFAULT_WHITE; 3],
            Measured::default(),
            Vec::new(),
        );
    }
    let grid = Grid::of(image);
    let (read, measured) = read_cells(&grid, measure);
    let mut histogram = [[0u32; HISTOGRAM_BINS]; 3];
    let mut densities = Vec::new();
    for (t, _) in grid.cells.iter().zip(&read).filter(|(_, read)| **read) {
        let d = [0, 1, 2].map(|c| relative_density(t[c], base[c]) + shift[c]);
        for c in 0..3 {
            let bin = ((d[c] - HISTOGRAM_LOW) / HISTOGRAM_STEP).max(0.0) as usize;
            histogram[c][bin.min(HISTOGRAM_BINS - 1)] += 1;
        }
        densities.push(d);
    }
    let n = measured.cells;
    if n == 0 {
        return ([DEFAULT_BLACK; 3], [DEFAULT_WHITE; 3], measured, densities);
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
    (black, white, measured, densities)
}

/// Which of the grid's cells [`auto_points`] reads, row by row, and
/// how they were found.
fn read_cells(grid: &Grid, measure: Option<[[f32; 2]; 4]>) -> (Vec<bool>, Measured) {
    let (gw, gh) = (grid.width, grid.height);
    let first = classify(grid, |_| true);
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
            classify(grid, inside_rect)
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
        return read_cells(grid, None);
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
    let mut read = vec![false; gw * gh];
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
            read[i] = true;
        }
    }
    (read, measured)
}

/// How near a cell must sit to a channel's line, in density, to be
/// taken for a neutral: about twice a cell's own scatter. On a 36
/// megapixel scan the cells of a white tent spread some 0.015 about
/// their line in the blue, the densest and noisiest channel.
pub const AXIS_TOLERANCE: f32 = 0.03;

/// The bands green's range between its points is cut into for the
/// neutral axis: the lines are fitted through each band's median, so
/// a range of grey with many cells (a wide shadow) weighs no more
/// than one with few (a highlight).
const AXIS_BANDS: usize = 16;

/// The least share of the cells read a band must hold to count, and
/// never fewer than 3 cells.
const AXIS_BAND_SHARE: f32 = 0.002;

/// The axis's trust in each of its tests ramps from 0 to 1 between two
/// values, so a crop edge that moves a few cells moves the points a
/// little, never from the axis to the percentiles at once. The weight
/// is the least of the ramps: each test bounds the trust on its own,
/// and the least names the one that holds it back; a product would let
/// two half-met tests quarter it. Each ramp is centered on the
/// threshold a pass or a fail would have used, and as wide as the
/// noise a test reads moves with a crop of a few percent.
///
/// The share of the cells read that lie near both lines: 0 at 4
/// percent, 1 at 7.
const AXIS_SHARE_RAMP: (f32, f32) = (0.04, 0.07);

/// How many of the [`AXIS_BANDS`] the neutrals fill, each band counted
/// in proportion to its cells up to the least a median wants: 0 at 7,
/// 1 at 9, about half of green's range, so the lines are not drawn
/// through one tone.
const AXIS_BANDS_RAMP: (f32, f32) = (7.0, 9.0);

/// The slopes a real film's red or blue takes against its green: full
/// trust from 0.65 to 1.4, none under 0.55 or over 1.6 (one negative's
/// red held 0.77 of green's contrast, its blue 0.9).
const AXIS_SLOPE_LOW_RAMP: (f32, f32) = (0.55, 0.65);

/// The upper end of [`AXIS_SLOPE_LOW_RAMP`]'s range.
const AXIS_SLOPE_HIGH_RAMP: (f32, f32) = (1.6, 1.4);

/// How far the bands' medians stray from the lines, the median of
/// their distances: 1 at 0.015, 0 at 0.025. Neutrals lie along a line;
/// one color's cells spread off it.
const AXIS_SCATTER_RAMP: (f32, f32) = (0.025, 0.015);

/// How far the axis moves a point from its channel's percentile, the
/// farthest of the four: 1 at 0.15, 0 at 0.25. A cap on the damage a
/// wrong axis can do, not a test of a right one: a good axis moves
/// red 0.2 where a red wall set its percentile, a wall of one color
/// taken for grey as little as 0.07.
pub const AXIS_REACH_RAMP: (f32, f32) = (0.25, 0.15);

/// 0 at `zero`, 1 at `one`, straight between, held outside.
fn ramp(x: f32, (zero, one): (f32, f32)) -> f32 {
    ((x - zero) / (one - zero)).clamp(0.0, 1.0)
}

/// A channel's density as a line against green's:
/// `channel = slope * green + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    /// The channel's density per density of green.
    pub slope: f32,
    /// The channel's density where green's is zero.
    pub offset: f32,
}

impl Line {
    /// The channel's density at a green density.
    pub fn at(&self, green: f32) -> f32 {
        self.slope * green + self.offset
    }

    /// The line through the channel's black and white points against
    /// green's.
    fn through(black: [f32; 3], white: [f32; 3], c: usize) -> Self {
        let slope = (white[c] - black[c]) / (white[1] - black[1]);
        Self {
            slope,
            offset: black[c] - slope * black[1],
        }
    }

    /// Whether `other` is the same line as this one between green's
    /// `low` and `high`, within a tenth of [`AXIS_TOLERANCE`] at both.
    fn same(&self, other: &Line, low: f32, high: f32) -> bool {
        [low, high]
            .iter()
            .all(|&g| (self.at(g) - other.at(g)).abs() <= 0.1 * AXIS_TOLERANCE)
    }

    /// Whether `cell`'s channel `c` lies within [`AXIS_TOLERANCE`].
    fn near(&self, cell: &[f32; 3], c: usize) -> bool {
        (cell[c] - self.at(cell[1])).abs() <= AXIS_TOLERANCE
    }
}

/// The film's neutral axis: red's and blue's density against green's
/// over the frame's grey content, and how far it is trusted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeutralAxis {
    /// Red against green.
    pub red: Line,
    /// Blue against green.
    pub blue: Line,
    /// The cells near both lines.
    pub cells: usize,
    /// The bands of green's range they fill, a band counted in
    /// proportion to its cells.
    pub bands: f32,
    /// The trust in the axis, from 0 (the percentile points) to 1 (the
    /// axis's points): the least of the tests' ramps.
    pub weight: f32,
    /// The test that holds the weight under 1, if one does.
    pub limit: Option<AxisTest>,
}

/// A test of the neutral axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisTest {
    /// The share of the cells near both lines ([`AXIS_SHARE_RAMP`]).
    FewNeutrals,
    /// The bands the neutrals fill ([`AXIS_BANDS_RAMP`]), or a green
    /// range too short to cut into bands.
    NarrowRange,
    /// A slope outside what a film's channels take.
    Slope,
    /// The neutrals' medians stray from the lines.
    Scatter,
    /// A point far from its percentile ([`AXIS_REACH_RAMP`]).
    Reach,
}

impl AxisTest {
    /// What the log says.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::FewNeutrals => "few neutral cells",
            Self::NarrowRange => "the neutrals span little of green's range",
            Self::Slope => "a slope few films have",
            Self::Scatter => "the neutrals stray from a line",
            Self::Reach => "a point far from its percentile",
        }
    }
}

/// The median of `values`, which are not empty.
fn median(mut values: Vec<f32>) -> f32 {
    let mid = values.len() / 2;
    let (_, m, _) = values.select_nth_unstable_by(mid, f32::total_cmp);
    *m
}

/// The medians of the `cells` `keep` passes, band by band along green
/// from `low` to `high`, for each band that holds at least `least`.
/// A cell past either end counts in the end band.
fn band_medians(
    cells: &[[f32; 3]],
    low: f32,
    high: f32,
    least: usize,
    keep: impl Fn(&[f32; 3]) -> bool,
) -> Vec<[f32; 3]> {
    let mut bands = vec![Vec::new(); AXIS_BANDS];
    let step = (high - low) / AXIS_BANDS as f32;
    for cell in cells.iter().filter(|c| keep(c)) {
        let band = (((cell[1] - low) / step).max(0.0) as usize).min(AXIS_BANDS - 1);
        bands[band].push(*cell);
    }
    bands
        .into_iter()
        .filter(|b| b.len() >= least)
        .map(|b| [0, 1, 2].map(|c| median(b.iter().map(|v| v[c]).collect())))
        .collect()
}

/// The bands of green's range from `low` to `high` that the `cells`
/// `keep` passes fill, each counted as its cells over `least`, up to 1:
/// a band does not drop out of the count at once as a crop moves.
fn band_cover(
    cells: &[[f32; 3]],
    low: f32,
    high: f32,
    least: usize,
    keep: impl Fn(&[f32; 3]) -> bool,
) -> f32 {
    let mut counts = [0usize; AXIS_BANDS];
    let step = (high - low) / AXIS_BANDS as f32;
    for cell in cells.iter().filter(|c| keep(c)) {
        counts[(((cell[1] - low) / step).max(0.0) as usize).min(AXIS_BANDS - 1)] += 1;
    }
    counts
        .iter()
        .map(|&n| (n as f32 / least as f32).min(1.0))
        .sum()
}

/// The Theil-Sen line of channel `c` against green through `points`:
/// the median of the slopes between every pair, and the median offset
/// at it. One band bent off the line (the film's toe in the deepest
/// shadows) does not tilt it as a least-squares line would. None for
/// fewer than two points apart along green.
fn theil_sen(points: &[[f32; 3]], c: usize) -> Option<Line> {
    let mut slopes = Vec::new();
    for (i, a) in points.iter().enumerate() {
        for b in &points[i + 1..] {
            let run = b[1] - a[1];
            if run.abs() > 1e-6 {
                slopes.push((b[c] - a[c]) / run);
            }
        }
    }
    if slopes.is_empty() {
        return None;
    }
    let slope = median(slopes);
    let offset = median(points.iter().map(|p| p[c] - slope * p[1]).collect());
    Some(Line { slope, offset })
}

/// The least of the tests' trusts, and the test that sets it when it is
/// under 1: each test bounds the trust on its own, and two half-met
/// tests leave half, not a quarter.
fn least_trust(tests: [(AxisTest, f32); 5]) -> (f32, Option<AxisTest>) {
    tests.into_iter().fold(
        (1.0, None),
        |(w, t), (test, r)| {
            if r < w { (r, Some(test)) } else { (w, t) }
        },
    )
}

/// The film's neutral axis over the measured `cells` (densities after
/// the base and the shift), from green's percentile points `black` and
/// `white` and red's and blue's, or why none is trusted.
///
/// A channel's percentile points are set by its extremes, and on a
/// color negative those are often colored content: a blue sky dense in
/// blue, a yellow object thin in it. Grey content lies along a line in
/// each channel against green; we find the lines and set red's and
/// blue's points from green's through them, so a grey at green's black
/// is black in all three, and likewise at white.
///
/// The fit, each step through the bands' medians ([`band_medians`],
/// [`theil_sen`]):
/// 1. Each channel alone, from the line through its percentile points
///    and from that line moved each way by [`AXIS_STARTS`]: the cells
///    within [`AXIS_TOLERANCE`] of its line, three times. Red settles;
///    blue from its percentiles' line stays near where they put it, its
///    colored cells along the same line, and a start moved off it can
///    find the grey that one misses.
/// 2. Each channel from the cells near the other channel's line: a
///    sky's or a shirt's cells sit near blue's first line but far from
///    red's, so red's neutrals find blue's line, and blue's red's.
/// 3. Both together, twice: the cells near both lines.
///
/// Steps 2 and 3 run for each pair of a red and a blue line from step
/// 1, and each pair that ends on lines of its own is a candidate,
/// judged as below; [`combine`] makes them one axis.
///
/// The trust in the axis is the least of five ramps: the share of the
/// cells near both lines ([`AXIS_SHARE_RAMP`]), the bands they fill
/// ([`AXIS_BANDS_RAMP`]), both slopes ([`AXIS_SLOPE_LOW_RAMP`],
/// [`AXIS_SLOPE_HIGH_RAMP`]), the bands' medians' stray
/// ([`AXIS_SCATTER_RAMP`]), and how far a point moves from its
/// percentile ([`AXIS_REACH_RAMP`]). The caller blends the points by it.
/// A step with too few cells to draw a line keeps the line it started
/// from, so no step ends the fit; with every step kept the lines are
/// the percentile points' own and the points stay there. An error says
/// green's range is too short to cut into bands.
pub fn neutral_axis(
    cells: &[[f32; 3]],
    black: [f32; 3],
    white: [f32; 3],
) -> Result<NeutralAxis, AxisTest> {
    let (low, high) = (black[1], white[1]);
    if high - low < MIN_POINT_GAP {
        return Err(AxisTest::NarrowRange);
    }
    let least = ((cells.len() as f32 * AXIS_BAND_SHARE) as usize).max(3);
    // A step that finds too few cells to draw a line keeps the line
    // it started from: it does not end the fit, which the next steps
    // and the trust's ramps judge as a whole.
    let fit = |from: Line, c: usize, keep: &dyn Fn(&[f32; 3]) -> bool| {
        theil_sen(&band_medians(cells, low, high, least, keep), c).unwrap_or(from)
    };
    // Each channel alone, from each of its starts: the line through its
    // percentile points first, then the same line moved by each of
    // AXIS_STARTS, so a window that locks onto colored content from
    // one start finds the grey from another. Starts that end on the
    // same line count once.
    let mut alone: [Vec<Line>; 2] = [Vec::new(), Vec::new()];
    for (k, c) in [(0, 0), (1, 2)] {
        let through = Line::through(black, white, c);
        for shift in std::iter::once(0.0).chain(AXIS_STARTS[k].iter().copied()) {
            let mut line = Line {
                offset: through.offset + shift,
                ..through
            };
            for _ in 0..3 {
                let from = line;
                line = fit(from, c, &|v| from.near(v, c));
            }
            if !alone[k].iter().any(|l| l.same(&line, low, high)) {
                alone[k].push(line);
            }
        }
    }
    let mut candidates: Vec<NeutralAxis> = Vec::new();
    for &red_alone in &alone[0] {
        for &blue_alone in &alone[1] {
            let mut lines = [
                fit(red_alone, 0, &|v| blue_alone.near(v, 2)),
                fit(blue_alone, 2, &|v| red_alone.near(v, 0)),
            ];
            for _ in 0..2 {
                let [red, blue] = lines;
                let both = |v: &[f32; 3]| red.near(v, 0) && blue.near(v, 2);
                lines = [fit(red, 0, &both), fit(blue, 2, &both)];
            }
            let [red, blue] = lines;
            if !candidates
                .iter()
                .any(|a| a.red.same(&red, low, high) && a.blue.same(&blue, low, high))
            {
                candidates.push(judge(cells, black, white, least, red, blue));
            }
        }
    }
    Ok(combine(&candidates, cells.len()))
}

/// The moves of a channel's start from the line through its percentile
/// points, red's then blue's: blue's colored content (a sky, a yellow)
/// sets its percentiles further from grey than red's does.
const AXIS_STARTS: [[f32; 2]; 2] = [[-0.1, 0.1], [-0.15, 0.15]];

/// How a rival's say is set: each candidate stands by its share of the
/// cells near both its lines times its trust squared. A rival under
/// the first of these ends of the best's standing has no say; from
/// there to the best's its say rises to an equal one, so rivals of
/// nearly equal standing share, and a crop that tips one past another
/// moves the axis gradually.
const AXIS_RIVAL_RAMP: (f32, f32) = (0.8, 1.0);

/// How much a rival's trust counts: none at the first end, all of it at
/// the second. A rival was found from a start off the percentile
/// points' lines, and a colored wall or foliage in light and shade,
/// which those lines miss, is found from there at trust 0.5 to 0.75
/// (reach); a grey that the percentiles' fit lost reaches 0.88 or more.
const AXIS_RIVAL_TRUST: (f32, f32) = (0.75, 0.9);

/// The candidates as one axis. The first, fitted from the percentile
/// points' own lines, counts by its trust, as a single fit did. The
/// others, the rivals, share what trust it leaves, by their say
/// ([`AXIS_RIVAL_RAMP`], against the best of all the candidates, the
/// first among them) and each by its trust scaled by
/// [`AXIS_RIVAL_TRUST`]. So a first fit that found the grey stands, and
/// one that locked onto colored content (its trust low, a point moved
/// far) gives way to a start that found the grey. The lines are the
/// candidates' blended by those weights, the weight their sum, so that
/// moving the percentile points `weight` of the way to the lines sets
/// the blend; the cells, bands, and limiting test are those of the
/// candidate that counts most.
fn combine(candidates: &[NeutralAxis], cells: usize) -> NeutralAxis {
    let first = candidates[0];
    let others = &candidates[1..];
    let score = |a: &NeutralAxis| a.cells as f32 / cells.max(1) as f32 * a.weight * a.weight;
    let best = candidates.iter().map(score).fold(0.0, f32::max);
    let say: Vec<f32> = others
        .iter()
        .map(|a| {
            if best > 0.0 {
                ramp(score(a) / best, AXIS_RIVAL_RAMP)
            } else {
                0.0
            }
        })
        .collect();
    let total: f32 = say.iter().sum();
    let left = 1.0 - first.weight;
    // Each candidate's part of the weight.
    let part: Vec<f32> = std::iter::once(first.weight)
        .chain(others.iter().zip(&say).map(|(a, s)| {
            if total > 0.0 {
                left * s / total * a.weight * ramp(a.weight, AXIS_RIVAL_TRUST)
            } else {
                0.0
            }
        }))
        .collect();
    let weight: f32 = part.iter().sum();
    if weight <= first.weight {
        return first;
    }
    let blend = |line: fn(&NeutralAxis) -> Line| {
        candidates.iter().zip(&part).fold(
            Line {
                slope: 0.0,
                offset: 0.0,
            },
            |l, (a, p)| Line {
                slope: l.slope + p / weight * line(a).slope,
                offset: l.offset + p / weight * line(a).offset,
            },
        )
    };
    let most = candidates
        .iter()
        .zip(&part)
        .fold(
            (&first, 0.0),
            |(m, mp), (a, &p)| if p > mp { (a, p) } else { (m, mp) },
        )
        .0;
    NeutralAxis {
        red: blend(|a| a.red),
        blue: blend(|a| a.blue),
        weight,
        ..*most
    }
}

/// The axis of the lines `red` and `blue` over the `cells`, and the
/// trust in it: the least of five ramps, the share of the cells near
/// both lines ([`AXIS_SHARE_RAMP`]), the bands they fill
/// ([`AXIS_BANDS_RAMP`]), both slopes ([`AXIS_SLOPE_LOW_RAMP`],
/// [`AXIS_SLOPE_HIGH_RAMP`]), the bands' medians' stray
/// ([`AXIS_SCATTER_RAMP`]), and how far a point moves from its
/// percentile ([`AXIS_REACH_RAMP`]).
fn judge(
    cells: &[[f32; 3]],
    black: [f32; 3],
    white: [f32; 3],
    least: usize,
    red: Line,
    blue: Line,
) -> NeutralAxis {
    let (low, high) = (black[1], white[1]);
    let both = |v: &[f32; 3]| red.near(v, 0) && blue.near(v, 2);
    let kept = cells.iter().filter(|v| both(v)).count();
    let medians = band_medians(cells, low, high, least, both);
    let bands = band_cover(cells, low, high, least, both);
    let stray = |line: Line, c: usize| {
        if medians.is_empty() {
            f32::INFINITY
        } else {
            median(
                medians
                    .iter()
                    .map(|m| (m[c] - line.at(m[1])).abs())
                    .collect(),
            )
        }
    };
    let reach = [(red, 0), (blue, 2)]
        .iter()
        .flat_map(|&(line, c)| {
            [
                (line.at(low) - black[c]).abs(),
                (line.at(high) - white[c]).abs(),
            ]
        })
        .fold(0f32, f32::max);
    let slope = |s: f32| ramp(s, AXIS_SLOPE_LOW_RAMP).min(ramp(s, AXIS_SLOPE_HIGH_RAMP));
    let tests = [
        (
            AxisTest::FewNeutrals,
            ramp(kept as f32 / cells.len() as f32, AXIS_SHARE_RAMP),
        ),
        (AxisTest::NarrowRange, ramp(bands, AXIS_BANDS_RAMP)),
        (AxisTest::Slope, slope(red.slope).min(slope(blue.slope))),
        (
            AxisTest::Scatter,
            ramp(stray(red, 0).max(stray(blue, 2)), AXIS_SCATTER_RAMP),
        ),
        (AxisTest::Reach, ramp(reach, AXIS_REACH_RAMP)),
    ];
    let (weight, limit) = least_trust(tests);
    NeutralAxis {
        red,
        blue,
        cells: kept,
        bands,
        weight,
        limit,
    }
}

/// The mapping's exponent per channel, `e = slope * d + offset` for a
/// density `d` over the base, and the common span `s` the positive
/// `(10^e - 1) / (10^s - 1)` divides by: each channel's density
/// normalized between its own black and white, then one curve whose
/// contrast is green's, `s = (white_g - black_g) / GAMMA`. A film's
/// channels need not share a contrast (one negative's red held 0.77 of
/// its green's density over grey patches), so a channel's contrast is
/// read off its points, not assumed to be green's.
///
/// With the points equal in span, as manual linked ones and black and
/// white film's are, the slope is `1 / GAMMA` and this is the earlier
/// `(10^(d / GAMMA) - 10^(black / GAMMA)) / (10^(white / GAMMA) -
/// 10^(black / GAMMA))`, rearranged.
///
/// `shift` is the density the balance and the exposure add, and
/// `measured` whether the points were measured with it. Measured
/// points move with the shift, as they did, so the sliders still move
/// nothing visible under Auto. Manual points stand where they were set
/// in the film's density, and the shift is added after the
/// normalization, at `GAMMA`, so a stop is a stop in every channel
/// whatever its points.
fn exponents(
    black: [f32; 3],
    white: [f32; 3],
    shift: [f32; 3],
    measured: bool,
) -> ([f32; 3], [f32; 3], f32) {
    let span = (white[1] - black[1]) / GAMMA;
    let slope = [0, 1, 2].map(|c| span / (white[c] - black[c]));
    let offset = [0, 1, 2].map(|c| {
        if measured {
            slope[c] * (shift[c] - black[c])
        } else {
            shift[c] / GAMMA - slope[c] * black[c]
        }
    });
    (slope, offset, span)
}

/// The largest exponent the mapping takes, a positive of some `10^15`
/// over white: far past anything the scan holds at equal spans (the
/// density ceiling, the balance, and the exposure together come to
/// under 8), it keeps manual points of very unequal spans finite.
const MAX_EXPONENT: f32 = 15.0;

/// How far under its neighbors a sample must sit to be a speck: under
/// a quarter of at least [`SPECK_RING`] of its 8 neighbors in its own
/// channel, 0.6 of density (over three stops at `GAMMA`) in one sample.
///
/// Measured on a 36-megapixel camera scan of a color negative: a
/// twentieth of a percent of the blue samples were exactly zero, nearly
/// all alone among their neighbors, in the densest blue (sky, a white
/// tent). The camera's own demosaiced blue held almost none there; the
/// move into the working space takes a dim blue's noise to zero or
/// under, which reads as the density ceiling, a positive hundreds of
/// times past white. Over the same frame no red or green sample sat under
/// even half of 5 of its neighbors, at any scene detail: a lens draws
/// nothing that steep a single sample or two wide, so a drop that steep
/// is noise, and 4 keeps a factor of two to spare. At 4, some 12
/// samples in 10,000 of the blue were taken, the zeros among them.
pub const SPECK_RATIO: f32 = 4.0;

/// How many of a sample's 8 neighbors must stand over it by
/// [`SPECK_RATIO`] for it to be a speck. 6 takes a lone sample, a pair,
/// and a run of three bent or straight; it leaves a spot two samples
/// wide each way (each of its samples has three dark neighbors) and
/// the corners of a wider one. On the scan, 7 left 172 zeros of 10,990
/// in small clusters, each a yellow ring in the export; 6 leaves 33.
pub const SPECK_RING: usize = 6;

/// Take out the specks: a sample at or under [`FLOOR`] (read at the
/// floor), or any sample, whose value times [`SPECK_RATIO`] stands
/// under at least [`SPECK_RING`] of its 8 neighbors in its own channel,
/// and at whose pixel no other channel dips at half that ratio, is
/// replaced with its neighbors' median. Asking for most of the ring,
/// rather than a median of it, keeps small dense detail two samples
/// wide; asking that the other channels do not dip keeps detail one
/// sample wide, a glint or a wire, which is dense in every channel,
/// where the specks are one channel's alone. A region at the floor
/// (the holder) gives each sample nearly all dark neighbors and is
/// left. The outermost samples have no full ring and are left. Returns
/// how many samples were replaced. One pass over the picture, reading
/// it as it came: a replacement never feeds another's test.
///
/// On a reduced picture a speck is averaged into its box before the
/// stage sees it: no longer alone or as deep, it is mostly not taken,
/// and thins its box by its share of the box's light, 0.12 of density
/// in a box of 2 by 2 and under 0.03 in one of 4 by 4, where the full
/// size takes it out. The two pictures differ there by that much, no
/// longer by a speck hundreds of times past white.
pub fn despeckle(image: &mut WorkingImage) -> usize {
    let (w, h) = (image.width, image.height);
    if w < 3 || h < 3 {
        return 0;
    }
    let data = &image.data;
    let fixes: Vec<(usize, f32)> = (1..h - 1)
        .into_par_iter()
        .flat_map_iter(|y| {
            let mut found = Vec::new();
            for x in 1..w - 1 {
                let ring = |c: usize| {
                    let at = |dx: usize, dy: usize| data[((y + dy - 1) * w + x + dx - 1) * 3 + c];
                    [
                        at(0, 0),
                        at(1, 0),
                        at(2, 0),
                        at(0, 1),
                        at(2, 1),
                        at(0, 2),
                        at(1, 2),
                        at(2, 2),
                    ]
                };
                let dips = |c: usize, ratio: f32| {
                    let under = data[(y * w + x) * 3 + c].max(FLOOR) * ratio;
                    ring(c).iter().filter(|v| **v > under).count() >= SPECK_RING
                };
                for c in 0..3 {
                    if !dips(c, SPECK_RATIO) {
                        continue;
                    }
                    if (0..3).any(|o| o != c && dips(o, 0.5 * SPECK_RATIO)) {
                        continue;
                    }
                    let mut ring = ring(c);
                    ring.sort_by(f32::total_cmp);
                    found.push(((y * w + x) * 3 + c, 0.5 * (ring[3] + ring[4])));
                }
            }
            found
        })
        .collect();
    for &(i, v) in &fixes {
        image.data[i] = v;
    }
    fixes.len()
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
                 despeckled: usize,
                 measured: Option<Measured>| NegativeStats {
        base,
        black,
        white,
        auto: options.auto_black_white,
        clipped,
        floor_channels,
        despeckled,
        measured,
    };
    if options.film_type == NegativeKind::Slide {
        return stats(options.black, options.white, 0, 0, 0, None);
    }
    // Before anything reads the picture, so the points do not see the
    // specks either.
    let despeckled = despeckle(image);
    let shift = [0, 1, 2].map(|c| (balance[c] + options.exposure) * DENSITY_PER_STOP);
    let (mut black, mut white, measured) = if options.auto_black_white {
        let (mut black, mut white, mut measured, cells) =
            measure_cells(image, base, shift, options.measure);
        // Color film's red and blue points are set through the neutral
        // axis from green's, when one is found; black and white film
        // shares one point, so it has none to find.
        if options.film_type == NegativeKind::ColorNegative && !cells.is_empty() {
            match neutral_axis(&cells, black, white) {
                Ok(axis) => {
                    // Blended by the trust: 0 is the percentile points
                    // exactly, 1 the axis's.
                    for (c, line) in [(0, axis.red), (2, axis.blue)] {
                        black[c] += axis.weight * (line.at(black[1]) - black[c]);
                        white[c] += axis.weight * (line.at(white[1]) - white[c]);
                    }
                    measured.axis = Some(axis);
                }
                Err(why) => measured.fallback = Some(why),
            }
        }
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
    let (slope, offset, span) = exponents(black, white, shift, options.auto_black_white);
    let range = (10f32.powf(span) - 1.0).max(0.001);
    let clipped = AtomicUsize::new(0);
    let floor_channels = AtomicUsize::new(0);
    image.data.par_chunks_mut(3).for_each(|px| {
        let mut floor_here = 0;
        for c in 0..3 {
            if px[c] <= FLOOR {
                floor_here += 1;
            }
            let d = -px[c].max(FLOOR).log10() - base_density[c];
            let e = (slope[c] * d + offset[c]).min(MAX_EXPONENT);
            px[c] = ((10f32.powf(e) - 1.0) / range).max(0.0);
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
        despeckled,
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
        // The cells themselves, for what else reads the picture alone:
        // its middle, and neither the holder nor the clear border.
        for (how, measure) in [("whole", None), ("cropped", Some(crop))] {
            let cells = picture_cells(&frame, measure).expect("part of the frame");
            assert!(cells.holds(0.6, 0.5), "{how}");
            for (u, v) in [(0.0, 0.0), (0.1, 0.5), (0.6, 0.94), (1.0, 1.0)] {
                assert!(!cells.holds(u, v), "{how}: ({u}, {v})");
            }
        }
        assert_eq!(picture_cells(&picture, None), None, "all of it");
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

    /// A grey ramp on a film whose channels hold different contrast, as
    /// one measured negative's did over grey patches: red 0.765 of
    /// green's density, blue 0.879 of it and 0.334 over. With the auto
    /// points the positive is grey from the shadows to the highlights:
    /// one gamma for all three put the red shadows at 1.7 times green.
    #[test]
    fn a_grey_ramp_on_film_of_unequal_channel_contrast_comes_out_grey() {
        let base = SCAN_BASE;
        let (w, h) = (400, 40);
        let density = |x: usize| 0.04 + 1.02 * x as f32 / (w - 1) as f32;
        let film = |g: f32| [0.765 * g, g, 0.879 * g + 0.334];
        let mut image = image_by(w, h, |x, _| {
            let d = film(density(x));
            [0, 1, 2].map(|c| transmittance(base[c], d[c]))
        });
        let options = NegativeOptions {
            base,
            auto_black_white: true,
            ..NegativeOptions::default()
        };
        negative(&mut image, &options);
        // The auto points fall within half a histogram bin, 0.005 of
        // density, of the ramp's ends: in the deep shadows, where the
        // positive is a hundredth of white, that is a tenth of it.
        for (share, tolerance) in [(0.15, 0.12), (0.3, 0.05), (0.5, 0.05), (0.9, 0.05)] {
            let x = (share * (w - 1) as f32) as usize;
            let px = image.pixel(x, h / 2);
            for c in [0, 2] {
                let ratio = px[c] / px[1];
                assert!(
                    (ratio - 1.0).abs() < tolerance,
                    "at {share} of the ramp, channel {c} over green is {ratio}: {px:?}"
                );
            }
        }
    }

    /// Manual points of unequal spans: a stop of balance moves that
    /// channel's scene light by a stop (`10^0.3`, as `DENSITY_PER_STOP`
    /// is `0.3 * GAMMA`) whatever its points, and the exposure every
    /// channel's.
    #[test]
    fn with_manual_points_of_unequal_spans_a_stop_is_a_stop() {
        let base = [0.5; 3];
        let options = manual(base, [0.1, 0.0, 0.3], [0.9, 1.2, 1.6]);
        let pixel = [transmittance(0.5, 0.6); 3];
        // The positive back to `10^e`, the term a stop doubles.
        let scene = |options: &NegativeOptions| {
            let mut image = image_of(&[pixel]);
            negative(&mut image, options);
            let s = (options.white[1] - options.black[1]) / GAMMA;
            image.pixel(0, 0).map(|p| p * (10f32.powf(s) - 1.0) + 1.0)
        };
        let before = scene(&options);
        let red = scene(&NegativeOptions {
            balance: [1.0, 0.0, 0.0],
            ..options
        });
        let stop = 10f32.powf(0.3);
        assert!(
            (red[0] / before[0] - stop).abs() < 1e-3,
            "{red:?} {before:?}"
        );
        assert!((red[2] / before[2] - 1.0).abs() < 1e-5);
        let up = scene(&NegativeOptions {
            exposure: 1.0,
            ..options
        });
        for c in 0..3 {
            assert!(
                (up[c] / before[c] - stop).abs() < 1e-3,
                "{c}: {up:?} {before:?}"
            );
        }
    }

    /// Measured points move with the balance and the exposure, as they
    /// did: under Auto the sliders move nothing visible, unequal spans
    /// and all.
    #[test]
    fn under_auto_the_shift_still_cancels_with_unequal_spans() {
        let base = SCAN_BASE;
        let scan = image_by(300, 30, |x, _| {
            let g = 0.04 + x as f32 / 299.0;
            let d = [0.765 * g, g, 0.879 * g + 0.334];
            [0, 1, 2].map(|c| transmittance(base[c], d[c]))
        });
        let auto = NegativeOptions {
            base,
            auto_black_white: true,
            ..NegativeOptions::default()
        };
        let mut plain = scan.clone();
        negative(&mut plain, &auto);
        let mut shifted = scan.clone();
        negative(
            &mut shifted,
            &NegativeOptions {
                exposure: 1.0,
                balance: [0.5, 0.0, -0.5],
                ..auto
            },
        );
        for x in (30..300).step_by(30) {
            let (a, b) = (plain.pixel(x, 15), shifted.pixel(x, 15));
            for c in 0..3 {
                // Within the histogram's bin of 0.01 of density.
                assert!((b[c] / a[c] - 1.0).abs() < 0.05, "{x} {c}: {a:?} {b:?}");
            }
        }
    }

    /// Spans far apart do not overflow: the exponent is held at
    /// [`MAX_EXPONENT`].
    #[test]
    fn manual_spans_far_apart_stay_finite() {
        let base = [0.5; 3];
        let mut image = image_of(&[[0.0; 3], [transmittance(0.5, 3.0); 3]]);
        negative(&mut image, &manual(base, [0.0; 3], [0.05, 4.0, 0.05]));
        for x in 0..2 {
            assert!(image.pixel(x, 0).iter().all(|v| v.is_finite()), "{x}");
        }
    }

    /// A dense, even blue (the scan of a bright sky) with a field of
    /// samples at zero and near it, each alone or in a pair.
    fn speckled_sky(w: usize, h: usize) -> (WorkingImage, Vec<(usize, usize)>) {
        let base = SCAN_BASE;
        let mut specks = Vec::new();
        let mut rng = Lcg(7);
        let mut image = image_by(w, h, |x, y| {
            let d = [0.7, 0.8, 1.25 + 0.05 * ((x + y) % 3) as f32];
            [0, 1, 2].map(|c| transmittance(base[c], d[c]))
        });
        for i in 0..40 {
            let x = 2 + (rng.next() * (w - 5) as f32) as usize;
            let y = 2 + (rng.next() * (h - 5) as f32) as usize;
            let v = if i % 2 == 0 { 0.0 } else { 0.00005 };
            image.data[(y * w + x) * 3 + 2] = v;
            specks.push((x, y));
            if i % 5 == 0 {
                image.data[(y * w + x + 1) * 3 + 2] = 0.0;
                specks.push((x + 1, y));
            }
        }
        (image, specks)
    }

    fn sky_options() -> NegativeOptions {
        manual(SCAN_BASE, [0.0, 0.0, 0.25], [1.0, 1.0, 1.3])
    }

    /// Lone samples at zero in a dense blue convert as their
    /// neighbors do, not hundreds of times past white.
    #[test]
    fn lone_zero_samples_leave_no_outlier_in_the_positive() {
        let (mut image, specks) = speckled_sky(64, 48);
        let stats = negative(&mut image, &sky_options());
        assert!(stats.despeckled >= specks.len(), "{}", stats.despeckled);
        let typical = image.pixel(1, 1)[2];
        for (x, y) in specks {
            let b = image.pixel(x, y)[2];
            assert!(b < 1.5 * typical, "({x}, {y}): {b} against {typical}");
        }
        let most = image.data.chunks(3).map(|p| p[2]).fold(0f32, f32::max);
        assert!(most < 1.5 * typical, "{most}");
    }

    /// Real dense detail is kept: a spot two samples wide in the blue
    /// alone, a block three wide, and a glint one sample wide that is
    /// dense in every channel.
    #[test]
    fn small_dense_detail_is_not_a_speck() {
        let base = SCAN_BASE;
        let (w, h) = (40, 30);
        let deep = |x: usize, y: usize| {
            let spot = (10..12).contains(&x) && (10..12).contains(&y);
            let block = (20..23).contains(&x) && (5..8).contains(&y);
            let glint = x == 30 && (5..25).contains(&y);
            (spot || block, glint)
        };
        let image = image_by(w, h, |x, y| {
            let d = match deep(x, y) {
                (true, _) => [0.6, 0.7, 2.4],
                (_, true) => [1.9, 2.0, 2.4],
                _ => [0.6, 0.7, 1.2],
            };
            [0, 1, 2].map(|c| transmittance(base[c], d[c]))
        });
        let mut taken = image.clone();
        assert_eq!(despeckle(&mut taken), 0);
        assert_eq!(taken.data, image.data);
    }

    /// The speck rule's own numbers: a lone sample is replaced with
    /// its neighbors' median, one under the ratio is left.
    #[test]
    fn a_speck_takes_its_neighbors_median() {
        let mut image = image_by(5, 5, |x, y| [0.5, 0.5, 0.01 + 0.001 * (x + 5 * y) as f32]);
        let ring: Vec<f32> = [
            (1, 1),
            (2, 1),
            (3, 1),
            (1, 2),
            (3, 2),
            (1, 3),
            (2, 3),
            (3, 3),
        ]
        .iter()
        .map(|&(x, y)| image.pixel(x, y)[2])
        .collect();
        let mut sorted = ring.clone();
        sorted.sort_by(f32::total_cmp);
        image.data[(2 * 5 + 2) * 3 + 2] = 0.0;
        // Just over a quarter of the third darkest neighbor: only 5
        // neighbors stand over it by the ratio, one short of a speck.
        let mut left = image.clone();
        left.data[(2 * 5 + 2) * 3 + 2] = sorted[2] / SPECK_RATIO * 1.01;
        assert_eq!(despeckle(&mut image), 1);
        assert_eq!(image.pixel(2, 2)[2], 0.5 * (sorted[3] + sorted[4]));
        let before = left.data.clone();
        assert_eq!(despeckle(&mut left), 0);
        assert_eq!(left.data, before);
    }

    /// The viewport's reduced picture and the full size agree: the
    /// full size's positive binned and the binned scan's positive are
    /// within the share a speck averaged into its box leaves, where
    /// before the full size's speck stood hundreds of times past white.
    #[test]
    fn a_reduced_speckled_picture_converts_as_the_full_size_does() {
        let (image, _) = speckled_sky(64, 48);
        let mut full = image.clone();
        negative(&mut full, &sky_options());
        let full = binned(&full, 4);
        let mut reduced = binned(&image, 4);
        negative(&mut reduced, &sky_options());
        for (a, b) in full.data.iter().zip(&reduced.data) {
            assert!(b / a < 1.3 && a / b < 1.3, "{a} {b}");
        }
    }

    /// A film whose red holds 0.765 of green's contrast and whose blue
    /// 0.879 of it, 0.334 over, as one measured negative's did.
    fn film_grey(g: f32) -> [f32; 3] {
        [0.765 * g, g, 0.879 * g + 0.334]
    }

    /// A frame of a grey ramp (the left three fifths, green's density
    /// from 0.04 to 1.06 down the frame) beside large colored areas
    /// that set blue's extremes: a sky dense in blue and thin in red
    /// (top right) and a yellow thin in blue (bottom right). Each
    /// sample carries a little noise. The sky is 0.3 denser in blue
    /// than grey, the yellow 0.25 thinner.
    fn ramp_among_colors(w: usize, h: usize, grey: impl Fn(f32) -> [f32; 3]) -> WorkingImage {
        ramp_among(w, h, grey, 0.3, -0.25)
    }

    /// [`ramp_among_colors`] with the sky's and the yellow's blue
    /// `sky` and `yellow` off grey's.
    fn ramp_among(
        w: usize,
        h: usize,
        grey: impl Fn(f32) -> [f32; 3],
        sky: f32,
        yellow: f32,
    ) -> WorkingImage {
        let mut rng = Lcg(11);
        image_by(w, h, |x, y| {
            let v = y as f32 / (h - 1) as f32;
            let d = if x < w * 3 / 5 {
                grey(0.04 + 1.02 * v)
            } else if y < h / 2 {
                let n = grey(0.6 + 0.6 * v);
                [n[0] - 0.08, n[1], n[2] + sky]
            } else {
                let n = grey(0.1 + 0.8 * (v - 0.5));
                [n[0] + 0.02, n[1], n[2] + yellow]
            };
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c] + 0.008 * (rng.next() - 0.5)))
        })
    }

    fn auto_color() -> NegativeOptions {
        NegativeOptions {
            base: SCAN_BASE,
            auto_black_white: true,
            ..NegativeOptions::default()
        }
    }

    /// The grey's blue over green at 0.2, 0.5, and 0.9 down the ramp of
    /// a converted [`ramp_among`], each the mean of its row's grey.
    fn ramp_blue(image: &WorkingImage) -> [[f32; 2]; 3] {
        let (w, h) = (image.width, image.height);
        [0.2, 0.5, 0.9].map(|share| {
            let y = (share * (h - 1) as f32) as usize;
            let mut sum = [0f32; 3];
            for x in 0..w * 3 / 5 {
                let px = image.pixel(x, y);
                for c in 0..3 {
                    sum[c] += px[c];
                }
            }
            [sum[0] / sum[1], sum[2] / sum[1]]
        })
    }

    /// Grey among colored extremes comes out grey where the colors set
    /// blue's percentiles within the reach's ramp: a sky 0.15 denser in
    /// blue and a yellow 0.12 thinner. The percentile points turn the
    /// grey; the neutral axis, trusted fully, does not.
    #[test]
    fn a_grey_ramp_among_colored_areas_comes_out_grey() {
        let mut image = ramp_among(240, 160, film_grey, 0.15, -0.12);
        let stats = negative(&mut image, &auto_color());
        let axis = stats.measured.and_then(|m| m.axis).expect("an axis");
        assert_eq!(axis.weight, 1.0, "{axis:?}");
        assert!((axis.red.slope - 0.765).abs() < 0.02, "{axis:?}");
        assert!((axis.blue.slope - 0.879).abs() < 0.03, "{axis:?}");
        assert!((axis.blue.offset - 0.334).abs() < 0.03, "{axis:?}");
        for (ratios, tolerance) in ramp_blue(&image).into_iter().zip([0.1, 0.05, 0.05]) {
            for ratio in ratios {
                assert!((ratio - 1.0).abs() < tolerance, "{ratios:?}");
            }
        }
    }

    /// Where the colors are stronger, a sky 0.3 denser in blue and a
    /// yellow 0.25 thinner, the axis is found as well, but it moves
    /// blue's points past the reach's ramp, so it is trusted in part
    /// (0.6) and the grey keeps some of the percentiles' turn: blue
    /// 1.37 times green at 0.2 down the ramp and 0.83 at 0.9, where the
    /// percentiles alone give 1.87 and 0.68.
    #[test]
    fn a_grey_ramp_among_strong_colors_is_turned_in_part() {
        let image = ramp_among_colors(240, 160, film_grey);
        let mut converted = image.clone();
        let stats = negative(&mut converted, &auto_color());
        let axis = stats.measured.and_then(|m| m.axis).expect("an axis");
        assert!((axis.blue.offset - 0.334).abs() < 0.03, "{axis:?}");
        let mut percentiles = image.clone();
        despeckle(&mut percentiles);
        let (black, white, _) = auto_points(&percentiles, SCAN_BASE, [0.0; 3], None);
        let mut percentiles = image.clone();
        negative(
            &mut percentiles,
            &NegativeOptions {
                base: SCAN_BASE,
                black,
                white,
                black_white_linked: false,
                ..NegativeOptions::default()
            },
        );
        let (got, alone) = (ramp_blue(&converted), ramp_blue(&percentiles));
        assert_eq!(axis.limit, Some(AxisTest::Reach), "{axis:?}");
        assert!((axis.weight - 0.6).abs() < 0.05, "{axis:?}");
        for (g, a) in got.iter().zip(&alone) {
            // Red is right either way; blue moves part of the way to 1.
            assert!((g[0] - 1.0).abs() < 0.03, "{got:?}");
            let part = (g[1] - a[1]) / (1.0 - a[1]);
            assert!(part > 0.4 && part < 0.8, "{got:?} {alone:?}");
        }
    }

    /// A frame with no grey, every cell its own color, gives its axis no
    /// weight and keeps each channel's percentile points exactly.
    #[test]
    fn a_frame_with_no_neutrals_keeps_the_percentile_points() {
        let mut rng = Lcg(5);
        let mut image = image_by(200, 150, |_, _| {
            let g = 0.05 + 0.95 * rng.next();
            let n = film_grey(g);
            let d = [
                n[0] + 0.8 * (rng.next() - 0.5),
                g,
                n[2] + 0.8 * (rng.next() - 0.5),
            ];
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        });
        // The stage measures after the specks are out.
        let mut clean = image.clone();
        despeckle(&mut clean);
        let (black, white, _) = auto_points(&clean, SCAN_BASE, [0.0; 3], None);
        let stats = negative(&mut image, &auto_color());
        let measured = stats.measured.expect("measured");
        match (measured.axis, measured.fallback) {
            (Some(axis), _) => {
                assert_eq!(
                    (axis.weight, axis.limit),
                    (0.0, Some(AxisTest::FewNeutrals))
                )
            }
            (None, why) => assert_eq!(why, Some(AxisTest::FewNeutrals)),
        }
        assert_eq!((stats.black, stats.white), (black, white));
    }

    /// One color filling most of the frame (foliage, a tenth of it
    /// grey) still finds the grey's axis; the same color with no grey
    /// keeps its percentiles, or moves them no further than where
    /// [`AXIS_REACH_RAMP`] gives the axis no weight.
    #[test]
    fn one_color_filling_the_frame_does_not_set_a_wild_axis() {
        let leaves = |g: f32, rng: &mut Lcg| {
            let n = film_grey(g);
            [
                n[0] - 0.2 + 0.1 * (rng.next() - 0.5),
                g,
                n[2] - 0.15 + 0.1 * (rng.next() - 0.5),
            ]
        };
        let mut rng = Lcg(3);
        let mut with_grey = image_by(200, 150, |x, y| {
            let g = 0.05 + 1.0 * y as f32 / 149.0;
            let d = if x < 20 {
                film_grey(g)
            } else {
                leaves(g, &mut rng)
            };
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        });
        let stats = negative(&mut with_grey, &auto_color());
        let axis = stats
            .measured
            .and_then(|m| m.axis)
            .expect("the grey's axis");
        assert!((axis.blue.slope - 0.879).abs() < 0.03, "{axis:?}");
        let mut rng = Lcg(3);
        let mut all_leaves = image_by(200, 150, |_, y| {
            let d = leaves(0.05 + 1.0 * y as f32 / 149.0, &mut rng);
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        });
        let mut clean = all_leaves.clone();
        despeckle(&mut clean);
        let (black, white, _) = auto_points(&clean, SCAN_BASE, [0.0; 3], None);
        let stats = negative(&mut all_leaves, &auto_color());
        for c in 0..3 {
            assert!((stats.black[c] - black[c]).abs() <= AXIS_REACH_RAMP.0 + 1e-6);
            assert!((stats.white[c] - white[c]).abs() <= AXIS_REACH_RAMP.0 + 1e-6);
        }
    }

    /// A film whose channels share a contrast, its grey textured a
    /// little and nothing colored setting an extreme: the axis is found
    /// and moves no point more than 0.02 from its percentile.
    #[test]
    fn equal_contrast_moves_the_points_little() {
        let mut rng = Lcg(9);
        let mut image = image_by(200, 150, |_, y| {
            let g = 0.04 + 1.0 * y as f32 / 149.0;
            let d = [
                g + 0.02 * (rng.next() - 0.5),
                g,
                g + 0.3 + 0.02 * (rng.next() - 0.5),
            ];
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        });
        let mut clean = image.clone();
        despeckle(&mut clean);
        let (black, white, _) = auto_points(&clean, SCAN_BASE, [0.0; 3], None);
        let stats = negative(&mut image, &auto_color());
        assert!(stats.measured.and_then(|m| m.axis).is_some());
        for c in 0..3 {
            assert!((stats.black[c] - black[c]).abs() < 0.02, "{c}: {stats:?}");
            assert!((stats.white[c] - white[c]).abs() < 0.02, "{c}: {stats:?}");
        }
    }

    /// The viewport's reduced picture finds the axis the full size does:
    /// the same cells, as for the points.
    #[test]
    fn a_reduced_picture_finds_the_same_axis() {
        let image = ramp_among_colors(720, 480, film_grey);
        let points = |image: &WorkingImage| {
            let mut image = image.clone();
            let stats = negative(&mut image, &auto_color());
            assert!(stats.measured.and_then(|m| m.axis).is_some());
            (stats.black, stats.white)
        };
        let full = points(&image);
        for k in [2, 3] {
            let reduced = points(&binned(&image, k));
            for c in 0..3 {
                assert!(
                    (reduced.0[c] - full.0[c]).abs() < 0.02,
                    "{k}: {reduced:?} {full:?}"
                );
                assert!(
                    (reduced.1[c] - full.1[c]).abs() < 0.02,
                    "{k}: {reduced:?} {full:?}"
                );
            }
        }
    }

    /// The axis reads the cells the points do: a crop over the colored
    /// areas alone holds no grey and keeps the percentiles; black and
    /// white film looks for no axis.
    #[test]
    fn the_axis_reads_inside_the_crop_and_not_for_black_and_white() {
        let image = ramp_among_colors(240, 160, film_grey);
        let crop = Some([[0.65, 0.0], [1.0, 0.0], [1.0, 1.0], [0.65, 1.0]]);
        let mut cropped = image.clone();
        let stats = negative(
            &mut cropped,
            &NegativeOptions {
                measure: crop,
                ..auto_color()
            },
        );
        let measured = stats.measured.expect("measured");
        assert!(
            measured
                .axis
                .map_or(measured.fallback.is_some(), |a| a.weight == 0.0),
            "{measured:?}"
        );
        let mut mono = image.clone();
        let stats = negative(
            &mut mono,
            &NegativeOptions {
                film_type: NegativeKind::BlackWhiteNegative,
                ..auto_color()
            },
        );
        let measured = stats.measured.expect("measured");
        assert!(measured.axis.is_none() && measured.fallback.is_none());
    }

    /// Cells along `grey` at `n` greens evenly from 0.05 to 1.05, and
    /// `noise` cells of random color over the same range.
    fn axis_cells(n: usize, grey: impl Fn(f32) -> [f32; 3], noise: usize) -> Vec<[f32; 3]> {
        let mut rng = Lcg(21);
        let mut cells: Vec<[f32; 3]> = (0..n)
            .map(|i| grey(0.05 + 1.0 * i as f32 / (n - 1) as f32))
            .collect();
        for _ in 0..noise {
            let g = 0.05 + rng.next();
            let n = film_grey(g);
            cells.push([n[0] + rng.next() - 0.5, g, n[2] + rng.next() - 0.5]);
        }
        cells
    }

    /// The percentile points of `cells`, near enough: the ends of the
    /// grey `grey` the fixtures draw.
    fn grey_points(grey: impl Fn(f32) -> [f32; 3]) -> ([f32; 3], [f32; 3]) {
        (grey(0.05), grey(1.05))
    }

    /// The weight and the limiting test of the axis over `cells`.
    fn trust(cells: &[[f32; 3]], black: [f32; 3], white: [f32; 3]) -> (f32, Option<AxisTest>) {
        let axis = neutral_axis(cells, black, white).expect("a line drawn");
        (axis.weight, axis.limit)
    }

    /// Each test of trust in the axis, alone: a frame past its ramp
    /// gives the axis no weight, so the percentile points stand, and
    /// says which test.
    #[test]
    fn each_test_of_the_axis_takes_its_weight_to_zero_on_its_own() {
        let (black, white) = grey_points(film_grey);
        // The grey line alone is trusted fully.
        let good = axis_cells(400, film_grey, 200);
        assert_eq!(trust(&good, black, white), (1.0, None));
        // Grey a thirtieth of the cells: too few.
        let few = axis_cells(150, film_grey, 5000);
        assert_eq!(
            trust(&few, black, white),
            (0.0, Some(AxisTest::FewNeutrals))
        );
        // Grey over a fifth of green's range: too narrow.
        let mut rng = Lcg(2);
        let narrow: Vec<[f32; 3]> = (0..400)
            .map(|i| film_grey(0.45 + 0.2 * i as f32 / 399.0))
            .chain((0..200).map(|_| {
                let g = 0.05 + rng.next();
                let n = film_grey(g);
                [n[0] + rng.next() - 0.5, g, n[2] + rng.next() - 0.5]
            }))
            .collect();
        assert_eq!(
            trust(&narrow, black, white),
            (0.0, Some(AxisTest::NarrowRange))
        );
        // A blue twice as contrasty as green: no film's.
        let steep = |g: f32| [0.765 * g, g, 2.0 * g + 0.1];
        let (sb, sw) = grey_points(steep);
        assert_eq!(
            trust(&axis_cells(400, steep, 0), sb, sw),
            (0.0, Some(AxisTest::Slope))
        );
        // Grey whose blue zigzags 0.014 about its line from band to
        // band: every cell within reach of a line along either side,
        // half the bands' medians 0.028 off it.
        let bent = |g: f32| {
            let n = film_grey(g);
            let band = ((g - 0.05) / 0.0625) as usize;
            [
                n[0],
                g,
                n[2] + if band.is_multiple_of(2) {
                    0.014
                } else {
                    -0.014
                },
            ]
        };
        let (bb, bw) = grey_points(bent);
        assert_eq!(
            trust(&axis_cells(400, bent, 0), bb, bw),
            (0.0, Some(AxisTest::Scatter))
        );
        // A grey axis 0.3 from where blue's percentiles stand.
        let off = |g: f32| {
            let n = film_grey(g);
            [n[0], g, n[2] + 0.3]
        };
        let mut both = axis_cells(600, film_grey, 0);
        both.extend(axis_cells(400, off, 0));
        let (ob, ow) = grey_points(off);
        // The grey's own axis, judged alone, has no weight. The fit from
        // the percentile points' own lines finds the cells along them,
        // trusted fully, so the points stay at the percentiles.
        let grey = judge(
            &both,
            ob,
            ow,
            3,
            Line {
                slope: 0.765,
                offset: 0.0,
            },
            Line {
                slope: 0.879,
                offset: 0.334,
            },
        );
        assert_eq!((grey.weight, grey.limit), (0.0, Some(AxisTest::Reach)));
        let axis = neutral_axis(&both, ob, ow).expect("a line");
        for (line, c) in [(axis.red, 0), (axis.blue, 2)] {
            for (p, g) in [(ob[c], ob[1]), (ow[c], ow[1])] {
                assert!((axis.weight * (line.at(g) - p)).abs() < 0.005, "{axis:?}");
            }
        }
        // Halfway up the reach's ramp, half the weight, for the grey's
        // axis judged alone.
        let half = |g: f32| {
            let n = film_grey(g);
            [n[0], g, n[2] + 0.2]
        };
        let mut both = axis_cells(600, film_grey, 0);
        both.extend(axis_cells(400, half, 0));
        let (hb, hw) = grey_points(half);
        let grey = judge(
            &both,
            hb,
            hw,
            3,
            Line {
                slope: 0.765,
                offset: 0.0,
            },
            Line {
                slope: 0.879,
                offset: 0.334,
            },
        );
        assert!(
            (grey.weight - 0.5).abs() < 0.05 && grey.limit == Some(AxisTest::Reach),
            "{grey:?}"
        );
    }

    /// A grey strip down the left 7 percent of the frame, then a blue
    /// wall in light and shade, then a yellow: a crop whose left edge
    /// steps across the strip one cell at a time takes the grey's share
    /// through the trust's ramp, and no step moves any point by more
    /// than 0.02 of density. A pass or a fail at a share moved blue's
    /// points 0.08 in one step.
    #[test]
    fn a_crop_edge_moving_one_cell_moves_the_points_a_little() {
        let (w, h) = (512, 200);
        let mut rng = Lcg(17);
        let image = image_by(w, h, |x, y| {
            let g = 0.05 + 1.0 * y as f32 / (h - 1) as f32;
            let n = film_grey(g);
            let d = if x < w * 7 / 100 {
                n
            } else if x < w * 2 / 3 {
                [n[0] - 0.05, g, n[2] + 0.1]
            } else {
                [n[0] + 0.02, g, n[2] - 0.08]
            };
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c] + 0.008 * (rng.next() - 0.5)))
        });
        let points = |left: f32| {
            let mut image = image.clone();
            let stats = negative(
                &mut image,
                &NegativeOptions {
                    measure: Some([[left, 0.0], [1.0, 0.0], [1.0, 1.0], [left, 1.0]]),
                    ..auto_color()
                },
            );
            let weight = stats
                .measured
                .and_then(|m| m.axis)
                .map_or(0.0, |a| a.weight);
            (stats.black, stats.white, weight)
        };
        // The steps are measured in parallel, then compared in order.
        let steps: Vec<_> = (0..=60)
            .into_par_iter()
            .map(|step| points(step as f32 / w as f32))
            .collect();
        let (mut most, mut weights) = (0f32, Vec::new());
        for pair in steps.windows(2) {
            let (last, now) = (pair[0], pair[1]);
            for c in 0..3 {
                most = most
                    .max((now.0[c] - last.0[c]).abs())
                    .max((now.1[c] - last.1[c]).abs());
            }
            weights.push(now.2);
        }
        // The crop runs the grey's share down the ramp, from most of
        // the axis's weight to none.
        assert!(weights[0] > 0.8 && weights[59] == 0.0, "{weights:?}");
        assert!(most < 0.02, "a step moved a point {most}: {weights:?}");
    }

    /// The film of [`film_grey`] exposed: each channel's density from
    /// its exposure, at gamma 0.6 in green, so a grey exposure lies on
    /// the film's neutral axis.
    fn exposed(e: [f32; 3]) -> [f32; 3] {
        let (slope, offset) = ([0.765, 1.0, 0.879], [0.0, 0.0, 0.334]);
        [0, 1, 2].map(|c| slope[c] * 0.6 * (e[c] / 0.002).log10() + offset[c])
    }

    /// A scene `w` by `h` of reflectances `rho(x, y)` under a light that
    /// runs 1.2 stops of ten down the frame, on the film of [`exposed`].
    fn lit_scene(w: usize, h: usize, rho: impl Fn(usize, usize) -> [f32; 3]) -> WorkingImage {
        image_by(w, h, |x, y| {
            let light = 10f32.powf(-1.0 + 1.2 * y as f32 / (h - 1) as f32);
            let d = exposed(rho(x, y).map(|r| r * light));
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c]))
        })
    }

    /// A grey card's error in stops, red and blue, converted at `black`
    /// and `white`, against green's points through the film's true axis.
    fn card_stops(black: [f32; 3], white: [f32; 3]) -> [f32; 2] {
        let card = exposed([0.18; 3]);
        let at = |black: [f32; 3], white: [f32; 3]| {
            let mut px = image_of(&[[0, 1, 2].map(|c| transmittance(SCAN_BASE[c], card[c]))]);
            negative(
                &mut px,
                &NegativeOptions {
                    base: SCAN_BASE,
                    black,
                    white,
                    black_white_linked: false,
                    ..NegativeOptions::default()
                },
            );
            px.pixel(0, 0)
        };
        let (mut tb, mut tw) = (black, white);
        for c in [0, 2] {
            tb[c] = film_grey(black[1])[c];
            tw[c] = film_grey(white[1])[c];
        }
        let (got, want) = (at(black, white), at(tb, tw));
        [0, 2].map(|c| (got[c] / want[c]).log2())
    }

    /// A scene of [`lit_scene`], 300 by 200: the axis's weight and
    /// limiting test, and [`card_stops`] at the percentile points, at
    /// the points the stage set, and at the whole axis's.
    fn card_errors(
        rho: impl Fn(usize, usize) -> [f32; 3],
    ) -> (f32, Option<AxisTest>, [[f32; 2]; 3]) {
        let image = lit_scene(300, 200, rho);
        let mut clean = image.clone();
        despeckle(&mut clean);
        let (pb, pw, _) = auto_points(&clean, SCAN_BASE, [0.0; 3], None);
        let mut converted = image.clone();
        let stats = negative(&mut converted, &auto_color());
        let axis = stats.measured.and_then(|m| m.axis).expect("an axis");
        let whole = |p: [f32; 3]| [axis.red.at(p[1]), p[1], axis.blue.at(p[1])];
        (
            axis.weight,
            axis.limit,
            [
                card_stops(pb, pw),
                card_stops(stats.black, stats.white),
                card_stops(whole(pb), whole(pw)),
            ],
        )
    }

    /// A known limit, pinned so a change to it is seen: one color in
    /// light and shade lies along a line parallel to grey, and the axis
    /// takes it for grey. A blue wall over 70 percent of the frame, no
    /// grey anywhere: its whole axis puts a grey card 0.75 stops off in
    /// red and 1.2 in blue, worse than the percentiles; the reach holds
    /// its weight at 0. The same wall as blue as 1.6 of grey over 85
    /// percent beside 15 percent of grey moves the points less than
    /// the reach's ramp and is trusted fully, a grey card 0.7 stops
    /// short in blue where the percentiles had it right.
    #[test]
    fn one_color_in_light_and_shade_is_taken_for_grey() {
        let (weight, limit, [percentiles, set, whole]) = card_errors(|x, y| {
            if x < 210 {
                [0.25, 0.4, 0.8]
            } else if y < 100 {
                [0.6, 0.2, 0.1]
            } else {
                [0.08, 0.15, 0.05]
            }
        });
        assert_eq!((weight, limit), (0.0, Some(AxisTest::Reach)));
        assert_eq!(set, percentiles);
        assert!(whole[0] > 0.5 && whole[1] < -1.0, "{whole:?}");
        let mut rng = Lcg(4);
        let greys: Vec<f32> = (0..300 * 200).map(|_| 0.03 + 0.87 * rng.next()).collect();
        let (weight, limit, [percentiles, set, _]) = card_errors(|x, y| {
            if x < 255 {
                [0.3, 0.3, 0.48]
            } else {
                [greys[y * 300 + x]; 3]
            }
        });
        assert_eq!((weight, limit), (1.0, None));
        assert!(
            percentiles[1].abs() < 0.1 && set[1] < -0.5,
            "{percentiles:?} {set:?}"
        );
    }

    /// A step of the fit with too few cells to draw a line keeps the
    /// line it started from, and the next steps go on. Blue's percentile
    /// points are lifted off a frame of grey from 0 to 0.08 of density
    /// in small steps: past 0.03 blue's first step finds no cell near
    /// its line, the cross step finds the grey, and the points stay on
    /// grey's axis throughout. A step without a line used to end the
    /// fit, and the points jumped to the percentiles at once.
    #[test]
    fn a_step_with_too_few_cells_keeps_its_line() {
        let cells = axis_cells(400, film_grey, 0);
        let (black, white) = grey_points(film_grey);
        for i in 0..=32 {
            let lift = 0.0025 * i as f32;
            let (mut b, mut w) = (black, white);
            b[2] += lift;
            w[2] += lift;
            let axis = neutral_axis(&cells, b, w).expect("a line");
            let points = [
                b[2] + axis.weight * (axis.blue.at(b[1]) - b[2]),
                w[2] + axis.weight * (axis.blue.at(w[1]) - w[2]),
            ];
            assert!(
                (points[0] - black[2]).abs() < 0.005 && (points[1] - white[2]).abs() < 0.005,
                "lifted {lift}: {points:?} {axis:?}"
            );
        }
    }

    /// The weight is the least of the tests' trusts, not their product:
    /// two tests half met leave half.
    #[test]
    fn two_half_met_tests_leave_half_the_trust() {
        let tests = [
            (AxisTest::FewNeutrals, 1.0),
            (AxisTest::NarrowRange, 0.5),
            (AxisTest::Slope, 1.0),
            (AxisTest::Scatter, 1.0),
            (AxisTest::Reach, 0.5),
        ];
        assert_eq!(least_trust(tests), (0.5, Some(AxisTest::NarrowRange)));
        assert_eq!(least_trust(tests.map(|(t, _)| (t, 1.0))), (1.0, None));
    }

    /// A band holding fewer cells than a median wants counts in part:
    /// eight full bands and one at half come to 8.5, where counting
    /// whole bands would give 8 or 9.
    #[test]
    fn a_thin_band_counts_in_part() {
        let least = 10;
        let mut cells = Vec::new();
        for band in 0..9 {
            let n = if band == 8 { 5 } else { least };
            for _ in 0..n {
                cells.push([0.0, (band as f32 + 0.5) / AXIS_BANDS as f32, 0.0]);
            }
        }
        let bands = band_cover(&cells, 0.0, 1.0, least, |_| true);
        assert!((bands - 8.5).abs() < 1e-6, "{bands}");
    }

    /// A known limit, pinned so a change to it is seen: which cells a
    /// step counts near a line is decided at a hard edge, so a fit can
    /// fall into another solution when a crop moves one cell. A forest
    /// over 95 percent of the frame beside a grey strip: at a crop's
    /// left edge 37 cells of 512 in, blue's first step settles on the
    /// foliage and the axis gets no weight; one cell further it settles
    /// on the grey, the axis is the film's own and gets 0.29 of the
    /// weight, and blue's black moves 0.06 of density in that one step.
    #[test]
    fn a_crop_edge_can_move_the_fit_to_another_solution() {
        let mut rng = Lcg(4);
        let greys: Vec<f32> = (0..60000).map(|_| 0.03 + 0.87 * rng.next()).collect();
        let (w, h) = (512, 200);
        let image = lit_scene(w, h, |x, y| {
            if x < w * 95 / 100 {
                [0.06, 0.12, 0.04]
            } else {
                [greys[(y * 7919 + x * 104729) % greys.len()]; 3]
            }
        });
        let at = |left: usize| {
            let left = left as f32 / w as f32;
            let mut image = image.clone();
            let stats = negative(
                &mut image,
                &NegativeOptions {
                    measure: Some([[left, 0.0], [1.0, 0.0], [1.0, 1.0], [left, 1.0]]),
                    ..auto_color()
                },
            );
            (
                stats.measured.and_then(|m| m.axis).expect("an axis"),
                stats.black,
            )
        };
        let (before, black_before) = at(37);
        let (after, black_after) = at(38);
        assert_eq!(before.weight, 0.0, "{before:?}");
        assert!(before.red.offset < -0.1, "{before:?}");
        assert!((after.blue.offset - 0.334).abs() < 0.01, "{after:?}");
        assert!(after.weight > 0.2, "{after:?}");
        assert!((black_after[2] - black_before[2]).abs() > 0.05);
    }

    /// A scene `light(u, v)` across the frame, `u` and `v` from 0 to 1,
    /// on the film of [`film_grey`] (green's density 0.6 of the log of
    /// the light over 0.01), with a grey card of light 0.18 at `card`
    /// (left, right, top, bottom, as shares of the frame), 768 by 512,
    /// each sample 0.004 of density of noise either way.
    fn card_scene(light: impl Fn(f32, f32) -> [f32; 3], card: [f32; 4]) -> WorkingImage {
        let (w, h) = (768, 512);
        let mut rng = Lcg(17);
        image_by(w, h, |x, y| {
            let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let inside = u >= card[0] && u < card[1] && v >= card[2] && v < card[3];
            let l = if inside { [0.18; 3] } else { light(u, v) };
            let g = |v: f32| (0.6 * (v.max(1e-4).log10() + 2.0)).max(0.0);
            let d = [0.765 * g(l[0]), g(l[1]), 0.879 * g(l[2]) + 0.334];
            [0, 1, 2].map(|c| transmittance(SCAN_BASE[c], d[c] + 0.008 * (rng.next() - 0.5)))
        })
    }

    /// The grey card's red and blue over green in stops, the frame
    /// converted with the crop's left edge `steps` cells of 512 in, and
    /// the axis's weight.
    fn card_through_crop(image: &WorkingImage, card: [f32; 4], steps: usize) -> ([f32; 2], f32) {
        let left = steps as f32 / 512.0;
        let mut converted = image.clone();
        let stats = negative(
            &mut converted,
            &NegativeOptions {
                measure: Some([[left, 0.0], [1.0, 0.0], [1.0, 1.0], [left, 1.0]]),
                ..auto_color()
            },
        );
        let (w, h) = (converted.width as f32, converted.height as f32);
        let mut sum = [0f32; 3];
        for y in (card[2] * h) as usize + 2..(card[3] * h) as usize - 2 {
            for x in (card[0] * w) as usize + 2..(card[1] * w) as usize - 2 {
                let px = converted.pixel(x, y);
                for c in 0..3 {
                    sum[c] += px[c];
                }
            }
        }
        let weight = stats
            .measured
            .and_then(|m| m.axis)
            .map_or(0.0, |a| a.weight);
        ([(sum[0] / sum[1]).log2(), (sum[2] / sum[1]).log2()], weight)
    }

    /// The largest move of the card, in stops, from one crop step to the
    /// next over `steps`. Each step reads the whole photo's cells anew,
    /// so the steps run in parallel.
    fn largest_card_step(
        image: &WorkingImage,
        card: [f32; 4],
        steps: std::ops::RangeInclusive<usize>,
    ) -> f32 {
        let cards: Vec<[f32; 2]> = steps
            .into_par_iter()
            .map(|s| card_through_crop(image, card, s).0)
            .collect();
        cards
            .windows(2)
            .map(|p| (p[1][0] - p[0][0]).abs().max((p[1][1] - p[0][1]).abs()))
            .fold(0.0, f32::max)
    }

    /// Light ramped from `lo` to `hi` along `t`, evenly in stops.
    fn ramped(t: f32, lo: f32, hi: f32) -> f32 {
        lo * (hi / lo).powf(t)
    }

    /// Grey over 40 percent of the frame, a blue wall over 30, and a
    /// yellow over 30, each in light and shade: blue's percentile line
    /// lies nearer the yellow, and from it alone the fit settled on the
    /// yellow or the grey by which way one crop cell tipped, moving the
    /// card 0.33 stops in one step. Started from three lines, the grey
    /// wins each step, and the card moves under 0.06 stops a step, about
    /// what the percentiles alone move it (0.039 at most in this scene).
    #[test]
    fn mixed_neutrals_hold_their_axis_through_a_crop() {
        let card = [0.42, 0.52, 0.42, 0.55];
        let image = card_scene(
            |u, v| {
                if u < 0.4 {
                    [ramped(v, 0.02, 0.9); 3]
                } else if u < 0.7 {
                    [0.25, 0.45, 0.85].map(|r| r * ramped(v, 0.3, 1.1))
                } else {
                    [0.8, 0.7, 0.1].map(|r| r * ramped(v, 0.1, 1.2))
                }
            },
            card,
        );
        let most = largest_card_step(&image, card, 20..=24);
        assert!(most < 0.06, "{most}");
    }

    /// A forest over 85 percent of the frame beside a grey strip over 5,
    /// a crop's left edge closing on the strip. While the strip stays in
    /// the crop the axis holds the grey, the card moving under 0.05
    /// stops a step (the percentiles move it 0.08 at most there); from
    /// the percentile points' lines alone the fit fell from the grey at
    /// 23 cells, moving the card 0.93. Once the strip is out (24 cells)
    /// the foliage, found in light and shade from a start off those
    /// lines, is not trusted enough to count as a rival, and the axis
    /// has no weight, as from one start.
    #[test]
    fn a_forest_holds_its_grey_while_the_grey_is_in_the_crop() {
        let card = [0.4, 0.5, 0.4, 0.55];
        let image = card_scene(
            |u, v| {
                if u < 0.05 {
                    [ramped(v, 0.03, 0.9); 3]
                } else if u < 0.9 {
                    let t = ((u * 7.0).sin() * (v * 5.0).cos() + 1.0) / 2.0;
                    [0.12, 0.25, 0.06].map(|r| r * ramped(t, 0.1, 2.5))
                } else {
                    [0.2, 0.17, 0.14].map(|r| r * ramped(v, 0.1, 2.0))
                }
            },
            card,
        );
        let held = largest_card_step(&image, card, 19..=23);
        assert!(held < 0.05, "{held}");
        [24, 26].into_par_iter().for_each(|steps| {
            let (_, weight) = card_through_crop(&image, card, steps);
            assert_eq!(weight, 0.0, "{steps}");
        });
    }
}
