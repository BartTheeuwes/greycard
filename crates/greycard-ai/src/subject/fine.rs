//! A Subject mask with fine edges: BiRefNet's matte as it draws it, and
//! its hair from the picture.
//!
//! The plain mask is the matte with a guided filter over all of it, which
//! gives hair its strands and everything else a soft, haloed edge: on 90
//! pictures of animals and things outlined by hand, the band it was unsure
//! in was two and a half times as wide with the filter as without. Here
//! only the hair is filtered ([`crate::hair`]).
//!
//! A subject small in the frame has few of the model's cells to itself, so
//! the part of the frame it is in is looked at again, and the second matte
//! held to the first as an Object's is to SAM's mask ([`edge::held`]). Of a
//! subject across most of the frame a second look says what the first did,
//! and it is spared ([`CLOSER`]).

use greycard_core::guided::box_means;
use rayon::prelude::*;

use crate::image::{Mask, Rgb8};
use crate::object::{Sight, edge, extent_from, shown, whole_of};
use crate::runtime::Result;
use crate::sam::MASK;
use crate::sam3::{Piece, Rect, draw};
use crate::{hair, refine};

/// The numbers of the making, for the masks kept on disk.
pub fn numbers() -> String {
    format!("subject 1, edge {}, hair {}", edge::VERSION, hair::VERSION)
}

/// How much of the frame's longer side the part to look at again may take:
/// a crop under half of it left the band a quarter narrower, one between
/// half and three quarters 7%, and one over that no narrower at all.
const CLOSER: f32 = 0.75;

/// A part of the first look under this much of its largest is not looked at
/// again: a stray bird does not put off the look at the rider. It stays in
/// the mask as the first look had it.
const STRAY: f32 = 0.05;

/// How far in from the border of the part looked at again its mask has gone
/// over into the first look's, of the mask's longer side.
const OVER: f32 = 0.005;

/// What the first look is sure of, a mean over a window of so many pixels
/// a side of the middle one on a picture [`edge::SIDE`] across; and how
/// much of that window the second is in two minds on, neither saying yes
/// nor no.
const SURE: (f32, f32) = (0.88, 0.96);
const DOUBT: (f32, f32) = (0.5, 0.8);
const NEITHER: (f32, f32) = (0.06, 0.94);
const ABOUT: f32 = 8.0;
const IN_REACH: (f32, f32) = (0.02, 0.2);

/// The mask of a `raster` size from the model's `first` look at the
/// preview, `sight` giving the pictures and the second look. The first
/// look's alone where a second is not worth it, or saw something else.
pub fn drawn<S: Sight>(
    sight: &mut S,
    first: &Mask,
    frame: (usize, usize),
    raster: (usize, usize),
) -> Result<Mask> {
    if let Some(rect) = closer(first, frame) {
        let (rect, picture) = shown(sight, rect, frame);
        let whole = Piece {
            rect: whole_of(frame),
            mask: first.clone(),
        };
        if let Some(held) = edge::held(&whole, rect, &picture, |p| sight.matte(p))? {
            let looked = edge::laid(&whole, rect, picture.width, picture.height);
            let mask = hair::drawn(standing(&looked, held.mask), &picture);
            return Ok(laid_in(first, Piece { rect, mask }, frame, raster));
        }
    }
    let preview = sight.picture(None);
    let mask = hair::drawn(first.resampled(preview.width, preview.height), &preview);
    Ok(mask.resampled(raster.0, raster.1))
}

/// The part of the frame to look at again: round what the first look found,
/// but for strays. None where that is most of the frame, or nothing.
fn closer(first: &Mask, frame: (usize, usize)) -> Option<Rect> {
    let small = first.resampled(MASK, MASK);
    let found: Vec<f32> = small.data.iter().map(|v| v - 0.5).collect();
    let [x0, y0, x1, y1] = extent_from(&found, STRAY)?;
    let within = |k: usize| {
        let at = |v: usize| (v as f32 + 0.5) / MASK as f32;
        let (x, y) = (at(k % MASK), at(k / MASK));
        x > x0 && x < x1 && y > y0 && y < y1
    };
    let cells = (0..MASK * MASK).map(|k| f32::from(within(k))).collect();
    let round = Piece {
        rect: whole_of(frame),
        mask: Mask::new(MASK, MASK, cells),
    };
    let rect = edge::about(&round, frame)?;
    let across = rect.width().max(rect.height()) as f32;
    (across < CLOSER * frame.0.max(frame.1) as f32).then_some(rect)
}

/// The second look, with what the first was sure of kept where the second
/// is in two minds all over: a dark thing in a hand, which it half lets go
/// of. A gap it draws between two legs has it sure on both sides, and is a
/// gap; and the first is not sure all over a window in hair.
pub fn standing(first: &[f32], second: Mask) -> Mask {
    let (w, h) = (second.width, second.height);
    let r = ((ABOUT * w.max(h) as f32 / edge::SIDE as f32).round() as usize).max(2);
    let ramp = |v: f32, (from, to): (f32, f32)| ((v - from) / (to - from)).clamp(0.0, 1.0);
    let neither = |v: f32| f32::from(v > NEITHER.0 && v < NEITHER.1);
    let doubted = box_means(
        |i| [neither(second.data[i])],
        w,
        h,
        r,
        |_, [share]| ramp(share, DOUBT),
    );
    // As far as the place in doubt goes, its own edge with it.
    let kept = box_means(
        |i| [first[i], doubted[i]],
        w,
        h,
        r,
        |_, [first, doubted]| ramp(first, SURE) * ramp(doubted, IN_REACH),
    );
    let data = second.data.par_iter().zip(first).zip(kept);
    let data = data.map(|((s, f), kept)| s + (f.max(*s) - s) * kept);
    Mask::new(w, h, data.collect())
}

/// `piece` in its part of the frame, and the first look round it. The one
/// goes over into the other along the part's border, where that is not the
/// frame's: a stray across it has no seam.
fn laid_in(first: &Mask, piece: Piece, frame: (usize, usize), raster: (usize, usize)) -> Mask {
    let (w, h) = raster;
    let mut out = first.resampled(w, h);
    let r = piece.rect;
    let inside = draw(&[piece], frame, raster);
    let over = OVER * w.max(h) as f32;
    // How far in from the part's sides a texel is, a side at a time.
    let along = |v: usize, n: usize, full: usize, from: usize, to: usize| {
        let texels = n as f32 / full as f32;
        let at = v as f32 + 0.5;
        let near = |side: f32, bare: bool| if bare { over } else { side };
        let low = near(at - from as f32 * texels, from == 0);
        low.min(near(to as f32 * texels - at, to >= full))
    };
    out.data
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, line)| {
            let down = along(y, h, frame.1, r.y0, r.y1);
            for (x, o) in line.iter_mut().enumerate() {
                let within = (down.min(along(x, w, frame.0, r.x0, r.x1)) / over).clamp(0.0, 1.0);
                *o += (inside[y * w + x] - *o) * within;
            }
        });
    out
}

/// The plain mask, as it was before there was a choice: the matte with a
/// guided filter over all of it, the picture's luma its guide.
pub fn plain(first: &Mask, preview: &Rgb8, luma: &[f32]) -> Mask {
    let radius = (preview.width / 256).max(2);
    refine(first, luma, preview.width, preview.height, radius, 1e-3)
}

#[cfg(test)]
mod tests;
