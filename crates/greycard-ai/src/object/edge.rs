//! An Object mask's edge from Subject's model.
//!
//! SAM says what is meant, on 256 cells: a tree comes out a filled blob
//! with the sky between its branches in it. BiRefNet draws a true edge,
//! twigs, hair, and gaps with it, but of whatever the picture is mostly
//! of, and cannot be told what is meant. So it is shown the part of the
//! picture SAM's mask is in, and its matte is held to the mask:
//!
//! - It has to have seen the object, all over ([`trusted`]). Where it did
//!   not, for the dog before the tree that was picked, it is asked once
//!   more with all but the object painted over in the color round it,
//!   which leaves it one thing to see; where that does not help the mask
//!   stands as it was.
//! - It gives the edge where the subject ends near the mask's, and not
//!   where the subject carries on: a shirt picked keeps its own edge
//!   along the arm, and takes the matte's against the sky ([`joined`]).
//! - What it leaves out of the mask goes only where that is likelier the
//!   background by its color than the subject kept. A gap between two
//!   branches is the sky's color; half a crown the matte did not see is
//!   the color of the other half ([`checked`]).
//!
//! - What SAM sees for itself is SAM's to say. Its cells are wide, and a
//!   gap wider than several of them it would have left out: where the
//!   matte cuts one out of a solid thing, an oven's door or a case's side,
//!   it stays ([`too_wide`]). So does what it was sure of, where that is
//!   nearly all the matte cut: a giraffe's patches, a building's windows
//!   ([`patterned`]). And where the matte holds much beside the mask, a
//!   rider behind a snowmobile, it only draws the mask's edge.
//!
//! The matte alone was the best of the ways tried on pictures of one thing
//! with a true outline. On 335 kinds of thing among others, taken by lot
//! from Open Images, it was not: the rules that hold it to the mask are
//! from what went wrong there.
//!
//! Where the ideas are from: that known background is firm and the
//! subject provisional, and is learned again from what was let go, is
//! GrabCut's (Rother, Kolmogorov and Blake, SIGGRAPH 2004). No code of
//! theirs is here. The matte is BiRefNet's (Zheng et al., 2024).

use rayon::prelude::*;

use crate::image::{Mask, Rgb8};
use crate::refine::oklab;
use crate::runtime::Result;
use crate::sam3::{Piece, Rect, cells_to, draw, resample};
use crate::subject::SIZE;
use greycard_core::guided::{box_mean, box_means};

/// Which way of making the edge this is, for a mask's slot in the disk
/// cache: one more when what is made here changes.
pub const VERSION: u32 = 1;

/// The longer side the picture round the mask is looked at, at most: the
/// raster's a whole frame wide.
pub const SIDE: usize = 2048;
/// And at least: a smaller thing is brought up to it, for its colors to
/// have cells enough to be told by.
pub const LEAST: usize = 512;
/// The distances here are in pixels of a picture this long: on another
/// they are as much longer or shorter as it is.
const MEASURED_AT: f32 = 1400.0;

/// The widest gap that is the matte's to cut, its half width in the
/// object's size (the root of its area). SAM's cells see a wider one: on
/// the same objects what the matte left out of that was the object three
/// times in four, an oven's door, a sign's blue, a case's side.
const WIDEST: f32 = 0.035;
/// How sure SAM is of a wide place on average, for it to be let go, and
/// to be kept.
const SURE: (f32, f32) = (0.7, 0.8);
/// The length of the outline the matte draws, in the object's size: a
/// solid thing's, and a tree's, a wheel's, or a seed head's, whose wide
/// gaps are gaps as its narrow ones are. Of the same objects those that
/// lost a side or a door had 15 at most; bare trees have 60 to 100.
const LACY: (f32, f32) = (15.0, 22.0);

/// How sure SAM is of a place the matte cut for it to be its own, by the
/// pixel; the line between the two for a count of them; and the share of
/// all that was cut it is that sure of, for them to be given back. Of a
/// plant, hair, or a leafy tree it doubts some of what is seen through,
/// but not of a bare one on a plain sky, which has the outline to tell it
/// by ([`LACY`]'s measure): the patterns had 24 at most, those trees 67 at
/// least. Of 971 objects this made 8 better, by 15 hundredths of the
/// object on average, and 2 worse, by one. Three of the 8, two wheels and
/// a sofa with slats, are better by outlines drawn with the gaps filled:
/// what is seen through those is kept too, where SAM is that sure.
const CERTAIN: (f32, f32) = (0.94, 0.98);
const COUNTED: f32 = 0.96;
const NEARLY_ALL: (f32, f32) = (0.8, 0.9);
const TWIGGY: (f32, f32) = (30.0, 50.0);

/// The least of the mask that must have something the matte holds of it
/// near by, for the matte to be gone by, and how near: of the first look,
/// and of the second. Not how much of the mask it holds: a bare tree is a
/// quarter of its mask, and is all over it (0.81 at least, of 14). Of 639
/// objects the first look reached less than 0.8 of 50. Going on from there
/// made 21 of them better by more than a hundredth of the object, and one
/// worse, a splash that SAM had taken with all the dark round it.
const REACHED: f32 = 0.8;
const REACHED_AGAIN: f32 = 0.7;
const NEAR_BY: f32 = 20.0;
/// How alike two looks that both reached less must be, intersection over
/// union, to be believed.
const ALIKE: f32 = 0.6;
/// How far off the mask the picture starts to be painted over for the
/// second look, and is all paint. Of 17 objects that were missed, most of
/// them a tree among others or behind a dog or a car, the matte then held
/// 0.84 of the mask in the middle one, and 0.41 with the paint a grey and
/// from 30 to 60 off.
const PAINTED: (f32, f32) = (5.0, 15.0);
/// The ring outside the mask the paint's color is from.
const ROUND: (f32, f32) = (4.0, 80.0);
/// How sure of a place the mask is for its color to be the object's.
const ITS_OWN: f32 = 0.8;
/// How far outside the mask the matte is heeded: all of it, none.
const REACH: (f32, f32) = (32.0, 38.0);
/// And where it holds much else besides, no further than an edge is wide.
const CLOSE: (f32, f32) = (3.0, 9.0);
/// What the matte holds off the mask, in the mask's areas: the object is
/// what the picture is of, one thing among others. Of 330 objects of as
/// many kinds what it added was of the object under the first, and of its
/// neighbors as often as not over the second.
const ELSE: (f32, f32) = (0.4, 0.8);
/// The ring outside the mask that says whether the subject carries on
/// there, and the window it is read in.
const RING: (f32, f32) = (14.0, 34.0);
const RING_WINDOW: f32 = 24.0;
/// The share of the ring the matte holds: the subject ends, carries on.
const CARRIES_ON: (f32, f32) = (0.35, 0.65);
/// The window a place the mask is half sure of is read in.
const HALF_WINDOW: f32 = 8.0;
/// The mask's mean in such a place for the matte to make it whole: where
/// the matte holds nothing else, a tenth is a doubt about the object's
/// own; where it does, as likely a neighbor, and half is.
const HALF_ALONE: (f32, f32) = (0.10, 0.18);
const HALF_AMONG: (f32, f32) = (0.35, 0.5);
/// What it holds off the mask, in the mask's areas, for the one and for
/// the other.
const AMONG: (f32, f32) = (0.02, 0.1);
/// How wide a rim beside what the matte keeps is the matte's to trim.
const RIM: f32 = 18.0;
/// Pixels a cell of the colors is across.
const CELL: usize = 4;
/// The windows a place's colors are looked for in, in cells, the nearest
/// that holds enough of them; and the last one, for the final word.
const WINDOWS: [f32; 4] = [8.0, 20.0, 60.0, 250.0];
/// The window what is left out is judged over.
const JUDGED_OVER: f32 = 10.0;
/// The share of a window that has the background's color: the mask's
/// again, gone.
const BACKGROUND: (f32, f32) = (0.3, 0.6);
/// Twice how much likelier (its logarithm) the background must be than
/// the subject.
const LIKELIER: (f32, f32) = (3.0, 10.0);
/// How far off the background's color, in its own spread squared, is
/// still that color, and is not.
const OWN_COLOR: (f32, f32) = (9.0, 25.0);
/// The share of what it leaves out that the matte is wrong about, for it
/// to be believed over the color no more.
const WRONG: (f32, f32) = (0.3, 0.5);
/// The times what has gone is taken for background to compare with.
const ROUNDS: usize = 5;
/// What is added to a color's spread, in Oklab units squared.
const NOISE: [f32; 3] = [4e-4, 1.5e-4, 1.5e-4];

fn ramp(v: f32, (from, to): (f32, f32)) -> f32 {
    ((v - from) / (to - from)).clamp(0.0, 1.0)
}

/// `of` each of `n` places, worked out on every core: only for what one
/// place's answer does not depend on another's for, which a sum's does.
fn each<T: Send>(n: usize, of: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    (0..n).into_par_iter().map(of).collect()
}

/// The one pair of ends, the other, or `at` of the way between them.
fn between(a: (f32, f32), b: (f32, f32), at: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * at, a.1 + (b.1 - a.1) * at)
}

/// The part of the frame to look at for a mask: the box round what it
/// holds and a tenth more. None where it holds nothing.
pub fn about(piece: &Piece, frame: (usize, usize)) -> Option<Rect> {
    let (m, r) = (&piece.mask, piece.rect);
    let (mut x0, mut y0, mut x1, mut y1) = (m.width, m.height, 0, 0);
    for y in 0..m.height {
        for x in 0..m.width {
            if m.at(x, y) >= 0.5 {
                (x0, y0) = (x0.min(x), y0.min(y));
                (x1, y1) = (x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 == 0 {
        return None;
    }
    let (sx, sy) = (
        r.width() as f32 / m.width as f32,
        r.height() as f32 / m.height as f32,
    );
    let (a, b) = (r.x0 as f32 + x0 as f32 * sx, r.x0 as f32 + x1 as f32 * sx);
    let (c, d) = (r.y0 as f32 + y0 as f32 * sy, r.y0 as f32 + y1 as f32 * sy);
    let long = (b - a).max(d - c);
    let more = long * (0.1 + 20.0 / MEASURED_AT);
    Some(Rect {
        x0: (a - more).max(0.0) as usize,
        y0: (c - more).max(0.0) as usize,
        x1: ((b + more).ceil() as usize).min(frame.0),
        y1: ((d + more).ceil() as usize).min(frame.1),
    })
}

/// `piece` over `rect` of the frame, `w` by `h`: nothing where it has
/// nothing to say.
pub(crate) fn laid(piece: &Piece, rect: Rect, w: usize, h: usize) -> Vec<f32> {
    let (m, r) = (&piece.mask, piece.rect);
    let (mx, my) = (
        m.width as f32 / r.width().max(1) as f32,
        m.height as f32 / r.height().max(1) as f32,
    );
    let (sx, sy) = (
        rect.width() as f32 / w as f32,
        rect.height() as f32 / h as f32,
    );
    let mut out = vec![0.0f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, line)| {
        let fy = rect.y0 as f32 + (y as f32 + 0.5) * sy - r.y0 as f32;
        for (x, o) in line.iter_mut().enumerate() {
            let fx = rect.x0 as f32 + (x as f32 + 0.5) * sx - r.x0 as f32;
            if fx >= 0.0 && fy >= 0.0 && fx < r.width() as f32 && fy < r.height() as f32 {
                *o = crate::sam3::sample(m, fx * mx - 0.5, fy * my - 0.5);
            }
        }
    });
    out
}

/// `piece` with its edge from Subject's matte, over `rect` of the frame,
/// which `picture` shows and `matte` looks at; none where the matte did
/// not see the object.
pub fn held(
    piece: &Piece,
    rect: Rect,
    picture: &Rgb8,
    matte: impl FnMut(&Rgb8) -> Result<Option<Mask>>,
) -> Result<Option<Piece>> {
    let (w, h) = (picture.width, picture.height);
    let mask = laid(piece, rect, w, h);
    let near = cells_to(&each(w * h, |i| mask[i] >= 0.5), w, h);
    let unit = w.max(h) as f32 / MEASURED_AT;
    let Some(seen) = trusted(picture, &mask, &near, unit, matte)? else {
        return Ok(None);
    };
    let one = joined(&mask, &seen, w, h, unit);
    let out = checked(picture, &mask, &seen, &near, one, unit);
    let out = patterned(&mask, out, w, h);
    Ok(Some(Piece {
        rect,
        mask: Mask::new(w, h, out),
    }))
}

/// The matte to go by, at the picture's size, of one look or two; none
/// where neither saw the object: all over the mask ([`REACHED`]), or twice
/// the same of it ([`ALIKE`]).
fn trusted(
    picture: &Rgb8,
    mask: &[f32],
    near: &[f32],
    unit: f32,
    mut matte: impl FnMut(&Rgb8) -> Result<Option<Mask>>,
) -> Result<Option<Vec<f32>>> {
    let (w, h) = (picture.width, picture.height);
    // Brought to the model's size here, every pixel counted, and its
    // answer back the same way: a twig thinner than a step is not
    // stepped over.
    let mut look = |p: &Rgb8| -> Result<Option<Vec<f32>>> {
        let small = resample(p, w.min(SIZE), h.min(SIZE));
        Ok(matte(&small)?.map(|mask| {
            let size = (mask.width, mask.height);
            let rect = Rect {
                x0: 0,
                y0: 0,
                x1: size.0,
                y1: size.1,
            };
            draw(&[Piece { rect, mask }], size, (w, h))
        }))
    };
    // What it holds beside the mask, the dog's back along a branch, is not
    // the object seen.
    let reached = |b: &[f32]| {
        let off = cells_to(&each(w * h, |i| mask[i] >= 0.5 && b[i] >= 0.5), w, h);
        let (mut held, mut near) = (0usize, 0usize);
        for (_, off) in mask.iter().zip(&off).filter(|(m, _)| **m >= 0.5) {
            held += 1;
            near += usize::from(*off <= NEAR_BY * unit);
        }
        near as f32 / held.max(1) as f32
    };
    let Some(first) = look(picture)? else {
        return Ok(None);
    };
    if reached(&first) >= REACHED {
        return Ok(Some(first));
    }
    let Some(second) = look(&alone(picture, mask, near, unit))? else {
        return Ok(None);
    };
    if reached(&second) >= REACHED_AGAIN {
        return Ok(Some(second));
    }
    let (mut both, mut either, mut held) = (0usize, 0usize, 0usize);
    for ((a, b), m) in first.iter().zip(&second).zip(mask) {
        if *m >= 0.5 {
            held += 1;
            both += usize::from(*a > 0.5 && *b > 0.5);
            either += usize::from(*a > 0.5 || *b > 0.5);
        }
    }
    let same = both as f32 >= ALIKE * either as f32 && either as f32 > 0.05 * held as f32;
    Ok(same.then_some(first))
}

/// The picture with the object by itself on one color. That is the mean of
/// what is round it, of the half further off its own: of a tree between
/// others on a hill, the sky's.
fn alone(picture: &Rgb8, mask: &[f32], near: &[f32], unit: f32) -> Rgb8 {
    let pixels = picture.data.as_chunks::<3>().0;
    let mean = |of: &dyn Fn(usize) -> bool| -> Option<[f32; 3]> {
        let (mut sum, mut n) = ([0.0f64; 3], 0.0f64);
        for (_, p) in pixels.iter().enumerate().filter(|(i, _)| of(*i)) {
            sum = std::array::from_fn(|c| sum[c] + p[c] as f64);
            n += 1.0;
        }
        (n > 0.0).then(|| sum.map(|v| (v / n) as f32))
    };
    let grey = [128.0; 3];
    let own = mean(&|i| mask[i] > ITS_OWN).unwrap_or(grey);
    let off = |i: usize| -> f32 { (0..3).map(|c| (pixels[i][c] as f32 - own[c]).powi(2)).sum() };
    let round = |i: usize| near[i] > ROUND.0 * unit && near[i] < ROUND.1 * unit;
    let (mut sum, mut n) = (0.0f64, 0.0f64);
    for i in (0..pixels.len()).filter(|i| round(*i)) {
        sum += off(i) as f64;
        n += 1.0;
    }
    let half = (sum / n.max(1.0)) as f32;
    let paint = mean(&|i| round(i) && off(i) >= half).unwrap_or(grey);
    let mut alone = picture.clone();
    for (p, d) in alone.data.as_chunks_mut::<3>().0.iter_mut().zip(near) {
        let k = ramp(*d, (PAINTED.0 * unit, PAINTED.1 * unit));
        *p = std::array::from_fn(|c| (p[c] as f32 + (paint[c] - p[c] as f32) * k).round() as u8);
    }
    alone
}

/// The matte within reach of the mask, with the mask's own edge where the
/// subject carries on past it. A wide place the mask is only half sure of
/// is made whole where the matte holds it: SAM's doubt about a second
/// apple is not its word that the apple was not meant.
fn joined(mask: &[f32], matte: &[f32], w: usize, h: usize, unit: f32) -> Vec<f32> {
    let px = |v: f32| (v * unit).round().max(1.0) as usize;
    let half = |i: usize| f32::from(mask[i] > 0.06 && mask[i] < 0.94);
    let half = box_means(|i| [half(i), mask[i]], w, h, px(HALF_WINDOW), |_, v| v);
    let (mut besides, mut own) = (0.0f64, 0.0f64);
    for (m, b) in mask.iter().zip(matte) {
        besides += if *m < 0.1 { *b as f64 } else { 0.0 };
        own += f64::from(*m >= 0.5);
    }
    let besides = (besides / own.max(1.0)) as f32;
    let doubt = between(HALF_ALONE, HALF_AMONG, ramp(besides, AMONG));
    let meant: Vec<f32> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let [half, mean] = half[i];
            mask[i].max(ramp(half, (0.6, 0.85)) * ramp(mean, doubt) * matte[i])
        })
        .collect();
    let off = cells_to(&each(w * h, |i| meant[i] >= 0.5), w, h);
    let apart = ramp(besides, ELSE);
    let reach = between(REACH, CLOSE, apart);
    let within: Vec<f32> = (0..w * h)
        .into_par_iter()
        .map(|i| matte[i] * (1.0 - ramp(off[i], (reach.0 * unit, reach.1 * unit))))
        .collect();
    let ring = |i: usize| f32::from(off[i] > RING.0 * unit && off[i] <= RING.1 * unit);
    let of = |i: usize| {
        let ring = ring(i);
        [ring, ring * matte[i]]
    };
    box_means(of, w, h, px(RING_WINDOW), |i, [ring, full]| {
        let on = if ring > 1e-4 {
            ramp(full / ring, CARRIES_ON) * ramp(ring, (0.0, 0.02))
        } else {
            0.0
        };
        within[i] * (1.0 - on) + meant[i].min(within[i]) * on
    })
}

/// `one`, the joined edge, with what it leaves out of the mask given back
/// where that has not the color of the background: judged against the
/// clear outside first, and then against what has gone, so that the next
/// gap in is compared with the last.
fn checked(
    picture: &Rgb8,
    mask: &[f32],
    matte: &[f32],
    near: &[f32],
    one: Vec<f32>,
    unit: f32,
) -> Vec<f32> {
    let (w, h) = (picture.width, picture.height);
    let left = each(w * h, |i| (mask[i] - one[i]).max(0.0));
    if left.par_iter().filter(|v| **v > 0.5).count() < 50 {
        return one;
    }
    let window = (JUDGED_OVER * unit).round().max(1.0) as usize;
    let weight = box_mean(&left, w, h, window);
    // The mean of what is `of` each pixel over what is left out near it.
    let over = |of: &[f32]| -> Vec<f32> {
        box_means(
            |i| [of[i] * left[i]],
            w,
            h,
            window,
            |i, [sum]| {
                let n = weight[i];
                if n > 1e-3 { sum / n } else { 1.0 }
            },
        )
    };
    let lab = Cells::of(oklab(picture), w, h);
    let windows = WINDOWS.map(|r| (r * unit).round().max(2.0) as usize);
    let (close, far) = (&windows[..3], &windows[..]);
    let kept = each(w * h, |i| one[i] > 0.9 && mask[i] > 0.9);
    let known = kept.par_iter().filter(|k| **k).count() > 400;
    let subject = known.then(|| lab.off(&lab.colors(&kept, far)));
    // How much likelier the background is than the subject; where no
    // subject was kept to compare with, as likely as it takes.
    let likelier = |i: usize, background: &[[f32; 2]]| {
        subject.as_ref().map_or(1.0, |s| {
            ramp(s[i][1].min(1e4) - background[i][1].min(1e4), LIKELIER)
        })
    };
    let mut out = each(w * h, |i| {
        mask[i] < 0.1 && matte[i] < 0.1 && near[i] > 6.0 * unit && near[i] < 160.0 * unit
    });
    let mut own = Vec::new();
    for _ in 0..ROUNDS {
        let background = lab.off(&lab.colors(&out, close));
        own = (0..w * h)
            .into_par_iter()
            .map(|i| (1.0 - ramp(background[i][0], OWN_COLOR)) * likelier(i, &background))
            .collect();
        let share = over(&own);
        let grew = |(i, out): (usize, &mut bool)| {
            let more = !*out && left[i] > 0.5 && own[i] > 0.5 && share[i] > BACKGROUND.1;
            *out |= more;
            usize::from(more)
        };
        let grew: usize = out.par_iter_mut().enumerate().map(grew).sum();
        if grew < 200 {
            break;
        }
    }
    let mut goes = own;
    if known {
        let background = lab.off(&lab.colors(&out, far));
        let either: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| likelier(i, &background))
            .collect();
        // Wrong over much of what it leaves out, the matte did not see the
        // object whole: only the background's own color goes.
        let share = over(&either);
        let (mut wrong, mut all) = (0.0f64, 0.0f64);
        for (s, l) in share.iter().zip(&left) {
            wrong += ((1.0 - ramp(*s, BACKGROUND)) * l) as f64;
            all += *l as f64;
        }
        let strict = ramp((wrong / all.max(1.0)) as f32, WRONG);
        for (g, e) in goes.iter_mut().zip(&either) {
            *g = e.min(1.0 - strict * (1.0 - *g));
        }
    }
    let ((share, wide), (inside, beside)) = rayon::join(
        || rayon::join(|| over(&goes), || too_wide(mask, &left, &one, w, h)),
        || {
            rayon::join(
                || cells_to(&each(w * h, |i| mask[i] < 0.5), w, h),
                || cells_to(&each(w * h, |i| one[i] >= 0.5), w, h),
            )
        },
    );
    let rim = (0.75 * RIM * unit, 1.25 * RIM * unit);
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let trimmed = (1.0 - ramp(inside[i], rim)) * (1.0 - ramp(beside[i], rim));
            let back = (1.0 - ramp(share[i], BACKGROUND)) * (1.0 - trimmed);
            one[i] + back.max(wide[i]) * left[i]
        })
        .collect()
}

/// An object's size: the root of its area, in pixels.
fn size_of(mask: &[f32]) -> f32 {
    let area = mask.iter().filter(|m| **m >= 0.5).count();
    (area as f32).sqrt().max(1.0)
}

/// The length of the outline of what is in `one`, in pixels.
fn outline(one: &[f32], w: usize, h: usize) -> f32 {
    let on = |x: usize, y: usize| one[y * w + x] >= 0.5;
    let length: usize = (1..h.max(2) - 1)
        .into_par_iter()
        .map(|y| {
            let edge = |x: &usize| {
                let x = *x;
                on(x, y) && !(y - 1..=y + 1).all(|y| (x - 1..=x + 1).all(|x| on(x, y)))
            };
            (1..w.max(2) - 1).filter(edge).count()
        })
        .sum();
    length as f32
}

/// How much of each place of what is `left` out is SAM's to say: it is
/// in a gap wider than [`WIDEST`], SAM was sure of it, and the object is
/// not one of gaps ([`LACY`], by its outline in `one`).
fn too_wide(mask: &[f32], left: &[f32], one: &[f32], w: usize, h: usize) -> Vec<f32> {
    let size = size_of(mask);
    let solid = 1.0 - ramp(outline(one, w, h) / size, LACY);
    if solid == 0.0 {
        return vec![0.0; w * h];
    }
    let half = (WIDEST * size).max(1.0);
    let deep = cells_to(&each(w * h, |i| left[i] <= 0.5), w, h);
    let core = each(w * h, |i| deep[i] > half && deep[i].is_finite());
    if !core.contains(&true) {
        return vec![0.0; w * h];
    }
    let to = cells_to(&core, w, h);
    // To the corners of a square place, and no further along what is
    // narrow.
    let place = |i: usize| 1.0 - ramp(to[i], (1.5 * half, 2.0 * half));
    let r = (2.0 * half).round() as usize;
    let of = |i: usize| {
        let gone = place(i) * left[i];
        [gone, gone * mask[i]]
    };
    box_means(of, w, h, r, |i, [gone, sure]| {
        if gone > 1e-4 {
            solid * place(i) * ramp(sure / gone, SURE)
        } else {
            0.0
        }
    })
}

/// `out` with what it leaves out of the mask given back where SAM was
/// sure of it, if it was of nearly all of that and the object is not all
/// twigs: a pattern on it, and not what is seen through it.
fn patterned(mask: &[f32], mut out: Vec<f32>, w: usize, h: usize) -> Vec<f32> {
    let cut = mask.par_iter().zip(&out).filter(|(m, o)| *m - *o > 0.5);
    let (sure, all) = cut
        .map(|(m, _)| (usize::from(*m >= COUNTED), 1))
        .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let mut on = ramp(sure as f32 / all.max(1) as f32, NEARLY_ALL);
    if on > 0.0 {
        on *= 1.0 - ramp(outline(&out, w, h) / size_of(mask), TWIGGY);
        out.par_iter_mut().zip(mask).for_each(|(o, m)| {
            *o += on * ramp(*m, CERTAIN) * (m - *o).max(0.0);
        });
    }
    out
}

/// One of the two colors a place has: its mean and what is over its
/// variance, a channel each, and the logarithm that makes likelihoods of
/// two of them comparable.
#[derive(Clone, Copy)]
struct Color {
    mean: [f32; 3],
    over: [f32; 3],
    log: f32,
}

/// The picture's colors, and their means a cell of [`CELL`] pixels.
struct Cells {
    w: usize,
    cw: usize,
    ch: usize,
    lab: Vec<[f32; 3]>,
    mean: Vec<[f32; 3]>,
}

impl Cells {
    fn of(lab: Vec<[f32; 3]>, w: usize, h: usize) -> Self {
        let (cw, ch) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let mean = (0..cw * ch)
            .into_par_iter()
            .map(|c| {
                let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
                Self::pixels(c, cw, w, h, |i| {
                    (0..3).for_each(|k| sum[k] += lab[i][k]);
                    n += 1.0;
                });
                sum.map(|v| v / n)
            })
            .collect();
        Self {
            w,
            cw,
            ch,
            lab,
            mean,
        }
    }

    fn pixels(c: usize, cw: usize, w: usize, h: usize, mut each: impl FnMut(usize)) {
        let (x, y) = (c % cw * CELL, c / cw * CELL);
        for y in y..(y + CELL).min(h) {
            for x in x..(x + CELL).min(w) {
                each(y * w + x);
            }
        }
    }

    /// The colors of what is `on` about each cell, two at most, the light
    /// and the dark: from the first of `windows` it holds three in a
    /// hundred of.
    fn colors(&self, on: &[bool], windows: &[usize]) -> Vec<[Option<Color>; 2]> {
        let (cw, ch, n) = (self.cw, self.ch, self.cw * self.ch);
        let h = on.len() / self.w;
        // Only cells that are all of it: one an edge runs through has a
        // color of neither side.
        let full: Vec<f32> = (0..n)
            .into_par_iter()
            .map(|c| {
                let mut all = true;
                Self::pixels(c, cw, self.w, h, |i| all &= on[i]);
                f32::from(all)
            })
            .collect();
        let mut out = vec![[None; 2]; n];
        let mut done = vec![false; n];
        for &r in windows {
            let of = |c: usize| [full[c], full[c] * self.mean[c][0]];
            let about = box_means(of, cw, ch, r, |_, v| v);
            if !about.iter().zip(&done).any(|(a, d)| a[0] > 0.03 && !d) {
                continue;
            }
            // How much of a side a cell is, and that times its color and
            // its color's square: the lighter side's seven, the darker's.
            let sides = |c: usize| -> [f32; 14] {
                let ([share, light], mean) = (about[c], self.mean[c]);
                let up = mean[0] * share > light;
                std::array::from_fn(|k| {
                    let on = if up == (k < 7) { full[c] } else { 0.0 };
                    match k % 7 {
                        0 => on,
                        k @ 1..=3 => on * mean[k - 1],
                        k => on * mean[k - 4] * mean[k - 4],
                    }
                })
            };
            let found = box_means(sides, cw, ch, r, |c, of| {
                let share = about[c][0];
                [0, 7].map(|k| {
                    let part = of[k];
                    if done[c] || share <= 0.03 || part <= 0.1 * share {
                        return None;
                    }
                    let mean: [f32; 3] = std::array::from_fn(|i| of[k + 1 + i] / part);
                    let spread: [f32; 3] = std::array::from_fn(|i| {
                        (of[k + 4 + i] / part - mean[i] * mean[i]).max(0.0) + NOISE[i]
                    });
                    Some(Color {
                        mean,
                        over: spread.map(|v| 1.0 / v),
                        log: spread.iter().map(|v| v.ln()).sum(),
                    })
                })
            });
            for (c, found) in found.into_iter().enumerate() {
                if !done[c] && about[c][0] > 0.03 {
                    (out[c], done[c]) = (found, true);
                }
            }
        }
        out
    }

    /// Each pixel off the nearer of its place's colors: how far, in that
    /// color's spread squared, and how unlikely (twice, its logarithm);
    /// infinite where the place has none.
    fn off(&self, colors: &[[Option<Color>; 2]]) -> Vec<[f32; 2]> {
        let mut out = vec![[f32::INFINITY; 2]; self.lab.len()];
        out.par_chunks_mut(self.w)
            .enumerate()
            .for_each(|(y, line)| {
                for (x, o) in line.iter_mut().enumerate() {
                    let c = self.lab[y * self.w + x];
                    for color in colors[y / CELL * self.cw + x / CELL].iter().flatten() {
                        let far: f32 = (0..3)
                            .map(|k| (c[k] - color.mean[k]).powi(2) * color.over[k])
                            .sum();
                        *o = [o[0].min(far), o[1].min(far + color.log)];
                    }
                }
            });
        out
    }
}

#[cfg(test)]
mod tests;
