//! darktable's three black and white profiles (darktable-spektrafilm,
//! pack 0.3.3: Double-X 5222, print film 2302, and Tri-X Reversal
//! 7266), read from the directory `GREYCARD_FILM_BW` names (its
//! `profiles/`), beside the pack `GREYCARD_FILM_DATA` names. Neither
//! is in this repository (the registry pins both, `SPEKTRAFILM` and
//! `SPEKTRAFILM_BW`, for the download): for local checking only.
//! Ignored, and failing when run without them.

use std::path::PathBuf;

use greycard_film::exposure::{self, GREYCARD_GREY_DISPLAY, GreyMatch};
use greycard_film::frame::Image;
use greycard_film::{DATA_ENV, Film, Model, Pack, Params, Path, Profile, SpatialParams};

const BW_ENV: &str = "GREYCARD_FILM_BW";
/// A file of neutral filters for Double-X on color papers, read when set.
const FILTERS_ENV: &str = "GREYCARD_FILM_BW_FILTERS";
const IDS: [&str; 3] = ["kodak_doublex", "kodak_2302", "kodak_trix"];

fn var(name: &str) -> PathBuf {
    match std::env::var_os(name) {
        Some(d) => PathBuf::from(d),
        None => panic!("{name} is not set"),
    }
}

fn pack() -> Pack {
    let mut pack = Pack::open(&var(DATA_ENV)).unwrap();
    let dir = var(BW_ENV);
    for id in IDS {
        let bytes = std::fs::read(dir.join(format!("{id}.json"))).unwrap();
        let p = Profile::from_json(&bytes, id).unwrap();
        pack.profiles.insert(p.id.clone(), p);
    }
    pack
}

fn spread(v: [f64; 3]) -> f64 {
    v.iter().fold(f64::MIN, |a, b| a.max(*b)) - v.iter().fold(f64::MAX, |a, b| a.min(*b))
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_BW"]
fn darktables_black_and_white_profiles_read() {
    let pack = pack();
    let dx = &pack.profiles["kodak_doublex"];
    assert!(dx.is_bw() && dx.is_film() && !dx.is_slide());
    assert_eq!(dx.development_time, Some(6.5));
    let p = &pack.profiles["kodak_2302"];
    assert!(p.is_bw() && p.is_print());
    assert_eq!(p.development_time, Some(5.0));
    let t = &pack.profiles["kodak_trix"];
    assert!(t.is_bw() && t.is_slide());
    assert_eq!(t.development_time, None);
    for id in IDS {
        let p = &pack.profiles[id];
        assert_eq!(p.curves_model.centers.len(), 3, "{id}");
        assert!(
            p.density_curves
                .iter()
                .all(|r| r[0] == r[1] && r[1] == r[2]),
            "{id}"
        );
        eprintln!(
            "{id}: {:?} min, times {:?}, density {:.3} to {:.3}",
            p.development_time,
            p.development_times,
            p.density_curves[0][0],
            p.density_curves[p.density_curves.len() - 1][0]
        );
    }
}

/// Double-X printed on 2302 and Tri-X Reversal scanned: a grey ramp
/// and a cube of colors come out grey on every path, at the grey
/// match's print exposure, to the float before the output's
/// compression and to its lightness knee's tint after; and a frame
/// with every pass on.
#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_BW"]
fn black_and_white_renders_grey() {
    let pack = pack();
    let mut colors: Vec<[f64; 3]> = (0..64)
        .map(|i| [0.18 * 2f64.powf(-8.0 + 12.0 * i as f64 / 63.0); 3])
        .collect();
    for r in 0..5 {
        for g in 0..5 {
            for b in 0..5 {
                colors.push([r, g, b].map(|v| v as f64 / 4.0));
            }
        }
    }
    for (film, print, scan) in [
        ("kodak_doublex", "kodak_2302", false),
        ("kodak_trix", "kodak_2302", true),
    ] {
        let base = Params {
            scan_film: scan,
            ..Params::new()
        };
        let fit = exposure::match_grey(
            &pack,
            film,
            print,
            &base,
            Path::Folded,
            GreyMatch {
                scene: 0.18,
                display: GREYCARD_GREY_DISPLAY,
            },
        )
        .unwrap();
        let params = fit.apply(&base);
        let m = Model::new(&pack, film, print, &params).unwrap();
        // Before the output's compression, grey to the float: the
        // scan's XYZ is the viewing light's, scaled.
        let lin = |c: [f64; 3]| {
            let t = m.taps(c, Path::Exact);
            m.xyz_to_output(m.scan_xyz(if scan { t.cmy_film } else { t.cmy_print }, Path::Exact))
        };
        let worst_lin = colors.iter().map(|c| spread(lin(*c))).fold(0.0, f64::max);
        assert!(worst_lin < 1e-9, "{film}: {worst_lin}");
        // The compression's lightness knee tints a light grey by up to
        // a thousandth: CAM16's adaptation leaves the output's white a
        // little chroma, kept as the knee lowers its lightness. Every
        // stock's greys meet it; it is not the film's.
        for path in [Path::Exact, Path::Table, Path::Folded] {
            let worst = colors
                .iter()
                .map(|c| spread(m.render(*c, path)))
                .fold(0.0, f64::max);
            let knee = colors[..64]
                .iter()
                .find(|c| spread(m.render(**c, path)) > 1e-6)
                .map(|c| m.render(*c, path)[1]);
            let grey = m.render([0.18; 3], path);
            eprintln!(
                "{film} on {print} (scanned {scan}), {path:?}: grey {:.4}, the most apart {worst:.2e} \
                 (linear {worst_lin:.1e}), apart past 1e-6 from an output of {knee:?}; the match \
                 {:.3} stops, reached {}",
                grey[1], fit.stops, fit.reached
            );
            assert!(worst < 2e-3, "{film} {path:?}: {worst}");
            assert!(spread(grey) < 1e-6, "{film} {path:?}: {grey:?}");
        }
        let (w, h) = (96, 64);
        let mut img = Image::new(w, h);
        for (i, v) in img.data.chunks_mut(3).enumerate() {
            let (x, y) = (i % w, i / w);
            v.copy_from_slice(&[
                0.02 + 0.6 * x as f32 / w as f32,
                0.3 * y as f32 / h as f32,
                if (x / 8 + y / 8) % 2 == 0 { 0.05 } else { 0.9 },
            ]);
        }
        let sp = SpatialParams::for_film(&pack.profiles[film], 6.0, 7);
        let f = Film::new(&pack, film, print, &params, &sp).unwrap();
        let out = f.render(&img, Path::Folded, 4);
        let worst = out
            .data
            .chunks(3)
            .map(|v| spread([v[0], v[1], v[2]].map(f64::from)))
            .fold(0.0, f64::max);
        eprintln!("{film}: a frame with every pass on, the most apart {worst:.2e}");
        assert!(worst < 2e-3, "{film}: {worst}");
    }
}

/// Double-X on color papers prints grey: the enlarger's filters are
/// our solve for the pair (the pack upstream ships has none for it, and
/// its fallback printed it warm), and the print's chroma is dropped.
/// Each paper's grey ramp, at the grey match's exposure, is measured
/// in CIEDE2000 from the neutral of its lightness, in the shadows (6 to
/// 2 stops under mid grey), the midtones, and the highlights (2 to 4
/// over). Where `GREYCARD_FILM_BW_FILTERS` names a file of neutral
/// filters, shaped as the pack's own (`paper` to `TH-KG3` to
/// `kodak_doublex` to a triple), those print it grey too.
#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_BW"]
fn double_x_on_color_paper_prints_grey() {
    use greycard_film::NeutralFilters;
    use greycard_film::color::{self, RgbSpace};
    let mut pack = pack();
    let filters = std::env::var_os(FILTERS_ENV)
        .map(|f| NeutralFilters::from_json(&std::fs::read(f).unwrap()).expect("the filters read"));
    let to_xyz = RgbSpace::Rec2020.to_xyz();
    let white = color::mulv(&to_xyz, [1.0; 3]);
    let tint = |pack: &Pack, paper: &str| {
        let base = Params::new();
        let fit = exposure::match_grey(
            pack,
            "kodak_doublex",
            paper,
            &base,
            Path::Exact,
            GreyMatch {
                scene: 0.18,
                display: GREYCARD_GREY_DISPLAY,
            },
        )
        .unwrap();
        let m = Model::new(pack, "kodak_doublex", paper, &fit.apply(&base)).unwrap();
        let mut worst = [0.0f64; 3];
        for i in 0..=40 {
            let stops = -6.0 + 10.0 * i as f64 / 40.0;
            let out = m.render([0.18 * 2f64.powf(stops); 3], Path::Exact);
            let lab = color::xyz_to_lab(color::mulv(&to_xyz, out), white);
            let de = color::delta_e_2000(lab, [lab[0], 0.0, 0.0]);
            let k = match stops {
                s if s < -2.0 => 0,
                s if s <= 2.0 => 1,
                _ => 2,
            };
            worst[k] = worst[k].max(de);
        }
        worst
    };
    for paper in [
        "kodak_portra_endura",
        "kodak_endura_premier",
        "fujifilm_crystal_archive_typeii",
    ] {
        let ours = tint(&pack, paper);
        eprintln!(
            "Double-X on {paper}, CIEDE2000 from neutral: shadows {:.3}, midtones {:.3}, \
             highlights {:.3}",
            ours[0], ours[1], ours[2]
        );
        assert!(ours.iter().all(|v| *v < 0.1), "{paper}: {ours:?}");
        let Some(filters) = &filters else { continue };
        let kept = std::mem::replace(&mut pack.neutral_filters, filters.clone());
        let given = tint(&pack, paper);
        pack.neutral_filters = kept;
        eprintln!("Double-X on {paper}, the filters given: {given:.3?}");
        assert!(given.iter().all(|v| *v < 0.1), "{paper}: {given:?}");
    }
}
