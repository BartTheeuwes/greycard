//! A DNG's `ProfileGainTableMap` on the developed picture: the phone's
//! local tone mapping, a gain on each pixel read from the map
//! ([`GainTableMap::gain`]) by the pixel's color and its place in the
//! image the map is over.
//!
//! Where it runs, and why there: in the move into the working space,
//! straight after the camera profile's map and before its look table, as
//! the DNG processing model orders the three (rawler's
//! `ProfileRender::apply_pixel`), and before the turn. The map is over
//! the image as the file stores it after its own warps, the active area
//! (rawler's stage 3 image), and the picture is still that image here:
//! cropped to the default crop, perhaps binned, not yet turned, flipped,
//! cropped by the edit, or warped by a lens profile. Every one of those
//! comes after and moves the gains with the pixels, so nothing of the
//! edit's geometry has to be traced back to find a pixel's place.
//!
//! The gain is read at the file's exposure, not the user's: the pixel in
//! linear ProPhoto, each channel held to the develop's white (1) as
//! DNG's model holds it at the exposure's white, then scaled by the
//! stops the file's render reads the picture at (its `BaselineExposure`,
//! [`DevelopSettings::gain_table`]), which is rawler's input to the map
//! (`rgb * weight_scale` after the clamp to the exposure's gain). The
//! gain is multiplied into the pixel as it is, over white or not: the
//! clip at white that DNG's model makes after the map is the finish's
//! (`greycard_render::profile_tone`), so what the highlights keep is
//! still there for the Highlights and the Whites.
//!
//! [`DevelopSettings::gain_table`]: super::DevelopSettings::gain_table

use std::sync::{Arc, LazyLock};

use rayon::prelude::*;

use crate::develop::gain_map::MapPlacement;
use crate::gain_table::GainTableMap;
use crate::image::WorkingImage;
use crate::raw::{RawFrame, Rect};

/// The working space to linear ProPhoto, rows.
static TO_PROPHOTO: LazyLock<[[f32; 3]; 3]> = LazyLock::new(|| crate::color::prophoto_matrices().0);

/// A map and where a buffer sits in the image it is over.
#[derive(Debug, Clone)]
pub struct PlacedGainTable {
    pub map: Arc<GainTableMap>,
    /// The develop's crop in the map's image, at full scale.
    pub area: MapPlacement,
    /// The bin the buffer was reduced by: a binned pixel stands for its
    /// block, and is read at the block's middle.
    pub bin: usize,
}

impl PlacedGainTable {
    /// This placement for the buffer binned by `bin`.
    pub fn binned(self, bin: usize) -> Self {
        Self {
            bin: bin.max(1),
            ..self
        }
    }
}

impl PartialEq for PlacedGainTable {
    fn eq(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.map, &other.map) || self.map == other.map)
            && self.area == other.area
            && self.bin == other.bin
    }
}

/// Where the frame's crop sits in the image its gain table map is over
/// (the active area, the whole frame without one), with the map: `None`
/// for a frame with no map, or (which no camera writes) a crop reaching
/// outside that image, said in the log.
pub fn placed_of(frame: &RawFrame) -> Option<PlacedGainTable> {
    let map = frame.dng.gain_table.clone()?;
    let crop = frame.effective_crop();
    let area = frame.dng.opcode_area.unwrap_or(Rect {
        x: 0,
        y: 0,
        width: frame.width,
        height: frame.height,
    });
    if crop.x < area.x || crop.y < area.y {
        log::warn!("the gain table map left off: the crop {crop:?} is outside {area:?}");
        return None;
    }
    Some(PlacedGainTable {
        map,
        area: MapPlacement {
            x: crop.x - area.x,
            y: crop.y - area.y,
            image_width: area.width,
            image_height: area.height,
        },
        bin: 1,
    })
}

/// The map's gains on a picture of the working space placed in the
/// map's image, made ready for a pixel at a time.
pub(crate) struct GainStage<'a> {
    map: &'a GainTableMap,
    to_prophoto: [[f32; 3]; 3],
    exposure: f32,
    /// Where each column and each row of the picture falls in the map's
    /// image, 0 to 1 across it.
    us: Vec<f32>,
    vs: Vec<f32>,
}

impl<'a> GainStage<'a> {
    /// For a picture of `width` by `height` placed as `at` says, read at
    /// `stops` over the develop (the module's doc). `None` when either
    /// image is empty.
    pub(crate) fn new(
        (width, height): (usize, usize),
        at: &'a PlacedGainTable,
        stops: f32,
    ) -> Option<Self> {
        let area = &at.area;
        if width == 0 || height == 0 || area.image_width == 0 || area.image_height == 0 {
            return None;
        }
        let bin = at.bin.max(1) as f64;
        // A pixel's middle in the map's image, relative: rawler's
        // `Rect::relative_position`, `(x + 0.5) / width`, for a binned
        // pixel its block's middle.
        let places = |n: usize, from: usize, whole: usize| -> Vec<f32> {
            (0..n)
                .map(|i| ((from as f64 + (i as f64 + 0.5) * bin) / whole as f64) as f32)
                .collect()
        };
        Some(Self {
            map: &at.map,
            to_prophoto: *TO_PROPHOTO,
            exposure: stops.exp2(),
            us: places(width, area.x, area.image_width),
            vs: places(height, area.y, area.image_height),
        })
    }

    /// The gains on a run of the picture's pixels, in place.
    pub(crate) fn run(&self, run: super::Run, px: &mut [[f32; 3]]) {
        for (i, px) in px.iter_mut().enumerate() {
            let (x, y) = run.at(i);
            *px = self.pixel(x, y, *px);
        }
    }

    /// The pixel at column `x` and row `y` of the picture.
    #[inline]
    fn pixel(&self, x: usize, y: usize, c: [f32; 3]) -> [f32; 3] {
        let p = self
            .to_prophoto
            .map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2]);
        let input = p.map(|v| v.clamp(0.0, 1.0) * self.exposure);
        let gain = self.map.gain(input, self.us[x], self.vs[y]);
        c.map(|v| v * gain)
    }
}

/// The map's gains on `image`, a picture of the working space placed in
/// the map's image as `at` says, read at `stops` over the develop (the
/// module's doc).
pub fn apply(image: &mut WorkingImage, at: &PlacedGainTable, stops: f32) {
    let width = image.width;
    let Some(stage) = GainStage::new((width, image.height), at, stops) else {
        return;
    };
    image
        .data
        .par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(y, row)| stage.run(super::Run::along_row(y), row.as_chunks_mut::<3>().0));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(points: [u32; 3], gains: Vec<f32>) -> Arc<GainTableMap> {
        Arc::new(GainTableMap {
            points_v: points[0],
            points_h: points[1],
            points_n: points[2],
            spacing_v: 1.0 / f64::from(points[0].max(2) - 1),
            spacing_h: 1.0 / f64::from(points[1].max(2) - 1),
            origin_v: 0.0,
            origin_h: 0.0,
            weights: [0.2, 0.3, 0.1, 0.1, 0.3],
            gamma: 1.0,
            gains,
        })
    }

    fn whole(map: Arc<GainTableMap>, w: usize, h: usize) -> PlacedGainTable {
        PlacedGainTable {
            map,
            area: MapPlacement {
                x: 0,
                y: 0,
                image_width: w,
                image_height: h,
            },
            bin: 1,
        }
    }

    /// A picture of every kind of value: dark, mid, over white, under
    /// zero, and colors.
    fn picture(w: usize, h: usize) -> WorkingImage {
        let mut image = WorkingImage::new(w, h);
        for (i, v) in image.data.iter_mut().enumerate() {
            *v = match i % 7 {
                0 => 0.0,
                1 => 0.02,
                2 => 0.18,
                3 => 0.7,
                4 => 1.6,
                5 => -0.01,
                _ => (i % 13) as f32 / 9.0,
            };
        }
        image
    }

    /// A map of ones changes nothing, to the bit.
    #[test]
    fn a_map_of_ones_changes_nothing() {
        let (w, h) = (9, 6);
        let before = picture(w, h);
        let mut after = before.clone();
        let at = whole(flat([3, 4, 5], vec![1.0; 60]), w, h);
        apply(&mut after, &at, 2.3);
        assert_eq!(after.data, before.data);
    }

    /// One gain everywhere is that gain on every channel of every pixel,
    /// whatever its color or place.
    #[test]
    fn a_constant_map_is_a_plain_gain() {
        let (w, h) = (9, 6);
        let before = picture(w, h);
        let mut after = before.clone();
        let at = whole(flat([2, 3, 4], vec![1.7; 24]), w, h);
        apply(&mut after, &at, -0.4);
        for (a, b) in after.data.iter().zip(&before.data) {
            assert_eq!(*a, b * 1.7);
        }
    }

    /// A grid of one entry a point: each pixel takes the map at its
    /// middle, bilinear between the points, which sit at the corner
    /// pixels' middles here (the image is the grid's size, so the
    /// points are at relative 0 and 1, held there at the edges).
    #[test]
    fn each_pixel_takes_the_map_at_its_middle() {
        let (w, h) = (4, 2);
        let map = flat([2, 2, 1], vec![1.0, 2.0, 3.0, 4.0]);
        let mut image = WorkingImage::new(w, h);
        image.data.fill(0.5);
        apply(&mut image, &whole(map.clone(), w, h), 0.0);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let want = 0.5 * map.gain([0.0; 3], u, v);
                assert_eq!(image.data[(y * w + x) * 3], want, "{x} {y}");
            }
        }
        // Rows at a quarter and three quarters down: a quarter and three
        // quarters of the way from the top points' gains to the bottom's.
        assert!((image.data[0] - 0.5 * (1.0 + 2.0 * 0.25 + 0.125)).abs() < 1e-6);
    }

    /// A crop inside the map's image and a bin: each pixel of the
    /// buffer is read where it sits in the image, a binned one at its
    /// block's middle, so a crop and a bin of the image read what the
    /// whole image read there.
    #[test]
    fn a_crop_and_a_bin_read_where_they_sit() {
        let (iw, ih) = (12, 8);
        let gains: Vec<f32> = (0..4 * 5 * 3)
            .map(|i| 0.5 + (i % 11) as f32 / 7.0)
            .collect();
        let map = flat([4, 5, 3], gains);
        let mut full = WorkingImage::new(iw, ih);
        full.data.fill(0.3);
        apply(&mut full, &whole(map.clone(), iw, ih), 0.0);
        // A crop at (4, 2), 6 by 4.
        let (cx, cy, cw, ch) = (4, 2, 6, 4);
        let mut crop = WorkingImage::new(cw, ch);
        crop.data.fill(0.3);
        let at = PlacedGainTable {
            map: map.clone(),
            area: MapPlacement {
                x: cx,
                y: cy,
                image_width: iw,
                image_height: ih,
            },
            bin: 1,
        };
        apply(&mut crop, &at, 0.0);
        for y in 0..ch {
            for x in 0..cw {
                let i = ((y + cy) * iw + x + cx) * 3;
                assert!((crop.data[(y * cw + x) * 3] - full.data[i]).abs() < 1e-6);
            }
        }
        // That crop binned by 2: 3 by 2 pixels, each at its block's
        // middle, between the full picture's pixels there.
        let mut binned = WorkingImage::new(cw / 2, ch / 2);
        binned.data.fill(0.3);
        apply(&mut binned, &PlacedGainTable { bin: 2, ..at }, 0.0);
        for y in 0..ch / 2 {
            for x in 0..cw / 2 {
                let (u, v) = (
                    (cx as f32 + (x as f32 + 0.5) * 2.0) / iw as f32,
                    (cy as f32 + (y as f32 + 0.5) * 2.0) / ih as f32,
                );
                let want = 0.3 * map.gain([0.3; 3], u, v);
                assert!((binned.data[(y * cw / 2 + x) * 3] - want).abs() < 1e-5);
            }
        }
    }

    /// The table is read by the pixel in ProPhoto, held to white and
    /// exposed by the stops: a brighter exposure reads further up the
    /// table, and a value over white reads as white.
    #[test]
    fn the_table_is_read_at_the_files_exposure() {
        let mut map = (*flat([1, 1, 2], vec![2.0, 1.0])).clone();
        map.weights = [0.0, 0.0, 0.0, 0.0, 0.5];
        let map = Arc::new(map);
        let gain_at = |v: f32, stops: f32| {
            let mut image = WorkingImage::new(1, 1);
            image.data.fill(v);
            apply(&mut image, &whole(map.clone(), 1, 1), stops);
            image.data[0] / v
        };
        // A neutral is the same in ProPhoto: the weight is half the
        // value exposed, the table read at twice that.
        assert!((gain_at(0.1, 0.0) - (2.0 - 0.1)).abs() < 1e-5);
        assert!((gain_at(0.1, 1.0) - (2.0 - 0.2)).abs() < 1e-5);
        assert!((gain_at(0.1, -1.0) - (2.0 - 0.05)).abs() < 1e-5);
        // Over white reads as white: 0.5 at no stops, 1 at one.
        assert!((gain_at(3.0, 0.0) - 1.0).abs() < 1e-5);
        assert!((gain_at(3.0, -1.0) - 1.5).abs() < 1e-5);
    }
}
