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

/// Where and how an export's file is written: the sheet's `settings`,
/// at `path`, with the source's EXIF from `metadata`, its capture times
/// moved by the frame's `time_shift`, and the frame's own words, `said`.
pub(super) struct Written {
    pub settings: greycard_render::export::Settings,
    pub path: PathBuf,
    pub source: Option<PathBuf>,
    pub metadata: Option<Arc<greycard_core::decode::RawMetadata>>,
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
    /// The file encoded and written: its size and the BLAKE3 of its
    /// bytes, in hex, hashed as they went to the disk.
    pub fn write(&self) -> Result<(u64, String), String> {
        write_rendered(&self.rendered, &self.edit, &self.written, self.lens.clone())
    }

    /// The frame's own pixels, as developed: what the develop of a
    /// frame like it is priced by.
    pub fn developed(&self) -> u64 {
        self.developed
    }

    /// The bytes it holds while it is written: its pixels, and the file
    /// encoded in memory before it goes to the disk
    /// ([`encoded_reckoning`]).
    pub fn held(&self) -> u64 {
        let pixels = match &self.rendered.pixels {
            greycard_render::export::Pixels::Eight(p) => p.len() as u64,
            greycard_render::export::Pixels::Sixteen(p) => 2 * p.len() as u64,
        };
        let settings = &self.written.settings;
        let packet = settings.metadata != greycard_render::export::Metadata::None;
        pixels.saturating_add(encoded_reckoning(settings.format, pixels, packet))
    }
}

/// What an encode of `pixels` bytes holds in memory beside them, at
/// most, in `format`, `packet` when the file carries metadata
/// ([`greycard_render::export::write`]): a TIFF and a WebP (lossless
/// here) as large as the pixels; a PNG as large, compressed or not, and
/// a JPEG half as large at the most, each twice over when its XMP packet
/// is put in, which copies the file.
pub(super) fn encoded_reckoning(
    format: greycard_render::export::Format,
    pixels: u64,
    packet: bool,
) -> u64 {
    use greycard_render::export::Format;
    let copies = if packet { 2 } else { 1 };
    match format {
        Format::Tiff | Format::Tiff8 | Format::WebP => pixels,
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
/// its stage list for the export ([`walk_export`]), and finished for
/// `path`, the open file's base and learned pair left as they were for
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
    (path, stop): (&std::path::Path, &greycard_core::stop::Stop),
) -> Result<(Edit, Unwritten, Vec<String>), String> {
    let (input, metadata) = timed_open(&frame.source).map_err(|e| format!("{e:#}"))?;
    let edit = seeded(&frame.edit, frame.seed_blend, Some(&input));
    ai.forget(Some(frame.source.clone()));
    let lens_words = lens_left_out(&input, &edit, lenses);
    let lens = lens_named(&input, &edit, lenses);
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
            path: path.to_path_buf(),
            source: Some(frame.source.clone()),
            metadata: Some(Arc::new(metadata)),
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
    Ok((image, finish, left_out))
}

/// The file of `rendered`, finished under `edit`, as `written` says:
/// the source's EXIF with its capture times moved by the frame's time
/// shift and `lens` named where the source names none (and, still
/// none, named from its lens specification), and its name
/// and edit as where it came from. Its size and hash, as
/// [`Unwritten::write`] says.
fn write_rendered(
    rendered: &greycard_render::export::Rendered,
    edit: &Edit,
    written: &Written,
    lens: Option<greycard_core::exif::LensName>,
) -> Result<(u64, String), String> {
    let shifted = written.metadata.as_deref().map(|m| {
        let mut m = greycard_core::exif::with_capture_shifted(m, written.time_shift);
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
        edit: Some(edit.to_json()),
        said: written.said.clone(),
        focal_length_35mm,
    };
    let started = Instant::now();
    let mut proof = (0, String::new());
    greycard_render::export::write_seen(
        rendered,
        // The sheet's words in the file's XMP as the frame was made.
        &written.settings.for_edit(edit),
        &written.path,
        shifted.as_ref(),
        &origin,
        |bytes| {
            proof = (bytes.len() as u64, blake3::hash(bytes).to_hex().to_string());
        },
    )
    .map_err(|e| format!("{e:#}"))?;
    tracing::info!(
        "encoded and written in {:.2} s",
        started.elapsed().as_secs_f64()
    );
    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_core::exif::LensName;

    /// A frame waiting on the writer holds its pixels and its file
    /// encoded in memory: a 16-bit TIFF twice its pixels' bytes, a PNG
    /// with its packet three times, a JPEG with its packet twice; and it
    /// is priced by the frame it was developed from, not the size it is
    /// written at.
    #[test]
    fn a_frame_on_the_writer_holds_its_pixels_and_its_encoded_file() {
        use greycard_render::export::{Format, Metadata, Pixels, Rendered, Settings};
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
                path: PathBuf::from("out"),
                source: None,
                metadata: None,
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
        assert_eq!(tiff.developed(), 61_000_000);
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
            write_rendered(
                &rendered,
                &Edit::default(),
                &Written {
                    settings: settings.clone(),
                    path: path.clone(),
                    source: None,
                    metadata: Some(Arc::new(metadata)),
                    time_shift: 0,
                    said: Default::default(),
                },
                Some(picked.clone()),
            )
            .unwrap();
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
}
