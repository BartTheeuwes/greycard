//! The requirements run three ways: on the reference, which must meet them
//! all; on the reference with a flaw put in, where the measurement for
//! that flaw must catch it; and on today's grain, which fails where the
//! roadmap says it does, and which the rebuild's grain must pass
//! (ignored until it lands). The Film section's grain, spektrafilm's,
//! is measured against them too (ignored: it reads the film download).

use super::measure::luma;
use super::*;
use crate::export::{Format, Pixels, Settings, Sharpen, render};
use crate::finish;
use greycard_core::image::WorkingImage;
use greycard_edit::grain::Kind;
use greycard_edit::{Edit, Grain};

fn today(kind: Kind, amount: f32, size: f32, roughness: f32) -> Today {
    Today(Grain {
        enabled: true,
        amount,
        size,
        roughness,
        kind,
    })
}

fn flawed(flaw: Flaw) -> Reference {
    Reference {
        flaw,
        ..Default::default()
    }
}

fn verdict<'a>(verdicts: &'a [Verdict], id: &str) -> &'a Verdict {
    verdicts
        .iter()
        .find(|v| v.id == id)
        .expect("a verdict for each requirement")
}

/// Every verdict passes, or the report says which did not.
fn assert_all(m: &Measures, verdicts: &[Verdict]) {
    assert!(verdicts.iter().all(|v| v.pass), "{}", report(m, verdicts));
}

/// The reference meets every requirement one measurement answers as
/// `case` asks, at the default Amount and at the most, where the mean's
/// offset has the most to do.
fn reference_meets_every_band(case: Case) {
    for amount in [1.0, 2.0] {
        let m = measure_on(
            &Reference {
                amount,
                ..Default::default()
            },
            Plan::QUICK,
            case,
        );
        assert_all(&m, &judge(&m));
    }
}

/// In a color picture with color grain, partly shared by the channels:
/// so every band is one a grain can meet with every other.
#[test]
fn the_reference_meets_every_band() {
    reference_meets_every_band(Case::COLOR_IMAGE_COLOR_GRAIN);
}

/// In a color picture with monochrome grain, one for all three channels,
/// as the user may choose.
#[test]
fn the_reference_meets_every_band_with_monochrome_grain() {
    reference_meets_every_band(Case::COLOR_IMAGE_MONO_GRAIN);
}

/// In a black and white picture, its grain one for all three channels.
#[test]
fn the_reference_meets_every_band_in_black_and_white() {
    reference_meets_every_band(Case::MONO_IMAGE_MONO_GRAIN);
}

/// And scale: averaged over each output pixel, it is at a half and a
/// quarter of the size what the full size is seen from further off.
#[test]
fn the_reference_is_the_same_at_every_size() {
    let v = judge_scale(&Reference::default(), Plan::QUICK);
    assert!(v.pass, "{v}");
}

/// And controls: the Amount scales its deviation, the Size its length, the
/// Roughness its spectrum's spread, and every setting keeps the rest.
/// With monochrome grain, a quarter of color grain's drawing: no control
/// is about the grain's color.
#[test]
fn the_reference_keeps_its_bands_at_every_setting() {
    let (v, all) = judge_controls(
        |amount, size, roughness| Reference {
            amount,
            size,
            roughness,
            ..Default::default()
        },
        (1.0, 0.5, 0.5),
        Plan::QUICK,
        Case::COLOR_IMAGE_MONO_GRAIN,
    );
    assert!(v.pass, "{v}");
    for m in &all {
        assert_all(m, &judge(m));
    }
}

/// The flaws of every characteristic but color and scale, each in the
/// reference, and the characteristic it belongs to.
fn texture_flaws() -> Vec<(Reference, &'static str)> {
    vec![
        (flawed(Flaw::Clumps), "Uniform"),
        (flawed(Flaw::Blotches), "Uniform"),
        (flawed(Flaw::Spikes), "Gaussian"),
        (
            Reference {
                size: 2.0,
                flaw: Flaw::HardEdges,
                ..Default::default()
            },
            "Gaussian",
        ),
        (flawed(Flaw::Stretched), "Shapeless"),
        (flawed(Flaw::Tiled), "Shapeless"),
        (
            Reference {
                size: 2.0,
                flaw: Flaw::HardEdges,
                ..Default::default()
            },
            "Shapeless",
        ),
        (flawed(Flaw::FlatTone), "Tonal"),
        (
            Reference {
                amount: 2.0,
                flaw: Flaw::Encoded,
                ..Default::default()
            },
            "Mean",
        ),
    ]
}

/// The color flaws, each in the case where it is one.
const COLOR_FLAWS: [(Case, &[Flaw]); 3] = [
    (
        Case::COLOR_IMAGE_COLOR_GRAIN,
        &[Flaw::Mono, Flaw::IndependentColorChannels, Flaw::Unbalanced],
    ),
    (
        Case::COLOR_IMAGE_MONO_GRAIN,
        &[
            Flaw::Colored,
            Flaw::IndependentColorChannels,
            Flaw::Unbalanced,
        ],
    ),
    (
        Case::MONO_IMAGE_MONO_GRAIN,
        &[
            Flaw::Colored,
            Flaw::IndependentColorChannels,
            Flaw::Unbalanced,
        ],
    ),
];

/// Each measurement catches the flaw it is for, put into the
/// reference that passes it. With monochrome grain, a quarter of color
/// grain's drawing: none of these flaws is about the grain's color,
/// which the next tests' are.
#[test]
fn each_measurement_catches_its_flaw() {
    for (model, id) in texture_flaws() {
        let m = measure_on(&model, Plan::QUICK, Case::COLOR_IMAGE_MONO_GRAIN);
        let verdicts = judge(&m);
        assert!(
            !verdict(&verdicts, id).pass,
            "{id} missed {:?}:\n{}",
            model.flaw,
            report(&m, &verdicts)
        );
    }
    let v = judge_scale(&flawed(Flaw::PointSampled), Plan::QUICK);
    assert!(!v.pass, "Scale missed point sampling: {v}");
}

/// The color measurement catches `flaws` as `case` asks.
fn color_catches(case: Case, flaws: &[Flaw]) {
    for &flaw in flaws {
        let m = measure_on(&flawed(flaw), Plan::QUICK, case);
        let verdicts = judge(&m);
        assert!(
            !verdict(&verdicts, "Color").pass,
            "Color missed {flaw:?}:\n{}",
            report(&m, &verdicts)
        );
    }
}

/// Where color grain is asked for, grain that adds no color, grain
/// whose channels are three grains, chroma noise, and grain stronger in
/// one channel than another, which tints it.
#[test]
fn color_catches_its_flaws_with_color_grain() {
    let (case, flaws) = COLOR_FLAWS[0];
    color_catches(case, flaws);
}

/// Where a color picture asks for monochrome grain, any color at all:
/// color grain, partly shared, three grains, and one grain stronger in
/// one channel than another.
#[test]
fn color_catches_its_flaws_with_monochrome_grain() {
    let (case, flaws) = COLOR_FLAWS[1];
    color_catches(case, flaws);
}

/// In a black and white picture, the same.
#[test]
fn color_catches_its_flaws_in_black_and_white() {
    let (case, flaws) = COLOR_FLAWS[2];
    color_catches(case, flaws);
}

/// The harness reads today's grain as the export draws it: a flat
/// frame's export with the grain, against the same frame's without it
/// with [`Today`]'s grain laid on, to the sixteen-bit step.
#[test]
fn the_harness_draws_the_exports_grain() {
    let (w, h) = (96, 64);
    let mut image = WorkingImage::new(w, h);
    image.data.iter_mut().for_each(|v| *v = 0.18);
    let grain = Grain {
        amount: 1.0,
        size: 2.0,
        roughness: 0.8,
        ..Grain::default()
    };
    let export = |grain: Grain| {
        let edit = Edit {
            grain,
            ..Edit::default()
        };
        let settings = Settings {
            format: Format::Tiff,
            sharpen: Sharpen::Off,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            f32::INFINITY,
            None,
            finish::Source::Display,
            None,
            None,
        );
        let Pixels::Sixteen(p) = rendered.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        assert_eq!((rendered.width, rendered.height), (w as u32, h as u32));
        p
    };
    let plain = export(Grain::default());
    let grained = export(grain);
    let side = h;
    let tone = |x: usize, y: usize| [0, 1, 2].map(|c| plain[(y * w + x) * 3 + c] as f32 / 65535.0);
    // The plain export is flat: one tone for the model to draw on.
    let flat = tone(0, 0);
    assert!((0..w * h).all(|i| tone(i % w, i / w) == flat));
    let drawn = Today(grain).render(
        &measure::Window {
            frame: (w as u32, h as u32),
            x0: 0,
            y0: 0,
            side,
        },
        &[flat],
        Case::COLOR_IMAGE_COLOR_GRAIN,
    );
    let mut worst: i32 = 0;
    let mut moved = 0;
    for y in 0..side {
        for x in 0..side {
            for c in 0..3 {
                let want = (drawn[0][y * side + x][c] * 65535.0).round() as i32;
                let got = grained[(y * w + x) * 3 + c] as i32;
                worst = worst.max((want - got).abs());
                moved += (got != plain[(y * w + x) * 3 + c] as i32) as usize;
            }
        }
    }
    assert!(moved > side * side, "the grain is there");
    assert!(worst <= 1, "{worst} sixteen-bit steps off the export");
}

/// Today's grain fails where the roadmap says it does, the known bad
/// these measurements are held to: spiky (Gaussian), as strong at black and
/// white as a little over half its peak (tonal), drawn at each pixel's
/// middle so a smaller export is grainier (scale); clumped at Roughness 100 (uniform, issue 594);
/// and lifting a shadow's light at 200% (mean). Its color is the next
/// two tests'. The rebuild deletes these three for
/// [`todays_grain_meets_every_requirement`].
#[test]
fn todays_grain_fails_where_the_roadmap_says() {
    let fails = |m: &Measures, ids: &[&str]| {
        let verdicts = judge(m);
        for id in ids {
            assert!(
                !verdict(&verdicts, id).pass,
                "{id} passed:\n{}",
                report(m, &verdicts)
            );
        }
    };
    fails(
        &measure(&today(Kind::Cubic, 1.0, 0.5, 0.5), Plan::QUICK),
        &["Gaussian", "Tonal"],
    );
    fails(
        &measure(&today(Kind::Tabular, 1.0, 0.5, 0.5), Plan::QUICK),
        &["Gaussian", "Shapeless"],
    );
    fails(
        &measure(&today(Kind::Cubic, 1.0, 0.5, 1.0), Plan::QUICK),
        &["Uniform"],
    );
    fails(
        &measure(&today(Kind::Cubic, 2.0, 0.5, 0.5), Plan::QUICK),
        &["Mean"],
    );
    let v = judge_scale(&today(Kind::Cubic, 1.0, 0.5, 0.5), Plan::QUICK);
    assert!(!v.pass, "{v}");
}

/// Today's grain's color, both kinds, as `case` asks: it fails there.
fn todays_color_fails(case: Case) {
    for kind in Kind::ALL {
        let m = measure_on(&today(kind, 1.0, 0.5, 0.5), Plan::QUICK, case);
        let verdicts = judge(&m);
        assert!(
            !verdict(&verdicts, "Color").pass,
            "{}",
            report(&m, &verdicts)
        );
    }
}

/// Where color grain is asked for, almost one grain for all three
/// channels, with a tint: too little color.
#[test]
fn todays_grain_is_almost_grey_as_color_grain() {
    todays_color_fails(Case::COLOR_IMAGE_COLOR_GRAIN);
}

/// Where monochrome grain is asked for, the same grain: there is no
/// choice today, and its tint is color.
#[test]
fn todays_grain_is_tinted_as_monochrome_grain() {
    todays_color_fails(Case::COLOR_IMAGE_MONO_GRAIN);
}

/// In a black and white picture the same grain again, since it is added
/// after the conversion: its tint puts color in the picture.
#[test]
fn todays_grain_puts_color_in_black_and_white() {
    todays_color_fails(Case::MONO_IMAGE_MONO_GRAIN);
}

/// The published grain of Zhang et al., as [`Analytic`] reads it: their
/// physics' grain, met where the grains are too small to see, keeps
/// the texture's bands of one grey channel (uniform, Gaussian,
/// shapeless), and the mean at a full Amount. Where the paper stops, it
/// fails: its strength follows the Boolean model's own curve, a
/// negative's, two thirds of its peak at 0.1 and 0.8 where film
/// printed keeps a third (tonal); three grains, one a channel (color,
/// in every case); grey level taken as the encoded value, with no
/// offset, so at 200% a shadow's light lifts (mean); its pixels the
/// output's, so a smaller export is smoother and its grain longer
/// (scale); and no Roughness (controls).
#[test]
fn the_papers_grain_passes_where_it_says() {
    let one = measure(&Analytic::default(), Plan::QUICK);
    let verdicts = judge(&one);
    for (id, pass) in [
        ("Uniform", true),
        ("Gaussian", true),
        ("Shapeless", true),
        ("Tonal", false),
        ("Mean", true),
        ("Color", false),
    ] {
        assert_eq!(
            verdict(&verdicts, id).pass,
            pass,
            "{id}:\n{}",
            report(&one, &verdicts)
        );
    }
    for case in [Case::COLOR_IMAGE_MONO_GRAIN, Case::MONO_IMAGE_MONO_GRAIN] {
        let m = measure_on(&Analytic::default(), Plan::QUICK, case);
        let verdicts = judge(&m);
        assert!(
            !verdict(&verdicts, "Color").pass,
            "{}",
            report(&m, &verdicts)
        );
    }
    let strong = measure(
        &Analytic {
            amount: 2.0,
            ..Default::default()
        },
        Plan::QUICK,
    );
    let verdicts = judge(&strong);
    assert!(
        !verdict(&verdicts, "Mean").pass,
        "{}",
        report(&strong, &verdicts)
    );
    let v = judge_scale(&Analytic::default(), Plan::QUICK);
    assert!(!v.pass, "{v}");
    let (v, _) = judge_controls(
        |amount, size, roughness| Analytic {
            amount,
            size,
            roughness,
        },
        (1.0, 0.5, 0.5),
        Plan::QUICK,
        Case::COLOR_IMAGE_COLOR_GRAIN,
    );
    assert!(!v.pass, "{v}");
}

/// The rebuild's bar: today's grain, or what replaces it under
/// [`Today`], meets every requirement at the full plan, both kinds, at the
/// defaults, the ends of each control, and on the controls' laws, with
/// color grain in a color picture; and with monochrome grain in a black
/// and white picture, at the default and the most Amount. Prints every
/// setting's report on the way. Monochrome grain in a color picture is
/// measured (in [`report_every_model`]) but not held to the bar yet.
#[test]
#[ignore = "today's grain fails most requirements; the grain's rebuild turns this on"]
fn todays_grain_meets_every_requirement() {
    let plan = Plan::FULL;
    let mut failed = Vec::new();
    for kind in Kind::ALL {
        let (controls, all) = judge_controls(
            |a, s, r| today(kind, a, s, r),
            (1.0, 0.5, 0.5),
            plan,
            Case::COLOR_IMAGE_COLOR_GRAIN,
        );
        for m in &all {
            let verdicts = judge(m);
            println!("{}", report(m, &verdicts));
            failed.extend(
                verdicts
                    .into_iter()
                    .filter(|v| !v.pass)
                    .map(|v| format!("{}: {v}", m.name)),
            );
        }
        for amount in [1.0, 2.0] {
            let m = measure_on(
                &today(kind, amount, 0.5, 0.5),
                plan,
                Case::MONO_IMAGE_MONO_GRAIN,
            );
            let verdicts = judge(&m);
            println!("{}", report(&m, &verdicts));
            failed.extend(
                verdicts
                    .into_iter()
                    .filter(|v| !v.pass)
                    .map(|v| format!("{}: {v}", m.name)),
            );
        }
        let scale = judge_scale(&today(kind, 1.0, 0.5, 0.5), plan);
        for (v, case) in [
            (controls, Case::COLOR_IMAGE_COLOR_GRAIN),
            (scale, SCALE_CASE),
        ] {
            let name = format!("[{}] greycard-today: {}", case.name(), kind.name());
            println!("{name}: {v}");
            if !v.pass {
                failed.push(format!("{name}: {v}"));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// The variable naming greycard's film download, as Settings, Film,
/// Download keeps it (`~/.cache/greycard/film` on Linux): spektrafilm's
/// pack, the couplers' presets, darktable-spektrafilm's black and white
/// profiles, and Negs', each in its folder.
const FILM_STORE_ENV: &str = "GREYCARD_FILM_STORE";

/// The Amounts besides the stock's own the Film section's grain is
/// measured at: Controls' ×½ and ×2, the second the slider's end.
const FILM_AMOUNTS: [f64; 2] = [0.5, 2.0];

/// The films the Film section's grain is measured on, and the paper
/// each is printed on (a slide is scanned, its paper unread): two color
/// negatives, Portra 400, the Film section's first pick, and VISION3
/// 50D, one of the stocks whose datasheets the Tonal band is derived
/// from, on Portra Endura, Portra 400's own paper and the one
/// `greycard-film`'s `tests/grain_tone.rs` compares the datasheets on;
/// two slides from Negs; and two black and white negatives from Negs,
/// Delta 3200 and HP5 Plus, on 2302, the print film the Tonal band
/// holds black and white to.
const FILMS: [(&str, &str); 6] = [
    ("kodak_portra_400", "kodak_portra_endura"),
    ("kodak_vision3_50d", "kodak_portra_endura"),
    ("fujifilm_provia_400x", "kodak_portra_endura"),
    ("fujifilm_velvia_50", "kodak_portra_endura"),
    ("ilford_delta_3200", "kodak_2302"),
    ("ilford_hp5_plus", "kodak_2302"),
];

/// The film download read as the Film section reads it
/// (`greycard-engine`'s `film::read_pack`): the pack, the couplers'
/// presets, and the profile packs beside them.
fn film_pack() -> greycard_film::Pack {
    let Some(root) = std::env::var_os(FILM_STORE_ENV) else {
        panic!("{FILM_STORE_ENV} names no film download");
    };
    greycard_film::Store::at(root)
        .load_with_couplers(
            &greycard_film::SPEKTRAFILM,
            &greycard_film::COUPLERS,
            greycard_film::EXTRA_PROFILES,
        )
        .unwrap_or_else(|e| panic!("the film download does not read: {e}"))
}

/// Whether the Film section's grain keeps its density's mean
/// ([`FilmGrain::bias`]), over 16 patches 128 across: the largest
/// shift of the print it makes, beyond twice its error, held to the
/// Mean's band, one 8-bit step.
fn judge_bias(model: &FilmGrain) -> Verdict {
    let all = model.bias(16, 128);
    let beyond = |b: &models::film::Bias, c: usize| b.shift[c].abs() - 2.0 * b.se[c];
    let (worst, c) = all
        .iter()
        .flat_map(|b| (0..3).map(move |c| (b, c)))
        .max_by(|x, y| beyond(x.0, x.1).total_cmp(&beyond(y.0, y.1)))
        .expect("an exposure within the greys");
    Verdict {
        id: "Unbiased",
        pass: beyond(worst, c) <= MEAN_SHIFT_MAX,
        detail: format!(
            "the grain's mean density prints {:+.2} ± {:.2} of an 8-bit step off, {} at {:+.3} stops (print {:.2}), the largest of {} exposures an eighth of a stop apart (|·| ≤ 1 beyond 2 errors)",
            worst.shift[c] * 255.0,
            worst.se[c] * 255.0,
            ["red", "green", "blue"][c],
            worst.stops,
            worst.tone,
            all.len()
        ),
    }
}

/// The Film section's grain ([`FilmGrain`]) on [`FILMS`], at the full
/// plan, in the case each film's own picture asks for: a color film's
/// grain in a color picture, a black and white film's in a black and
/// white one. Every requirement one measurement answers, and scale;
/// and, the film's alone, whether its grain keeps the density's mean
/// ([`judge_bias`]), which tells a Mean failure's two causes apart.
/// Controls reads the Amount, the one control the Film section's grain
/// has, at [`FILM_AMOUNTS`]: the deviation in proportion, and every band
/// one measurement answers, and Unbiased, at each. Prints each film's
/// reports, and where its print reaches each grey, on the way.
/// Controls passes for every film. At every Amount every color film
/// fails Color (its channels' grain unequal, blue's the strongest, and
/// red and blue's uncorrelated). At the stock's own, every film fails Scale (a
/// print at half size is smoother than the full print made smaller),
/// Velvia 50 and HP5 Plus fail Mean, and Portra 400, VISION3 50D, and
/// Velvia 50 fail Unbiased (the grain's mean density swings about the
/// density without it, about once a stop). At 200% every film fails
/// Mean, the print's curve bending a grain twice as strong.
#[test]
#[ignore = "needs greycard's film download, and fails Color, Scale, Mean, and Unbiased today: GREYCARD_FILM_STORE=~/.cache/greycard/film cargo test --release -p greycard-render grain_quality::tests::film_grain_meets_every_requirement -- --ignored --nocapture"]
fn film_grain_meets_every_requirement() {
    let pack = film_pack();
    let plan = Plan::FULL;
    let mut failed = Vec::new();
    for (film, paper) in FILMS {
        let model = FilmGrain::new(&pack, film, paper).unwrap_or_else(|e| panic!("{e}"));
        let case = model.case();
        let reached = model.reached(&case.tones()[..GREYS.len()]);
        println!(
            "{}: the print without grain at each grey {}",
            model.name(),
            GREYS
                .iter()
                .zip(&reached)
                .map(|(g, r)| format!("{g}:{:.3}", luma(*r)))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let m = measure_on(&model, plan, case);
        let amounts = FILM_AMOUNTS.map(|a| (model.at(a), measure_on(&model.at(a), plan, case)));
        let (pass, mut detail) = amount_law(
            &m,
            &amounts.each_ref().map(|(model, x)| (model.amount(), x)),
        );
        detail.push("Size and Roughness: none, the stock's own".into());
        let mut verdicts = judge(&m);
        verdicts.push(judge_scale(&model, plan));
        verdicts.push(judge_bias(&model));
        verdicts.push(Verdict {
            id: "Controls",
            pass,
            detail: detail.join("; "),
        });
        println!("{}", report(&m, &verdicts));
        let mut fails = |m: &Measures, verdicts: Vec<Verdict>| {
            failed.extend(
                verdicts
                    .into_iter()
                    .filter(|v| !v.pass)
                    .map(|v| format!("{}: {v}", m.name)),
            );
        };
        fails(&m, verdicts);
        // Every band holds at each Amount, as Controls asks, and the
        // density keeps its mean.
        for (model, x) in &amounts {
            let mut verdicts = judge(x);
            verdicts.push(judge_bias(model));
            println!("{}", report(x, &verdicts));
            fails(x, verdicts);
        }
    }
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// Every model's numbers, for setting the bands, in two parts. First the
/// models': the reference, today's grain at a few settings, and the
/// paper's, in every case. Then the harness's self-test: not a grain
/// under test but the reference with one flaw put in on purpose, in the
/// case where it is a flaw, each closing on whether the characteristic
/// it belongs to caught it. A flaw may fail other characteristics too.
#[test]
#[ignore = "a report, not a test: cargo test -p greycard-render grain_quality::tests::report_every_model -- --ignored --nocapture"]
fn report_every_model() {
    let plan = Plan::QUICK;
    let mut models: Vec<Box<dyn Model>> = Vec::new();
    for (amount, size) in [(1.0, 0.5), (1.0, 2.0), (2.0, 0.5)] {
        models.push(Box::new(Reference {
            amount,
            size,
            ..Default::default()
        }));
    }
    for (kind, amount, size, roughness) in [
        (Kind::Cubic, 1.0, 0.5, 0.5),
        (Kind::Cubic, 1.0, 0.5, 0.0),
        (Kind::Cubic, 1.0, 0.5, 1.0),
        (Kind::Tabular, 1.0, 0.5, 0.5),
        (Kind::Cubic, 1.0, 2.0, 0.5),
        (Kind::Tabular, 1.0, 2.0, 0.5),
        (Kind::Cubic, 2.0, 0.5, 0.5),
    ] {
        models.push(Box::new(today(kind, amount, size, roughness)));
    }
    for (amount, size) in [(1.0, 0.5), (2.0, 0.5), (1.0, 2.0)] {
        models.push(Box::new(Analytic {
            amount,
            size,
            ..Default::default()
        }));
    }
    println!("==== The models ====\n");
    for m in &models {
        for case in Case::ALL {
            let x = measure_on(m.as_ref(), plan, case);
            println!("{}", report(&x, &judge(&x)));
        }
    }
    for m in [
        Box::new(Reference::default()) as Box<dyn Model>,
        Box::new(today(Kind::Cubic, 1.0, 0.5, 0.5)),
        Box::new(Analytic::default()),
    ] {
        println!(
            "[{}] {}: {}",
            SCALE_CASE.name(),
            m.name(),
            judge_scale(m.as_ref(), plan)
        );
    }

    println!(
        "\n==== Self-test: does each measurement catch its flaw? ====\n\n\
         Not a grain under test: the reference with one flaw put in on\n\
         purpose. Each must FAIL the characteristic its flaw belongs to,\n\
         and may fail others too. The last line of each says whether it did.\n"
    );
    let caught = |m: &Measures, id: &str, flaw: Flaw| {
        let verdicts = judge(m);
        let missed = verdict(&verdicts, id).pass;
        println!(
            "{}  self-test: {id} {} {flaw:?}\n",
            report(m, &verdicts),
            if missed { "MISSED" } else { "caught" }
        );
    };
    for (model, id) in texture_flaws() {
        caught(
            &measure_on(&model, plan, Case::COLOR_IMAGE_MONO_GRAIN),
            id,
            model.flaw,
        );
    }
    for (case, flaws) in COLOR_FLAWS {
        for &flaw in flaws {
            caught(&measure_on(&flawed(flaw), plan, case), "Color", flaw);
        }
    }
    let point = flawed(Flaw::PointSampled);
    let v = judge_scale(&point, plan);
    println!(
        "[{}] {}: {v}\n  self-test: Scale {} PointSampled",
        SCALE_CASE.name(),
        point.name(),
        if v.pass { "MISSED" } else { "caught" }
    );
}
