//! `greycard merge hdr` and `greycard merge pano`: a tripod bracket, or
//! a panorama's frames, merged into one linear DNG beside the first
//! frame, through the engine's merge, the one the window's Merge to HDR
//! and Merge to Panorama run. `greycard merge again`: a merged file
//! made again from the recipe it keeps.

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use greycard_core::merge::burst::{AlignmentMode, BurstPreset, FusionMode, MoverMethod};
use greycard_core::output::OnExists;
use greycard_engine::merge::{self, CaFits, Deghost, Options, Step};

use crate::common;

#[derive(Subcommand)]
pub(crate) enum MergeKind {
    /// Merge a tripod bracket into one frame of its whole range: each
    /// frame put on the reference's scale by its exposure (from EXIF,
    /// then measured), its clipped samples dropped, the rest averaged
    /// by their noise, and written as a linear DNG with float samples
    /// beside the first frame (`<first>-HDR.dng`). Exits 0 when the
    /// bracket merged as a tripod's should; 2 when it was written but
    /// a frame had moved and was resampled, or an exposure could not
    /// be measured, each said; 1 when nothing was written
    Hdr(HdrArgs),
    /// Merge a panorama's frames into one picture: their lens corrected
    /// from its profile, each frame placed by its corners and turned
    /// about the lens onto the reference's view, laid on a plane or,
    /// past ninety degrees, a cylinder, their exposures matched where
    /// they overlap, the seams led around what moved, and the frames
    /// blended band by band, cropped to the largest rectangle they
    /// cover, and written as a linear DNG with float samples beside the
    /// first frame (`<first>-pano.dng`). Exits 0 when it merged as
    /// asked; 2 when it was written but went without something, each
    /// said; 1 when nothing was written
    Pano(PanoArgs),
    /// Merge a burst of RAW frames into one linear DNG using a goal preset
    /// or composable alignment, exposure, fusion, and output scale options
    Burst(BurstArgs),
    /// Make a merged file again from the recipe it keeps: its frames
    /// found beside it by name and checked against the hashes it keeps,
    /// and merged as they were, with the same options and in the same
    /// geometry, nothing fitted again, so every pixel lands where it
    /// did; `--denoise` changes the learned denoiser each frame is
    /// walked with. The file is written over the old one (its name and
    /// its edit kept) unless `--out` says where. Exits as the merge it
    /// makes again: 0, 2 when something was said, 1 when nothing was
    /// written
    Again(AgainArgs),
}

#[derive(Args)]
pub(crate) struct AgainArgs {
    /// The merged file, a .dng `merge hdr`, `merge pano`, or `stack`
    /// wrote, with its frames beside it
    file: PathBuf,
    /// The learned denoiser on each frame: fast, balanced, best, or
    /// none; without it, the recipe's
    #[arg(long, value_name = "TIER",
          value_parser = ["fast", "balanced", "best", "none"])]
    denoise: Option<String>,
    /// Where the merge goes, a .dng; without one, over the merged file
    #[arg(long, short, value_name = "OUT.dng")]
    out: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct PanoArgs {
    /// The panorama's frames, in the order they were shot: raw files of
    /// one body, one size, and one focal length, each overlapping the
    /// next
    #[arg(required = true, num_args = 2..)]
    frames: Vec<PathBuf>,
    /// The frame whose view the others are turned onto, counting from
    /// 0; without one, the frame in the middle of the turn
    #[arg(long, value_name = "N")]
    reference: Option<usize>,
    /// Where the panorama goes, a .dng; without one, beside the first
    /// frame and named after it
    #[arg(long, short, value_name = "OUT.dng")]
    out: Option<PathBuf>,
    /// What to do when the file is there already
    #[arg(long, value_name = "WHAT", default_value = "increment",
          value_parser = common::on_exists_named)]
    on_exists: OnExists,
}

#[derive(Args)]
pub(crate) struct HdrArgs {
    /// The bracket's frames: raw files of one body and one size
    #[arg(required = true, num_args = 2..)]
    frames: Vec<PathBuf>,
    /// The frame the others are put onto, counting from 0; the middle
    /// exposure without one
    #[arg(long, value_name = "N")]
    reference: Option<usize>,
    /// Where the merge goes, a .dng; without one, beside the first
    /// frame and named after it
    #[arg(long, short, value_name = "OUT.dng")]
    out: Option<PathBuf>,
    /// What to do when the file is there already
    #[arg(long, value_name = "WHAT", default_value = "increment",
          value_parser = common::on_exists_named)]
    on_exists: OnExists,
    /// Take what moved in the scene from the middle frame alone, so it
    /// does not double: on, off, or auto (only when the camera moved
    /// between frames)
    #[arg(long, value_name = "WHEN", default_value = "auto",
          value_parser = deghost_named)]
    deghost: Deghost,
}

#[derive(Args)]
pub(crate) struct BurstArgs {
    /// The burst's frames: raw files of one body and one size
    #[arg(required = true, num_args = 2..)]
    frames: Vec<PathBuf>,
    /// Goal preset: clean-1x, super-res-2x, hdr-burst, virtual-nd,
    /// remove-movers, or light-trails
    #[arg(long, value_name = "PRESET", value_parser = burst_preset_named)]
    preset: Option<BurstPreset>,
    /// Output linear scale factor: 1.0, 1.5, or 2.0 (scales > 1.0 require
    /// kernel-splat fusion and alignment)
    #[arg(long, value_name = "SCALE")]
    scale: Option<f32>,
    /// Alignment mode: none, global, or tile-flow
    #[arg(long, value_name = "ALIGN", value_parser = alignment_named)]
    align: Option<AlignmentMode>,
    /// Fusion mode: kernel-splat, tile-wiener, mean, median, sigma-clip, or max
    #[arg(long, value_name = "MODE", value_parser = fusion_named)]
    mode: Option<FusionMode>,
    /// Sigma threshold for sigma-clip mover removal (default 2.5)
    #[arg(long, value_name = "SIGMA")]
    sigma: Option<f32>,
    /// Normalize varying exposures and merge highlights with clip-masked
    /// inverse-variance weights
    #[arg(long)]
    hdr: bool,
    /// Disable dynamic-range extension even if enabled by the preset
    #[arg(long, conflicts_with = "hdr")]
    no_hdr: bool,
    /// Weight frames by sharpness and reject soft frames ("Lucky Imaging")
    #[arg(long)]
    lucky: bool,
    /// Minimum sharpness ratio relative to the sharpest frame kept under
    /// --lucky (0.0 to 1.0, default 0.65)
    #[arg(long, value_name = "RATIO")]
    lucky_cutoff: Option<f32>,
    /// Estimate and remove periodic row-wise LED rolling-shutter flicker
    #[arg(long)]
    flicker: bool,
    /// Tile side in binned analysis pixels (power of two from 8 to 64)
    #[arg(long, value_name = "N")]
    tile_size: Option<usize>,
    /// Motion rejection sensitivity multiplier (default 1.0)
    #[arg(long, value_name = "FACTOR")]
    robustness: Option<f32>,
    /// Lateral CA fitting across the burst: once, per-frame, or off
    #[arg(long, value_name = "CA", default_value = "once", value_parser = ca_named)]
    ca: CaFits,
    /// The reference frame, counting from 0; automatic without one
    #[arg(long, value_name = "N")]
    reference: Option<usize>,
    /// Where the merge goes, a .dng; without one, beside the first frame
    #[arg(long, short, value_name = "OUT.dng")]
    out: Option<PathBuf>,
    /// What to do when the file is there already
    #[arg(long, value_name = "WHAT", default_value = "increment",
          value_parser = common::on_exists_named)]
    on_exists: OnExists,
    /// Force the CPU backend even when a hardware GPU is available
    #[arg(long)]
    cpu: bool,
}

fn burst_preset_named(name: &str) -> Result<BurstPreset, String> {
    BurstPreset::named(name).ok_or_else(|| {
        format!(
            "want clean-1x, super-res-2x, hdr-burst, virtual-nd, remove-movers, or light-trails, \
             not {name}"
        )
    })
}

fn alignment_named(name: &str) -> Result<AlignmentMode, String> {
    AlignmentMode::named(name).ok_or_else(|| format!("want none, global, or tile-flow, not {name}"))
}

fn fusion_named(name: &str) -> Result<FusionMode, String> {
    FusionMode::named(name).ok_or_else(|| {
        format!("want kernel-splat, tile-wiener, mean, median, sigma-clip, or max, not {name}")
    })
}

fn ca_named(name: &str) -> Result<CaFits, String> {
    CaFits::named(name).ok_or_else(|| format!("want once, per-frame, or off, not {name}"))
}

/// A `--deghost` by its name.
fn deghost_named(name: &str) -> Result<Deghost, String> {
    Deghost::named(name).ok_or_else(|| format!("want on, off, or auto, not {name}"))
}

/// The merge, to its exit code: 0 merged, 2 merged with something
/// said, an error (1) when nothing was written.
pub(crate) fn run(kind: MergeKind) -> Result<u8> {
    match kind {
        MergeKind::Hdr(args) => hdr(args),
        MergeKind::Pano(args) => pano(args),
        MergeKind::Burst(args) => burst(args),
        MergeKind::Again(args) => again(args),
    }
}

/// An `--out` that is no DNG is refused.
fn dng_only(out: Option<&PathBuf>) -> Result<()> {
    if let Some(out) = out
        && !out
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dng"))
    {
        bail!(
            "a merge is written as a linear DNG; {} is not a .dng",
            out.display()
        );
    }
    Ok(())
}

/// What a merge says as it goes, on the standard error.
fn said(step: Step) {
    match step {
        Step::Frame { index, of } => eprintln!("reading frame {index} of {of}"),
        Step::Placing => eprintln!("placing the frames"),
        Step::Blending { index, of } => eprintln!("blending frame {index} of {of}"),
        Step::Writing => eprintln!("writing"),
    }
}

fn pano(args: PanoArgs) -> Result<u8> {
    dng_only(args.out.as_ref())?;
    let options = greycard_engine::merge::pano::Options {
        reference: args.reference,
        out: args.out,
        on_exists: args.on_exists,
        ..Default::default()
    };
    let report = greycard_engine::merge::pano::pano(
        &args.frames,
        &greycard_edit::Edit::default(),
        &options,
        &mut greycard_engine::walk::NoModels,
        &said,
    )?;
    Ok(said_pano(&report))
}

fn again(args: AgainArgs) -> Result<u8> {
    dng_only(args.out.as_ref())?;
    let overrides = merge::Overrides {
        denoise: args.denoise.map(|t| (t != "none").then_some(t)),
        out: args.out,
    };
    let again = merge::again(
        &args.file,
        &overrides,
        &greycard_edit::Edit::default(),
        &mut merge::DenoiseModels::new(),
        &said,
    )?;
    Ok(match again {
        merge::Again::Hdr(report) => said_hdr(&report),
        merge::Again::Pano(report) => said_pano(&report),
        merge::Again::Stack(report) => said_stack(&report),
        merge::Again::Burst(report) => said_burst(&report),
    })
}

/// A focus stack made again, its report on the standard output, to its
/// exit code.
fn said_stack(report: &merge::focus::Report) -> u8 {
    println!(
        "frames        {}, {} used, onto {}",
        report.names.len(),
        report.stack.used(),
        report.names[report.stack.reference]
    );
    println!(
        "noise         S {:.3e}, O {:.3e}",
        report.noise_profile[0], report.noise_profile[1]
    );
    for (name, s) in &report.seconds {
        println!("time          {name}: {s:.2} s");
    }
    let notes = notes(&report.warnings, report.learned_skipped);
    for w in &notes {
        println!("note          {w}");
    }
    println!("wrote         {}", report.out.display());
    if notes.is_empty() { 0 } else { 2 }
}

/// A panorama's report on the standard output, to its exit code.
fn said_pano(report: &greycard_engine::merge::pano::Report) -> u8 {
    println!(
        "frames        {}, turned onto {}",
        report.frames.len(),
        report.frames[report.reference]
    );
    for p in &report.pairs {
        let fit = p.fit.map_or(
            "the fit did not hold; the features' kept".into(),
            |(r, m)| format!("fit residual {r:.4}, moved {m:.2} px"),
        );
        println!(
            "  {} and {}: {}/{} corners, {} matches, {} inliers at {:.2} px; {fit}; \
             placed at {:.2} px ({:.2} s)",
            report.frames[p.a],
            report.frames[p.b],
            p.corners.0,
            p.corners.1,
            p.matches,
            p.inliers,
            p.feature_rms,
            p.placed_rms,
            p.seconds
        );
    }
    match report.focal {
        Some((Some(exif), fitted)) => {
            println!("focal length  {exif:.1} px from EXIF, {fitted:.1} px fitted")
        }
        Some((None, fitted)) => println!("focal length  {fitted:.1} px fitted"),
        None => {}
    }
    match report.span {
        Some((across, down)) => println!(
            "projection    {}, the frames spanning {across:.1} by {down:.1} degrees",
            report.projection
        ),
        None => println!("projection    {}", report.projection),
    }
    for (a, b, r, n) in &report.ratios {
        println!(
            "overlap       {} over {}: {:.4} {:.4} {:.4} from {n} px",
            report.frames[*b], report.frames[*a], r[0], r[1], r[2]
        );
    }
    for (name, g) in report.frames.iter().zip(&report.gains) {
        println!("gain          {name}: {:.4} {:.4} {:.4}", g[0], g[1], g[2]);
    }
    for ((name, s), at) in report
        .frames
        .iter()
        .zip(&report.seams)
        .zip(&report.seam_points)
        .skip(1)
    {
        let at: String = at
            .iter()
            .map(|(x, y)| format!(", through {x}, {y}"))
            .collect();
        println!(
            "seam          {name}: took {} of {} reduced px it shared, cost {:.1}{at}",
            s.taken, s.overlap, s.cost
        );
    }
    println!(
        "canvas        {}x{}, cropped to {}x{} at {}, {} ({:.1} MP); {} bands, {:?}",
        report.canvas.0,
        report.canvas.1,
        report.crop.width,
        report.crop.height,
        report.crop.x,
        report.crop.y,
        report.crop.area() as f64 / 1e6,
        report.levels,
        report.kernel
    );
    println!(
        "headroom      {:.2} stops; noise S {:.3e}, O {:.3e}; bands {:.2} GB",
        report.headroom_stops,
        report.noise_profile[0],
        report.noise_profile[1],
        report.bands_bytes as f64 / 1e9
    );
    for (name, s) in &report.seconds {
        println!("time          {name}: {s:.2} s");
    }
    if let Some(gb) = peak_gb() {
        println!("memory        peak {gb:.2} GB");
    }
    let notes = notes(&report.warnings, report.learned_skipped);
    for w in &notes {
        println!("note          {w}");
    }
    println!("wrote         {}", report.out.display());
    if notes.is_empty() { 0 } else { 2 }
}

fn burst(args: BurstArgs) -> Result<u8> {
    dng_only(args.out.as_ref())?;
    let mut opts = args.preset.map(BurstPreset::options).unwrap_or_default();
    if let Some(scale) = args.scale {
        opts.scale = scale;
    }
    if let Some(align) = args.align {
        opts.alignment = align;
    }
    if let Some(mode) = args.mode {
        opts.fusion = mode;
    }
    if let Some(sigma) = args.sigma {
        opts.fusion = FusionMode::RemoveMovers(MoverMethod::sigma_clip(sigma));
    }
    if args.hdr {
        opts.extend_dr = true;
    }
    if args.no_hdr {
        opts.extend_dr = false;
    }
    if args.lucky {
        opts.lucky_imaging = true;
    }
    if let Some(cutoff) = args.lucky_cutoff {
        opts.lucky_cutoff = cutoff;
    }
    if args.flicker {
        opts.suppress_flicker = true;
    }
    if let Some(tile_size) = args.tile_size {
        opts.tile_size = tile_size;
    }
    if let Some(robustness) = args.robustness {
        opts.robustness = robustness;
    }
    opts.reference = args.reference;
    opts.validate()?;

    let options = merge::burst::Options {
        burst: opts,
        out: args.out,
        on_exists: args.on_exists,
        ca: args.ca,
        suffix: args.preset.map(BurstPreset::suffix),
        use_gpu: !args.cpu,
        ..Default::default()
    };
    let report = merge::burst::burst(
        &args.frames,
        &greycard_edit::Edit::default(),
        &options,
        &said,
    )?;
    Ok(said_burst(&report))
}

fn said_burst(report: &merge::burst::Report) -> u8 {
    let backend = if report.gpu { ", gpu" } else { "" };
    println!(
        "frames        {} at {}x{} -> {}x{} ({:.1}x, {}, {}{backend})",
        report.frames.len(),
        report.width,
        report.height,
        report.output_width,
        report.output_height,
        report.scale,
        report.alignment,
        report.fusion
    );
    for (i, f) in report.frames.iter().enumerate() {
        let role = if i == report.reference {
            "the reference".to_string()
        } else if f.dropped_blur {
            format!("dropped (blur, sharpness {:.4})", f.sharpness)
        } else {
            let mut extra = String::new();
            if let Some(r) = f.mean_robustness {
                extra.push_str(&format!(", robustness {:.2}", r));
            }
            if let Some(fl) = f.flicker_rms {
                extra.push_str(&format!(", flicker {:.2}%", fl * 100.0));
            }
            format!(
                "sharpness {:.4}, weight {:.2}, exposure x{:.4}, moved {:.2} px{extra}",
                f.sharpness, f.weight, f.exposure, f.moved
            )
        };
        println!("  {:<24}  {role}", f.name);
    }
    println!(
        "effective     {:.2} frames; headroom {:.2} stops; noise S {:.3e}, O {:.3e}",
        report.effective_frames,
        report.headroom_stops,
        report.noise_profile[0],
        report.noise_profile[1]
    );
    for (name, s) in &report.seconds {
        println!("time          {name}: {s:.2} s");
    }
    for w in &report.warnings {
        println!("note          {w}");
    }
    println!("wrote         {}", report.out.display());
    if report.warnings.is_empty() { 0 } else { 2 }
}

fn hdr(args: HdrArgs) -> Result<u8> {
    dng_only(args.out.as_ref())?;
    let options = Options {
        reference: args.reference,
        out: args.out,
        on_exists: args.on_exists,
        denoiser: None,
        noise: None,
        ca: CaFits::Once,
        registration: None,
        deghost: args.deghost,
        kernel: None,
    };
    let report = merge::hdr(
        &args.frames,
        &greycard_edit::Edit::default(),
        &options,
        &mut greycard_engine::walk::NoModels,
        &said,
    )?;
    Ok(said_hdr(&report))
}

/// A bracket's report on the standard output, to its exit code.
fn said_hdr(report: &merge::Report) -> u8 {
    println!(
        "frames        {} at {}x{}",
        report.frames.len(),
        report.width,
        report.height
    );
    for (i, f) in report.frames.iter().enumerate() {
        let exif = f.exif.map_or("-".into(), |e| format!("x{e:.4}"));
        let measured = f.measured.map_or("-".into(), |m| {
            format!("x{:.4} from {} px", m.ratio, m.samples)
        });
        let moved = match (f.moved, f.resampled) {
            (Some(by), true) => format!(", moved {by:.2} px, resampled"),
            (Some(by), false) => format!(", moved {by:.3} px"),
            (None, _) => String::new(),
        };
        let moved = match f.rejected {
            Some(r) => format!("{moved}, {:.2}% deghosted", r * 100.0),
            None => moved,
        };
        let role = if i == report.reference {
            "the reference".to_string()
        } else {
            format!("EXIF {exif}, measured {measured}, used x{:.4}", f.exposure)
        };
        println!("  {:<24}  {role}{moved}", f.name);
    }
    println!(
        "headroom      {:.2} stops over the reference's clip; {} px clipped in every frame, \
         from the darkest",
        report.headroom_stops, report.all_clipped
    );
    println!(
        "noise         S {:.3e}, O {:.3e}",
        report.noise_profile[0], report.noise_profile[1]
    );
    let total = report
        .seconds
        .iter()
        .find(|(n, _)| *n == "total")
        .map_or(0.0, |(_, s)| *s);
    match peak_gb() {
        Some(gb) => println!("took          {total:.1} s, peak memory {gb:.2} GB"),
        None => println!("took          {total:.1} s"),
    }
    let notes = notes(&report.warnings, report.learned_skipped);
    for w in &notes {
        println!("note          {w}");
    }
    println!("wrote         {}", report.out.display());
    if notes.is_empty() { 0 } else { 2 }
}

/// A merge's note lines: its warnings, then why frames that asked for
/// a learned tier went without it, in one line.
fn notes(warnings: &[String], skipped: Option<merge::LearnedSkipped>) -> Vec<String> {
    warnings
        .iter()
        .cloned()
        .chain(skipped.map(|why| why.words().to_string()))
        .collect()
}

/// The process's peak resident memory, where the system says it.
fn peak_gb() -> Option<f64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find(|l| l.starts_with("VmHWM:"))?
        .split_whitespace()
        .nth(1)?
        .parse::<f64>()
        .ok()
        .map(|kb| kb / 1024.0 / 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A merge whose frames went without the learned tier asked says
    /// why in one note, after its warnings; with nothing skipped, its
    /// warnings alone.
    #[test]
    fn a_skipped_learned_denoise_is_one_note() {
        let warnings = vec!["frame 2 resampled".to_string()];
        assert_eq!(
            notes(&warnings, Some(merge::LearnedSkipped::OffCard)),
            vec![
                "frame 2 resampled",
                "no learned denoise on this graphics card"
            ]
        );
        assert_eq!(notes(&warnings, None), warnings);
        assert!(notes(&[], None).is_empty());
    }
}
