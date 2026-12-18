//! A colored filter in front of the lens: the scene's light passes
//! through it before it reaches the film, as a photographer screws a
//! yellow, orange, red, green, or blue filter on for black and white
//! film. On a color film it tints the picture, as it would.
//!
//! # The curves
//!
//! Each filter's transmission is our own, made here from a simple
//! model rather than read from any measurement: a smooth edge in
//! wavelength, the logistic function
//!
//! ```text
//! rise(λ; c, w) = 1 / (1 + exp(-(λ - c) / w))
//! ```
//!
//! which passes half the light at its cut `c` and goes from a tenth to
//! nine tenths over about 4.4 `w`. A long-pass filter is one rise, a
//! short-pass one fall (`1 - rise`), a band-pass a rise times a fall:
//!
//! | Filter | Shape | Cut (nm) | Width `w` (nm) |
//! |---|---|---|---|
//! | Yellow | long-pass | 500 | 8 |
//! | Orange | long-pass | 550 | 8 |
//! | Red | long-pass | 595 | 8 |
//! | Green | band-pass | 480 and 590 | 12 |
//! | Blue | short-pass | 505 | 15 |
//!
//! The cuts are where the common filters of each color are known to
//! turn, by their colors' names: a yellow stops the blue below the
//! cyan, an orange the blue and green, a red everything short of red;
//! a green passes the middle, a blue the short end. The peak is one:
//! the filter's own loss is not modelled, as the exposure below makes
//! it up anyway.
//!
//! # The exposure
//!
//! A real filter costs light, and the photographer opens up by its
//! filter factor; a meter reading through the lens does it unasked. So
//! the film's exposure through the filter is scaled so a neutral grey
//! exposes the film as much as without it ([`meter_scale`]): what is
//! left is the filter's change of the colors' response. For a black
//! and white film, whose layers are one emulsion, grey holds exactly;
//! for a color film the mean of its three layers holds, and grey takes
//! the filter's tint.

use crate::spectra::{self, BANDS, Spectrum};

/// The filter in front of the lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum LensFilter {
    /// No filter: the exposure as it ever was.
    #[default]
    None,
    Yellow,
    Orange,
    Red,
    Green,
    Blue,
}

/// The logistic rise: half at `cut`, nm; its slope set by `width`, nm.
fn rise(nm: f64, cut: f64, width: f64) -> f64 {
    1.0 / (1.0 + (-(nm - cut) / width).exp())
}

impl LensFilter {
    pub const ALL: [LensFilter; 6] = [
        LensFilter::None,
        LensFilter::Yellow,
        LensFilter::Orange,
        LensFilter::Red,
        LensFilter::Green,
        LensFilter::Blue,
    ];

    /// The filter's transmission at `nm`, 0 to 1, by the model above;
    /// one everywhere for none.
    pub fn at(self, nm: f64) -> f64 {
        match self {
            LensFilter::None => 1.0,
            LensFilter::Yellow => rise(nm, 500.0, 8.0),
            LensFilter::Orange => rise(nm, 550.0, 8.0),
            LensFilter::Red => rise(nm, 595.0, 8.0),
            LensFilter::Green => rise(nm, 480.0, 12.0) * (1.0 - rise(nm, 590.0, 12.0)),
            LensFilter::Blue => 1.0 - rise(nm, 505.0, 15.0),
        }
    }

    /// The transmission on the model's bands; None for no filter, which
    /// leaves the exposure untouched.
    pub fn transmission(self) -> Option<Spectrum> {
        (self != LensFilter::None).then(|| std::array::from_fn(|i| self.at(spectra::wavelength(i))))
    }
}

/// A film's sensitivity seen through a filter of transmission `t`, not
/// yet scaled for the exposure ([`meter_scale`] does that).
pub(crate) fn through(sensitivity: &[[f64; 3]; BANDS], t: &Spectrum) -> [[f64; 3]; BANDS] {
    std::array::from_fn(|l| sensitivity[l].map(|s| s * t[l]))
}

/// The scale that makes `filtered`, the three layers' exposure to grey
/// through the filter, meter as `plain`, without it: the mean over the
/// layers held. The mean rather than the geometric mean, so a filter
/// that leaves one layer of a color film nearly no light (a blue filter
/// and the red-sensitive layer) does not open the others up to make it
/// up. One where the filter leaves grey no light to scale.
pub(crate) fn meter_scale(plain: [f64; 3], filtered: [f64; 3]) -> f64 {
    let mean = |v: [f64; 3]| (v[0] + v[1] + v[2]) / 3.0;
    let k = mean(plain) / mean(filtered);
    if k.is_finite() && k > 0.0 { k } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_is_no_transmission_at_all() {
        assert_eq!(LensFilter::None.transmission(), None);
        for f in LensFilter::ALL {
            let t: Vec<f64> = (0..BANDS).map(|i| f.at(spectra::wavelength(i))).collect();
            assert!(t.iter().all(|v| (0.0..=1.0).contains(v)), "{f:?}");
        }
    }

    /// Each filter passes its own color and stops the others, as its
    /// cut says.
    #[test]
    fn each_filter_passes_its_color() {
        let (blue, green, red) = (450.0, 540.0, 640.0);
        let y = LensFilter::Yellow;
        assert!(y.at(blue) < 0.01 && y.at(green) > 0.9 && y.at(red) > 0.99);
        let o = LensFilter::Orange;
        assert!(o.at(blue) < 1e-3 && o.at(green) < 0.3 && o.at(red) > 0.99);
        let r = LensFilter::Red;
        assert!(r.at(blue) < 1e-6 && r.at(green) < 0.01 && r.at(red) > 0.99);
        let g = LensFilter::Green;
        assert!(g.at(green) > 0.9 && g.at(blue) < 0.2 && g.at(red) < 0.05);
        let b = LensFilter::Blue;
        assert!(b.at(blue) > 0.9 && b.at(green) < 0.2 && b.at(red) < 1e-3);
        // Half at each cut.
        assert!((LensFilter::Red.at(595.0) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn the_meter_holds_the_mean_and_refuses_no_light() {
        let k = meter_scale([1.0, 2.0, 3.0], [0.5, 0.25, 0.25]);
        assert!((k - 6.0 / 1.0).abs() < 1e-12);
        assert_eq!(meter_scale([1.0; 3], [0.0; 3]), 1.0);
        assert_eq!(meter_scale([1.0; 3], [f64::NAN; 3]), 1.0);
    }

    use crate::pixel::{Model, Params, Path};

    fn bw(filter: LensFilter) -> Model {
        let pack = crate::testing::synthetic_pack_bw_plausible();
        let params = Params {
            lens_filter: filter,
            ..Params::new()
        };
        Model::new(&pack, "test_bw", "test_bw_print", &params).unwrap()
    }

    /// The film's log exposure, one layer of the black and white film.
    fn log_e(m: &Model, rgb: [f64; 3]) -> f64 {
        m.expose(rgb)[0]
    }

    const GREY: [f64; 3] = [0.184; 3];
    const RED: [f64; 3] = [0.40, 0.04, 0.03];
    const GREEN: [f64; 3] = [0.05, 0.30, 0.04];
    const BLUE: [f64; 3] = [0.04, 0.05, 0.50];

    /// Through a black and white film, as a photographer counts on: a
    /// red filter darkens blue against red (and a yellow, less so), a
    /// green lightens green against red, a blue lightens blue against
    /// red; and a neutral grey exposes the film as without any.
    #[test]
    fn a_filter_moves_the_colors_and_holds_grey_on_black_and_white() {
        let plain = bw(LensFilter::None);
        let apart = |m: &Model, a, b| log_e(m, a) - log_e(m, b);
        // How much darker `a` turns against `b`, in decades of exposure.
        let darkens = |f: LensFilter, a, b| apart(&plain, a, b) - apart(&bw(f), a, b);
        for f in LensFilter::ALL {
            let m = bw(f);
            let d = log_e(&m, GREY) - log_e(&plain, GREY);
            assert!(d.abs() < 1e-9, "{f:?}: grey moved {d:e}");
            // And it is still one grey: the layers alike.
            let e = m.expose(GREY);
            assert!(e[0] == e[1] && e[1] == e[2], "{f:?} {e:?}");
        }
        let red = darkens(LensFilter::Red, BLUE, RED);
        let yellow = darkens(LensFilter::Yellow, BLUE, RED);
        assert!(red > 0.5, "red on blue: {red}");
        assert!(yellow > 0.05 && yellow < red, "yellow on blue: {yellow}");
        assert!(darkens(LensFilter::Orange, BLUE, RED) > yellow);
        let green = darkens(LensFilter::Green, RED, GREEN);
        assert!(green > 0.2, "green on red: {green}");
        let blue = darkens(LensFilter::Blue, RED, BLUE);
        assert!(blue > 0.5, "blue on red: {blue}");
        // The print follows: red's filter prints the blue sky darker,
        // a negative's print the lighter the less it was exposed.
        let y = |m: &Model| m.render(BLUE, Path::Exact)[1];
        assert!(y(&bw(LensFilter::Red)) < y(&plain), "a red filter's sky");
    }

    /// On a color film the filter tints, the layers' mean exposure to
    /// grey held; none leaves the film's exposure exactly as it was.
    #[test]
    fn a_filter_tints_a_color_film_its_mean_held() {
        let pack = crate::testing::synthetic_pack_in_color();
        let model = |f| {
            let p = Params {
                lens_filter: f,
                ..Params::new()
            };
            Model::new(&pack, "test_film", "test_paper", &p).unwrap()
        };
        let plain = model(LensFilter::None);
        let mean = |v: [f64; 3]| (v[0] + v[1] + v[2]) / 3.0;
        let at = plain.expose_raw(GREY);
        for f in LensFilter::ALL {
            let e = model(f).expose_raw(GREY);
            assert!(
                (mean(e) / mean(at) - 1.0).abs() < 1e-9,
                "{f:?} {e:?} {at:?}"
            );
        }
        // Grey through the red filter: the red-sensitive layer (the
        // first) takes more of it than the blue-sensitive (the third).
        let r = model(LensFilter::Red).expose_raw(GREY);
        assert!(r[0] / at[0] > 1.5 * r[2] / at[2], "{r:?} {at:?}");
        let explicit = Params {
            lens_filter: LensFilter::None,
            ..Params::new()
        };
        let none = Model::new(&pack, "test_film", "test_paper", &explicit).unwrap();
        for c in [GREY, RED, GREEN, BLUE] {
            assert_eq!(none.taps(c, Path::Folded), plain.taps(c, Path::Folded));
        }
    }
}
