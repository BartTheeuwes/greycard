//! The real pack, read from the directory `GREYCARD_FILM_DATA` names
//! (upstream's `src/spektrafilm/data`, never in this repository).
//! Ignored, and failing when run without the variable, so a run that
//! asks for them never passes by skipping them.

use std::path::PathBuf;

use greycard_film::pack::{Polarity, Support};
use greycard_film::{BANDS, DATA_ENV, Illuminant, Pack, SPEKTRAFILM};

fn data() -> PathBuf {
    match std::env::var_os(DATA_ENV) {
        Some(d) => PathBuf::from(d),
        None => panic!(
            "{DATA_ENV} names no pack directory; set it to spektrafilm's src/spektrafilm/data"
        ),
    }
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn the_real_pack_reads_whole() {
    let pack = Pack::open(&data()).unwrap();
    let films: Vec<_> = pack.films().collect();
    let prints: Vec<_> = pack.prints().collect();
    eprintln!(
        "{} profiles: {} films ({} negative, {} positive), {} print stocks ({} papers); pack id {}; table {} by {}",
        pack.profiles.len(),
        films.len(),
        films
            .iter()
            .filter(|p| p.polarity == Polarity::Negative)
            .count(),
        films
            .iter()
            .filter(|p| p.polarity == Polarity::Positive)
            .count(),
        prints.len(),
        prints
            .iter()
            .filter(|p| p.support == Support::Paper)
            .count(),
        pack.id(),
        pack.spectra.side,
        pack.spectra.side,
    );
    assert_eq!(films.len(), 20);
    assert_eq!(prints.len(), 8);
    assert_eq!(
        films
            .iter()
            .filter(|p| p.polarity == Polarity::Positive)
            .count(),
        4
    );
    assert_eq!(pack.spectra.side, 192);
    // Every film's print is in the pack, and every film and print pair
    // has its neutral filters under the lamp.
    for f in &films {
        if let Some(t) = &f.target_print {
            assert!(
                pack.profile(t).is_some_and(|p| p.is_print()),
                "{}: {t}",
                f.id
            );
        }
        assert!(f.window.is_some(), "{}", f.id);
        for p in &prints {
            assert!(
                pack.neutral_filters.get(&p.id, "TH-KG3", &f.id).is_some(),
                "{} on {}",
                f.id,
                p.id
            );
        }
    }
    assert_eq!(pack.neutral_filters.len(), 160);
    // The grid and the curves' shape upstream uses.
    let p = pack.profile("kodak_portra_400").unwrap();
    assert_eq!(p.log_exposure.len(), 256);
    assert!((p.log_exposure[0] + 3.0).abs() < 1e-12 && (p.log_exposure[255] - 4.0).abs() < 1e-12);
    assert_eq!(p.reference_illuminant, Illuminant::Daylight(5500));
    assert_eq!(p.target_print.as_deref(), Some("kodak_portra_endura"));
    // The lamp: the KG3 filter cuts the infrared, so the filtered lamp
    // sits bluer than its bare 3400 K black body.
    let lamp = pack.illuminant(Illuminant::TungstenKg3).unwrap();
    let bb = Illuminant::BlackBody(3400.0).spectrum(None).unwrap();
    assert!(greycard_film::spectra::xy(&lamp)[0] < greycard_film::spectra::xy(&bb)[0]);
    assert!(pack.kg3.iter().all(|t| (0.0..=1.0).contains(t)));
    // The table's spectra are finite and not negative.
    let mut min = f32::INFINITY;
    for i in 0..pack.spectra.side {
        for j in 0..pack.spectra.side {
            min = min.min(
                pack.spectra
                    .at(i, j)
                    .iter()
                    .cloned()
                    .fold(f32::INFINITY, f32::min),
            );
        }
    }
    eprintln!("table minimum {min}");
    assert!(min >= 0.0);
    assert_eq!(pack.spectra.at(0, 0).len(), BANDS);
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn the_registry_entry_pins_the_real_files() {
    use sha2::{Digest, Sha256};
    let dir = data();
    for f in SPEKTRAFILM.files {
        let bytes = std::fs::read(dir.join(f.path)).unwrap();
        assert_eq!(bytes.len() as u64, f.bytes, "{}", f.path);
        let sha: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(sha, f.sha256, "{}", f.path);
    }
    let pack = Pack::open(&dir).unwrap();
    assert_eq!(pack.id(), SPEKTRAFILM.pack_id());
}

/// Every key a profile's objects hold in upstream's schema at the pin
/// (the reader reads all but metadata's citation and datasource). The
/// reader ignores other keys; this pass does not, so a pin moved to a
/// newer pack shows what upstream added.
const KNOWN: &[(&str, &[&str])] = &[
    ("", &["metadata", "info", "data"]),
    (
        "metadata",
        &[
            "version",
            "copyright",
            "created",
            "license",
            "citation",
            "datasource",
        ],
    ),
    (
        "info",
        &[
            "stock",
            "name",
            "type",
            "support",
            "stage",
            "use",
            "antihalation",
            "target_print",
            "channel_model",
            "densitometer",
            "log_sensitivity_density_over_min",
            "reference_illuminant",
            "viewing_illuminant",
        ],
    ),
    (
        "data",
        &[
            "wavelengths",
            "log_sensitivity",
            "hanatos2025_adaptation_window_params",
            "hanatos2025_adaptation_surface_params",
            "channel_density",
            "base_density",
            "midscale_neutral_density",
            "log_exposure",
            "density_curves",
            "density_curves_layers",
            "density_curves_model",
        ],
    ),
    (
        "data.density_curves_model",
        &["model_type", "centers", "amplitudes", "sigmas"],
    ),
];

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn the_real_profiles_hold_no_field_the_reader_does_not_know() {
    let dir = data().join("profiles");
    let mut unknown = Vec::new();
    let mut read = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        read += 1;
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for (at, keys) in KNOWN {
            let obj = at
                .split('.')
                .filter(|k| !k.is_empty())
                .fold(&v, |v, k| &v[k]);
            let Some(obj) = obj.as_object() else {
                unknown.push(format!("{}: {at} is not an object", path.display()));
                continue;
            };
            for k in obj.keys().filter(|k| !keys.contains(&k.as_str())) {
                unknown.push(format!("{}: {at}.{k}", path.display()));
            }
        }
    }
    assert_eq!(read, 28);
    assert!(
        unknown.is_empty(),
        "fields the reader does not know:\n{}",
        unknown.join("\n")
    );
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn cine_prints_reach_display_grey() {
    use greycard_film::exposure::{GREYCARD_GREY_DISPLAY, GreyMatch, match_grey};
    use greycard_film::{Params, Path};

    let pack = Pack::open(&data()).unwrap();
    let target = GreyMatch {
        scene: 0.18,
        display: GREYCARD_GREY_DISPLAY,
    };
    for (film, print) in [
        ("kodak_portra_400", "kodak_2383"),
        ("kodak_vision3_250d", "kodak_2383"),
        ("kodak_vision3_200t", "kodak_2383"),
        ("kodak_vision3_500t", "kodak_2383"),
        ("kodak_vision3_50d", "kodak_2393"),
    ] {
        let fit = match_grey(&pack, film, print, &Params::new(), Path::Folded, target).unwrap();
        eprintln!("{film} on {print}: {:+.8} EV", fit.stops);
        assert!(fit.reached, "{film} on {print}");
    }
}
