//! Today's grain, read as the export draws it.

use crate::grain_quality::measure::{Case, Model, Window};
use greycard_edit::Grain;

/// Today's grain, as the export lays it on a flat patch: the field at
/// each output pixel's middle, in the frame's units (`export.rs`'s
/// `frame_at`), through [`Grain::apply`] on the encoded value, as
/// `finish_pixel_output` has it. The same whatever the case asks: there
/// is no choice of the grain's color, and in a black and white picture
/// the grain is added after the conversion, which does not reach it.
pub struct Today(pub Grain);

impl Model for Today {
    fn name(&self) -> String {
        let g = &self.0;
        format!(
            "greycard-today: {} amount {} size {} roughness {}",
            g.kind.name(),
            g.amount,
            g.size,
            g.roughness
        )
    }

    fn render(&self, w: &Window, tones: &[[f32; 3]], _: Case) -> Vec<Vec<[f32; 3]>> {
        let (iw, ih) = (w.frame.0 as f32, w.frame.1 as f32);
        let s = w.side;
        let noise: Vec<[f32; 3]> = (0..s * s)
            .map(|i| {
                let (x, y) = (w.x0 as usize + i % s, w.y0 as usize + i / s);
                self.0
                    .at((x as f32 + 0.5) / iw, (y as f32 + 0.5) / ih, iw / ih)
            })
            .collect();
        tones
            .iter()
            .map(|t| noise.iter().map(|n| Grain::apply(*n, *t)).collect())
            .collect()
    }
}
