//! Decoding a frame, and the lens correction found for it.

use super::*;

/// [`timed_open`], with the file's kind of mosaic read beside it on a
/// thread of its own and sent as soon as it is had, so the demosaic
/// menu need not wait on the decode and the decode does not wait on
/// it. A read of the image's description, a millisecond or so
/// (`decode::mosaic_path`); not made when the window already knows the
/// file's mosaic (`known`). `Opened` carries the decoded frame, whose
/// pattern says the same, so a word that lands after it changes
/// nothing.
pub(super) fn open_told(
    path: &std::path::Path,
    known: bool,
    deliver: &Deliver,
) -> anyhow::Result<(Input, greycard_core::decode::RawMetadata)> {
    if !known && greycard_core::decode::is_raw_path(path) {
        let (path, deliver) = (path.to_path_buf(), deliver.clone());
        let spawned = std::thread::Builder::new()
            .name("greycard stance".into())
            .spawn(move || {
                // Beside the open of the frame shown: never waits at the
                // gate behind the library's reads.
                let read =
                    greycard_core::decode::foreground(|| greycard_core::decode::mosaic_path(&path));
                if let Ok(mosaic) = read {
                    deliver(Outcome::Mosaic { path, mosaic });
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("the mosaic read beside the decode: {e}");
        }
    }
    timed_open(path)
}

/// The open of a raw from its decode kept on the shelf
/// ([`super::shelf::Shelf::decoded`]): the frame the file's bytes gave
/// when the file system and the file's ends said of it what they say
/// now. Said in the log
/// as [`timed_open`] says a decode, and told to the thumbnails' frames
/// as a decode is.
pub(super) fn kept_open(
    path: &std::path::Path,
    kept: super::shelf::Decoded,
) -> (Input, Arc<greycard_core::decode::RawMetadata>) {
    if let Input::Raw(f) = &kept.input {
        let name = super::engine::file_label(path);
        tracing::info!(
            "opened {name}: {} {} {}x{} from its decode on the shelf",
            f.make,
            f.model,
            f.width,
            f.height
        );
        super::prefetch::tap(&format!("the decode of {name} from the shelf"));
        crate::edited_pictures::note_decoded(path, f.shot.camera_frame);
    }
    (kept.input, kept.metadata)
}

/// `open`, with a line in the log for what it was and how long it took.
pub(super) fn timed_open(
    path: &std::path::Path,
) -> anyhow::Result<(Input, greycard_core::decode::RawMetadata)> {
    let started = Instant::now();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let result = open(path);
    match &result {
        Ok((Input::Raw(f), _)) => tracing::info!(
            "opened {name}: {} {} {}x{} in {:.2} s",
            f.make,
            f.model,
            f.width,
            f.height,
            started.elapsed().as_secs_f64()
        ),
        Ok((Input::Picture { image, .. }, _)) => tracing::info!(
            "opened {name}: picture {}x{} in {:.2} s",
            image.width,
            image.height,
            started.elapsed().as_secs_f64()
        ),
        Err(e) => tracing::error!("open {name}: {e:#}"),
    }
    // The decode's camera frame, checked against its crop, is the last
    // word for the thumbnails, the stand-in and the keys.
    if let Ok((Input::Raw(f), _)) = &result {
        crate::edited_pictures::note_decoded(path, f.shot.camera_frame);
    }
    result
}

/// Read a file: a raw with its metadata, or a picture with its own.
pub(super) fn open(
    path: &std::path::Path,
) -> anyhow::Result<(Input, greycard_core::decode::RawMetadata)> {
    if is_picture_path(path) {
        let mut picture = decode_picture_path(path)?;
        let image = std::mem::replace(&mut picture.image, WorkingImage::new(0, 0));
        let metadata = picture.metadata.clone();
        return Ok((
            Input::Picture {
                image: Arc::new(image),
                meta: Arc::new(picture),
            },
            metadata,
        ));
    }
    let (f, m) = greycard_core::decode::decode_path_with_metadata(path)?;
    Ok((Input::Raw(Arc::new(f)), m))
}

/// What the lens database says of a file.
pub(super) fn lens_report(db: Option<&greycard_lens::Database>, input: &Input) -> LensReport {
    let Some(db) = db else {
        return LensReport::NoDatabase;
    };
    let (make, model, shot) = input.identity();
    let named = shot.lens_model.as_deref();
    // A merge another program made gets no profile by itself
    // (`greycard_lens::picked_correction`): said as a lens with none.
    if shot.merged {
        return named.map_or(LensReport::NoLensName, |n| {
            LensReport::Unknown(n.to_string())
        });
    }
    match db.profile_for(make, model, shot, input.is_raw()) {
        Some(p) => {
            tracing::info!(
                "lens {}: {}{}{}{}",
                named.unwrap_or("not recorded"),
                p.name(),
                if p.camera.is_some() {
                    ""
                } else {
                    ", body not in the database"
                },
                if p.from_body {
                    ", the fixed lens of the body"
                } else {
                    ""
                },
                if p.measured_on_smaller_sensor() {
                    format!(
                        ", measured on a smaller sensor (the corners reach r={:.2}; the vignetting is held at its edge past r=1)",
                        p.reach()
                    )
                } else {
                    String::new()
                }
            );
            LensReport::Found {
                lens: p.name().to_string(),
                camera: p.camera.is_some(),
                smaller_sensor: p.measured_on_smaller_sensor(),
                carries: crate::lens::Carries::of_profile(&p, shot),
            }
        }
        None => match named {
            Some(name) => {
                tracing::warn!("lens {name} on {make} {model}: not in the database");
                LensReport::Unknown(name.to_string())
            }
            None => LensReport::NoLensName,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A merge another program made reports its lens with no profile,
    /// as one the database lacks, so the panel's switches stand down;
    /// the same frame not merged reports the profile found.
    #[test]
    fn a_merged_frames_lens_reports_no_profile() {
        use greycard_core::decode::Decoder;
        use greycard_core::testing::panorama::{Panorama, panorama_dng};
        let mut db = greycard_lens::Database::default();
        db.read_xml(
            r#"<lensdatabase version="2">
            <camera><maker>Canon</maker><model>Canon EOS R5</model>
            <mount>Canon RF</mount><cropfactor>1</cropfactor></camera>
            <lens><maker>Canon</maker><model>Canon RF 50mm F1.8 STM</model>
            <mount>Canon RF</mount><cropfactor>1.0</cropfactor><calibration>
            <distortion model="poly3" focal="50" k1="0.02"/>
            </calibration></lens></lensdatabase>"#,
        )
        .unwrap();
        let report = |p: Panorama| {
            let mut f = greycard_core::decode::rawler_backend::RawlerDecoder
                .decode_bytes(&panorama_dng(&p))
                .unwrap();
            f.make = "Canon".into();
            f.model = "Canon EOS R5".into();
            f.shot.lens_model = Some("Canon RF 50mm F1.8 STM".into());
            f.shot.focal_length = Some(50.0);
            lens_report(Some(&db), &Input::Raw(Arc::new(f)))
        };
        assert_eq!(
            report(Panorama::default()),
            LensReport::Unknown("Canon RF 50mm F1.8 STM".into())
        );
        let plain = Panorama {
            opaque: None,
            reduced: None,
            ..Default::default()
        };
        assert!(matches!(report(plain), LensReport::Found { .. }));
    }
}
