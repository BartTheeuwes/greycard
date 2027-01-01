use super::*;
use crate::pixel::tests::synthetic_pack;

/// The synthetic pack with sublayer curves: each dye's normalized
/// curve split 0.5, 0.3, and 0.2 among its sublayers.
fn pack() -> Pack {
    let mut pack = synthetic_pack();
    let film = pack.profiles.get_mut("test_film").unwrap();
    let norm = curves::normalized(&film.density_curves);
    film.density_curves_layers = Some(
        norm.iter()
            .map(|r| [0.5, 0.3, 0.2].map(|f| r.map(|v| v * f)))
            .collect(),
    );
    pack
}

fn film(sp: &SpatialParams) -> Film {
    Film::new(&pack(), "test_film", "test_paper", &Params::new(), sp).unwrap()
}

fn defaults(pixel_um: f64) -> SpatialParams {
    let pack = pack();
    SpatialParams::for_film(&pack.profiles["test_film"], pixel_um, 42)
}

/// A frame with a gradient, a dark corner, and a bright lamp.
fn scene(w: usize, h: usize) -> Image {
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            let g = 0.01 + 0.4 * x as f32 / w as f32;
            img.data[i] = g;
            img.data[i + 1] = g * (0.5 + y as f32 / h as f32);
            img.data[i + 2] = 0.2;
            if (x as i64 - w as i64 / 2).abs() < 3 && (y as i64 - h as i64 / 3).abs() < 3 {
                img.data[i..i + 3].copy_from_slice(&[40.0, 30.0, 20.0]);
            }
        }
    }
    img
}

/// A black and white film's frame, every pass on, is grey: its
/// halation, its couplers' spread, and its grain the same on each
/// channel to the bit, and its scan alike to the output matrix's
/// rounding. With the color passes' numbers (each channel its own
/// strength, scatter, coupler column, and random numbers) the
/// channels part: the neutral dyes still print them grey, at their
/// mean, which is not the one emulsion's density.
#[test]
fn a_black_and_white_frame_is_grey_through_every_pass() {
    let pack = crate::testing::synthetic_pack_bw();
    let p = &pack.profiles["test_bw"];
    let sp = SpatialParams::for_film(p, 30.0, 42);
    let h = sp.halation.unwrap();
    assert!(h.strength[0] > 0.0 && h.strength == [h.strength[0]; 3]);
    let f = Film::new(&pack, "test_bw", "test_bw_print", &Params::new(), &sp).unwrap();
    assert!(f.plans().grain.unwrap().mono);
    let (w, h) = (61, 45);
    let img = scene(w, h);
    for path in [Path::Table, Path::Folded] {
        let out = f.render(&img, path, 3);
        let worst = out
            .data
            .chunks(3)
            .map(|v| crate::pixel::tests::spread([v[0], v[1], v[2]].map(f64::from)))
            .fold(0.0, f64::max);
        assert!(worst < 1e-5, "{path:?}: {worst}");
    }
    // Pass by pass, on planes alike, to the bit.
    let rect = Rect::new(0, 0, w, h);
    let ramp = |scale: f32| {
        let mut p = Plane::zeros(rect);
        for (i, v) in p.data.iter_mut().enumerate() {
            *v = scale * (0.05 + (i % w) as f32 / w as f32);
        }
        [p.clone(), p.clone(), p]
    };
    let halo = f.halation(&ramp(1.0), w, h, rect, 2);
    assert!(halo[0].data == halo[1].data && halo[1].data == halo[2].data);
    let grain = f.grain(&ramp(2.0), w, h, rect, 2);
    assert!(grain[0].data == grain[1].data && grain[1].data == grain[2].data);
    assert!(grain[0].data != ramp(2.0)[0].data);

    let mut color = p.clone();
    color.channels = crate::pack::Channels::Color;
    let sp = SpatialParams::for_film(&color, 30.0, 42);
    let mut pack = pack.clone();
    pack.profiles.insert(color.id.clone(), color);
    let f = Film::new(&pack, "test_bw", "test_bw_print", &Params::new(), &sp).unwrap();
    let grain = f.grain(&ramp(2.0), w, h, rect, 2);
    assert!(grain[0].data != grain[1].data);
    let halo = f.halation(&ramp(1.0), w, h, rect, 2);
    assert!(halo[0].data != halo[2].data);
    // The full coupler matrix alone, spread: the channels alike
    // on the flat, apart at an edge, where each channel's
    // inhibition is its column's.
    let edges = |pack: &Pack| {
        let couplers_only = SpatialParams {
            coupler_diffusion: Some(CouplerDiffusion::default()),
            ..SpatialParams::off(3.0)
        };
        let f = Film::new(
            pack,
            "test_bw",
            "test_bw_print",
            &Params::new(),
            &couplers_only,
        )
        .unwrap();
        let mut bars = Plane::zeros(rect);
        for (i, v) in bars.data.iter_mut().enumerate() {
            *v = if (i % w) / 8 % 2 == 0 { -1.5 } else { 0.5 };
        }
        f.develop(&[bars.clone(), bars.clone(), bars], w, h, rect, 2)
    };
    let d = edges(&pack);
    let apart = d[0]
        .data
        .iter()
        .zip(&d[2].data)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(apart > 1e-3, "{apart}");
    let d = edges(&crate::testing::synthetic_pack_bw());
    assert!(d[0].data == d[1].data && d[1].data == d[2].data);
}

#[test]
fn with_every_pass_off_the_frame_is_the_pixel_model() {
    let f = film(&SpatialParams::off(6.0));
    let img = scene(23, 17);
    let out = f.render(&img, Path::Table, 3);
    for y in 0..17 {
        for x in 0..23 {
            let p = img.at(x, y).map(f64::from);
            let want = f.model().render(p, Path::Table);
            let got = out.at(x, y);
            for c in 0..3 {
                // f32 between the stages.
                assert!(
                    (got[c] as f64 - want[c]).abs() < 2e-5,
                    "{x} {y}: {got:?} {want:?}"
                );
            }
        }
    }
}

/// A render never stopped is the render to the bit; one whose flag
/// goes up part way ends there, with nothing, every pass after the
/// raise skipping its rows; and the flag is the render's alone.
#[test]
fn a_render_stops_when_its_flag_goes_up() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let f = film(&defaults(30.0));
    let img = scene(61, 45);
    let rect = Rect::new(0, 0, 61, 45);
    let whole = f.render_rect(&img, rect, Path::Table, 3);
    let down = Arc::new(AtomicBool::new(false));
    let out = f.render_rect_until(&img, rect, Path::Table, 3, &down);
    assert_eq!(out.as_ref(), Some(&whole));
    // Raised before it starts: nothing, and no row is run.
    let up = Arc::new(AtomicBool::new(true));
    assert!(
        f.render_rect_until(&img, rect, Path::Table, 3, &up)
            .is_none()
    );
    let rows = AtomicUsize::new(0);
    let mut p = Plane::zeros(Rect::new(0, 0, 4, 64));
    crate::spatial::until(&up, || {
        crate::spatial::for_rows(&mut p, 4, |_, _| {
            rows.fetch_add(1, Ordering::Relaxed);
        })
    });
    assert_eq!(rows.load(Ordering::Relaxed), 0);
    // Raised by a row part way: the rest of the pass is skipped,
    // and so is every pass after it on the thread.
    let flag = Arc::new(AtomicBool::new(false));
    let mut p = Plane::zeros(Rect::new(0, 0, 4, 64));
    crate::spatial::until(&flag, || {
        crate::spatial::for_rows(&mut p, 1, |y, _| {
            rows.fetch_add(1, Ordering::Relaxed);
            if y == 9 {
                flag.store(true, Ordering::Relaxed);
            }
        });
        crate::spatial::for_rows(&mut p, 2, |_, _| {
            rows.fetch_add(1, Ordering::Relaxed);
        });
    });
    assert_eq!(rows.load(Ordering::Relaxed), 10);
    // Outside it, the thread's passes run whole again.
    assert_eq!(f.render_rect(&img, rect, Path::Table, 3), whole);
}

#[test]
fn tiles_and_threads_give_the_whole_frame_bit_for_bit() {
    for (amount, color) in [(1.0, 1.0), (0.5, 0.5), (2.0, 2.0), (1.0, 0.25), (0.5, 2.0)] {
        tiles_and_threads_at(amount, color);
    }
}

fn tiles_and_threads_at(amount: f64, color: f64) {
    let sp = defaults(30.0);
    let f = film(&SpatialParams {
        halation: sp.halation.map(|h| h.at(amount)),
        grain: sp.grain.map(|g| g.split(amount, color)),
        ..sp
    });
    let (w, h) = (61, 45);
    let img = scene(w, h);
    let whole = f.render(&img, Path::Table, 4);
    assert!(whole.data.iter().all(|v| v.is_finite()));
    assert_eq!(f.render(&img, Path::Table, 1), whole);
    for (tw, th, threads) in [(16, 16, 1), (25, 9, 3), (61, 1, 2), (7, 45, 5)] {
        let mut y = 0;
        while y < h {
            let mut x = 0;
            while x < w {
                let r = Rect::new(x, y, tw.min(w - x), th.min(h - y));
                let tile = f.render_rect(&img, r, Path::Table, threads);
                for ty in 0..r.h {
                    for tx in 0..r.w {
                        assert_eq!(
                            tile.at(tx, ty),
                            whole.at(r.x + tx, r.y + ty),
                            "{r:?} at {tx} {ty}"
                        );
                    }
                }
                x += tw;
            }
            y += th;
        }
    }
}

#[test]
fn the_seed_moves_the_grain_and_only_the_grain() {
    let img = scene(20, 20);
    let a = film(&defaults(6.0)).render(&img, Path::Table, 2);
    let b = film(&SpatialParams {
        seed: 43,
        ..defaults(6.0)
    })
    .render(&img, Path::Table, 2);
    assert_ne!(a, b);
    let mut quiet = defaults(6.0);
    quiet.grain = None;
    quiet.glare = None;
    let c = film(&quiet).render(&img, Path::Table, 2);
    let d = film(&SpatialParams { seed: 43, ..quiet }).render(&img, Path::Table, 2);
    assert_eq!(c, d);
}

#[test]
fn an_impulse_keeps_its_energy_and_glows_as_the_bounces_say() {
    let px = 5.0;
    let mut sp = SpatialParams::off(px);
    let mut h = Halation::for_film(&pack().profiles["test_film"]);
    h.strength = [0.3, 0.1, 0.0];
    sp.halation = Some(h);
    let f = film(&sp);
    let plan = f.halation.as_ref().unwrap();
    let n = 201;
    let frame = Rect::new(0, 0, n, n);
    let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
    for p in raw.iter_mut() {
        p.data[100 * n + 100] = 1.0;
    }
    let out = halate(plan, &raw, n, n, frame, 3);
    for (c, plane) in out.iter().enumerate() {
        let total: f64 = plane.data.iter().map(|v| *v as f64).sum();
        assert!((total - 1.0).abs() < 2e-3, "channel {c}: {total}");
    }
    // Far from the scatter's reach, the red glow is the bounces':
    // a / (1 + a) times sum w_k K_k(r) K_k(0), K_k upstream's
    // recursive blur along one axis at sigma sqrt k (separable).
    let a = 0.3;
    let sigma = h.first_sigma_um[0] / px;
    let w = [4.0 / 7.0, 2.0 / 7.0, 1.0 / 7.0];
    for r in [20usize, 30, 40] {
        let want: f64 = (0..3)
            .map(|k| {
                let kern = crate::spatial::kernel_recursive(sigma * ((k + 1) as f64).sqrt());
                let c = kern.len() / 2;
                let at = |d: usize| kern.get(c + d).map_or(0.0, |v| *v as f64);
                w[k] * at(r) * at(0)
            })
            .sum::<f64>()
            * a
            / (1.0 + a);
        let got = out[0].data[100 * n + 100 + r] as f64;
        assert!((got / want - 1.0).abs() < 0.08, "r {r}: {got} vs {want}");
    }
    // Blue has no halation, only the scatter: nothing out there.
    assert!(out[2].data[100 * n + 140] < 1e-7);
}

#[test]
fn halation_is_the_same_on_the_film_at_half_resolution() {
    let mut sp = SpatialParams::off(4.0);
    let mut h = Halation::for_film(&pack().profiles["test_film"]);
    h.strength = [0.3, 0.1, 0.02];
    sp.halation = Some(h);
    let full = film(&sp);
    let half = film(&SpatialParams {
        pixel_um: 8.0,
        ..sp
    });
    let n = 160;
    let frame = Rect::new(0, 0, n, n);
    let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
    for p in raw.iter_mut() {
        for y in 60..68 {
            for x in 70..78 {
                p.data[y * n + x] = 100.0;
            }
        }
        for y in 0..n {
            for x in 120..n {
                p.data[y * n + x] = 1.0;
            }
        }
    }
    let m = n / 2;
    let down = |p: &Plane| {
        let mut d = Plane::zeros(Rect::new(0, 0, m, m));
        for y in 0..m {
            for x in 0..m {
                let s: f32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .iter()
                    .map(|(i, j)| p.data[(2 * y + j) * n + 2 * x + i])
                    .sum();
                d.data[y * m + x] = s / 4.0;
            }
        }
        d
    };
    let a = halate(full.halation.as_ref().unwrap(), &raw, n, n, frame, 4);
    let small: [Plane; 3] = std::array::from_fn(|c| down(&raw[c]));
    let b = halate(
        half.halation.as_ref().unwrap(),
        &small,
        m,
        m,
        Rect::new(0, 0, m, m),
        4,
    );
    for c in 0..3 {
        let a = down(&a[c]);
        // Past the scatter's reach (ten half-resolution pixels from
        // the lamp and the edge) the glow is the bounces', and agrees
        // to half a percent of the glow beside the lamp (5.4e-3
        // measured). Within it, relative to the glow there or a
        // hundredth of the peak, past the ring of pixels touching the
        // sources, up to 45% (measured, blue): upstream's blur changes
        // shape at 3 pixels (a truncated Gaussian under, its
        // recursion's heavy tail over), and the scatter's tail has
        // Gaussians of 3 to 4 pixels at the fine pitch that are under
        // 2 at the coarse one, so near a source upstream's own
        // halation is not scale-free; ours follows it.
        let peak = b[c].data[32 * m + 41];
        let (mut far, mut near) = (0.0f32, 0.0f32);
        for y in 0..m {
            for x in 0..m {
                let (ga, gb) = (a.data[y * m + x], b[c].data[y * m + x]);
                // The lamp is 30..34 by 35..39, the edge at 60; their
                // pixels and the ring beside them are left out.
                let (x, y) = (x as i64, y as i64);
                let dl = (30 - y).max(y - 33).max(35 - x).max(x - 38);
                let de = (60 - x).max(x - 59);
                if dl <= 1 || de <= 1 {
                    continue;
                }
                if dl > 10 && de > 10 {
                    far = far.max((ga - gb).abs());
                } else {
                    near = near.max((ga - gb).abs() / gb.abs().max(0.01 * peak));
                }
            }
        }
        eprintln!("channel {c}: far {far:.2e} of a peak {peak:.3}, near {near:.3}");
        assert!(far < 7e-3 * peak, "channel {c}: {far} against {peak}");
        assert!(near < 0.5, "channel {c}: near the sources {near}");
    }
}

fn flat(rect: Rect, d: [f32; 3]) -> [Plane; 3] {
    std::array::from_fn(|c| Plane {
        rect,
        data: vec![d[c]; rect.len()],
    })
}

fn stats(v: &[f32]) -> (f64, f64) {
    let n = v.len() as f64;
    let m = v.iter().map(|x| *x as f64).sum::<f64>() / n;
    (
        m,
        v.iter().map(|x| (*x as f64 - m).powi(2)).sum::<f64>() / (n - 1.0),
    )
}

#[test]
fn the_grain_keeps_the_density_and_meets_its_variance_law() {
    let pack = pack();
    let p = &pack.profiles["test_film"];
    let g = GrainParams {
        blur: 0.0,
        blur_dye_clouds: 0.0,
        ..GrainParams::default()
    };
    let plan = grain_plan(p, &g, 6.0).unwrap();
    let (w, h) = (300, 200);
    let rect = Rect::new(0, 0, w, h);
    for d in [0.2f32, 0.8, 1.6] {
        let out = grainy(&plan, 7, &flat(rect, [d; 3]), w, h, rect, 4);
        for c in 0..3 {
            let (m, var) = stats(&out[c].data);
            let share = |sl: usize| curves::interp(d as f64, &plan.axis[c], &plan.sub[sl][c]);
            let want_m: f64 = (0..3)
                .map(|sl| plan.layers[sl][c].mean(share(sl)))
                .sum::<f64>()
                - g.density_min[c];
            let want_v: f64 = (0..3)
                .map(|sl| plan.layers[sl][c].variance(share(sl)))
                .sum();
            assert!(
                (m - want_m).abs() < 0.01 * want_m,
                "{d} {c}: mean {m} vs {want_m}"
            );
            assert!((m - d as f64).abs() < 0.02 * d as f64, "{d} {c}: mean {m}");
            assert!(
                (var / want_v - 1.0).abs() < 0.04,
                "{d} {c}: var {var} vs {want_v}"
            );
        }
    }
}

/// The amounts at 1 are the film's own to the bit, the halation's
/// and the grain's, whatever their settings; and a grain blended to
/// nothing is the density it was laid on, to the bit, so the pass
/// left out at 0 is where the blend ends.
#[test]
fn an_amount_of_one_is_the_films_own_to_the_bit() {
    let pack = pack();
    let p = &pack.profiles["test_film"];
    let h = Halation::for_film(p);
    assert_eq!(h.at(1.0), h);
    assert_eq!(GrainParams::default().at(1.0), GrainParams::default());
    let sp = defaults(30.0);
    let img = scene(61, 45);
    let own = film(&sp).render(&img, Path::Folded, 3);
    let at = |hal: f64, gr: f64| {
        film(&SpatialParams {
            halation: sp.halation.map(|h| h.at(hal)),
            grain: sp.grain.map(|g| g.at(gr)),
            ..sp.clone()
        })
        .render(&img, Path::Folded, 3)
    };
    assert_eq!(at(1.0, 1.0), own);
    let without = |halation: bool| {
        film(&SpatialParams {
            halation: sp.halation.filter(|_| halation),
            grain: None,
            ..sp.clone()
        })
        .render(&img, Path::Folded, 3)
    };
    assert_eq!(at(1.0, 0.0), without(true));
    assert_eq!(at(0.0, 0.0), without(false));
    assert_ne!(at(0.5, 1.0), own);
    assert_ne!(at(1.0, 2.0), own);
}

/// The glow in proportion to the halation's amount, before and past
/// the film's own; the scatter in proportion up to it, and no more
/// past it; a flat field held at every amount.
#[test]
fn the_halation_follows_its_amount() {
    let base = Halation {
        strength: [0.3, 0.1, 0.0],
        ..Halation::for_film(&pack().profiles["test_film"])
    };
    let n = 201;
    let frame = Rect::new(0, 0, n, n);
    let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
    for p in raw.iter_mut() {
        p.data[100 * n + 100] = 1.0;
    }
    let on = |amount: f64, raw: &[Plane; 3]| {
        let f = film(&SpatialParams {
            halation: Some(base.at(amount)),
            ..SpatialParams::off(5.0)
        });
        f.halation(raw, n, n, frame, 3)
    };
    let own = on(1.0, &raw);
    for amount in [0.25, 0.5, 1.5, 2.0] {
        let out = on(amount, &raw);
        // Red's glow far from the scatter: `a / (1 + a)`.
        let a = 0.3;
        let want = amount * (1.0 + a) / (1.0 + amount * a);
        let at = 100 * n + 130;
        let got = f64::from(out[0].data[at] / own[0].data[at]);
        assert!((got / want - 1.0).abs() < 0.02, "{amount}: {got} {want}");
        // Blue has only the scatter: the light gone from the lamp.
        let lost = |p: &Plane| 1.0 - f64::from(p.data[100 * n + 100]);
        let got = lost(&out[2]) / lost(&own[2]);
        assert!((got - amount.min(1.0)).abs() < 1e-3, "{amount}: {got}");
        let level = on(amount, &flat(frame, [0.5; 3]));
        for v in level.iter().flat_map(|p| &p.data) {
            assert!((v - 0.5).abs() < 1e-4, "{amount}: {v}");
        }
    }
}

/// The grain's amount is its RMS against the film's own, at the
/// pitches of 12, 24, and 60 MP frames, and the mean density holds.
#[test]
fn the_grain_follows_its_amount() {
    for pixel_um in [8.2, 5.8, 3.7] {
        let own = flat_grain(&GrainParams::default(), pixel_um, 512);
        for amount in [0.01, 0.25, 0.5, 1.5, 2.0] {
            let out = flat_grain(&GrainParams::default().at(amount), pixel_um, 512);
            for c in 0..3 {
                let (m, var) = stats(&out[c].data);
                let (m1, var1) = stats(&own[c].data);
                let rms = (var / var1).sqrt();
                println!("{pixel_um} at {amount}, {c}: {rms:.3} mean {:.4}", m / m1);
                assert!(
                    (rms / amount - 1.0).abs() < 0.01,
                    "{pixel_um} {amount} {c}: {rms}"
                );
                assert!(
                    (m / m1 - 1.0).abs() < 0.005,
                    "{pixel_um} {amount} {c}: {m} {m1}"
                );
            }
        }
    }
}

/// The grain's pattern stays where it is at every amount, only its
/// strength moving, so a slider dragged does not make it crawl: its
/// correlation with the film's own.
#[test]
fn the_grains_pattern_stays_put() {
    for pixel_um in [8.2, 5.8, 3.7] {
        let own = flat_grain(&GrainParams::default(), pixel_um, 256);
        for amount in [0.5, 1.01, 1.05, 1.5, 2.0] {
            let out = flat_grain(&GrainParams::default().at(amount), pixel_um, 256);
            for c in 0..3 {
                let ((ma, va), (mb, vb)) = (stats(&own[c].data), stats(&out[c].data));
                let n = own[c].data.len() as f64;
                let both = own[c].data.iter().zip(&out[c].data);
                let cov: f64 = both
                    .map(|(a, b)| (f64::from(*a) - ma) * (f64::from(*b) - mb))
                    .sum::<f64>()
                    / (n - 1.0);
                let r = cov / (va * vb).sqrt();
                println!("{pixel_um} at {amount}, {c}: correlation {r:.5}");
                assert!(r > 0.999, "{pixel_um} {amount} {c}: {r}");
            }
        }
    }
}

/// The brightness and the color of the grain, each at an amount of
/// its own, on each side of the film's: the brightness of the
/// density grained at the one and the color of the density grained
/// at the other, weighed as the plan says. So neither moves the
/// other's part; alike, they are the one amount to the bit; and the
/// streams are the ones drawn without.
#[test]
fn the_grain_splits_into_its_brightness_and_its_color() {
    let own = GrainParams::default();
    assert_eq!(own.split(0.5, 0.5), own.at(0.5));
    assert_eq!(own.split(1.0, 1.0), own);
    // The strengths of a frame drawn stronger first carry through.
    assert_eq!(own.at(1.5).split(0.5, 0.5), own.at(1.5).at(0.5));
    assert_eq!(own.split(0.5, 2.0).at(1.5).color.unwrap().swing, 3.0);
    assert_eq!(own.split(0.5, 2.0).at(1.5).share, 0.5);
    assert_eq!(own.split(0.5, 2.0).at(1.5).swing, 1.5);
    let (w, h) = (96, 64);
    let r = Rect::new(0, 0, w, h);
    let mut d = flat(r, [0.5, 0.9, 1.2]);
    for (i, v) in d[1].data.iter_mut().enumerate() {
        *v += 0.3 * ((i % w) as f32 / 9.0).sin();
    }
    for pixel_um in [5.8, 0.4] {
        let on = |g: GrainParams| {
            film(&SpatialParams {
                grain: Some(g),
                seed: 3,
                ..SpatialParams::off(pixel_um)
            })
        };
        for (brightness, color) in [
            (1.0, 0.0),
            (0.0, 1.0),
            (0.5, 0.25),
            (1.0, 2.0),
            (2.0, 1.0),
            (1.5, 0.0),
            (0.0, 1.5),
            (1.5, 2.0),
        ] {
            let f = on(own.split(brightness, color));
            let k = f.plans().grain.unwrap().color.unwrap();
            let got = f.grain(&d, w, h, r, 3);
            let bright = on(own.at(brightness)).grain(&d, w, h, r, 3);
            let colored = on(own.at(color)).grain(&d, w, h, r, 3);
            let part = |p: &[Plane; 3], i: usize| -> f64 {
                (0..3).map(|c| f64::from(k.weights[c] * p[c].data[i])).sum()
            };
            for i in 0..w * h {
                let (y, yc) = (part(&bright, i), part(&colored, i));
                for c in 0..3 {
                    let n = f64::from(k.neutral[c]);
                    let want = f64::from(colored[c].data[i]) + n * (y - yc);
                    let v = f64::from(got[c].data[i]);
                    assert!(
                        (v - want).abs() < 2e-5,
                        "{pixel_um} {brightness} {color}: {v} {want}"
                    );
                }
                let v = part(&got, i);
                assert!((v - y).abs() < 2e-5, "{brightness} {color}: {v} {y}");
            }
        }
    }
}

/// Printed, the split is what it is called: with no color the grain
/// of a grey is grey and as strong in brightness as before, and with
/// no brightness it is all color. A slide scanned likewise. So at
/// the greys about the print's middle, wherever the film's exposure
/// puts them: three stops either way, the print's light or the
/// slide's own.
#[test]
fn the_printed_grain_is_brightness_and_color_apart() {
    let pack = crate::testing::synthetic_pack_for_frames();
    let luma = Params::new().output.to_xyz()[1];
    for (stock, scan_film, exposure) in [("test_film", false), ("test_slide", true)]
        .into_iter()
        .flat_map(|(s, scan)| [-3.0, 0.0, 3.0].map(|e| (s, scan, e)))
    {
        let mut p = Params {
            scan_film,
            ..Params::new()
        };
        if scan_film {
            p.exposure_ev += exposure;
        } else {
            p.print_exposure *= f64::exp2(-exposure);
        }
        // The scene's grey that prints nearest the middle, in stops.
        let m = Model::new(&pack, stock, "test_paper", &p).unwrap();
        let middle = (-240..=240)
            .map(|i| f64::from(i) / 20.0)
            .min_by(|a, b| {
                let off = |stops: f64| {
                    let o = m.render([0.18 * stops.exp2(); 3], Path::Table);
                    let y: f64 = (0..3).map(|i| luma[i] * o[i]).sum();
                    (y - BALANCED_AT).abs()
                };
                off(*a).total_cmp(&off(*b))
            })
            .unwrap() as f32;
        // The relative rms of the luma, and of the channels' about it.
        let noise = |g: GrainParams, stops: f32| {
            let sp = SpatialParams {
                grain: Some(g),
                seed: 3,
                ..SpatialParams::off(5.8)
            };
            let f = Film::new(&pack, stock, "test_paper", &p, &sp).unwrap();
            let (w, h) = (128, 128);
            let img = Image {
                w,
                h,
                data: vec![0.18 * stops.exp2(); w * h * 3],
            };
            let flat = f.model().render([f64::from(img.data[0]); 3], Path::Table);
            let (mut l, mut c) = (Vec::new(), Vec::new());
            for v in f.render(&img, Path::Table, 4).data.chunks(3) {
                let q: [f64; 3] = std::array::from_fn(|i| f64::from(v[i]) / flat[i] - 1.0);
                let y = (0..3).map(|i| luma[i] * f64::from(v[i])).sum::<f64>()
                    / (0..3).map(|i| luma[i] * flat[i]).sum::<f64>()
                    - 1.0;
                l.push(y as f32);
                c.extend(q.map(|q| (q - y) as f32));
            }
            (stats(&l).1.sqrt(), stats(&c).1.sqrt())
        };
        let own = GrainParams::default();
        for stops in [-0.5, 0.0, 0.5].map(|s| middle + s) {
            let (l, c) = noise(own, stops);
            let (l0, c0) = noise(own.split(1.0, 0.0), stops);
            let (l1, c1) = noise(own.split(0.0, 1.0), stops);
            println!(
                "{stock} {exposure:+} {stops}: {l:.4} {c:.4}; no color {l0:.4} {c0:.4}; \
                 no brightness {l1:.4} {c1:.4}"
            );
            assert!(
                (l0 / l - 1.0).abs() < 0.05 && c0 < 0.1 * c,
                "{stock} {exposure} {stops}"
            );
            assert!(
                (c1 / c - 1.0).abs() < 0.05 && l1 < 0.1 * l,
                "{stock} {exposure} {stops}"
            );
        }
    }
}

/// The grain not split, and split at amounts alike, to the bit: the
/// density each amount made before there was a split. The numbers
/// are the draws' own, on `libm` and plain arithmetic, so they are
/// the same on every platform. One that moves here moves the grain
/// of every picture with a film: a change to make on purpose.
#[test]
fn the_grain_not_split_is_what_it_was() {
    let pack = pack();
    let (w, h) = (96, 64);
    let r = Rect::new(0, 0, w, h);
    let mut d = flat(r, [0.5, 0.9, 1.2]);
    for (c, p) in d.iter_mut().enumerate() {
        for (i, v) in p.data.iter_mut().enumerate() {
            *v += (i % w) as f32 / 128.0 + ((i / w + c) % 4) as f32 / 16.0;
        }
    }
    let hash = |g: &GrainParams, pixel_um: f64| {
        let plan = grain_plan(&pack.profiles["test_film"], g, pixel_um).unwrap();
        assert!(plan.color.is_none());
        grainy(&plan, 3, &d, w, h, r, 3)
            .iter()
            .flat_map(|p| &p.data)
            .fold(0xcbf2_9ce4_8422_2325_u64, |k, v| {
                (k ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
            })
    };
    let own = GrainParams::default();
    let mut got = Vec::new();
    for pixel_um in [5.8, 0.4] {
        for amount in [0.3, 1.0, 1.5] {
            got.push(hash(&own.at(amount), pixel_um));
            let alike = hash(&own.split(amount, amount), pixel_um);
            assert_eq!(alike, got[got.len() - 1], "{pixel_um} {amount}");
        }
    }
    let want = [
        0xc744_22da_6657_117f,
        0xd940_2e20_a20e_bc90,
        0x2faf_2a8c_efb9_c4a8,
        0xf6d4_8c0b_7766_298c,
        0xb43a_73ea_2b09_b671,
        0x6876_5462_7d94_bd30,
    ];
    assert_eq!(got, want, "{got:#018x?}");
}

/// A print of one color has one strength of grain, its brightness's:
/// a black and white film's, one emulsion, and a color film's on
/// black and white paper.
#[test]
fn a_print_of_one_color_has_no_color_grain() {
    let pack = crate::testing::synthetic_pack_bw_on_color();
    let sp = |p: &str, g: GrainParams| SpatialParams {
        grain: Some(g),
        ..SpatialParams::for_film(&pack.profiles[p], 30.0, 42)
    };
    let own = GrainParams::default();
    let img = scene(61, 45);
    let render = |film: &str, print: &str, g| {
        let f = Film::new(&pack, film, print, &Params::new(), &sp(film, g)).unwrap();
        assert!(f.plans().grain.unwrap().color.is_none(), "{film} {print}");
        f.render(&img, Path::Folded, 3)
    };
    for print in ["test_bw_print", "test_color_paper"] {
        assert_eq!(
            render("test_bw", print, own.split(0.5, 2.0)),
            render("test_bw", print, own.at(0.5)),
        );
    }
    let mut pack = crate::testing::synthetic_pack_for_frames();
    let bw = crate::testing::synthetic_pack_bw();
    pack.profiles
        .insert("test_bw_print".into(), bw.profiles["test_bw_print"].clone());
    let split = SpatialParams {
        grain: Some(own.split(0.5, 2.0)),
        ..SpatialParams::off(6.0)
    };
    let f = Film::new(&pack, "test_film", "test_bw_print", &Params::new(), &split).unwrap();
    assert!(f.plans().grain.unwrap().color.is_none());
}

/// Fine detail under the grain softens as the amount rises to the
/// film's own and no further past it, and never turns over, where a
/// blend carried past 1 would: stripes two pixels apart, the
/// lightest detail a frame has, read back by their own pattern.
#[test]
fn the_grain_never_turns_fine_detail_over() {
    let pack = pack();
    let n = 512;
    let r = Rect::new(0, 0, n, n);
    let stripes = |x: usize| if x.is_multiple_of(2) { 0.1f32 } else { -0.1 };
    let mut d = flat(r, [0.9; 3]);
    for p in d.iter_mut() {
        for (i, v) in p.data.iter_mut().enumerate() {
            *v += stripes(i % n);
        }
    }
    let kept = |amount: f64| {
        let g = GrainParams::default().at(amount);
        let plan = grain_plan(&pack.profiles["test_film"], &g, 5.8).unwrap();
        let out = grainy(&plan, 3, &d, n, n, r, 4);
        std::array::from_fn::<f64, 3, _>(|c| {
            let sum: f64 = (0..n * n)
                .map(|i| f64::from(out[c].data[i] * stripes(i % n)))
                .sum();
            sum / (n * n) as f64 / 0.01
        })
    };
    let own = kept(1.0);
    for c in 0..3 {
        assert!(own[c] > 0.0 && own[c] < 0.9, "{c}: {own:?}");
    }
    for amount in [0.01, 0.25, 0.5, 0.75, 1.25, 1.5, 2.0] {
        let got = kept(amount);
        for c in 0..3 {
            let s = amount.min(1.0);
            let want = (1.0 - s) + s * own[c];
            println!("{amount} {c}: {:.4} of {want:.4}", got[c]);
            assert!(got[c] > 0.0, "{amount} {c}: {}", got[c]);
            assert!(
                (got[c] - want).abs() < 0.02,
                "{amount} {c}: {} {want}",
                got[c]
            );
        }
    }
}

/// The variances of `b`-pixel block means of a plane `size` wide.
fn block_variance(p: &Plane, size: usize, b: usize) -> f64 {
    let k = size / b;
    let means: Vec<f32> = (0..k * k)
        .map(|i| {
            let (bx, by) = (i % k, i / k);
            let mut s = 0.0f32;
            for y in 0..b {
                for x in 0..b {
                    s += p.data[(by * b + y) * size + bx * b + x];
                }
            }
            s / (b * b) as f32
        })
        .collect();
    stats(&means).1
}

/// The grain of flat densities at a pitch, `n` pixels square.
fn flat_grain(g: &GrainParams, pixel_um: f64, n: usize) -> [Plane; 3] {
    let pack = pack();
    let plan = grain_plan(&pack.profiles["test_film"], g, pixel_um).unwrap();
    let r = Rect::new(0, 0, n, n);
    grainy(&plan, 3, &flat(r, [0.5, 0.9, 1.2]), n, n, r, 4)
}

#[test]
fn the_grain_is_the_same_on_the_film_at_half_resolution() {
    // A pixel at half resolution covers four at full: its grain
    // must be their mean's, and blocks of one film area alike at
    // every scale both resolve. Without the blurs, the counts alone:
    // to the estimate's own spread.
    let bare = GrainParams {
        blur: 0.0,
        blur_dye_clouds: 0.0,
        ..GrainParams::default()
    };
    let (n, m) = (512, 256);
    let full = flat_grain(&bare, 3.0, n);
    let half = flat_grain(&bare, 6.0, m);
    for c in 0..3 {
        let (mf, _) = stats(&full[c].data);
        let (mh, _) = stats(&half[c].data);
        assert!((mf / mh - 1.0).abs() < 0.005, "{c}: means {mf} {mh}");
        for b in [1usize, 2, 4, 8] {
            let (vf, vh) = (
                block_variance(&full[c], n, 2 * b),
                block_variance(&half[c], m, b),
            );
            let tol = 4.0 * (2.0 / ((m / b) * (m / b)) as f64).sqrt();
            assert!((vf / vh - 1.0).abs() < tol, "{c} at {b}: {vf} vs {vh}");
        }
    }
}

#[test]
fn the_grain_clouds_are_the_same_on_the_film_at_half_resolution() {
    // With the clouds, sized on the film: blocks much larger than a
    // cloud agree. (The last blur is in pixels, upstream's unit, a
    // scan's soften, and is off. Small blocks differ: a cloud of
    // half a pixel at the fine pitch spreads a block's grain past
    // its edge, and a quarter pixel at the coarse one, under the
    // truncated kernel's reach, does not: 15% at 2-by-2.)
    let clouds = GrainParams {
        blur: 0.0,
        ..GrainParams::default()
    };
    let (n, m) = (1024, 512);
    let full = flat_grain(&clouds, 3.0, n);
    let half = flat_grain(&clouds, 6.0, m);
    for c in 0..3 {
        let b = 8;
        let (vf, vh) = (
            block_variance(&full[c], n, 2 * b),
            block_variance(&half[c], m, b),
        );
        // The estimate's spread at 64² blocks, and up to 6% the
        // fine pitch's clouds leak over the block's edge.
        let tol = 0.06 + 3.0 * (2.0 / ((m / b) * (m / b)) as f64).sqrt();
        assert!((vf / vh - 1.0).abs() < tol, "{c} at {b}: {vf} vs {vh}");
    }
}

/// A frame reduced by a factor for a view that shows it smaller still
/// has the whole frame's grain there, at the sizes a factor stands
/// for, the one it is shown a pixel for a pixel at among them: both
/// read as the viewport reads them, bilinear taps spread over a view
/// pixel, as many a side as it covers of the whole frame's pixels,
/// four at most (`minify::taps`), whichever is read. With the blurs
/// left in pixels the grain is three quarters as strong at best. The
/// sizes on the film stay as they are.
#[test]
fn a_reduced_frame_s_grain_is_the_whole_one_s_seen_as_small() {
    /// The grain's rms in a view of the whole frame at `whole`, of
    /// its picture reduced by `k`, `n` pixels a side.
    fn seen(p: &Plane, n: usize, whole: f64, k: u32) -> f64 {
        let taps = (1.0 / whole).ceil().clamp(1.0, 4.0) as usize;
        let zoom = whole * f64::from(k);
        let at = |x: usize, y: usize| f64::from(p.data[y.min(n - 1) * n + x.min(n - 1)]);
        let read = |x: f64, y: f64| {
            let (x, y) = ((x - 0.5).max(0.0), (y - 0.5).max(0.0));
            let (i, j) = (x as usize, y as usize);
            let (fx, fy) = (x.fract(), y.fract());
            (at(i, j) * (1.0 - fx) + at(i + 1, j) * fx) * (1.0 - fy)
                + (at(i, j + 1) * (1.0 - fx) + at(i + 1, j + 1) * fx) * fy
        };
        let m = (n as f64 * zoom) as usize;
        let place = |v: usize, t: usize| (v as f64 + (t as f64 + 0.5) / taps as f64) / zoom;
        let mut view = Vec::with_capacity(m * m);
        for y in 0..m {
            for x in 0..m {
                let sum: f64 = (0..taps * taps)
                    .map(|t| read(place(x, t % taps), place(y, t / taps)))
                    .sum();
                view.push((sum / (taps * taps) as f64) as f32);
            }
        }
        stats(&view).1.sqrt()
    }
    let whole = defaults(5.0);
    assert_eq!(whole.clone().reduced_by(1), whole);
    for k in [2u32, 3, 4, 5] {
        let coarse = SpatialParams {
            pixel_um: 5.0 * f64::from(k),
            ..whole
        };
        let reduced = coarse.clone().reduced_by(k);
        assert_eq!(reduced.halation, whole.halation);
        assert_eq!(reduced.coupler_diffusion, whole.coupler_diffusion);
        let sigmas = |sp: &SpatialParams| {
            let (g, l) = (sp.grain.unwrap().blur, sp.glare.unwrap().blur);
            [g, l, sp.unsharp.unwrap().0]
        };
        assert_eq!(sigmas(&reduced), sigmas(&whole).map(|s| s / f64::from(k)));

        let m = 160;
        let n = m * k as usize;
        let full = flat_grain(&whole.grain.unwrap(), 5.0, n);
        let of = |sp: &SpatialParams| flat_grain(&sp.grain.unwrap(), sp.pixel_um, m);
        let (held, pixels) = (of(&reduced), of(&coarse));
        for past in [0.0, 0.1, 0.45, 0.9] {
            let zoom = 1.0 / (f64::from(k) + past);
            for c in 0..3 {
                let want = seen(&full[c], n, zoom, 1);
                let share = |p: &[Plane; 3]| seen(&p[c], m, zoom, k) / want;
                let (held, pixels) = (share(&held), share(&pixels));
                let at = format!("by {k} at 1/{}, {c}", f64::from(k) + past);
                assert!((0.92..1.12).contains(&held), "{at}: {held}");
                assert!(pixels < 0.75, "{at}, in pixels: {pixels}");
            }
        }
    }
}

#[test]
fn any_input_renders_finite_and_never_panics() {
    for amount in [1.0, 0.5, 2.0] {
        for color in [amount, 0.0, 1.5] {
            any_input_at(amount, color);
        }
    }
}

fn any_input_at(amount: f64, color: f64) {
    let sp = defaults(20.0);
    let f = film(&SpatialParams {
        halation: sp.halation.map(|h| h.at(amount)),
        grain: sp.grain.map(|g| g.split(amount, color)),
        ..sp
    });
    for (w, h) in [(0, 0), (1, 1), (1, 7), (7, 1), (3, 3)] {
        let mut img = Image::new(w, h);
        let odd = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e38,
            -1e38,
            0.0,
            1e-30,
            -0.5,
        ];
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = odd[i % odd.len()];
        }
        for path in [Path::Exact, Path::Table, Path::Folded] {
            let out = f.render(&img, path, 2);
            assert_eq!(out.data.len(), w * h * 3);
            assert!(
                out.data.iter().all(|v| v.is_finite()),
                "{w}x{h} {path:?}: {:?}",
                out.data
            );
        }
    }
    // A short buffer reads as black; a rectangle past the frame is
    // held to it.
    let img = Image {
        w: 4,
        h: 4,
        data: vec![0.2; 10],
    };
    assert_eq!(f.render(&img, Path::Table, 1).data.len(), 48);
    let out = f.render_rect(&scene(8, 8), Rect::new(6, 6, 10, 10), Path::Table, 1);
    assert_eq!((out.w, out.h), (2, 2));
}

#[test]
fn settings_out_of_range_are_errors() {
    let pack = pack();
    for px in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e9] {
        let r = Film::new(
            &pack,
            "test_film",
            "test_paper",
            &Params::new(),
            &SpatialParams::off(px),
        );
        assert!(matches!(r, Err(Error::Params(_))), "{px}");
    }
    let mut sp = defaults(6.0);
    sp.grain.as_mut().unwrap().uniformity[0] = 2.0;
    assert!(matches!(
        Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
        Err(Error::Params(_))
    ));
    let mut sp = defaults(6.0);
    sp.halation.as_mut().unwrap().first_sigma_um[1] = f64::NAN;
    assert!(matches!(
        Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
        Err(Error::Params(_))
    ));
    for share in [-0.1, 1.1, f64::NAN] {
        let mut sp = defaults(6.0);
        sp.grain.as_mut().unwrap().share = share;
        assert!(matches!(
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
            Err(Error::Params(_))
        ));
    }
    for swing in [0.5, f64::NAN, f64::INFINITY] {
        let mut sp = defaults(6.0);
        sp.grain.as_mut().unwrap().swing = swing;
        assert!(matches!(
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
            Err(Error::Params(_))
        ));
    }
    for (share, swing) in [(1.1, 1.0), (f64::NAN, 1.0), (1.0, 0.5), (1.0, f64::NAN)] {
        let mut sp = defaults(6.0);
        sp.grain.as_mut().unwrap().color = Some(grain::Strength { share, swing });
        assert!(matches!(
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
            Err(Error::Params(_))
        ));
    }
    // No sublayer curves, no grain.
    let bare = synthetic_pack();
    let r = Film::new(
        &bare,
        "test_film",
        "test_paper",
        &Params::new(),
        &defaults(6.0),
    );
    assert!(matches!(r, Err(Error::Stock { .. })));
}

#[test]
fn the_glare_folds_within_the_folds_own_error() {
    // The glare added after the folded scanner (the viewing white's
    // linear output times its share) against the table path, where
    // it is added to the scan's XYZ as upstream adds it: no further
    // from it than the fold itself is without the glare.
    use crate::color::{self, RgbSpace};
    let lab = |rgb: [f32; 3]| {
        let xyz = color::mulv(&RgbSpace::Rec2020.to_xyz(), rgb.map(f64::from));
        color::xyz_to_lab(xyz, color::xy_to_xyz(color::D65_XY))
    };
    let mut img = Image::new(64, 64);
    for (i, v) in img.data.iter_mut().enumerate() {
        let (px, c) = (i / 3, i % 3);
        let (x, y) = (px % 64, px / 64);
        *v = 0.001
            * 2f32.powf(x as f32 / 5.0)
            * [1.0, 0.6 + y as f32 / 80.0, 1.4 - y as f32 / 60.0][c];
    }
    let errors = |glare: bool| {
        let sp = SpatialParams {
            glare: glare.then(GlareParams::default),
            seed: 5,
            ..SpatialParams::off(6.0)
        };
        let f = film(&sp);
        let a = f.render(&img, Path::Table, 2);
        let b = f.render(&img, Path::Folded, 2);
        let de: Vec<f64> = (0..64 * 64)
            .map(|i| color::delta_e_2000(lab(a.at(i % 64, i / 64)), lab(b.at(i % 64, i / 64))))
            .collect();
        let max = de.iter().cloned().fold(0.0, f64::max);
        (max, de.iter().sum::<f64>() / de.len() as f64)
    };
    let (fold_max, fold_mean) = errors(false);
    let (glare_max, glare_mean) = errors(true);
    eprintln!(
        "fold alone: max {fold_max:.3} mean {fold_mean:.4}; with the glare folded: max {glare_max:.3} mean {glare_mean:.4}"
    );
    assert!(
        glare_max <= fold_max + 0.02,
        "{glare_max} against {fold_max}"
    );
    assert!(
        glare_mean <= fold_mean * 1.1 + 1e-3,
        "{glare_mean} against {fold_mean}"
    );
}

#[test]
fn shares_over_one_are_refused_and_the_halation_amount_is_not() {
    let pack = pack();
    let make = |h: Halation, c: CouplerDiffusion| {
        let sp = SpatialParams {
            halation: Some(h),
            coupler_diffusion: Some(c),
            ..SpatialParams::off(6.0)
        };
        Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp)
    };
    let base = Halation::for_film(&pack.profiles["test_film"]);
    let cd = CouplerDiffusion::default();
    assert!(make(base, cd).is_ok());
    let over = |h: Halation| matches!(make(h, cd), Err(Error::Params(_)));
    assert!(over(Halation {
        scatter_amount: 1.01,
        ..base
    }));
    for c in 0..3 {
        let mut h = base;
        h.scatter_tail_weight[c] = 1.01;
        assert!(over(h), "tail weight {c}");
    }
    assert!(matches!(
        make(
            base,
            CouplerDiffusion {
                tail_weight: 1.01,
                ..cd
            }
        ),
        Err(Error::Params(_))
    ));
    assert!(
        make(
            Halation {
                halation_amount: 3.0,
                ..base
            },
            cd
        )
        .is_ok()
    );
}

/// The search is its own definition: on an axis out of order its
/// answers are these, fixed, whatever another search (or a later
/// standard library) would say. Where a first-past-the-point scan
/// says 1, 3, and 3 (at 0.25, 0.4, and 0.45), this search's halvings
/// land on 3, 6, and 6; the GPU's twin makes the same steps.
#[test]
fn the_search_on_an_axis_out_of_order_is_its_own() {
    let xs = [0.0, 0.3, 0.2, 0.5, 0.4, 0.4, 0.9, 0.8, 1.0];
    for (x, want) in [
        (-0.1, 0),
        (0.0, 1),
        (0.1, 1),
        (0.25, 3),
        (0.3, 3),
        (0.35, 3),
        (0.4, 6),
        (0.45, 6),
        (0.5, 6),
        (0.85, 6),
        (0.9, 8),
        (0.95, 8),
        (1.0, 9),
        (1.5, 9),
    ] {
        assert_eq!(partition_point(&xs, x), want, "at {x}");
    }
    assert_eq!(partition_point(&[], 0.5), 0);
    assert_eq!(partition_point(&[0.5], 0.5), 1);
    assert_eq!(partition_point(&[0.5], 0.4), 0);
}

/// The search spelled out was the standard library's when it was
/// written, on axes in order and out of it: so spelling it out moved
/// no print. Should a later standard library search otherwise, this
/// fails and the fixed answers above stand.
#[test]
fn the_search_is_the_standard_librarys() {
    let mut state = 7u64;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    for len in [0usize, 1, 2, 3, 7, 16, 255, 256, 257, 1000] {
        for wiggle in [0.0, 0.01, 0.5] {
            let xs: Vec<f64> = (0..len)
                .map(|i| i as f64 / len.max(1) as f64 + wiggle * (next() - 0.5))
                .collect();
            for _ in 0..200 {
                let x = 1.2 * next() - 0.1;
                assert_eq!(
                    partition_point(&xs, x),
                    xs.partition_point(|v| *v <= x),
                    "{len} {wiggle} {x}"
                );
            }
        }
    }
}

#[test]
fn the_pitch_is_upstreams() {
    assert!((pixel_um(35.0, 6000, 4000) - 35000.0 / 6000.0).abs() < 1e-12);
    assert_eq!(pixel_um(35.0, 0, 0), 35000.0);
}
