//! A mask's Refine edge: its shapes composed into one raster on the
//! masks' grid, that raster's edge drawn onto the picture's by the
//! guided filter (`greycard_core::develop::refine_edge`), and the
//! result read in place of the shapes wherever the mask is.
//!
//! Its Grow / shrink, Levels, and Fill gaps are worked on the same raster
//! after it: the edge moved onto what looks like the mask or off what
//! does not (`greycard_core::develop::shift_edge`), the values leveled
//! (`Mask::leveled`), and the narrow gaps closed
//! (`greycard_core::develop::close_gaps`). The edge moved is the leveled
//! mask's, so it starts from the mask as it is seen, and what it takes is
//! leveled too, so a trace it picks up is cleared like any other. A mask
//! with any of them and no Refine edge is made into a raster here too,
//! and not filtered.
//!
//! One raster made one way, at the masks' fixed width whatever the
//! picture's size, and read through the same bilinear on every path:
//! so the viewport and an export of any size read one refined mask at
//! one place, as they read a brush's raster. The edge is found on that
//! grid, 2048 texels across, about four pixels a texel at 45 MP; a
//! Sky's wide raster is read at it too.
//!
//! The picture it is made against is made only for an edit that
//! reworks a mask ([`refines`]), always of the picture from before the
//! Detail section and the sharpen: the one the range shapes read while
//! that section does something, so a refined window takes in what an
//! unrefined one does, and a refined edge is the picture's own, with
//! no Dehaze or Clarity halo, whatever another mask holds.

use std::sync::Arc;

use greycard_core::develop::close_gaps::close_gaps;
use greycard_core::develop::refine_edge::refine_edge_fast;
use greycard_core::develop::shift_edge::shift_edge;
use greycard_core::image::WorkingImage;
use greycard_edit::Mask;
use greycard_edit::brush::{RASTER_WIDTH, Raster, raster_height};
use half::f16;
use rayon::prelude::*;

use crate::finish::{RasterRef, oklab};

/// The window's radius at a Refine edge of one, in texels of the
/// masks' grid ([`RASTER_WIDTH`] across): about one and a half
/// percent of the frame's width each way, 130 pixels on a 45 MP frame.
/// The amount runs the radius from [`LEAST_RADIUS`] up to it.
const MOST_RADIUS: f32 = 32.0;
/// The window's radius at the least amount that does anything: two
/// texels, about the softness a learned mask's edge has already.
const LEAST_RADIUS: f32 = 2.0;
/// The regularizer, in Oklab units squared, of the picture as shown
/// (its baseline and exposure on): a window whose picture varies by
/// less than about its square root in each channel, 0.03, reads as
/// flat and the mask is smoothed there; one that varies by more holds
/// the mask's edge on its own. A just noticeable difference in Oklab
/// is about 0.02, so texture at that level is not an edge and a
/// boundary the eye sees as one is.
const EPS: f32 = 9e-4;
/// The blocks the window's model is made on are about a quarter of
/// its radius across ([`refine_edge_fast`]), never under two texels:
/// at one, the full grid, the filter takes four times as long.
const RADIUS_PER_BLOCK: usize = 4;
/// The squared difference in Oklab, of the picture as shown, under which
/// Grow / shrink takes two colors for one: about the just noticeable one.
/// Under [`EPS`]: it tells two sides apart by all of their windows, where
/// Refine edge asks whether a window has two sides at all.
const SHIFT_EPS: f32 = 4e-4;
/// The farthest Grow / shrink moves an edge and the widest gap Fill gaps
/// fills, in the frame's widths: past the sliders' two hundred pixels
/// and one on any raw, and what a file with a larger one is held to,
/// since the work grows with it.
const MOST_LENGTH: f32 = 0.1;

/// The picture a refined mask is made against: the developed picture
/// before its sharpen and its geometry (in the masks' own positions),
/// averaged into the masks' grid, in Oklab at no exposure. Carried
/// beside the guide plane ([`crate::finish::Guide::picture`]), so it
/// goes wherever that goes.
#[derive(Clone, PartialEq)]
pub struct MaskPicture {
    pub width: usize,
    pub height: usize,
    /// The picture's height over its width.
    pub aspect: f32,
    /// Oklab L, a and b a texel, rows top down.
    pub lab: Vec<[f16; 3]>,
}

impl std::fmt::Debug for MaskPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MaskPicture({}x{})", self.width, self.height)
    }
}

impl MaskPicture {
    /// None made: no mask is refined against it.
    pub const NONE: Self = Self {
        width: 0,
        height: 0,
        aspect: 1.0,
        lab: Vec::new(),
    };

    /// What it holds, in bytes.
    pub fn bytes(&self) -> u64 {
        (self.lab.len() * std::mem::size_of::<[f16; 3]>()) as u64
    }

    /// Whether it is the picture `aspect` (height over width) tall, so
    /// a mask placed on that picture can be refined against it: a
    /// develop still on the frame's last turn is not.
    pub fn fits(&self, aspect: f32) -> bool {
        !self.lab.is_empty() && (self.aspect - aspect).abs() < 1e-3
    }
}

/// The masks' grid for a picture `w` by `h`: [`RASTER_WIDTH`] across
/// and as tall as the picture is for it.
fn grid(w: usize, h: usize) -> (usize, usize) {
    (
        RASTER_WIDTH,
        raster_height(RASTER_WIDTH, h as f32 / w as f32),
    )
}

/// The source span of texel `i` of `n` over `len` pixels: the pixels
/// whose centers fall in it, at least the one under its center.
fn span(i: usize, n: usize, len: usize) -> (usize, usize) {
    let a = ((i * len) / n).min(len - 1);
    let b = (((i + 1) * len) / n).clamp(a + 1, len);
    (a, b)
}

/// One grid row's texels from `rows`, the picture's rows `y0..y1`
/// (RGB, `w` across), each texel the mean of its span, in Oklab.
fn grid_row(out: &mut [[f16; 3]], rows: &[f32], w: usize) {
    let n = rows.len() / (w * 3);
    let gw = out.len();
    for (gx, o) in out.iter_mut().enumerate() {
        let (x0, x1) = span(gx, gw, w);
        let mut acc = [0.0f32; 3];
        for y in 0..n {
            let row = &rows[(y * w + x0) * 3..(y * w + x1) * 3];
            for px in row.as_chunks::<3>().0 {
                acc[0] += px[0];
                acc[1] += px[1];
                acc[2] += px[2];
            }
        }
        let count = ((x1 - x0) * n) as f32;
        *o = oklab(acc.map(|v| v / count)).map(f16::from_f32);
    }
}

/// `image` averaged into the masks' grid, [`RASTER_WIDTH`] across and
/// as tall as the picture is for it: each texel the mean of the
/// pixels whose centers fall in it, or the pixel under its center
/// where the picture is smaller than the grid. Then to Oklab.
pub fn mask_picture(image: &WorkingImage) -> MaskPicture {
    let (w, h) = (image.width, image.height);
    if w == 0 || h == 0 {
        return MaskPicture::NONE;
    }
    let (gw, gh) = grid(w, h);
    let mut lab = vec![[f16::ZERO; 3]; gw * gh];
    lab.par_chunks_mut(gw).enumerate().for_each(|(gy, out)| {
        let (y0, y1) = span(gy, gh, h);
        grid_row(out, &image.data[y0 * w * 3..y1 * w * 3], w);
    });
    MaskPicture {
        width: gw,
        height: gh,
        aspect: h as f32 / w as f32,
        lab,
    }
}

/// Whether `edit` reworks a mask: an enabled adjustment, with a shape,
/// whose Refine edge, Grow / shrink, Levels, or Fill gaps does something
/// (`Mask::is_reworked`). Only then is a picture made to refine against.
pub fn refines(edit: &greycard_edit::Edit) -> bool {
    edit.adjustments
        .iter()
        .take(crate::finish::MAX_LOCALS)
        .any(|a| a.enabled && a.mask.is_reworked() && !a.mask.is_empty())
}

/// The window's radius in texels for a Refine edge of `amount`, and
/// the blocks its model is made on: nothing at none.
fn radius(amount: f32) -> Option<(usize, usize)> {
    (amount > 0.0).then(|| {
        let r = (LEAST_RADIUS + (MOST_RADIUS - LEAST_RADIUS) * amount.min(1.0)).round() as usize;
        (r, (r / RADIUS_PER_BLOCK).max(2))
    })
}

/// The texels of the masks' grid a Fill gaps of `gaps` frame widths
/// fills: every one the gap reaches into, so a gap as wide as asked is
/// always filled, and one up to a texel wider may be. A hair over a
/// whole number, from the division that made it a fraction, is that
/// number.
fn gap_texels(gaps: f32) -> usize {
    if gaps > 0.0 {
        (gaps.min(MOST_LENGTH) * RASTER_WIDTH as f32 - 1e-3).ceil() as usize
    } else {
        0
    }
}

/// A mask on the masks' grid after its Refine edge and before its Grow /
/// shrink, Levels, and Fill gaps, 0 to 1 a texel. Those three are worked
/// on it, so a caller that keeps it makes the mask again at another
/// setting of them for a fraction of the time.
#[derive(Clone)]
pub struct Edged(pub Arc<Vec<f32>>);

/// `mask` refined against `picture`: its shapes composed at every
/// texel of the masks' grid as the finish composes them at a pixel
/// (its brushes and learned shapes from `rasters`, its range shapes
/// from the texel's own color at the global `exposure`, its depth
/// shapes from the frame's map `depth`), then the
/// guided filter at the mask's Refine edge, its regularizer brought to
/// the picture shown `stops` over the one made (the baseline and the
/// exposure: Oklab scales by the gain's cube root, its squares by the
/// gain to the two thirds); then its edge moved, against the picture too,
/// its values leveled, and its gaps filled. None when the mask is not
/// reworked, or the picture is not this mask's (`MaskPicture::fits`).
///
/// `edged` is what the caller kept of the first half, made from all the
/// same but the mask's Grow / shrink, Levels, and Fill gaps: it is taken
/// as it is, and made and left there where there is none.
// What the mask is made from, each its own thing; one caller.
#[allow(clippy::too_many_arguments)]
pub fn refined(
    mask: &Mask,
    rasters: &[Option<RasterRef>],
    depth: Option<&greycard_edit::brush::Raster16>,
    picture: &MaskPicture,
    aspect: f32,
    exposure: f32,
    stops: f32,
    edged: &mut Option<Edged>,
) -> Option<RasterRef> {
    if !mask.is_reworked() || mask.is_empty() || !picture.fits(aspect) {
        return None;
    }
    let shown = (-2.0 * stops / 3.0).exp2();
    let edged =
        edged.get_or_insert_with(|| on_edges(mask, rasters, depth, picture, exposure, shown));
    Some(worked(mask, edged, picture, shown))
}

/// `picture` in 32 bits, as the filters read it.
fn lab(picture: &MaskPicture) -> Vec<[f32; 3]> {
    picture.lab.par_iter().map(|v| v.map(f16::to_f32)).collect()
}

/// [`refined`]'s first half: `mask` composed and its Refine edge done, the
/// picture's differences squared `shown` times as large.
fn on_edges(
    mask: &Mask,
    rasters: &[Option<RasterRef>],
    depth: Option<&greycard_edit::brush::Raster16>,
    picture: &MaskPicture,
    exposure: f32,
    shown: f32,
) -> Edged {
    let (w, h) = (picture.width, picture.height);
    // The range shapes read a texel as `finish::sample` reads a pixel:
    // Oklab at the exposure, which scales all three by the gain's cube
    // root, from the texel's own color.
    let reads = mask.reads_picture();
    let gain = exposure.exp2().cbrt();
    let composed: Vec<f32> = (0..w * h)
        .into_par_iter()
        .map(|k| {
            let (x, y) = (k % w, k / w);
            let u = (x as f32 + 0.5) / w as f32;
            let v = (y as f32 + 0.5) / h as f32 * picture.aspect;
            let s = reads.then(|| {
                let [l, a, b] = picture.lab[k].map(|c| c.to_f32() * gain);
                greycard_edit::mask::Sample { lightness: l, a, b }
            });
            let raster = |i: usize| rasters.get(i).and_then(|r| r.as_ref());
            mask.at_cut(
                (u, v),
                picture.aspect,
                s,
                depth.map(|d| d.at(u, v)),
                |i, u, v| raster(i).map_or(0.0, |r| r.0.at(u, v)),
                |i, u, v| raster(i).map_or(0.0, |r| r.0.cut_at(u, v)),
            )
        })
        .collect();
    Edged(Arc::new(match radius(mask.refine) {
        Some((r, s)) => refine_edge_fast(&lab(picture), &composed, w, h, r, EPS * shown, s),
        None => composed,
    }))
}

/// [`refined`]'s second half: `mask`'s Grow / shrink, Levels, and Fill gaps
/// worked on `edged`.
fn worked(mask: &Mask, edged: &Edged, picture: &MaskPicture, shown: f32) -> RasterRef {
    let (w, h) = (picture.width, picture.height);
    let reach = mask.shift.clamp(-MOST_LENGTH, MOST_LENGTH) * RASTER_WIDTH as f32;
    let leveled: Vec<f32> = edged.0.par_iter().map(|&v| mask.leveled(v)).collect();
    let moved = if reach != 0.0 {
        let (lab, read) = (lab(picture), |v| mask.leveled(v));
        shift_edge(&lab, &leveled, w, h, reach, SHIFT_EPS * shown, read)
    } else {
        leveled
    };
    let values: Vec<u8> = moved
        .par_iter()
        .map(|&v| (v * 255.0).round() as u8)
        .collect();
    let data = close_gaps(&values, w, h, gap_texels(mask.gaps));
    RasterRef(Arc::new(Raster::from_data(picture.aspect, w, data)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{Format, Pixels, Settings, render};
    use crate::finish::{Source, guide_plane};
    use greycard_edit::mask::{Component, Shape};
    use greycard_edit::{Adjustment, Edit, Look, NoStores};

    /// A frame 600 by 400, dark green on the left, light red on the
    /// right, the boundary a ramp 4 pixels wide at x = 300.
    fn two_sides() -> WorkingImage {
        let (w, h) = (600usize, 400usize);
        let data = (0..w * h)
            .flat_map(|k| {
                let t = (((k % w) as f32 + 0.5 - 298.0) / 4.0).clamp(0.0, 1.0);
                let dark = [0.03, 0.06, 0.02];
                let light = [0.6, 0.25, 0.2];
                [0, 1, 2].map(|c| dark[c] + (light[c] - dark[c]) * t)
            })
            .collect();
        WorkingImage {
            width: w,
            height: h,
            data,
        }
    }

    /// A mask whose edge is hard, vertical at `u`, everything right of it.
    fn right_of(u: f32, refine: f32) -> Mask {
        Mask {
            components: vec![Component {
                shape: Shape::Linear {
                    from: [u + 1e-4, 0.3],
                    to: [u - 1e-4, 0.3],
                    curvature: 0.0,
                },
                ..Default::default()
            }],
            refine,
            ..Default::default()
        }
    }

    /// The refined mask's half-way point along the middle row, in the
    /// frame's width.
    fn half_way(r: &RasterRef) -> f32 {
        let row = r.0.height / 2;
        let at = (0..r.0.width)
            .find(|&x| r.0.data()[row * r.0.width + x] >= 128)
            .unwrap();
        (at as f32 + 0.5) / r.0.width as f32
    }

    /// The picture on the masks' grid is the picture: each side's
    /// color where it is, at the grid's own width.
    #[test]
    fn the_mask_picture_is_the_picture_on_the_masks_grid() {
        let p = mask_picture(&two_sides());
        assert_eq!((p.width, p.height), (RASTER_WIDTH, 1365));
        let at = |x: usize| p.lab[600 * p.width + x].map(f16::to_f32);
        let dark = oklab([0.03, 0.06, 0.02]);
        let light = oklab([0.6, 0.25, 0.2]);
        for c in 0..3 {
            assert!((at(10)[c] - dark[c]).abs() < 2e-3, "{:?}", at(10));
            assert!((at(2040)[c] - light[c]).abs() < 2e-3, "{:?}", at(2040));
        }
    }

    /// A hard edge drawn a little short of the picture's boundary, 20
    /// texels of the grid, is drawn toward it, the further the larger
    /// the Refine edge: at the most, over half the way.
    #[test]
    fn a_hard_edge_moves_toward_the_pictures_boundary() {
        let picture = mask_picture(&two_sides());
        let aspect = 400.0 / 600.0;
        let edge = |refine: f32| {
            refined(
                &right_of(0.49, refine),
                &[None],
                None,
                &picture,
                aspect,
                0.0,
                0.0,
                &mut None,
            )
            .map(|r| half_way(&r))
        };
        assert_eq!(edge(0.0), None, "none at nothing");
        let at = [0.2, 0.6, 1.0].map(|a| edge(a).unwrap());
        assert!(at[0] >= 0.4895 && at[1] > at[0] && at[2] > at[1], "{at:?}");
        assert!(at[2] > 0.495 && at[2] < 0.5, "{at:?}");
        // Not this picture's mask: a frame of another shape.
        assert!(
            refined(
                &right_of(0.49, 0.5),
                &[None],
                None,
                &picture,
                1.5,
                0.0,
                0.0,
                &mut None
            )
            .is_none()
        );
    }

    /// The regularizer follows the picture as shown: refined against a
    /// picture three stops over (Oklab twice as large, the cube root
    /// of eight) is the same mask as against the one made, shown three
    /// stops over.
    #[test]
    fn the_regularizer_follows_the_exposure() {
        let picture = mask_picture(&two_sides());
        let brighter = MaskPicture {
            lab: picture
                .lab
                .iter()
                .map(|v| v.map(|c| c * f16::from_f32(2.0)))
                .collect(),
            ..picture.clone()
        };
        let aspect = 400.0 / 600.0;
        let mask = right_of(0.49, 0.6);
        let shown = refined(&mask, &[None], None, &picture, aspect, 0.0, 3.0, &mut None).unwrap();
        let made = refined(&mask, &[None], None, &brighter, aspect, 0.0, 0.0, &mut None).unwrap();
        let unshown = refined(&mask, &[None], None, &picture, aspect, 0.0, 0.0, &mut None).unwrap();
        let worst = |a: &RasterRef, b: &RasterRef| {
            a.0.data()
                .iter()
                .zip(b.0.data())
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap()
        };
        assert!(worst(&shown, &made) <= 1, "{}", worst(&shown, &made));
        assert!(worst(&shown, &unshown) > 1, "the exposure moved nothing");
    }

    /// At the default the export is byte for byte what it was: a mask
    /// at Refine edge 0 makes the same file whether there is a picture
    /// to refine against or not, and one turned up makes another.
    #[test]
    fn the_default_leaves_the_export_byte_identical() {
        let image = two_sides();
        let mut edit = Edit::default();
        let mut look = Look::default();
        look.light.exposure = 1.0;
        edit.adjustments.push(Adjustment {
            id: 1,
            mask: right_of(0.49, 0.0),
            look,
            ..Default::default()
        });
        let settings = Settings {
            format: Format::Tiff,
            ..Settings::default()
        };
        let without = guide_plane(&image);
        let with = without.with_picture(Some(Arc::new(mask_picture(&image))));
        let pixels = |edit: &Edit, guide: &crate::finish::Guide| {
            let r = render(
                &image,
                edit,
                &NoStores,
                (600, 400),
                &settings,
                &Default::default(),
                f32::INFINITY,
                Some(guide),
                Source::SCENE,
                None,
                None,
            );
            let Pixels::Sixteen(p) = r.pixels else {
                unreachable!()
            };
            p
        };
        let plain = pixels(&edit, &with);
        assert!(plain == pixels(&edit, &without));
        edit.adjustments[0].mask.refine = 0.5;
        assert!(plain != pixels(&edit, &with));
        assert!(plain == pixels(&edit, &without), "no picture, no refine");
    }

    /// A learned mask of two parts `gap` of the frame's width apart, about
    /// its middle, each as much as `on`, and nothing between.
    fn two_parts(gap: f32, on: u8) -> (Mask, Vec<Option<RasterRef>>) {
        let (w, h) = grid(600, 400);
        let data = (0..w * h)
            .map(|k| {
                let u = ((k % w) as f32 + 0.5) / w as f32;
                if (u - 0.5).abs() < gap / 2.0 { 0 } else { on }
            })
            .collect();
        let mask = Mask {
            components: vec![Component {
                shape: Shape::Subject {},
                ..Default::default()
            }],
            ..Default::default()
        };
        let raster = RasterRef(Arc::new(Raster::from_data(400.0 / 600.0, w, data)));
        (mask, vec![Some(raster)])
    }

    /// Fill gaps fills what it is asked to and no more: a gap ten pixels
    /// wide on a frame of 6000 at ten, and one of fifteen left alone;
    /// at nothing the mask is as strict as its shapes.
    #[test]
    fn fill_gaps_fills_a_gap_as_wide_as_asked() {
        let picture = mask_picture(&two_sides());
        let px = 1.0 / 6000.0;
        // The least of the mask along the middle row.
        let across = |gap: f32, gaps: f32| {
            let (mut mask, rasters) = two_parts(gap, 255);
            mask.gaps = gaps;
            refined(
                &mask,
                &rasters,
                None,
                &picture,
                400.0 / 600.0,
                0.0,
                0.0,
                &mut None,
            )
            .map(|r| {
                let row = r.0.height / 2 * r.0.width;
                *r.0.data()[row..row + r.0.width].iter().min().unwrap()
            })
        };
        assert_eq!(across(10.0 * px, 0.0), None, "nothing asked, none made");
        assert_eq!(across(10.0 * px, 10.0 * px), Some(255));
        assert_eq!(across(40.0 * px, 40.0 * px), Some(255));
        assert_eq!(across(15.0 * px, 10.0 * px), Some(0));
        assert_eq!(across(40.0 * px, 30.0 * px), Some(0));
    }

    /// The first half of a mask kept from one setting of its Grow /
    /// shrink, Levels, and Fill gaps makes the mask another setting
    /// would have been made from the start.
    #[test]
    fn what_is_kept_of_a_mask_makes_it_at_another_setting() {
        let picture = mask_picture(&two_sides());
        let aspect = 400.0 / 600.0;
        let made = |mask: &Mask, edged: &mut Option<Edged>| {
            refined(mask, &[None], None, &picture, aspect, 0.2, 0.7, edged).expect("reworked")
        };
        // Its edge short of the boundary on the light side, so there is
        // what looks like it to grow onto before the dark.
        let mut mask = right_of(0.51, 0.4);
        let mut edged = None;
        let plain = made(&mask, &mut edged);
        let first = edged.clone().expect("kept");
        for (shift, levels, gaps) in [
            (0.01, [0.0, 1.0], 0.0),
            (-0.01, [0.1, 0.8], 0.002),
            (0.0, [0.3, 0.5], 0.0),
        ] {
            (mask.shift, mask.levels, mask.gaps) = (shift, levels, gaps);
            let kept = made(&mask, &mut edged);
            assert!(Arc::ptr_eq(&edged.as_ref().unwrap().0, &first.0));
            assert_eq!(kept.0.data(), made(&mask, &mut None).0.data());
            assert_ne!(kept.0.data(), plain.0.data());
        }
    }

    /// The grid's texels for a gap: every one it reaches into, a whole
    /// number of them no more than itself, and no more than the most.
    #[test]
    fn a_gap_is_every_texel_it_reaches_into() {
        let texel = 1.0 / RASTER_WIDTH as f32;
        assert_eq!(gap_texels(0.0), 0);
        assert_eq!(gap_texels(f32::NAN), 0);
        assert_eq!(gap_texels(-1.0), 0);
        assert_eq!(gap_texels(0.1 * texel), 1);
        for n in 1..=32 {
            assert_eq!(gap_texels(n as f32 * texel), n);
            assert_eq!(gap_texels((n as f32 + 0.1) * texel), n + 1);
        }
        assert_eq!(gap_texels(5.0), gap_texels(MOST_LENGTH));
    }

    /// Levels make a dark grey mask the whole or nothing, leave what is
    /// out out, and are read by the finish as the mask; with Refine edge
    /// on it is the refined mask that is leveled.
    #[test]
    fn levels_move_the_mask_the_finish_reads() {
        let picture = mask_picture(&two_sides());
        let aspect = 400.0 / 600.0;
        let (mask, rasters) = two_parts(0.2, 64);
        let mut a = Adjustment {
            id: 1,
            mask,
            ..Default::default()
        };
        let read = |a: &Adjustment| {
            let mut local = crate::finish::Local::of(a, aspect, rasters.clone(), None);
            local.refine(&picture, aspect, 0.0, 0.0, &mut None);
            [0.1, 0.5, 0.9].map(|u| local.weight_sampled(u, 0.3, None))
        };
        let grey = 64.0 / 255.0;
        assert_eq!(read(&a), [grey, 0.0, grey]);
        a.mask.levels = [0.0, 0.5];
        let half = read(&a);
        assert!((half[0] - grey / 0.5).abs() < 3e-3, "{half:?}");
        assert_eq!(half[1], 0.0);
        a.mask.levels = [0.0, 0.2];
        assert_eq!(read(&a), [1.0, 0.0, 1.0]);
        a.mask.refine = 0.2;
        assert_eq!(read(&a), [1.0, 0.0, 1.0], "refined, then leveled");
        a.mask.levels = [0.3, 1.0];
        assert_eq!(read(&a), [0.0; 3], "a dark grey cleared");
    }

    /// Grow / shrink takes a mask short of the picture's edge out to it
    /// and one over it back, and past it neither way; at less than there
    /// is to go it stops where it was asked to. Its edge is the leveled
    /// mask's: a mask too faint to have one grows once Levels fill it.
    #[test]
    fn grow_and_shrink_stop_at_the_pictures_edge() {
        let picture = mask_picture(&two_sides());
        let aspect = 400.0 / 600.0;
        let edge = |mask: &Mask, rasters: &[Option<RasterRef>]| {
            let r = refined(mask, rasters, None, &picture, aspect, 0.0, 0.0, &mut None);
            half_way(&r.expect("reworked"))
        };
        let shifted = |from: f32, shift: f32| {
            let mut mask = right_of(from, 0.0);
            mask.shift = shift;
            edge(&mask, &[])
        };
        let texel = 1.0 / RASTER_WIDTH as f32;
        for by in [0.02, 0.03, 5.0] {
            let grown = shifted(0.51, by);
            assert!((grown - 0.5).abs() < 4.0 * texel, "{grown} by {by}");
            let shrunk = shifted(0.49, -by);
            assert!((shrunk - 0.5).abs() < 4.0 * texel, "{shrunk} by {by}");
        }
        // The right half, held only by a dark grey.
        let (w, h) = grid(600, 400);
        let data = (0..w * h)
            .map(|k| if k % w > w / 2 + 20 { 64 } else { 0 })
            .collect();
        let rasters = [Some(RasterRef(Arc::new(Raster::from_data(
            aspect, w, data,
        ))))];
        let mut mask = Mask {
            components: vec![Component {
                shape: Shape::Subject {},
                ..Default::default()
            }],
            shift: 0.02,
            ..Default::default()
        };
        let row = |mask: &Mask| {
            let r = refined(mask, &rasters, None, &picture, aspect, 0.0, 0.0, &mut None).unwrap();
            r.0.data()[h / 2 * w + w / 2 + 6]
        };
        assert_eq!(row(&mask), 0, "no edge to grow from");
        mask.levels = [0.0, 0.2];
        assert!(row(&mask) > 240, "{}", row(&mask));
    }

    /// The finish reads a refined mask in place of its shapes: its
    /// invert and its range shapes are in the raster, not read again.
    #[test]
    fn the_finish_reads_the_refined_raster() {
        let image = two_sides();
        let picture = mask_picture(&image);
        let mut a = Adjustment {
            id: 1,
            mask: right_of(0.49, 0.4),
            ..Default::default()
        };
        a.mask.invert = true;
        let mut local = crate::finish::Local::of(&a, 400.0 / 600.0, vec![None], None);
        local.refine(&picture, 400.0 / 600.0, 0.0, 0.0, &mut None);
        let r = local.refined.clone().expect("refined");
        for (u, v) in [(0.1, 0.2), (0.49, 0.33), (0.9, 0.6)] {
            assert_eq!(local.weight_sampled(u, v, None), r.0.at(u, v));
        }
        assert!(local.weight_sampled(0.1, 0.3, None) > 0.99, "inverted");
        assert!(local.weight_sampled(0.9, 0.3, None) < 0.01, "inverted");
    }
}
