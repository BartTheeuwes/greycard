//! The learned denoiser on an Intel NPU, through Intel's OpenVINO
//! provider: each tier's answer there held against the CPU's, and the
//! race against the GPU, with its record. Set `GREYCARD_MODELS` to a
//! store root that holds the tiers and the provider (`greycard models
//! --fetch npu`) and run with `--ignored` on Windows with an Intel NPU;
//! without them this says so and passes. One test at a time, the
//! provider registered from that store before each and let go of after
//! it: left registered, it aborts the process as it ends.
#![cfg(all(windows, target_arch = "x86_64"))]

use std::sync::{Mutex, MutexGuard};

use greycard_ai::denoise::{Denoiser, NPU_TILE, Tiling};
use greycard_ai::registry::{
    DENOISE_BALANCED, DENOISE_BEST, DENOISE_FAST, DENOISE_XTRANS_BALANCED, DENOISE_XTRANS_BEST,
    DENOISE_XTRANS_FAST,
};
use greycard_ai::runtime::Provider;
use greycard_ai::{Model, Store, npu};
use greycard_core::develop::noise::NoiseModel;
use greycard_core::raw::CfaPattern;

/// Shot and read noise of about a high ISO frame.
const NOISE: NoiseModel = NoiseModel {
    a: [0.002; 3],
    b: [1e-5; 3],
};

/// The NPU held by one test at a time, and let go of when it is done.
struct OnTheNpu(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Drop for OnTheNpu {
    fn drop(&mut self) {
        npu::unregister();
    }
}

/// The store `GREYCARD_MODELS` names, Intel's provider registered from
/// it, and the NPU held; or nothing where this machine cannot run the
/// test, said on stderr. Held before the sessions a test opens, so it is
/// let go of after them.
fn on_the_npu() -> Option<(Store, OnTheNpu)> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let Some(root) = std::env::var_os("GREYCARD_MODELS") else {
        eprintln!("GREYCARD_MODELS is not set: nothing was run on the NPU");
        return None;
    };
    if let Err(why) = greycard_ai::runtime::status() {
        greycard_ai::runtime::absent_in_test(why);
        return None;
    }
    if npu::found().is_none() || npu::off() {
        eprintln!(
            "no Intel NPU here, or {} is set: nothing was run on it",
            npu::OFF_VAR
        );
        return None;
    }
    let store = Store::at(root);
    let library = npu::offered(&store).unwrap_or_else(|| {
        panic!(
            "Intel's provider is not whole in {}: `greycard models --fetch npu`",
            store.root().display()
        )
    });
    let held = OnTheNpu(ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner()));
    npu::register(&library).expect("Intel's provider registers");
    Some((store, held))
}

/// A mosaic through `pattern` of a ramp with a bright square in it and a
/// grating beside that, under [`NOISE`] from a fixed seed.
fn mosaic(w: usize, h: usize, pattern: &CfaPattern) -> Vec<f32> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut unit = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    };
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut rgb = [0.05 + 0.3 * u, 0.1 + 0.25 * v, 0.3 - 0.2 * u];
            if (0.2..0.4).contains(&u) && (0.3..0.6).contains(&v) {
                rgb = [0.9, 0.8, 0.6];
            } else if u > 0.6 {
                rgb = rgb.map(|c| c + 0.05 * (x as f32 * 0.7).sin());
            }
            let c = rgb[pattern.color_at(y, x).rgb_index().expect("a color")];
            let normal = (-2.0 * unit().ln()).sqrt() * (std::f32::consts::TAU * unit()).cos();
            let sigma = (NOISE.a[0] * c + NOISE.b[0]).sqrt();
            out.push((c + sigma * normal).max(0.0));
        }
    }
    out
}

/// `tiers` on a frame through `pattern`, the NPU's answer held against
/// the CPU's at the NPU's tile: within a twentieth of the noise, rms, in
/// the noise's own units at the level each sample sits at, and no sample
/// a tenth of the noise off. Every tile is the NPU's own answer: the
/// strict checks that would send one to the CPU are only measured
/// ([`Denoiser::measure`]), and none is broken.
fn on_the_npu_as_on_the_cpu(tiers: [&Model; 3], pattern: &CfaPattern) {
    let Some((store, _held)) = on_the_npu() else {
        return;
    };
    let (w, h) = (1500, 1100);
    let samples = mosaic(w, h, pattern);
    let tiling = Tiling {
        tile: NPU_TILE,
        ..Tiling::default()
    };
    for tier in tiers {
        assert!(store.have(tier), "{} is not in the store", tier.name);
        // By path, so nothing is written to the store's record.
        let path = store.path(tier, &tier.files[0]);
        let answer = |providers: &[Provider]| {
            let t = std::time::Instant::now();
            let mut net = Denoiser::load_tiled(&path, providers, tiling).expect("loads");
            let load = t.elapsed().as_secs_f64();
            assert_eq!(net.provider(), providers[0], "{}", tier.name);
            net.measure(true);
            let t = std::time::Instant::now();
            let rgb = net
                .run(&samples, w, h, pattern, &NOISE, tiling)
                .expect("runs");
            // Not let go of on the way, and no tile broken.
            assert_eq!(net.provider(), providers[0], "{}", tier.name);
            let tiles = net.measured();
            assert!(!tiles.is_empty());
            for tile in &tiles {
                let broken = tile.assessment.broken();
                assert!(
                    broken.is_none(),
                    "{} at {:?}: {broken:?}",
                    tier.name,
                    tile.at
                );
            }
            println!(
                "{} on {}: loaded in {load:.2} s, ran in {:.2} s",
                tier.name,
                net.label(),
                t.elapsed().as_secs_f64()
            );
            rgb
        };
        let npu = answer(&[Provider::Npu, Provider::Cpu]);
        let cpu = answer(&[Provider::Cpu]);
        let (mut sum, mut most) = (0.0f64, 0.0f32);
        for (a, b) in npu.iter().zip(&cpu) {
            let off = (a - b) / (NOISE.a[0] * b.max(0.0) + NOISE.b[0]).sqrt();
            sum += f64::from(off * off);
            most = most.max(off.abs());
        }
        let rms = (sum / npu.len() as f64).sqrt();
        println!(
            "{}: {rms:.4} of the noise off the CPU's, rms; {most:.3} at most",
            tier.name
        );
        assert!(rms < 0.05, "{}: {rms}", tier.name);
        assert!(most < 0.1, "{}: {most}", tier.name);
    }
}

#[test]
#[ignore = "needs an Intel NPU, and GREYCARD_MODELS with the tiers and Intel's provider"]
fn each_bayer_tier_answers_on_the_npu_as_on_the_cpu() {
    on_the_npu_as_on_the_cpu(
        [&DENOISE_FAST, &DENOISE_BALANCED, &DENOISE_BEST],
        &CfaPattern::rggb(),
    );
}

#[test]
#[ignore = "needs an Intel NPU, and GREYCARD_MODELS with the tiers and Intel's provider"]
fn each_xtrans_tier_answers_on_the_npu_as_on_the_cpu() {
    on_the_npu_as_on_the_cpu(
        [
            &DENOISE_XTRANS_FAST,
            &DENOISE_XTRANS_BALANCED,
            &DENOISE_XTRANS_BEST,
        ],
        &CfaPattern::xtrans(),
    );
}

/// A tier from a store with the provider is raced on the NPU against
/// the GPU, both sides' times are kept, and the next load opens the
/// winner without a race. In a copy of the store, so the race is written
/// to none of the user's; the provider stays registered from the store
/// itself ([`npu::register`]), so none of the copy's libraries is loaded
/// and the copy can go.
#[test]
#[ignore = "needs an Intel NPU, a GPU, and GREYCARD_MODELS with the fast tier and Intel's provider"]
fn the_npu_is_raced_against_the_gpu_and_the_race_kept() {
    let Some((store, _held)) = on_the_npu() else {
        return;
    };
    let gpu = Provider::available();
    if !gpu.contains(&Provider::WebGpu) {
        eprintln!("no WebGPU here: nothing to race the NPU against");
        return;
    }
    let scratch = greycard_core::testing::Scratch::new("npu-race");
    let copy = Store::at(scratch.path());
    let plugin = greycard_ai::openvino_npu().expect("a plugin for this platform");
    for (from, to) in [
        (store.dir(&DENOISE_FAST), copy.dir(&DENOISE_FAST)),
        (store.runtime_dir(plugin), copy.runtime_dir(plugin)),
    ] {
        std::fs::create_dir_all(&to).unwrap();
        for entry in std::fs::read_dir(&from).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
            }
        }
    }
    assert!(npu::offered(&copy).is_some(), "the copy holds the provider");
    let load = || {
        let t = std::time::Instant::now();
        let net = Denoiser::from_store(&copy, &DENOISE_FAST, &gpu).expect("loads");
        let seconds = t.elapsed().as_secs_f64();
        assert!(net.npu_offered());
        assert!(
            matches!(net.provider(), Provider::Npu | Provider::WebGpu),
            "{:?}",
            net.provider()
        );
        println!("loaded on {} in {seconds:.2} s", net.label());
        net.provider()
    };
    let raced = load();
    let record = std::fs::read_to_string(copy.root().join("providers.json")).expect("a record");
    assert_eq!(
        record.matches("\"run_us\"").count(),
        2,
        "both sides' times kept: {record}"
    );
    let settled = load();
    assert_eq!(settled, raced, "the next load opens the race's winner");
}
