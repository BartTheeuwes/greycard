//! A black and white negative printed on a color paper, which our
//! data's papers all are but one print film: the enlarger's neutral
//! filters for the pair are ours to dial, as a printer would.
//!
//! The pack's table of neutral filters has none for a black and white
//! negative, and upstream's fallback for a pair it lacks (cyan 0,
//! magenta 65, yellow 55) is a color negative's, whose orange mask the
//! magenta and yellow are there to cancel; through a black and white
//! negative's neutral silver it prints warm. So for a black and white
//! negative on a color paper the table lacks, we solve the magenta and
//! the yellow (cyan held at 0, as the table holds it) that print the
//! film's mid grey neutral: the paper's exposure to the enlarger's
//! light through the film at mid grey, normalized as the model
//! normalizes it (the three layers' geometric mean at one), developed
//! on the paper's curves, and scanned under its viewing light, lands
//! on that light's chromaticity, which the output takes to its white.
//! A color negative, or a pair the table holds, keeps the table's or
//! the fallback's filters as ever.

use crate::Error;
use crate::color::{self, RgbSpace};
use crate::curves::{self, Couplers, Curves, FilmDevelop};
use crate::exposure::GREYCARD_GREY_DISPLAY;
use crate::pack::{NEUTRAL_DEFAULT, Pack, Profile};
use crate::parts::{self, Spectral};
use crate::pixel::FILTER_LIMIT;
use crate::spectra::{self, Dichroics};
use crate::upsample::{self, TcTable};

/// The scene grey the print is balanced at, and its luminance in the
/// print: the grey match's own, so the exposure the match then finds
/// is the one the filters were balanced at.
const SCENE_GREY: f64 = 0.18;

/// The steps the solve takes at most.
const STEPS: usize = 60;

/// How far one step moves a filter at most, CC; the print's exposure
/// moves a tenth of that in decades.
const STEP_LIMIT: f64 = 40.0;

/// How far from neutral, in chromaticity, and from the grey's
/// luminance, in decades, the solve stops at; one it cannot bring
/// within [`HELD`] keeps the fallback.
const DONE: f64 = 1e-12;
const HELD: f64 = 1e-7;

/// Whether `film` on `paper` takes our solve: a black and white
/// negative on a color paper.
pub(crate) fn solves(film: &Profile, paper: &Profile) -> bool {
    film.is_bw() && !film.is_slide() && !paper.is_bw()
}

/// The neutral filters, Kodak CC cyan, magenta, and yellow, that print
/// the mid grey of `film`, a black and white negative, neutral on
/// `paper`, a color one, under `lamp`; None where the solve does not
/// land, and the caller keeps the fallback.
///
/// Three unknowns, the magenta, the yellow, and the print's exposure,
/// for three conditions: a scene grey of [`SCENE_GREY`], exposed and
/// developed as the model does at its defaults (the couplers on), and
/// printed through the filters, scans at the viewing light's
/// chromaticity and at the grey match's luminance. A paper's three
/// layers part along the scale, so a balance at another exposure would
/// tint the grey the match then prints.
pub(crate) fn neutral_filters(
    pack: &Pack,
    film: &Profile,
    paper: &Profile,
    lamp: &spectra::Spectrum,
) -> Result<Option<[f64; 3]>, Error> {
    let ref_light = pack.illuminant(film.reference_illuminant)?;
    let ref_xy = upsample::spectrum_xy(&ref_light);
    let mut sens = parts::sensitivity(film);
    if let Some(w) = film.window {
        sens = upsample::windowed_sensitivity(&sens, &upsample::window_erf4(w), &ref_light);
    }
    let tc = TcTable::new(&pack.spectra, &sens, None);
    let input = upsample::input_matrix(RgbSpace::Rec2020, ref_xy);
    let raw = upsample::rgb_to_raw(&tc, &input, [SCENE_GREY; 3]);
    let develop = FilmDevelop::new(
        &film.log_exposure,
        &film.density_curves,
        1.0,
        Some(&Couplers::for_profile(film)),
        film.polarity,
    );
    let density = develop.develop(raw.map(parts::log10_floor));

    let print_curves =
        curves::curves_from_model(&paper.curves_model, &paper.log_exposure, paper.polarity);
    let print = Curves::new(&paper.log_exposure, &print_curves, 1.0);
    let (scan, white) = parts::scan_spectral(pack, paper)?;
    let white = xy(white);
    let target = GREYCARD_GREY_DISPLAY.log10();
    let paper_sens = parts::sensitivity(paper);
    let dichroics = Dichroics::enlarger();

    // How far the print of the grey is from neutral, in chromaticity,
    // and from the target, in decades of luminance, at magenta, yellow,
    // and the paper's mean log exposure `v`.
    let apart = |v: [f64; 3]| -> [f64; 3] {
        let light = dichroics.apply_cc(lamp, [0.0, v[0], v[1]]);
        let logs = Spectral::new(film, &light, &paper_sens)
            .sums(density)
            .map(parts::log10_floor);
        let mean = (logs[0] + logs[1] + logs[2]) / 3.0;
        let xyz = scan.sums(print.density(logs.map(|l| l - mean + v[2])));
        let at = xy(xyz);
        [at[0] - white[0], at[1] - white[1], xyz[1].log10() - target]
    };
    // The largest of the three, infinite for a NaN, which `max` would
    // pass over.
    let norm = |d: [f64; 3]| {
        if d.iter().any(|v| v.is_nan()) {
            f64::INFINITY
        } else {
            d.iter().fold(0.0f64, |a, b| a.max(b.abs()))
        }
    };
    let mut v = [NEUTRAL_DEFAULT[1], NEUTRAL_DEFAULT[2], 0.0];
    let mut now = apart(v);
    for _ in 0..STEPS {
        if norm(now) <= DONE {
            break;
        }
        // Newton's step, its Jacobian by central differences, held to
        // its limit, and halved while it does not bring the print
        // nearer.
        let hs = [0.25, 0.25, 0.0025];
        let cols: [[f64; 3]; 3] = std::array::from_fn(|k| {
            let (mut up, mut down) = (v, v);
            up[k] += hs[k];
            down[k] -= hs[k];
            let (a, b) = (apart(up), apart(down));
            std::array::from_fn(|r| (a[r] - b[r]) / (2.0 * hs[k]))
        });
        let jacobian: color::M3 = std::array::from_fn(|r| std::array::from_fn(|k| cols[k][r]));
        let mut step = color::mulv(&color::inv(&jacobian), now).map(|d| -d);
        if !step.iter().all(|d| d.is_finite()) {
            break;
        }
        let longest = step[0].abs().max(step[1].abs()).max(10.0 * step[2].abs());
        if longest > STEP_LIMIT {
            step = step.map(|d| d * STEP_LIMIT / longest);
        }
        let mut taken = false;
        for _ in 0..30 {
            let tried = [v[0] + step[0], v[1] + step[1], v[2] + step[2]];
            let next = apart(tried);
            if norm(next) < norm(now) {
                (v, now) = (tried, next);
                taken = true;
                break;
            }
            step = step.map(|d| d / 2.0);
        }
        if !taken {
            break;
        }
    }
    let [m, y, _] = v;
    if !(norm(now) <= HELD && m.abs() <= FILTER_LIMIT && y.abs() <= FILTER_LIMIT) {
        log::warn!(
            "film: no neutral filters for {} on {}: {:.1e} from neutral at magenta {m:.1}, \
             yellow {y:.1}; the fallback's",
            film.id,
            paper.id,
            norm(now)
        );
        return Ok(None);
    }
    log::debug!(
        "film: {} on {} prints neutral at magenta {m:.2}, yellow {y:.2} CC",
        film.id,
        paper.id
    );
    Ok(Some([0.0, m, y]))
}

/// A print's scanned XYZ without its chroma: the viewing light's
/// chromaticity, `white` its XYZ, at the print's own Y. In the scan's
/// CIE 1931 XYZ under the paper's viewing light, before the output's
/// matrix, which takes that light to the output's white: the print a
/// grey of its own luminance, whatever the paper's layers do along the
/// scale. NaN stays NaN.
pub(crate) fn mono(xyz: [f64; 3], white: [f64; 3]) -> [f64; 3] {
    let k = xyz[1] / white[1];
    white.map(|w| w * k)
}

fn xy(xyz: [f64; 3]) -> [f64; 2] {
    let s = xyz[0] + xyz[1] + xyz[2];
    [xyz[0] / s, xyz[1] / s]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exposure::{self, GreyMatch};
    use crate::parts::{Scanner, ScannerKey};
    use crate::pixel::{Model, Params, Path};

    /// The grey match's print of `film` on `paper` at greycard's
    /// settings.
    fn matched(pack: &Pack, film: &str, paper: &str) -> Model {
        let base = Params::new();
        let fit = exposure::match_grey(
            pack,
            film,
            paper,
            &base,
            Path::Exact,
            GreyMatch {
                scene: SCENE_GREY,
                display: GREYCARD_GREY_DISPLAY,
            },
        )
        .unwrap();
        Model::new(pack, film, paper, &fit.apply(&base)).unwrap()
    }

    /// CIEDE2000 between an XYZ and the neutral of its lightness, against
    /// `white`.
    fn tint_of(xyz: [f64; 3], white: [f64; 3]) -> f64 {
        let lab = color::xyz_to_lab(xyz, white);
        color::delta_e_2000(lab, [lab[0], 0.0, 0.0])
    }

    /// The most CIEDE2000 between a grey ramp's print and the neutral of
    /// its lightness, in the shadows (scene 6 to 2 stops under mid
    /// grey), the midtones (within 2 stops), and the highlights (2 to 4
    /// over): the print at the grey match's exposure, linear Rec.2020
    /// against its white, on `path`.
    pub(crate) fn tint(m: &Model, path: Path) -> [f64; 3] {
        let to_xyz = RgbSpace::Rec2020.to_xyz();
        let white = color::mulv(&to_xyz, [1.0; 3]);
        let mut worst = [0.0f64; 3];
        for i in 0..=40 {
            let stops = -6.0 + 10.0 * i as f64 / 40.0;
            let out = m.render([SCENE_GREY * 2f64.powf(stops); 3], path);
            let k = match stops {
                s if s < -2.0 => 0,
                s if s <= 2.0 => 1,
                _ => 2,
            };
            worst[k] = worst[k].max(tint_of(color::mulv(&to_xyz, out), white));
        }
        worst
    }

    /// A black and white negative on a color paper prints grey along
    /// the whole scale, on every path: on a paper whose layers part
    /// along the scale, where the fallback's filters printed it 17 to
    /// 20 CIEDE2000 off neutral, and our filters alone 3 to 7 away
    /// from mid grey.
    #[test]
    fn a_black_and_white_negative_prints_grey_on_a_color_paper() {
        let pack = crate::testing::synthetic_pack_bw_on_color();
        let m = matched(&pack, "test_bw", "test_color_paper");
        for path in [Path::Exact, Path::Table, Path::Folded] {
            let t = tint(&m, path);
            eprintln!(
                "{path:?}: shadows {:.3}, midtones {:.3}, highlights {:.3}",
                t[0], t[1], t[2]
            );
            // The output's lightness knee leaves a light grey a trace
            // of its white's chroma, as every stock's.
            assert!(t.iter().all(|v| *v < 0.1), "{path:?} {t:?}");
        }
        // And a picture: grey rises with the light.
        let y = |v: f64| m.render([v; 3], Path::Exact)[1];
        assert!(y(0.5) > 2.0 * y(0.02) && y(0.02) > 0.0);
    }

    /// The filters alone print the grey match's mid grey neutral, before
    /// its chroma is dropped: the print's density there, scanned as a
    /// color print, sits on the viewing light.
    #[test]
    fn the_filters_print_mid_grey_neutral() {
        let pack = crate::testing::synthetic_pack_bw_on_color();
        let (f, p) = (
            &pack.profiles["test_bw"],
            &pack.profiles["test_color_paper"],
        );
        assert!(solves(f, p));
        let lamp = pack
            .illuminant(crate::spectra::Illuminant::TungstenKg3)
            .unwrap();
        let cc = neutral_filters(&pack, f, p, &lamp)
            .unwrap()
            .expect("it lands");
        assert!(cc[0] == 0.0 && cc[1] != NEUTRAL_DEFAULT[1], "{cc:?}");
        let m = matched(&pack, "test_bw", "test_color_paper");
        let key = ScannerKey::of("test_bw", "test_color_paper", &Params::new());
        assert!(!key.mono);
        let color = Scanner::new(&pack, &key).unwrap();
        let cmy = m.taps([SCENE_GREY; 3], Path::Exact).cmy_print;
        let de = tint_of(color.xyz(cmy), color.view_xyz);
        assert!(de < 0.05, "{de}");
        // The fallback's filters were far off it.
        let mut fallback = pack.clone();
        fallback.neutral_filters = crate::pack::NeutralFilters::from_json(
            serde_json::json!({"test_color_paper": {"TH-KG3": {"test_bw": NEUTRAL_DEFAULT}}})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        let cmy = matched(&fallback, "test_bw", "test_color_paper")
            .taps([SCENE_GREY; 3], Path::Exact)
            .cmy_print;
        assert!(tint_of(color.xyz(cmy), color.view_xyz) > 5.0);
    }

    /// Only a black and white negative on a color paper is ours: a
    /// color film, a slide, or a black and white print film keeps its
    /// filters and its chroma.
    #[test]
    fn only_a_black_and_white_negative_on_color_paper_is_ours() {
        let pack = crate::testing::synthetic_pack_bw_on_color();
        let p = |id: &str| &pack.profiles[id];
        assert!(solves(p("test_bw"), p("test_paper")));
        assert!(!solves(p("test_bw"), p("test_bw_print")));
        assert!(!solves(p("test_bw_slide"), p("test_paper")));
        assert!(!solves(p("test_film"), p("test_paper")));
        assert!(!solves(p("test_film"), p("test_color_paper")));
        assert_eq!(mono([2.0, 1.0, 0.5], [0.9, 1.0, 1.1]), [0.9, 1.0, 1.1]);
    }
}
