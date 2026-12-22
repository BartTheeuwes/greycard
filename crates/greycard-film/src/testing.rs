//! A pack made in code, small enough to reason about: for this crate's
//! tests and for those of the crates that run its model elsewhere (the
//! GPU's), which have no real pack to read.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::curves;
use crate::pack::{CurvesModel, NeutralFilters, Pack, Profile, SpectraTable, layout};
use crate::spectra::{self, BANDS, Illuminant};

/// A small profile in upstream's JSON, the shape a real one has
/// with made-up numbers.
pub fn synthetic_profile(id: &str, film: bool) -> Value {
    let wl: Vec<f64> = (0..BANDS).map(spectra::wavelength).collect();
    let row3 = |i: usize| json!([-(i as f64) * 0.01, -1.0, -2.0]);
    let le: Vec<f64> = (0..16).map(|i| -3.0 + 7.0 * i as f64 / 15.0).collect();
    let dc: Vec<Value> = le
        .iter()
        .map(|l| json!([l + 3.0, l + 3.1, l + 3.2]))
        .collect();
    let layers: Vec<Value> = le
        .iter()
        .map(|_| json!([[0.1, 0.2, 0.3], [0.4, 0.5, 0.6], [0.7, 0.8, 0.9]]))
        .collect();
    // A NaN at the first band, as upstream's data has at the ends.
    let mut cd: Vec<Value> = (0..BANDS).map(row3).collect();
    cd[0] = json!([null, null, null]);
    let mut base: Vec<Value> = (0..BANDS).map(|_| json!(0.1)).collect();
    base[0] = Value::Null;
    json!({
        "metadata": {"version": "0.3.2", "copyright": "test", "created": "2026-01-01", "license": "test"},
        "info": {
            "stock": id, "name": "Test", "type": "negative",
            "support": if film { "film" } else { "paper" },
            "stage": if film { "filming" } else { "printing" },
            "use": "still", "antihalation": "strong",
            "target_print": if film { json!("test_paper") } else { Value::Null },
            "channel_model": "color", "densitometer": "status_M",
            "log_sensitivity_density_over_min": 0.2,
            "reference_illuminant": if film { "D55" } else { "TH-KG3" },
            "viewing_illuminant": "D50",
            "fitted_cmy_midscale_neutral_density": [1, 2, 3]
        },
        "data": {
            "wavelengths": wl,
            "log_sensitivity": (0..BANDS).map(row3).collect::<Vec<_>>(),
            "hanatos2025_adaptation_window_params": if film { json!([430.0, 30.0, 590.0, 70.0]) } else { json!([]) },
            "hanatos2025_adaptation_surface_params": if film { json!([[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]]) } else { json!([]) },
            "channel_density": cd,
            "base_density": base,
            "midscale_neutral_density": vec![0.5; BANDS],
            "log_exposure": le,
            "density_curves": dc,
            "density_curves_layers": layers,
            "density_curves_model": {
                "model_type": "cdfs",
                "centers": [[0.0, 1.0], [0.0, 1.0], [0.0, 1.0]],
                "amplitudes": [[0.5, 0.5], [0.5, 0.5], [0.5, 0.5]],
                "sigmas": [[0.3, 0.3], [0.3, 0.3], [0.3, 0.3]]
            }
        }
    })
}

/// Note in `pack`'s hashes that `part` is `made`, as a read notes a
/// file's: what is kept by the pack's id (the engine's models and
/// matches) is then never another made pack's.
fn note(pack: &mut Pack, part: impl Into<String>, made: &str) {
    pack.hashes.insert(part.into(), made.to_string());
}

/// A pack small enough to reason about: a flat spectral table of
/// 8 by 8 cells (every chromaticity's spectrum is flat, so the film
/// sees every color as grey), a film with three band sensitivities
/// and dyes, and a paper with the same.
pub fn synthetic_pack() -> Pack {
    let film = synthetic_profile("test_film", true);
    let paper = synthetic_profile("test_paper", false);
    let mut film = Profile::from_json(film.to_string().as_bytes(), "test_film").unwrap();
    let mut paper = Profile::from_json(paper.to_string().as_bytes(), "test_paper").unwrap();
    // Three bands of sensitivity and of dye: blue, green, red, as
    // red, green, blue layers and cyan, magenta, yellow dyes.
    let band = |l: usize, c: usize| {
        let center = [61usize, 36, 14][c];
        (-(((l as f64 - center as f64) / 6.0).powi(2))).exp()
    };
    for p in [&mut film, &mut paper] {
        for l in 0..BANDS {
            for c in 0..3 {
                // Scaled so mid grey exposes the film near log 0,
                // on its straight line.
                p.log_sensitivity[l][c] = (band(l, c) + 1e-6).log10() - 0.75;
                p.channel_density[l][c] = band(l, c);
            }
            p.base_density[l] = 0.05;
        }
        p.log_exposure = (0..64).map(|i| -3.0 + 7.0 * i as f64 / 63.0).collect();
        p.density_curves = p
            .log_exposure
            .iter()
            .map(|&x| std::array::from_fn(|_| 0.1 + 2.5 * curves::norm_cdf(x / 1.5)))
            .collect();
        p.density_curves_layers = None;
        p.curves_model = CurvesModel {
            centers: vec![vec![0.0]; 3],
            amplitudes: vec![vec![2.4]; 3],
            sigmas: vec![vec![0.7]; 3],
        };
        p.window = None;
        p.reference_illuminant = Illuminant::Daylight(5500);
        p.viewing_illuminant = Illuminant::Daylight(5000);
    }
    let side = 8;
    let values = vec![1.0f32; side * side * BANDS];
    let spectra =
        SpectraTable::from_npy(&crate::npy::write_f16(&[side, side, BANDS], &values)).unwrap();
    let mut profiles = BTreeMap::new();
    profiles.insert(film.id.clone(), film);
    profiles.insert(paper.id.clone(), paper);
    Pack {
        profiles,
        neutral_filters: NeutralFilters::default(),
        kg3: [1.0; BANDS],
        spectra,
        couplers: None,
        preset_stocks: Default::default(),
        hashes: BTreeMap::new(),
    }
}

/// [`synthetic_pack`] with color in it, for a twin of the model that
/// must read the chromaticity table the right way round: each cell's
/// spectrum leans red with its first index and blue with its second,
/// unevenly, so a lookup with its indices swapped or its border
/// mishandled reads a different exposure. And a slide, `test_slide`,
/// for the positive's couplers.
pub fn synthetic_pack_in_color() -> Pack {
    let mut pack = synthetic_pack();
    let side = 8;
    let bump = |l: usize, center: f64| (-(((l as f64 - center) / 10.0).powi(2))).exp();
    let mut values = Vec::with_capacity(side * side * BANDS);
    for i in 0..side {
        for j in 0..side {
            let (u, v) = (i as f64 / (side - 1) as f64, j as f64 / (side - 1) as f64);
            for l in 0..BANDS {
                let s = 0.3 + 1.5 * u * u * bump(l, 61.0) + 0.8 * v * bump(l, 14.0)
                    - 0.2 * u * v * bump(l, 36.0);
                values.push(s as f32);
            }
        }
    }
    pack.spectra =
        SpectraTable::from_npy(&crate::npy::write_f16(&[side, side, BANDS], &values)).unwrap();
    let mut slide = pack.profiles["test_film"].clone();
    slide.id = "test_slide".to_string();
    slide.polarity = crate::pack::Polarity::Positive;
    slide.density_curves = slide
        .log_exposure
        .iter()
        .map(|&x| std::array::from_fn(|_| 0.1 + 3.0 * curves::norm_cdf(-x / 1.2)))
        .collect();
    pack.profiles.insert(slide.id.clone(), slide);
    note(&mut pack, layout::SPECTRA, "made in color");
    note(&mut pack, "profiles/test_slide.json", "made");
    pack
}

/// [`synthetic_pack_in_color`] with sublayer curves on its films, each
/// dye's normalized curve split 0.5, 0.3, and 0.2 among its sublayers,
/// so a whole frame renders with the grain on: the pack the engine's
/// and the window's tests hand the develop.
pub fn synthetic_pack_for_frames() -> Pack {
    let mut pack = synthetic_pack_in_color();
    for id in ["test_film", "test_slide"] {
        let film = pack.profiles.get_mut(id).expect("made above");
        let norm = curves::normalized(&film.density_curves);
        film.density_curves_layers = Some(
            norm.iter()
                .map(|r| [0.5, 0.3, 0.2].map(|f| r.map(|v| v * f)))
                .collect(),
        );
        note(&mut pack, format!("profiles/{id}.json"), "made in layers");
    }
    pack
}

/// `film` with its grain and glare drawn from another seed: what a
/// fresh draw of the same grain looks like beside the first.
pub fn with_seed(film: &crate::Film, seed: u64) -> crate::Film {
    let mut f = film.clone();
    f.seed = seed;
    f
}

/// A small black and white profile in the shape darktable's pack
/// writes one (darktable-spektrafilm, pack 0.3.3), with made-up
/// numbers: one panchromatic emulsion, its three channels' columns
/// alike; the window, surface, and mid-scale neutral `null`; a
/// `norm_cdfs` model. With `developments`, a family of them (4, 6, and
/// 9 minutes, each denser than the last): the curves, the base, the
/// sublayers, and the model a column or row a time. A `print` is a
/// print film, as Kodak 2302 is; a `slide`, a reversal film whose one
/// development is written widened to three, as Tri-X Reversal's is.
pub fn synthetic_bw_profile(id: &str, kind: BwKind, developments: bool) -> Value {
    let wl: Vec<f64> = (0..BANDS).map(spectra::wavelength).collect();
    // A broad sensitivity from 420 to 650 nm, none past it either way.
    let sens: Vec<Value> = (0..BANDS)
        .map(|l| {
            let nm = spectra::wavelength(l);
            if !(420.0..=650.0).contains(&nm) {
                return json!([null, null, null]);
            }
            let v = -0.6 - ((nm - 540.0) / 120.0).powi(2);
            json!([v, v, v])
        })
        .collect();
    let le: Vec<f64> = (0..64).map(|i| -3.0 + 7.0 * i as f64 / 63.0).collect();
    let times: Vec<f64> = if developments {
        vec![4.0, 6.0, 9.0]
    } else {
        vec![1.0]
    };
    let gain = |k: usize| 2.0 + 0.4 * k as f64;
    let positive = kind == BwKind::Slide;
    let curve = |x: f64, k: usize| {
        let z = if positive { -x / 1.2 } else { x / 1.5 };
        0.05 + gain(k) * curves::norm_cdf(z)
    };
    let row = |f: &dyn Fn(usize) -> f64| -> Value {
        if developments {
            json!((0..times.len()).map(f).collect::<Vec<_>>())
        } else if positive {
            let v = f(0);
            json!([v, v, v])
        } else {
            json!([f(0)])
        }
    };
    let dc: Vec<Value> = le.iter().map(|&x| row(&|k| curve(x, k))).collect();
    let layers: Vec<Value> = le
        .iter()
        .map(|&x| {
            let d = |k: usize| curve(x, k) - 0.05;
            json!([
                row(&|k| 0.5 * d(k)),
                row(&|k| 0.3 * d(k)),
                row(&|k| 0.2 * d(k))
            ])
        })
        .collect();
    let base: Vec<Value> = (0..BANDS)
        .map(|_| {
            if developments {
                json!(
                    (0..times.len())
                        .map(|k| 0.2 + 0.01 * k as f64)
                        .collect::<Vec<_>>()
                )
            } else {
                json!(0.2)
            }
        })
        .collect();
    let model_rows = |f: &dyn Fn(usize) -> f64| -> Vec<Vec<f64>> {
        (0..times.len()).map(|k| vec![f(k)]).collect()
    };
    let print = kind == BwKind::Print;
    json!({
        "metadata": {"version": "0.3.3", "copyright": "test", "created": "2026-01-01", "license": "test"},
        "info": {
            "stock": id, "name": format!("Test {id}"),
            "type": if positive { "positive" } else { "negative" },
            "support": "film",
            "stage": if print { "printing" } else { "filming" },
            "use": "cine", "antihalation": "strong",
            "target_print": Value::Null,
            "channel_model": "bw", "densitometer": "diffuse_visual",
            "log_sensitivity_density_over_min": 1.0,
            "reference_illuminant": "D55",
            "viewing_illuminant": "D50"
        },
        "data": {
            "wavelengths": wl,
            "log_sensitivity": sens,
            "channel_density": (0..BANDS).map(|_| json!([1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0])).collect::<Vec<_>>(),
            "base_density": base,
            "midscale_neutral_density": Value::Null,
            "log_exposure": le,
            "density_curves": dc,
            "density_curves_layers": layers,
            "density_curves_model": {
                "model_type": "norm_cdfs",
                "centers": model_rows(&|_| 0.0),
                "amplitudes": model_rows(&|k| gain(k)),
                "sigmas": model_rows(&|_| if positive { 1.2 } else { 1.5 })
            },
            "development_time": times,
            "hanatos2025_adaptation_window_params": Value::Null,
            "hanatos2025_adaptation_surface_params": Value::Null
        }
    })
}

/// What a [`synthetic_bw_profile`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BwKind {
    Negative,
    Print,
    Slide,
}

/// [`synthetic_pack_for_frames`] with three black and white stocks
/// read from [`synthetic_bw_profile`]: `test_bw`, a negative with a
/// family of developments; `test_bw_print`, a print film with one; and
/// `test_bw_slide`, a reversal film.
pub fn synthetic_pack_bw() -> Pack {
    let mut pack = synthetic_pack_for_frames();
    for (id, kind, family) in [
        ("test_bw", BwKind::Negative, true),
        ("test_bw_print", BwKind::Print, true),
        ("test_bw_slide", BwKind::Slide, false),
    ] {
        let v = synthetic_bw_profile(id, kind, family);
        let p = Profile::from_json(v.to_string().as_bytes(), id).expect("a made profile reads");
        pack.profiles.insert(p.id.clone(), p);
        note(&mut pack, format!("profiles/{id}.json"), "made");
    }
    pack
}

/// A spectral table whose cells are spectra of their own chromaticity,
/// roughly as a real one's are: each cell a blend of three smooth
/// bands (450, 540, and 610 nm, 30 nm deviations) solved to land on
/// the cell's chromaticity, the bands held to no less than none outside
/// their triangle, and scaled to the flat table's X + Y + Z. A red
/// scene color reads a spectrum heavy at the long end, a blue one at
/// the short end: what a filter in front of the lens tells apart.
pub fn plausible_spectra(side: usize) -> SpectraTable {
    let band = |c: f64| -> spectra::Spectrum {
        std::array::from_fn(|l| (-((spectra::wavelength(l) - c) / 30.0).powi(2) / 2.0).exp())
    };
    let bands = [band(450.0), band(540.0), band(610.0)];
    let xyz = bands.map(|b| spectra::xyz(&b));
    // Columns the bands' XYZ.
    let m = std::array::from_fn(|r| std::array::from_fn(|c| xyz[c][r]));
    let to_weights = crate::color::inv(&m);
    let flat = spectra::xyz(&[1.0; BANDS]).iter().sum::<f64>();
    let top = (side - 1) as f64;
    let mut values = Vec::with_capacity(side * side * BANDS);
    for i in 0..side {
        for j in 0..side {
            let [x, y] = crate::upsample::quad2tri([i as f64 / top, j as f64 / top]);
            let w = crate::color::mulv(&to_weights, [x, y, 1.0 - x - y]).map(|v| v.max(0.0));
            let s: spectra::Spectrum =
                std::array::from_fn(|l| 1e-3 + (0..3).map(|k| w[k] * bands[k][l]).sum::<f64>());
            let k = flat / spectra::xyz(&s).iter().sum::<f64>();
            values.extend(s.iter().map(|v| (v * k) as f32));
        }
    }
    SpectraTable::from_npy(&crate::npy::write_f16(&[side, side, BANDS], &values)).unwrap()
}

/// [`synthetic_pack_bw`] on [`plausible_spectra`]: black and white
/// stocks that see a red scene as red light and a blue one as blue.
pub fn synthetic_pack_bw_plausible() -> Pack {
    let mut pack = synthetic_pack_bw();
    pack.spectra = plausible_spectra(24);
    note(&mut pack, layout::SPECTRA, "made plausible");
    pack
}

/// [`synthetic_pack_bw`] with `test_color_paper`, a color paper made to
/// print a neutral as a real one can: broad dyes, cyan, magenta, and
/// yellow, each over its third of the spectrum, and layers whose curves
/// part a little in speed and contrast, so a print balanced at mid grey
/// still drifts warm or cool along the scale, as a real paper's does.
/// The table of neutral filters has nothing for it.
pub fn synthetic_pack_bw_on_color() -> Pack {
    let mut pack = synthetic_pack_bw();
    let mut paper = pack.profiles["test_paper"].clone();
    paper.id = "test_color_paper".to_string();
    let dye = |l: usize, nm: f64| (-((spectra::wavelength(l) - nm) / 45.0).powi(2) / 2.0).exp();
    for l in 0..BANDS {
        paper.channel_density[l] = [dye(l, 650.0), dye(l, 545.0), dye(l, 445.0)];
    }
    paper.curves_model = CurvesModel {
        centers: vec![vec![0.05], vec![0.0], vec![-0.08]],
        amplitudes: vec![vec![2.3], vec![2.4], vec![2.5]],
        sigmas: vec![vec![0.62], vec![0.7], vec![0.8]],
    };
    pack.profiles.insert(paper.id.clone(), paper);
    note(&mut pack, "profiles/test_color_paper.json", "made");
    pack
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No two made packs share an id. The engine keeps a model's parts
    /// and a pairing's match by it, for every test in the process: two
    /// packs under one id print each other's film.
    #[test]
    fn every_made_pack_has_an_id_of_its_own() {
        let ids = [
            ("plain", synthetic_pack()),
            ("in color", synthetic_pack_in_color()),
            ("for frames", synthetic_pack_for_frames()),
            ("black and white", synthetic_pack_bw()),
            ("plausible", synthetic_pack_bw_plausible()),
            ("on color", synthetic_pack_bw_on_color()),
        ]
        .map(|(what, pack)| (what, pack.id()));
        for (i, (a, id)) in ids.iter().enumerate() {
            for (b, other) in &ids[i + 1..] {
                assert_ne!(id, other, "{a} and {b}");
            }
        }
    }
}
