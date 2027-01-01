use super::*;
use greycard_core::raw::CfaColor;

/// Short of a whole tile, a load opens the NPU alone, the CPU not
/// after it, or WebGPU without the NPU, so neither runs the race;
/// with the room it leaves nothing unopened.
#[test]
fn a_load_short_of_the_card_opens_one_side_of_the_race() {
    use Provider::{Cpu, Npu, WebGpu};
    let given = [Npu, WebGpu, Cpu];
    assert_eq!(CardLoad::AsGiven.skips(&given), []);
    assert_eq!(CardLoad::Without.skips(&given), [WebGpu, Cpu]);
    assert_eq!(CardLoad::Small.skips(&given), [Npu]);
}

/// The nine pairs at `from_store`, the load every caller passes: any tier asked
/// is refused while any tier is on the off-card record for this
/// card; with nothing there, the load goes on (to its own error
/// here: the store holds no files).
#[test]
fn every_tier_asked_is_refused_while_any_is_off_the_card() {
    use crate::registry::{DENOISE_BALANCED, DENOISE_BEST, DENOISE_FAST};
    let tiers = [&DENOISE_FAST, &DENOISE_BALANCED, &DENOISE_BEST];
    let _flag = runtime::flag_lock();
    runtime::set_test_here(Some(("Test GPU|Vulkan|1.2.3", "b")));
    for recorded in tiers {
        let root = std::env::temp_dir().join(format!(
            "greycard-denoise-off-{}-{}",
            recorded.id,
            std::process::id()
        ));
        greycard_core::testing::remove_dir_retry(&root);
        let store = Store::at(&root);
        // The real load, its own gate: the card named for this
        // thread, as a launch would name its own.
        let load = |asked: &Model| Denoiser::from_store(&store, asked, &[Provider::Cpu]);
        for asked in tiers {
            assert!(
                matches!(load(asked), Err(Error::Missing(_))),
                "nothing on record"
            );
        }
        runtime::Held::new().put_off(&[runtime::OnCard::new(
            &root,
            recorded.id,
            recorded.files[0].sha256,
            "Test GPU|Vulkan|1.2.3",
            "b",
        )]);
        for asked in tiers {
            assert!(
                matches!(load(asked), Err(Error::OffCard)),
                "{} asked, {} on record",
                asked.id,
                recorded.id
            );
        }
        runtime::forget_off_card(&root, &[]);
        greycard_core::testing::remove_dir_retry(&root);
    }
    runtime::set_test_here(None);
}

/// A model file named by path is refused as a tier is while any
/// tier is on the record for this card; with nothing there, or no
/// store, the load goes on (to its own error here: no such file).
#[test]
fn a_model_named_by_path_is_refused_while_a_tier_is_off_the_card() {
    use crate::registry::DENOISE_FAST;
    let _flag = runtime::flag_lock();
    runtime::set_test_here(Some(("Test GPU|Vulkan|1.2.3", "b")));
    let root =
        std::env::temp_dir().join(format!("greycard-denoise-off-path-{}", std::process::id()));
    greycard_core::testing::remove_dir_retry(&root);
    let store = Store::at(&root);
    let file = root.join("not-there.onnx");
    let load = |store| Denoiser::from_path(store, &file, &[Provider::Cpu]);
    let not_refused = |r: Result<Denoiser>| r.is_err_and(|e| !matches!(e, Error::OffCard));
    assert!(not_refused(load(Some(&store))), "nothing on record");
    runtime::Held::new().put_off(&[runtime::OnCard::new(
        &root,
        DENOISE_FAST.id,
        DENOISE_FAST.files[0].sha256,
        "Test GPU|Vulkan|1.2.3",
        "b",
    )]);
    assert!(matches!(load(Some(&store)), Err(Error::OffCard)));
    assert!(not_refused(load(None)), "no store, no record");
    runtime::forget_off_card(&root, &[]);
    assert!(not_refused(load(Some(&store))), "after Try again");
    greycard_core::testing::remove_dir_retry(&root);
    runtime::set_test_here(None);
}

#[test]
fn the_default_tiling_gives_the_fixed_side() {
    assert_eq!(Tiling::default().packed_side(), FIXED_SIDE);
    assert_eq!(FIXED_SIDE, 608);
    let small = Tiling {
        tile: 512,
        ..Default::default()
    };
    assert_eq!(small.packed_side(), 352);
    // An odd tile is cut even, as `run` cuts it.
    let odd = Tiling {
        tile: 513,
        margin: 7,
    };
    assert_eq!(odd.packed_side(), (512 + 12) / 2);
}

const GIB: u64 = 1 << 30;

use runtime::AdapterKind::{AppleSilicon, Card, Integrated};

fn webgpu(adapter: Option<runtime::AdapterKind>, card: Option<u64>, machine: Option<u64>) -> usize {
    choose_tile(Provider::WebGpu, adapter, Tier::Best, card, machine, None).0
}

#[test]
fn a_discrete_card_under_six_gib_gets_the_small_tile() {
    let d = Some(Card);
    assert_eq!(webgpu(d, Some(4 * GIB), None), SMALL_TILE);
    assert_eq!(webgpu(d, Some(CARD_FROM - 1), None), SMALL_TILE);
    assert_eq!(webgpu(d, Some(CARD_FROM), None), DEFAULT_TILE);
    assert_eq!(webgpu(d, Some(6 * GIB), None), DEFAULT_TILE);
    assert_eq!(webgpu(d, Some(16 * GIB), Some(8 * GIB)), DEFAULT_TILE);
    // A card's memory not known keeps the tile it always had, and
    // so does an adapter of no known type.
    assert_eq!(webgpu(d, None, Some(8 * GIB)), DEFAULT_TILE);
    assert_eq!(webgpu(None, None, None), DEFAULT_TILE);
    assert_eq!(webgpu(None, Some(4 * GIB), None), SMALL_TILE);
    let (_, why) = choose_tile(Provider::WebGpu, d, Tier::Best, Some(4 * GIB), None, None);
    assert_eq!(why, "the card's 4.0 GiB");
    let (_, why) = choose_tile(Provider::WebGpu, d, Tier::Best, None, None, None);
    assert_eq!(why, "the card's memory not known");
}

#[test]
fn unified_memory_under_sixteen_gb_gets_the_small_tile() {
    let u = Some(AppleSilicon);
    // The machine's memory decides, not the share the driver sets
    // aside for the integrated GPU.
    assert_eq!(webgpu(u, Some(GIB), Some(8 * GIB)), SMALL_TILE);
    assert_eq!(webgpu(u, None, Some(UNIFIED_FROM - 1)), SMALL_TILE);
    assert_eq!(webgpu(u, None, Some(UNIFIED_FROM)), DEFAULT_TILE);
    assert_eq!(webgpu(u, Some(GIB), Some(16 * GIB)), DEFAULT_TILE);
    assert_eq!(webgpu(u, Some(GIB), None), DEFAULT_TILE);
    let (_, why) = choose_tile(Provider::WebGpu, u, Tier::Best, None, Some(16 * GIB), None);
    assert_eq!(why, "16 GiB unified");
}

/// An integrated GPU that is not Apple silicon runs each tier no
/// larger than its watchdog's tile, whatever the machine's memory;
/// a card and Apple silicon keep the memory's choice at every tier.
#[test]
fn an_integrated_gpu_gets_each_tiers_watchdog_tile() {
    let tile = |adapter, tier, card, machine| {
        choose_tile(Provider::WebGpu, adapter, tier, card, machine, None).0
    };
    let i = Some(Integrated);
    for machine in [Some(32 * GIB), Some(UNIFIED_FROM), None] {
        assert_eq!(tile(i, Tier::Fast, Some(GIB), machine), 512);
        assert_eq!(tile(i, Tier::Balanced, Some(GIB), machine), 512);
        assert_eq!(tile(i, Tier::Best, Some(GIB), machine), 384);
    }
    // Short of memory too: the smaller of the two.
    assert_eq!(tile(i, Tier::Fast, None, Some(8 * GIB)), SMALL_TILE);
    assert_eq!(tile(i, Tier::Best, None, Some(8 * GIB)), 384);
    for tier in [Tier::Fast, Tier::Balanced, Tier::Best] {
        assert_eq!(tile(Some(Card), tier, Some(16 * GIB), None), DEFAULT_TILE);
        assert_eq!(tile(Some(Card), tier, Some(4 * GIB), None), SMALL_TILE);
        assert_eq!(
            tile(Some(AppleSilicon), tier, None, Some(16 * GIB)),
            DEFAULT_TILE
        );
        assert_eq!(
            tile(Some(AppleSilicon), tier, None, Some(8 * GIB)),
            SMALL_TILE
        );
        assert_eq!(tile(None, tier, None, None), DEFAULT_TILE);
        // Only WebGPU's tile is chosen, on an integrated GPU too.
        assert_eq!(
            choose_tile(Provider::Cpu, i, tier, None, Some(32 * GIB), None).0,
            DEFAULT_TILE
        );
    }
    let (_, why) = choose_tile(
        Provider::WebGpu,
        i,
        Tier::Balanced,
        None,
        Some(26 * GIB),
        None,
    );
    assert_eq!(why, "26 GiB unified, integrated: the balanced tier's tile");
    // The variable still wins.
    let (tile, why) = choose_tile(
        Provider::WebGpu,
        i,
        Tier::Best,
        None,
        Some(26 * GIB),
        Some("1024"),
    );
    assert_eq!((tile, why.as_str()), (1024, "GREYCARD_DENOISE_TILE=1024"));
    let (tile, why) = choose_tile(Provider::WebGpu, i, Tier::Best, None, None, Some("x"));
    assert_eq!(tile, 384);
    assert!(why.ends_with("GREYCARD_DENOISE_TILE=x not a tile"), "{why}");
}

/// The registry's tiers, Bayer and X-Trans, are read as their tier;
/// anything else as the costliest.
#[test]
fn a_model_is_read_as_its_tier() {
    use crate::registry as r;
    assert_eq!(Tier::of(&r::DENOISE_FAST), Tier::Fast);
    assert_eq!(Tier::of(&r::DENOISE_BALANCED), Tier::Balanced);
    assert_eq!(Tier::of(&r::DENOISE_BEST), Tier::Best);
    assert_eq!(Tier::of(&r::DENOISE_XTRANS_FAST), Tier::Fast);
    assert_eq!(Tier::of(&r::DENOISE_XTRANS_BALANCED), Tier::Balanced);
    assert_eq!(Tier::of(&r::DENOISE_XTRANS_BEST), Tier::Best);
    assert_eq!(Tier::of(&r::DEPTH), Tier::Best);
}

#[test]
fn only_webgpu_has_its_tile_chosen() {
    for p in [Provider::Cpu, Provider::Cuda, Provider::CoreMl] {
        assert_eq!(
            choose_tile(
                p,
                Some(Card),
                Tier::Best,
                Some(2 * GIB),
                Some(4 * GIB),
                None
            )
            .0,
            DEFAULT_TILE,
            "{p:?}"
        );
    }
    // The NPU's session is compiled for its tile alone.
    let npu = choose_tile(Provider::Npu, None, Tier::Best, None, Some(4 * GIB), None);
    assert_eq!(npu.0, NPU_TILE);
}

#[test]
fn the_environment_overrides_the_choice_but_not_core_ml() {
    let env = |p, v| choose_tile(p, Some(Card), Tier::Best, Some(4 * GIB), None, Some(v));
    assert_eq!(
        env(Provider::WebGpu, "1024"),
        (1024, "GREYCARD_DENOISE_TILE=1024".to_string())
    );
    assert_eq!(env(Provider::Cpu, "768").0, 768);
    assert_eq!(env(Provider::Cuda, "768").0, 768);
    assert_eq!(env(Provider::WebGpu, " 512 ").0, 512);
    assert_eq!(env(Provider::CoreMl, "512").0, DEFAULT_TILE);
    assert_eq!(env(Provider::Npu, "1024").0, NPU_TILE);
    // What is not a tile is said and passed over.
    for v in ["", "0", "big", "-512"] {
        let (tile, why) = env(Provider::WebGpu, v);
        assert_eq!(tile, SMALL_TILE, "{v:?}");
        assert!(why.ends_with("not a tile"), "{why}");
    }
}

#[test]
fn core_ml_takes_the_fp16_file_unless_refused_or_failed() {
    let file = crate::registry::core_ml_file(&crate::registry::DENOISE_BEST).unwrap();
    let path = PathBuf::from("/store/best/denoise-v20-fp16.onnx");
    let both = format!("own+{}", file.sha256);
    let plan = |fp16: Option<(&crate::registry::File, PathBuf)>, offered, failed: bool| {
        let mut asked = None;
        let out = core_ml_plan("own", fp16, offered, |h| {
            asked = Some(h.to_string());
            failed
        });
        (out, asked)
    };
    // Here, offered, never failed: the fp16 file, under both hashes,
    // the record asked under both.
    assert_eq!(
        plan(Some((file, path.clone())), true, false),
        ((Some(path.clone()), both.clone()), Some(both.clone()))
    );
    // Failed on record: the tier's own file, under its own hash.
    assert_eq!(
        plan(Some((file, path.clone())), true, true),
        ((None, "own".into()), Some(both))
    );
    // Not offered (no Core ML, or the variable set), or not here:
    // the tier's own, and the record not asked.
    assert_eq!(
        plan(Some((file, path)), false, false),
        ((None, "own".into()), None)
    );
    assert_eq!(plan(None, true, false), ((None, "own".into()), None));
}

#[test]
fn the_fp32_variable_is_on_unless_empty_or_zero() {
    assert!(!fp32_wanted(None));
    assert!(!fp32_wanted(Some("")));
    assert!(!fp32_wanted(Some("0")));
    assert!(fp32_wanted(Some("1")));
    assert!(fp32_wanted(Some("yes")));
}

/// Why an fp16 answer is refused, if it is: by either verdict.
fn implausible(packed: &[f32], rgb: &[f32], side: usize, margin: usize) -> Option<String> {
    assess(packed, rgb, side, margin).refuses(rgb, side, margin, true)
}

/// [`implausible`] for any layout.
fn implausible_by(
    rgb: &[f32],
    side: usize,
    margin: usize,
    input_at: impl Fn(usize, usize) -> (f32, usize) + Copy,
) -> Option<String> {
    assess_by(rgb, side, margin, ranges_by(side, input_at), input_at)
        .refuses(rgb, side, margin, true)
}

#[test]
fn mirror_keeps_the_phase() {
    let m = Mirror {
        width: 6,
        height: 5,
    };
    assert_eq!(m.x(-1), 1);
    assert_eq!(m.x(-3), 3);
    assert_eq!(m.x(6), 4);
    assert_eq!(m.x(7), 3);
    assert_eq!(m.y(5), 3);
    for i in -8..12 {
        assert_eq!(m.x(i) % 2, i.rem_euclid(2) as usize, "{i}");
    }
}

/// At every phase, along both axes, on frames from the pattern's
/// own size up, a sample mirrored in reads the color the pattern
/// has where it was asked for, and one inside reads itself.
#[test]
fn the_xtrans_mirror_keeps_the_phase() {
    let canonical = CfaPattern::xtrans();
    for dy in 0..6 {
        for dx in 0..6 {
            let pattern = canonical.shifted(dx, dy);
            let (ox, oy) = xtrans_offset(&pattern).expect("a shift of X-Trans");
            assert_eq!(pattern.shifted(ox, oy), canonical);
            for (w, h) in [(6, 6), (7, 9), (13, 8), (41, 37)] {
                let (mx, my) = (XMirror::new(w, ox), XMirror::new(h, oy));
                for y in -100..h as isize + 100 {
                    for x in -100..w as isize + 100 {
                        let (sx, sy) = (mx.at(x), my.at(y));
                        assert!(sx < w && sy < h);
                        if (0..w as isize).contains(&x) && (0..h as isize).contains(&y) {
                            assert_eq!((sx, sy), (x as usize, y as usize));
                        }
                        // The color the pattern has at (x, y), had
                        // the frame gone on.
                        let want =
                            pattern.color_at(y.rem_euclid(6) as usize, x.rem_euclid(6) as usize);
                        assert_eq!(
                            pattern.color_at(sy, sx),
                            want,
                            "shift ({dx}, {dy}), {w}x{h}, ({x}, {y})"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(xtrans_offset(&CfaPattern::rggb()), None);
}

#[test]
fn xtrans_tiles_are_whole_steps_at_the_phase() {
    assert_eq!(Tiling::default().xtrans(), (1008, 96));
    assert_eq!(Tiling::default().input_side(Takes::XTrans), 1200);
    assert_eq!(Tiling::default().input_side(Takes::Bayer), FIXED_SIDE);
    let small = Tiling {
        tile: SMALL_TILE,
        ..Default::default()
    };
    assert_eq!(small.input_side(Takes::XTrans), 720);
    for tile in [1, 24, 25, 100, 256, 384, 512, 777, 1024, 1536] {
        for margin in [0, 2, 7, 24, 25, 96] {
            let (t, m) = Tiling { tile, margin }.xtrans();
            assert!(t >= XTRANS_STEP && t % XTRANS_STEP == 0, "{tile}");
            assert!(m >= margin && (t + 2 * m) % XTRANS_STEP == 0, "{margin}");
        }
    }
}

/// A frame's tiles are made smaller where they then hold less, never
/// larger, never under half, and always of whole steps.
#[test]
fn tiles_are_fitted_to_the_frame() {
    let fit = |takes, w, h| Tiling::default().fitted(takes, w, h);
    assert_eq!(fit(Takes::XTrans, 7728, 5152).tile, 864);
    // As many tiles at 1008, and under 3 percent less in them.
    assert_eq!(fit(Takes::Bayer, 6048, 4032).tile, 1024);
    assert_eq!(fit(Takes::Bayer, 7008, 4672).tile, 1024);
    // Seven by five tiles still, a fifth less in them.
    assert_eq!(fit(Takes::Bayer, 6240, 4160).tile, 896);
    // Whole tiles already.
    assert_eq!(fit(Takes::XTrans, 4032, 3024).tile, 1008);
    for takes in [Takes::Bayer, Takes::XTrans] {
        for tile in [1, 32, 100, 384, 512, 1024, 1536] {
            let tiling = Tiling {
                tile,
                ..Default::default()
            };
            let cut = |t: Tiling| match takes {
                Takes::Bayer => t.even(),
                Takes::XTrans => t.xtrans(),
            };
            let (whole, margin) = cut(tiling);
            for (w, h) in [(6, 6), (200, 3000), (6048, 4032), (11662, 8746)] {
                let fitted = tiling.fitted(takes, w, h);
                let (t, m) = cut(fitted);
                assert_eq!((t, m), (fitted.tile, margin), "cut as chosen");
                assert!(t <= whole && 2 * t >= whole, "{t} of {whole}");
                assert_eq!((whole - t) % 16, 0);
                let work = |t: usize| w.div_ceil(t) * h.div_ceil(t) * (t + 2 * m) * (t + 2 * m);
                assert!(work(t) <= work(whole));
            }
        }
    }
}

/// The check reads each core sample against its own color's channel
/// of the answer, on X-Trans's layout as on Bayer's, and every
/// channel of the answer for what cannot be a value.
#[test]
fn a_plausible_xtrans_tile_passes_and_garbage_does_not() {
    let (side, margin) = (48, 6);
    let colors = canonical_colors();
    let input = |_: usize, _: usize| 3.0f32;
    let at = |xx: usize, yy: usize| (input(xx, yy), colors[yy % 6][xx % 6]);
    let rgb = vec![3.5f32; 3 * side * side];
    assert!(implausible_by(&rgb, side, margin, at).is_none());
    let rgb = vec![3.0 + 2.0 * PLAUSIBLE; 3 * side * side];
    assert!(implausible_by(&rgb, side, margin, at).is_some());
    // A NaN in the plane of the sample's own color: (7, 6) is blue
    // in the canonical pattern.
    assert_eq!(colors[6 % 6][7 % 6], 2);
    let mut rgb = vec![3.5f32; 3 * side * side];
    rgb[2 * side * side + 6 * side + 7] = f32::NAN;
    assert!(implausible_by(&rgb, side, margin, at).is_some());
    // And in another plane there, which is written to the picture
    // as much as the blue one is.
    let mut rgb = vec![3.5f32; 3 * side * side];
    rgb[6 * side + 7] = f32::NAN;
    assert!(implausible_by(&rgb, side, margin, at).is_some());
    // A run of large values in a plane no core sample is read
    // against.
    let mut rgb = vec![3.5f32; 3 * side * side];
    for xx in 10..30 {
        rgb[20 * side + xx] = 100.0;
    }
    let why = implausible_by(&rgb, side, margin, at).expect("refused");
    assert!(why.contains("out of range"), "{why}");
}

#[test]
fn a_plausible_tile_passes_and_garbage_does_not() {
    let side = 8;
    let half = side / 2;
    let packed = vec![3.0f32; 4 * half * half];
    // Every output within a unit of the input: a denoiser's answer.
    let rgb = vec![3.5f32; 3 * side * side];
    assert!(implausible(&packed, &rgb, side, 2).is_none());
    // Far away everywhere: an allocation that failed silently.
    let rgb = vec![3.0f32 + 2.0 * PLAUSIBLE; 3 * side * side];
    assert!(implausible(&packed, &rgb, side, 2).is_some());
    // One NaN in the core is enough: (3, 3) is a blue position, so
    // the blue plane is the one read there.
    let mut rgb = vec![3.5f32; 3 * side * side];
    rgb[2 * side * side + 3 * side + 3] = f32::NAN;
    assert!(implausible(&packed, &rgb, side, 2).is_some());
    // A NaN in the margin is not the core's business.
    let mut rgb = vec![3.5f32; 3 * side * side];
    rgb[0] = f32::NAN;
    assert!(implausible(&packed, &rgb, side, 2).is_none());
}

#[test]
fn rggb_offset_finds_each_phase() {
    let rggb = CfaPattern::rggb();
    assert_eq!(rggb_offset(&rggb), Some((0, 0)));
    assert_eq!(rggb_offset(&rggb.shifted(1, 0)), Some((1, 0)));
    assert_eq!(rggb_offset(&rggb.shifted(0, 1)), Some((0, 1)));
    assert_eq!(rggb_offset(&rggb.shifted(1, 1)), Some((1, 1)));
    let cmy = CfaPattern::new(2, 2, vec![CfaColor::Other(1); 4]).unwrap();
    assert_eq!(rggb_offset(&cmy), None);
}

/// A seeded source of unit Gaussian noise, the same every run.
struct Noise(u64);

impl Noise {
    fn uniform(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }

    fn gauss(&mut self) -> f32 {
        let (u, v) = (self.uniform(), self.uniform());
        (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
    }
}

/// The production tile's side, the default tile and margin.
const SIDE: usize = DEFAULT_TILE + 2 * DEFAULT_MARGIN;

/// The color of a sample of an RGGB tile.
fn bayer_color(xx: usize, yy: usize) -> usize {
    match (yy & 1, xx & 1) {
        (0, 0) => 0,
        (1, 1) => 2,
        _ => 1,
    }
}

/// A tile's packed input from the stabilized value `noisy` gives at
/// each sample, by its place and color.
fn pack(side: usize, mut noisy: impl FnMut(usize, usize, usize) -> f32) -> Vec<f32> {
    let half = side / 2;
    let mut packed = vec![0.0f32; 4 * half * half];
    for yy in 0..side {
        for xx in 0..side {
            let plane = match (yy & 1, xx & 1) {
                (0, 0) => 0,
                (0, _) => 1,
                (_, 0) => 2,
                _ => 3,
            };
            packed[plane * half * half + (yy / 2) * half + xx / 2] =
                noisy(xx, yy, bayer_color(xx, yy));
        }
    }
    packed
}

/// A right answer: `clean` at every sample, every channel.
fn answer(side: usize, clean: impl Fn(usize, usize, usize) -> f32) -> Vec<f32> {
    let mut rgb = vec![0.0f32; 3 * side * side];
    for c in 0..3 {
        for yy in 0..side {
            for xx in 0..side {
                rgb[c * side * side + yy * side + xx] = clean(xx, yy, c);
            }
        }
    }
    rgb
}

/// A tile with one run of 40 large finite values is refused, though
/// its answer's mean distance from the input passes: the run is a
/// few dozen samples in a production tile's million.
#[test]
fn a_run_of_large_values_is_refused_though_the_mean_passes() {
    let mut noise = Noise(7);
    let clean = |xx: usize, yy: usize, c: usize| 40.0 + 10.0 * c as f32 + (xx + yy) as f32 / 200.0;
    let packed = pack(SIDE, |xx, yy, c| {
        (clean(xx, yy, c) + noise.gauss()).max(0.0)
    });
    let mut rgb = answer(SIDE, clean);
    assert!(implausible(&packed, &rgb, SIDE, DEFAULT_MARGIN).is_none());
    let row = DEFAULT_MARGIN + 500;
    for xx in 600..640 {
        rgb[SIDE * SIDE + row * SIDE + xx] = 5000.0;
    }
    // The mean the check always read, by the same rule.
    let core = DEFAULT_MARGIN..SIDE - DEFAULT_MARGIN;
    let half = SIDE / 2;
    let (mut sum, mut n) = (0.0f64, 0usize);
    for yy in core.clone() {
        for xx in core.clone() {
            let c = bayer_color(xx, yy);
            let plane = match (yy & 1, xx & 1) {
                (0, 0) => 0,
                (0, _) => 1,
                (_, 0) => 2,
                _ => 3,
            };
            let input = packed[plane * half * half + (yy / 2) * half + xx / 2];
            sum += (rgb[c * SIDE * SIDE + yy * SIDE + xx] - input).abs() as f64;
            n += 1;
        }
    }
    assert!(sum / (n as f64) < PLAUSIBLE as f64, "the mean passes");
    let why = implausible(&packed, &rgb, SIDE, DEFAULT_MARGIN).expect("refused");
    assert!(
        why.starts_with("40 of 3145728 values out of range"),
        "{why}"
    );
    // At fp32 only the old check decides, and it passes the tile;
    // what the strict tests found is still there for the log.
    let assessment = assess(&packed, &rgb, SIDE, DEFAULT_MARGIN);
    assert_eq!(assessment.refuses(&rgb, SIDE, DEFAULT_MARGIN, false), None);
    assert!(assessment.over[1] > 1.0 && assessment.over[0] == 0.0);
}

/// A run of values inside the tile's range but far from their input
/// (black in a bright part of the frame) is refused by its length;
/// so is a share of far samples scattered, though the mean passes.
#[test]
fn far_runs_and_far_shares_are_refused() {
    let side = 256;
    let margin = 32;
    // Dark at the left, bright at the right.
    let clean = |xx: usize, _: usize, _: usize| if xx < 128 { 2.0 } else { 60.0 };
    let packed = pack(side, clean);
    let mut rgb = answer(side, clean);
    assert!(implausible(&packed, &rgb, side, margin).is_none());
    for xx in 150..150 + FAR_RUN {
        for c in 0..3 {
            rgb[c * side * side + 100 * side + xx] = 0.0;
        }
    }
    let why = implausible(&packed, &rgb, side, margin).expect("refused");
    assert!(why.contains("in a row"), "{why}");
    // One short of the run passes.
    let mut rgb = answer(side, clean);
    for xx in 150..150 + FAR_RUN - 1 {
        for c in 0..3 {
            rgb[c * side * side + 100 * side + xx] = 0.0;
        }
    }
    assert!(implausible(&packed, &rgb, side, margin).is_none());
    // Every 40th column of the bright side black: three of the
    // core's 192 columns, 1.6 percent of its samples, never two in a
    // row.
    let mut rgb = answer(side, clean);
    for yy in margin..side - margin {
        for xx in (130..side - margin).step_by(40) {
            for c in 0..3 {
                rgb[c * side * side + yy * side + xx] = 0.0;
            }
        }
    }
    let why = implausible(&packed, &rgb, side, margin).expect("refused");
    assert!(why.contains("samples far from"), "{why}");
}

/// Right answers at the extremes pass, on a production tile: a
/// noisy high-ISO tile with edges (and the ringing a demosaic puts
/// at them), single-sample points, and hot photosites removed; a
/// clipped highlight, with a channel rebuilt a little past its
/// clip; a specular point seen at one site, rebuilt white; a
/// saturated red light; and a black frame, noisy and silent,
/// answered a little above and a little below zero.
#[test]
fn right_answers_at_the_extremes_pass() {
    let m = DEFAULT_MARGIN;
    // High ISO: in the stabilized space the signal spans only some
    // tens of noise units. Edges every 128 samples from 5 to 30,
    // texture under the noise, a point every 97 samples.
    let clean = |xx: usize, yy: usize, c: usize| {
        let step = if (xx / 128 + yy / 128).is_multiple_of(2) {
            5.0
        } else {
            30.0
        };
        let point = if xx % 97 == 3 && yy % 97 == 5 {
            15.0
        } else {
            0.0
        };
        step + c as f32 * 2.0 + 1.5 * (xx as f32 / 3.0).sin() + point
    };
    let mut noise = Noise(11);
    let mut hot = Noise(12);
    let packed = pack(SIDE, |xx, yy, c| {
        let n = noise.gauss();
        // One photosite in two thousand hot.
        let h = if hot.uniform() < 5e-4 { 40.0 } else { 0.0 };
        (clean(xx, yy, c) + n + h).max(0.0)
    });
    let mut residual = Noise(13);
    let ringing = |xx: usize, yy: usize, c: usize| {
        let edge =
            xx.is_multiple_of(128) || xx % 128 == 127 || yy.is_multiple_of(128) || yy % 128 == 127;
        // Overshoot of 5 percent of the 25-unit step, outward.
        let v = clean(xx, yy, c);
        match (edge, v > 17.0) {
            (true, true) => v + 1.25,
            (true, false) => v - 1.25,
            _ => v,
        }
    };
    let mut rgb = answer(SIDE, ringing);
    for v in &mut rgb {
        *v += 0.3 * residual.gauss();
    }
    assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "high ISO");

    // A clipped highlight: the left half past every channel's clip,
    // which the white balance puts at 150, 300, and 200, noiseless
    // there; the answer meets the clip, red rebuilt 5 percent past.
    let clip = [150.0f32, 300.0, 200.0];
    let clean = |xx: usize, yy: usize, c: usize| {
        if xx < SIDE / 2 {
            400.0
        } else {
            clip[c] * 0.4 + (yy % 50) as f32
        }
    };
    let mut noise = Noise(21);
    let packed = pack(SIDE, |xx, yy, c| {
        let v = clean(xx, yy, c);
        if v >= clip[c] {
            clip[c]
        } else {
            (v + noise.gauss()).max(0.0)
        }
    });
    let rgb = answer(SIDE, |xx, yy, c| {
        let v = clean(xx, yy, c).min(clip[c]);
        if c == 0 && xx < SIDE / 2 { v * 1.05 } else { v }
    });
    assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "clipped");

    // A specular point in a dark tile, caught at one red site, which
    // the network rebuilds as a white point over its neighbors: its
    // green and blue are past every green and blue sample.
    let mut noise = Noise(41);
    let (px, py) = (600, 500);
    let packed = pack(SIDE, |xx, yy, _| {
        if (xx, yy) == (px, py) {
            200.0
        } else {
            (5.0 + noise.gauss()).max(0.0)
        }
    });
    let near = |xx: usize, yy: usize| xx.abs_diff(px) <= 1 && yy.abs_diff(py) <= 1;
    let rgb = answer(SIDE, |xx, yy, _| if near(xx, yy) { 200.0 } else { 5.0 });
    assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "specular");

    // A saturated red light: red bright, green and blue dark, the
    // red rebuilt at its edge a share of the step past its samples.
    let mut noise = Noise(51);
    let lit = |xx: usize| xx >= SIDE / 2;
    let clean = |xx: usize, c: usize| match (lit(xx), c) {
        (true, 0) => 250.0,
        (true, _) => 12.0,
        (false, _) => 8.0,
    };
    let packed = pack(SIDE, |xx, _, c| (clean(xx, c) + noise.gauss()).max(0.0));
    let rgb = answer(SIDE, |xx, _, c| {
        let v = clean(xx, c);
        if c == 0 && xx == SIDE / 2 {
            v * 1.05
        } else {
            v
        }
    });
    assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "red light");

    // A black frame: the input cut at zero before the transform.
    let mut noise = Noise(31);
    let packed = pack(SIDE, |_, _, _| noise.gauss().max(0.0));
    for lift in [0.4f32, -0.3] {
        let rgb = answer(SIDE, |_, _, _| lift);
        assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "black {lift}");
    }
    // And silent: every sample zero.
    let packed = pack(SIDE, |_, _, _| 0.0);
    let rgb = answer(SIDE, |_, _, _| 0.2);
    assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "silent");
}

/// A bright tile with garbage shaped to slip between the row run and
/// the share: a strip 16 wide and 600 tall (0.9 percent of the core,
/// runs of 16 along its rows), a 48 by 48 block, and a checkered
/// block of 64 (half its samples far, none two in a row): each is
/// black, in range, and refused.
#[test]
fn strips_blocks_and_checkers_are_refused() {
    let m = DEFAULT_MARGIN;
    let mut noise = Noise(61);
    // Dark at the left, so black is in range anywhere.
    let clean = |xx: usize, _: usize, _: usize| {
        if xx < 300 {
            2.0
        } else {
            60.0 + (xx % 200) as f32 / 10.0
        }
    };
    let packed = pack(SIDE, |xx, yy, c| clean(xx, yy, c) + noise.gauss());
    let right = answer(SIDE, clean);
    assert_eq!(implausible(&packed, &right, SIDE, m), None);
    let spoiled = |black: &dyn Fn(usize, usize) -> bool| {
        let mut rgb = right.clone();
        for yy in m..SIDE - m {
            for xx in m..SIDE - m {
                if black(xx, yy) {
                    for c in 0..3 {
                        rgb[c * SIDE * SIDE + yy * SIDE + xx] = 0.0;
                    }
                }
            }
        }
        implausible(&packed, &rgb, SIDE, m)
    };
    let strip = |xx: usize, yy: usize| (500..516).contains(&xx) && (300..900).contains(&yy);
    let why = spoiled(&strip).expect("the strip is refused");
    assert!(why.contains("in a column"), "{why}");
    let block = |xx: usize, yy: usize| (401..449).contains(&xx) && (603..651).contains(&yy);
    assert!(spoiled(&block).is_some(), "the block is refused");
    let checkers = |xx: usize, yy: usize| {
        (400..464).contains(&xx) && (600..664).contains(&yy) && (xx + yy).is_multiple_of(2)
    };
    let why = spoiled(&checkers).expect("the checkers are refused");
    assert!(why.contains("percent of the 32x32"), "{why}");
    // Each one alone: the strip is under the share and the block
    // test (its windows half far at most), the checkers under every
    // run.
    let a = assess(
        &packed,
        &{
            let mut rgb = right.clone();
            for yy in 300..900 {
                for xx in 500..516 {
                    for c in 0..3 {
                        rgb[c * SIDE * SIDE + (yy + m) * SIDE + xx + m] = 0.0;
                    }
                }
            }
            rgb
        },
        SIDE,
        m,
    );
    assert!(a.far_all < 1.0 && a.run < 1.0 && a.column >= 1.0, "{a:?}");
}

/// A tile clipped all the way across, its span only the gaps
/// between its channels' clips, each channel rebuilt past the clips
/// by the 33 units measured on real answers where it was not
/// sampled (where it was, the answer keeps the clip, as real answers
/// do: none was far from its input): not refused, so one blown sky
/// does not turn fp16 off. It sits at 0.55 of the range's limit,
/// [`SPAN_FLOOR`]'s doing; with the span alone it was 3.5. White in a
/// flat mid-grey tile is still refused.
#[test]
fn a_tile_clipped_across_passes_and_white_in_grey_does_not() {
    let m = DEFAULT_MARGIN;
    let clip = [195.0f32, 205.0, 200.0];
    let packed = pack(SIDE, |_, _, c| clip[c]);
    let rgb = answer(SIDE, |xx, yy, c| {
        if bayer_color(xx, yy) == c {
            clip[c]
        } else {
            clip[c] + 33.0
        }
    });
    let a = assess(&packed, &rgb, SIDE, m);
    assert_eq!(a.refuses(&rgb, SIDE, m, true), None, "{a:?}");
    assert!(a.over.iter().all(|&o| o < 0.6), "{:?}", a.over);
    // Pure white is 2 / sqrt(a) stabilized: 141 for a = 2e-4, 1.4
    // times a grey of 100.
    let mut noise = Noise(71);
    let packed = pack(SIDE, |_, _, _| 100.0 + noise.gauss());
    let mut rgb = answer(SIDE, |_, _, _| 100.0);
    for xx in 600..640 {
        rgb[500 * SIDE + xx] = 141.0;
    }
    let why = implausible(&packed, &rgb, SIDE, m).expect("refused");
    assert!(why.contains("out of range"), "{why}");
}

/// A stand-in for a session: its fp32 answer a nearest-neighbor
/// demosaic of the input, its fp16 one that a hundredth up, with a
/// run of large values where `bad` says for the fp16 answer of that
/// count; `bad32` spoils every fp32 answer too.
struct Fake {
    fp16: bool,
    bad: fn(usize) -> bool,
    bad32: bool,
    /// Every fp32 answer has one value out of range, in a channel no
    /// sample there is read against: refused only by the strict
    /// tests.
    odd32: bool,
    /// Whether each answer asked was at fp32, in order.
    calls: Vec<bool>,
    /// How many times it was told fp16 is off.
    let_go: usize,
}

impl Fake {
    fn new(fp16: bool, bad: fn(usize) -> bool) -> Self {
        Self {
            fp16,
            bad,
            bad32: false,
            odd32: false,
            calls: Vec::new(),
            let_go: 0,
        }
    }
}

impl Answer for Fake {
    fn answer(&mut self, input: &[f32], shape: [usize; 4], fp32: bool) -> Result<Vec<f32>> {
        let fp16_count = self.calls.iter().filter(|f| !**f).count();
        self.calls.push(fp32);
        let half = shape[2];
        let side = 2 * half;
        let mut rgb = vec![0.0f32; 3 * side * side];
        for (c, plane) in [(0, 0), (1, 1), (2, 3)] {
            for yy in 0..side {
                for xx in 0..side {
                    rgb[c * side * side + yy * side + xx] =
                        input[plane * half * half + (yy / 2) * half + xx / 2];
                }
            }
        }
        let fp16 = self.fp16 && !fp32;
        if fp16 {
            rgb.iter_mut().for_each(|v| *v += 0.01);
        }
        if !fp16 && self.odd32 {
            // (9, 9) is a blue site, the frame's (1, 1) in the first
            // tile; the red plane is not read there.
            rgb[9 * side + 9] = 100.0;
        }
        if (fp16 && (self.bad)(fp16_count)) || (!fp16 && self.bad32) {
            for xx in 10..34 {
                rgb[side * side + 13 * side + xx] = 1e4;
            }
        }
        Ok(rgb)
    }

    fn on_fp16(&self) -> bool {
        self.fp16
    }

    fn fp16_turned_off(&mut self) -> Result<()> {
        self.let_go += 1;
        Ok(())
    }
}

/// A 64-sample square RGGB frame in four tiles of 32 with a margin
/// of 8, through `net`, the transform the identity.
fn run_fake(net: &mut Fake, off: &AtomicBool) -> Result<Vec<f32>> {
    let (w, h) = (64usize, 64usize);
    let mut noise = Noise(41);
    let samples: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            20.0 + 10.0 * (x / 7.0).sin() * (y / 5.0).cos() + 0.5 * noise.gauss()
        })
        .collect();
    let vst = [Vst::new(0.0, 1.0); 3];
    assert_eq!(vst[0].forward(3.0), 3.0);
    bayer_tiles(
        net,
        off,
        &samples,
        (w, h),
        (0, 0),
        &vst,
        (32, 8),
        &|| false,
        None,
    )
}

/// A tile refused at fp16 is run again at fp32 and that answer
/// used: the tile's samples are an all-fp32 run's, the others the
/// fp16 answer's, and the run goes on. Refused at fp32 too, the run
/// fails as it always did.
#[test]
fn a_tile_refused_at_fp16_is_run_again_at_fp32() {
    let off = AtomicBool::new(false);
    let mut fp32 = Fake::new(false, |_| false);
    let all32 = run_fake(&mut fp32, &off).expect("an fp32 run");
    assert_eq!(fp32.calls, [true; 4]);
    // The second tile, the core at (32..64, 0..32), spoiled at fp16.
    let mut fp16 = Fake::new(true, |n| n == 1);
    let mixed = run_fake(&mut fp16, &off).expect("the run goes on");
    assert_eq!(fp16.calls, [false, false, true, false, false]);
    assert!(!off.load(Ordering::Relaxed), "one refusal leaves fp16 on");
    for y in 0..64 {
        for x in 0..64 {
            for c in 0..3 {
                let i = (y * 64 + x) * 3 + c;
                if (32..64).contains(&x) && y < 32 {
                    assert_eq!(mixed[i], all32[i], "({x}, {y}) is the fp32 answer's");
                } else {
                    assert!((mixed[i] - all32[i] - 0.01).abs() < 1e-4, "({x}, {y})");
                }
            }
        }
    }
    let mut both = Fake::new(true, |n| n == 1);
    both.bad32 = true;
    assert!(matches!(
        run_fake(&mut both, &off),
        Err(Error::Implausible(_))
    ));
    assert_eq!(both.calls, [false, false, true]);
}

/// The strict tests decide only fp16 answers: an fp32 answer they
/// would refuse is used, as the first answer of an fp32 session and
/// as the answer to a tile run again.
#[test]
fn the_strict_tests_refuse_no_fp32_answer() {
    let off = AtomicBool::new(false);
    let mut fp32 = Fake::new(false, |_| false);
    fp32.odd32 = true;
    let all32 = run_fake(&mut fp32, &off).expect("the old check passes it");
    assert_eq!(all32[(64 + 1) * 3], 100.0);
    let mut rerun = Fake::new(true, |n| n == 0);
    rerun.odd32 = true;
    let rgb = run_fake(&mut rerun, &off).expect("the fp32 answer is used");
    assert_eq!(rerun.calls, [false, true, false, false, false]);
    assert_eq!(rgb[(64 + 1) * 3], 100.0);
}

/// [`FP16_REFUSALS`] tiles refused at fp16 in one run turn fp16 off:
/// the rest of that run, and every run after, asks fp32 only.
#[test]
fn refusals_turn_fp16_off() {
    assert_eq!(FP16_REFUSALS, 3);
    let off = AtomicBool::new(false);
    let mut fp32 = Fake::new(false, |_| false);
    let all32 = run_fake(&mut fp32, &off).expect("an fp32 run");
    let mut bad = Fake::new(true, |_| true);
    let rgb = run_fake(&mut bad, &off).expect("the run goes on");
    assert_eq!(bad.calls, [false, true, false, true, false, true, true]);
    assert!(off.load(Ordering::Relaxed));
    assert_eq!(bad.let_go, 1, "told once, at the third refusal");
    assert_eq!(rgb, all32);
    let mut later = Fake::new(true, |_| true);
    assert_eq!(run_fake(&mut later, &off).expect("fp32"), all32);
    assert_eq!(later.calls, [true; 4]);
}

/// A cache key made while fp16 runs says so, and one made with it
/// off does not, whatever was loaded.
#[test]
fn runs_say_fp16_only_on_its_file() {
    assert!(!Runs::new(false).fp16());
    // The process's own switch is never thrown in the tests.
    assert!(!fp16_off());
    assert!(Runs::new(true).fp16());
}

/// The NPU failing a tile is let go of: that tile and the rest are
/// answered on the providers after it, as they would answer them,
/// and any tile is taken from then on. The NPU is made to fail by a
/// tile its session was not compiled for, the check that keeps such
/// a tile off a fixed session taken away. Set `GREYCARD_MODELS` to
/// a store with the fast tier and Intel's provider, and run with
/// `--ignored` on Windows with an Intel NPU.
#[test]
#[ignore = "needs an Intel NPU, and GREYCARD_MODELS with the fast tier and Intel's provider"]
fn a_tile_the_npu_fails_is_answered_on_the_providers_after_it() {
    use crate::registry::DENOISE_FAST;
    let Some(root) = std::env::var_os("GREYCARD_MODELS") else {
        eprintln!("GREYCARD_MODELS is not set: nothing was run on the NPU");
        return;
    };
    if let Err(why) = runtime::status() {
        runtime::absent_in_test(why);
        return;
    }
    let store = Store::at(root);
    let Some(library) = crate::npu::offered(&store) else {
        eprintln!("no Intel NPU here, or its provider not in the store: nothing was run");
        return;
    };
    crate::npu::register(&library).unwrap();
    // Let go after the sessions below, a failure's too: a process
    // left with the provider registered aborts as it exits.
    let _unregister = Unregister;
    let path = store.path(&DENOISE_FAST, &DENOISE_FAST.files[0]);
    let compiled = Tiling {
        tile: NPU_TILE,
        ..Tiling::default()
    };
    let other = Tiling {
        tile: 384,
        ..Tiling::default()
    };
    let noise = NoiseModel {
        a: [0.002; 3],
        b: [1e-5; 3],
    };
    let (w, h) = (700, 500);
    let samples: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let ramp = 0.1 + 0.5 * x as f32 / w as f32 + 0.2 * y as f32 / h as f32;
            // A fixed scatter about the ramp, for noise.
            let jitter = ((i as u32).wrapping_mul(2_654_435_761) >> 8) as f32 / 16_777_216.0;
            ramp + 0.05 * (jitter - 0.5)
        })
        .collect();
    let pattern = CfaPattern::rggb();
    let mut net = Denoiser::load_tiled(&path, &[Provider::Npu, Provider::Cpu], compiled).unwrap();
    assert_eq!(net.provider(), Provider::Npu);
    assert!(net.fp16());
    net.fixed = None;
    let got = net.run(&samples, w, h, &pattern, &noise, other).unwrap();
    assert_eq!(net.provider(), Provider::Cpu, "let go of the NPU");
    assert!(!net.fp16());
    assert_eq!(net.fixed, None);
    let mut cpu = Denoiser::load(&path, &[Provider::Cpu]).unwrap();
    let want = cpu.run(&samples, w, h, &pattern, &noise, other).unwrap();
    let peak = want.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let most = got
        .iter()
        .zip(&want)
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(most <= 1e-5 * peak.max(1.0), "{most} of {peak}");
}

/// Lets Intel's provider go when dropped.
struct Unregister;

impl Drop for Unregister {
    fn drop(&mut self) {
        crate::npu::unregister();
    }
}
