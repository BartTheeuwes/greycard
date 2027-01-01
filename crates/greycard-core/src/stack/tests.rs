use super::*;

/// The spill gathered late, from the first frame at its clip with
/// those before it read again, is the spill gathered from the first
/// frame, wherever in the order the clipped frame comes, and so are
/// the prior's skips; with no frame at its clip, nothing is heard.
#[test]
fn the_spill_gathered_late_is_the_spill_gathered_from_the_first() {
    let scene = halo_bed::Scene::new(halo_bed::Object::Bright, 9);
    let (w, h) = (scene.width, scene.height);
    let options = Options::default();
    let listen = Listen {
        prior: true,
        spill: true,
    };
    let lums: Vec<Vec<f32>> = scene
        .frames()
        .iter()
        .map(|f| luminance_of(&f.data, WORKING_LUMA))
        .collect();
    let gather = |lums: &[Vec<f32>], eager: bool| {
        let mut g = Gathering::new(w, h, listen);
        if eager {
            g.wake();
        }
        let mut blocks = Vec::new();
        for (k, lum) in lums.iter().enumerate() {
            let (_, taken) = measure(lum, w, h, &options, listen, g.hearing());
            if taken.clips {
                for (j, onto) in g.wake() {
                    g.again(&coarse_of(&lums[j], w, h, &options), &onto);
                }
            }
            let only = Listen {
                prior: true,
                spill: false,
            };
            blocks.push(measure(lum, w, h, &options, only, false).1.blocks);
            g.add(k, taken, &Transform::IDENTITY);
        }
        let heard = g.finish(lums.len());
        let prior = heard.prior.expect("a prior");
        let multipliers: Vec<Vec<u32>> = blocks
            .iter()
            .map(|b| {
                let m = prior.multiplier(b.as_deref().expect("blocks"), &Transform::IDENTITY);
                m.iter().map(|v| v.to_bits()).collect()
            })
            .collect();
        (heard.spill, multipliers)
    };
    let (none, _) = gather(&lums, false);
    assert!(none.is_none());
    for late in [0, 4, 8] {
        // Frame `late` alone clipped, under its disc's level.
        let mut lums = lums.clone();
        let top = lums[late].iter().copied().fold(0.0f32, f32::max);
        for v in &mut lums[late] {
            *v = v.min(0.7 * top);
        }
        let (lazy, lazy_prior) = gather(&lums, false);
        let (eager, eager_prior) = gather(&lums, true);
        assert!(lazy.is_some(), "{late}");
        assert!(lazy == eager, "{late}");
        assert!(lazy_prior == eager_prior, "{late}");
    }
}

/// A lattice value at `(ix, iy)`, 0 to 1, from the coordinates
/// alone, so every run sees the same picture.
fn lattice(ix: i64, iy: i64) -> f64 {
    let mut h = (ix as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((iy as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F));
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Value noise on a lattice of `cell` pixels, smoothstepped.
fn octave(x: f64, y: f64, cell: f64) -> f64 {
    let (gx, gy) = (x / cell, y / cell);
    let (i, j) = (gx.floor(), gy.floor());
    let (fx, fy) = (gx - i, gy - j);
    let ease = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (ease(fx), ease(fy));
    let (i, j) = (i as i64, j as i64);
    let a = lattice(i, j) + sx * (lattice(i + 1, j) - lattice(i, j));
    let b = lattice(i, j + 1) + sx * (lattice(i + 1, j + 1) - lattice(i, j + 1));
    a + sy * (b - a)
}

const CELLS: [f64; 5] = [160.0, 80.0, 40.0, 20.0, 10.0];

/// A texture with structure at five scales, defocused by `sigma`.
///
/// The defocus is done in the frequency domain rather than by
/// convolution: each octave is a band around one spatial period,
/// so a Gaussian of deviation `sigma` multiplies it by that
/// Gaussian's own response there. Two properties earn it. The
/// coarse octaves come through untouched whatever the blur, which
/// is what lets a test compare two frames' low frequencies
/// exactly. And the texture is defined at a point, so a frame can
/// be taken through any transform without a second resampling.
fn texture(x: f64, y: f64, sigma: f64) -> f32 {
    let mut v = 0.6;
    let mut amplitude = 0.35;
    for cell in CELLS {
        let response = (-2.0 * std::f64::consts::PI.powi(2) * sigma * sigma / (cell * cell)).exp();
        v += amplitude * response * (octave(x, y, cell) - 0.5);
        amplitude *= 0.85;
    }
    v as f32
}

/// A gray RGB frame, one sample a pixel taken from `f`.
fn frame_of(width: usize, height: usize, f: impl Fn(f64, f64) -> f32 + Sync) -> WorkingImage {
    let data: Vec<f32> = (0..width * height)
        .into_par_iter()
        .flat_map_iter(|k| {
            let v = f((k % width) as f64, (k / width) as f64);
            [v, v, v]
        })
        .collect();
    WorkingImage::from_data(width, height, data).expect("a frame")
}

fn middle(width: usize, height: usize) -> [f64; 2] {
    [(width - 1) as f64 / 2.0, (height - 1) as f64 / 2.0]
}

/// The green channel of an image as a plane.
fn plane(image: &WorkingImage) -> Vec<f32> {
    image.data.chunks(3).map(|px| px[1]).collect()
}

/// Mean Laplacian energy of the log luminance over a box: the
/// measure the module reports, restricted so a border the warps
/// did not reach cannot decide it.
fn energy_over(image: &WorkingImage, x0: usize, x1: usize, margin: usize) -> f32 {
    let (w, h) = (image.width, image.height);
    let log = register::log_plane(&plane(image), 14.0);
    let energy = sharpness::laplacian_energy(&log, w, h);
    let mut sum = 0.0f64;
    let mut n = 0u64;
    for y in margin..h - margin {
        for x in x0..x1 {
            sum += energy[y * w + x] as f64;
            n += 1;
        }
    }
    (sum / n as f64).sqrt() as f32
}

fn sharpness(image: &WorkingImage, margin: usize) -> f32 {
    energy_over(image, margin, image.width - margin, margin)
}

/// How far an image is from the truth, over the interior.
fn error_against(image: &WorkingImage, truth: &WorkingImage, margin: usize) -> f32 {
    let (w, h) = (image.width, image.height);
    let mut sum = 0.0f64;
    let mut n = 0u64;
    for y in margin..h - margin {
        for x in margin..w - margin {
            let d = (image.pixel(x, y)[1] - truth.pixel(x, y)[1]) as f64;
            sum += d * d;
            n += 1;
        }
    }
    (sum / n as f64).sqrt() as f32
}

/// A stack of `n` frames of a scene whose depth runs across `x`:
/// frame `k` is sharp in its own band and blurred either side of
/// it, and each frame sees the scene through a small similarity,
/// as focus breathing and a nudged tripod leave it.
///
/// Returns the frames and, in the middle frame's geometry, the
/// picture that is sharp everywhere: what the merge is after.
fn depth_stack(width: usize, height: usize, n: usize) -> (Vec<WorkingImage>, WorkingImage) {
    let reference = n / 2;
    let bands = n as f64;
    let frames = (0..n)
        .map(|k| {
            let step = k as f64 - reference as f64;
            let scene = Transform::similarity(
                1.0 + 0.004 * step,
                (0.15 * step).to_radians(),
                middle(width, height),
                [1.5 * step, -step],
            );
            // The middle of this frame's sharp band, in scene x,
            // and how fast the defocus grows either side of it: a
            // tenth of the frame's width per unit of deviation, so
            // that the stack is the same stack at any size.
            let focus = (k as f64 + 0.5) / bands * width as f64;
            let ramp = width as f64 / 10.0;
            frame_of(width, height, move |x, y| {
                let (u, v) = scene.apply(x, y);
                texture(u, v, (u - focus).abs() / ramp)
            })
        })
        .collect();
    let truth = frame_of(width, height, |x, y| texture(x, y, 0.0));
    (frames, truth)
}

#[test]
fn a_depth_stack_comes_out_sharper_than_any_frame_of_it() {
    let (width, height) = (400usize, 300);
    let (frames, truth) = depth_stack(width, height, 5);
    let (merged, report) = stack(&frames, &Options::default()).expect("a stack");
    assert_eq!(report.reference, 2);
    assert_eq!(report.used(), 5, "{:#?}", report.frames);
    assert!(report.frames.iter().all(|f| f.dropped.is_none()));

    // Every link came in well under the gate, and every frame's
    // magnification comes back in the right direction and within
    // 0.004 of the truth. Not to a part in a thousand: the frames
    // are built 0.4% apart and the fit recovers three fifths to
    // three quarters of that, the defocus pulling on the rest.
    for f in &report.frames {
        if let Some(fit) = f.fit {
            assert!(fit.residual < 0.4, "frame {}: {:?}", f.index, fit);
        }
        let truth = 1.0 / (1.0 + 0.004 * (f.index as f64 - 2.0));
        let got = f.transform.scale();
        println!(
            "frame {} against {:?}: link residual {:.4}, scale onto the reference \
             {got:.5} against {truth:.5}",
            f.index,
            f.against,
            f.fit.map(|x| x.residual).unwrap_or(0.0),
        );
        assert!(
            (got - truth).abs() < 0.004,
            "frame {}: scale {got} against {truth}",
            f.index
        );
    }

    let margin = 24;
    let merged_sharpness = sharpness(&merged, margin);
    let each: Vec<f32> = frames.iter().map(|f| sharpness(f, margin)).collect();
    let sharpest_frame = each.iter().copied().fold(0.0f32, f32::max);
    let truth_sharpness = sharpness(&truth, margin);
    println!(
        "sharpness: frames {each:?}, merged {merged_sharpness:.4}, \
         all-sharp truth {truth_sharpness:.4}"
    );
    // Sharper than any frame that went in, by the measure the
    // module itself reports, and within reach of a frame that was
    // never defocused at all.
    assert!(
        merged_sharpness > sharpest_frame * 1.25,
        "merged {merged_sharpness} against the sharpest frame {sharpest_frame}"
    );
    assert!(
        merged_sharpness > truth_sharpness * 0.8,
        "merged {merged_sharpness} against an all-sharp frame's {truth_sharpness}"
    );

    // And nearer the all-sharp picture than any frame is.
    let merged_error = error_against(&merged, &truth, margin);
    let errors: Vec<f32> = frames
        .iter()
        .map(|f| error_against(f, &truth, margin))
        .collect();
    let closest = errors.iter().copied().fold(f32::MAX, f32::min);
    println!("error against the truth: frames {errors:?}, merged {merged_error:.5}");
    assert!(
        merged_error < closest * 0.6,
        "merged {merged_error} against the nearest frame's {closest}"
    );

    // Sharper everywhere, not only on average. Two claims, and
    // the second is the one that means "everywhere": in each
    // frame's own band the merge comes within a tenth of that
    // frame, and the merge's *worst* band beats every frame's best
    // band but one — which is to say there is nowhere the merge is
    // as soft as every frame is somewhere.
    let mut merged_worst = f32::MAX;
    let mut frame_bests: Vec<f32> = vec![0.0; frames.len()];
    for k in 0..5 {
        let x0 = (k * width / 5).max(margin);
        let x1 = ((k + 1) * width / 5).min(width - margin);
        let here = energy_over(&merged, x0, x1, margin);
        merged_worst = merged_worst.min(here);
        let mut best_here = 0.0f32;
        for (i, f) in frames.iter().enumerate() {
            let there = energy_over(f, x0, x1, margin);
            frame_bests[i] = frame_bests[i].max(there);
            best_here = best_here.max(there);
        }
        println!("band {k}: merged {here:.4}, best frame there {best_here:.4}");
        assert!(
            here > best_here * 0.85,
            "band {k}: merged {here} against the best frame's {best_here}"
        );
    }
    let frame_worsts: Vec<f32> = frames
        .iter()
        .map(|f| {
            (0..5)
                .map(|k| {
                    let x0 = (k * width / 5).max(margin);
                    let x1 = ((k + 1) * width / 5).min(width - margin);
                    energy_over(f, x0, x1, margin)
                })
                .fold(f32::MAX, f32::min)
        })
        .collect();
    let best_worst = frame_worsts.iter().copied().fold(0.0f32, f32::max);
    println!(
        "the merge's softest band is {merged_worst:.4}; the frames' softest are \
         {frame_worsts:?}"
    );
    assert!(
        merged_worst > best_worst * 1.5,
        "the merge's softest band {merged_worst} against the frames' best softest \
         {best_worst}"
    );
}

/// A stack of sharp frames each seen through a known similarity, as
/// a hand steps a focus: each frame's similarity comes back within a
/// quarter of a pixel at the corners (measured: 0.03 and 0.11, the
/// stack's fit as it was; the kernel does not enter it), and the
/// frames resampled by Lanczos-3 merge back to the scene.
#[test]
fn a_stacks_known_similarity_is_recovered() {
    let (width, height) = (400usize, 300);
    let scenes: Vec<Transform> = (0..3)
        .map(|k| {
            let step = k as f64 - 1.0;
            Transform::similarity(
                1.0 + 0.002 * step,
                (0.5 * step).to_radians(),
                middle(width, height),
                [2.0 * step, -1.5 * step],
            )
        })
        .collect();
    let frames: Vec<WorkingImage> = scenes
        .iter()
        .map(|scene| {
            let scene = *scene;
            frame_of(width, height, move |x, y| {
                let (u, v) = scene.apply(x, y);
                texture(u, v, 0.0)
            })
        })
        .collect();
    let (merged, report) = stack(&frames, &Options::default()).expect("a stack");
    assert_eq!((report.reference, report.used()), (1, 3));
    for f in &report.frames {
        let truth = scenes[f.index].inverse().unwrap();
        let off = f.transform.corner_distance(&truth, width, height);
        println!("frame {}: {off:.3} px at the corners", f.index);
        assert!(off < 0.25, "frame {}: {off} px", f.index);
    }
    let truth = frame_of(width, height, |x, y| texture(x, y, 0.0));
    let error = error_against(&merged, &truth, 24);
    println!("a sharp stack merged back to {error:.5} of the scene");
    assert!(error < 0.01, "{error}");
}

/// Two frames, each sharp in one half, and one of them a twentieth
/// brighter than the other. A merge that switched frames at the
/// boundary would leave that twentieth as a step; the pyramid has
/// to spread it over a distance.
#[test]
fn a_band_boundary_leaves_no_step() {
    let (width, height) = (400usize, 300);
    const OFFSET: f32 = 0.05;
    const BLUR: f64 = 3.0;
    let edge = width / 2;
    let left = frame_of(width, height, move |x, y| {
        texture(x, y, if (x as usize) < edge { 0.0 } else { BLUR })
    });
    let right = frame_of(width, height, move |x, y| {
        texture(x, y, if (x as usize) < edge { BLUR } else { 0.0 }) + OFFSET
    });
    let (merged, report) = stack(&[left.clone(), right], &Options::default()).expect("a stack");
    assert_eq!(report.used(), 2);

    // What is left of `merged - left` once the columns are
    // averaged is the offset: 0 where the left frame won, the
    // whole offset where the right frame did. Averaged over the
    // columns and no further, it still carries a couple of
    // hundredths of the two frames' own difference in texture —
    // the fine octaves the defocus attenuated do not cancel and do
    // not average away over three hundred rows — so the profile is
    // smoothed over thirteen pixels before its slope is taken. The
    // crossing is tens of pixels wide, so the smoothing does not
    // reach it.
    let raw: Vec<f32> = (0..width)
        .map(|x| {
            let mut sum = 0.0f64;
            for y in 0..height {
                sum += (merged.pixel(x, y)[1] - left.pixel(x, y)[1]) as f64;
            }
            (sum / height as f64) as f32
        })
        .collect();
    let profile: Vec<f32> = (0..width)
        .map(|x| {
            let lo = x.saturating_sub(6);
            let hi = (x + 7).min(width);
            raw[lo..hi].iter().sum::<f32>() / (hi - lo) as f32
        })
        .collect();
    let mean = |r: std::ops::Range<usize>| {
        let n = r.len();
        profile[r].iter().sum::<f32>() / n as f32
    };
    let step = profile[40..width - 40]
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    let low = mean(40..edge - 60);
    let high = mean(edge + 60..width - 40);
    println!(
        "seam: the offset crosses from {low:.4} to {high:.4}, \
         the steepest pixel {step:.5} ({:.0} px to cross)",
        OFFSET / step
    );
    // Both ends are reached, so the blend really did switch
    // frames. The right half does not reach the whole offset and
    // should not: the offset is a constant, a constant lives only
    // in the top of the pyramid, and at the top of the pyramid the
    // two frames are equally sharp and are averaged, which is the
    // right answer for every part of a focus stack that is not
    // about detail. Placed exactly where they are, the right half
    // comes to 0.36 of the offset. As the chain places them it is
    // 0.57: the gradient fit's placing, turned a third of a degree
    // by the two halves' difference in blur, since the two frames
    // are a whole step of defocus apart and the phase's refinement
    // is turned away on them. The bound below is the chain's as it
    // is: a placing that took the turn out would come to 0.36 and
    // fail it, and the bound should then come down to 0.25.
    assert!(
        low < 0.15 * OFFSET,
        "the left frame did not win its half: {low}"
    );
    assert!(
        high > 0.4 * OFFSET,
        "the right frame did not win its half: {high}"
    );
    // And what crossing there is takes tens of pixels, not one.
    assert!(
        step < OFFSET / 12.0,
        "the offset crosses in {:.0} px, which is a step",
        OFFSET / step
    );
    // Nothing overshoots either side of the two levels.
    let lowest = profile[40..width - 40]
        .iter()
        .copied()
        .fold(f32::MAX, f32::min);
    let highest = profile[40..width - 40]
        .iter()
        .copied()
        .fold(f32::MIN, f32::max);
    assert!(
        lowest > -0.15 * OFFSET && highest < 1.15 * OFFSET,
        "the crossing overshoots: {lowest} to {highest}"
    );
}

/// A frame of another scene cannot be registered, and is said so
/// and left out rather than merged into the picture wrong.
#[test]
fn a_frame_that_will_not_register_is_dropped_and_reported() {
    let (width, height) = (400usize, 300);
    let (mut frames, _) = depth_stack(width, height, 3);
    // Another picture entirely: the texture read a long way off,
    // which shares its statistics and none of its structure.
    let stranger = frame_of(width, height, |x, y| texture(x + 9000.0, y + 7000.0, 0.0));
    frames.push(stranger);

    let options = Options {
        reference: Reference::Index(1),
        ..Default::default()
    };
    let (merged, report) = stack(&frames, &options).expect("a stack");
    assert_eq!(report.reference, 1);
    assert_eq!(report.used(), 3, "{:#?}", report.frames);
    let dropped = &report.frames[3];
    assert!(dropped.dropped.is_some(), "{dropped:?}");
    println!("dropped: {}", dropped.dropped.as_ref().expect("a reason"));
    assert!(report.frames[..3].iter().all(|f| f.dropped.is_none()));

    // And the picture is the one the three good frames make: the
    // stranger did not get in.
    let (without, _) = stack(&frames[..3], &options).expect("a stack of the three");
    assert_eq!(merged.data, without.data);
}

/// One frame in is that frame out: the weights cancel, and the
/// pyramid taken apart and put back together is itself.
#[test]
fn one_frame_in_is_that_frame_out() {
    let (width, height) = (301usize, 197);
    let one = frame_of(width, height, |x, y| texture(x, y, 0.0));
    let (merged, report) =
        stack(std::slice::from_ref(&one), &Options::default()).expect("a stack of one");
    assert_eq!(report.reference, 0);
    assert_eq!(report.used(), 1);
    assert!(report.frames[0].fit.is_none());
    assert!(report.coverage.iter().all(|&c| c == 1));
    assert_eq!(report.full_coverage_fraction(), 1.0);
    let worst = merged
        .data
        .iter()
        .zip(&one.data)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    println!("one frame in, {worst:.3e} out; {} levels", report.levels);
    assert!(worst < 1e-5, "the pyramid did not round trip: {worst}");
}

/// The halo §71 names: a sharp near edge over a blurred far
/// background. The frames focused far carry the near object's
/// out-of-focus disc spread over the background, and a merge that
/// is not careful brings it in beside the silhouette.
///
/// Returns the frames, the picture with no halo in it, and where
/// the bar's right edge is.
fn depth_edge(width: usize, height: usize, sigma: f64) -> (Vec<WorkingImage>, WorkingImage, usize) {
    let (x0, x1) = (width / 3, 2 * width / 3);
    let bar = move |x: f64| {
        if x >= x0 as f64 && x < x1 as f64 {
            1.0
        } else {
            0.0
        }
    };
    // The background, and a foreground half again as bright.
    let back = |x: f64, y: f64, s: f64| texture(x, y, s) * 0.4;
    let front = |x: f64, y: f64, s: f64| texture(x + 3000.0, y, s) * 1.1;
    // Abramowitz and Stegun 7.1.26: enough of an error function
    // for a test fixture.
    let erf = |t: f64| {
        let s = t.signum();
        let t = t.abs();
        let u = 1.0 / (1.0 + 0.327_591_1 * t);
        let y = 1.0
            - (((((1.061_405_429 * u - 1.453_152_027) * u) + 1.421_413_741) * u - 0.284_496_736)
                * u
                + 0.254_829_592)
                * u
                * (-t * t).exp();
        s * y
    };
    // A defocused bar's coverage at x: the Gaussian's integral
    // over it, which is the alpha its disc has there.
    let alpha = move |x: f64| {
        let n = |t: f64| 0.5 * (1.0 + erf(t / (sigma * std::f64::consts::SQRT_2)));
        (n(x1 as f64 - x) - n(x0 as f64 - x)).clamp(0.0, 1.0)
    };
    // Near focus: the foreground sharp and hard edged, the
    // background defocused behind it.
    let near = frame_of(width, height, move |x, y| {
        let b = bar(x) as f32;
        b * front(x, y, 0.0) + (1.0 - b) * back(x, y, sigma)
    });
    // Far focus: the background sharp, and the defocused
    // foreground laid over it with the coverage its disc has.
    let far = frame_of(width, height, move |x, y| {
        let a = alpha(x) as f32;
        a * front(x, y, sigma) + (1.0 - a) * back(x, y, 0.0)
    });
    let truth = frame_of(width, height, move |x, y| {
        let b = bar(x) as f32;
        b * front(x, y, 0.0) + (1.0 - b) * back(x, y, 0.0)
    });
    (vec![near, far], truth, x1)
}

/// The halo beside the silhouette, as a fraction of the step
/// across it: the background's local mean in the thirty pixels
/// beyond the bar, over its own level further out.
///
/// The baseline is taken from the frame itself rather than
/// assumed zero, because a defocused texture's column mean is not
/// its sharp one's: a few percent of the step is in the fixture
/// whatever the merge does, and it is not the halo.
fn halo(merged: &WorkingImage, truth: &WorkingImage, edge: usize) -> f32 {
    let (width, height) = (merged.width, merged.height);
    let profile: Vec<f32> = (edge..width)
        .map(|x| {
            let mut sum = 0.0f64;
            for y in 8..height - 8 {
                sum += (merged.pixel(x, y)[1] - truth.pixel(x, y)[1]) as f64;
            }
            (sum / (height - 16) as f64) as f32
        })
        .collect();
    let far = &profile[40..70];
    let baseline = far.iter().sum::<f32>() / far.len() as f32;
    // Past the first few pixels, where the bar's own hard edge is
    // resampled and every merge has the same trouble with it.
    let worst = profile[6..36]
        .iter()
        .map(|v| v - baseline)
        .fold(0.0f32, |a, b| if b.abs() > a.abs() { b } else { a });
    // The step across the silhouette, in the same units.
    let mean = |image: &WorkingImage, x0: usize, x1: usize| {
        let mut sum = 0.0f64;
        for y in 8..height - 8 {
            for x in x0..x1 {
                sum += image.pixel(x, y)[1] as f64;
            }
        }
        sum / ((height - 16) * (x1 - x0)) as f64
    };
    let step = mean(truth, edge - 40, edge - 10) - mean(truth, edge + 40, edge + 70);
    (worst as f64 / step) as f32
}

/// The halo §71 names, and what the pyramid is worth against it:
/// the same weights applied with no pyramid at all is the baseline.
#[test]
fn a_depth_edge_leaves_little_halo() {
    let (width, height) = (400usize, 300);
    let (frames, truth, edge) = depth_edge(width, height, 8.0);
    // Neither with the spill (`spill`), which takes some of the halo
    // whatever the pyramid: this is the pyramid's share.
    let flat = Options {
        max_levels: 1,
        spill: false,
        ..Default::default()
    };
    let (merged, report) = stack(&frames, &flat).expect("a stack with no pyramid");
    assert_eq!(report.used(), 2, "{:#?}", report.frames);
    let without = halo(&merged, &truth, edge);
    let pyramid = Options {
        spill: false,
        ..Default::default()
    };
    let (merged, report) = stack(&frames, &pyramid).expect("a stack");
    assert_eq!(report.used(), 2, "{:#?}", report.frames);
    let with = halo(&merged, &truth, edge);
    let (merged, _) = stack(&frames, &Options::default()).expect("a stack");
    let spilled = halo(&merged, &truth, edge);
    println!(
        "halo beyond the silhouette: {:+.1}% of the step with no pyramid, \
         {:+.1}% with {} levels, {:+.1}% with the spill held down too",
        without * 100.0,
        with * 100.0,
        report.levels,
        spilled * 100.0
    );
    assert!(
        without > 0.05,
        "the fixture has no halo to take out: {without}"
    );
    // The fit reads the near frame's growing discs as a scale of
    // about 2% and warps it; under Lanczos-3 that warp no longer
    // softens the no-pyramid baseline into a larger halo (13% under
    // bilinear, 9% now), so the pyramid's share of it is measured
    // against a smaller one: 4.3% of 9.1%.
    assert!(
        with.abs() < 0.05 && with < without * 0.5,
        "the blend leaves a halo of {:.1}% of the step, against {:.1}% with no \
         pyramid",
        with * 100.0,
        without * 100.0
    );
    assert!(
        spilled.abs() <= with.abs() + 0.002,
        "the spill held down leaves a halo of {:.1}% of the step, against {:.1}%",
        spilled * 100.0,
        with * 100.0
    );
}

#[test]
fn frames_of_two_sizes_are_refused() {
    let a = frame_of(16, 16, |x, y| texture(x, y, 0.0));
    let b = frame_of(16, 15, |x, y| texture(x, y, 0.0));
    let e = stack(&[a, b], &Options::default()).expect_err("two sizes");
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
    let e = stack(&[], &Options::default()).expect_err("no frames");
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
}

/// A region that is flat in every frame has no sharpness, and the
/// weight floor is a fraction of a frame's own mean sharpness, so
/// there is nothing to weigh the frames by there. The merge has to
/// fall back to their plain mean rather than divide by nothing.
///
/// The value matters. `log2(0.25)` is exactly -2, so the Laplacian
/// of the log is exactly zero and so is every weight; a value
/// whose log2 is not exact leaves a few ulps of energy behind and
/// hides the fault. The size matters too: at 400x300 the pyramid
/// is four levels deep, where a merge that came out black would
/// come out black at every one of them.
#[test]
fn a_region_flat_in_every_frame_is_their_mean_and_not_black() {
    let (width, height) = (400usize, 300);
    let one = frame_of(width, height, |_, _| 0.25);
    let (merged, report) = stack(&[one.clone(), one.clone()], &Options::default())
        .expect("a stack of two flat frames");
    assert!(report.levels >= 4, "{} levels", report.levels);
    let worst = merged
        .data
        .iter()
        .map(|v| (v - 0.25).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-5, "a flat frame came back {worst} off");

    // And with the floor turned off entirely, which is a setting
    // the options offer: half the picture textured, half of it the
    // same exact flat value.
    let edge = width / 2;
    let half = |sigma: f64| {
        frame_of(width, height, move |x, y| {
            if (x as usize) < edge {
                texture(x, y, sigma)
            } else {
                0.25
            }
        })
    };
    let options = Options {
        weight_floor: 0.0,
        ..Default::default()
    };
    let (merged, _) = stack(&[half(0.0), half(3.0)], &options).expect("a stack");
    let mut worst = 0.0f32;
    for y in 8..height - 8 {
        for x in edge + 8..width - 8 {
            worst = worst.max((merged.pixel(x, y)[1] - 0.25).abs());
        }
    }
    // Not zero: the pyramid carries the textured half's low
    // frequencies a little way across the boundary, which is the
    // blend doing its job. A tenth of a percent of the value, as
    // against the whole of it that dividing by nothing would cost.
    println!("the flat half is {worst:.5} off its own value with no weight floor");
    assert!(
        worst < 5e-3,
        "the flat half came back {worst} off with no weight floor"
    );
}

/// The camera-space entry measures camera luminance everywhere it
/// measures luminance, which is what its own doc promises.
///
/// Two halves to it. Both weightings sum to one, so on a gray
/// frame they are the same plane and the two entries must agree
/// exactly. On a frame whose detail is all in the green — which is
/// what an unbalanced mosaic's RGB looks like — they weigh that
/// green differently, 0.678 against 0.5, and the scores must part.
#[test]
fn a_camera_stack_measures_camera_luminance() {
    let (width, height) = (200usize, 150);
    let gray: Vec<WorkingImage> = [0.0f64, 2.0]
        .iter()
        .map(|&sigma| frame_of(width, height, move |x, y| texture(x, y, sigma)))
        .collect();
    let as_camera: Vec<CameraImage> = gray
        .iter()
        .map(|f| CameraImage::from_data(width, height, f.data.clone()).expect("a frame"))
        .collect();
    let (working, wr) = stack(&gray, &Options::default()).expect("a working stack");
    let (camera, cr) = stack_camera(&as_camera, &Options::default()).expect("a camera stack");
    // Not bit-identical: the camera weights are powers of two and
    // sum to exactly one on a gray pixel, the working space's do
    // not, so the two planes differ by an ulp before anything else
    // happens. Everything after that is the same arithmetic.
    let worst = working
        .data
        .iter()
        .zip(&camera.data)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    println!(
        "gray frames: the two entries differ by {worst:.2e}, scores {:.6} and {:.6}",
        wr.frames[0].sharpness, cr.frames[0].sharpness
    );
    assert!(worst < 1e-5, "gray frames came out {worst} apart");
    assert!((wr.frames[0].sharpness - cr.frames[0].sharpness).abs() < 1e-5);

    // Detail in the green alone, red and blue flat.
    let green: Vec<CameraImage> = [0.0f64, 2.0]
        .iter()
        .map(|&sigma| {
            let data: Vec<f32> = (0..width * height)
                .into_par_iter()
                .flat_map_iter(|k| {
                    let v = texture((k % width) as f64, (k / width) as f64, sigma);
                    [0.30f32, v, 0.20]
                })
                .collect();
            CameraImage::from_data(width, height, data).expect("a frame")
        })
        .collect();
    let as_working: Vec<WorkingImage> = green
        .iter()
        .map(|f| WorkingImage::from_data(width, height, f.data.clone()).expect("a frame"))
        .collect();
    let (_, cr) = stack_camera(&green, &Options::default()).expect("a camera stack");
    let (_, wr) = stack(&as_working, &Options::default()).expect("a working stack");
    assert!(cr.frames[0].sharpness > 0.0 && wr.frames[0].sharpness > 0.0);
    println!(
        "green-only frames: camera score {:.6}, working score {:.6}",
        cr.frames[0].sharpness, wr.frames[0].sharpness
    );
    assert!(
        (cr.frames[0].sharpness - wr.frames[0].sharpness).abs() > 1e-4,
        "the two weightings gave the same score on a green-only frame: {} and {}",
        cr.frames[0].sharpness,
        wr.frames[0].sharpness
    );
}

/// A fit that finds the picture but says the camera moved further
/// than a stack's camera moves is refused on the transform, not on
/// the residual.
#[test]
fn a_frame_the_fit_puts_too_far_away_is_dropped() {
    let (width, height) = (400usize, 300);
    // A twentieth of the diagonal is 25 px; this is 40, and the
    // pyramid finds it, so the residual will be excellent.
    let moved = frame_of(width, height, |x, y| texture(x + 40.0, y, 0.0));
    let still = frame_of(width, height, |x, y| texture(x, y, 0.0));
    let (_, report) = stack(&[moved, still], &Options::default()).expect("a stack");
    assert_eq!(report.reference, 1);
    let dropped = report.frames[0]
        .dropped
        .as_ref()
        .expect("the frame should be dropped");
    println!("dropped: {dropped}");
    match dropped {
        Dropped::TooFar { pixels, limit } => {
            assert!((*pixels - 40.0).abs() < 1.0, "{pixels} px");
            assert!((*limit - 25.0).abs() < 0.1, "{limit} px");
        }
        other => panic!("wanted TooFar, got {other}"),
    }
    // On the residual alone it would have been believed.
    let fit = report.frames[0].fit.expect("a fit was made");
    assert!(fit.residual < 0.05, "{fit:?}");
    assert_eq!(report.used(), 1);
}

#[test]
fn the_sharpest_frame_can_be_the_reference() {
    let (width, height) = (200usize, 150);
    let frames = vec![
        frame_of(width, height, |x, y| texture(x, y, 4.0)),
        frame_of(width, height, |x, y| texture(x, y, 0.0)),
        frame_of(width, height, |x, y| texture(x, y, 2.0)),
    ];
    let options = Options {
        reference: Reference::Sharpest,
        ..Default::default()
    };
    let (_, report) = stack(&frames, &options).expect("a stack");
    assert_eq!(report.reference, 1);
    assert_eq!(
        Reference::Middle,
        Options::default().reference,
        "the default is the middle frame"
    );
}

/// What the merge that held every frame gave: the report whole,
/// across references, selectivities, a dropped frame, and both
/// luminance weightings, and the samples by their bits where the
/// stack is too short for the prior (which the held merge
/// predates); where it is not, they differ.
#[test]
fn the_merge_in_passes_is_the_merge_that_held_every_frame() {
    let (width, height) = (240usize, 180);
    let (five, _) = depth_stack(width, height, 5);
    let (mut four, _) = depth_stack(width, height, 4);
    let (nine, _) = depth_stack(width, height, 9);
    // A frame of another scene: its link fails, and the chain goes
    // on from the last frame that held.
    four[1] = frame_of(width, height, |x, y| texture(x + 913.0, y + 377.0, 0.0));
    // The held merge predates the spill (`spill`), which is off here
    // so the two can be held to each other.
    let base = Options {
        spill: false,
        ..Options::default()
    };
    let cases = [
        ("five, middle", &five, base),
        (
            "five, sharpest",
            &five,
            Options {
                reference: Reference::Sharpest,
                ..base
            },
        ),
        (
            "five, frame 0",
            &five,
            Options {
                reference: Reference::Index(0),
                ..base
            },
        ),
        (
            "five, frame 4, selectivity 3",
            &five,
            Options {
                reference: Reference::Index(4),
                selectivity: 3.0,
                ..base
            },
        ),
        (
            "five, selectivity 0",
            &five,
            Options {
                selectivity: 0.0,
                ..base
            },
        ),
        ("four, one dropped", &four, base),
        ("nine, middle", &nine, base),
        (
            "nine, selectivity 0",
            &nine,
            Options {
                selectivity: 0.0,
                ..base
            },
        ),
    ];
    for (name, frames, options) in cases {
        // The nine-frame cases ask only whether the prior speaks;
        // one weighting is enough for that.
        let lumas: &[[f32; 3]] = if frames.len() == 9 {
            &[WORKING_LUMA]
        } else {
            &[WORKING_LUMA, CAMERA_LUMA]
        };
        for &luma in lumas {
            let samples: Vec<&[f32]> = frames.iter().map(|f| f.data.as_slice()).collect();
            let (want, want_report) =
                in_memory::merge(&samples, width, height, luma, &options).expect("held");
            let (got, got_report) =
                merge(&samples, width, height, luma, &options).expect("in passes");
            assert_eq!(got_report, want_report, "{name}");
            // The held merge predates the stack's prior, which
            // speaks from eight frames up and above a selectivity
            // of 0; without it the samples are the same to the bit.
            let same = got
                .iter()
                .map(|v| v.to_bits())
                .eq(want.iter().map(|v| v.to_bits()));
            assert_eq!(
                same,
                got_report.used() < prior::MIN_FRAMES || options.selectivity <= 0.0,
                "{name}: {} frames used, the samples {}",
                got_report.used(),
                if same { "the same" } else { "differ" }
            );
        }
    }
    assert_eq!(
        stack(&four, &base).unwrap().1.used(),
        3,
        "the fixture drops a frame"
    );
}

/// Read rather than handed over: the same merge, each frame read
/// once to place it and once to blend it, said in that order; with
/// the sharpest frame as the reference, a scoring pass first.
#[test]
fn a_stack_read_frame_by_frame_is_the_stack_handed_over() {
    let (width, height) = (240usize, 180);
    let (frames, _) = depth_stack(width, height, 5);
    let camera: Vec<CameraImage> = frames
        .iter()
        .map(|f| CameraImage::from_data(width, height, f.data.clone()).unwrap())
        .collect();
    for (reference, passes) in [(Reference::Middle, 2), (Reference::Sharpest, 3)] {
        let options = Options {
            reference,
            ..Options::default()
        };
        let (want, want_report) = stack_camera(&camera, &options).expect("handed over");
        let mut reads = vec![0usize; camera.len()];
        let mut steps = Vec::new();
        let (got, got_report) = stack_camera_from(
            camera.len(),
            |k| {
                reads[k] += 1;
                Ok::<_, Error>(camera[k].clone())
            },
            |s| steps.push(s),
            &options,
        )
        .expect("read");
        assert_eq!(got_report, want_report);
        assert!(
            got.data
                .iter()
                .map(|v| v.to_bits())
                .eq(want.data.iter().map(|v| v.to_bits()))
        );
        assert_eq!(reads, vec![passes; camera.len()], "{reference:?}");
        let n = camera.len();
        let mut said: Vec<Step> = (1..=n)
            .map(|index| Step::Reading { index, of: n })
            .collect();
        said.push(Step::Placing);
        said.extend((1..=n).map(|index| Step::Blending { index, of: n }));
        assert_eq!(steps, said, "{reference:?}");
    }
}

/// A stack long enough for the prior, made again from the places
/// it found: the prior's evidence read again in the chain's order,
/// each frame used read twice and the one dropped not at all, and
/// the picture the same to the bit.
#[test]
fn a_stack_placed_again_hears_its_prior_again() {
    let (width, height) = (240usize, 180);
    let (mut frames, _) = depth_stack(width, height, 10);
    // A frame of another scene, dropped, and the chain goes on.
    frames[8] = frame_of(width, height, |x, y| texture(x + 913.0, y + 377.0, 0.0));
    let camera: Vec<CameraImage> = frames
        .iter()
        .map(|f| CameraImage::from_data(width, height, f.data.clone()).unwrap())
        .collect();
    let options = Options {
        reference: Reference::Index(3),
        ..Options::default()
    };
    assert!(options.selectivity > 0.0);
    let (first, report) = stack_camera(&camera, &options).expect("first");
    let used = report.used();
    assert!(used >= prior::MIN_FRAMES && used < camera.len(), "{used}");
    // The prior speaks: the merge that predates it gives another
    // picture.
    let samples: Vec<&[f32]> = camera.iter().map(|f| f.data.as_slice()).collect();
    let (held, _) = in_memory::merge(&samples, width, height, CAMERA_LUMA, &options).expect("held");
    assert!(first.data.iter().zip(&held).any(|(a, b)| a != b));

    let placed: Vec<_> = report
        .frames
        .iter()
        .map(|f| f.used().then_some(f.transform))
        .collect();
    let mut reads = vec![0usize; camera.len()];
    let mut order = Vec::new();
    let mut steps = Vec::new();
    let (again, again_report) = stack_camera_placed(
        3,
        &placed,
        report.clipped,
        |k| {
            reads[k] += 1;
            order.push(k);
            Ok::<_, Error>(camera[k].clone())
        },
        |s| steps.push(s),
        &options,
    )
    .expect("again");
    assert!(
        again
            .data
            .iter()
            .map(|v| v.to_bits())
            .eq(first.data.iter().map(|v| v.to_bits()))
    );
    assert_eq!(again_report.coverage, report.coverage);
    let twice: Vec<usize> = placed.iter().map(|p| 2 * p.is_some() as usize).collect();
    assert_eq!(reads, twice);
    let used_order: Vec<usize> = [3, 4, 5, 6, 7, 9, 2, 1, 0]
        .into_iter()
        .filter(|&k| placed[k].is_some())
        .collect();
    assert_eq!(order[..used], used_order[..], "the chain's order");
    let mut said: Vec<Step> = (1..=used)
        .map(|index| Step::Reading { index, of: used })
        .collect();
    said.push(Step::Placing);
    said.extend((1..=used).map(|index| Step::Blending { index, of: used }));
    assert_eq!(steps, said);

    // At a selectivity of 0 the prior is not heard, and each frame
    // is read once.
    let flat = Options {
        selectivity: 0.0,
        ..options
    };
    let (first, report) = stack_camera(&camera, &flat).expect("first");
    let placed: Vec<_> = report
        .frames
        .iter()
        .map(|f| f.used().then_some(f.transform))
        .collect();
    let mut reads = 0;
    let (again, _) = stack_camera_placed(
        3,
        &placed,
        report.clipped,
        |k| {
            reads += 1;
            Ok::<_, Error>(camera[k].clone())
        },
        |_| {},
        &flat,
    )
    .expect("again");
    assert_eq!(first.data, again.data);
    assert_eq!(reads, report.used());
}

/// A frame that fails to read on the second pass ends the merge
/// with its error; one of another size is refused by name.
#[test]
fn a_frame_that_fails_its_second_read_ends_the_merge() {
    let (width, height) = (120usize, 90);
    let (frames, _) = depth_stack(width, height, 3);
    let camera: Vec<CameraImage> = frames
        .iter()
        .map(|f| CameraImage::from_data(width, height, f.data.clone()).unwrap())
        .collect();
    let mut reads = 0;
    let e = stack_camera_from(
        3,
        |k| {
            reads += 1;
            if reads > 3 {
                Err(Error::Decode("gone".into()))
            } else {
                Ok(camera[k].clone())
            }
        },
        |_| {},
        &Options::default(),
    )
    .expect_err("cut short");
    assert!(matches!(e, Error::Decode(_)), "{e}");
    let small = CameraImage::from_data(60, 45, vec![0.5; 60 * 45 * 3]).unwrap();
    let e = stack_camera_from(
        3,
        |k| {
            Ok::<_, Error>(if k == 2 {
                small.clone()
            } else {
                camera[k].clone()
            })
        },
        |_| {},
        &Options::default(),
    )
    .expect_err("two sizes");
    assert!(
        e.to_string()
            .contains("frame 1 is 120x90 and frame 2 is 60x45"),
        "{e}"
    );
    let none = stack_camera_from(
        0,
        |_| Ok::<_, Error>(small.clone()),
        |_| {},
        &Options::default(),
    );
    assert!(matches!(none, Err(Error::Unsupported(_))));
}

/// Not a check, a measurement: `cargo test --release -p
/// greycard-core -- --ignored --nocapture timing_of_a_stack`.
#[test]
#[ignore = "a timing, not a test"]
fn timing_of_a_stack_at_twenty_four_megapixels() {
    /// The high-water mark of this process's resident set, in
    /// gigabytes, as the kernel has counted it so far. Linux only;
    /// this is a measurement, not a check.
    fn peak_gb() -> f64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|k| k.parse::<f64>().ok())
            })
            .map(|kb| kb / 1_048_576.0)
            .unwrap_or(f64::NAN)
    }
    let (width, height) = (6000usize, 4000);
    // The first stack of a run pays for the pages of every plane
    // it allocates, and the allocator only has those pages once a
    // full-size stack has asked for them: warming at 512 pixels
    // left the five-frame run a quarter slower than the ten-frame
    // one that followed it.
    let (warm, _) = depth_stack(width, height, 2);
    let _ = stack(&warm, &Options::default());
    drop(warm);
    for (width, height, n) in [
        (width, height, 5usize),
        (width, height, 10),
        (8192, 5464, 10),
    ] {
        let built = std::time::Instant::now();
        let (frames, _) = depth_stack(width, height, n);
        let built = built.elapsed();
        let start = std::time::Instant::now();
        let (merged, report) = stack(&frames, &Options::default()).expect("a stack");
        let took = start.elapsed();
        println!(
            "{n} frames of {width}x{height}: {:>6.2} s ({:.2} s a frame), {} levels, \
             reference {}, {} used, every frame over {:.1}% of the picture \
             (the frames took {:.1} s to build; merged {} samples; peak resident                  {:.1} GB)",
            took.as_secs_f64(),
            took.as_secs_f64() / n as f64,
            report.levels,
            report.reference,
            report.used(),
            report.full_coverage_fraction() * 100.0,
            built.as_secs_f64(),
            merged.data.len(),
            peak_gb(),
        );
        for f in &report.frames {
            println!(
                "  frame {} sharpness {:.4}{}",
                f.index,
                f.sharpness,
                match (&f.fit, &f.dropped) {
                    (_, Some(d)) => format!(" DROPPED, {d}"),
                    (Some(fit), None) => format!(
                        ", residual {:.4} over {:.1}%, scale {:.6}, {} iterations",
                        fit.residual,
                        fit.overlap * 100.0,
                        fit.transform.scale(),
                        fit.iterations
                    ),
                    (None, None) => " (the reference)".into(),
                }
            );
        }
    }
}

/// Not a check, a measurement of what the spill costs: frames read
/// in passes (`stack_camera_from`), each a copy of one held at 24
/// megapixels, so the merge's own working set is what grows; with
/// `GREYCARD_SPILL=0` the spill is off, and with
/// `GREYCARD_SPILL_CLIP=1` every frame has a blown square, so the
/// spill is gathered and every frame measured. Run each way in its own
/// process for the peak: `GREYCARD_SPILL=1 cargo test --release -p
/// greycard-core -- --ignored --nocapture timing_of_the_spill`.
#[test]
#[ignore = "a timing, not a test"]
fn timing_of_the_spill() {
    let said = std::env::var("GREYCARD_SPILL").unwrap_or_default();
    let spill = said != "0";
    let blown = std::env::var("GREYCARD_SPILL_CLIP").is_ok_and(|v| v == "1");
    let peak_mb = || {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|k| k.parse::<f64>().ok())
            })
            .map_or(f64::NAN, |kb| kb / 1024.0)
    };
    let options = Options {
        spill,
        ..Options::default()
    };
    for n in [5usize, 10] {
        let (frames, _) = depth_stack(6000, 4000, n);
        let camera: Vec<CameraImage> = frames
            .into_iter()
            .map(|mut f| {
                if blown {
                    for y in 1800..2000 {
                        let row = &mut f.data[(y * 6000 + 2900) * 3..(y * 6000 + 3100) * 3];
                        row.fill(4.0);
                    }
                }
                CameraImage::from_data(f.width, f.height, f.data).unwrap()
            })
            .collect();
        let held = peak_mb();
        let start = std::time::Instant::now();
        let _ = stack_camera_from(n, |k| Ok::<_, Error>(camera[k].clone()), |_| {}, &options)
            .expect("a stack");
        println!(
            "spill {said:?}, blown {blown}: {n} frames of 6000x4000 in passes, {:.2} s; peak {:.0} MB, \
             {:.0} MB over the frames held",
            start.elapsed().as_secs_f64(),
            peak_mb(),
            peak_mb() - held
        );
    }
}

/// The weights kept for the report change nothing of the picture,
/// to the bit, and say what the blend did: a winner of the stack at
/// every pixel, every frame weighing something, and the frame sharp
/// in a band winning it at full resolution with more than an even
/// share there. At a count with the stack's prior heard too.
#[test]
fn the_kept_weights_are_the_blends_and_change_nothing() {
    let (width, height) = (240usize, 180);
    for n in [5usize, 12] {
        let (frames, _) = depth_stack(width, height, n);
        let (plain, without) = stack(&frames, &Options::default()).expect("a stack");
        assert!(without.weights.is_none());
        let keeping = Options {
            keep_weights: true,
            ..Options::default()
        };
        let (kept, report) = stack(&frames, &keeping).expect("a stack keeping its weights");
        let bits = |i: &WorkingImage| i.data.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&plain), bits(&kept), "{n} frames");
        let levels = report.weights.expect("the weights kept");
        assert_eq!(levels.len(), report.levels);
        for (k, level) in levels.iter().enumerate() {
            assert_eq!(level.winner.len(), level.width * level.height);
            assert!(
                level.winner.iter().all(|&i| usize::from(i) < n),
                "level {k}"
            );
            // Every frame was blended, and weighs something.
            assert!(level.frame_share.iter().all(|&f| f > 0.0), "level {k}");
        }
        // The middle of frame k's band, in the reference's geometry
        // near enough: its winner there is k or a neighbor.
        let full = &levels[0];
        for k in 1..n - 1 {
            let x = ((k as f64 + 0.5) / n as f64 * width as f64) as usize;
            let mut wins = vec![0usize; n];
            for y in 40..height - 40 {
                wins[usize::from(full.winner[y * width + x])] += 1;
            }
            let best = (0..n).max_by_key(|&i| wins[i]).unwrap();
            assert!(
                best.abs_diff(k) <= 1,
                "{n} frames: frame {k}'s band won by {best}"
            );
            // And there it holds more than an even share.
            let share = (40..height - 40)
                .map(|y| full.share[y * width + x])
                .sum::<f32>()
                / (height - 80) as f32;
            assert!(
                share > 1.0 / n as f32,
                "{n} frames: frame {k}'s band holds {share}"
            );
        }
    }
}
