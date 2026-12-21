//! How film's grain follows the tone of the picture: where it is
//! strongest, and how much of it is left in the shadows and the
//! highlights. The figures `greycard-render`'s grain quality harness
//! sets its Tonal band from (`PEAK_TONE`, `END_TONES`, and `ENDS`
//! there; the note `docs/notes/1006-grain-rendering-quality.md`), and the
//! check that film printed meets that band.
//!
//! The grain is measured as the harness measures it: the standard
//! deviation of the luma of the sRGB-encoded output, at the encoded
//! greys of its patches. Each stock is printed (a slide scanned) at
//! the grey match greycard's Film section uses, and its grain on the
//! negative carried to the output through the print and the scan: per
//! layer, the output's change with that layer's density, times the
//! layer's granularity. The three layers of a color film grain
//! independently, so they add in quadrature; a black and white film's
//! one emulsion adds as one.
//!
//! The granularity comes two ways:
//!
//! - From the datasheet, where one gives it against the exposure: the
//!   Diffuse rms Granularity Curves of Kodak VISION3 50D (5203) and
//!   500T (5219), read off the sheets ([`SHEETS`]), each with the
//!   sheet's own density curves, so density and granularity are
//!   Kodak's own pair.
//! - From the model's grain ([`greycard_film::grain`], spektrafilm's
//!   particle model), on flat frames, for every stock: the stocks'
//!   sheets give one granularity, at a density of 1.0, which says
//!   nothing about the tone. Checked against the sheets on the two
//!   VISION3 stocks, and at two settings of its uniformity.
//!
//! What the pack lacks is left out or stood in for, and said so: the
//! cine print films' projector lamp (they are left out), and the
//! tungsten films' taking light (a 3200 K black body).
//!
//! # The data it reads
//!
//! Film profiles, none of them in this repository (they are CC BY-SA,
//! fetched, never shipped). Two variables say where they are:
//!
//! - `GREYCARD_FILM_DATA`, needed: the spektrafilm pack every film test
//!   reads ([`greycard_film::SPEKTRAFILM`]), the folder that holds its
//!   `profiles/`, `filters/`, and `luts/`. Either greycard's own
//!   download (Settings, Film, Download), which keeps it in the cache
//!   folder as `greycard/film/spektrafilm-3bb2c2d`; or upstream's
//!   `src/spektrafilm/data` at commit 3bb2c2d, in a checkout of
//!   <https://github.com/andreavolpato/spektrafilm>.
//! - `GREYCARD_FILM_EXTRA`, optional: more folders of profiles, as a
//!   path list (`:` between them, `;` on Windows), each a folder of
//!   profile JSON or one holding a `profiles/` folder. A stock the pack
//!   has already is not read again. The black and white stocks come
//!   from here. darktable-spektrafilm's Double-X and its 2302 print
//!   film ([`greycard_film::SPEKTRAFILM_BW`]) come with the same
//!   download, beside the pack as `darktable-spektrafilm-b15cfe1`; or
//!   they are `packs/0.3.3/profiles` at commit b15cfe1 of
//!   <https://github.com/darktable-org/darktable-spektrafilm>. Negs'
//!   black and white stocks and its Multigrade paper (`data/profiles`
//!   at commit d3d6a6e of <https://github.com/noahhaasis/negs>) want a
//!   reader that takes one-channel rows, which pull request 786 brings;
//!   until it lands, they are skipped, and said so.
//!
//! The cache folder is `$XDG_CACHE_HOME` when that is set, else the
//! platform's: `~/.cache` on Linux, `~/Library/Caches` on macOS,
//! `%LOCALAPPDATA%` on Windows. Without `GREYCARD_FILM_EXTRA` the test
//! measures color film alone. Ignored, and failing without the pack.
//! With greycard's download, on Linux:
//!
//!     C=~/.cache/greycard/film
//!     GREYCARD_FILM_DATA=$C/spektrafilm-3bb2c2d \
//!     GREYCARD_FILM_EXTRA=$C/darktable-spektrafilm-b15cfe1 \
//!     cargo test --release -p greycard-film --test grain_tone -- --ignored --nocapture

use std::path::PathBuf;

use greycard_film::color::RgbSpace;
use greycard_film::exposure::{self, GREYCARD_GREY_DISPLAY, GreyMatch};
use greycard_film::frame::SpatialParams;
use greycard_film::grain::GrainParams;
use greycard_film::spatial::{Plane, Rect};
use greycard_film::{DATA_ENV, Film, Illuminant, Model, Pack, Params, Path, Profile};
use rayon::prelude::*;

const EXTRA_ENV: &str = "GREYCARD_FILM_EXTRA";

/// The paper the sheets and the model are compared on, on the negative.
const PAPER: &str = "kodak_portra_endura";

/// The harness's patches, encoded greys (`grain_quality::GREYS`).
const GREYS: [f64; 11] = [0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95];

/// The harness's Tonal band (`grain_quality`'s `PEAK_TONE`, `END_TONES`,
/// `ENDS`, and `MONOTONE_SLACK`), copied: this crate cannot depend on
/// `greycard-render`. The test checks that film printed meets it.
const PEAK_TONE: (f64, f64) = (0.25, 0.7);
const END_TONES: (usize, usize) = (1, 8);
const ENDS: (f64, f64) = (0.15, 0.65);
const MONOTONE_SLACK: f64 = 0.03;

/// The harness's luma, on the encoded value.
fn luma(c: [f64; 3]) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The film's pixel pitch for the model's grain: a 6000-pixel frame on
/// 35 mm, as the harness's frame.
const PIXEL_UM: f64 = 6.0;

/// The flat frame the model's grain is measured on, and the margin left
/// out of it for the blurs' edges.
const SIDE: usize = 160;
const MARGIN: usize = 16;

/// A datasheet's Diffuse rms Granularity Curves, read off its vector
/// drawing: per row, log relative exposure `0.1 + 0.1 * i`, each
/// layer's density (D-min included, as drawn) and its sigma D (the
/// sheet's right scale: rms granularity over 1000, 48 µm aperture),
/// red, green, blue.
struct Sheet {
    stock: &'static str,
    /// Where the curves were read, printed with them.
    source: &'static str,
    density: &'static [[f64; 3]],
    sigma: &'static [[f64; 3]],
}

/// Read with poppler's `pdftocairo -svg` from the sheets' drawn curves
/// and axes: the exposure and density axes from their frames and ticks;
/// the 500T's granularity axis from its drawn ticks (within 0.3%), the
/// 50D's from its labels, which have no ticks (within 3%; its 0.01
/// label sits 2 points off the scale the others fit, and is left out).
const SHEETS: [Sheet; 2] = [
    Sheet {
        stock: "kodak_vision3_500t",
        source: "Kodak, KODAK VISION3 500T Color Negative Film 5219/7219, \
                 publication H-1-5219t, November 2007, Diffuse rms Granularity Curves",
        density: &[
            [0.212, 0.599, 0.897],
            [0.213, 0.600, 0.902],
            [0.213, 0.600, 0.902],
            [0.213, 0.600, 0.900],
            [0.213, 0.600, 0.899],
            [0.214, 0.602, 0.902],
            [0.216, 0.605, 0.908],
            [0.219, 0.609, 0.917],
            [0.224, 0.615, 0.929],
            [0.232, 0.624, 0.946],
            [0.245, 0.640, 0.970],
            [0.263, 0.664, 0.999],
            [0.292, 0.701, 1.036],
            [0.334, 0.751, 1.078],
            [0.382, 0.808, 1.127],
            [0.438, 0.873, 1.184],
            [0.495, 0.940, 1.244],
            [0.549, 1.003, 1.305],
            [0.597, 1.063, 1.366],
            [0.646, 1.125, 1.427],
            [0.699, 1.194, 1.490],
            [0.753, 1.265, 1.553],
            [0.808, 1.334, 1.614],
            [0.863, 1.399, 1.671],
            [0.918, 1.463, 1.729],
            [0.971, 1.519, 1.788],
            [1.024, 1.571, 1.845],
            [1.080, 1.627, 1.906],
            [1.139, 1.683, 1.968],
            [1.198, 1.740, 2.028],
            [1.251, 1.795, 2.083],
            [1.302, 1.852, 2.137],
            [1.357, 1.916, 2.197],
            [1.414, 1.989, 2.264],
            [1.468, 2.061, 2.328],
            [1.517, 2.127, 2.385],
            [1.562, 2.190, 2.438],
            [1.609, 2.251, 2.494],
            [1.657, 2.310, 2.549],
            [1.705, 2.367, 2.603],
            [1.750, 2.420, 2.656],
            [1.792, 2.469, 2.704],
            [1.831, 2.514, 2.749],
            [1.865, 2.554, 2.791],
            [1.896, 2.590, 2.829],
            [1.923, 2.621, 2.861],
            [1.948, 2.649, 2.890],
            [1.970, 2.674, 2.918],
            [1.989, 2.695, 2.945],
        ],
        sigma: &[
            [0.00550, 0.00746, 0.02732],
            [0.00546, 0.00753, 0.02733],
            [0.00546, 0.00756, 0.02750],
            [0.00549, 0.00753, 0.02776],
            [0.00554, 0.00756, 0.02796],
            [0.00558, 0.00767, 0.02780],
            [0.00565, 0.00790, 0.02767],
            [0.00591, 0.00829, 0.02801],
            [0.00638, 0.00889, 0.02882],
            [0.00696, 0.00968, 0.02967],
            [0.00771, 0.01085, 0.03035],
            [0.00854, 0.01221, 0.03096],
            [0.00936, 0.01322, 0.03128],
            [0.01017, 0.01386, 0.03148],
            [0.01060, 0.01389, 0.03132],
            [0.01020, 0.01295, 0.03063],
            [0.00943, 0.01163, 0.02956],
            [0.00873, 0.01067, 0.02797],
            [0.00802, 0.00990, 0.02589],
            [0.00746, 0.00936, 0.02400],
            [0.00720, 0.00917, 0.02247],
            [0.00705, 0.00908, 0.02120],
            [0.00683, 0.00873, 0.02029],
            [0.00657, 0.00814, 0.01979],
            [0.00634, 0.00766, 0.01943],
            [0.00617, 0.00737, 0.01930],
            [0.00606, 0.00719, 0.01929],
            [0.00610, 0.00718, 0.01941],
            [0.00628, 0.00734, 0.01959],
            [0.00646, 0.00756, 0.01983],
            [0.00650, 0.00780, 0.02008],
            [0.00648, 0.00806, 0.02027],
            [0.00639, 0.00823, 0.02035],
            [0.00621, 0.00834, 0.02027],
            [0.00605, 0.00836, 0.02014],
            [0.00605, 0.00823, 0.02006],
            [0.00607, 0.00804, 0.01990],
            [0.00600, 0.00789, 0.01918],
            [0.00588, 0.00779, 0.01796],
            [0.00575, 0.00766, 0.01682],
            [0.00562, 0.00741, 0.01600],
            [0.00549, 0.00717, 0.01527],
            [0.00541, 0.00696, 0.01459],
            [0.00538, 0.00682, 0.01394],
            [0.00533, 0.00666, 0.01329],
            [0.00524, 0.00640, 0.01263],
            [0.00515, 0.00615, 0.01198],
            [0.00519, 0.00599, 0.01142],
            [0.00536, 0.00591, 0.01089],
        ],
    },
    Sheet {
        stock: "kodak_vision3_50d",
        source: "Kodak, KODAK VISION3 50D Color Negative Film 5203/7203, \
                 publication H-1-5203t, July 2015, Diffuse rms Granularity Curves",
        density: &[
            [0.179, 0.616, 0.906],
            [0.179, 0.617, 0.907],
            [0.179, 0.617, 0.908],
            [0.180, 0.617, 0.909],
            [0.180, 0.617, 0.910],
            [0.181, 0.619, 0.916],
            [0.182, 0.620, 0.922],
            [0.186, 0.625, 0.936],
            [0.192, 0.635, 0.959],
            [0.199, 0.645, 0.982],
            [0.228, 0.688, 1.030],
            [0.258, 0.730, 1.077],
            [0.300, 0.778, 1.124],
            [0.355, 0.830, 1.170],
            [0.410, 0.882, 1.216],
            [0.466, 0.938, 1.265],
            [0.521, 0.994, 1.313],
            [0.575, 1.051, 1.365],
            [0.627, 1.109, 1.421],
            [0.680, 1.167, 1.477],
            [0.732, 1.228, 1.534],
            [0.784, 1.288, 1.591],
            [0.837, 1.347, 1.651],
            [0.890, 1.405, 1.716],
            [0.943, 1.462, 1.780],
            [0.996, 1.519, 1.840],
            [1.049, 1.576, 1.901],
            [1.105, 1.639, 1.961],
            [1.163, 1.706, 2.022],
            [1.222, 1.774, 2.083],
            [1.278, 1.837, 2.139],
            [1.335, 1.901, 2.194],
            [1.391, 1.964, 2.250],
            [1.447, 2.025, 2.306],
            [1.503, 2.086, 2.361],
            [1.558, 2.144, 2.419],
            [1.613, 2.202, 2.476],
            [1.665, 2.259, 2.531],
            [1.714, 2.313, 2.585],
            [1.764, 2.368, 2.638],
            [1.803, 2.413, 2.680],
            [1.842, 2.459, 2.722],
            [1.875, 2.497, 2.757],
            [1.903, 2.528, 2.784],
            [1.930, 2.558, 2.812],
            [1.948, 2.577, 2.829],
            [1.965, 2.596, 2.847],
            [1.979, 2.612, 2.861],
            [1.990, 2.623, 2.872],
        ],
        sigma: &[
            [0.00210, 0.00198, 0.00363],
            [0.00213, 0.00204, 0.00376],
            [0.00218, 0.00213, 0.00399],
            [0.00226, 0.00226, 0.00432],
            [0.00235, 0.00240, 0.00469],
            [0.00239, 0.00243, 0.00550],
            [0.00243, 0.00246, 0.00646],
            [0.00267, 0.00278, 0.00782],
            [0.00314, 0.00350, 0.00976],
            [0.00370, 0.00440, 0.01218],
            [0.00463, 0.00528, 0.01209],
            [0.00578, 0.00634, 0.01200],
            [0.00644, 0.00670, 0.01144],
            [0.00639, 0.00623, 0.01048],
            [0.00635, 0.00579, 0.00960],
            [0.00572, 0.00559, 0.00991],
            [0.00515, 0.00540, 0.01023],
            [0.00489, 0.00523, 0.01044],
            [0.00490, 0.00507, 0.01055],
            [0.00490, 0.00492, 0.01065],
            [0.00488, 0.00488, 0.01032],
            [0.00486, 0.00484, 0.00999],
            [0.00483, 0.00475, 0.00968],
            [0.00481, 0.00462, 0.00939],
            [0.00478, 0.00449, 0.00911],
            [0.00485, 0.00450, 0.00886],
            [0.00491, 0.00452, 0.00862],
            [0.00488, 0.00458, 0.00860],
            [0.00475, 0.00470, 0.00879],
            [0.00462, 0.00481, 0.00898],
            [0.00449, 0.00480, 0.00883],
            [0.00437, 0.00478, 0.00869],
            [0.00422, 0.00481, 0.00859],
            [0.00405, 0.00490, 0.00853],
            [0.00388, 0.00498, 0.00846],
            [0.00377, 0.00494, 0.00815],
            [0.00365, 0.00490, 0.00785],
            [0.00353, 0.00480, 0.00751],
            [0.00339, 0.00463, 0.00713],
            [0.00326, 0.00448, 0.00678],
            [0.00310, 0.00420, 0.00655],
            [0.00296, 0.00394, 0.00632],
            [0.00284, 0.00381, 0.00611],
            [0.00275, 0.00382, 0.00590],
            [0.00266, 0.00382, 0.00571],
            [0.00256, 0.00381, 0.00529],
            [0.00247, 0.00380, 0.00490],
            [0.00245, 0.00366, 0.00473],
            [0.00249, 0.00341, 0.00477],
        ],
    },
];

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// The pack, with every profile the extra directories hold that it
/// does not.
fn pack() -> Pack {
    let Some(data) = var(DATA_ENV) else {
        panic!("{DATA_ENV} names no pack directory");
    };
    let mut pack = Pack::open(&data).unwrap();
    for dir in std::env::var_os(EXTRA_ENV)
        .map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let dir = if dir.join("profiles").is_dir() {
            dir.join("profiles")
        } else {
            dir
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        for f in files {
            let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
            if pack.profiles.contains_key(&stem) {
                continue;
            }
            match Profile::from_json(&std::fs::read(&f).unwrap(), &stem) {
                Ok(p) => {
                    pack.profiles.insert(p.id.clone(), p);
                }
                Err(e) => eprintln!("{}: not read: {e}", f.display()),
            }
        }
    }
    // The tungsten-balanced films name colour-science's "Incandescent"
    // light, which this crate has no table for: a 3200 K black body,
    // the light they are balanced for, stands in. The light only
    // places the film's exposure; the grain is read against the
    // output's tone.
    let lights: Vec<String> = pack
        .profiles
        .values()
        .filter(|p| p.reference_illuminant == Illuminant::Incandescent)
        .map(|p| p.id.clone())
        .collect();
    for id in lights {
        println!("{id}: its taking light is a 3200 K black body here");
        pack.profiles.get_mut(&id).unwrap().reference_illuminant = Illuminant::BlackBody(3200.0);
    }
    pack
}

/// The film printed on `print` (or scanned), at greycard's grey match,
/// sRGB out and encoded, on the exact path.
fn params(pack: &Pack, film: &str, print: &str, scan: bool) -> Option<Params> {
    let base = Params {
        output: RgbSpace::Srgb,
        output_encode: true,
        scan_film: scan,
        ..Params::new()
    };
    let fit = match exposure::match_grey(
        pack,
        film,
        print,
        &base,
        Path::Exact,
        GreyMatch {
            scene: 0.18,
            display: GREYCARD_GREY_DISPLAY,
        },
    ) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{film} on {print}: no grey match: {e}");
            return None;
        }
    };
    if !fit.reached {
        eprintln!("{film} on {print}: the grey match did not reach");
        return None;
    }
    Some(fit.apply(&base))
}

/// The output of a film's density above its base.
fn output(m: &Model, d: [f64; 3]) -> [f64; 3] {
    if m.is_printed() {
        m.scan(m.develop_print(m.enlarge(d, Path::Exact)), Path::Exact)
    } else {
        m.scan(d, Path::Exact)
    }
}

/// The output's luma and its change with each layer's density.
fn tone_and_slopes(m: &Model, d: [f64; 3]) -> (f64, [f64; 3]) {
    const H: f64 = 1e-3;
    let slopes = std::array::from_fn(|c| {
        let mut up = d;
        let mut down = d;
        up[c] += H;
        down[c] -= H;
        (luma(output(m, up)) - luma(output(m, down))) / (2.0 * H)
    });
    (luma(output(m, d)), slopes)
}

/// The luma's deviation from the layers' sigma D: independent layers
/// in quadrature, one emulsion as one.
fn carried(slopes: [f64; 3], sigma: [f64; 3], mono: bool) -> f64 {
    if mono {
        (0..3).map(|c| slopes[c] * sigma[c]).sum::<f64>().abs()
    } else {
        (0..3)
            .map(|c| (slopes[c] * sigma[c]).powi(2))
            .sum::<f64>()
            .sqrt()
    }
}

/// The model's grain on a flat frame at a log exposure: each layer's
/// density's standard deviation, its mean, over the frame less its
/// margin.
fn model_sigma(film: &Film, log_e: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let r = Rect::new(0, 0, SIDE, SIDE);
    let planes: [Plane; 3] = std::array::from_fn(|c| Plane {
        rect: r,
        data: vec![log_e[c] as f32; r.len()],
    });
    let d = film.develop(&planes, SIDE, SIDE, r, 1);
    let mut sd = [0.0; 3];
    let mut mean = [0.0; 3];
    for c in 0..3 {
        let (mut n, mut s, mut ss) = (0.0, 0.0, 0.0);
        for y in MARGIN..SIDE - MARGIN {
            for x in MARGIN..SIDE - MARGIN {
                let v = d[c].at(x, y) as f64;
                n += 1.0;
                s += v;
                ss += v * v;
            }
        }
        mean[c] = s / n;
        sd[c] = (ss / n - (s / n).powi(2)).max(0.0).sqrt();
    }
    (sd, mean)
}

/// One point of a tone curve: the output's luma, the grain's deviation
/// there, and the layers' density and sigma D behind it.
#[derive(Clone, Copy, Debug)]
struct Point {
    tone: f64,
    sd: f64,
    density: [f64; 3],
    sigma: [f64; 3],
}

/// The scene greys a curve is walked over: 0.18 times two to -12 to
/// +8 stops, a quarter stop apart.
fn scene() -> Vec<f64> {
    (0..=80)
        .map(|i| 0.18 * 2f64.powf(-12.0 + 0.25 * i as f64))
        .collect()
}

/// A film's curve with the model's grain, the grain's uniformity
/// `uniformity` (None for the default).
fn model_curve(
    pack: &Pack,
    film: &str,
    params: &Params,
    print: &str,
    uniformity: Option<[f64; 3]>,
) -> Vec<Point> {
    let m = Model::new(pack, film, print, params).unwrap();
    let profile = &pack.profiles[film];
    let grain = GrainParams {
        uniformity: uniformity.unwrap_or(GrainParams::default().uniformity),
        ..GrainParams::default()
    };
    let sp = SpatialParams {
        seed: 2026,
        grain: Some(grain),
        ..SpatialParams::off(PIXEL_UM)
    };
    let f = Film::with_model(m.clone(), profile, params, &sp).unwrap();
    let mono = profile.is_bw();
    scene()
        .par_iter()
        .map(|g| {
            let log_e = m.expose([*g; 3]);
            let (sigma, _) = model_sigma(&f, log_e);
            let d = m.develop(log_e);
            let (tone, slopes) = tone_and_slopes(&m, d);
            Point {
                tone,
                sd: carried(slopes, sigma, mono),
                density: d,
                sigma,
            }
        })
        .collect()
}

/// A VISION3 stock's curve with the sheet's own densities and
/// granularity: each row's densities less the sheet's D-min, printed.
fn sheet_curve(pack: &Pack, sheet: &Sheet, params: &Params, print: &str) -> Vec<Point> {
    let m = Model::new(pack, sheet.stock, print, params).unwrap();
    let dmin: [f64; 3] =
        std::array::from_fn(|c| sheet.density.iter().map(|r| r[c]).fold(f64::MAX, f64::min));
    sheet
        .density
        .iter()
        .zip(sheet.sigma)
        .map(|(row, sigma)| {
            let d = std::array::from_fn(|c| row[c] - dmin[c]);
            let (tone, slopes) = tone_and_slopes(&m, d);
            Point {
                tone,
                sd: carried(slopes, *sigma, false),
                density: d,
                sigma: *sigma,
            }
        })
        .collect()
}

/// The Tonal figures of a curve, as the harness reads them, at its
/// greys: the deviation at each (None where the output does not reach
/// that grey), where it peaks, the shares of the peak at the end greys,
/// and whether it is one hump.
struct Figures {
    at: [Option<f64>; 11],
    peak: f64,
    /// The finer peak, along the curve itself.
    peak_fine: f64,
    ends: (Option<f64>, Option<f64>),
    one_hump: bool,
    reach: (f64, f64),
}

fn figures(curve: &[Point]) -> Figures {
    let mut pts: Vec<(f64, f64)> = curve
        .iter()
        .filter(|p| p.tone.is_finite() && p.sd.is_finite())
        .map(|p| (p.tone, p.sd))
        .collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9);
    let interp = |t: f64| -> Option<f64> {
        let i = pts.partition_point(|p| p.0 < t);
        if i == 0 || i == pts.len() {
            return None;
        }
        let (a, b) = (pts[i - 1], pts[i]);
        Some(a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0))
    };
    let at: [Option<f64>; 11] = std::array::from_fn(|i| interp(GREYS[i]));
    let (top, peak) = at
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .fold((0, 0.0), |a, (i, v)| if v > a.1 { (i, v) } else { a });
    let peak_fine = pts
        .iter()
        .filter(|p| p.0 >= GREYS[0] && p.0 <= GREYS[10])
        .fold((0.0, 0.0), |a, p| if p.1 > a.1 { (p.0, p.1) } else { a })
        .0;
    let slack = MONOTONE_SLACK * peak;
    let reached: Vec<(usize, f64)> = at
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .collect();
    let one_hump = reached.windows(2).all(|w| {
        let ((i, a), (_, b)) = (w[0], w[1]);
        if i < top {
            b >= a - slack
        } else {
            b <= a + slack
        }
    });
    Figures {
        at,
        peak: GREYS[top],
        peak_fine,
        ends: (
            at[END_TONES.0].map(|v| v / peak),
            at[END_TONES.1].map(|v| v / peak),
        ),
        one_hump,
        reach: (pts[0].0, pts[pts.len() - 1].0),
    }
}

fn row(name: &str, f: &Figures) -> String {
    let top = f.at.iter().flatten().fold(0.0, |a: f64, b| a.max(*b));
    let shape: Vec<String> =
        f.at.iter()
            .map(|v| v.map_or("  -  ".into(), |v| format!("{:.2}", v / top)))
            .collect();
    let end = |v: Option<f64>| v.map_or("  -  ".into(), |v| format!("{v:.2}"));
    format!(
        "{name:<52} peak {:.1} ({:.2}), at {} {} and {} {}{}; reach {:.3} to {:.3}; {}",
        f.peak,
        f.peak_fine,
        GREYS[END_TONES.0],
        end(f.ends.0),
        GREYS[END_TONES.1],
        end(f.ends.1),
        if f.one_hump { "" } else { ", not one hump" },
        f.reach.0,
        f.reach.1,
        shape.join(" ")
    )
}

/// Whether a curve meets the harness's Tonal band where the output
/// reaches.
fn within_band(f: &Figures) -> bool {
    let inside = |v: Option<f64>| v.is_none_or(|v| v >= ENDS.0 && v <= ENDS.1);
    f.peak >= PEAK_TONE.0
        && f.peak <= PEAK_TONE.1
        && inside(f.ends.0)
        && inside(f.ends.1)
        && f.one_hump
}

/// The sigma D of a curve at each density in `ds`, by layer,
/// interpolated along the curve as the layer's density rises; None
/// beyond it.
fn sigma_at(curve: &[Point], c: usize, ds: &[f64]) -> Vec<Option<f64>> {
    let mut pts: Vec<(f64, f64)> = curve.iter().map(|p| (p.density[c], p.sigma[c])).collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    ds.iter()
        .map(|&d| {
            let i = pts.partition_point(|p| p.0 < d);
            if i == 0 || i == pts.len() {
                return None;
            }
            let (a, b) = (pts[i - 1], pts[i]);
            if b.0 - a.0 < 1e-12 {
                return Some(a.1);
            }
            Some(a.1 + (b.1 - a.1) * (d - a.0) / (b.0 - a.0))
        })
        .collect()
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn film_grain_follows_the_tone() {
    let pack = pack();
    let p = |id: &str| &pack.profiles[id];
    let negatives: Vec<&str> = pack
        .profiles
        .values()
        .filter(|p| p.is_film() && !p.is_slide())
        .map(|p| p.id.as_str())
        .collect();
    let slides: Vec<&str> = pack
        .profiles
        .values()
        .filter(|p| p.is_slide())
        .map(|p| p.id.as_str())
        .collect();
    // The cine print films are viewed under a projector lamp this
    // crate has no table for, so they are left out.
    let prints = |bw: bool| -> Vec<&str> {
        pack.profiles
            .values()
            .filter(|p| p.is_print() && p.is_bw() == bw)
            .filter(|p| pack.illuminant(p.viewing_illuminant).is_ok())
            .map(|p| p.id.as_str())
            .collect()
    };
    let (color_prints, bw_prints) = (prints(false), prints(true));
    println!(
        "negatives {negatives:?}\nslides {slides:?}\ncolor prints {color_prints:?}\nblack and white prints {bw_prints:?}"
    );

    // 1. The model's grain against the sheets', on the negative: each
    // layer's sigma D at a few densities above D-min, as a share of its
    // sigma D at 1.0 (the one the stocks' sheets give).
    println!("\n==== Sigma D against density, a share of sigma D at 1.0 ====");
    let ds = [0.05, 0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5];
    println!("{:<44} density {ds:?}", "");
    for sheet in SHEETS.iter().filter(|s| !s.density.is_empty()) {
        let print = PAPER;
        let params = params(&pack, sheet.stock, print, false).unwrap();
        let curves = [
            ("sheet", sheet_curve(&pack, sheet, &params, print)),
            (
                "model",
                model_curve(&pack, sheet.stock, &params, print, None),
            ),
            (
                "model, uniformity 0.9",
                model_curve(&pack, sheet.stock, &params, print, Some([0.9; 3])),
            ),
            (
                "model, uniformity 0.999",
                model_curve(&pack, sheet.stock, &params, print, Some([0.999; 3])),
            ),
        ];
        println!("{}: {}", sheet.stock, sheet.source);
        for (name, curve) in &curves {
            println!(
                "{}",
                row(
                    &format!("{}, {name}, on {print}", sheet.stock),
                    &figures(curve)
                )
            );
        }
        for (name, curve) in &curves {
            for (c, layer) in ["red", "green", "blue"].iter().enumerate() {
                let s = sigma_at(curve, c, &ds);
                let one = s[5].unwrap();
                let cells: Vec<String> = s
                    .iter()
                    .map(|v| v.map_or(" -  ".into(), |v| format!("{:.2}", v / one)))
                    .collect();
                println!(
                    "{:<44} {}",
                    format!("{}, {name}, {layer}", sheet.stock),
                    cells.join("  ")
                );
            }
        }
    }

    // 2. The Tonal figures, the sheets' and the model's, on every print.
    println!("\n==== Tonal: the grain's deviation at the harness's greys ====");
    println!(
        "peak: the grey it peaks at (along the curve); then the shares of the peak at the end greys;"
    );
    println!(
        "reach: the darkest and lightest output; then the deviation at each grey, a share of the peak's.\n"
    );
    // Each group: its name, and its curves' figures.
    let mut groups: Vec<(String, Vec<(String, Figures)>)> = Vec::new();
    let mut sheets = Vec::new();
    for sheet in SHEETS.iter().filter(|s| !s.density.is_empty()) {
        for print in &color_prints {
            let Some(params) = params(&pack, sheet.stock, print, false) else {
                continue;
            };
            let f = figures(&sheet_curve(&pack, sheet, &params, print));
            sheets.push((format!("{} on {print}, sheet", sheet.stock), f));
        }
    }
    groups.push(("color negatives, the sheets' grain".into(), sheets));
    let mut color = Vec::new();
    let mut bw: Vec<(String, Vec<(String, Figures)>)> = bw_prints
        .iter()
        .map(|p| (p.to_string(), Vec::new()))
        .collect();
    for film in &negatives {
        let mono = p(film).is_bw();
        let papers = if mono { &bw_prints } else { &color_prints };
        for (k, print) in papers.iter().enumerate() {
            let Some(params) = params(&pack, film, print, false) else {
                continue;
            };
            let f = figures(&model_curve(&pack, film, &params, print, None));
            let name = format!("{film} on {print}");
            if mono {
                bw[k].1.push((name, f));
            } else {
                color.push((name, f));
            }
        }
    }
    groups.push(("color negatives, the model's grain".into(), color));
    for (paper, fs) in bw {
        groups.push((
            format!("black and white negatives on {paper}, the model's grain"),
            fs,
        ));
    }
    let mut scanned = Vec::new();
    for film in &slides {
        let print = color_prints[0];
        let Some(params) = params(&pack, film, print, true) else {
            continue;
        };
        let f = figures(&model_curve(&pack, film, &params, print, None));
        scanned.push((format!("{film}, scanned"), f));
    }
    groups.push((
        "slides, scanned, the model's grain (not the band's)".into(),
        scanned,
    ));
    for (name, fs) in &groups {
        println!("-- {name}");
        for (n, f) in fs {
            println!("{}", row(n, f));
        }
        println!();
    }

    let span = |fs: &[(String, Figures)], get: &dyn Fn(&Figures) -> Option<f64>| {
        let v: Vec<f64> = fs.iter().filter_map(|(_, f)| get(f)).collect();
        format!(
            "{:.2} to {:.2}",
            v.iter().cloned().fold(f64::MAX, f64::min),
            v.iter().cloned().fold(f64::MIN, f64::max)
        )
    };
    println!("==== What each group spans ====");
    for (name, fs) in &groups {
        if fs.is_empty() {
            continue;
        }
        println!(
            "{name}: peak {} (along the curve {}), at {} {}, at {} {}; {} of {} not one hump; {} of {} outside the band",
            span(fs, &|f| Some(f.peak)),
            span(fs, &|f| Some(f.peak_fine)),
            GREYS[END_TONES.0],
            span(fs, &|f| f.ends.0),
            GREYS[END_TONES.1],
            span(fs, &|f| f.ends.1),
            fs.iter().filter(|(_, f)| !f.one_hump).count(),
            fs.len(),
            fs.iter().filter(|(_, f)| !within_band(f)).count(),
            fs.len(),
        );
    }

    // The band holds film printed: every color negative on every paper,
    // the sheets' grain and the model's, and black and white on 2302,
    // the print film darktable pairs Double-X with. (Ilford's Multigrade
    // grade 2, from Negs, puts two humps in the curve and its black at
    // the 0.1 patch; it is reported, not held to the band.)
    let held: Vec<&(String, Figures)> = groups
        .iter()
        .filter(|(name, _)| name.starts_with("color negatives") || name.contains("kodak_2302"))
        .flat_map(|(_, fs)| fs)
        .collect();
    assert!(held.len() > 2, "nothing to hold to the band");
    let outside: Vec<&str> = held
        .iter()
        .filter(|(_, f)| !within_band(f))
        .map(|(n, _)| n.as_str())
        .collect();
    assert!(outside.is_empty(), "outside the band: {outside:?}");
}
