//! The export path: opening a frame for it, and writing its picture.

use super::*;
use crate::walk::NoLearned;

/// What an export's walk fails with when its set's cancel stopped it
/// ([`WorkerModels::stop`]): the worker counts the frame as canceled,
/// never as failed, and says nothing of it.
pub(super) const STOPPED: &str = "stopped: the set was canceled";

/// The open file to be written to `path` under `edit` at `turn`:
/// walked through its stage list for the export from what the window's
/// walks kept, `held`, and finished under the sheet's `settings`. The
/// walk resumes from a copy of the window's points, sharing their
/// pictures: what it keeps and lets go of in resuming is the copy's, so
/// the window's points (on the device too) are as they were for its
/// next develop. With `gpu` the export's device stages run there as the
/// viewport's do, so the viewport's points serve it; without one it
/// resumes only from a point the CPU made. The file to write, and what
/// of the edit was left out.
#[allow(clippy::too_many_arguments)]
pub(super) fn export_open(
    edit: &Edit,
    turn: u8,
    input: Option<&Input>,
    held: Option<&FrameKept>,
    models: &mut WorkerModels<'_>,
    lenses: Option<&greycard_lens::Database>,
    gpu: &mut Option<greycard_gpu::Context>,
    written: Written,
) -> Result<(Unwritten, Vec<String>), String> {
    let Some(f) = input else {
        return Err("no file is open".into());
    };
    let (rendered, left_out) =
        render_open(edit, turn, f, held, models, lenses, gpu, &written.settings)?;
    unless_stopped(&models.stop)?;
    let lens = lens_named(f, edit, lenses);
    let unwritten = Unwritten {
        rendered,
        edit: edit.clone(),
        written,
        lens,
        developed: crate::memory::pixels(&f.walked().facts(turn)),
    };
    Ok((unwritten, left_out))
}

/// [`export_open`]'s pixels, with what of the edit was left out.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_open(
    edit: &Edit,
    turn: u8,
    input: &Input,
    held: Option<&FrameKept>,
    models: &mut WorkerModels<'_>,
    lenses: Option<&greycard_lens::Database>,
    gpu: &mut Option<greycard_gpu::Context>,
    settings: &greycard_render::export::Settings,
) -> Result<(greycard_render::export::Rendered, Vec<String>), String> {
    let mut kept = held.map(|h| h.kept.clone()).unwrap_or_default();
    let (image, finish, mut left_out) = walk_for_export(
        input.walked(),
        edit,
        turn,
        models,
        lenses,
        settings,
        &mut kept,
        gpu,
    )?;
    drop(kept);
    let rendered = timed_finish(&image, edit, &finish, settings)?;
    left_out.extend(lens_left_out(input, edit, lenses));
    Ok((rendered, left_out))
}

/// The folders of `dir` not yet on the disk, `dir` first and up to the
/// first that is: what making it makes.
pub(super) fn missing_dirs(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    dir.ancestors()
        .take_while(|d| !d.as_os_str().is_empty() && !d.exists())
        .map(std::path::Path::to_path_buf)
        .collect()
}

/// The folders `made` ([`missing_dirs`]) taken away again, the
/// innermost first, as far as each is empty: one that is not (another
/// frame wrote into it meanwhile) stops it, and is left with those above.
pub(super) fn remove_made(made: &[std::path::PathBuf]) {
    for dir in made {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
}

/// [`STOPPED`] once `stop` is set: checked again after the finish,
/// before the file is handed to be written, so a cancel in it writes
/// nothing.
fn unless_stopped(stop: &greycard_core::stop::Stop) -> Result<(), String> {
    if stop.is_stopped() {
        return Err(STOPPED.to_string());
    }
    Ok(())
}

/// How an export's file is written: the sheet's `settings`,
/// with the source's EXIF from `metadata`, its capture times
/// moved by the frame's `time_shift`, and the frame's own words, `said`.
pub(super) struct Written {
    pub settings: greycard_render::export::Settings,
    pub source: Option<PathBuf>,
    pub metadata: Option<Arc<greycard_core::decode::RawMetadata>>,
    /// The body as the camera wrote it (`Shot::camera`).
    pub camera: Option<greycard_core::raw::CameraTags>,
    pub time_shift: i64,
    pub said: greycard_render::export::Rights,
}

/// A frame's file, its pixels finished and not yet written: all of it
/// its own, so it is written off the worker ([`super::writer`]). The
/// finish stays on the worker: it runs on every core already, and
/// moved beside the next develop it slowed that develop as much as it
/// saved and held the frame's floats, not its bytes (§761's batch,
/// 2026-11-28).
pub(super) struct Unwritten {
    rendered: greycard_render::export::Rendered,
    edit: Edit,
    written: Written,
    lens: Option<greycard_core::exif::LensName>,
    /// The frame's own pixels, as developed ([`crate::memory::pixels`]),
    /// whatever size it is written at.
    developed: u64,
}

impl Unwritten {
    /// The file encoded, whole in memory, to be put in place
    /// ([`crate::queue::put`]).
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        encode_rendered(&self.rendered, &self.edit, &self.written, self.lens.clone())
    }

    /// What the next frame is reckoned to take beside this one while it
    /// is written, were it a frame like it: its develop
    /// ([`super::writer::reserve`]), and its enlarging.
    pub fn next(&self, gpu: crate::memory::Gpu) -> u64 {
        let uses = crate::memory::Uses::of(&self.edit);
        super::writer::reserve(self.developed, gpu, uses).saturating_add(self.enlarging(uses))
    }

    /// What the finish of a frame like it holds beside its develop where
    /// the export is made larger: the enlarged picture (three f32), the
    /// resize's half-way one, the sharpen's and the finish's planes, and
    /// the file's pixels, [`ENLARGED`] bytes a pixel of the export; and
    /// the planes its masks' Detail and range masks read, enlarged with
    /// it. Of the frame without its crop, as the develop is priced: the
    /// next one may have none.
    fn enlarging(&self, uses: crate::memory::Uses) -> u64 {
        if !self.written.settings.enlarges() {
            return 0;
        }
        let sides = self.written.settings.enlarge.factor();
        // A frame's pixels are far under where an f64 loses one.
        let pixels = (self.developed as f64 * sides * sides) as u64;
        let mut each = ENLARGED;
        if uses.bands {
            // The bands' three lanes, and the structure.
            each += 16;
        }
        if uses.delta {
            // The sharpen's delta, and the picture on its other side.
            each += 16;
        }
        if uses.sample {
            each += 12;
        }
        pixels.saturating_mul(each)
    }

    /// The bytes it holds while it is written: its pixels, and the file
    /// encoded in memory before it goes to the disk
    /// ([`encoded_reckoning`]).
    pub fn held(&self) -> u64 {
        let pixels = match &self.rendered.pixels {
            greycard_render::export::Pixels::Eight(p) => p.len() as u64,
            greycard_render::export::Pixels::Sixteen(p) => 2 * p.len() as u64,
        };
        pixels.saturating_add(encoded_reckoning(&self.written.settings, pixels))
    }
}

/// [`Unwritten::enlarging`]'s bytes a pixel. A 45 MP frame to a JPEG
/// under the default edit peaked 22, 28, and 33 bytes a pixel of the
/// export over the export at its own size, at 1.25, 1.5, and 2 times.
/// The planes the mixer and the black and white read a hue from are not
/// in it.
const ENLARGED: u64 = 36;

/// What an encode of `pixels` bytes holds in memory beside them, at
/// most, under `settings` ([`greycard_render::export::write`]): a TIFF
/// and a WebP (lossless here) as large as the pixels; a PNG as large,
/// compressed or not, and a JPEG half as large at the most, each twice
/// over when its XMP packet is put in, which copies the file. A JPEG XL
/// is its encoder's own working, measured over 24, 45, and 102 MP with
/// jixel 0.5.17: 12.1 times the pixels at most when lossless, and 5.2 in
/// a space the fast function takes, over 24 and 45 MP alone. When lossy,
/// 4.2 in a space it can name and 6.3 under a profile, and 14.6 in a grey
/// space, whose one channel it codes as three.
pub(super) fn encoded_reckoning(settings: &greycard_render::export::Settings, pixels: u64) -> u64 {
    use greycard_render::export::{Format, Metadata, jxl};
    let copies = if settings.metadata != Metadata::None {
        2
    } else {
        1
    };
    match settings.format {
        Format::Tiff | Format::Tiff8 | Format::WebP => pixels,
        Format::JpegXl if settings.quality >= jxl::LOSSLESS_QUALITY => {
            let fast = jxl::is_fast_lossless(&settings.space);
            pixels.saturating_mul(if fast { 6 } else { 13 })
        }
        Format::JpegXl if settings.space.is_grey() => pixels.saturating_mul(15),
        Format::JpegXl if jxl::is_named(&settings.space) => pixels.saturating_mul(5),
        Format::JpegXl => pixels.saturating_mul(7),
        Format::Png => pixels.saturating_mul(copies),
        Format::Jpeg => (pixels / 2).saturating_mul(copies),
    }
}

/// The lens picked by hand that the export goes without, when it does
/// ([`crate::lens::left_out`]).
fn lens_left_out(
    input: &Input,
    edit: &Edit,
    lenses: Option<&greycard_lens::Database>,
) -> Option<String> {
    let (make, model, shot) = input.identity();
    crate::lens::left_out((make, model, shot, input.is_raw()), &edit.lens, lenses)
}

/// The lens the export names where its source names none
/// ([`crate::lens::named`]).
fn lens_named(
    input: &Input,
    edit: &Edit,
    lenses: Option<&greycard_lens::Database>,
) -> Option<greycard_core::exif::LensName> {
    let (make, model, shot) = input.identity();
    crate::lens::named((make, model, shot, input.is_raw()), &edit.lens, lenses)
}

/// A set frame's edit with its learned-denoiser blend seeded from the
/// raw's ISO when it has no sidecar yet, as its first open would.
pub(super) fn seeded(edit: &Edit, seed: bool, input: Option<&Input>) -> Edit {
    let mut edit = edit.clone();
    if seed && let Some(Input::Raw(f)) = input {
        edit.noise.learned_strength = Noise::blend_for_iso(f.shot.iso);
    }
    edit
}

/// A frame of a set that is not the open file: opened, walked through
/// its stage list for the export ([`walk_export`]), and finished, the open file's base and learned pair left as they were for
/// the next develop. The edit it is written under, the file to write,
/// and what of the edit was left out. With `gpu`, its device stages run
/// there. `others`, the worker's other models, let go what a film's
/// print does not fit beside, with the open frame's `open_beside` bytes
/// held too.
#[allow(clippy::too_many_arguments)]
pub(super) fn export_other(
    frame: &crate::queue::Frame,
    ai: &mut Ai,
    (others, open_beside): (Vec<&mut Ai>, u64),
    cache: Option<&greycard_ai::DenoiseCache>,
    lenses: Option<&greycard_lens::Database>,
    gpu: &mut Option<greycard_gpu::Context>,
    deliver: &Deliver,
    settings: &greycard_render::export::Settings,
    stop: &greycard_core::stop::Stop,
) -> Result<(Edit, Unwritten, Vec<String>), String> {
    let (input, metadata) = timed_open(&frame.source).map_err(|e| format!("{e:#}"))?;
    let edit = seeded(&frame.edit, frame.seed_blend, Some(&input));
    ai.forget(Some(frame.source.clone()));
    let lens_words = lens_left_out(&input, &edit, lenses);
    let lens = lens_named(&input, &edit, lenses);
    let camera = input.identity().2.camera.clone();
    let developed = crate::memory::pixels(&input.walked().facts(frame.turn % 4));
    // A set frame is no develop of the window's: its fills are said
    // under the generation no develop has.
    let mut models = WorkerModels::new(ai, cache, deliver, 0)
        .with_stop(stop.clone())
        .with_others(others)
        .with_open_beside(open_beside);
    let (rendered, mut left_out) = walk_export(
        input,
        &edit,
        frame.turn % 4,
        &mut models,
        lenses,
        gpu,
        settings,
    )?;
    left_out.extend(lens_words);
    unless_stopped(stop)?;
    let unwritten = Unwritten {
        rendered,
        edit: edit.clone(),
        written: Written {
            settings: settings.clone(),
            source: Some(frame.source.clone()),
            metadata: Some(Arc::new(metadata)),
            camera,
            time_shift: frame.time_shift,
            said: (*frame.said).clone(),
        },
        lens,
        developed,
    };
    Ok((edit, unwritten, left_out))
}

/// `input` walked under `edit` at `turn` through its stage list for
/// the export, from nothing kept, with `models`'s models and on `gpu`
/// where the plan puts a stage there, and finished under the sheet's
/// `settings` with its border and mark: the file's pixels. Beside
/// them, what of the edit was left out, in [`left_out_of`]'s words and
/// then [`learned_masks`]'.
pub(super) fn walk_export(
    input: Input,
    edit: &Edit,
    turn: u8,
    models: &mut WorkerModels<'_>,
    lenses: Option<&greycard_lens::Database>,
    gpu: &mut Option<greycard_gpu::Context>,
    settings: &greycard_render::export::Settings,
) -> Result<(greycard_render::export::Rendered, Vec<String>), String> {
    let mut kept = crate::walk::Kept::new();
    let (image, finish, left_out) = walk_for_export(
        input.walked(),
        edit,
        turn,
        models,
        lenses,
        settings,
        &mut kept,
        gpu,
    )?;
    drop(kept);
    let rendered = timed_finish(&image, edit, &finish, settings)?;
    Ok((rendered, left_out))
}

/// [`crate::finish::finish_file`], its time in the log.
fn timed_finish(
    image: &WorkingImage,
    edit: &Edit,
    finish: &crate::finish::FinishInput,
    settings: &greycard_render::export::Settings,
) -> Result<greycard_render::export::Rendered, String> {
    let started = Instant::now();
    let rendered =
        crate::finish::finish_file(image, edit, finish, settings).map_err(|e| format!("{e:#}"))?;
    tracing::info!(
        "finished {}x{} for the export in {:.2} s",
        rendered.width,
        rendered.height,
        started.elapsed().as_secs_f64()
    );
    Ok(rendered)
}

/// `input` walked under `edit` at `turn` through its stage list for
/// the export, from what `kept` holds, with `models`'s models, its
/// device stages on `gpu` where one is lent (a declined or failed
/// op runs on the CPU, as the viewport's does): the picture before the
/// finish and what the finish reads beside it. Beside them, what of the edit was left out, in
/// [`left_out_of`]'s words and then [`learned_masks`]'. The walk keeps
/// nothing new in `kept` but the patched picture a learned mask beside
/// a Fill is made on.
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_for_export(
    input: crate::walk::Input,
    edit: &Edit,
    turn: u8,
    models: &mut WorkerModels<'_>,
    lenses: Option<&greycard_lens::Database>,
    settings: &greycard_render::export::Settings,
    kept: &mut crate::walk::Kept,
    gpu: &mut Option<greycard_gpu::Context>,
) -> Result<(Arc<WorkingImage>, crate::finish::FinishInput, Vec<String>), String> {
    use crate::stages::{Keep, LEARNED_DENOISER, Purpose, Skip, Stage, Step, Tap, stages};
    use crate::walk::{Buf, ExportHold, plan, walk};

    let started = Instant::now();
    models.edit = edit.clone();
    models.turn = turn;
    models.run_unmade = true;
    models.patient = true;
    models.short = None;
    // The window's pictures past the retouch, the device's too, may lack
    // fills this walk makes.
    kept.drop_unmade();
    let purpose = Purpose::Export(Box::new(settings.clone()));
    let facts = input.facts(turn);
    let mut steps = stages(edit, &purpose, &facts, lenses);
    // Nothing is kept for a later walk: each kept point holds a picture
    // the size of the frame, and the stage after it would copy it
    // rather than change it. The patched picture alone stays when a
    // learned mask is made beside a Fill, which it is made on where the
    // Fill meets it; no other patch changes what a mask is made on.
    let on_patched = steps
        .steps
        .iter()
        .any(|s| matches!(s, Step::Tap(Tap::Masks(_))))
        && steps.ops().any(|s| {
            matches!(s, Stage::Retouch(r, ..)
                if r.patches.iter().any(|p| p.method == greycard_edit::retouch::Method::Fill))
        });
    steps.steps.retain(|s| match s {
        Step::Keep(Keep::Patched) => on_patched,
        Step::Keep(_) => false,
        _ => true,
    });
    // The frame's depth, made before the walk where a stage reads it.
    let depth_left_out = models.depth_for_export(&mut steps);
    let plan = plan(&steps, &purpose, gpu.is_some());
    let hold = ExportHold {
        stop: models.stop.clone(),
    };
    let walked = walk(&steps, &plan, &input, kept, models, gpu, &hold).map_err(|e| match e {
        // Stopped by its set's cancel: nothing to write, and no failure.
        crate::walk::Stopped::GaveWay(stage) => {
            tracing::info!("the export stopped before or in the {stage}: its set was canceled");
            STOPPED.to_string()
        }
        e => e.to_string(),
    })?;
    drop(input);
    debug_assert!(walked.without.is_empty(), "an export runs its fills");
    // A removal made below its size in a picture an earlier walk kept:
    // said to the worker as one made now is.
    if walked.meta.stepped_down {
        models.step_down();
    }
    // Canceled in its last stage or its masks, after the walk's last
    // check: stopped, whatever it met on the way, so a canceled frame
    // short of the card is never failed and tried again.
    unless_stopped(&models.stop)?;
    // A model the card stayed short of fails the item, rather than
    // write a picture without what the edit asks for.
    if let Some(why) = models.short.take() {
        // A removal's said as the window says it; the reason is the
        // log's.
        if let Some((name, need, have)) = models.fills.short.first() {
            tracing::info!("{why}; not written");
            if models.fills.short_ours.contains(name) {
                return Err(crate::ai::editor_holds_words(*need, *have));
            }
            if models.fills.too_large.contains(name) {
                return Err(crate::ai::too_large_words(*need, *have));
            }
            return Err(crate::ai::FillNotHere::Card {
                need: *need,
                have: *have,
            }
            .words());
        }
        return Err(format!("{why}; not written"));
    }
    if let Some(NoLearned::Short(why)) = &walked.meta.stood_in {
        return Err(format!("{why}; not written"));
    }
    let fills = std::mem::take(&mut models.fills);
    let masks = std::mem::take(&mut models.masks);
    let learned = std::mem::replace(&mut models.learned, LearnedReport::Off);
    // The learned denoiser as the worker's develop reports it: what
    // stood in for it, or the mosaic it has no version for.
    let unavailable = steps.skipped.iter().find_map(|(name, why)| match why {
        Skip::Unavailable(why) if *name == LEARNED_DENOISER => Some(*why),
        _ => None,
    });
    for (name, why) in super::develop::stood_down(&steps) {
        tracing::info!("{name} stood down: {why}");
    }
    let learned = match (&walked.meta.stood_in, unavailable) {
        (Some(no), _) => super::develop::stood_in_report(no),
        (None, Some(why)) => LearnedReport::Unavailable(why),
        (None, None) => learned,
    };
    let mut left_out = left_out_words(&learned, walked.meta.gave_way.as_ref(), &fills);
    left_out.extend(super::masks::profile_left_out(edit, facts.is_raw()));
    left_out.extend(super::masks::look_left_out(edit));
    left_out.extend(masks);
    left_out.extend(depth_left_out);
    let mut walked = walked;
    // Neither is read by the finish: the base the masks were made on,
    // and the sharpen's blend, which the viewport alone paints.
    walked.taps.masks = None;
    walked.sharpen_mask = None;
    let mut finish = walked.finish_input();
    finish.camera = facts.camera();
    let Buf::Working(image) = walked.buf else {
        unreachable!("an export's walk ends at a picture in memory")
    };
    // The develop's line, its denoiser and fills in its words.
    super::develop::warn_failed_fills(&fills);
    let parts: Vec<String> = super::develop::learned_part(&learned, &walked.seconds)
        .into_iter()
        .chain(walked.seconds.iter().map(|t| t.to_string()))
        .chain(super::develop::fill_parts(&fills))
        .collect();
    tracing::info!(
        "developed {}x{} for the export: {}; {}",
        image.width,
        image.height,
        parts.join(", "),
        super::base::spent(
            &walked.seconds,
            fills.seconds + fills.failed_seconds,
            started.elapsed().as_secs_f64()
        )
    );
    fill_edges(&image, edit, &mut finish, models, &mut left_out)?;
    Ok((image, finish, left_out))
}

/// What `edit`'s crop leaves empty past the edge of the developed
/// `image` filled, where it asks for that, for the finish to read:
/// refused, it is written black, as it is with the fill off, and said
/// among what was left out.
pub(super) fn fill_edges(
    image: &WorkingImage,
    edit: &Edit,
    finish: &mut crate::finish::FinishInput,
    models: &mut WorkerModels<'_>,
    left_out: &mut Vec<String>,
) -> Result<(), String> {
    use greycard_render::edges::Reach;
    let why = match Reach::of(&edit.geometry, image.width, image.height, finish.camera) {
        Ok(None) => return Ok(()),
        Err(e) => e.to_string(),
        Ok(Some(reach)) => {
            let stop = models.stop.clone();
            let wanted = Arc::new(move || !stop.is_stopped());
            match models.ai.edges(image, reach, wanted) {
                Ok(edges) => {
                    finish.edges = Some(Arc::new(edges));
                    return Ok(());
                }
                Err(crate::ai::NoFill::GivenUp) => {
                    unless_stopped(&models.stop)?;
                    crate::ai::no_edges_words(&crate::ai::NoFill::GivenUp)
                }
                Err(why) => crate::ai::no_edges_words(&why),
            }
        }
    };
    left_out.push(format!("the corners: {why}; written black"));
    Ok(())
}

/// The file of `rendered`, finished under `edit`, as `written` says:
/// the source's EXIF with its capture times moved by the frame's time
/// shift, the body named as the camera wrote it, and `lens` named where the source names none (and, still
/// none, named from its lens specification), and its name
/// and edit as where it came from.
fn encode_rendered(
    rendered: &greycard_render::export::Rendered,
    edit: &Edit,
    written: &Written,
    lens: Option<greycard_core::exif::LensName>,
) -> Result<Vec<u8>, String> {
    let shifted = written.metadata.as_deref().map(|m| {
        let mut m = greycard_core::exif::with_capture_shifted(m, written.time_shift);
        greycard_core::exif::name_camera(&mut m, written.camera.as_ref());
        if let Some(lens) = &lens {
            greycard_core::exif::name_lens(&mut m, lens);
        }
        greycard_core::exif::name_lens_from_spec(&mut m);
        m
    });
    let focal_length_35mm = written
        .source
        .as_deref()
        .and_then(greycard_core::decode::focal_length_35mm);
    let origin = greycard_render::export::Origin {
        source_name: written
            .source
            .as_deref()
            .and_then(|s| s.file_name())
            .map(|n| n.to_string_lossy().into_owned()),
        // As the fingerprint takes it: which Quick Brush made a mask,
        // and what its next stroke is set to, made none of the picture.
        edit: Some(edit.without_quick_brushes().to_json()),
        said: written.said.clone(),
        focal_length_35mm,
    };
    greycard_render::export::encode(
        rendered,
        // The sheet's words in the file's XMP as the frame was made.
        &written.settings.for_edit(edit),
        shifted.as_ref(),
        &origin,
    )
    .map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_core::exif::LensName;

    /// The frame after an enlarged one is priced with its own enlarging,
    /// by the frame without its crop, and with the planes its masks
    /// read; at the picture's own size the develop alone is.
    #[test]
    fn the_next_frame_is_priced_with_its_enlarging() {
        use crate::memory::{Gpu, Uses};
        use greycard_render::export::{Enlarge, Pixels, Rendered, Settings};
        const DEVELOPED: u64 = 45_000_000;
        let over = |enlarge, long_edge, edit: Edit| {
            let develop = crate::worker::writer::reserve(DEVELOPED, Gpu::None, Uses::of(&edit));
            let unwritten = Unwritten {
                // A small crop of the frame.
                rendered: Rendered {
                    width: 100,
                    height: 50,
                    pixels: Pixels::Eight(vec![0; 15_000]),
                    picture: None,
                },
                edit,
                written: Written {
                    settings: Settings {
                        enlarge,
                        long_edge,
                        ..Settings::default()
                    },
                    source: None,
                    metadata: None,
                    camera: None,
                    time_shift: 0,
                    said: Default::default(),
                },
                lens: None,
                developed: DEVELOPED,
            };
            unwritten.next(Gpu::None) - develop
        };
        assert_eq!(over(Enlarge::Off, None, Edit::default()), 0);
        assert_eq!(over(Enlarge::X200, Some(2048), Edit::default()), 0);
        let plain = over(Enlarge::X200, None, Edit::default());
        assert_eq!(plain, 4 * DEVELOPED * ENLARGED);
        assert_eq!(
            over(Enlarge::X150, None, Edit::default()),
            DEVELOPED * 9 / 4 * ENLARGED
        );
        let mut masked = Edit::default();
        let mut a = greycard_edit::Adjustment {
            id: 1,
            ..Default::default()
        };
        a.mask.components.push(greycard_edit::mask::Component {
            shape: greycard_edit::mask::Shape::LUMINANCE,
            ..Default::default()
        });
        a.look.detail.enabled = true;
        a.look.detail.texture = 0.5;
        masked.adjustments.push(a);
        assert!(Uses::of(&masked).bands);
        assert!(over(Enlarge::X200, None, masked) >= plain + 4 * DEVELOPED * 16);
    }

    /// A frame waiting on the writer holds its pixels and its file
    /// encoded in memory: a 16-bit TIFF twice its pixels' bytes, a PNG
    /// with its packet three times, a JPEG with its packet twice; and it
    /// is priced by the frame it was developed from, not the size it is
    /// written at.
    #[test]
    fn a_frame_on_the_writer_holds_its_pixels_and_its_encoded_file() {
        use greycard_render::export::{Format, Metadata, Pixels, Rendered, Settings, Space};
        let unwritten = |format, metadata, pixels| Unwritten {
            rendered: Rendered {
                width: 100,
                height: 50,
                pixels,
                picture: None,
            },
            edit: Edit::default(),
            written: Written {
                settings: Settings {
                    format,
                    metadata,
                    ..Settings::default()
                },
                source: None,
                metadata: None,
                camera: None,
                time_shift: 0,
                said: Default::default(),
            },
            lens: None,
            developed: 61_000_000,
        };
        let eight = || Pixels::Eight(vec![0; 15_000]);
        let tiff = unwritten(
            Format::Tiff,
            Metadata::All,
            Pixels::Sixteen(vec![0; 15_000]),
        );
        assert_eq!(tiff.held(), 2 * 30_000);
        assert_eq!(tiff.developed, 61_000_000);
        assert_eq!(
            unwritten(Format::Png, Metadata::All, eight()).held(),
            3 * 15_000
        );
        assert_eq!(
            unwritten(Format::Png, Metadata::None, eight()).held(),
            2 * 15_000
        );
        assert_eq!(
            unwritten(Format::Jpeg, Metadata::All, eight()).held(),
            2 * 15_000
        );
        assert_eq!(
            unwritten(Format::Jpeg, Metadata::None, eight()).held(),
            15_000 + 7_500
        );
        assert_eq!(
            unwritten(Format::WebP, Metadata::All, eight()).held(),
            2 * 15_000
        );
        // A JPEG XL by its encoder's working, more when lossless, and
        // far more in a space the encoder has no name for.
        let mut jxl = unwritten(
            Format::JpegXl,
            Metadata::All,
            Pixels::Sixteen(vec![0; 15_000]),
        );
        assert_eq!(jxl.held(), 6 * 30_000);
        jxl.written.settings.quality = 100;
        assert_eq!(jxl.held(), 7 * 30_000);
        jxl.written.settings.space = Space::AdobeRgb.into();
        assert_eq!(jxl.held(), 14 * 30_000);
    }

    /// A lossy JPEG XL is reckoned by its space: more under a profile
    /// than in a space the encoder can name, and most for its pixels in
    /// a grey one.
    #[test]
    fn a_lossy_jpeg_xl_is_reckoned_by_its_space() {
        use greycard_render::export::{Format, Settings, Space};
        let reckoned = |space: Space| {
            let settings = Settings {
                format: Format::JpegXl,
                space: space.into(),
                ..Settings::default()
            };
            encoded_reckoning(&settings, 1000)
        };
        for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
            assert_eq!(reckoned(space), 5000, "{space:?}");
        }
        for space in [Space::AdobeRgb, Space::ProPhotoRgb] {
            assert_eq!(reckoned(space), 7000, "{space:?}");
        }
        for space in Space::GREY {
            assert_eq!(reckoned(space), 15_000, "{space:?}");
        }
    }

    /// An export of a source naming no lens carries the lens picked;
    /// one whose source names its lens carries the source's.
    #[test]
    fn an_export_names_the_lens_picked_where_its_source_names_none() {
        let dir = crate::testing::scratch_dir("export-lens-named");
        let rendered = greycard_render::export::Rendered {
            width: 2,
            height: 1,
            pixels: greycard_render::export::Pixels::Eight(vec![128; 6]),
            picture: None,
        };
        let settings = greycard_render::export::Settings::default();
        let picked = LensName {
            make: Some("Pentax".into()),
            model: "smc PENTAX-FA 35mm F2 AL".into(),
        };
        let written = |source_lens: Option<&str>, name: &str| {
            let mut metadata = greycard_core::decode::RawMetadata {
                make: "Pentax".into(),
                model: "K-1".into(),
                ..Default::default()
            };
            metadata.exif.lens_model = source_lens.map(String::from);
            let path = dir.join(name);
            let bytes = encode_rendered(
                &rendered,
                &Edit::default(),
                &Written {
                    settings: settings.clone(),
                    source: None,
                    metadata: Some(Arc::new(metadata)),
                    camera: None,
                    time_shift: 0,
                    said: Default::default(),
                },
                Some(picked.clone()),
            )
            .unwrap();
            std::fs::write(&path, bytes).unwrap();
            let back = greycard_core::picture::decode_picture_path(&path).unwrap();
            (back.shot.lens_make, back.shot.lens_model)
        };
        assert_eq!(
            written(None, "none.jpg"),
            (
                Some("Pentax".into()),
                Some("smc PENTAX-FA 35mm F2 AL".into())
            )
        );
        assert_eq!(
            written(Some("Own 50mm"), "own.jpg"),
            (None, Some("Own 50mm".into()))
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// An export names the body as the camera wrote it, in every format
    /// that carries EXIF, where the metadata has the decoder's tidied
    /// names; a source with no names of its own beside the metadata's,
    /// a picture, exports the metadata's as they are.
    #[test]
    fn an_export_names_the_body_as_the_camera_wrote_it() {
        use greycard_core::raw::CameraTags;
        use greycard_render::export::{Format, Pixels, Rendered, Settings};
        let dir = std::env::temp_dir().join(format!("greycard-body-named-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let encoded = |format: Format, tidied: (&str, &str), camera: Option<CameraTags>| {
            let pixels = if matches!(format, Format::Tiff | Format::JpegXl) {
                Pixels::Sixteen(vec![128; 192])
            } else {
                Pixels::Eight(vec![128; 192])
            };
            encode_rendered(
                &Rendered {
                    width: 8,
                    height: 8,
                    pixels,
                    picture: None,
                },
                &Edit::default(),
                &Written {
                    settings: Settings {
                        format,
                        ..Settings::default()
                    },
                    source: None,
                    metadata: Some(Arc::new(greycard_core::decode::RawMetadata {
                        make: tidied.0.into(),
                        model: tidied.1.into(),
                        ..Default::default()
                    })),
                    camera,
                    time_shift: 0,
                    said: Default::default(),
                },
                None,
            )
            .unwrap()
        };
        let exported = |format: Format, tidied: (&str, &str), camera: Option<CameraTags>| {
            let bytes = encoded(format, tidied, camera);
            let path = dir.join(format!("body.{}", format.extension()));
            std::fs::write(&path, bytes).unwrap();
            let back = greycard_core::picture::decode_picture_path(&path).unwrap();
            assert_eq!(back.shot.camera, None, "a picture's names are its own");
            (back.make, back.model)
        };
        for format in [
            Format::Jpeg,
            Format::Tiff,
            Format::Tiff8,
            Format::Png,
            Format::JpegXl,
        ] {
            for (tidied, own) in [
                (
                    ("Pentax", "KP"),
                    ("RICOH IMAGING COMPANY, LTD.", "PENTAX KP"),
                ),
                (("Nikon", "Z 8"), ("NIKON CORPORATION", "NIKON Z 8")),
                (("Canon", "EOS R6 Mark II"), ("Canon", "Canon EOS R6m2")),
            ] {
                let got = exported(format, tidied, CameraTags::new(own.0, own.1));
                assert_eq!(got, (own.0.into(), own.1.into()), "{format:?}");
            }
            let picture = ("Apple", "iPhone 15 Pro");
            assert_eq!(
                exported(format, picture, None),
                (picture.0.into(), picture.1.into()),
                "{format:?}"
            );
        }
        // We read no WebP: its EXIF chunk's text, as TIFF ends one.
        let webp = encoded(
            Format::WebP,
            ("Nikon", "Z 8"),
            CameraTags::new("NIKON CORPORATION", "NIKON Z 8"),
        );
        let holds = |text: &[u8]| webp.windows(text.len()).any(|w| w == text);
        assert!(holds(b"NIKON CORPORATION\0") && holds(b"NIKON Z 8\0"));
        assert!(!holds(b"Nikon\0"));
        crate::testing::remove_dir_retry(&dir);
    }
}
