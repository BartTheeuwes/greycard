//! The open frame's pictures under a film: a save makes them from the
//! print the window was sent (`FrameKept::printed`), on the device and
//! on the CPU. Before, the device's develop ended at the print in
//! memory, with no texture to read back and no developed picture kept,
//! so the save waited and kept nothing; the CPU's made them from the
//! developed picture kept before the film, the scene it had yet to
//! print.

use super::tests::skipped;
use super::*;

/// The frame's size: a whole print, never a drag's quick one, and one
/// the edit's pictures are made at without a reduction.
const W: usize = 600;
const H: usize = 400;

/// An edit with the film on, on greycard-film's made pack, its grain
/// off so the open frame's print and the reduced develop's agree to the
/// pixel's neighborhood.
fn film_edit() -> Edit {
    let pack = crate::film::use_made_pack();
    let mut on = Edit::default();
    on.film.enabled = true;
    on.film.negative = crate::film::default_negative(&pack).unwrap();
    on.film.paper = crate::film::default_paper(&pack, &on.film.negative).unwrap();
    on.film.base = Some(-0.5);
    on.film.grain = false;
    on
}

/// The larger of the edit's pictures of `edit` as the reduced develop
/// makes them, which runs the film itself: the frame's print, shrunk.
fn reduced_picture(path: &std::path::Path, edit: &Edit) -> Thumb {
    let developed = crate::reduced::develop(path, edit, 0, None).expect("reduced");
    let finish = crate::edited_pictures::Finish {
        edit: edit.clone(),
        turn: 0,
        source: (developed.image.width as u32, developed.image.height as u32),
        full: developed.full,
        rasters: Default::default(),
        clip_level: developed.clip_level,
        guide: Some(developed.guide.clone()),
        kind: developed.kind,
        white: developed.white.clone(),
        detail: developed.detail.clone(),
        camera: developed.camera,
        edges: None,
        own_curve: developed.own_curve.clone(),
    };
    crate::edited_pictures::make(&developed.image, &finish)
        .unwrap()
        .big
}

/// The mean of the bytes' differences, two pictures the same size.
fn apart(a: &Thumb, b: &Thumb) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let sum: u64 = a
        .rgb
        .iter()
        .zip(&b.rgb)
        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
        .sum();
    sum as f64 / a.rgb.len() as f64
}

/// The frame opened under `edit` on a worker with `gpu` or none, saved,
/// and the larger picture the save kept read back.
fn kept_on_open(
    path: &std::path::Path,
    dir: &std::path::Path,
    edit: &Edit,
    gpu: Option<greycard_gpu::Context>,
) -> Thumb {
    let (tx, heard) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let worker = Worker::new(move |o| {
        let said = match o {
            Outcome::Developed { .. } => Ok(None),
            Outcome::EditedKept { frame } => Ok(Some(frame.path)),
            // Said, or a failure would read as the worker's silence.
            Outcome::Failed { message, .. } => Err(format!("the develop failed: {message}")),
            Outcome::EditedFailed { error, .. } => {
                Err(format!("the save's picture failed: {error:?}"))
            }
            _ => return,
        };
        let _ = tx.lock().unwrap().send(said);
    });
    if let Some(ctx) = gpu {
        worker.set_context(ctx);
    }
    worker.set_thumb_cache(Some(
        greycard_library::thumbs::Thumbs::at(
            dir.join("thumbs"),
            greycard_library::thumbs::DEFAULT_CAP,
        )
        .with_previews(
            crate::edited_pictures::BIG,
            greycard_library::thumbs::DEFAULT_PREVIEW_CAP,
        ),
    ));
    let frame = Frame::file(path.to_path_buf());
    worker.send(Job::Open {
        path: path.to_path_buf(),
        version: None,
        edit: edit.clone(),
        generation: 1,
        seed_blend: false,
        turn: 0,
        stance_known: false,
        learned: Vec::new(),
    });
    let next = || {
        heard
            .recv_timeout(std::time::Duration::from_secs(120))
            .expect("the worker answers")
            .unwrap_or_else(|why| panic!("{why}"))
    };
    assert_eq!(next(), None, "the open's develop first");
    worker.send(Job::Keep {
        frame: frame.clone(),
        edit: edit.clone(),
        turn: 0,
        iso: None,
        start: None,
    });
    while next().as_deref() != Some(path) {}
    let edited = worker.edited();
    let hash = greycard_library::hash_file(path).unwrap();
    let key = edited.key_of(path, edit);
    edited
        .lookup(
            &hash,
            crate::edited_pictures::BIG,
            crate::edited_pictures::Shows::Edit(key),
        )
        .expect("the save's picture kept")
}

/// The save's picture of the open frame under a film, `gpu` or none:
/// the print's, near the reduced develop's under the film and far from
/// its picture without the film.
fn the_save_keeps_the_print(name: &str, gpu: Option<greycard_gpu::Context>) {
    the_save_keeps_the_print_of(name, gpu, (W, H), film_edit());
}

/// [`the_save_keeps_the_print`] of a frame `size` under `on`.
fn the_save_keeps_the_print_of(
    name: &str,
    gpu: Option<greycard_gpu::Context>,
    (w, h): (usize, usize),
    on: Edit,
) {
    let dir = crate::testing::scratch_dir(name);
    let path = dir.join("frame.dng");
    crate::testing::linear_dng(&path, w, h, "Test", "Cam");
    let mut off = on.clone();
    off.film.enabled = false;
    let printed = reduced_picture(&path, &on);
    let scene = reduced_picture(&path, &off);
    let far = apart(&printed, &scene);
    assert!(far > 8.0, "the film changes the picture: {far:.2}");
    let device = gpu.is_some();
    let kept = kept_on_open(&path, &dir, &on, gpu);
    let near = apart(&kept, &printed);
    println!(
        "{name}: {near:.2} from the print, {:.2} from the scene, the two {far:.2} apart",
        apart(&kept, &scene)
    );
    assert!(
        near < far / 4.0 && near < 3.0,
        "the save's picture is the print's (device {device}): {near:.2} from the print, \
         {:.2} from the scene, the two {far:.2} apart",
        apart(&kept, &scene)
    );
}

#[test]
fn a_save_under_a_film_keeps_the_print_on_the_device() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("a save under the film on the device");
        return;
    };
    the_save_keeps_the_print("film-keep-device", Some(ctx));
}

#[test]
fn a_save_under_a_film_keeps_the_print_on_the_cpu() {
    the_save_keeps_the_print("film-keep-cpu", None);
}

/// With a crop and a quarter turn, on a frame the open frame's
/// pictures are reduced from by two, the save's picture is still the
/// print's. The grain is off: the open frame's print is grained at the
/// frame's pitch and then reduced, the reduced develop's at its own
/// size, so their grain is not alike (a fault of the reduced develop's,
/// apart from this one).
///
/// The frame is long and narrow: reduced by two takes a crop of twice
/// [`crate::edited_pictures::BIG`] on its long edge, and a frame of the
/// usual shape and that length took a CI runner three to six minutes,
/// one wait in it past the two minutes we give the worker.
#[test]
fn a_save_under_a_film_cropped_and_turned_keeps_the_print() {
    let mut on = film_edit();
    on.geometry.turns = 1;
    on.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.1, 0.02, 0.7, 0.95]));
    let (w, h) = (4400, 600);
    assert_eq!(
        crate::edited_pictures::factor_for((w as u32, h as u32), &on.geometry, None),
        2,
        "the save's picture is reduced by two"
    );
    let mut gpus = vec![None];
    match greycard_gpu::Context::own() {
        Ok(ctx) => gpus.push(Some(ctx)),
        Err(_) => skipped("a save under a cropped film on the device"),
    }
    for gpu in gpus {
        let name = format!("film-keep-cropped-{}", gpu.is_some());
        the_save_keeps_the_print_of(&name, gpu, (w, h), on.clone());
    }
}
