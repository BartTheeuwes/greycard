//! Focus peaking: the sharpest parts of the picture as displayed,
//! painted over it in one color. The CPU reference the viewport's
//! peaking passes (`peaking.wgsl`) are held to.
//!
//! The map is core's ([`greycard_core::sharpness`]): the energy of the
//! Laplacian of the log luminance, smoothed. It is taken on the
//! viewport's own pixels, at the view's scale, so a picture at Fit,
//! which the downsampling hides a missed focus in, paints less than
//! the same picture at 1:1, as it looks. The log luminance is first
//! smoothed by a binomial of three taps a side ([`smooth`]): a frame's
//! grain is loudest at the finest scale, where an edge in focus is
//! not, so the smoothing takes about 5.6 octaves off the energy of
//! grain independent at each pixel and 1.5 to 3 off an edge in focus.
//! Without it an eight-bit code of grain reached a sharp edge's energy.
//!
//! A pixel paints when its energy reaches a fixed level ([`FLOOR`]),
//! never one taken from the view: what paints at a picture pixel is
//! the picture's there and the zoom's, wherever the view is panned
//! and whatever else it shows. The measure is the Laplacian of the
//! log, so the level is a statement about stops across an edge, the
//! same at any exposure. Both sides compare bins of the log of the
//! energy, so the GPU's comparison is the CPU's, bin for bin.
//!
//! A level relative to the picture's own top (3 octaves under the
//! 99.5th percentile, §542) was measured again on developed frames, the
//! top taken over the whole picture so a pan could not move it. Under
//! a floor high enough to keep a missed focus bare it changed next to
//! nothing: a top 3 octaves over the floor is a frame sharp throughout,
//! which paints much of itself either way, and a frame of high ISO has
//! its grain at its top, so the top caps nothing. It can only raise
//! the threshold, never lower it for a frame of low contrast, so it is
//! not kept.
//!
//! The level is per display pixel while the view shows a frame pixel
//! on one display pixel or fewer, where a sharp frame's detail is a
//! display pixel wide whatever the zoom; past 1:1 each frame pixel is
//! spread over `zoom` display pixels by the bilinear, which softens
//! every edge alike, so the level falls by [`FLOOR_FALL`] octaves an
//! octave of zoom, down to the level of the display's own eight-bit
//! steps; as blocks (Actual pixels) the edges between frame pixels
//! stay hard, and the level falls by [`BLOCKS_FALL`] at twice and no
//! further ([`floor_bin`]).

use greycard_core::sharpness;

/// The smoothing's radius, display pixels: a 5 by 5 window, small
/// enough that the paint follows an eyelash.
pub const RADIUS: usize = 2;

/// The bins of the energy's log2: from [`LOW`], [`STEPS`] an octave.
/// Zero energy, a flat patch, is the first bin.
pub const BINS: usize = 768;
pub const LOW: f32 = -32.0;
pub const STEPS: f32 = 16.0;

/// The level a pixel must reach to paint, log2 energy of the map, at a
/// view of 1:1 or less. Tuned on developed frames of eight bodies, ISO
/// 80 to 6400, shown at 1:1 in a 2560 by 1440 window about their
/// sharpest part, and on copies of four of them defocused by a disc of
/// 3 to 6 pixels with their grain put back: the mildest of those, a
/// disc of 3 on a 45 MP landscape, reaches -4.0 at its 99.9th
/// percentile, and paints 0.12% here (3.2% at -5.5); a disc of 4 to 6
/// paints under 0.03%. Frames in focus reach -0.1 to -3.1 there, but for a
/// night frame at f/1.2 (-4.0), and paint 0.6% (a soft-lit portrait at
/// f/1.2, its eyes and hair) to 49% (a landscape at f/10). At Fit a
/// disc of a few pixels shrinks to about one and still paints, as it
/// looks there; 1:1 is where a missed focus is judged.
pub const FLOOR: f32 = -4.0;

/// How many octaves the level falls an octave of zoom past 1:1, by the
/// bilinear: it spreads a frame pixel over `zoom` display pixels, and
/// the top of the measure falls with it, by 2.4 octaves at 2x and 2.3
/// an octave to 4x at the median of the frames above (2.0 to 2.7 in
/// focus, 3.0 on the defocused copies, 1.0 to 1.8 on ISO 3200's grain).
/// Under the fall of a missed focus, so one never paints past 1:1 that
/// did not at it.
pub const FLOOR_FALL: f32 = 2.5;

/// How many octaves the level falls at twice as blocks, and from there
/// on: a block's edge is a step a display pixel wide at any zoom, so
/// the measure falls by 1.5 octaves at 2x (the binomial still spans
/// two pixels of a block) and by 0.1 more to 4x, at the median.
pub const BLOCKS_FALL: f32 = 1.25;

/// The lowest the level falls, log2 energy: over the level the target's
/// own eight-bit steps reach on a steep smooth gradient (-11.3 at the
/// 99.5th percentile), under which nothing can be told from the
/// display's rounding.
pub const FLOOR_LOWEST: f32 = -10.5;

/// A little light added under the log, in stops: black is then a level
/// and not minus infinity, and the shadows, where a step of eight bits
/// is a stop, ease into a plain measure rather than meeting a hard
/// floor, whose knee would paint a dark ground's grain.
pub const SHADOW: f32 = -5.0;

/// A rectangle of the target the picture covers, pixels, the far
/// edges outside it: `[x0, y0, x1, y1]`.
pub type Rect = [u32; 4];

/// An encoded value, eight bits, to linear light, by the sRGB curve.
fn linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The log2 luminance of a displayed pixel, eased in the shadows.
pub fn log_luminance(px: [u8; 4]) -> f32 {
    let y = 0.2126 * linear(px[0]) + 0.7152 * linear(px[1]) + 0.0722 * linear(px[2]);
    (y + SHADOW.exp2()).log2()
}

/// The bin an energy lands in.
pub fn bin(energy: f32) -> u32 {
    // Zero, and the NaN a broken pixel would give: no log.
    if energy.is_nan() || energy <= 0.0 {
        return 0;
    }
    let b = ((energy.log2() - LOW) * STEPS).floor();
    b.clamp(0.0, (BINS - 1) as f32) as u32
}

/// The first bin that paints, for a view at `zoom` display pixels a
/// texel, as `blocks` past 1:1 or by the bilinear ([`FLOOR`],
/// [`FLOOR_FALL`], [`BLOCKS_FALL`], [`FLOOR_LOWEST`]); never the first,
/// so a flat picture paints nothing.
pub fn floor_bin(zoom: f32, blocks: bool) -> u32 {
    let past = if zoom.is_finite() && zoom > 1.0 {
        zoom.log2()
    } else {
        0.0
    };
    let fall = if blocks {
        BLOCKS_FALL * past.min(1.0)
    } else {
        FLOOR_FALL * past
    };
    let level = (FLOOR - fall).max(FLOOR_LOWEST);
    ((level - LOW) * STEPS)
        .floor()
        .clamp(1.0, (BINS - 1) as f32) as u32
}

/// A plane `w` by `h` smoothed by the binomial 1 2 1 along its rows
/// and then its columns, the taps clamped at its edges, in the
/// shader's order of arithmetic.
pub fn smooth(plane: &[f32], w: usize, h: usize) -> Vec<f32> {
    let tap = |a: f32, b: f32, c: f32| (a + 2.0 * b + c) * 0.25;
    let mut rows = vec![0.0f32; w * h];
    for y in 0..h {
        let row = &plane[y * w..][..w];
        for x in 0..w {
            rows[y * w + x] = tap(row[x.saturating_sub(1)], row[x], row[(x + 1).min(w - 1)]);
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        let (up, down) = (y.saturating_sub(1), (y + 1).min(h - 1));
        for x in 0..w {
            out[y * w + x] = tap(rows[up * w + x], rows[y * w + x], rows[down * w + x]);
        }
    }
    out
}

/// The sharpness map of a `width` wide target inside each of `rects`,
/// each rectangle a plane of its own, so neither the canvas nor
/// another tile's edge is taken for detail; zero outside them.
pub fn map(rgba: &[[u8; 4]], width: u32, height: u32, rects: &[Rect]) -> Vec<f32> {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0.0f32; w * h];
    for &[x0, y0, x1, y1] in rects {
        let (x0, y0) = (x0 as usize, y0 as usize);
        let (x1, y1) = ((x1 as usize).min(w), (y1 as usize).min(h));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let (rw, rh) = (x1 - x0, y1 - y0);
        let mut plane = Vec::with_capacity(rw * rh);
        for y in y0..y1 {
            plane.extend(
                rgba[y * w + x0..y * w + x1]
                    .iter()
                    .map(|&p| log_luminance(p)),
            );
        }
        let m = sharpness::of_plane(&smooth(&plane, rw, rh), rw, rh, RADIUS);
        for (y, row) in m.chunks(rw).enumerate() {
            out[(y0 + y) * w + x0..(y0 + y) * w + x1].copy_from_slice(row);
        }
    }
    out
}

/// The first of `rects` holding a pixel, as the shader looks.
fn rect_of(rects: &[Rect], x: u32, y: u32) -> Option<usize> {
    rects
        .iter()
        .position(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
}

/// Which pixels of the target peaking paints: true where the map
/// reaches its rectangle's level. Each rectangle (a compare tile) is a
/// plane of its own with its own zoom, display pixels a texel, in
/// `zooms` (the level's, [`floor_bin`]; 1 for one not given), drawn
/// by the bilinear.
pub fn reference(
    rgba: &[[u8; 4]],
    width: u32,
    height: u32,
    rects: &[Rect],
    zooms: &[f32],
) -> Vec<bool> {
    let shown: Vec<(f32, bool)> = zooms.iter().map(|&z| (z, false)).collect();
    reference_shown(rgba, width, height, rects, &shown)
}

/// [`reference`] with each rectangle's zoom and whether it is drawn as
/// blocks (Actual pixels past 1:1).
pub fn reference_shown(
    rgba: &[[u8; 4]],
    width: u32,
    height: u32,
    rects: &[Rect],
    shown: &[(f32, bool)],
) -> Vec<bool> {
    let floors: Vec<u32> = (0..rects.len())
        .map(|k| {
            let (zoom, blocks) = shown.get(k).copied().unwrap_or((1.0, false));
            floor_bin(zoom, blocks)
        })
        .collect();
    marks(rgba, width, height, rects, &floors)
}

/// [`reference`] with each rectangle's level given as a bin.
pub(crate) fn marks(
    rgba: &[[u8; 4]],
    width: u32,
    height: u32,
    rects: &[Rect],
    floors: &[u32],
) -> Vec<bool> {
    let m = map(rgba, width, height, rects);
    let w = width as usize;
    m.iter()
        .enumerate()
        .map(|(i, &e)| {
            rect_of(rects, (i % w) as u32, (i / w) as u32).is_some_and(|k| bin(e) >= floors[k])
        })
        .collect()
}

#[cfg(test)]
mod tests;
