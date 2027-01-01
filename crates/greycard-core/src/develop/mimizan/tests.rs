use super::*;

/// The X-Trans tile at a frame's corner.
fn xtrans_tile() -> Tile {
    let tile = Tile::of(&CfaPattern::xtrans()).expect("tile");
    let (x, y, ..) = frame(&tile, 48, 48).expect("a frame");
    tile.shifted(x as isize, y as isize)
}

/// At a frame's corner, whatever the pattern's phase, the real
/// coefficients give the tile back.
#[test]
fn the_carriers_are_real_at_every_phase_s_frame() {
    for dy in 0..6 {
        for dx in 0..6 {
            let tile = Tile::of(&CfaPattern::xtrans().shifted(dx, dy)).expect("tile");
            let (x, y, ..) = frame(&tile, 61, 50).expect("a frame");
            let pat = tile.shifted(x as isize, y as isize).pattern();
            for (list, plane) in carriers(&pat).iter().zip([&pat.pg, &pat.pd]) {
                for (y, row) in plane.iter().enumerate() {
                    for (x, want) in row.iter().enumerate() {
                        let got: f64 = list
                            .iter()
                            .map(|&(k, l, a)| {
                                a * (2.0 * PI * ((k * x + l * y) % 6) as f64 / 6.0).cos()
                            })
                            .sum();
                        assert!((got - want).abs() < 1e-12, "({x}, {y}) at ({dx}, {dy})");
                    }
                }
            }
        }
    }
}

#[test]
fn the_tile_has_the_carriers_the_header_names() {
    let pat = xtrans_tile().pattern();
    assert!((pat.g - 5.0 / 9.0).abs() < 1e-12);
    let nz = carriers(&pat);
    // C1: eight carriers, 2/9 on the diagonals and 1/9 on the axes.
    assert_eq!(nz[0].len(), 8);
    for &(k, l, a) in &nz[0] {
        let want = if k != 0 && l != 0 {
            2.0 / 9.0
        } else {
            1.0 / 9.0
        };
        assert!(k % 2 == 0 && l % 2 == 0, "({k}, {l})");
        assert!((a.abs() - want).abs() < 1e-12, "({k}, {l}): {a}");
    }
    // C2: four, 1/3 beside the Nyquist axes.
    assert_eq!(nz[1].len(), 4);
    let mut at: Vec<(usize, usize)> = nz[1].iter().map(|c| (c.0, c.1)).collect();
    at.sort();
    assert_eq!(at, vec![(1, 3), (3, 1), (3, 5), (5, 3)]);
    for &(_, _, a) in &nz[1] {
        assert!((a.abs() - 1.0 / 3.0).abs() < 1e-12);
    }
}

/// The powers made from the table of logs are the laws as they are
/// written, at every bin.
#[test]
fn the_powers_are_the_laws_at_every_bin() {
    let (tw, th) = (72, 60);
    let prior = Prior {
        alpha: 3.3,
        alpha_c: 2.1,
        lens: 0.6,
        ..Prior::default()
    };
    let (qw, qh) = (tw / 6, th / 6);
    for (set, falls) in set_falls(prior.f0, (tw, th)).iter().enumerate() {
        for (i, fall) in falls.iter().enumerate() {
            let (u, v) = (set % qw + i % 6 * qw, set / qw + i / 6 * qh);
            let r2 = bin_freq(u, tw).powi(2) + bin_freq(v, th).powi(2);
            let f0 = prior.f0 * prior.f0;
            let lens = (-4.0 * (PI * prior.lens).powi(2) * r2).exp();
            let law = |alpha: f64| lens * ((f0 + r2) / (f0 + 0.0625)).powf(-alpha / 2.0);
            let (l, c) = prior.bin_power(u, v, tw, th, *fall);
            for (found, law) in [(l, law(prior.alpha)), (c, law(prior.alpha_c))] {
                assert!(
                    (found / law - 1.0).abs() < 1e-13,
                    "({u}, {v}): {found} for {law}"
                );
            }
        }
    }
}

/// A prior with a direction has the powers of the one without along
/// it, and a thousandth of their detail across it.
#[test]
fn a_direction_keeps_its_own_frequencies_and_takes_those_across() {
    let plain = Prior::default();
    let along = Prior {
        oriented: Some((0.0, 8.0)),
        ..plain
    };
    let f = 0.3;
    let (l, c) = plain.power(f, 0.0, 0.7);
    assert_eq!(along.power(f, 0.0, 0.7), (l, c));
    let detail = f * f / (f * f + ORIENTED_FROM * ORIENTED_FROM);
    let left = detail * 1e-3 + (1.0 - detail);
    let across = along.power(0.0, f, 0.7);
    for (found, law) in [(across.0, l * left), (across.1, c * left)] {
        assert!((found / law - 1.0).abs() < 1e-13, "{found} for {law}");
    }
}

/// What red and blue have beyond green's noise, from numbers worked
/// out by hand: red's variance four times green's, blue's the same.
/// Four ninths of the photosites are red or blue.
#[test]
fn the_noise_of_red_and_blue_is_taken_by_their_share() {
    let nz = carriers(&xtrans_tile().pattern());
    let share = 4.0 / 9.0;
    assert!((Terms::of(&nz).red_blue - share).abs() < 1e-12);
    let prior = Prior {
        noise: 0.01,
        noise_rb: [4.0, 1.0],
        ..Prior::default()
    };
    // (4 − √4)·0.01 on red and nothing on blue.
    let found = own_noise(&prior, &nz);
    for (found, want) in found.into_iter().zip([0.01, 0.01, 0.01 * share]) {
        assert!((found - want).abs() < 1e-12, "{found} for {want}");
    }
}

#[test]
fn the_blocks_solve_as_the_whole_does() {
    let tile = xtrans_tile();
    let nz = carriers(&tile.pattern());
    for prior in [
        Prior::default(),
        Prior {
            noise_rb: [2.1, 1.4],
            oriented: Some((0.4, 8.0)),
            lens: 0.6,
            ..Prior::default()
        },
    ] {
        let blocks = Blocks::of(&nz, &prior);
        let mut g = [[0.0]; 1296];
        let falls = falls(prior.f0, (96, 96), 3, 5);
        set_matrix(96, 96, &Terms::of(&nz), &prior, ([3], 5), [&falls], &mut g);
        // The whole matrix, from its lower triangle.
        let mut full = [0.0; 1296];
        for i in 0..36 {
            for j in 0..=i {
                full[i * 36 + j] = g[i * 36 + j][0];
                full[j * 36 + i] = g[i * 36 + j][0];
            }
        }
        // Nothing between blocks.
        for i in 0..36 {
            for j in 0..36 {
                if blocks.at[i].0 != blocks.at[j].0 {
                    assert_eq!(full[i * 36 + j], 0.0, "({i}, {j})");
                }
            }
        }
        let y: [C64; 36] =
            std::array::from_fn(|i| C64::new((i as f64 * 0.37).sin(), (i as f64).cos()));
        cholesky_blocks(&mut g, &blocks, PIVOT_LEAST);
        let ready_like = |y: &mut [C64; 36]| {
            // Forward and back through the dense factor.
            for i in 0..36 {
                let mut v = y[i];
                for &k in blocks.before(i) {
                    v -= y[k] * g[i * 36 + k][0];
                }
                y[i] = v / g[i * 36 + i][0];
            }
            for i in (0..36).rev() {
                let (block, place) = blocks.at[i];
                let mut v = y[i];
                for &k in &blocks.bins[block][place + 1..] {
                    v -= y[k] * g[k * 36 + i][0];
                }
                y[i] = v / g[i * 36 + i][0];
            }
        };
        let mut x = y;
        ready_like(&mut x);
        // G·x = y.
        for i in 0..36 {
            let gx: C64 = (0..36).map(|j| x[j] * full[i * 36 + j]).sum();
            assert!((gx - y[i]).norm() < 1e-9, "{i}: {gx} for {}", y[i]);
        }
    }
}

#[test]
fn a_ready_prior_solves_each_set_as_its_factor_says() {
    let tile = xtrans_tile();
    let prior = Prior {
        noise_rb: [1.8, 1.3],
        ..Prior::default()
    };
    let (tw, th) = (72, 60);
    let ready = Ready::new(&prior, &tile, tw, th);
    let nz = carriers(&tile.pattern());
    let qw = tw / 6;
    let (u0, v0) = (4, 3);
    let mut g = [[0.0]; 1296];
    let falls = falls(prior.f0, (tw, th), u0, v0);
    set_matrix(
        tw,
        th,
        &Terms::of(&nz),
        &prior,
        ([u0], v0),
        [&falls],
        &mut g,
    );
    let y: [C64; 36] = std::array::from_fn(|i| C64::new(i as f64 - 17.0, 0.5 * i as f64));
    let mut x = y.map(|v| CB::new(v.re as B, v.im as B));
    ready.solve(v0 * qw + u0, &mut x);
    let x = x.map(|v| C64::new(f64::from(v.re), f64::from(v.im)));
    // The bank solves in single precision, so the residual is held
    // against the right side's size, not to double's rounding.
    let size = y.iter().map(|v| v.norm_sqr()).sum::<f64>().sqrt();
    let mut worst = 0.0f64;
    for i in 0..36 {
        let mut gx = ZERO;
        for j in 0..36 {
            let [gij] = if j <= i { g[i * 36 + j] } else { g[j * 36 + i] };
            gx += x[j] * gij;
        }
        worst = worst.max((gx - y[i]).norm() / size);
    }
    assert!(worst < 1e-6, "residual {worst:e}");
}

/// At the search's edge, the steepest laws over the least noise and
/// the widest balance, every set of every prior the bank holds, on a
/// window of the size a frame is separated in, solves to finite
/// values.
#[test]
fn the_bank_at_the_search_s_edge_solves_finite() {
    let tile = xtrans_tile();
    let found = Prior {
        alpha: 8.0,
        alpha_c: 8.0,
        chroma: [5.0f64.exp(); 2],
        noise: (-25.0f64).exp(),
        noise_rb: [4.0f64.powi(2), 0.25f64.powi(2)],
        ..Prior::default()
    };
    let side = TILE + 2 * MARGIN;
    for (k, prior) in bank(found).iter().enumerate() {
        let ready = Ready::new(prior, &tile, side, side);
        let per = ready.blocks.packed();
        for set in 0..ready.factors.len() / per {
            let mut x: [CB; 36] = std::array::from_fn(|i| CB::new(i as B - 17.0, 0.5 * i as B));
            ready.solve(set, &mut x);
            assert!(
                x.iter().all(|v| v.re.is_finite() && v.im.is_finite()),
                "prior {k}, set {set}"
            );
        }
    }
}

/// A pivot lost to rounding is floored where single precision still
/// holds it, and not at 10⁻³⁰⁰, which it would take to zero.
#[test]
fn a_lost_pivot_is_floored_where_single_precision_holds_it() {
    let tile = xtrans_tile();
    let prior = Prior {
        noise_rb: [1.8, 1.3],
        ..Prior::default()
    };
    let blocks = Blocks::of(&carriers(&tile.pattern()), &prior);
    let least = 1e-14;
    let mut g = [[0.0]; 1296];
    cholesky_blocks(&mut g, &blocks, least);
    for i in 0..36 {
        assert_eq!(g[i * 36 + i][0] as B, least.sqrt() as B, "{i}");
    }
    let mut g = [[0.0]; 1296];
    cholesky_blocks(&mut g, &blocks, PIVOT_LEAST);
    assert_eq!(g[0][0] as B, 0.0);
}

#[test]
fn the_bank_holds_twenty_one_priors_around_the_one_found() {
    let found = Prior {
        alpha: 3.4,
        chroma: [0.02, 0.1],
        noise: 0.3,
        lens: 0.8,
        noise_rb: [1.5, 1.2],
        ..Prior::default()
    };
    let priors = bank(found);
    assert_eq!(priors.len(), 21);
    assert_eq!(priors[0], found);
    assert_eq!(priors[4].chroma, [0.02 * 16.0, 0.1 * 16.0]);
    for (prior, times) in priors[1..5].iter().zip([0.0625, 0.25, 4.0, 16.0]) {
        assert_eq!(prior.chroma, [0.02 * times, 0.1 * times]);
    }
    for (j, prior) in priors[5..13].iter().enumerate() {
        assert_eq!(prior.chroma, [0.02 * 4.0, 0.1 * 4.0]);
        assert_eq!(prior.oriented, Some((PI * j as f64 / 8.0, 8.0)));
    }
    let line = priors[20];
    assert_eq!(line.alpha, 1.0);
    assert_eq!(line.alpha_c, 0.0);
    assert_eq!(line.chroma, [0.0625; 2]);
    assert_eq!(line.noise, 0.3 / 16.0);
    assert_eq!(line.lens, 0.4);
    assert_eq!(line.oriented, Some((PI * 7.0 / 8.0, 8.0)));
}

#[test]
fn the_frame_mirrors_the_tile_at_every_phase() {
    let tile = xtrans_tile();
    for dy in 0..6 {
        for dx in 0..6 {
            let t = tile.shifted(dx, dy);
            for (w, h) in [(48, 40), (101, 77)] {
                let (x, y, fw, fh) = frame(&t, w, h).expect("a frame");
                assert!(t.shifted(x as isize, y as isize).mirrors(fw, fh));
                assert!(x + fw <= w && y + fh <= h);
                assert!(w - fw <= 7 && h - fh <= 7, "{w}x{h}: {fw}x{fh}");
            }
        }
    }
    assert_eq!(frame(&tile, 20, 40), None);
}

#[test]
fn the_srgb_curve_goes_and_comes_back() {
    for v in [-0.2, 0.0, 0.001, 0.003_130_8, 0.2, 0.9, 1.0, 3.5] {
        assert!((srgb_back(srgb_to(v)) - v).abs() < 1e-12, "{v}");
    }
}

/// The counts of a mirroring frame, taken per place in the tile, are
/// the lowpass of the indicator to the last bit; a frame that does
/// not mirror takes the lowpass itself.
#[test]
fn the_counts_are_the_lowpass_of_the_photosites() {
    let tile = xtrans_tile();
    let k = gaussian_kernel(SLOW);
    for (dx, dy, w, h) in [(0, 0, 0, 0), (2, 3, 0, 0), (0, 0, 1, 2)] {
        let t = tile.shifted(dx, dy);
        let (x, y, fw, fh) = frame(&t, 101 + w, 77 + h).expect("a frame");
        let (t, fw, fh) = if w == 0 {
            (t.shifted(x as isize, y as isize), fw, fh)
        } else {
            (t, 101 + w, 77 + h)
        };
        assert_eq!(t.mirrors(fw, fh), w == 0);
        for c in [R, G, B] {
            let mut on = Plane::zeros(fw, fh);
            for yy in 0..fh {
                for xx in 0..fw {
                    if t.at(xx as isize, yy as isize) == c {
                        on.data[yy * fw + xx] = 1.0;
                    }
                }
            }
            assert_eq!(counts(&t, fw, fh, c, &k).data, lowpass(&on, &k).data);
        }
    }
}

/// A transform back that keeps a window's core is the whole
/// transform's there, to the bit.
#[test]
fn a_transform_keeping_the_core_is_the_whole_one_there() {
    let (tw, th) = (66, 54);
    let fft = Fft2::new(tw, th);
    let spec: Vec<C64> = (0..tw * th)
        .map(|i| C64::new((i as f64 * 0.37).sin(), (i as f64 * 0.11).cos()))
        .collect();
    let mut whole = spec.clone();
    fft.run(&mut whole, true);
    let (xs, ys) = (5..47, 9..31);
    let mut kept = spec;
    let mut cols = vec![ZERO; tw * th];
    fft.run_with(&mut kept, &mut cols, true, Some([xs.clone(), ys.clone()]));
    for y in ys {
        for x in xs.clone() {
            assert_eq!(kept[y * tw + x], whole[y * tw + x], "({x}, {y})");
        }
    }
}

#[test]
fn the_lowpass_keeps_a_flat_plane_and_its_sum() {
    let k = gaussian_kernel(2.0);
    assert_eq!(k.len(), 13);
    assert!((k.iter().sum::<f64>() - 1.0).abs() < 1e-15);
    let flat = Plane {
        width: 9,
        height: 7,
        data: vec![0.3; 63],
    };
    let out = lowpass(&flat, &k);
    assert!(out.data.iter().all(|v| (v - 0.3).abs() < 1e-15));
    assert_eq!(reflect(-1, 5), 1);
    assert_eq!(reflect(5, 5), 3);
    assert_eq!(reflect(0, 1), 0);
}

/// The rows' lowpass, a tap at a time over the row, is the sum of a
/// pixel's taps in index order to the last bit, a zero's sign with it.
#[test]
fn the_rows_lowpass_sums_each_pixel_s_taps_in_order() {
    let one_at_a_time = |src: &Plane, k: &[f64]| -> Vec<u64> {
        let half = k.len() as isize / 2;
        let mut out = Vec::new();
        for y in 0..src.height {
            let row = src.row(y);
            for x in 0..src.width as isize {
                let taps = k.iter().zip(x - half..);
                let sum: f64 = taps.map(|(kv, i)| kv * row[reflect(i, src.width)]).sum();
                out.push(sum.to_bits());
            }
        }
        out
    };
    for sigma in [1.0, 2.0, 6.0, SLOW] {
        let k = gaussian_kernel(sigma);
        // Shorter than every kernel, than the longer ones, and longer
        // than all of them.
        for width in [1, 5, 31, 1031] {
            // Magnitudes far apart and both signs, so a sum taken in
            // another order rounds to other bits. The last row is all
            // negative zeros.
            let height = 4;
            let mut data: Vec<f64> = (0..width * height)
                .map(|i| (i as f64 * 1.7).sin() * 10f64.powi((i * 7 % 13) as i32 - 6))
                .collect();
            data[width * (height - 1)..].fill(-0.0);
            let src = Plane {
                width,
                height,
                data,
            };
            // Whatever the plane held is written over.
            let mut rows = Plane {
                width,
                height,
                data: vec![f64::NAN; width * height],
            };
            lowpass_rows(&src, &k, &mut rows);
            let bits: Vec<u64> = rows.data.iter().map(|v| v.to_bits()).collect();
            assert_eq!(bits, one_at_a_time(&src, &k), "sigma {sigma}, {width} wide");
            assert_eq!(bits[width * (height - 1)], (-0.0f64).to_bits());
        }
    }
}

/// The rows of sets the search reads stand for every row the stride
/// takes, a row left out counted at its mirror.
#[test]
fn a_row_the_search_leaves_out_is_counted_at_its_mirror() {
    let nz = carriers(&xtrans_tile().pattern());
    for (side, stride) in [(1056, STRIDE), (144, STRIDE), (144, 5)] {
        let samples = Samples::of(&[], (side, side), nz.clone(), stride, 0.01);
        let counted: f64 = samples.rows.iter().map(|(_, times)| times).sum();
        assert_eq!(counted, (side / 6).div_ceil(stride) as f64, "{side}");
    }
}

/// The gains reach the search as they are given: red's photosites,
/// with the larger gain, are taken to have the more noise.
#[test]
fn the_color_with_the_larger_gain_is_found_the_noisier() {
    let (w, h) = (96, 96);
    let pattern = CfaPattern::xtrans();
    let gains = [2.0f32, 1.0, 1.2];
    let mut seed = 7u64;
    // One light for all, whose noise the gains multiply.
    let mosaic: Vec<f32> = (0..w * h)
        .map(|i| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let noise = ((seed >> 33) as f32 / (1u64 << 31) as f32 - 0.5) * 0.05;
            let c = pattern.color_at(i / w, i % w).rgb_index().expect("rgb");
            0.3 + noise * gains[c].sqrt()
        })
        .collect();
    let taken = Taken::new(&mosaic, w, h, &pattern, Some(gains)).expect("X-Trans");
    let [red, blue] = taken.search().expect("a frame").priors[0].noise_rb;
    assert!(red > blue && blue > 1.0, "red {red}, blue {blue}");
}

#[test]
fn the_search_finds_a_prior_more_probable_than_its_start() {
    let tile = xtrans_tile();
    let (w, h) = (48, 48);
    let mut m = Plane::zeros(w, h);
    let mut seed = 7u64;
    for y in 0..h {
        for x in 0..w {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let noise = ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.02;
            let c = tile.at(x as isize, y as isize);
            let base = 0.3 + 0.1 * (x as f64 * 0.3).sin() + 0.05 * c as f64;
            m.data[y * w + x] = srgb_to(base + noise);
        }
    }
    let (sx, sy, tw, th) = windows(w, h);
    assert_eq!((sx, sy, tw, th), (48, 48, 144, 144));
    let start = Prior {
        lens: 0.3,
        ..Prior::default()
    };
    let found = fit_prior(&m, &tile, start);
    let fft = Fft2::new(tw, th);
    let spec = fft.spectrum(&m, -(MARGIN as isize), -(MARGIN as isize));
    let nz = carriers(
        &tile
            .shifted(-(MARGIN as isize), -(MARGIN as isize))
            .pattern(),
    );
    let samples = Samples::of(&[spec], (tw, th), nz, STRIDE, Prior::default().f0);
    // Far more than the holds the search minimizes with it weigh.
    let gained = evidence(&samples, &found) - evidence(&samples, &start);
    assert!(gained > 0.1, "{gained}");
    assert_eq!(found.noise_rb, [1.0, 1.0]);
}

/// [`set_matrix`] of one set, written out.
fn plain_matrix(
    tw: usize,
    th: usize,
    terms: &Terms,
    prior: &Prior,
    (u0, v0): (usize, usize),
    falls: &Falls,
    g: &mut [f64; 1296],
) -> [[f64; 36]; 2] {
    let (qw, qh) = (tw / 6, th / 6);
    let mut sl = [0.0; 36];
    let mut sc = [[0.0; 36]; 2];
    for b in 0..6 {
        for a in 0..6 {
            let i = b * 6 + a;
            let (l, c) = prior.bin_power(u0 + a * qw, v0 + b * qh, tw, th, falls[i]);
            sl[i] = l;
            sc[0][i] = c * prior.chroma[0];
            sc[1][i] = c * prior.chroma[1];
        }
    }
    g.fill(0.0);
    for (i, l) in sl.iter().enumerate() {
        g[i * 36 + i] = l + prior.noise;
    }
    // Noise that is not the same on every color: its variance is the
    // pattern `1 + (1 − g)·s − s·pg + d·pd` of the tile, which ties the
    // bins as a carrier does.
    let [wr, wb] = prior.noise_rb;
    if wr != 1.0 || wb != 1.0 {
        let (s, d) = ((wr + wb) / 2.0 - 1.0, (wr - wb) / 2.0);
        for i in 0..36 {
            g[i * 36 + i] += prior.noise * terms.red_blue * s;
        }
        for (list, weight) in terms.noise.iter().zip([-s, d]) {
            for &(at, ak) in list {
                g[at] += ak * (prior.noise * weight);
            }
        }
    }
    // A chrominance's power at a bin reaches every pair of bins two of
    // its carriers lead to from there.
    for (powers, lists) in sc.iter().zip(&terms.powers) {
        for (s, list) in powers.iter().zip(lists) {
            for &(at, v) in list {
                g[at] += v * s;
            }
        }
    }
    sc
}

/// [`cholesky_blocks`] of one set, written out.
fn plain_cholesky(g: &mut [f64; 1296], blocks: &Blocks, least: f64) {
    const N: usize = 36;
    // A block in rows of its own, and the column being taken out of the
    // rest: the same differences in the same order as entry by entry,
    // along rows a vector unit takes.
    let mut rows = [[0.0; N]; N];
    for block in &blocks.bins {
        for (row, &i) in rows.iter_mut().zip(block) {
            for (o, &j) in row.iter_mut().zip(block) {
                *o = g[i * N + j];
            }
        }
        let n = block.len();
        for j in 0..n {
            let d = rows[j][j].max(least).sqrt();
            rows[j][j] = d;
            let mut column = [0.0; N];
            for i in j + 1..n {
                let v = rows[i][j] / d;
                rows[i][j] = v;
                column[i] = v;
                for (o, c) in rows[i][j + 1..=i].iter_mut().zip(&column[j + 1..=i]) {
                    *o -= v * c;
                }
            }
        }
        for (row, &i) in rows.iter().zip(block) {
            for (v, &j) in row.iter().zip(block).filter(|(_, j)| **j <= i) {
                g[i * N + j] = *v;
            }
        }
    }
}

/// [`evidence_row`] a set at a time and an entry at a time: the plain
/// arithmetic its copies are held to.
fn plain_row(samples: &Samples, prior: &Prior, blocks: &Blocks, row: usize) -> (f64, f64, f64) {
    let (tw, th, windows) = (samples.tw, samples.th, samples.windows);
    let (v0, _) = samples.rows[row];
    let mut g = [0.0; 1296];
    let (mut q, mut d, mut n) = (0.0, 0.0, 0.0);
    let sets = samples.bins[row].chunks(36 * windows);
    for (k, (set, falls)) in sets.zip(&samples.falls[row]).enumerate() {
        let u0 = k * samples.stride;
        if u0 == 0 && v0 == 0 {
            continue;
        }
        plain_matrix(tw, th, &samples.terms, prior, (u0, v0), falls, &mut g);
        plain_cholesky(&mut g, blocks, PIVOT_LEAST);
        let mut y = set.to_vec();
        for w in 0..windows {
            for i in 0..36 {
                for &k in blocks.before(i) {
                    let z = y[k * windows + w];
                    y[i * windows + w] -= z * g[i * 36 + k];
                }
                y[i * windows + w] /= g[i * 36 + i];
            }
        }
        for w in 0..windows {
            for i in 0..36 {
                q += y[i * windows + w].norm_sqr();
            }
        }
        let logdet: f64 = (0..36).map(|i| 2.0 * g[i * 36 + i].ln()).sum();
        d += logdet * windows as f64;
        n += (36 * windows) as f64;
    }
    (q, d, n)
}

/// The sets side by side, in the base target's code and in the AVX2
/// copy, give each row of the evidence the bits of a set at a time:
/// under one noise for all colors, one for red and blue, and one for
/// each, under a prior with a direction and one at the search's edge,
/// on rows of one set to nine, so the last group holds every count,
/// and with the set the evidence leaves out.
#[test]
fn the_sets_side_by_side_give_the_bits_of_one_at_a_time() {
    let mut copies = vec![CpuCopy::BASE];
    match CpuCopy::avx2() {
        Some(avx2) => copies.push(avx2),
        None => eprintln!("no AVX2 on this processor, its copy is not compared"),
    }
    let nz = carriers(&xtrans_tile().pattern());
    let usual = |noise_rb| Prior {
        noise_rb,
        lens: 0.6,
        ..Prior::default()
    };
    let priors = [
        usual([1.0, 1.0]),
        usual([1.7, 1.7]),
        usual([2.1, 1.4]),
        Prior {
            oriented: Some((0.4, 8.0)),
            ..usual([1.0, 1.0])
        },
        // The search's edge, where rounding loses pivots.
        Prior {
            alpha: 8.0,
            alpha_c: 8.0,
            chroma: [5.0f64.exp(); 2],
            noise: (-25.0f64).exp(),
            ..usual([16.0, 0.0625])
        },
    ];
    let mut seed = 11u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5
    };
    for (sets, stride, windows) in (1..=9).flat_map(|n| [(n, 1, 1), (n, 2, 3)]) {
        // The narrowest window with that many sets in a row.
        let (tw, th) = (6 * (sets * stride - (stride - 1)), 6 * 5);
        let specs: Vec<Vec<C64>> = (0..windows)
            .map(|_| (0..tw * th).map(|_| C64::new(next(), next())).collect())
            .collect();
        let samples = Samples::of(&specs, (tw, th), nz.clone(), stride, Prior::default().f0);
        for prior in &priors {
            let blocks = Blocks::of(&nz, prior);
            for row in 0..samples.rows.len() {
                assert_eq!(samples.falls[row].len(), sets);
                let bits = |(q, d, n): (f64, f64, f64)| [q, d, n].map(f64::to_bits);
                let plain = plain_row(&samples, prior, &blocks, row);
                assert!(plain.0.is_finite() && plain.1.is_finite(), "{plain:?}");
                assert_eq!(plain.2 == 0.0, sets == 1 && samples.rows[row].0 == 0);
                for &copy in &copies {
                    assert_eq!(
                        bits(evidence_row_on(copy, &samples, prior, &blocks, row)),
                        bits(plain),
                        "{copy:?}, {sets} sets by {stride}, {windows} windows, row {row}, noise {:?}",
                        prior.noise_rb
                    );
                }
            }
        }
    }
}

/// The bank's factors, powers, and `log det G`, made side by side,
/// have the bits of a set at a time, whatever the count of sets in a
/// row leaves for its last group.
#[test]
fn the_factors_side_by_side_have_the_bits_of_one_at_a_time() {
    let nz = carriers(&xtrans_tile().pattern());
    let terms = Terms::of(&nz);
    for noise_rb in [[1.0, 1.0], [2.1, 1.4]] {
        let prior = Prior {
            noise_rb,
            oriented: Some((0.4, 8.0)),
            ..Prior::default()
        };
        let blocks = Blocks::of(&nz, &prior);
        let per = blocks.packed();
        let least = 0.5 * prior.noise;
        for qw in 1..=9 {
            let (tw, th, qh) = (6 * qw, 6 * 5, 5);
            let sets = (qh / 2 + 1) * qw;
            let falls = set_falls(prior.f0, (tw, th));
            let mut factors = vec![0.0; sets * per];
            let mut powers = vec![[[0.0; 36]; 2]; sets];
            let size = (tw, th);
            let sum = factor(
                &prior,
                &nz,
                &blocks,
                size,
                &falls,
                &mut factors,
                &mut powers,
            );
            let mut rows = [0.0; 3];
            for set in 0..sets {
                let (u0, v0) = (set % qw, set / qw);
                let mut g = [0.0; 1296];
                let sc = plain_matrix(tw, th, &terms, &prior, (u0, v0), &falls[set], &mut g);
                plain_cholesky(&mut g, &blocks, least);
                let bits = |v: &[B]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
                for kind in 0..2 {
                    let plain = sc[kind].map(|v| v as B);
                    assert_eq!(
                        bits(&powers[set][kind]),
                        bits(&plain),
                        "{qw} sets, set {set}"
                    );
                }
                let mut plain: Vec<B> = Vec::new();
                for block in &blocks.bins {
                    for (place, i) in block.iter().enumerate() {
                        plain.extend(block[..=place].iter().map(|j| g[i * 36 + j] as B));
                    }
                }
                let made = &factors[set * per..][..per];
                assert_eq!(bits(made), bits(&plain), "{qw} sets, set {set}");
                rows[v0] += (0..36).map(|i| 2.0 * g[i * 36 + i].ln()).sum::<f64>();
            }
            // Rows 1 and 2 stand for their mirrors as well.
            let plain = [rows[0], 2.0 * rows[1], 2.0 * rows[2]].iter().sum::<f64>();
            assert_eq!(
                sum.to_bits(),
                (plain / (tw * th) as f64).to_bits(),
                "{qw} sets"
            );
        }
    }
}

/// A smooth colored picture with luminance detail, and its mosaic.
fn scene(w: usize, h: usize, pattern: &CfaPattern) -> (Vec<[f32; 3]>, Vec<f32>) {
    let mut rgb = Vec::with_capacity(w * h);
    let mut mosaic = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let lum = 0.35 + 0.15 * (fx * 0.45).sin() * (fy * 0.2).cos();
            let px = [
                lum * (1.0 + 0.25 * (fy * 0.05).sin()),
                lum,
                lum * (1.0 + 0.25 * (fx * 0.06).cos()),
            ];
            let c = pattern.color_at(y, x).rgb_index().expect("rgb");
            mosaic.push(px[c]);
            rgb.push(px);
        }
    }
    (rgb, mosaic)
}

fn error(out: &[f32], truth: &[[f32; 3]], w: usize, h: usize, border: usize) -> f64 {
    let mut sum = 0.0;
    let mut n = 0.0;
    for y in border..h - border {
        for x in border..w - border {
            for c in 0..3 {
                let d = f64::from(out[(y * w + x) * 3 + c] - truth[y * w + x][c]);
                sum += d * d;
                n += 1.0;
            }
        }
    }
    sum / n
}

#[test]
fn it_keeps_the_photosites_and_beats_bilinear_on_a_colored_picture() {
    let (w, h) = (54, 50);
    let pattern = CfaPattern::xtrans().shifted(2, 1);
    let (truth, mosaic) = scene(w, h, &pattern);
    let out = demosaic_mimizan(&mosaic, w, h, &pattern, None).expect("mimizan");
    let tile = Tile::of(&pattern).expect("tile");
    let (fx, fy, fw, fh) = frame(&tile, w, h).expect("frame");
    // Inside the frame, each photosite's own channel is its sample.
    for y in fy..fy + fh {
        for x in fx..fx + fw {
            let c = tile.at(x as isize, y as isize);
            let d = (out[(y * w + x) * 3 + c] - mosaic[y * w + x]).abs();
            assert!(d < 1e-5, "({x}, {y}): {d}");
        }
    }
    let bilinear = super::super::demosaic_bilinear(&mosaic, w, h, &pattern);
    let (ours, theirs) = (
        error(&out, &truth, w, h, 8),
        error(&bilinear, &truth, w, h, 8),
    );
    assert!(
        ours < 0.5 * theirs,
        "mimizan {ours:e} against bilinear {theirs:e}"
    );
}

/// A frame of two windows one under the other: the rows each window
/// gives are held to the same rows of the picture.
#[test]
fn the_lower_window_is_its_own_part_of_the_picture() {
    let (w, h) = (42, TILE + 60);
    let pattern = CfaPattern::xtrans();
    let (truth, mosaic) = scene(w, h, &pattern);
    let out = demosaic_mimizan(&mosaic, w, h, &pattern, None).expect("mimizan");
    let bilinear = super::super::demosaic_bilinear(&mosaic, w, h, &pattern);
    for rows in [0..TILE, TILE..h] {
        let part = |rgb: &[f32]| {
            let rgb = &rgb[rows.start * w * 3..rows.end * w * 3];
            error(rgb, &truth[rows.start * w..], w, rows.len(), 8)
        };
        let (ours, theirs) = (part(&out), part(&bilinear));
        assert!(
            ours < 0.5 * theirs,
            "{rows:?}: mimizan {ours:e} against bilinear {theirs:e}"
        );
    }
}

#[test]
fn a_flat_grey_stays_flat() {
    let (w, h) = (40, 40);
    let pattern = CfaPattern::xtrans();
    let mosaic = vec![0.25f32; w * h];
    let out = demosaic_mimizan(&mosaic, w, h, &pattern, Some([1.8, 1.0, 1.4])).expect("flat");
    assert!(
        out.iter().all(|v| (v - 0.25).abs() < 1e-4),
        "{:?}",
        &out[..9]
    );
}

/// A sample that is not a number spoils nothing: the frame comes out
/// finite, as it does with that sample dark, or the brightest for one
/// past every number.
#[test]
fn samples_that_are_not_numbers_are_taken_as_dark_or_bright() {
    let (w, h) = (48, 42);
    let pattern = CfaPattern::xtrans();
    let (_, mut mosaic) = scene(w, h, &pattern);
    // Past white, so the brightest is not white itself.
    mosaic[8 * w + 9] = 1.3;
    let gains = Some([1.9, 1.0, 1.5]);
    let brightest = mosaic[8 * w + 9];
    let (mut bad, mut cleaned) = (mosaic.clone(), mosaic);
    for (at, v, as_) in [
        (20 * w + 20, f32::NAN, 0.0),
        (21 * w + 22, f32::INFINITY, brightest),
        (22 * w + 19, f32::NEG_INFINITY, 0.0),
    ] {
        bad[at] = v;
        cleaned[at] = as_;
    }
    let out = demosaic_mimizan(&bad, w, h, &pattern, gains).expect("bad");
    assert!(out.iter().all(|v| v.is_finite()));
    let expected = demosaic_mimizan(&cleaned, w, h, &pattern, gains).expect("cleaned");
    assert_eq!(out, expected);
}

/// Asked after the search, before each of the bank's priors, and
/// before and after the second step, it stops at the first yes and
/// asks no more; run through, it is the
/// whole demosaic to the bit.
#[test]
fn it_gives_way_between_the_bank_s_priors() {
    let (w, h) = (48, 42);
    let pattern = CfaPattern::xtrans();
    let (_, mosaic) = scene(w, h, &pattern);
    let gains = Some([1.9, 1.0, 1.5]);
    let until = |stop_at: usize| {
        let asks = std::cell::Cell::new(0);
        let out = demosaic_mimizan_until(&mosaic, w, h, &pattern, gains, &|| {
            asks.set(asks.get() + 1);
            asks.get() == stop_at
        })
        .expect("mimizan");
        (out, asks.get())
    };
    for at in [1, 5, 23, 24] {
        assert_eq!(until(at), (None, at));
    }
    let (out, asks) = until(usize::MAX);
    assert_eq!(asks, bank(Prior::default()).len() + 3);
    let whole = demosaic_mimizan(&mosaic, w, h, &pattern, gains).expect("whole");
    assert_eq!(out, Some(whole));
}

/// What a prior leaves in the bank's buffers does not reach the next:
/// filled with NaN between the priors, or asked for anew for each,
/// they give the bank's result to the bit.
#[test]
fn a_prior_reads_nothing_the_one_before_left() {
    let tile = xtrans_tile();
    let priors: Vec<Prior> = bank(Prior::default()).into_iter().step_by(7).collect();
    assert_eq!(priors.len(), 3);
    let sel = Selection::default();
    // An odd number of windows, whose last goes back without a second,
    // and an even one, each with a last window cut by the frame. One
    // window alone never writes the second's room.
    for (w, h, count) in [(2 * TILE + 34, 42, 3), (42, TILE + 34, 2), (44, 38, 1)] {
        let m = Plane {
            width: w,
            height: h,
            data: (0..w * h)
                .map(|i| 0.4 + 0.2 * (i as f64 * 0.7).sin() + (i % 13) as f64 * 0.01)
                .collect(),
        };
        let win = Windows::of(&m);
        assert_eq!(win.each.len(), count);
        let bits = |planes: Option<(Plane, Plane)>| -> Vec<u64> {
            let (c1, c2) = planes.expect("never told to give way");
            c1.data
                .iter()
                .chain(&c2.data)
                .map(|v| v.to_bits())
                .collect()
        };
        let kept = bits(separate_bank(&m, &tile, &priors, &sel, &|| false));
        let fresh = weighed(&m, &tile, &priors, &sel, &win, |held| {
            *held = Hypothesis::room(&win, w, h, true);
            false
        });
        assert!(
            kept == bits(fresh),
            "{count} windows, buffers asked for anew"
        );
        let fouled = weighed(&m, &tile, &priors, &sel, &win, |held| {
            let nan = CB::new(B::NAN, B::NAN);
            let [e, rows] = held.energy.as_mut().expect("energy");
            for plane in [&mut held.c1, &mut held.c2, e, rows] {
                plane.data.fill(f64::NAN);
            }
            for solved in &mut held.solved {
                solved.fill((nan, nan, nan));
            }
            held.z.fill(nan);
            held.cols.fill(nan);
            false
        });
        assert!(kept == bits(fouled), "{count} windows, buffers of NaN");
        assert!(kept.iter().all(|v| f64::from_bits(*v).is_finite()));
    }
}

#[test]
fn it_refuses_a_bayer_pattern_and_a_short_buffer() {
    let samples = vec![0.5f32; 48 * 48];
    assert!(demosaic_mimizan(&samples, 48, 48, &CfaPattern::rggb(), None).is_err());
    assert!(demosaic_mimizan(&samples[1..], 48, 48, &CfaPattern::xtrans(), None).is_err());
}

/// The engine's demosaic runs it as a method, and hands it the
/// balance: with gains it is what this file gives with them.
#[test]
fn the_engine_s_demosaic_runs_it_with_the_gains() {
    use super::super::{DemosaicMethod, demosaic_cfa_balanced, dual::DualContrast};
    let (w, h) = (48, 42);
    let pattern = CfaPattern::xtrans().shifted(1, 4);
    let (_, mosaic) = scene(w, h, &pattern);
    let gains = [1.9, 1.0, 1.5];
    let (out, stats) = demosaic_cfa_balanced(
        &mosaic,
        w,
        h,
        &pattern,
        DemosaicMethod::Mimizan,
        DualContrast::Auto,
        Some(gains),
    )
    .expect("the method");
    assert!(stats.is_none());
    let direct = demosaic_mimizan(&mosaic, w, h, &pattern, Some(gains)).expect("direct");
    assert_eq!(out, direct);
    assert!(
        super::super::demosaic_cfa(&mosaic, w, h, &CfaPattern::rggb(), DemosaicMethod::Mimizan)
            .is_err()
    );
}

#[test]
fn the_edges_are_bilinear_outside_the_frame_alone() {
    let mut left_out = [false; 4];
    for (dx, dy, w, h) in [
        (0, 0, 48, 42),
        (1, 0, 54, 50),
        (2, 3, 61, 97),
        (5, 4, 98, 40),
    ] {
        let pattern = CfaPattern::xtrans().shifted(dx, dy);
        let samples: Vec<f32> = (0..w * h).map(|i| (i * 31 % 101) as f32 / 100.0).collect();
        let taken = Taken::new(&samples, w, h, &pattern, None).expect("X-Trans");
        let (fx, fy, fw, fh) = taken.frame().expect("a frame");
        for (seen, out) in left_out
            .iter_mut()
            .zip([fx > 0, fy > 0, fx + fw < w, fy + fh < h])
        {
            *seen |= out;
        }
        let whole = super::super::demosaic_bilinear(&samples, w, h, &pattern);
        for (i, (got, whole)) in taken.edges().chunks(3).zip(whole.chunks(3)).enumerate() {
            let (x, y) = (i % w, i / w);
            let inside = (fx..fx + fw).contains(&x) && (fy..fy + fh).contains(&y);
            let want = if inside { &[0.0; 3][..] } else { whole };
            assert_eq!(got, want, "({x}, {y}) of {w}x{h}");
        }
    }
    assert_eq!(left_out, [true; 4], "a side never left out");
}

#[test]
fn a_frame_too_small_to_separate_is_bilinear() {
    let pattern = CfaPattern::xtrans();
    let samples: Vec<f32> = (0..18 * 18).map(|i| (i % 7) as f32 / 10.0).collect();
    let out = demosaic_mimizan(&samples, 18, 18, &pattern, None).expect("small");
    assert_eq!(
        out,
        super::super::demosaic_bilinear(&samples, 18, 18, &pattern)
    );
}

/// Nothing under black and nothing over the brightest sample.
#[test]
fn the_result_is_held_between_black_and_the_brightest_sample() {
    let (w, h) = (48, 42);
    let mut samples = vec![0.5f32; w * h];
    samples[7] = 1.3;
    let pattern = CfaPattern::xtrans();
    let taken = Taken::new(&samples, w, h, &pattern, None).expect("X-Trans");
    let mut out = [-0.1, 0.0, 0.7, 1.2, 1.4];
    taken.clamp(&mut out);
    assert_eq!(out, [0.0, 0.0, 0.7, 1.2, 1.3]);
}

/// A color made darker between its photosites by a share of the gain
/// is lifted back by that share, and its photosites stay.
#[test]
fn the_means_in_light_are_lifted_by_what_they_lack() {
    let tile = xtrans_tile();
    let (w, h) = (4 * BLOCK, 2 * BLOCK);
    let own = |c: usize, i: usize| tile.at((i % w) as isize, (i / w) as isize) == c;
    // The first block is the brightest, so it counts as burnt. In the
    // others the tiles are 0.01 above and below 0.2 in turn, as many
    // of each in a block.
    let light = |i: usize| {
        if i % w < BLOCK && i / w < BLOCK {
            0.5
        } else {
            0.2
        }
    };
    let site = |i: usize| match light(i) {
        v if v > 0.2 => v,
        v if (i % w / 6 + i / w / 6) % 2 == 0 => v + 0.01,
        v => v - 0.01,
    };
    let plane = |at: &dyn Fn(usize) -> f64| Plane {
        width: w,
        height: h,
        data: (0..w * h).map(at).collect(),
    };
    let m = plane(&site);
    // Under the scatter the photosites have, 0.01²/0.2.
    let lacks = 0.4 * 0.01 * 0.01 / 0.2;
    let mut rgb = Rgb([R, G, B].map(|c| {
        plane(&|i| match own(c, i) {
            true => site(i),
            false => light(i) - lacks * gain(light(i)),
        })
    }));
    let found = hold_means(&mut rgb, &m, &tile);
    for (c, plane) in rgb.0.iter().enumerate() {
        assert!((found[c] / lacks - 1.0).abs() < 0.01, "{c}: {}", found[c]);
        for (i, v) in plane.data.iter().enumerate() {
            let want = if own(c, i) { site(i) } else { light(i) };
            assert!((v - want).abs() < 1e-6, "{c} at {i}: {v} for {want}");
        }
    }
}

#[test]
fn the_means_in_light_are_lifted_only_up_to_what_the_photosites_scatter() {
    // A flat frame: the photosites have no scatter, so nothing is
    // lifted whatever the blocks say.
    let tile = xtrans_tile();
    let (w, h) = (96, 96);
    let m = Plane {
        width: w,
        height: h,
        data: vec![0.2; w * h],
    };
    let mut rgb = Rgb([m.map(|v| v * 0.9), m.clone(), m.map(|v| v * 0.95)]);
    let found = hold_means(&mut rgb, &m, &tile);
    assert_eq!(found, [0.0; 3]);
    assert!(rgb.0[0].data.iter().all(|v| (v - 0.18).abs() < 1e-12));
}
