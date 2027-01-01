use super::*;
use crate::develop::noise::tests::Gauss;

fn field(w: usize, h: usize, level: f32, model: &NoiseModel, seed: u64) -> Vec<f32> {
    let mut g = Gauss(seed);
    (0..w * h)
        .map(|i| level + g.next() * model.sigma(i % 2, level))
        .collect()
}

#[test]
fn finds_the_outliers_and_nothing_else() {
    let (w, h) = (128, 96);
    let model = NoiseModel {
        a: [2e-3; 3],
        b: [1e-5; 3],
    };
    let mut samples = field(w, h, 0.4, &model, 5);
    let sigma = model.sigma(1, 0.4);
    let hot = [(10, 11), (50, 77), (92, 3), (40, 40)];
    let dead = [(20, 64), (70, 100)];
    // Defects: several times the level, or a small fraction of it,
    // which is many sigmas either way.
    for &(y, x) in &hot {
        samples[y * w + x] = 2.0;
    }
    for &(y, x) in &dead {
        samples[y * w + x] = 0.02;
    }
    let before = samples.clone();
    let stats = fix_hot_pixels(
        &mut samples,
        w,
        h,
        &CfaPattern::rggb(),
        &model,
        &HotPixelOptions::default(),
    )
    .unwrap();
    assert_eq!(stats, HotPixelStats { hot: 4, dead: 2 });
    for &(y, x) in hot.iter().chain(&dead) {
        let v = samples[y * w + x];
        assert!((v - 0.4).abs() < 4.0 * sigma, "({x},{y}) -> {v}");
    }
    let changed = samples.iter().zip(&before).filter(|(a, b)| a != b).count();
    assert_eq!(changed, 6, "nothing else touched");
}

#[test]
fn a_small_highlight_survives_and_a_dot_does_not() {
    let (w, h) = (64, 64);
    let model = NoiseModel {
        a: [1e-3; 3],
        b: [1e-5; 3],
    };
    let mut samples = field(w, h, 0.1, &model, 9);
    // A 5x5 highlight: every photosite in it has a same-color
    // neighbor two away that is also in it.
    for y in 20..25 {
        for x in 20..25 {
            samples[y * w + x] = 0.9;
        }
    }
    // A single bright photosite.
    samples[40 * w + 40] = 0.9;
    let stats = fix_hot_pixels(
        &mut samples,
        w,
        h,
        &CfaPattern::rggb(),
        &model,
        &HotPixelOptions::default(),
    )
    .unwrap();
    assert_eq!(stats, HotPixelStats { hot: 1, dead: 0 });
    assert!(samples[40 * w + 40] < 0.2);
    for y in 20..25 {
        for x in 20..25 {
            assert_eq!(samples[y * w + x], 0.9, "({x},{y})");
        }
    }
}

/// The base-ISO noise of a clean sensor, and a flat grey mosaic
/// carrying it.
fn base_iso() -> NoiseModel {
    NoiseModel {
        a: [1e-3; 3],
        b: [1e-5; 3],
    }
}

fn repair(samples: &mut [f32], w: usize, h: usize, options: HotPixelOptions) -> HotPixelStats {
    fix_both(samples, w, h, &CfaPattern::rggb(), &options)
}

/// The repair with `options`; with the normal ones, the aggressive
/// repair as well, which must agree: every case built for the normal
/// repair (a glint, a star, texture, read noise at black) holds
/// for the aggressive one too. The tests where they part ask for
/// each by name.
fn fix_both(
    samples: &mut [f32],
    w: usize,
    h: usize,
    pattern: &CfaPattern,
    options: &HotPixelOptions,
) -> HotPixelStats {
    let mut other = samples.to_vec();
    let stats = fix_hot_pixels(samples, w, h, pattern, &base_iso(), options).unwrap();
    if *options == HotPixelOptions::default() {
        let aggressive = HotPixelOptions::aggressive();
        let also = fix_hot_pixels(&mut other, w, h, pattern, &base_iso(), &aggressive);
        assert_eq!(also.unwrap(), stats, "the aggressive repair parts");
        assert!(other == samples, "the aggressive repair parts");
    }
    stats
}

const OLD_RULE: HotPixelOptions = HotPixelOptions {
    sigmas: DEFAULT_SIGMAS,
    ratio: DEFAULT_RATIO,
    others: f32::INFINITY,
    floor: DEFAULT_SIGMAS,
    share: 0.0,
    cluster: f32::INFINITY,
};

/// The area under a unit Gaussian of deviation `s` centered at `c`
/// between `a` and `b`.
fn gauss_share(a: f64, b: f64, c: f64, s: f64) -> f64 {
    let phi = |z: f64| 0.5 * (1.0 + erf(z / std::f64::consts::SQRT_2));
    phi((b - c) / s) - phi((a - c) / s)
}

/// Abramowitz and Stegun 7.1.26, to 1.5e-7: enough for a test spot.
fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-x * x).exp();
    y.copysign(x)
}

/// A sharp point of white light split between two sites, as a lens
/// with no anti-alias filter draws a star or a glint: a Gaussian of
/// 0.40 and 0.45 photosites' deviation, integrated over each site,
/// centered on the line between two sites one above the other or
/// side by side, at several offsets along it. It lights two sites
/// of different colors and its other neighbors at a seventh of
/// them and less, as a pair of defects might; it must stay.
#[test]
fn a_sharp_point_split_between_two_sites_stays() {
    let (w, h) = (64usize, 64usize);
    let model = base_iso();
    for s in [0.40f64, 0.45] {
        for vertical in [true, false] {
            for along in [0.0f64, 0.1, 0.2, 0.3] {
                for (cy, cx) in [(30usize, 30usize), (31, 30), (30, 31), (31, 31)] {
                    // The center: between (cy, cx) and the site below
                    // or beside it, moved `along` the other way.
                    let (yc, xc) = if vertical {
                        (cy as f64 + 0.5, cx as f64 + along)
                    } else {
                        (cy as f64 + along, cx as f64 + 0.5)
                    };
                    let mut samples = vec![0.02f32; w * h];
                    for y in cy - 4..cy + 6 {
                        for x in cx - 4..cx + 6 {
                            let (fy, fx) = (y as f64, x as f64);
                            let share = gauss_share(fy - 0.5, fy + 0.5, yc, s)
                                * gauss_share(fx - 0.5, fx + 0.5, xc, s);
                            samples[y * w + x] += (0.9 * share) as f32;
                        }
                    }
                    let shot = samples.clone();
                    fix_hot_pixels(
                        &mut samples,
                        w,
                        h,
                        &CfaPattern::rggb(),
                        &model,
                        &HotPixelOptions::default(),
                    )
                    .unwrap();
                    assert_eq!(
                        samples,
                        shot,
                        "deviation {s}, {} at ({cy},{cx}), {along} along",
                        if vertical { "vertical" } else { "side by side" }
                    );
                }
            }
        }
    }
}

/// A sharp point of white light centered on one site, the sharpest
/// a lens draws a star: at 0.40 photosites' deviation the sites
/// beside it take 0.13 of its excess, which is more than a defect's
/// bleed and must keep it a picture.
#[test]
fn a_sharp_point_on_one_site_stays() {
    let (w, h) = (64usize, 64usize);
    let model = base_iso();
    for s in [0.40f64, 0.45] {
        for (cy, cx) in [(30usize, 30usize), (31, 30), (30, 31), (31, 31)] {
            let mut samples = vec![0.02f32; w * h];
            for y in cy - 4..cy + 5 {
                for x in cx - 4..cx + 5 {
                    let (dy, dx) = (y as f64 - cy as f64, x as f64 - cx as f64);
                    let share = gauss_share(dy - 0.5, dy + 0.5, 0.0, s)
                        * gauss_share(dx - 0.5, dx + 0.5, 0.0, s);
                    samples[y * w + x] += (0.9 * share) as f32;
                }
            }
            let found = candidates(
                &samples,
                w,
                h,
                &CfaPattern::rggb(),
                &model,
                DEFAULT_SIGMAS,
                DEFAULT_RATIO,
                Cluster {
                    ratio: CLUSTER_RATIO,
                    sigmas: DEFAULT_SIGMAS,
                },
            )
            .unwrap();
            // The center, and at the wider deviation the sites
            // beside it too, which a same-color partner across the
            // center makes a cluster; the center lights each of them.
            let center = found
                .iter()
                .find(|c| c.index == cy * w + cx)
                .unwrap_or_else(|| panic!("deviation {s} at ({cy},{cx})"));
            let share = center.others_share(OTHERS_SIGMAS);
            assert!(share > 1.5 * OTHERS_SHARE, "{share}");
            for c in &found {
                assert!(c.others_follow(DEFAULT_OTHERS, OTHERS_SIGMAS, OTHERS_SHARE));
            }
            let shot = samples.clone();
            repair(&mut samples, w, h, HotPixelOptions::default());
            assert_eq!(samples, shot, "deviation {s} at ({cy},{cx})");
        }
    }
}

#[test]
fn the_gate_falls_with_the_density_of_defects() {
    let (s, f) = (DEFAULT_SIGMAS, DEFAULT_FLOOR);
    assert_eq!(gate(0.0, s, f), s);
    assert_eq!(gate(DENSE_FROM, s, f), s);
    assert!((gate(DENSE_AT, s, f) - f).abs() < 1e-5);
    assert_eq!(gate(1000.0, s, f), f);
    // Halfway along the logarithm, halfway down.
    let mid = (DENSE_FROM * DENSE_AT).sqrt();
    assert!((gate(mid, s, f) - (s + f) / 2.0).abs() < 1e-4);
    // A floor at or above the sigmas holds the gate.
    assert_eq!(gate(1000.0, s, s), s);
    assert_eq!(gate(1000.0, s, 7.0), s);
}

/// A dark frame with weak defects at five sigmas: the repair takes
/// them when strong defects round them say the frame is full of
/// defects, and leaves them when there are too few to say so. A
/// site under the floor stays either way.
/// A gate asked for at three sigmas, under the default floor of
/// four, still falls on a dense frame: to two, its floor's share of
/// three, where a floor of four left it standing at three.
#[test]
fn a_low_gate_still_falls_where_defects_are_dense() {
    assert_eq!(
        HotPixelOptions::aggressive_at(DEFAULT_SIGMAS),
        HotPixelOptions::aggressive()
    );
    assert_eq!(HotPixelOptions::aggressive_at(8.0).floor, DEFAULT_FLOOR);
    let (w, h) = (512usize, 512usize);
    let model = NoiseModel {
        a: [1e-6; 3],
        b: [1e-10; 3],
    };
    let level = MIN_SIGMA;
    let at = |z: f32| level + z * MIN_SIGMA;
    let slots: Vec<usize> = (1..31)
        .flat_map(|r| (1..31).map(move |c| (16 * r + 3) * w + 16 * c + 5))
        .collect();
    let mut samples = vec![level; w * h];
    for &i in &slots[..40] {
        samples[i] = at(20.0);
    }
    for &i in &slots[40..50] {
        samples[i] = at(2.5);
    }
    let options = HotPixelOptions::aggressive_at(3.0);
    let stats = fix_hot_pixels(&mut samples, w, h, &CfaPattern::rggb(), &model, &options).unwrap();
    assert_eq!(stats.hot, 50);
}

#[test]
fn weak_defects_go_where_strong_ones_are_dense() {
    let (w, h) = (512usize, 512usize);
    // A clean model under the floor of the noise, so every site's
    // sigma is `MIN_SIGMA` and a level is so many sigmas exactly.
    let model = NoiseModel {
        a: [1e-6; 3],
        b: [1e-10; 3],
    };
    let level = MIN_SIGMA;
    let at = |z: f32| level + z * MIN_SIGMA;
    // Slots sixteen apart, away from the edge.
    let slots: Vec<usize> = (1..31)
        .flat_map(|r| (1..31).map(move |c| (16 * r + 3) * w + 16 * c + 5))
        .collect();
    let run = |strong: usize| {
        let mut samples = vec![level; w * h];
        let (strong_sites, rest) = slots.split_at(strong);
        let (weak, under) = rest.split_at(10);
        for &i in strong_sites {
            samples[i] = at(20.0);
        }
        for &i in weak {
            samples[i] = at(5.0);
        }
        for &i in &under[..10] {
            samples[i] = at(3.5);
        }
        let options = HotPixelOptions::aggressive();
        let stats =
            fix_hot_pixels(&mut samples, w, h, &CfaPattern::rggb(), &model, &options).unwrap();
        let weak_left = weak.iter().filter(|&&i| samples[i] > level).count();
        let under_left = under[..10].iter().filter(|&&i| samples[i] > level).count();
        (stats.hot, weak_left, under_left)
    };
    // 40 strong on a quarter of a megapixel: 160 a megapixel.
    assert_eq!(run(40), (50, 0, 10));
    // Five: below the count that moves the gate.
    assert_eq!(run(5), (5, 10, 10));
    // The normal repair, its floor at the sigmas, takes the strong alone.
    let mut samples = vec![level; w * h];
    for &i in &slots[..40] {
        samples[i] = at(20.0);
    }
    for &i in &slots[40..50] {
        samples[i] = at(5.0);
    }
    let normal = HotPixelOptions::default();
    let stats = fix_hot_pixels(&mut samples, w, h, &CfaPattern::rggb(), &model, &normal).unwrap();
    assert_eq!(stats.hot, 40);
}

/// A defect that bleeds a few hundredths of its excess into the
/// photosite beside it, as the lanterns' recurring site of §229
/// does: that neighbor stands many times its background and past
/// the sigmas, so only the share keeps it from sparing the defect.
#[test]
fn a_defects_bleed_does_not_spare_it() {
    let (w, h) = (64usize, 64usize);
    let model = base_iso();
    for bleed in [0.03f32, 0.06] {
        for (y, x) in [(30usize, 30usize), (31, 30), (30, 31), (31, 31)] {
            let mut samples = field(w, h, 0.01, &model, 31 + y as u64 * 2 + x as u64);
            let defect = y * w + x;
            samples[defect] = 0.9;
            samples[defect + 1] += bleed * (0.9 - 0.01);
            let found = candidates(
                &samples,
                w,
                h,
                &CfaPattern::rggb(),
                &model,
                DEFAULT_SIGMAS,
                DEFAULT_RATIO,
                Cluster {
                    ratio: CLUSTER_RATIO,
                    sigmas: DEFAULT_SIGMAS,
                },
            )
            .unwrap();
            let c = found.iter().find(|c| c.index == defect).unwrap();
            // The normal repair, which counts any share, spares it.
            assert!(c.others_follow(DEFAULT_OTHERS, OTHERS_SIGMAS, 0.0));
            let mut normal = samples.clone();
            let normal_options = HotPixelOptions::default();
            let rggb = CfaPattern::rggb();
            let kept = fix_hot_pixels(&mut normal, w, h, &rggb, &model, &normal_options);
            assert_eq!(kept.unwrap().hot, 0);
            let stats = repair(&mut samples, w, h, HotPixelOptions::aggressive());
            assert_eq!(stats.hot, 1, "bleed {bleed} at ({y},{x})");
            assert!(samples[defect] < 0.05, "{}", samples[defect]);
        }
    }
}

#[test]
fn a_one_color_site_goes_and_a_white_glint_stays() {
    let (w, h) = (96, 64);
    let model = base_iso();
    let clean = field(w, h, 0.1, &model, 21);
    let mut samples = clean.clone();
    // A hot blue photosite (RGGB: odd row, odd column), the defect
    // the backlit couple has: one color far up, the sites round it
    // at the background.
    let defect = 21 * w + 21;
    samples[defect] = 0.9;
    // A glint two photosites across: one 2x2 cell, every color lit.
    let glint = [(20, 60), (20, 61), (21, 60), (21, 61)];
    // A catchlight on a site: a 3x3 white point, the center
    // brightest, as the lens spreads one.
    let catchlight: Vec<(usize, usize, f32)> = (-1isize..=1)
        .flat_map(|dy| (-1isize..=1).map(move |dx| (dy, dx)))
        .map(|(dy, dx)| {
            let v = if dy == 0 && dx == 0 { 0.95 } else { 0.5 };
            ((44 + dy) as usize, (40 + dx) as usize, v)
        })
        .collect();
    for &(y, x) in &glint {
        samples[y * w + x] = 0.9;
    }
    for &(y, x, v) in &catchlight {
        samples[y * w + x] = v;
    }
    let shot = samples.clone();

    // The same-color test alone takes the glint's four sites and the
    // catchlight's center along with the defect.
    let mut old = shot.clone();
    let stats = repair(&mut old, w, h, OLD_RULE);
    assert_eq!(stats.hot, 6, "{stats:?}");
    assert!(
        old[44 * w + 40] < 0.6,
        "the old rule darkened the catchlight"
    );

    let stats = repair(&mut samples, w, h, HotPixelOptions::default());
    assert_eq!(stats, HotPixelStats { hot: 1, dead: 0 });
    assert!((samples[defect] - 0.1).abs() < 0.02, "{}", samples[defect]);
    let changed: Vec<usize> = (0..w * h).filter(|&i| samples[i] != shot[i]).collect();
    assert_eq!(changed, [defect], "glint and catchlight as shot");
}

#[test]
fn a_dead_site_goes_and_a_dark_speck_stays() {
    let (w, h) = (64, 64);
    let model = base_iso();
    let mut samples = field(w, h, 0.4, &model, 33);
    // A dead green site, and a speck of dark texture one cell
    // across (every color down).
    let defect = 30 * w + 31;
    samples[defect] = 0.01;
    for (y, x) in [(10, 50), (10, 51), (11, 50), (11, 51)] {
        samples[y * w + x] = 0.02;
    }
    let shot = samples.clone();
    let stats = repair(&mut samples, w, h, HotPixelOptions::default());
    assert_eq!(stats, HotPixelStats { hot: 0, dead: 1 });
    let changed: Vec<usize> = (0..w * h).filter(|&i| samples[i] != shot[i]).collect();
    assert_eq!(changed, [defect]);
    let mut old = shot;
    assert_eq!(repair(&mut old, w, h, OLD_RULE).dead, 5);
}

#[test]
fn fine_texture_is_left_alone() {
    // Texture at the scale of one 2x2 cell, with a contrast wide
    // enough that cells often stand three times above every cell
    // round them: specks of foliage or fur at base ISO, where the
    // noise is no help. Every color of a cell moves together, as
    // anything the lens drew does, with a color of its own.
    let (w, h) = (256, 256);
    let model = base_iso();
    let mut g = Gauss(77);
    let cells: Vec<f32> = (0..(w / 2) * (h / 2))
        .map(|_| 0.05 * (1.2 * g.next()).exp())
        .collect();
    let tint = [0.6f32, 1.0, 0.8];
    let mut samples: Vec<f32> = (0..w * h)
        .map(|i| {
            let (y, x) = (i / w, i % w);
            let c = CfaPattern::rggb().color_at(y, x).rgb_index().unwrap();
            let v = (cells[(y / 2) * (w / 2) + x / 2] * tint[c]).min(1.0);
            v + g.next() * model.sigma(c, v)
        })
        .collect();
    let shot = samples.clone();
    let old = repair(&mut shot.clone(), w, h, OLD_RULE);
    assert!(
        old.hot + old.dead > 20,
        "the old rule takes texture: {old:?}"
    );
    let stats = repair(&mut samples, w, h, HotPixelOptions::default());
    assert_eq!(stats, HotPixelStats::default());
    assert_eq!(samples, shot);
}

#[test]
fn the_others_are_judged_on_their_own_background() {
    // A hot red site on a background the scene makes uneven across
    // colors (strong green, faint blue): the other colors are
    // judged against their own level, not the candidate's.
    let (w, h) = (48, 48);
    let model = base_iso();
    let mut g = Gauss(5);
    let level = [0.05f32, 0.4, 0.02];
    let mut samples: Vec<f32> = (0..w * h)
        .map(|i| {
            let c = CfaPattern::rggb()
                .color_at(i / w, i % w)
                .rgb_index()
                .unwrap();
            level[c] + g.next() * model.sigma(c, level[c])
        })
        .collect();
    samples[20 * w + 20] = 0.6;
    let found = candidates(
        &samples,
        w,
        h,
        &CfaPattern::rggb(),
        &model,
        DEFAULT_SIGMAS,
        DEFAULT_RATIO,
        Cluster::NONE,
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    let c = found[0];
    assert!(c.hot && c.index == 20 * w + 20);
    for (n, want) in c.others.iter().flatten().zip([0.4, 0.4, 0.02]) {
        assert!((n.background - want).abs() < 0.2 * want, "{n:?}");
    }
    assert!(!c.others_follow(DEFAULT_OTHERS, OTHERS_SIGMAS, OTHERS_SHARE));
    assert_eq!(
        repair(&mut samples, w, h, HotPixelOptions::default()).hot,
        1
    );
}

/// A flat field of three colors at their own levels, on `pattern`.
fn colored(w: usize, h: usize, pattern: &CfaPattern, seed: u64) -> Vec<f32> {
    let model = base_iso();
    let level = [0.10f32, 0.20, 0.08];
    let mut g = Gauss(seed);
    (0..w * h)
        .map(|i| {
            let c = pattern.color_at(i / w, i % w).rgb_index().unwrap();
            level[c] + g.next() * model.sigma(c, level[c])
        })
        .collect()
}

/// A defect every frame of one 26 MP X-Trans body carries: three
/// greens of one row, at x, x+2 and x+3, the site between them
/// dark, the middle one weaker. Each green has the other two among
/// its same-color neighbors, so against its brightest neighbor none
/// is a defect, and the normal repair leaves them; the aggressive
/// one sets the other two aside as one defect with each and takes
/// all three. The same three sites lit with every color round
/// them, as the lens draws a line, stay.
#[test]
fn three_greens_in_a_row_go_and_a_line_stays() {
    let (w, h) = (48usize, 48usize);
    let pattern = CfaPattern::xtrans();
    let green = |y: usize, x: usize| pattern.color_at(y, x).rgb_index() == Some(1);
    let (y, x) = (20..26)
        .flat_map(|y| (20..26).map(move |x| (y, x)))
        .find(|&(y, x)| green(y, x) && !green(y, x + 1) && green(y, x + 2) && green(y, x + 3))
        .expect("X-Trans has a row of G . G G");
    let dark: Vec<f32> = colored(w, h, &pattern, 41)
        .iter()
        .map(|v| v * 0.1)
        .collect();
    let sites = [y * w + x, y * w + x + 2, y * w + x + 3];

    let mut s = dark.clone();
    for (&i, v) in sites.iter().zip([0.5f32, 0.35, 0.5]) {
        s[i] = v;
    }
    let aggressive = HotPixelOptions::aggressive();
    let normal = HotPixelOptions::default();
    let mut kept = s.clone();
    let kept = fix_hot_pixels(&mut kept, w, h, &pattern, &base_iso(), &normal);
    assert_eq!(kept.unwrap().hot, 0);
    assert_eq!(fix_both(&mut s, w, h, &pattern, &aggressive).hot, 3);
    for &i in &sites {
        assert!(s[i] < 0.05, "{}", s[i]);
    }

    // A thin line through them, as a lens draws one: its core on
    // their row and a fifth of white on the rows either side, so
    // every color round each site is lit. (A line one photosite
    // tall would leave the green at its end with only the green
    // beside it lit, which is the defect's shape; no lens draws
    // one.)
    let mut s = dark.clone();
    for xx in x - 1..=x + 4 {
        s[y * w + xx] = 0.5;
        s[(y - 1) * w + xx] = 0.2;
        s[(y + 1) * w + xx] = 0.2;
    }
    let shot = s.clone();
    assert_eq!(fix_both(&mut s, w, h, &pattern, &aggressive).hot, 0);
    assert_eq!(s, shot);
}

/// A green beside a brighter green, on a clean dark X-Trans frame
/// with too few defects to lower the gate: its partner is set aside
/// as part of one defect only past the full gate's sigmas, not past
/// the floor the scan is taken down to. At five sigmas over the
/// median the partner is the green's reference, and the green,
/// under three times it, stays; at eight both go.
#[test]
fn a_cluster_partner_counts_only_past_the_gate() {
    let (w, h) = (48usize, 48usize);
    let pattern = CfaPattern::xtrans();
    let model = NoiseModel {
        a: [1e-6; 3],
        b: [1e-10; 3],
    };
    let level = MIN_SIGMA;
    let at = |z: f32| level + z * MIN_SIGMA;
    let green = |y: usize, x: usize| pattern.color_at(y, x).rgb_index() == Some(1);
    let (y, x) = (20..26)
        .flat_map(|y| (20..26).map(move |x| (y, x)))
        .find(|&(y, x)| green(y, x) && green(y, x + 1))
        .expect("X-Trans has two greens side by side");
    let options = HotPixelOptions::aggressive();
    let run = |partner: f32| {
        let mut s = vec![level; w * h];
        s[y * w + x] = at(15.0);
        s[y * w + x + 1] = at(partner);
        fix_hot_pixels(&mut s, w, h, &pattern, &model, &options).unwrap()
    };
    assert_eq!(run(5.0).hot, 0);
    assert_eq!(run(8.0).hot, 2);
}

/// A red or a blue X-Trans site reads eleven same-color neighbors
/// in its 7x7, padded to sixteen with the first again. With its
/// partner at any of the eleven, the partner counts once towards
/// the neighbors at the site's level, so the pair goes as a
/// defect of two sites, as the green pair does above.
#[test]
fn a_red_or_blue_partner_counts_once_wherever_it_lies() {
    let (w, h) = (48usize, 48usize);
    let pattern = CfaPattern::xtrans();
    let model = NoiseModel {
        a: [1e-6; 3],
        b: [1e-10; 3],
    };
    let level = MIN_SIGMA;
    let at = |z: f32| level + z * MIN_SIGMA;
    let options = HotPixelOptions::aggressive();
    for color in [0, 2] {
        let (y, x) = (20..26)
            .flat_map(|y| (20..26).map(move |x| (y, x)))
            .find(|&(y, x)| pattern.color_at(y, x).rgb_index() == Some(color))
            .expect("X-Trans has red and blue sites");
        let same = of_color(&pattern, y, x, color, 3);
        assert!(same.len() < XTRANS_SAME, "{} neighbors", same.len());
        for (dy, dx) in same {
            let mut s = vec![level; w * h];
            s[y * w + x] = at(15.0);
            let partner = (y as isize + dy) as usize * w + (x as isize + dx) as usize;
            s[partner] = at(8.0);
            let stats = fix_hot_pixels(&mut s, w, h, &pattern, &model, &options).unwrap();
            assert_eq!(stats.hot, 2, "color {color}, partner at ({dy}, {dx})");
        }
    }
}

fn fix_on(samples: &mut [f32], w: usize, h: usize, pattern: &CfaPattern) -> HotPixelStats {
    fix_both(samples, w, h, pattern, &HotPixelOptions::default())
}

#[test]
fn every_phase_and_parity_reads_its_neighbors_right() {
    let (w, h) = (40usize, 40usize);
    for phase in 0..4 {
        let pattern = CfaPattern::rggb().shifted(phase & 1, phase >> 1);
        for (cy, cx) in [(20usize, 20usize), (20, 21), (21, 20), (21, 21)] {
            let ci = cy * w + cx;
            let seed = 7 + (phase * 1000 + ci) as u64;
            let at = |dy: isize, dx: isize| {
                (cy as isize + dy) as usize * w + (cx as isize + dx) as usize
            };
            let tag = format!("phase {phase}, site ({cy},{cx})");

            // A lone hot site goes, and nothing else changes.
            let mut s = colored(w, h, &pattern, seed);
            s[ci] = 0.9;
            let shot = s.clone();
            assert_eq!(fix_on(&mut s, w, h, &pattern).hot, 1, "{tag}");
            let changed: Vec<usize> = (0..w * h).filter(|&i| s[i] != shot[i]).collect();
            assert_eq!(changed, [ci], "{tag}");

            // Any one adjacent site lit to two and a half times its
            // level spares it (short of three, where the lit site
            // would be a candidate of its own).
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    if (dy, dx) == (0, 0) {
                        continue;
                    }
                    let mut s = shot.clone();
                    s[at(dy, dx)] *= 2.5;
                    assert_eq!(
                        fix_on(&mut s, w, h, &pattern).hot,
                        0,
                        "{tag}: adjacent ({dy},{dx}) lit"
                    );
                }
            }

            // A site two or three out lit does not.
            for (dy, dx) in [
                (0isize, 3isize),
                (2, 1),
                (-2, -3),
                (3, 0),
                (1, -2),
                (3, 3),
                (-3, 1),
                (-1, -3),
            ] {
                let mut s = shot.clone();
                s[at(dy, dx)] *= 2.5;
                assert_eq!(
                    fix_on(&mut s, w, h, &pattern).hot,
                    1,
                    "{tag}: ring ({dy},{dx}) lit"
                );
            }

            // The dead mirror: a lone dark site goes, and one with
            // any adjacent site dark too stays.
            let mut dark = colored(w, h, &pattern, seed + 1);
            dark[ci] = 0.001;
            let mut s = dark.clone();
            assert_eq!(fix_on(&mut s, w, h, &pattern).dead, 1, "{tag}: dead");
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    if (dy, dx) == (0, 0) {
                        continue;
                    }
                    let mut s = dark.clone();
                    s[at(dy, dx)] = 0.001;
                    assert_eq!(
                        fix_on(&mut s, w, h, &pattern).dead,
                        0,
                        "{tag}: dead, adjacent ({dy},{dx}) dark"
                    );
                }
            }
        }

        // The edge band: three sites, never judged.
        for (x, want) in [(2usize, 0usize), (3, 1), (w - 3, 0), (w - 4, 1)] {
            let mut s = colored(w, h, &pattern, 99);
            s[20 * w + x] = 0.9;
            assert_eq!(
                fix_on(&mut s, w, h, &pattern).hot,
                want,
                "phase {phase}, edge x = {x}"
            );
        }
    }
}

#[test]
fn read_noise_at_clamped_black_is_not_a_defect() {
    // A dark frame's shadows: read noise of about three units of a
    // 14-bit raw, clamped at black as the levels are, and the
    // noise estimate's usual answer there, a read noise of zero.
    let (w, h) = (512, 512);
    let read = 1.8e-4f32;
    let mut g = Gauss(41);
    let mut samples: Vec<f32> = (0..w * h).map(|_| (g.next() * read).max(0.0)).collect();
    let blind = NoiseModel {
        a: [1e-4; 3],
        b: [0.0; 3],
    };
    let shot = samples.clone();
    let stats = fix_hot_pixels(
        &mut samples,
        w,
        h,
        &CfaPattern::rggb(),
        &blind,
        &HotPixelOptions::default(),
    )
    .unwrap();
    assert_eq!(stats, HotPixelStats::default());
    assert_eq!(samples, shot);
    // A real defect in the same dark still goes: forty units.
    samples[100 * w + 101] = 0.0025;
    let stats = fix_hot_pixels(
        &mut samples,
        w,
        h,
        &CfaPattern::rggb(),
        &blind,
        &HotPixelOptions::default(),
    )
    .unwrap();
    assert_eq!(stats, HotPixelStats { hot: 1, dead: 0 });
}

/// X-Trans at several phases, every site of the period: a lone hot
/// or dead site goes and nothing else changes; any adjacent site lit
/// to two and a half times its level (or dark) with it spares it, a
/// same-color one of a 2x2 green block as much as one of another
/// color; a site of another color two or three out lit to twice its
/// level does not. Twice there, not the Bayer test's two and a
/// half: the ring was set when a red or blue site read the five
/// same-color sites of its 5x5, where a noisy site lit by two and
/// a half could stand three times above all five, a candidate of
/// its own; the 7x7's eleven leave it at two, which the texture
/// test holds.
#[test]
fn every_x_trans_site_reads_its_neighbors_right() {
    let (w, h) = (40usize, 40usize);
    for (px, py) in [(0usize, 0usize), (2, 2), (5, 3)] {
        let pattern = CfaPattern::xtrans().shifted(px, py);
        let color = |y: isize, x: isize| pattern.color_at(y as usize, x as usize);
        for (cy, cx) in (17..23usize).flat_map(|y| (17..23usize).map(move |x| (y, x))) {
            let ci = cy * w + cx;
            let seed = 5 + (px * 1000 + ci) as u64;
            let at = |dy: isize, dx: isize| {
                (cy as isize + dy) as usize * w + (cx as isize + dx) as usize
            };
            let tag = format!("phase ({px},{py}), site ({cy},{cx})");

            let mut s = colored(w, h, &pattern, seed);
            s[ci] = 0.9;
            let shot = s.clone();
            assert_eq!(fix_on(&mut s, w, h, &pattern).hot, 1, "{tag}");
            let changed: Vec<usize> = (0..w * h).filter(|&i| s[i] != shot[i]).collect();
            assert_eq!(changed, [ci], "{tag}");

            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    if (dy, dx) == (0, 0) {
                        continue;
                    }
                    let mut s = shot.clone();
                    s[at(dy, dx)] *= 2.5;
                    assert_eq!(
                        fix_on(&mut s, w, h, &pattern).hot,
                        0,
                        "{tag}: adjacent ({dy},{dx}) lit"
                    );
                }
            }

            let own = color(cy as isize, cx as isize);
            for dy in -3isize..=3 {
                for dx in -3isize..=3 {
                    let (y, x) = (cy as isize + dy, cx as isize + dx);
                    if dy.abs().max(dx.abs()) < 2 || color(y, x) == own {
                        continue;
                    }
                    let mut s = shot.clone();
                    s[at(dy, dx)] *= 2.0;
                    assert_eq!(
                        fix_on(&mut s, w, h, &pattern).hot,
                        1,
                        "{tag}: ring ({dy},{dx}) lit"
                    );
                }
            }

            let mut dark = colored(w, h, &pattern, seed + 1);
            dark[ci] = 0.001;
            let mut s = dark.clone();
            assert_eq!(fix_on(&mut s, w, h, &pattern).dead, 1, "{tag}: dead");
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    if (dy, dx) == (0, 0) {
                        continue;
                    }
                    let mut s = dark.clone();
                    s[at(dy, dx)] = 0.001;
                    assert_eq!(
                        fix_on(&mut s, w, h, &pattern).dead,
                        0,
                        "{tag}: dead, adjacent ({dy},{dx}) dark"
                    );
                }
            }
        }
    }
}

/// Texture at the scale of a 2x2 cell with a wide contrast, every
/// color of a cell moving together with a tint of its own, at base
/// ISO: what `fine_texture_is_left_alone` makes, on any pattern.
fn cell_texture(w: usize, h: usize, pattern: &CfaPattern, seed: u64) -> Vec<f32> {
    let model = base_iso();
    let mut g = Gauss(seed);
    let cells: Vec<f32> = (0..(w / 2) * (h / 2))
        .map(|_| 0.05 * (1.2 * g.next()).exp())
        .collect();
    let tint = [0.6f32, 1.0, 0.8];
    (0..w * h)
        .map(|i| {
            let (y, x) = (i / w, i % w);
            let c = pattern.color_at(y, x).rgb_index().unwrap();
            let v = (cells[(y / 2) * (w / 2) + x / 2] * tint[c]).min(1.0);
            v + g.next() * model.sigma(c, v)
        })
        .collect()
}

/// On X-Trans, as on Bayer: a one-color site goes, a glint that
/// lights a 2x2 of every color and a catchlight spread over a 3x3
/// stay.
#[test]
fn x_trans_defects_go_and_pictures_stay() {
    let (w, h) = (96, 96);
    let pattern = CfaPattern::xtrans().shifted(1, 4);
    let mut samples = colored(w, h, &pattern, 61);
    let defects = [21 * w + 21, 60 * w + 33, 70 * w + 80];
    for &i in &defects {
        samples[i] = 0.9;
    }
    for (y, x) in [(20, 60), (20, 61), (21, 60), (21, 61)] {
        samples[y * w + x] = 0.9;
    }
    for dy in 0..3 {
        for dx in 0..3 {
            samples[(44 + dy) * w + 40 + dx] = if (dy, dx) == (1, 1) { 0.95 } else { 0.5 };
        }
    }
    let shot = samples.clone();
    let stats = fix_on(&mut samples, w, h, &pattern);
    assert_eq!(stats, HotPixelStats { hot: 3, dead: 0 });
    let changed: Vec<usize> = (0..w * h).filter(|&i| samples[i] != shot[i]).collect();
    assert_eq!(changed, defects);
}

/// Texture at the scale of a 2x2 cell on X-Trans, over seeds and
/// phases, against the same texture on Bayer: the same-color test
/// alone takes hundreds of sites a frame, and the repair takes
/// no more than it does on Bayer.
///
/// With the red and blue sites' same-color test over their 5x5
/// (five neighbors, to Bayer's eight) a speck of texture cleared
/// them all often enough that over 300 frames (100 seeds, three
/// phases) the repair took 1.95 sites a frame, against Bayer's
/// 0.14, and in half the frames more than one. Over the 7x7 (eleven
/// neighbors) it is 0.02.
#[test]
fn x_trans_texture_is_left_alone_as_on_bayer() {
    let (w, h) = (252, 252);
    let model = base_iso();
    let count = |patterns: &[CfaPattern], options: &HotPixelOptions| {
        let mut total = 0;
        for p in patterns {
            // Seed 0 is a dead frame: the xorshift stays at zero.
            for seed in 1..=10u64 {
                let mut s = cell_texture(w, h, p, seed);
                let shot = s.clone();
                let stats = fix_hot_pixels(&mut s, w, h, p, &model, options).unwrap();
                let changed = (0..w * h).filter(|&i| s[i] != shot[i]).count();
                assert_eq!(changed, stats.hot + stats.dead);
                total += changed;
            }
        }
        total
    };
    let xtrans = [
        CfaPattern::xtrans(),
        CfaPattern::xtrans().shifted(1, 4),
        CfaPattern::xtrans().shifted(3, 2),
    ];
    let bayer = [
        CfaPattern::rggb(),
        CfaPattern::rggb().shifted(1, 0),
        CfaPattern::rggb().shifted(1, 1),
    ];
    let shot = cell_texture(w, h, &xtrans[1], 78);
    let old = fix_hot_pixels(&mut shot.clone(), w, h, &xtrans[1], &model, &OLD_RULE).unwrap();
    assert!(
        old.hot + old.dead > 200,
        "the old rule takes texture: {old:?}"
    );
    // Each repair on its own: the aggressive one takes a speck of
    // this texture now and then that the normal one leaves.
    for options in [HotPixelOptions::default(), HotPixelOptions::aggressive()] {
        let (on_xtrans, on_bayer) = (count(&xtrans, &options), count(&bayer, &options));
        assert!(
            on_xtrans <= on_bayer.max(1),
            "{on_xtrans} against Bayer's {on_bayer}, {options:?}"
        );
    }
}

#[test]
fn other_patterns_are_refused() {
    let all_green = CfaPattern::new(6, 6, vec![crate::raw::CfaColor::Green; 36]).unwrap();
    assert!(!repairs(&all_green));
    assert!(
        fix_hot_pixels(
            &mut [0.0; 64],
            8,
            8,
            &all_green,
            &base_iso(),
            &HotPixelOptions::default()
        )
        .is_err()
    );
}
