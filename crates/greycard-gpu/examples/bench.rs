//! Time the sharpen, the local contrast, the defringe and the CA
//! correction both ways on a raw, and say how far apart they land.
//!
//!     cargo run --release -p greycard-gpu --example bench -- FILE.CR3 [runs] [iterations]
//!
//! The develop is the engine's default without its sharpen, as the
//! editor makes its base; the sharpen is the editor's default: the
//! measured radius, the automatic threshold, its default iterations unless
//! `iterations` says otherwise. The sharpen is timed with its
//! iterations in paced submissions, the default, and in one, as before
//! the budget, and the two pictures are held to the bit. The
//! CA correction runs on the balanced mosaic as `prepare` hands it
//! to the correction, under the engine's defaults.

use std::time::Instant;

use greycard_core::develop::ca::{CaOptions, correct_ca};
use greycard_core::develop::defringe::{DefringeOptions, defringe};
use greycard_core::develop::local_contrast::{LocalContrastOptions, local_contrast};
use greycard_core::develop::sharpen::{SharpenOptions, sharpen_with_mask};
use greycard_core::develop::{DevelopSettings, develop, prepare};
use greycard_gpu::{Batching, Context};

/// How far two planes are apart: the largest absolute and relative
/// differences, the mean, and how many samples are over `step`
/// relative.
fn apart(reference: &[f32], other: &[f32], step: f32) -> String {
    let mut max = 0f32;
    let mut relative = 0f32;
    let mut sum = 0f64;
    let mut steps = 0usize;
    for (&a, &b) in reference.iter().zip(other) {
        let d = (a - b).abs();
        let r = d / a.abs().max(1e-3);
        max = max.max(d);
        relative = relative.max(r);
        sum += f64::from(d);
        if r > step {
            steps += 1;
        }
    }
    format!(
        "max {max:.3e}, relative {relative:.3e}, mean {:.3e}, {steps} of {} over {step:.0e}",
        sum / reference.len() as f64,
        reference.len()
    )
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("a raw file's path"))?;
    let runs: usize = args.next().map(|s| s.parse()).transpose()?.unwrap_or(3);
    let iterations: Option<usize> = args.next().map(|s| s.parse()).transpose()?;
    let frame = greycard_core::decode::decode_path(std::path::Path::new(&path))?;
    let settings = DevelopSettings::default();
    let t = Instant::now();
    let developed = develop(&frame, &settings)?;
    let image = developed.image;
    println!(
        "{}x{} developed in {:.2} s; measured radius {:?}, clip level {}",
        image.width,
        image.height,
        t.elapsed().as_secs_f64(),
        developed.sharpen_radius,
        developed.clip_level
    );
    let options = SharpenOptions {
        iterations: iterations.unwrap_or(SharpenOptions::default().iterations),
        ..Default::default()
    };
    println!("sharpen at {} iterations:", options.iterations);
    let (measured, clip) = (developed.sharpen_radius, developed.clip_level);

    let mut cpu = image.clone();
    let mut cpu_stats = None;
    for run in 0..runs {
        cpu = image.clone();
        let t = Instant::now();
        let (stats, _mask) = sharpen_with_mask(&mut cpu, None, &options, measured, clip);
        println!("cpu run {run}: {:.3} s", t.elapsed().as_secs_f64());
        cpu_stats = Some(stats);
    }

    let t = Instant::now();
    let ctx = Context::own()?;
    println!(
        "gpu: {} (context in {:.3} s)",
        ctx.name(),
        t.elapsed().as_secs_f64()
    );
    let t = Instant::now();
    let uploaded = ctx.upload(&image)?;
    println!("upload: {:.3} s", t.elapsed().as_secs_f64());
    let out = ctx
        .viewport_texture(uploaded.width(), uploaded.height())
        .expect("a viewport texture");
    let mut gpu_stats = None;
    for run in 0..runs {
        let t = Instant::now();
        let stats = ctx.sharpen(&uploaded, None, &options, measured, clip, &out)?;
        println!(
            "gpu run {run}: {:.3} s, {} submissions{}",
            t.elapsed().as_secs_f64(),
            ctx.sharpen_submissions(),
            if run == 0 {
                " (with the threshold search)"
            } else {
                " (threshold remembered)"
            }
        );
        gpu_stats = Some(stats);
    }
    println!("cpu stats {cpu_stats:?}\ngpu stats {gpu_stats:?}");

    // Paced against whole, each after a run to settle, the pictures
    // compared to the bit; and a submission for every iteration of a
    // batch of tiles, or every seven, for what a split costs where the
    // GPU is slow enough to need one.
    let mut pictures = Vec::new();
    for batching in [
        Batching::Whole,
        Batching::Paced,
        Batching::Every(7),
        Batching::Every(1),
    ] {
        ctx.set_sharpen_batching(batching);
        ctx.sharpen(&uploaded, None, &options, measured, clip, &out)?;
        let mut times = Vec::new();
        for _ in 0..runs.max(1) {
            let t = Instant::now();
            ctx.sharpen(&uploaded, None, &options, measured, clip, &out)?;
            times.push(t.elapsed().as_secs_f64());
        }
        times.sort_by(f64::total_cmp);
        println!(
            "gpu {batching:?}: median {:.3} s of {} runs, {} submissions",
            times[times.len() / 2],
            times.len(),
            ctx.sharpen_submissions()
        );
        let mut picture = image.clone();
        ctx.sharpen_image(&mut picture, &options, measured, clip)?;
        pictures.push(picture);
    }
    let same = pictures.iter().skip(1).all(|p| {
        pictures[0]
            .data
            .iter()
            .zip(&p.data)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    });
    println!("every split the same as whole to the bit: {same}");
    ctx.set_sharpen_batching(Batching::Paced);

    // The full-float read back, against the CPU's picture.
    let mut gpu = image.clone();
    let t = Instant::now();
    let (_, _) = ctx.sharpen_image(&mut gpu, &options, measured, clip)?;
    println!("gpu with read back: {:.3} s", t.elapsed().as_secs_f64());
    println!("apart: {}", apart(&cpu.data, &gpu.data, 1e-4));

    // The local contrast, Texture and Clarity both at half, from the
    // upload kept above, and then with Structure at half beside them;
    // on the GPU first with its planes made, then with them kept, as a
    // slider sees it.
    for structure in [0.0, 0.5] {
        let options = LocalContrastOptions {
            texture: 0.5,
            clarity: 0.5,
            structure,
            ..Default::default()
        };
        println!(
            "local contrast at texture {} clarity {} structure {}:",
            options.texture, options.clarity, options.structure
        );
        let mut cpu = image.clone();
        for run in 0..runs {
            cpu = image.clone();
            let t = Instant::now();
            let stats = local_contrast(&mut cpu, &options, clip);
            println!(
                "cpu run {run}: {:.3} s {stats:?}",
                t.elapsed().as_secs_f64()
            );
        }
        for run in 0..runs {
            let t = Instant::now();
            let (after, stats) = ctx.local_contrast(&uploaded, &options, clip)?;
            ctx.device()
                .poll(greycard_gpu::wgpu::PollType::wait_indefinitely())?;
            println!(
                "gpu run {run}: {:.3} s {stats:?}{}",
                t.elapsed().as_secs_f64(),
                if run == 0 { " (planes made)" } else { "" }
            );
            if run + 1 == runs {
                // And the sharpen on the op's output, as a Detail move
                // costs in the editor.
                let t = Instant::now();
                ctx.sharpen(
                    &after,
                    None,
                    &SharpenOptions::default(),
                    measured,
                    clip,
                    &out,
                )?;
                ctx.device()
                    .poll(greycard_gpu::wgpu::PollType::wait_indefinitely())?;
                println!(
                    "gpu sharpen after it: {:.3} s (with the threshold search)",
                    t.elapsed().as_secs_f64()
                );
            }
        }
        let mut gpu = image.clone();
        let t = Instant::now();
        ctx.local_contrast_image(&mut gpu, &options, clip)?;
        println!(
            "gpu with upload and read back: {:.3} s",
            t.elapsed().as_secs_f64()
        );
        println!("apart: {}", apart(&cpu.data, &gpu.data, 1e-4));
    }

    // The defringe at its defaults and at its costliest (the widest
    // window, every pixel past the threshold), upload and read back
    // included on the GPU, as the walk runs it on a picture in memory,
    // with the submissions the budget split it into and the longest.
    let costliest = DefringeOptions {
        radius: 5.0,
        threshold: 0.0,
        ..Default::default()
    };
    for (what, options) in [
        ("its defaults", DefringeOptions::default()),
        ("radius 5, threshold 0", costliest),
    ] {
        println!("defringe at {what}:");
        let mut cpu = image.clone();
        for run in 0..runs {
            cpu = image.clone();
            let t = Instant::now();
            let stats = defringe(&mut cpu, &options);
            println!(
                "cpu run {run}: {:.3} s {stats:?}",
                t.elapsed().as_secs_f64()
            );
        }
        let mut gpu = image.clone();
        for run in 0..runs {
            let t = Instant::now();
            let (after, stats, split) = ctx.defringe_run(
                &image,
                &options,
                None,
                (greycard_gpu::SUBMIT_BUDGET, &|| false),
            )?;
            println!(
                "gpu run {run}: {:.3} s, {} submissions, the longest {:.0} ms, {:.0} MB held {stats:?}",
                t.elapsed().as_secs_f64(),
                split.submits,
                split.longest.as_secs_f64() * 1e3,
                split.held as f64 / 1e6
            );
            gpu = after;
        }
        println!("apart: {}", apart(&cpu.data, &gpu.data, 1e-4));
    }

    // The CA correction, on the mosaic as `prepare` hands it over.
    let settings = DevelopSettings {
        chromatic_aberration: None,
        ..Default::default()
    };
    let prepared = prepare(&frame, &settings, false)?;
    let Some(pattern) = prepared.pattern.as_ref() else {
        println!("no CA correction: not a Bayer mosaic");
        return Ok(());
    };
    let (w, h) = (prepared.width, prepared.height);
    let options = CaOptions::default();
    println!("ca on the {w}x{h} mosaic:");
    let mut cpu = None;
    for run in 0..runs {
        let t = Instant::now();
        let out = correct_ca(&prepared.samples, w, h, pattern, &options)?;
        println!(
            "cpu run {run}: {:.3} s {:?}",
            t.elapsed().as_secs_f64(),
            out.1
        );
        cpu = Some(out);
    }
    let mut gpu = None;
    for run in 0..runs {
        let t = Instant::now();
        let out = ctx.correct_ca(&prepared.samples, w, h, pattern, &options)?;
        println!(
            "gpu run {run}: {:.3} s {:?}{}",
            t.elapsed().as_secs_f64(),
            out.1,
            if run == 0 { " (planes made)" } else { "" }
        );
        gpu = Some(out);
    }
    if let (Some((cpu, _)), Some((gpu, _))) = (cpu, gpu) {
        println!("apart: {}", apart(&cpu, &gpu, 1e-5));
    }
    Ok(())
}
