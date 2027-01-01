//! The film's grain with its brightness and its color at amounts of
//! their own ([`greycard_film::grain::GrainParams::split`]), measured on
//! real stocks through the whole print: how much luma and chroma noise
//! is left at each, how neutral a grain with no color is, and whether
//! the tone moves. A report, and the bounds its note gives.
//!
//! It reads greycard's own film download (Settings, Film, Download), as
//! the Film section does:
//!
//!     GREYCARD_FILM_STORE=~/.cache/greycard/film \
//!     cargo test -p greycard-film --test grain_split -- --ignored --nocapture

use greycard_film::exposure::{self, GREYCARD_GREY_DISPLAY, GreyMatch};
use greycard_film::frame::pixel_um;
use greycard_film::grain::GrainParams;
use greycard_film::{Film, Image, Model, Pack, Params, Path, Profile, SpatialParams};

/// A negative of each make, one on a print film, and a slide of each.
const FILMS: [(&str, &str); 5] = [
    ("kodak_portra_400", "kodak_portra_endura"),
    ("kodak_gold_200", "kodak_supra_endura"),
    ("kodak_vision3_50d", "kodak_2383"),
    ("fujifilm_provia_400x", "kodak_portra_endura"),
    ("fujifilm_velvia_50", "kodak_portra_endura"),
];

/// Brightness and color.
const AMOUNTS: [(f64, f64); 6] = [
    (1.0, 1.0),
    (1.0, 0.5),
    (1.0, 0.0),
    (0.5, 1.0),
    (0.0, 1.0),
    (1.0, 2.0),
];

/// CIE L*a*b* of a linear Rec. 2020 color, white at one.
fn lab(rgb: &[f32]) -> [f64; 3] {
    let m = greycard_film::color::RgbSpace::Rec2020.to_xyz();
    let at = |v: [f64; 3]| greycard_film::color::mulv(&m, v);
    let (c, w) = (at([0, 1, 2].map(|i| f64::from(rgb[i]))), at([1.0; 3]));
    let f: [f64; 3] = std::array::from_fn(|i| {
        let t = c[i] / w[i];
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    });
    [
        116.0 * f[1] - 16.0,
        500.0 * (f[0] - f[1]),
        200.0 * (f[1] - f[2]),
    ]
}

/// What a grain does to a print: the rms of L* and of a*b* about their
/// means, and those means, each against the print without it.
struct Noise {
    luma: f64,
    chroma: f64,
    shift: [f64; 3],
}

fn noise(grained: &Image, clean: &Image) -> Noise {
    let diff: Vec<[f64; 3]> = grained
        .data
        .chunks(3)
        .zip(clean.data.chunks(3))
        .map(|(g, c)| {
            let (g, c) = (lab(g), lab(c));
            std::array::from_fn(|i| g[i] - c[i])
        })
        .collect();
    let n = diff.len() as f64;
    let shift: [f64; 3] = std::array::from_fn(|i| diff.iter().map(|d| d[i]).sum::<f64>() / n);
    let var: [f64; 3] =
        std::array::from_fn(|i| diff.iter().map(|d| (d[i] - shift[i]).powi(2)).sum::<f64>() / n);
    Noise {
        luma: var[0].sqrt(),
        chroma: (var[1] + var[2]).sqrt(),
        shift,
    }
}

/// Mid grey.
fn grey() -> Image {
    let (w, h) = (256, 256);
    Image {
        w,
        h,
        data: vec![0.18; w * h * 3],
    }
}

/// Strong hues, red round to magenta.
const HUES: [[f32; 3]; 6] = [
    [1.8, 0.6, 0.4],
    [1.5, 0.95, 0.7],
    [1.3, 1.1, 0.4],
    [0.6, 1.3, 0.5],
    [0.5, 0.8, 2.0],
    [1.3, 0.6, 1.5],
];

/// [`HUES`] down, each from three stops under mid grey to two over.
fn ramp() -> Image {
    let (w, h) = (384, 240);
    let mut img = Image::new(w, h);
    for (i, px) in img.data.chunks_mut(3).enumerate() {
        let (x, y) = (i % w, i / w);
        let level = 0.18 * (-3.0 + 5.0 * x as f32 / w as f32).exp2();
        for (v, k) in px.iter_mut().zip(HUES[y * 6 / h]) {
            *v = level * k;
        }
    }
    img
}

/// The download, as the app reads it.
fn download() -> Pack {
    let root = std::env::var_os("GREYCARD_FILM_STORE").expect("GREYCARD_FILM_STORE names it");
    greycard_film::Store::at(root)
        .load_with_couplers(
            &greycard_film::SPEKTRAFILM,
            &greycard_film::COUPLERS,
            greycard_film::EXTRA_PROFILES,
        )
        .expect("the film download reads")
}

/// `stock` on `paper` as the engine sets it up, the Film section's
/// Exposure `stops` from the match: a print's light, a slide's own.
fn matched<'a>(
    pack: &'a Pack,
    stock: &str,
    paper: &str,
    stops: f64,
) -> (&'a Profile, Params, Model) {
    let p = &pack.profiles[stock];
    let base = Params {
        scan_film: p.is_slide(),
        ..Params::new()
    };
    let to = GreyMatch {
        scene: 0.18,
        display: GREYCARD_GREY_DISPLAY,
    };
    let mut params = exposure::match_grey(pack, stock, paper, &base, Path::Folded, to)
        .unwrap()
        .apply(&base);
    if p.is_slide() {
        params.exposure_ev += stops;
    } else {
        params.print_exposure *= (-stops).exp2();
    }
    let model = Model::new(pack, stock, paper, &params).unwrap();
    (p, params, model)
}

#[test]
#[ignore = "needs greycard's film download: GREYCARD_FILM_STORE"]
fn the_split_grain_on_real_stocks() {
    let pack = download();
    let mut wrong = Vec::new();
    for (stock, paper) in FILMS {
        let (p, params, model) = matched(&pack, stock, paper, 0.0);
        // A 24 MP frame's pitch, every pass on.
        let sp = SpatialParams::for_film(p, pixel_um(35.0, 6000, 4000), 42);
        let film = |grain: Option<GrainParams>| {
            let sp = SpatialParams {
                grain,
                ..sp.clone()
            };
            Film::with_model(model.clone(), p, &params, &sp).unwrap()
        };
        let clean = film(None);
        let own = GrainParams::default();
        println!("{stock} on {paper}");
        for (what, img) in [("grey", grey()), ("ramp", ramp())] {
            let without = clean.render(&img, Path::Folded, 4);
            let of = |(b, c): (f64, f64)| {
                let f = film(Some(own.split(b, c)));
                noise(&f.render(&img, Path::Folded, 4), &without)
            };
            let whole = of(AMOUNTS[0]);
            for (b, c) in AMOUNTS {
                let n = of((b, c));
                println!(
                    "  {what} brightness {:>3.0} color {:>3.0}: L* rms {:.2} ({:>3.0}%), a*b* rms \
                     {:.2} ({:>3.0}%), mean {:+.2} {:+.2} {:+.2}",
                    100.0 * b,
                    100.0 * c,
                    n.luma,
                    100.0 * n.luma / whole.luma,
                    n.chroma,
                    100.0 * n.chroma / whole.chroma,
                    n.shift[0],
                    n.shift[1],
                    n.shift[2],
                );
                // On a grey each amount is its own part's.
                let (l, k) = (n.luma / whole.luma, n.chroma / whole.chroma);
                if what == "grey" && ((l - b).abs() > 0.1 || (k - c).abs() > 0.1) {
                    wrong.push(format!("{stock} {b} {c}: {l:.3} {k:.3}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A flat patch of `tint`, `ev` stops over mid grey.
fn patch(tint: [f32; 3], ev: f32) -> Image {
    let (w, h) = (128, 128);
    Image {
        w,
        h,
        data: tint.map(|t| t * 0.18 * ev.exp2()).repeat(w * h),
    }
}

/// The noise of a patch: the unsplit grain's, and what is left of its
/// a*b* with no color and of its L* with no brightness.
struct Left {
    lightness: f64,
    whole: Noise,
    chroma: f64,
    luma: f64,
}

fn left(film: &dyn Fn(Option<GrainParams>) -> Film, img: &Image) -> Left {
    let own = GrainParams::default();
    let without = film(None).render(img, Path::Folded, 4);
    let of = |b, c| {
        let grained = film(Some(own.split(b, c))).render(img, Path::Folded, 4);
        noise(&grained, &without)
    };
    let whole = of(1.0, 1.0);
    Left {
        lightness: lab(&without.data)[0],
        chroma: of(1.0, 0.0).chroma / whole.chroma,
        luma: of(0.0, 1.0).luma / whole.luma,
        whole,
    }
}

/// The split holds as the Film section's Exposure moves the print: on
/// every grey that shows its grain, each amount at none leaves little of
/// its own part.
#[test]
#[ignore = "needs greycard's film download: GREYCARD_FILM_STORE"]
fn the_split_grain_over_the_films_exposure() {
    let pack = download();
    let mut wrong = Vec::new();
    for (stock, paper) in [
        FILMS[0],
        FILMS[1],
        ("kodak_vision3_500t", "fujifilm_crystal_archive_typeii"),
        FILMS[4],
    ] {
        for stops in [-3.0, -2.0, 0.0, 3.0] {
            let (p, params, model) = matched(&pack, stock, paper, stops);
            let sp = SpatialParams::for_film(p, pixel_um(35.0, 6000, 4000), 42);
            let film = |grain: Option<GrainParams>| {
                let sp = SpatialParams {
                    grain,
                    ..sp.clone()
                };
                Film::with_model(model.clone(), p, &params, &sp).unwrap()
            };
            println!("{stock} on {paper} at {stops:+}");
            for ev in -5i8..=5 {
                let l = left(&film, &patch([1.0; 3], f32::from(ev)));
                println!(
                    "  {ev:+} EV, L* {:>3.0}: L* rms {:.2}, a*b* rms {:.2}; no color leaves \
                     {:>3.0}% of a*b*, no brightness {:>3.0}% of L*",
                    l.lightness,
                    l.whole.luma,
                    l.whole.chroma,
                    100.0 * l.chroma,
                    100.0 * l.luma,
                );
                // The tones between, and those near black and white
                // that still show their grain.
                let (chroma, luma) = if (25.0..=80.0).contains(&l.lightness) {
                    (0.3, 0.1)
                } else {
                    (0.65, 0.25)
                };
                if (l.whole.chroma > 1.0 && l.chroma > chroma)
                    || (l.whole.luma > 0.5 && l.luma > luma)
                {
                    wrong.push(format!(
                        "{stock} {stops:+} {ev:+}: {:.3} {:.3}",
                        l.chroma, l.luma
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The strong colors one by one, where the split is at its worst.
#[test]
#[ignore = "needs greycard's film download: GREYCARD_FILM_STORE"]
fn the_split_grain_on_strong_colors() {
    let pack = download();
    for (stock, paper) in FILMS {
        let (p, params, model) = matched(&pack, stock, paper, 0.0);
        let sp = SpatialParams::for_film(p, pixel_um(35.0, 6000, 4000), 42);
        let film = |grain: Option<GrainParams>| {
            let sp = SpatialParams {
                grain,
                ..sp.clone()
            };
            Film::with_model(model.clone(), p, &params, &sp).unwrap()
        };
        println!("{stock} on {paper}");
        for (name, tint) in ["red", "skin", "yellow", "green", "blue", "magenta"]
            .into_iter()
            .zip(HUES)
        {
            for ev in [-1.5, 0.0, 1.5] {
                let l = left(&film, &patch(tint, ev));
                println!(
                    "  {name} {ev:+} EV: no color leaves {:>3.0}% of a*b*, no brightness {:>3.0}% of L*",
                    100.0 * l.chroma,
                    100.0 * l.luma,
                );
            }
        }
    }
}
