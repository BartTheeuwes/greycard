//! Against the real models: set `GREYCARD_MODELS` to a store root that
//! holds SAM and the fast denoiser and run with `--ignored`. Sessions
//! opened and dropped on one thread while another runs its own on the
//! one WebGPU device every session shares: the overlap a Mac crashed
//! in, the remove's UNet opened ahead while the worker ran its encoder.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use greycard_ai::{DENOISE_FAST, Provider, SAM, Store, runtime};
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

fn store() -> Option<Store> {
    std::env::var_os("GREYCARD_MODELS").map(Store::at)
}

#[test]
#[ignore]
fn sessions_open_and_drop_beside_a_run_on_webgpu() {
    let Some(store) = store() else { return };
    if !store.have(&SAM) || !store.have(&DENOISE_FAST) {
        println!("SAM or the fast denoiser is not in the store: nothing run");
        return;
    }
    let denoiser = store.path(&DENOISE_FAST, &DENOISE_FAST.files[0]);
    let encoder = store.path(&SAM, &SAM.files[0]);
    let open = |path: &std::path::Path| {
        runtime::open(
            path,
            GraphOptimizationLevel::Level1,
            &[Provider::WebGpu],
            None,
            |_| Ok(()),
        )
    };
    let mut running = match open(&denoiser) {
        Ok(loaded) => loaded.session,
        Err(e) => {
            println!("no WebGPU session here ({e}): nothing run");
            return;
        }
    };
    let stop = Arc::new(AtomicBool::new(false));
    let runs = Arc::new(AtomicUsize::new(0));
    let runner = {
        let (stop, runs) = (stop.clone(), runs.clone());
        std::thread::spawn(move || {
            let side = 128;
            while !stop.load(Ordering::SeqCst) {
                let zeros =
                    Tensor::from_array(([1usize, 4, side, side], vec![0.1f32; 4 * side * side]))
                        .unwrap();
                let out = running.run(ort::inputs!["packed" => zeros]).expect("a run");
                let (_, v) = out[0].try_extract_tensor::<f32>().expect("an answer");
                assert!(v.iter().all(|x| x.is_finite()));
                runs.fetch_add(1, Ordering::SeqCst);
            }
            drop(running);
        })
    };
    let t = std::time::Instant::now();
    for round in 0..4 {
        let path = if round % 2 == 0 { &encoder } else { &denoiser };
        let loaded = open(path).expect("an open beside the run");
        drop(loaded);
    }
    stop.store(true, Ordering::SeqCst);
    runner.join().expect("the runner ends whole");
    println!(
        "4 opens and drops beside {} runs in {:.2}s",
        runs.load(Ordering::SeqCst),
        t.elapsed().as_secs_f64()
    );
    assert!(runs.load(Ordering::SeqCst) > 0);
}
