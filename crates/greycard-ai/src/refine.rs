//! A model's mask, made at its own small square, brought to the
//! picture's edges: the guided filter of He, Sun and Tang (ECCV 2010),
//! with the picture's luma as the guide. Where the guide has an edge
//! the mask snaps to it; where it is flat the mask is smoothed.
//!
//! The filter itself is `greycard_core::guided`: the tone equalizer
//! wants it too and the engine may not depend on this crate. An Object
//! mask is held to the picture's color as well ([`refine_color`]), by
//! `greycard_core::develop::refine_edge`.

use greycard_core::color::{LMS_TO_LAB, SRGB_TO_LMS, apply3, srgb_decode};
use greycard_core::develop::refine_edge::{refine_edge, refine_edge_fast};
use rayon::prelude::*;

use crate::image::{Mask, Rgb8};

impl Rgb8 {
    /// Luma, 0 to 1, from the encoded values (good enough for a guide).
    pub fn luma(&self) -> Vec<f32> {
        self.data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0)
            .collect()
    }
}

/// `mask` resampled to the guide's size and filtered against `guide`
/// (a luma plane `width`×`height`) with window radius `radius` and
/// regularizer `eps`. Output in 0 to 1.
pub fn refine(
    mask: &Mask,
    guide: &[f32],
    width: usize,
    height: usize,
    radius: usize,
    eps: f32,
) -> Mask {
    assert_eq!(guide.len(), width * height);
    let p = mask.resampled(width, height).data;
    let out = greycard_core::guided::filter(guide, Some(&p), width, height, radius, eps);
    Mask::new(
        width,
        height,
        out.into_iter().map(|v| v.clamp(0.0, 1.0)).collect(),
    )
}

/// From this radius up [`refine_color`]'s window is modeled on a
/// smaller copy, whose blocks are a quarter of the radius.
const FAST_FROM: usize = 8;

/// `mask` resampled to `guide`'s size and filtered against its color in
/// Oklab, with window radius `radius` and regularizer `eps` (in Oklab
/// units squared): an edge between two colors of one lightness, which
/// [`refine`]'s luma does not see, holds the mask as a lightness edge
/// does. Output in 0 to 1.
pub fn refine_color(mask: &Mask, guide: &Rgb8, radius: usize, eps: f32) -> Mask {
    let (w, h) = (guide.width, guide.height);
    let linear: [f32; 256] = std::array::from_fn(|v| srgb_decode(v as f32 / 255.0));
    let lab: Vec<[f32; 3]> = guide
        .data
        .as_chunks::<3>()
        .0
        .par_iter()
        .map(|p| {
            let lms = apply3(&SRGB_TO_LMS, p.map(|v| linear[v as usize]));
            apply3(&LMS_TO_LAB, lms.map(f32::cbrt))
        })
        .collect();
    let p = mask.resampled(w, h).data;
    let out = if radius >= FAST_FROM {
        refine_edge_fast(&lab, &p, w, h, radius, eps, radius / 4)
    } else {
        refine_edge(&lab, &p, w, h, radius, eps)
    };
    Mask::new(w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red beside a green of the same luma, the mask a ramp over the
    /// edge between them as wide as two of SAM's cells: the color holds
    /// the mask to the edge, the luma alone leaves it a ramp, and a
    /// softer one than it was.
    #[test]
    fn a_mask_snaps_to_an_edge_only_the_color_has() {
        let (w, h) = (64usize, 24usize);
        let (red, green) = ([200u8, 40, 40], [20u8, 131, 41]);
        let guide = Rgb8::new(
            w,
            h,
            (0..w * h)
                .flat_map(|k| if k % w < 32 { red } else { green })
                .collect(),
        );
        let luma = guide.luma();
        assert!((luma[0] - luma[w - 1]).abs() < 2e-3, "one luma");
        let ramp = Mask::new(
            w,
            h,
            (0..w * h)
                .map(|k| (((k % w) as f32 + 0.5 - 28.0) / 8.0).clamp(0.0, 1.0))
                .collect(),
        );
        // How far the mask rises across the edge itself, one texel on
        // the red to one on the green.
        let step = |m: &Mask| m.at(32, 12) - m.at(31, 12);
        let by_luma = refine(&ramp, &luma, w, h, 6, 1e-3);
        let by_color = refine_color(&ramp, &guide, 6, 9e-4);
        let was = step(&ramp);
        assert!(step(&by_luma) < was, "luma {}", step(&by_luma));
        assert!(step(&by_color) > 4.0 * was, "color {}", step(&by_color));
        // The fast form holds it too.
        let wide = refine_color(&ramp, &guide, 8, 9e-4);
        assert!(step(&wide) > 4.0 * was, "wide {}", step(&wide));
        assert!(by_color.data.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn a_mask_snaps_to_the_guides_edge() {
        // A luma step at x = 32 of 64; a mask that is a wide ramp there.
        let (w, h) = (64usize, 16usize);
        let guide: Vec<f32> = (0..w * h)
            .map(|k| if k % w < 32 { 0.2 } else { 0.8 })
            .collect();
        let ramp: Vec<f32> = (0..w * h)
            .map(|k| ((k % w) as f32 - 20.0) / 24.0)
            .map(|v| v.clamp(0.0, 1.0))
            .collect();
        let mask = Mask::new(w, h, ramp.clone());
        let out = refine(&mask, &guide, w, h, 6, 1e-4);
        // Sharper: the values two texels either side of the edge are
        // further apart than the ramp's.
        let before = ramp[8 * w + 34] - ramp[8 * w + 29];
        let after = out.at(34, 8) - out.at(29, 8);
        assert!(after > before + 0.1, "before {before} after {after}");
        assert!(out.data.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn a_flat_guide_smooths_the_mask() {
        let (w, h) = (32usize, 8usize);
        let guide = vec![0.5f32; w * h];
        let mut spiky = vec![0.0f32; w * h];
        spiky[4 * w + 16] = 1.0;
        let out = refine(&Mask::new(w, h, spiky), &guide, w, h, 2, 1e-3);
        assert!(out.at(16, 4) < 0.2 && out.at(16, 4) > 0.0);
        assert!(out.at(15, 4) > 0.0);
    }
}
